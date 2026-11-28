//! Batched writes, and the single record write they are built from.
//!
//! A library scan is the heaviest thing this server does, so every path here
//! commits one transaction for the whole batch and reuses prepared statements
//! across records.

use anyhow::Result;
use rusqlite::{types::Value, OptionalExtension, Transaction};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::database::sqlite::directory::{prune, DirectoryDelta};
use crate::database::sqlite::schema::time_to_seconds;
use crate::database::sqlite::SqliteDatabase;
use crate::database::{MediaFile, RemovalSummary};

/// Insert one record. `?40` is an explicit id (a move keeping its record) or
/// NULL, which draws a fresh one.
///
/// A fresh id is above every live row *and* every deleted one, never SQLite's
/// default of `max(id) + 1`, which hands a deleted record's id — its object id
/// and its `/media/{id}` URL — to the next file indexed, and the renderer
/// resumes the new file wherever it stopped the old one. See `retired_ids` in
/// the schema.
///
/// Once that would pass `i64::MAX` the subquery yields nothing, and the NULL
/// hands the choice back to SQLite, which takes a free id instead: the one
/// above the live rows, or a random unused one when the top id is taken. A
/// reused id is the lesser evil next to refusing to index the file at all, and
/// sixty-three bits of ids are not going to be exhausted by a media library.
pub(in crate::database::sqlite) const INSERT_MEDIA: &str = "\
INSERT INTO media_files (
    id, path, parent_path, filename, size, modified_secs, mime_type, mime_family,
    duration_secs, title, artist, album, genre, track_number, year, album_artist,
    subtitle_available, created_at_secs, updated_at_secs,
    disc_number, disc_total, track_total, composer, comment, bpm, compilation,
    sort_title, sort_artist, sort_album, release_date,
    musicbrainz_track_id, musicbrainz_album_id, musicbrainz_artist_id,
    codec, sample_rate, channels, bits_per_sample, bit_rate, tags_version,
    video_codec
) VALUES (COALESCE(?40, (
              SELECT top + 1 FROM (SELECT max(
                  COALESCE((SELECT max(id) FROM media_files), 0),
                  COALESCE((SELECT max_id FROM retired_ids WHERE table_name = 'media_files'), 0)
              ) AS top) WHERE top < 9223372036854775807
          )),
          ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
          ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35,
          ?36, ?37, ?38, ?39)";

pub(in crate::database::sqlite) const UPDATE_MEDIA: &str = "\
UPDATE media_files SET
    path = ?1, parent_path = ?2, filename = ?3, size = ?4, modified_secs = ?5,
    mime_type = ?6, mime_family = ?7, duration_secs = ?8, title = ?9, artist = ?10,
    album = ?11, genre = ?12, track_number = ?13, year = ?14, album_artist = ?15,
    subtitle_available = ?16, created_at_secs = ?17, updated_at_secs = ?18,
    disc_number = ?19, disc_total = ?20, track_total = ?21, composer = ?22,
    comment = ?23, bpm = ?24, compilation = ?25, sort_title = ?26,
    sort_artist = ?27, sort_album = ?28, release_date = ?29,
    musicbrainz_track_id = ?30, musicbrainz_album_id = ?31, musicbrainz_artist_id = ?32,
    codec = ?33, sample_rate = ?34, channels = ?35, bits_per_sample = ?36,
    bit_rate = ?37, tags_version = ?38, video_codec = ?39
WHERE id = ?40";

/// The thirty-nine stored fields, in the order both statements bind them.
pub(in crate::database::sqlite) fn bind_media_file(file: &MediaFile) -> Vec<Value> {
    let path = file.path.to_string_lossy().into_owned();
    let parent = SqliteDatabase::parent_directory(&path).unwrap_or_default();
    let family = SqliteDatabase::mime_family(&file.mime_type).to_owned();

    vec![
        Value::Text(path),
        Value::Text(parent),
        Value::Text(file.filename.clone()),
        Value::Integer(file.size as i64),
        Value::Integer(time_to_seconds(file.modified)),
        Value::Text(file.mime_type.clone()),
        Value::Text(family),
        match file.duration {
            Some(duration) => Value::Real(duration.as_secs_f64()),
            None => Value::Null,
        },
        optional_text(&file.title),
        optional_text(&file.artist),
        optional_text(&file.album),
        optional_text(&file.genre),
        optional_integer(file.track_number),
        optional_integer(file.year),
        optional_text(&file.album_artist),
        Value::Integer(i64::from(file.subtitle_available)),
        Value::Integer(time_to_seconds(file.created_at)),
        Value::Integer(time_to_seconds(file.updated_at)),
        optional_integer(file.tags.disc_number),
        optional_integer(file.tags.disc_total),
        optional_integer(file.tags.track_total),
        optional_text(&file.tags.composer),
        optional_text(&file.tags.comment),
        optional_integer(file.tags.bpm),
        match file.tags.compilation {
            Some(flag) => Value::Integer(i64::from(flag)),
            None => Value::Null,
        },
        optional_text(&file.tags.sort_title),
        optional_text(&file.tags.sort_artist),
        optional_text(&file.tags.sort_album),
        optional_text(&file.tags.release_date),
        optional_text(&file.tags.musicbrainz_track_id),
        optional_text(&file.tags.musicbrainz_album_id),
        optional_text(&file.tags.musicbrainz_artist_id),
        optional_text(&file.stream.codec),
        optional_integer(file.stream.sample_rate),
        optional_integer(file.stream.channels.map(u32::from)),
        optional_integer(file.stream.bits_per_sample.map(u32::from)),
        optional_integer(file.stream.bit_rate),
        Value::Integer(i64::from(file.tags_version)),
        optional_text(&file.stream.video_codec),
    ]
}

/// Replace the long tail of tags for one record.
///
/// For an existing record the clear is unconditional, so that its tag state stays
/// internally consistent: the same write that empties the promoted columns empties
/// the side table with them. Guarding that on `tags_version` would leave a file
/// whose tags became unreadable — a truncated download, a corrupted re-encode —
/// with empty columns but its old `media_tags` rows still answering
/// `get_media_tags`.
///
/// A row that was just inserted has no tags to clear, and saying so saves an index
/// lookup and a statement per file on a first scan of a large library.
fn write_extra_tags(
    transaction: &Transaction<'_>,
    media_file_id: i64,
    file: &MediaFile,
    row_existed: bool,
) -> Result<()> {
    if row_existed {
        transaction.execute(
            "DELETE FROM media_tags WHERE media_file_id = ?",
            [media_file_id],
        )?;
    }
    if file.extra_tags.is_empty() {
        return Ok(());
    }

    let mut insert = transaction.prepare_cached(
        "INSERT OR IGNORE INTO media_tags (media_file_id, key, value) VALUES (?, ?, ?)",
    )?;
    for (key, value) in &file.extra_tags {
        insert.execute(rusqlite::params![media_file_id, key, value])?;
    }
    Ok(())
}

fn optional_text(value: &Option<String>) -> Value {
    match value {
        Some(value) => Value::Text(value.clone()),
        None => Value::Null,
    }
}

fn optional_integer(value: Option<u32>) -> Value {
    match value {
        Some(value) => Value::Integer(i64::from(value)),
        None => Value::Null,
    }
}

/// Insert or replace one record, accumulating the directory counts it changes.
///
/// An explicit identifier is matched first, because it means the caller is
/// moving that record. If another row already occupies the destination path,
/// that row describes the file the filesystem rename replaced and is removed
/// before the source moves into place. Matching the path first would update the
/// overwritten row and leave the real source behind at a path that no longer
/// exists, losing the source's playlist membership when cleanup later found it.
pub(in crate::database::sqlite) fn upsert_media_file(
    transaction: &Transaction<'_>,
    file: &MediaFile,
    delta: &mut DirectoryDelta,
) -> Result<i64> {
    let path = file.path.to_string_lossy().into_owned();
    let family = SqliteDatabase::mime_family(&file.mime_type).to_owned();

    let by_id = match file.id {
        Some(id) => transaction
            .prepare_cached("SELECT id, path, mime_family FROM media_files WHERE id = ?")?
            .query_row([id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .optional()?,
        None => None,
    };

    let existing = if let Some(source) = by_id {
        let displaced = transaction
            .prepare_cached(
                "SELECT id, path, mime_family FROM media_files WHERE path = ?1 AND id != ?2",
            )?
            .query_row(rusqlite::params![&path, source.0], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .optional()?;
        if let Some((id, displaced_path, displaced_family)) = displaced {
            transaction.execute("DELETE FROM media_files WHERE id = ?", [id])?;
            delta.record(&displaced_path, &displaced_family, -1);
        }
        Some(source)
    } else {
        transaction
            .prepare_cached("SELECT id, path, mime_family FROM media_files WHERE path = ?")?
            .query_row([&path], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .optional()?
    };

    let mut params = bind_media_file(file);
    match existing {
        Some((id, old_path, old_family)) => {
            // Withdraw the old contribution and add the new one. When neither
            // path nor family changed these cancel, and the accumulated delta
            // for the directory is zero.
            delta.record(&old_path, &old_family, -1);
            delta.record(&path, &family, 1);
            params.push(Value::Integer(id));
            transaction
                .prepare_cached(UPDATE_MEDIA)?
                .execute(rusqlite::params_from_iter(params.iter()))?;
            write_extra_tags(transaction, id, file, true)?;
            Ok(id)
        }
        None => {
            delta.record(&path, &family, 1);
            params.push(match file.id {
                Some(id) => Value::Integer(id),
                None => Value::Null,
            });
            transaction
                .prepare_cached(INSERT_MEDIA)?
                .execute(rusqlite::params_from_iter(params.iter()))?;
            let id = transaction.last_insert_rowid();
            write_extra_tags(transaction, id, file, false)?;
            Ok(id)
        }
    }
}

/// Fold the comparable and displayable text of a record to NFC.
///
/// Every write goes through here, whatever produced the record — an embedded
/// tag, a filename, a scraper, a playlist — so one spelling reaches the columns
/// that `LIKE` and FTS read, and the same spelling reaches a renderer. `path` is
/// pointedly absent: it is the key the filesystem is opened with and keeps the
/// bytes the filesystem reported. See `crate::text`.
fn normalize_text_fields(file: &mut MediaFile) {
    file.filename = crate::text::into_nfc(std::mem::take(&mut file.filename));
    crate::text::normalize_field(&mut file.title);
    crate::text::normalize_field(&mut file.artist);
    crate::text::normalize_field(&mut file.album);
    crate::text::normalize_field(&mut file.genre);
    crate::text::normalize_field(&mut file.album_artist);
}

impl SqliteDatabase {
    fn prepared_records(files: &[MediaFile], already_canonical: bool) -> Result<Vec<MediaFile>> {
        files
            .iter()
            .map(|file| {
                let mut record = if already_canonical {
                    file.clone()
                } else {
                    Self::canonical_file(file)?
                };
                normalize_text_fields(&mut record);
                Ok(record)
            })
            .collect()
    }

    pub(in crate::database::sqlite) async fn bulk_store_media_files_impl(
        &self,
        files: &[MediaFile],
        already_canonical: bool,
    ) -> Result<Vec<i64>> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let records = Self::prepared_records(files, already_canonical)?;

        self.transact(move |transaction| {
            let mut delta = DirectoryDelta::new();
            let mut ids = Vec::with_capacity(records.len());
            for file in &records {
                ids.push(upsert_media_file(transaction, file, &mut delta)?);
            }
            delta.apply(transaction)?;
            Ok(ids)
        })
        .await
    }

    pub(in crate::database::sqlite) async fn bulk_update_media_files_impl(
        &self,
        files: &[MediaFile],
        already_canonical: bool,
    ) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        self.bulk_store_media_files_impl(files, already_canonical)
            .await?;
        Ok(())
    }

    /// Point existing records at new paths, keeping their identifiers.
    ///
    /// What a rename actually is. Deleting the old rows and inserting new ones
    /// would give the same files new identifiers, and `playlist_entries` and
    /// `mediainfo` reference media files by identifier with `ON DELETE
    /// CASCADE`: moving a folder in a file manager used to cost every playlist
    /// membership and everything a scraper had found for it.
    ///
    /// Only the path columns are written. The whole-record path cannot be used
    /// here, because the records a caller has in hand were read from the
    /// database and so carry no `extra_tags`, which that path would take for
    /// "no tags" and delete. A caller that also wants the file re-read can scan
    /// the destination afterwards: the rows are already at the new paths, so
    /// the scan updates them in place.
    ///
    /// Returns how many rows moved. If a destination is occupied, the filesystem
    /// rename has replaced that file: its old row is removed and the moving
    /// source keeps its identifier at the destination.
    pub(in crate::database::sqlite) async fn relocate_media_files_impl(
        &self,
        moves: &[(i64, PathBuf)],
    ) -> Result<usize> {
        if moves.is_empty() {
            return Ok(0);
        }
        let moves = moves
            .iter()
            .map(|(id, path)| Ok((*id, Self::canonical_string(path)?)))
            .collect::<Result<Vec<_>>>()?;
        let updated_at = time_to_seconds(SystemTime::now());

        self.transact(move |transaction| {
            let mut delta = DirectoryDelta::new();
            let mut moved = 0usize;
            {
                let mut displaced = transaction.prepare_cached(
                    "SELECT id, path, mime_family FROM media_files WHERE path = ?1 AND id != ?2",
                )?;
                let mut remove_displaced =
                    transaction.prepare_cached("DELETE FROM media_files WHERE id = ?")?;
                let mut relocate = transaction.prepare_cached(
                    "UPDATE media_files                      SET path = ?1, parent_path = ?2, filename = ?3, updated_at_secs = ?4                      WHERE id = ?5                      RETURNING mime_family",
                )?;
                let mut previous = transaction
                    .prepare_cached("SELECT path, mime_family FROM media_files WHERE id = ?")?;

                for (id, path) in &moves {
                    if let Some((displaced_id, displaced_path, displaced_family)) = displaced
                        .query_row(rusqlite::params![path, id], |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                            ))
                        })
                        .optional()?
                    {
                        remove_displaced.execute([displaced_id])?;
                        delta.record(&displaced_path, &displaced_family, -1);
                    }
                    let Some((old_path, family)) = previous
                        .query_row([id], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                        })
                        .optional()?
                    else {
                        continue;
                    };
                    let parent = SqliteDatabase::parent_directory(path).unwrap_or_default();
                    let filename = path
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or(path.as_str())
                        .to_owned();
                    let mut rows =
                        relocate.query(rusqlite::params![path, parent, filename, updated_at, id])?;
                    if rows.next()?.is_some() {
                        delta.record(&old_path, &family, -1);
                        delta.record(path, &family, 1);
                        moved += 1;
                    }
                }
            }
            delta.apply(transaction)?;
            Ok(moved)
        })
        .await
    }

    pub(in crate::database::sqlite) async fn bulk_remove_media_files_impl(
        &self,
        paths: &[PathBuf],
    ) -> Result<usize> {
        if paths.is_empty() {
            return Ok(0);
        }
        let canonical = paths
            .iter()
            .map(|path| Self::canonical_string(path))
            .collect::<Result<Vec<_>>>()?;

        self.transact(move |transaction| {
            let mut delta = DirectoryDelta::new();
            let mut removed = 0;
            {
                let mut statement = transaction.prepare_cached(
                    "DELETE FROM media_files WHERE path = ? RETURNING path, mime_family",
                )?;
                for path in &canonical {
                    let mut rows = statement.query([path])?;
                    while let Some(row) = rows.next()? {
                        delta.record(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?, -1);
                        removed += 1;
                    }
                }
            }
            delta.apply(transaction)?;
            Ok(removed)
        })
        .await
    }

    pub(in crate::database::sqlite) async fn remove_media_under_path_impl(
        &self,
        path: &Path,
    ) -> Result<RemovalSummary> {
        let prefix = Self::canonical_string(path)?;

        self.transact(move |transaction| {
            let (start, end) = SqliteDatabase::subtree_range(&prefix);
            let mut summary = RemovalSummary::default();
            let mut delta = DirectoryDelta::new();
            let mut parents = HashSet::new();

            {
                // The path itself may name a file rather than a directory, so
                // both the exact match and the subtree are removed.
                let mut statement = transaction.prepare_cached(
                    "DELETE FROM media_files \
                     WHERE path = ?1 OR (path >= ?2 AND path < ?3) \
                     RETURNING path, mime_type, mime_family",
                )?;
                let mut rows = statement.query(rusqlite::params![&prefix, &start, &end])?;
                while let Some(row) = rows.next()? {
                    let removed_path: String = row.get(0)?;
                    let mime_type: String = row.get(1)?;
                    let family: String = row.get(2)?;
                    if let Some(parent) = Path::new(&removed_path).parent() {
                        parents.insert(parent.to_path_buf());
                    }
                    summary
                        .mime_families
                        .insert(format!("{}/", SqliteDatabase::mime_family(&mime_type)));
                    delta.record(&removed_path, &family, -1);
                    summary.removed_files += 1;
                }
            }

            delta.apply(transaction)?;

            // Directory rows can outlive their files if a previous run was
            // interrupted; clearing the subtree keeps browsing free of empty
            // containers either way.
            let pruned = transaction.execute(
                "DELETE FROM directories WHERE path = ?1 OR (path >= ?2 AND path < ?3)",
                rusqlite::params![&prefix, &start, &end],
            )?;
            if pruned > 0 {
                if let Some(parent) = Path::new(&prefix).parent() {
                    parents.insert(parent.to_path_buf());
                }
            }
            prune(transaction)?;

            summary.affected_parents = parents.into_iter().collect();
            summary.affected_parents.sort();
            Ok(summary)
        })
        .await
    }

    /// Delete every record whose path is not in `surviving`.
    ///
    /// The comparison happens inside the database against a temporary table
    /// rather than by loading every path into the process, which is what makes
    /// this affordable on a large library.
    pub(in crate::database::sqlite) async fn cleanup_missing_impl(
        &self,
        surviving: Vec<String>,
    ) -> Result<usize> {
        self.transact(move |transaction| {
            transaction.execute_batch(
                "CREATE TEMP TABLE IF NOT EXISTS surviving_paths (path TEXT PRIMARY KEY);
                 DELETE FROM surviving_paths;",
            )?;
            {
                let mut insert = transaction.prepare_cached(
                    "INSERT OR IGNORE INTO surviving_paths (path) VALUES (?)",
                )?;
                for path in &surviving {
                    insert.execute([path])?;
                }
            }

            let mut delta = DirectoryDelta::new();
            let mut removed = 0;
            {
                let mut statement = transaction.prepare(
                    "DELETE FROM media_files \
                     WHERE path NOT IN (SELECT path FROM surviving_paths) \
                     RETURNING path, mime_family",
                )?;
                let mut rows = statement.query([])?;
                while let Some(row) = rows.next()? {
                    delta.record(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?, -1);
                    removed += 1;
                }
            }
            delta.apply(transaction)?;
            transaction.execute_batch("DELETE FROM surviving_paths")?;
            Ok(removed)
        })
        .await
    }
}
