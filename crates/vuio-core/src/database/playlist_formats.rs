use anyhow::{anyhow, Result};
use std::borrow::Cow;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tracing::{debug, warn};

use crate::database::{DatabaseManager, MediaFile, Playlist};
use crate::platform::filesystem::index_form;

/// Supported playlist file formats
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::upper_case_acronyms)]
pub enum PlaylistFormat {
    M3U,
    PLS,
}

impl PlaylistFormat {
    /// Get the file extension for this format
    pub fn extension(&self) -> &'static str {
        match self {
            PlaylistFormat::M3U => "m3u",
            PlaylistFormat::PLS => "pls",
        }
    }

    /// Detect format from file extension
    pub fn from_extension(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_lowercase().as_str() {
            "m3u" | "m3u8" => Some(PlaylistFormat::M3U),
            "pls" => Some(PlaylistFormat::PLS),
            _ => None,
        }
    }
}

/// Playlist file import/export functionality
pub struct PlaylistFileManager;

impl PlaylistFileManager {
    /// Import a playlist from a file
    pub async fn import_playlist<D: DatabaseManager + ?Sized>(
        database: &D,
        file_path: &Path,
        playlist_name: Option<String>,
    ) -> Result<i64> {
        let format = PlaylistFormat::from_extension(file_path).ok_or_else(|| {
            anyhow!(
                "Unsupported playlist format for file: {}",
                file_path.display()
            )
        })?;

        let file_content = fs::read_to_string(file_path)?;
        let playlist_name = playlist_name.unwrap_or_else(|| {
            file_path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        });

        let base_dir = file_path.parent().unwrap_or_else(|| Path::new(""));
        let source_path = crate::platform::filesystem::create_platform_path_normalizer()
            .to_canonical(file_path)
            .unwrap_or_else(|_| file_path.to_string_lossy().to_string());

        let playlist_id = match format {
            PlaylistFormat::M3U => {
                Self::import_m3u(
                    database,
                    &file_content,
                    &playlist_name,
                    base_dir,
                    &source_path,
                )
                .await
            }
            PlaylistFormat::PLS => {
                Self::import_pls(
                    database,
                    &file_content,
                    &playlist_name,
                    base_dir,
                    &source_path,
                )
                .await
            }
        }?;
        Ok(playlist_id)
    }

    /// Export a playlist to a file
    pub async fn export_playlist<D: DatabaseManager + ?Sized>(
        database: &D,
        playlist_id: i64,
        output_path: &Path,
        format: PlaylistFormat,
    ) -> Result<()> {
        let playlist = database
            .get_playlist(playlist_id)
            .await?
            .ok_or_else(|| anyhow!("Playlist with ID {} not found", playlist_id))?;

        let tracks = database.get_playlist_tracks(playlist_id).await?;

        match format {
            PlaylistFormat::M3U => Self::export_m3u(&playlist, &tracks, output_path).await,
            PlaylistFormat::PLS => Self::export_pls(&playlist, &tracks, output_path).await,
        }
    }

    /// Import M3U playlist format
    async fn import_m3u<D: DatabaseManager + ?Sized>(
        database: &D,
        content: &str,
        playlist_name: &str,
        base_dir: &Path,
        source_path: &str,
    ) -> Result<i64> {
        debug!("Importing M3U playlist: {}", playlist_name);

        // Collect all track paths first
        let mut track_paths = Vec::new();
        let mut lines = content.lines();
        while let Some(line) = lines.next() {
            let line = line.trim();

            // Skip empty lines and comments (except #EXTINF)
            if line.is_empty() || (line.starts_with('#') && !line.starts_with("#EXTINF")) {
                continue;
            }

            // Handle extended M3U format
            if line.starts_with("#EXTINF") {
                // Next line should be the file path
                if let Some(file_path_str) = lines.next() {
                    let file_path_str = file_path_str.trim();
                    track_paths.push(resolve_playlist_entry(base_dir, file_path_str));
                }
            } else if !line.starts_with('#') {
                // Simple M3U format - just file paths
                track_paths.push(resolve_playlist_entry(base_dir, line));
            }
        }

        // Create list of (path, position) pairs
        let file_paths_with_positions: Vec<(String, u32)> = track_paths
            .into_iter()
            .enumerate()
            .map(|(index, path)| (path, index as u32))
            .collect();

        // Add all tracks to playlist in batch operation
        let media_entries =
            Self::resolve_playlist_tracks(database, &file_paths_with_positions, Some(source_path))
                .await?;
        let playlist_id = database
            .replace_playlist_from_source(Path::new(source_path), playlist_name, &media_entries)
            .await?;

        debug!(
            "Imported {} tracks to playlist '{}'",
            media_entries.len(),
            playlist_name
        );
        Ok(playlist_id)
    }

    /// Import PLS playlist format
    async fn import_pls<D: DatabaseManager + ?Sized>(
        database: &D,
        content: &str,
        playlist_name: &str,
        base_dir: &Path,
        source_path: &str,
    ) -> Result<i64> {
        debug!("Importing PLS playlist: {}", playlist_name);

        let mut tracks: Vec<(u32, String)> = Vec::new();

        for line in content.lines() {
            let line = line.trim();
            if let Some(line) = line.strip_prefix("File") {
                if let Some((key, value)) = line.split_once('=') {
                    // Extract the number from "File1", "File2", etc.
                    if let Ok(track_num) = key.parse::<u32>() {
                        tracks.push((track_num, resolve_playlist_entry(base_dir, value.trim())));
                    }
                }
            }
        }

        // Sort tracks by number to maintain order
        tracks.sort_by_key(|(num, _)| *num);

        // Create list of (path, position) pairs for batch operation
        let file_paths_with_positions: Vec<(String, u32)> = tracks
            .into_iter()
            .enumerate()
            .map(|(index, (_, file_path))| (file_path, index as u32))
            .collect();

        // Add all tracks to playlist in batch operation
        let media_entries =
            Self::resolve_playlist_tracks(database, &file_paths_with_positions, Some(source_path))
                .await?;
        let playlist_id = database
            .replace_playlist_from_source(Path::new(source_path), playlist_name, &media_entries)
            .await?;

        debug!(
            "Imported {} tracks to playlist '{}'",
            media_entries.len(),
            playlist_name
        );
        Ok(playlist_id)
    }

    /// Export playlist to M3U format
    async fn export_m3u(
        playlist: &Playlist,
        tracks: &[MediaFile],
        output_path: &Path,
    ) -> Result<()> {
        debug!(
            "Exporting playlist '{}' to M3U format: {}",
            playlist.name,
            output_path.display()
        );

        let mut file = fs::File::create(output_path)?;

        // Write M3U header
        writeln!(file, "#EXTM3U")?;

        for track in tracks {
            // Write extended info if available
            let duration = track.duration.map(|d| d.as_secs() as i32).unwrap_or(-1);

            let title = track
                .title
                .as_deref()
                .or(track.filename.strip_suffix(&format!(
                    ".{}",
                    track
                        .path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .unwrap_or("")
                )))
                .unwrap_or(&track.filename);

            let artist = track.artist.as_deref().unwrap_or("Unknown Artist");

            writeln!(file, "#EXTINF:{},{} - {}", duration, artist, title)?;
            writeln!(file, "{}", track.path.display())?;
        }

        debug!("Successfully exported {} tracks to M3U", tracks.len());
        Ok(())
    }

    /// Export playlist to PLS format
    async fn export_pls(
        playlist: &Playlist,
        tracks: &[MediaFile],
        output_path: &Path,
    ) -> Result<()> {
        debug!(
            "Exporting playlist '{}' to PLS format: {}",
            playlist.name,
            output_path.display()
        );

        let mut file = fs::File::create(output_path)?;

        // Write PLS header
        writeln!(file, "[playlist]")?;
        writeln!(file, "NumberOfEntries={}", tracks.len())?;
        writeln!(file)?;

        for (i, track) in tracks.iter().enumerate() {
            let track_num = i + 1;

            writeln!(file, "File{}={}", track_num, track.path.display())?;

            if let Some(ref title) = track.title {
                let artist = track.artist.as_deref().unwrap_or("Unknown Artist");
                writeln!(file, "Title{}={} - {}", track_num, artist, title)?;
            } else {
                writeln!(file, "Title{}={}", track_num, track.filename)?;
            }

            if let Some(duration) = track.duration {
                writeln!(file, "Length{}={}", track_num, duration.as_secs())?;
            } else {
                writeln!(file, "Length{}=-1", track_num)?;
            }

            writeln!(file)?;
        }

        writeln!(file, "Version=2")?;

        debug!("Successfully exported {} tracks to PLS", tracks.len());
        Ok(())
    }

    /// Add tracks to playlist by file paths using batch operations
    async fn resolve_playlist_tracks<D: DatabaseManager + ?Sized>(
        database: &D,
        file_paths_with_positions: &[(String, u32)],
        source_path: Option<&str>,
    ) -> Result<Vec<(i64, u32)>> {
        let mut media_file_entries = Vec::new();
        // Only IDs survive resolution. Do not retain the full metadata and
        // duplicate paths for every entry of a library-sized playlist at once.
        for entries in file_paths_with_positions.chunks(512) {
            let paths: Vec<PathBuf> = entries
                .iter()
                .map(|(path_str, _)| PathBuf::from(path_str))
                .collect();
            let media_files = database.get_files_by_paths(&paths).await?;
            let mut path_to_file = std::collections::HashMap::new();
            for media_file in media_files {
                if let Some(file_id) = media_file.id {
                    path_to_file.insert(media_file.path, file_id);
                }
            }

            // Streams need no local file. Previously materialized URLs are
            // found by the next batch too, including duplicates across batches.
            for (location, _) in entries {
                if !is_http_stream(location) {
                    continue;
                }
                let path = PathBuf::from(location);
                if path_to_file.contains_key(&path) {
                    continue;
                }

                let mut stream = MediaFile::new(path.clone(), 0, "audio/radio".to_string());
                stream.title = Some(location.clone());
                stream.album = source_path.map(str::to_owned);
                let file_id = database.store_media_file(&stream).await?;
                path_to_file.insert(path, file_id);
            }

            for (file_path_str, position) in entries {
                let file_path = Path::new(file_path_str);
                // Records come back under their stored path, which on Windows is
                // not the case the playlist or the disk uses. URLs are stored as is.
                let stored_path = if is_http_stream(file_path_str) {
                    Cow::Borrowed(file_path)
                } else {
                    index_form(file_path)
                };
                if let Some(&file_id) = path_to_file.get(&*stored_path) {
                    media_file_entries.push((file_id, *position));
                } else {
                    warn!("File not found in media database: {}", file_path.display());
                }
            }
        }

        Ok(media_file_entries)
    }

    /// Scan a directory for playlist files and import them
    pub async fn scan_and_import_playlists<D: DatabaseManager + ?Sized>(
        database: &D,
        directory: &Path,
    ) -> Result<Vec<i64>> {
        debug!(
            "Scanning directory for playlist files: {}",
            directory.display()
        );

        let mut imported_playlists = Vec::new();

        if !directory.is_dir() {
            return Err(anyhow!("Path is not a directory: {}", directory.display()));
        }

        let entries = fs::read_dir(directory)?;

        for entry in entries {
            let entry = entry?;
            let path = entry.path();

            if path.is_file() {
                if let Some(_format) = PlaylistFormat::from_extension(&path) {
                    if is_radio_playlist_path(&path) {
                        if let Err(e) = Self::import_radio_playlist(database, &path).await {
                            warn!("Failed to import radio playlist {}: {}", path.display(), e);
                        }
                    } else {
                        match Self::import_playlist(database, &path, None).await {
                            Ok(playlist_id) => {
                                debug!("Successfully imported playlist: {}", path.display());
                                imported_playlists.push(playlist_id);
                            }
                            Err(e) => {
                                warn!("Failed to import playlist {}: {}", path.display(), e);
                            }
                        }
                    }
                }
            }
        }

        debug!(
            "Imported {} playlists from directory",
            imported_playlists.len()
        );
        Ok(imported_playlists)
    }

    /// Recursively scan a directory tree for playlist files and import them
    pub async fn scan_and_import_playlists_recursive<D: DatabaseManager + ?Sized>(
        database: &D,
        directory: &Path,
    ) -> Result<Vec<i64>> {
        use tracing::info;

        info!(
            "Recursively scanning for playlist files: {}",
            directory.display()
        );

        let mut imported_playlists = Vec::new();
        let mut dirs_to_scan = vec![directory.to_path_buf()];

        while let Some(current_dir) = dirs_to_scan.pop() {
            if !current_dir.is_dir() {
                continue;
            }

            let mut entries = match tokio::fs::read_dir(&current_dir).await {
                Ok(entries) => entries,
                Err(e) => {
                    warn!("Failed to read directory {}: {}", current_dir.display(), e);
                    continue;
                }
            };

            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();

                if path.is_dir() {
                    // Skip hidden directories
                    if path
                        .file_name()
                        .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
                    {
                        dirs_to_scan.push(path);
                    }
                } else if path.is_file() && PlaylistFormat::from_extension(&path).is_some() {
                    if is_radio_playlist_path(&path) {
                        if let Err(e) = Self::import_radio_playlist(database, &path).await {
                            warn!("Failed to import radio playlist {}: {}", path.display(), e);
                        }
                    } else {
                        match Self::import_playlist(database, &path, None).await {
                            Ok(playlist_id) => {
                                debug!("Imported playlist: {}", path.display());
                                imported_playlists.push(playlist_id);
                            }
                            Err(e) => {
                                warn!("Failed to import playlist {}: {}", path.display(), e);
                            }
                        }
                    }
                }
            }
        }

        info!(
            "Imported {} playlists from directory tree",
            imported_playlists.len()
        );
        Ok(imported_playlists)
    }

    /// Import a radio playlist (e.g. under /radio/ folder) and index its streams as virtual files.
    pub async fn import_radio_playlist<D: DatabaseManager + ?Sized>(
        database: &D,
        file_path: &Path,
    ) -> Result<()> {
        use futures_util::StreamExt;

        let format = PlaylistFormat::from_extension(file_path).ok_or_else(|| {
            anyhow!(
                "Unsupported playlist format for file: {}",
                file_path.display()
            )
        })?;

        let file_content = fs::read_to_string(file_path)?;
        let playlist_path_str = crate::platform::filesystem::create_platform_path_normalizer()
            .to_canonical(file_path)
            .unwrap_or_else(|_| file_path.to_string_lossy().to_string());

        let mut stations = Vec::new();
        match format {
            PlaylistFormat::M3U => {
                let lines: Vec<&str> = file_content.lines().collect();
                let mut i = 0;
                while i < lines.len() {
                    let line = lines[i].trim();
                    if line.starts_with("#EXTINF") {
                        let name = if let Some((_, name)) = line.split_once(',') {
                            name.trim().to_string()
                        } else {
                            "Unknown Radio".to_string()
                        };

                        i += 1;
                        if i < lines.len() {
                            let url = lines[i].trim().to_string();
                            if is_http_stream(&url) {
                                stations.push((name, url));
                            }
                        }
                    } else if !line.starts_with('#') && !line.is_empty() && is_http_stream(line) {
                        stations.push((line.to_string(), line.to_string()));
                    }
                    i += 1;
                }
            }
            PlaylistFormat::PLS => {
                let mut urls = std::collections::HashMap::new();
                let mut titles = std::collections::HashMap::new();

                for line in file_content.lines() {
                    let line = line.trim();
                    if let Some(line) = line.strip_prefix("File") {
                        if let Some((number, value)) = line.split_once('=') {
                            if let Ok(num) = number.parse::<u32>() {
                                let val = value.trim().to_string();
                                if is_http_stream(&val) {
                                    urls.insert(num, val);
                                }
                            }
                        }
                    } else if let Some(line) = line.strip_prefix("Title") {
                        if let Some((number, value)) = line.split_once('=') {
                            if let Ok(num) = number.parse::<u32>() {
                                let val = value.trim().to_string();
                                titles.insert(num, val);
                            }
                        }
                    }
                }

                for (num, url) in urls {
                    let name = titles.remove(&num).unwrap_or_else(|| url.clone());
                    stations.push((name, url));
                }
            }
        }

        // Discover old derived records, propagating storage corruption rather
        // than silently committing a partial replacement.
        let mut old_paths = Vec::new();
        let mut stream = database.stream_all_media_files();
        while let Some(res) = stream.next().await {
            let file = res?;
            if file.mime_type == "audio/radio" && file.album.as_deref() == Some(&playlist_path_str)
            {
                old_paths.push(file.path.clone());
            }
        }
        drop(stream);

        // Materialize the complete new set first and commit it in one database
        // transaction. Stale records are removed only after that succeeds.
        let mut new_files = Vec::with_capacity(stations.len());
        let mut new_paths = std::collections::HashSet::with_capacity(stations.len());
        for (name, url) in stations {
            let path = PathBuf::from(&url);
            new_paths.insert(path.clone());
            if let Some(existing_file) = database.get_file_by_path(&path).await? {
                let mut file = existing_file;
                file.filename = name.clone();
                file.title = Some(name);
                file.album = Some(playlist_path_str.clone());
                new_files.push(file);
            } else {
                let mut file = MediaFile::new(path, 0, "audio/radio".to_string());
                file.filename = name.clone();
                file.title = Some(name);
                file.album = Some(playlist_path_str.clone());
                new_files.push(file);
            }
        }
        database.bulk_store_media_files(&new_files).await?;
        let stale_paths = old_paths
            .into_iter()
            .filter(|path| !new_paths.contains(path))
            .collect::<Vec<_>>();
        if !stale_paths.is_empty() {
            database.bulk_remove_media_files(&stale_paths).await?;
        }

        Ok(())
    }

    /// Get the appropriate file extension for a playlist export
    pub fn get_output_filename(playlist_name: &str, format: PlaylistFormat) -> String {
        // Sanitize the playlist name for use as filename
        let safe_name = playlist_name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
            .trim()
            .replace("  ", " ");

        format!("{}.{}", safe_name, format.extension())
    }
}

fn is_http_stream(location: &str) -> bool {
    let location = location.trim();
    location
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"))
        || location
            .get(..8)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
}

fn is_radio_playlist_path(path: &Path) -> bool {
    path.parent().is_some_and(|parent| {
        parent.components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("radio"))
        })
    })
}

fn resolve_playlist_entry(base_dir: &Path, entry: &str) -> String {
    let entry = entry.trim();
    if is_http_stream(entry) {
        entry.to_string()
    } else {
        resolve_playlist_path(base_dir, entry)
            .to_string_lossy()
            .into_owned()
    }
}

/// Resolve a relative playlist path to absolute
fn resolve_playlist_path(base_dir: &Path, track_path_str: &str) -> PathBuf {
    let raw_path = PathBuf::from(track_path_str.replace('\\', "/"));
    let absolute_path = if raw_path.is_absolute() {
        raw_path
    } else {
        base_dir.join(raw_path)
    };

    if let Ok(canonical) = std::fs::canonicalize(&absolute_path) {
        canonical
    } else {
        let mut components = Vec::new();
        for component in absolute_path.components() {
            match component {
                std::path::Component::ParentDir => {
                    components.pop();
                }
                std::path::Component::CurDir => {}
                c => components.push(c),
            }
        }
        components.iter().collect()
    }
}

#[cfg(test)]
mod tests;
