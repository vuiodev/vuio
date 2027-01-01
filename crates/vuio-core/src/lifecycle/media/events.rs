use super::super::*;

/// Increment the content update ID to notify DLNA clients of changes
pub(in crate::lifecycle) async fn increment_content_update_id<D: DatabaseManager + 'static>(
    app_state: &AppState<D>,
) {
    crate::web::eventing::publish_content_change(app_state).await;
}

/// Atomic application statistics for monitoring
#[derive(Debug)]
pub struct ApplicationStats {
    files_processed: AtomicU64,
    directories_scanned: AtomicU64,
    events_handled: AtomicU64,
    errors_encountered: AtomicU64,
    last_activity: AtomicU64,
}

impl ApplicationStats {
    pub fn new() -> Self {
        let initial_secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Self {
            files_processed: AtomicU64::new(0),
            directories_scanned: AtomicU64::new(0),
            events_handled: AtomicU64::new(0),
            errors_encountered: AtomicU64::new(0),
            last_activity: AtomicU64::new(initial_secs),
        }
    }

    fn update_last_activity(&self) {
        let secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.last_activity.store(secs, Ordering::Relaxed);
    }

    fn record_files_processed(&self, count: u64) {
        self.files_processed.fetch_add(count, Ordering::Relaxed);
        self.update_last_activity();
    }

    fn record_directory_scanned(&self) {
        self.directories_scanned.fetch_add(1, Ordering::Relaxed);
        self.update_last_activity();
    }

    fn record_event_handled(&self) {
        self.events_handled.fetch_add(1, Ordering::Relaxed);
        self.update_last_activity();
    }

    fn record_error(&self) {
        self.errors_encountered.fetch_add(1, Ordering::Relaxed);
        self.update_last_activity();
    }

    pub fn snapshot(&self) -> (u64, u64, u64, u64, SystemTime) {
        let last_secs = self.last_activity.load(Ordering::Relaxed);
        let last_activity = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(last_secs);
        (
            self.files_processed.load(Ordering::Relaxed),
            self.directories_scanned.load(Ordering::Relaxed),
            self.events_handled.load(Ordering::Relaxed),
            self.errors_encountered.load(Ordering::Relaxed),
            last_activity,
        )
    }
}

impl Default for ApplicationStats {
    fn default() -> Self {
        Self::new()
    }
}

/// Recompute subtitle availability for the media files a subtitle change can
/// affect, using the same discovery the scanner uses. Handles names, language
/// tags, subtitle subfolders and batches of multiple sidecars without touching
/// any other column on the media row.
pub(in crate::lifecycle) async fn refresh_subtitles_for_path<D: DatabaseManager + 'static>(
    path: &std::path::Path,
    is_directory: bool,
    app_state: &AppState<D>,
) -> anyhow::Result<bool> {
    let directories = media::subtitles::media_directories_for_subtitle_path(path, is_directory);
    let mut to_enable = Vec::new();
    let mut to_disable = Vec::new();
    for affected in directories {
        // Event paths can use the uncanonicalised spelling (`/var` against
        // `/private/var` on macOS); the rows are stored under the canonical one.
        let directory = tokio::fs::canonicalize(&affected.path)
            .await
            .unwrap_or(affected.path);
        let catalog = media::subtitles::DirectorySubtitles::load(&directory).await;
        if affected.requires_single_media && !catalog.has_single_root_media() {
            continue;
        }
        let Ok(files) = app_state.database.get_files_in_directory(&directory).await else {
            continue;
        };
        if files.is_empty() {
            continue;
        }
        for file in files {
            let Some(id) = file.id else {
                continue;
            };
            let available = catalog.has_subtitles(&file.path);
            if file.subtitle_available != available {
                if available {
                    to_enable.push(id);
                } else {
                    to_disable.push(id);
                }
            }
        }
    }
    let mut changed = false;
    if !to_enable.is_empty() {
        changed |= app_state
            .database
            .set_subtitle_available(&to_enable, true)
            .await?
            > 0;
    }
    if !to_disable.is_empty() {
        changed |= app_state
            .database
            .set_subtitle_available(&to_disable, false)
            .await?
            > 0;
    }
    if !changed {
        return Ok(false);
    }
    increment_content_update_id(app_state).await;
    Ok(true)
}

/// Upsert a supported media path, read the way the scanner reads one.
///
/// Through the scanner rather than by hand: a record built from `stat` alone
/// has no tags, no duration, no codec and no subtitle flag, and it commits a
/// fingerprint at the current `tags_version` — so the next scan sees a record
/// that has already been read and leaves the gaps in place. `keep` carries the
/// identifier of a record this one replaces, which is what makes a rename an
/// update of that row rather than a delete and a fresh insert; the row's
/// playlist entries and scraped metadata hang off the identifier.
pub(in crate::lifecycle) async fn index_media_file_path<D: DatabaseManager + 'static>(
    database: &Arc<D>,
    path: &Path,
    keep: Option<i64>,
) -> anyhow::Result<i64> {
    let scanner = media::MediaScanner::with_database(database.clone());
    let mut media_file = scanner.create_media_file_from_path(path).await?;
    media_file.id = keep;

    database
        .bulk_store_media_files(&[media_file])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("media upsert returned no ID for {}", path.display()))
}

/// Rewrite `path`'s `from` prefix as `to`, at a component boundary.
///
/// `None` when `path` is not under `from`, which for a directory rename means
/// a record the prefix query returned for a reason this cannot account for —
/// better left where it is than moved somewhere invented.
fn repoint(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let relative = path.strip_prefix(from).ok()?;
    Some(to.join(relative))
}

pub(in crate::lifecycle) async fn import_changed_playlist<D: DatabaseManager + ?Sized>(
    database: &D,
    path: &Path,
) -> anyhow::Result<()> {
    let is_radio = path.parent().is_some_and(|parent| {
        parent.components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("radio"))
        })
    });
    if is_radio {
        database::playlist_formats::PlaylistFileManager::import_radio_playlist(database, path).await
    } else {
        database.import_playlist_file(path, None).await.map(|_| ())
    }
}

async fn remove_indexed_path<D: DatabaseManager + 'static>(
    path: &Path,
    is_directory: Option<bool>,
    app_state: &AppState<D>,
) -> anyhow::Result<()> {
    let derived_removed = app_state
        .database
        .remove_derived_content_by_source(path)
        .await?;
    let summary = app_state
        .database
        .remove_media_under_path(path)
        .await
        .inspect_err(|_| {
            app_state.lifecycle_stats.record_error();
        })?;
    app_state
        .lifecycle_stats
        .record_files_processed(summary.removed_files as u64);
    info!(
        "Removed {} indexed files and {} derived items below deleted path {}",
        summary.removed_files,
        derived_removed,
        path.display()
    );
    // Directory events also retire cached listings when the rows are already gone.
    if is_directory != Some(false) || summary.removed_files > 0 || derived_removed > 0 {
        increment_content_update_id(app_state).await;
    }
    Ok(())
}

pub(in crate::lifecycle) async fn handle_file_system_event<D: DatabaseManager + 'static>(
    event: FileSystemEvent,
    app_state: &AppState<D>,
) -> anyhow::Result<()> {
    let database = &app_state.database;
    let stats = &app_state.lifecycle_stats;
    let policies = media::ScanPolicy::policies(&app_state.current_config());

    // Record event handling with atomic counter
    stats.record_event_handled();

    match event {
        FileSystemEvent::Created(path) => {
            let policy = media::ScanPolicy::for_path(&policies, &path).cloned();
            let Some(policy) = policy else {
                return Ok(());
            };
            if media::subtitles::is_subtitle_path(&path) {
                refresh_subtitles_for_path(&path, false, app_state).await?;
                return Ok(());
            }
            // Check if this is a directory or a file
            if path.is_dir() {
                refresh_subtitles_for_path(&path, true, app_state).await?;
                if !policy.recursive || path == policy.root {
                    return Ok(());
                }
                info!("Directory created: {}", path.display());

                // Scan the new directory for media files using bulk operations
                let scanner = media::MediaScanner::with_database(database.clone());
                match scanner
                    .scan_directory_recursive_with_policy(&policy.for_subtree(&path))
                    .await
                {
                    Ok(scan_result) => {
                        info!(
                            "Scanned new directory {}: {}",
                            path.display(),
                            scan_result.summary()
                        );

                        // Files are already stored in database by the scanner using bulk operations

                        // Record atomic statistics
                        stats.record_directory_scanned();
                        stats.record_files_processed(scan_result.new as u64);

                        info!("Added {} media files from new directory using bulk operations: {}",
                              scan_result.new, path.display());

                        // Increment update ID to notify DLNA clients
                        if scan_result.new > 0 {
                            increment_content_update_id(app_state).await;
                        }
                    }
                    Err(e) => {
                        error!("Failed to scan new directory {}: {}", path.display(), e);
                    }
                }
            } else {
                // Handle individual media file creation using bulk operations (single-item batch)
                info!("Media file created: {}", path.display());

                if policy.allows_playlist(&path) {
                    import_changed_playlist(database.as_ref(), &path).await?;
                    increment_content_update_id(app_state).await;
                    return Ok(());
                }
                if !policy.allows_media(&path) {
                    debug!("Not a supported media file, ignoring: {}", path.display());
                    return Ok(());
                }

                index_media_file_path(database, &path, None).await?;

                // Record atomic statistics
                stats.record_files_processed(1);

                info!("Added new media file to database: {}", path.display());

                // Increment update ID to notify DLNA clients
                increment_content_update_id(app_state).await;
            }
        }

        FileSystemEvent::Modified(path) => {
            let policy = media::ScanPolicy::for_path(&policies, &path).cloned();
            let Some(policy) = policy else {
                return Ok(());
            };
            if media::subtitles::is_subtitle_path(&path) {
                refresh_subtitles_for_path(&path, false, app_state).await?;
                return Ok(());
            }
            info!("Media file modified: {}", path.display());

            if policy.allows_playlist(&path) {
                import_changed_playlist(database.as_ref(), &path).await?;
                increment_content_update_id(app_state).await;
                return Ok(());
            }
            if !policy.allows_media(&path) {
                debug!("Not a supported media file, ignoring: {}", path.display());
                return Ok(());
            }

            // A downloader or platform backend may report only Modify/CloseWrite,
            // without a preceding Create. Upsert missing paths so those event
            // shapes cannot leave a completed download absent from the database.
            if let Some(existing_file) = database.get_file_by_path(&path).await? {
                // Re-read the file, rather than copying its new size and mtime
                // onto the old record. Committing a fresh fingerprint beside
                // stale tags is the worst of both: the next scan compares that
                // fingerprint against the file, finds them in step, and never
                // looks again — so re-tagged music and a re-encoded film kept
                // their old artist, duration and codec for good. Keeping the
                // identifier makes this an update of the existing row.
                index_media_file_path(database, &path, existing_file.id).await?;

                // Record atomic statistics
                stats.record_files_processed(1);

                info!("Updated media file in database: {}", path.display());

                // Increment update ID to notify DLNA clients
                increment_content_update_id(app_state).await;
            } else if path.is_file() {
                index_media_file_path(database, &path, None).await?;
                stats.record_files_processed(1);
                info!(
                    "Indexed media file first observed through a modification event: {}",
                    path.display()
                );
                increment_content_update_id(app_state).await;
            } else {
                debug!(
                    "Modified media path disappeared before it could be indexed: {}",
                    path.display()
                );
            }
        }

        FileSystemEvent::Deleted { path, is_directory } => {
            if media::subtitles::is_subtitle_path(&path) {
                refresh_subtitles_for_path(&path, false, app_state).await?;
                return Ok(());
            }
            info!("Path deleted: {}", path.display());
            remove_indexed_path(&path, is_directory, app_state).await?;
            if is_directory != Some(false) {
                refresh_subtitles_for_path(&path, true, app_state).await?;
            }
        }

        FileSystemEvent::Renamed { from, to } => {
            if media::subtitles::is_subtitle_path(&from) || media::subtitles::is_subtitle_path(&to) {
                if media::subtitles::is_subtitle_path(&from) {
                    refresh_subtitles_for_path(&from, false, app_state).await?;
                }
                if media::subtitles::is_subtitle_path(&to) {
                    refresh_subtitles_for_path(&to, false, app_state).await?;
                }
                return Ok(());
            }
            if to.is_dir() {
                refresh_subtitles_for_path(&from, true, app_state).await?;
                refresh_subtitles_for_path(&to, true, app_state).await?;
            }
            info!("Path renamed: {} -> {}", from.display(), to.display());

            // File managers can report moving a folder to Trash as a paired
            // rename. Its destination is outside the library, so the old subtree
            // must be retired just like a deletion, including derived playlists.
            if media::ScanPolicy::for_path(&policies, &from).is_some()
                && media::ScanPolicy::for_path(&policies, &to).is_none()
            {
                remove_indexed_path(&from, None, app_state).await?;
                return Ok(());
            }

            // Check if the destination is a directory or file
            if to.is_dir() {
                let Some(policy) = media::ScanPolicy::for_path(&policies, &to).cloned() else {
                    return Ok(());
                };
                if !policy.recursive || to == policy.root {
                    return Ok(());
                }
                // Handle directory rename using bulk operations
                info!("Directory renamed: {} -> {}", from.display(), to.display());

                // Use efficient path prefix query to find files in the old directory path
                let path_normalizer = create_platform_path_normalizer();
                let canonical_from_prefix = path_normalizer.to_canonical(&from)?;
                let canonical_to_prefix = path_normalizer.to_canonical(&to)?;
                let mut after = None;
                let mut moved = 0;
                loop {
                    // Only paths and ids are needed, one page at a time. A
                    // renamed library must not load all its tags into RAM.
                    let files = database
                        .load_file_fingerprints_under(
                            &canonical_from_prefix,
                            after.as_deref(),
                            1000,
                        )
                        .await?;
                    let Some(last) = files.last() else {
                        break;
                    };
                    after = Some(last.path.to_string_lossy().into_owned());
                    // Move the rows to their new paths, keeping their
                    // identifiers. Removing them and letting the rescan insert
                    // fresh rows would give every file a new identifier, and
                    // playlist entries and scraped metadata cascade off that —
                    // renaming a folder used to empty the playlists that
                    // referenced it. The rescan below then matches these rows
                    // by their new paths and refreshes them in place.
                    let moves: Vec<(i64, PathBuf)> = files
                        .iter()
                        .filter_map(|file| {
                            // Both sides canonical: the stored path is, and
                            // the event's is not — /var against /private/var
                            // would strip nothing at all.
                            Some((
                                file.id,
                                repoint(
                                    &file.path,
                                    Path::new(&canonical_from_prefix),
                                    Path::new(&canonical_to_prefix),
                                )?,
                            ))
                        })
                        .collect();
                    moved += database.relocate_media_files(&moves).await?;
                }
                if moved > 0 {
                    info!("Moved {moved} indexed files with the renamed directory");

                    // Scan the new directory location using bulk operations
                    let scanner = media::MediaScanner::with_database(database.clone());
                    match scanner
                        .scan_directory_recursive_with_policy(&policy.for_subtree(&to))
                        .await
                    {
                        Ok(scan_result) => {
                            info!(
                                "Rescanned renamed directory {}: {}",
                                to.display(),
                                scan_result.summary()
                            );

                            // Files are already stored in database by the scanner using bulk operations

                            // Increment update ID to notify DLNA clients
                            increment_content_update_id(app_state).await;
                        }
                        Err(e) => {
                            error!("Failed to rescan renamed directory {}: {}", to.display(), e);
                        }
                    }
                }
            } else {
                // Handle individual file renames based on both endpoints. Any
                // non-media staging name promoted to any supported media type is
                // a create because the staging source is intentionally unindexed.
                info!("File renamed: {} -> {}", from.display(), to.display());

                let from_playlist = media::ScanPolicy::for_path(&policies, &from)
                    .is_some_and(|policy| policy.allows_playlist(&from));
                let to_playlist = media::ScanPolicy::for_path(&policies, &to)
                    .is_some_and(|policy| policy.allows_playlist(&to));
                if from_playlist || to_playlist {
                    if from_playlist {
                        database.remove_derived_content_by_source(&from).await?;
                    }
                    if to_playlist && to.is_file() {
                        import_changed_playlist(database.as_ref(), &to).await?;
                    }
                    increment_content_update_id(app_state).await;
                    return Ok(());
                }

                let from_media = media::ScanPolicy::for_path(&policies, &from)
                    .is_some_and(|policy| policy.allows_media(&from));
                let to_media = media::ScanPolicy::for_path(&policies, &to)
                    .is_some_and(|policy| policy.allows_media(&to));
                let rename_kind = match (from_media, to_media) {
                    (false, false) => MediaRenameKind::Ignore,
                    (false, true) => MediaRenameKind::Create,
                    (true, false) => MediaRenameKind::Remove,
                    (true, true) => MediaRenameKind::Replace,
                };
                match rename_kind {
                    MediaRenameKind::Ignore => {
                        debug!(
                            "Rename has no supported media endpoint, ignoring: {} -> {}",
                            from.display(),
                            to.display()
                        );
                    }
                    MediaRenameKind::Create => {
                        index_media_file_path(database, &to, None).await?;
                        stats.record_files_processed(1);
                        info!(
                            "Indexed completed media file after download rename: {}",
                            to.display()
                        );
                        increment_content_update_id(app_state).await;
                    }
                    MediaRenameKind::Remove => {
                        let removed = database
                            .bulk_remove_media_files(std::slice::from_ref(&from))
                            .await?;
                        if removed > 0 {
                            stats.record_files_processed(removed as u64);
                            info!(
                                "Removed media file renamed to non-media path: {}",
                                from.display()
                            );
                            increment_content_update_id(app_state).await;
                        } else {
                            debug!("Media rename source was already absent: {}", from.display());
                        }
                    }
                    MediaRenameKind::Replace => {
                        // Move the existing row rather than deleting it and
                        // inserting another. Playlist entries and scraped
                        // metadata hang off the identifier by foreign key, so a
                        // delete cascades them away — an ordinary rename in a
                        // file manager used to cost an album's playlist
                        // membership and everything a scraper had found.
                        let keep = database
                            .get_file_by_path(&from)
                            .await?
                            .and_then(|existing| existing.id);
                        if keep.is_none() {
                            debug!(
                                "Media rename source was absent; destination will still be indexed: {}",
                                from.display()
                            );
                        }
                        index_media_file_path(database, &to, keep).await?;
                        stats.record_files_processed(1);
                        info!("Renamed media file: {} -> {}", from.display(), to.display());
                        increment_content_update_id(app_state).await;
                    }
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, MonitoredDirectoryConfig, ValidationMode};
    use crate::database::sqlite::SqliteDatabase;
    use crate::database::{MediaRepository, PlaylistRepository};
    use crate::watcher::FileSystemEvent;

    /// A server watching `root`, over a fresh database.
    async fn state_watching(root: &Path) -> AppState<SqliteDatabase> {
        let database = Arc::new(
            SqliteDatabase::new(root.join(".library.db"))
                .await
                .expect("database"),
        );
        database.initialize().await.expect("schema");

        let mut config = AppConfig::default();
        // AIFF is not in the default extension list, and it is what the fixtures
        // below use: it is the one container these tests can write a real tag
        // into, since the reader in the server only reads.
        config.media.supported_extensions.push("aiff".to_owned());
        config.media.directories = vec![MonitoredDirectoryConfig {
            path: root.to_string_lossy().into_owned(),
            recursive: true,
            case_sensitive: None,
            extensions: None,
            exclude_patterns: None,
            validation_mode: ValidationMode::Skip,
        }];
        let config = Arc::new(config);

        AppState {
            media_directories: Arc::new(tokio::sync::RwLock::new(
                config.media.directories.clone(),
            )),
            unavailable_roots: Arc::new(tokio::sync::RwLock::new(
                std::collections::HashSet::new(),
            )),
            config: config.clone(),
            config_source: Arc::new(Default::default()),
            http_binding: Arc::new(crate::state::HttpBinding::new(8080)),
            live_config: Arc::new(crate::state::LiveConfig::new(config)),
            database,
            auth: Arc::new(crate::web::auth::AuthState::testing()),
            platform_info: Arc::new(
                crate::platform::PlatformInfo::detect().await.expect("platform"),
            ),
            filesystem_manager: Arc::from(
                crate::platform::filesystem::create_platform_filesystem_manager(),
            ),
            content_update_id: Arc::new(std::sync::atomic::AtomicU32::new(1)),
            web_metrics: Arc::new(crate::web::diagnostics::WebHandlerMetrics::new()),
            runtime_diagnostics: Arc::new(
                crate::platform::diagnostics::SystemDiagnosticsSampler::new(),
            ),
            lifecycle_stats: Arc::new(ApplicationStats::new()),
            bookmarks: Arc::new(tokio::sync::Mutex::new(
                crate::runtime_state::BookmarkRegistry::new(
                    crate::runtime_state::BOOKMARK_MAX_ENTRIES,
                ),
            )),
            log_file_path: root.join("vuio.log"),
            browse_cache: Arc::new(tokio::sync::Mutex::new(
                crate::runtime_state::BrowseResponseCache::new(),
            )),
            active_monitors: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            active_casts: Arc::new(tokio::sync::Mutex::new(
                crate::runtime_state::ActiveCastRegistry::new(),
            )),
            #[cfg(feature = "mediainfo")]
            mediainfo_job: Arc::new(tokio::sync::Mutex::new(Default::default())),
            #[cfg(feature = "casting")]
            discovered_tvs: Arc::new(crate::runtime_state::RendererCache::new()),
            upnp_subscriptions: Arc::new(tokio::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            #[cfg(feature = "radio")]
            radio: Arc::new(crate::radio::RadioManager::new()),
            #[cfg(feature = "transcode")]
            transcode: Arc::new(Default::default()),
            cancellation: CancellationToken::new(),
            background_tasks: tokio_util::task::TaskTracker::new(),
        }
    }

    async fn browse_video(state: &AppState<SqliteDatabase>) -> String {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "soapaction",
            axum::http::HeaderValue::from_static(
                "\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\"",
            ),
        );
        headers.insert(
            "user-agent",
            axum::http::HeaderValue::from_static("DLNADOC/1.50 SEC_HHP_[TV]UE40D7000/1.0"),
        );
        let response = crate::web::soap::content_directory_control(
            axum::extract::State(state.clone()),
            None,
            headers,
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>\
             <u:Browse xmlns:u=\"urn:schemas-upnp-org:service:ContentDirectory:1\">\
             <ObjectID>video</ObjectID><BrowseFlag>BrowseDirectChildren</BrowseFlag>\
             <Filter>*</Filter><StartingIndex>0</StartingIndex><RequestedCount>0</RequestedCount>\
             <SortCriteria></SortCriteria></u:Browse></s:Body></s:Envelope>"
                .to_owned(),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        String::from_utf8(
            axum::body::to_bytes(response.into_body(), 128 * 1024)
                .await
                .expect("response body")
                .to_vec(),
        )
        .expect("UTF-8 response")
    }

    #[tokio::test]
    async fn startup_cleanup_retires_tv_responses_served_before_the_scan() {
        for scan_on_startup in [false, true] {
            let temp = tempfile::TempDir::new().expect("temp dir");
            let root = std::fs::canonicalize(temp.path()).expect("canonical root");
            let state = state_watching(&root).await;
            let mut config = (*state.current_config()).clone();
            config.media.scan_on_startup = scan_on_startup;
            config.media.scan_playlists = false;
            state.live_config.store(Arc::new(config));

            let present = root.join("here.mp4");
            let deleted = root.join("gone.mp4");
            std::fs::write(&present, b"video").expect("present file");
            std::fs::write(&deleted, b"video").expect("deleted file");
            for path in [&present, &deleted] {
                state
                    .database
                    .store_media_file(&database::MediaFile::new(
                        path.clone(),
                        5,
                        "video/mp4".to_owned(),
                    ))
                    .await
                    .expect("index file");
            }
            assert!(browse_video(&state).await.contains("gone.mp4"));
            assert!(!state.browse_cache.lock().await.is_empty());
            std::fs::remove_file(&deleted).expect("delete file while server is offline");

            super::super::scanning::initialize_media_library(&state)
                .await
                .expect("startup scan");

            assert!(state
                .database
                .get_file_by_path(&deleted)
                .await
                .expect("query")
                .is_none());
            assert!(state.browse_cache.lock().await.is_empty());
            assert_eq!(state.content_update_id.load(Ordering::SeqCst), 2);
            let after = browse_video(&state).await;
            assert!(!after.contains("gone.mp4"));
            assert!(after.contains("here.mp4"));
            assert!(after.contains("<TotalMatches>1</TotalMatches>"));
            assert!(after.contains("<UpdateID>2</UpdateID>"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn ticks_without_a_watcher_signal_do_not_scan_the_library() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;
        let mut config = (*state.current_config()).clone();
        config.media.full_rescan_interval_hours = 0;
        config.media.cleanup_deleted_files = true;
        state.live_config.store(Arc::new(config.clone()));

        let present = root.join("here.mp4");
        let deleted = root.join("gone.mp4");
        std::fs::write(&present, b"video").expect("present file");
        std::fs::write(&deleted, b"video").expect("deleted file");
        for path in [&present, &deleted] {
            state
                .database
                .store_media_file(&database::MediaFile::new(
                    path.clone(),
                    5,
                    "video/mp4".to_owned(),
                ))
                .await
                .expect("index file");
        }
        assert!(browse_video(&state).await.contains("gone.mp4"));
        assert!(!state.browse_cache.lock().await.is_empty());

        // The backend never says the file is gone, the way it cannot on a
        // mount whose changes happen on another machine. The watch started
        // after the deletion, so no event can arrive either.
        std::fs::remove_file(&deleted).expect("delete file");
        let watcher = Arc::new(CrossPlatformWatcher::new());
        let cancellation = CancellationToken::new();
        let handle = super::super::monitoring::start_file_monitoring(
            watcher.clone(),
            state.clone(),
            cancellation.clone(),
        )
        .await
        .expect("monitoring")
        .expect("enabled monitoring");
        tokio::task::yield_now().await;
        tokio::time::advance(std::time::Duration::from_secs(600)).await;

        // With no dirty root and no due sweep the tick left the index alone:
        // the probe that validated every indexed path on a schedule kept slow
        // disks awake and hammered network mounts every five minutes, for,
        // almost always, nothing. No publication either, and the cache a TV is
        // reading from stays warm.
        assert!(state
            .database
            .get_file_by_path(&deleted)
            .await
            .expect("query")
            .is_some());
        assert_eq!(state.content_update_id.load(Ordering::SeqCst), 1);
        assert!(!state.browse_cache.lock().await.is_empty());

        // The interval is what schedules anything at all: turning it on
        // reconciles the library at the next due tick, and the bump retires
        // the stale listing a TV had been served.
        config.media.full_rescan_interval_hours = 1;
        state.live_config.store(Arc::new(config));
        tokio::time::advance(std::time::Duration::from_secs(3600)).await;
        let reconciled = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while state.content_update_id.load(Ordering::SeqCst) == 1 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        cancellation.cancel();
        handle.await.expect("monitoring task");
        watcher.stop_watching().await.expect("stop watcher");
        reconciled.expect("a due sweep must reconcile the library");
        assert_eq!(state.content_update_id.load(Ordering::SeqCst), 2);
        assert!(
            state.browse_cache.lock().await.is_empty(),
            "the revision bump must have retired the cached listing"
        );
        let after = browse_video(&state).await;
        assert!(!after.contains("gone.mp4"));
        assert!(after.contains("here.mp4"));
        assert!(after.contains("<TotalMatches>1</TotalMatches>"));
        assert!(after.contains("<UpdateID>2</UpdateID>"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_watcher_signal_reconciles_missing_files_and_notifies_tvs() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;
        let mut config = (*state.current_config()).clone();
        config.media.full_rescan_interval_hours = 0;
        config.media.cleanup_deleted_files = true;
        state.live_config.store(Arc::new(config));

        let present = root.join("here.mp4");
        let deleted = root.join("gone.mp4");
        let deleted_folder = root.join("deleted-folder");
        std::fs::write(&present, b"video").expect("present file");
        std::fs::write(&deleted, b"video").expect("deleted file");
        std::fs::create_dir(&deleted_folder).expect("folder");
        let nested = deleted_folder.join("nested.mp4");
        std::fs::write(&nested, b"video").expect("nested file");
        for path in [&present, &deleted, &nested] {
            state
                .database
                .store_media_file(&database::MediaFile::new(
                    path.clone(),
                    5,
                    "video/mp4".to_owned(),
                ))
                .await
                .expect("index file");
        }
        assert!(browse_video(&state).await.contains("gone.mp4"));

        // Delete before the watcher starts, then make the watch itself report
        // the loss — like a rescan signal or an overflowing queue does. The
        // tick's response is the entire reconciliation story: sweep the root,
        // reconcile the index, and the published change retires every listing
        // a TV holds from before the deletion.
        std::fs::remove_file(&deleted).expect("delete file");
        std::fs::remove_dir_all(&deleted_folder).expect("delete folder");
        let watcher = Arc::new(CrossPlatformWatcher::new());
        watcher.mark_roots_dirty([root.clone()]);
        let cancellation = CancellationToken::new();
        let handle = super::super::monitoring::start_file_monitoring(
            watcher.clone(),
            state.clone(),
            cancellation.clone(),
        )
        .await
        .expect("monitoring")
        .expect("enabled monitoring");
        tokio::task::yield_now().await;
        tokio::time::advance(std::time::Duration::from_secs(300)).await;
        let reconciled = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while state.content_update_id.load(Ordering::SeqCst) == 1 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        cancellation.cancel();
        handle.await.expect("monitoring task");
        watcher.stop_watching().await.expect("stop watcher");
        reconciled.expect("a dirty root must reconcile the library within a tick");
        assert_eq!(state.content_update_id.load(Ordering::SeqCst), 2);
        assert!(
            state.browse_cache.lock().await.is_empty(),
            "the revision bump must have retired the cached listing"
        );

        assert!(state
            .database
            .get_file_by_path(&deleted)
            .await
            .expect("query")
            .is_none());
        assert!(state
            .database
            .get_file_by_path(&nested)
            .await
            .expect("query")
            .is_none());
        assert!(state
            .database
            .get_file_by_path(&present)
            .await
            .expect("query")
            .is_some());
        let after = browse_video(&state).await;
        assert!(!after.contains("gone.mp4"));
        assert!(!after.contains("deleted-folder"));
        assert!(after.contains("here.mp4"));
        assert!(after.contains("<TotalMatches>1</TotalMatches>"));
        assert!(after.contains("<UpdateID>2</UpdateID>"));
    }

    #[tokio::test]
    async fn moving_a_folder_out_of_the_library_removes_its_index_and_publishes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let folder = root.join("films/series");
        std::fs::create_dir_all(&folder).unwrap();
        let state = state_watching(&root).await;
        let file = folder.join("episode.mp4");
        std::fs::write(&file, b"video").unwrap();
        handle_file_system_event(FileSystemEvent::Created(file.clone()), &state)
            .await
            .unwrap();
        let revision = state.content_update_id.load(Ordering::SeqCst);
        let cache_key = crate::state::SoapCacheKey {
            object_id: "2".to_owned(),
            starting_index: 0,
            requested_count: 100,
            client_profile: crate::web::client::DlnaClientProfile::Standard,
            content_update_id: revision,
            browse_epoch: state.browse_cache.lock().await.epoch(),
        };
        state.browse_cache.lock().await.insert(
            cache_key.clone(),
            axum::body::Bytes::from_static(b"old folder listing"),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let now = std::time::Instant::now();
        state.upnp_subscriptions.lock().await.insert(
            "uuid:tv".to_owned(),
            crate::state::UpnpSubscription {
                callback_url: format!("http://{}/events", listener.local_addr().unwrap()),
                peer: "127.0.0.1".parse().unwrap(),
                generation: uuid::Uuid::new_v4(),
                expires_at: now + std::time::Duration::from_secs(60),
                next_sequence: 1,
                consecutive_failures: 0,
                last_notification_at: now.checked_sub(std::time::Duration::from_secs(1)).unwrap(),
                pending_notification: false,
                notification_worker: None,
            },
        );

        let destination = temp.path().join("trash");
        std::fs::rename(root.join("films"), &destination).unwrap();
        handle_file_system_event(
            FileSystemEvent::Renamed {
                from: root.join("films"),
                to: destination,
            },
            &state,
        )
        .await
        .unwrap();

        assert!(state
            .database
            .get_file_by_path(&file)
            .await
            .unwrap()
            .is_none());
        let (directories, files) = state
            .database
            .get_directory_listing(&root, "video/")
            .await
            .unwrap();
        assert!(
            directories.is_empty(),
            "the moved folder must leave the TV browse tree"
        );
        assert!(files.is_empty());
        assert_eq!(
            state.content_update_id.load(Ordering::SeqCst),
            revision.wrapping_add(1)
        );
        assert!(state.browse_cache.lock().await.get(&cache_key).is_none());

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let notification = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            while !String::from_utf8_lossy(&request).contains("</e:propertyset>") {
                let read = stream.read(&mut buffer).await.unwrap();
                assert!(read > 0, "the UPnP notification must have a complete body");
                request.extend_from_slice(&buffer[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8(request).unwrap()
        })
        .await
        .expect("the subscribed TV must receive the deletion revision");
        assert!(notification.starts_with("NOTIFY "));
        assert!(notification.contains(&format!(
            "<SystemUpdateID>{}</SystemUpdateID>",
            revision.wrapping_add(1)
        )));
    }

    /// An AIFF carrying an ID3v2.3 tag: a title, one tag with no column of its
    /// own, and `frames` samples at 44.1 kHz.
    ///
    /// Built by hand because the reader only reads — and because the point is a
    /// file whose embedded metadata changes between two watcher events, which
    /// two separate fixtures would not isolate.
    fn tagged_audio(title: &str, mood: &str, frames: u32) -> Vec<u8> {
        fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + payload.len() + 1);
            out.extend_from_slice(id);
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            out.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                out.push(0); // IFF chunks are word aligned
            }
            out
        }

        let mut body_tag = Vec::new();
        for (id, text) in [(b"TIT2", title), (b"TMOO", mood)] {
            let mut payload = vec![0u8]; // ISO-8859-1 encoding marker
            payload.extend_from_slice(text.as_bytes());
            body_tag.extend_from_slice(id);
            // v2.3 frame sizes are plain big-endian, unlike the synchsafe header.
            body_tag.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            body_tag.extend_from_slice(&[0, 0]); // flags
            body_tag.extend_from_slice(&payload);
        }
        let size = body_tag.len();
        let mut tag = b"ID3".to_vec();
        tag.extend_from_slice(&[3, 0, 0]); // version 2.3, no flags
        tag.extend_from_slice(&[
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ]);
        tag.extend_from_slice(&body_tag);

        // COMM: channels, frame count, bits per sample, then a 10-byte extended
        // float sample rate. 0x400EAC44… is 44100 Hz.
        let mut comm = Vec::new();
        comm.extend_from_slice(&2i16.to_be_bytes());
        comm.extend_from_slice(&frames.to_be_bytes());
        comm.extend_from_slice(&16i16.to_be_bytes());
        comm.extend_from_slice(&[0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]);

        // Real silence, as many frames as COMM claims: the reader takes the
        // duration from what the sound chunk actually holds.
        let mut ssnd = vec![0u8; 8]; // offset and block size
        ssnd.extend(std::iter::repeat_n(0u8, frames as usize * 2 * 2));

        let mut body = b"AIFF".to_vec();
        body.extend(chunk(b"COMM", &comm));
        body.extend(chunk(b"ID3 ", &tag));
        body.extend(chunk(b"SSND", &ssnd));

        let mut file = b"FORM".to_vec();
        file.extend_from_slice(&(body.len() as u32).to_be_bytes());
        file.extend_from_slice(&body);
        file
    }

    /// A file the watcher sees appear has to arrive with everything the scanner
    /// would have given it. Built from `stat` alone it had no title, duration or
    /// subtitle flag — and it committed a fingerprint at the current
    /// `tags_version`, so the next scan saw a record already in step with its
    /// file and never looked inside it.
    // Asserts on what the tag reader found, so it belongs to that feature.
    #[cfg(feature = "metadata")]
    #[tokio::test]
    async fn a_created_file_is_indexed_with_its_metadata() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;

        let track = root.join("song.aiff");
        std::fs::write(&track, tagged_audio("Sixteen Tons", "wry", 44_100)).expect("write track");
        std::fs::write(track.with_extension("srt"), b"1\n").expect("write subtitle");

        handle_file_system_event(FileSystemEvent::Created(track.clone()), &state)
            .await
            .expect("created");

        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert_eq!(indexed.title.as_deref(), Some("Sixteen Tons"));
        assert_eq!(indexed.duration.map(|d| d.as_secs()), Some(1));
        assert!(
            indexed.subtitle_available,
            "the sidecar beside it must be recorded"
        );
        let tags = state
            .database
            .get_media_tags(indexed.id.expect("id"))
            .await
            .expect("tags");
        assert!(
            tags.iter().any(|(key, value)| key == "Mood" && value == "wry"),
            "extra tags belong to the record too, got {tags:?}"
        );
    }

    /// Re-tagging a file has to reach the index. Copying the new size and mtime
    /// onto the old record committed a fresh fingerprint beside stale tags, and
    /// a later scan compared that fingerprint against the file, found them in
    /// step, and left the old title and duration in place for good.
    // Asserts on what the tag reader found, so it belongs to that feature.
    #[cfg(feature = "metadata")]
    #[tokio::test]
    async fn a_modified_file_has_its_metadata_re_read() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;

        let track = root.join("song.aiff");
        std::fs::write(&track, tagged_audio("Before", "wry", 44_100)).expect("write track");
        handle_file_system_event(FileSystemEvent::Created(track.clone()), &state)
            .await
            .expect("created");

        // Re-tagged, and a different length so the record is unambiguously the
        // new file rather than the old one.
        std::fs::write(&track, tagged_audio("After", "brisk", 88_200)).expect("retag track");
        handle_file_system_event(FileSystemEvent::Modified(track.clone()), &state)
            .await
            .expect("modified");

        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert_eq!(indexed.title.as_deref(), Some("After"));
        assert_eq!(indexed.duration.map(|d| d.as_secs()), Some(2));
        let tags = state
            .database
            .get_media_tags(indexed.id.expect("id"))
            .await
            .expect("tags");
        assert!(
            tags.iter().any(|(key, value)| key == "Mood" && value == "brisk"),
            "the new tags replace the old ones, got {tags:?}"
        );
    }

    /// A subtitle appearing says nothing about the media file, so it must not
    /// rewrite the record. It used to: the flag was flipped on a `MediaFile`
    /// read back from the database, whose `extra_tags` are never joined in, and
    /// writing that back deleted every tag the file really had.
    // Asserts on what the tag reader found, so it belongs to that feature.
    #[cfg(feature = "metadata")]
    #[tokio::test]
    async fn a_subtitle_appearing_keeps_the_media_file_s_tags() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;

        let track = root.join("song.aiff");
        std::fs::write(&track, tagged_audio("Sixteen Tons", "wry", 44_100)).expect("write track");
        handle_file_system_event(FileSystemEvent::Created(track.clone()), &state)
            .await
            .expect("created");
        let id = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed")
            .id
            .expect("id");

        let subtitle = track.with_extension("srt");
        std::fs::write(&subtitle, b"1\n").expect("write subtitle");
        handle_file_system_event(FileSystemEvent::Created(subtitle.clone()), &state)
            .await
            .expect("subtitle created");

        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(indexed.subtitle_available);
        assert_eq!(indexed.id, Some(id), "the record itself does not move");
        let tags = state
            .database
            .get_media_tags(id)
            .await
            .expect("tags");
        assert!(
            tags.iter().any(|(key, value)| key == "Mood" && value == "wry"),
            "a sidecar must not take the file's tags with it, got {tags:?}"
        );

        std::fs::remove_file(&subtitle).expect("remove subtitle");
        handle_file_system_event(
            FileSystemEvent::Deleted {
                path: subtitle,
                is_directory: Some(false),
            },
            &state,
        )
        .await
        .expect("subtitle deleted");

        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(!indexed.subtitle_available);
        let tags = state.database.get_media_tags(id).await.expect("tags");
        assert!(
            tags.iter().any(|(key, value)| key == "Mood" && value == "wry"),
            "nor must its removal, got {tags:?}"
        );
    }

    /// Subtitle sidecars in language-tagged names and subtitle subfolders
    /// update the media flag just like `<name>.srt` beside the file, and
    /// deleting one sidecar does not clear the flag while another remains.
    #[tokio::test]
    async fn subtitle_events_in_subfolders_recompute_the_flag() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;

        let track = root.join("episode.aiff");
        std::fs::write(&track, b"audio").expect("write track");
        handle_file_system_event(FileSystemEvent::Created(track.clone()), &state)
            .await
            .expect("created");
        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(!indexed.subtitle_available);

        // A nested sidecar appearing through its directory event.
        let nested = root.join("Subs/English/episode.srt");
        std::fs::create_dir_all(nested.parent().expect("parent")).expect("create subs dir");
        std::fs::write(&nested, b"1\n").expect("write nested subtitle");
        handle_file_system_event(
            FileSystemEvent::Created(root.join("Subs")),
            &state,
        )
        .await
        .expect("subs directory created");
        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(indexed.subtitle_available, "nested sidecar must be found");

        // A second sidecar in the same folder; deleting it leaves the nested
        // one in place, so the flag must stay set.
        let sibling = root.join("episode.es.srt");
        std::fs::write(&sibling, b"1\n").expect("write sibling subtitle");
        handle_file_system_event(FileSystemEvent::Created(sibling.clone()), &state)
            .await
            .expect("sibling created");
        std::fs::remove_file(&sibling).expect("remove sibling");
        handle_file_system_event(
            FileSystemEvent::Deleted {
                path: sibling,
                is_directory: Some(false),
            },
            &state,
        )
        .await
        .expect("sibling deleted");
        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(
            indexed.subtitle_available,
            "another sidecar still exists, so the flag must stay set"
        );

        // Removing the subtitle folder clears it.
        std::fs::remove_dir_all(root.join("Subs")).expect("remove subs tree");
        handle_file_system_event(
            FileSystemEvent::Deleted {
                path: root.join("Subs"),
                is_directory: Some(true),
            },
            &state,
        )
        .await
        .expect("subs directory deleted");
        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(!indexed.subtitle_available);

        // An arbitrary subfolder subtitle in a single-video folder is linked
        // through the single-media fallback too.
        let arbitrary = root.join("Random Folder/English.srt");
        std::fs::create_dir_all(arbitrary.parent().expect("parent")).expect("create subfolder");
        std::fs::write(&arbitrary, b"1\n").expect("write arbitrary subtitle");
        handle_file_system_event(FileSystemEvent::Created(arbitrary.clone()), &state)
            .await
            .expect("arbitrary subtitle created");
        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(
            indexed.subtitle_available,
            "a subtitle in an arbitrary subfolder belongs to the single media file"
        );

        // ASS/SSA sidecars are watched the same way as SRT.
        std::fs::remove_file(&arbitrary).expect("remove arbitrary subtitle");
        handle_file_system_event(
            FileSystemEvent::Deleted {
                path: arbitrary,
                is_directory: Some(false),
            },
            &state,
        )
        .await
        .expect("arbitrary subtitle deleted");
        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(!indexed.subtitle_available);
        let ass = root.join("episode.ass");
        std::fs::write(&ass, b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hi\n")
            .expect("write ass subtitle");
        handle_file_system_event(FileSystemEvent::Created(ass), &state)
            .await
            .expect("ass subtitle created");
        let indexed = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed");
        assert!(indexed.subtitle_available, "ASS sidecar must be detected");
    }

    /// Renaming a file keeps its identifier, so everything that references it
    /// by identifier survives. It used to be a delete and an insert, and
    /// `playlist_entries` and `mediainfo` reference media files with
    /// `ON DELETE CASCADE` — so renaming a track in a file manager silently
    /// emptied the playlists it was in.
    #[tokio::test]
    async fn renaming_a_file_keeps_its_playlist_membership() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;

        let before = root.join("song.aiff");
        std::fs::write(&before, tagged_audio("Sixteen Tons", "wry", 44_100)).expect("write track");
        handle_file_system_event(FileSystemEvent::Created(before.clone()), &state)
            .await
            .expect("created");
        let id = state
            .database
            .get_file_by_path(&before)
            .await
            .expect("query")
            .expect("indexed")
            .id
            .expect("id");

        let playlist = state
            .database
            .create_playlist("Favourites", None)
            .await
            .expect("playlist");
        state
            .database
            .add_to_playlist(playlist, id, None)
            .await
            .expect("add to playlist");

        let after = root.join("renamed.aiff");
        std::fs::rename(&before, &after).expect("rename");
        handle_file_system_event(
            FileSystemEvent::Renamed {
                from: before.clone(),
                to: after.clone(),
            },
            &state,
        )
        .await
        .expect("renamed");

        let indexed = state
            .database
            .get_file_by_path(&after)
            .await
            .expect("query")
            .expect("indexed");
        assert_eq!(indexed.id, Some(id), "a rename moves the row, it does not replace it");
        assert!(state
            .database
            .get_file_by_path(&before)
            .await
            .expect("query")
            .is_none());
        let entries = state
            .database
            .get_playlist_tracks(playlist)
            .await
            .expect("playlist files");
        assert_eq!(
            entries.iter().filter_map(|file| file.id).collect::<Vec<_>>(),
            vec![id],
            "the playlist still holds the renamed track"
        );
    }

    /// Replacing an existing destination is still a rename of the source. The
    /// destination row describes bytes the filesystem just removed, so it must
    /// not win merely because path lookup happens before identifier lookup.
    #[tokio::test]
    async fn renaming_over_an_indexed_file_keeps_the_source_identity() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;

        let source = root.join("source.aiff");
        let destination = root.join("destination.aiff");
        std::fs::write(&source, tagged_audio("Source", "kept", 44_100)).expect("source");
        std::fs::write(
            &destination,
            tagged_audio("Destination", "displaced", 44_100),
        )
        .expect("destination");
        handle_file_system_event(FileSystemEvent::Created(source.clone()), &state)
            .await
            .expect("index source");
        handle_file_system_event(FileSystemEvent::Created(destination.clone()), &state)
            .await
            .expect("index destination");

        let source_id = state
            .database
            .get_file_by_path(&source)
            .await
            .unwrap()
            .unwrap()
            .id
            .unwrap();
        let destination_id = state
            .database
            .get_file_by_path(&destination)
            .await
            .unwrap()
            .unwrap()
            .id
            .unwrap();
        let playlist = state
            .database
            .create_playlist("Source list", None)
            .await
            .unwrap();
        state
            .database
            .add_to_playlist(playlist, source_id, None)
            .await
            .unwrap();

        // Removing first makes overwrite-rename semantics portable to Windows
        // while deliberately leaving the old destination row in the database,
        // exactly as it is when the watcher handles the combined rename event.
        std::fs::remove_file(&destination).expect("remove destination bytes");
        std::fs::rename(&source, &destination).expect("replace destination");
        handle_file_system_event(
            FileSystemEvent::Renamed {
                from: source.clone(),
                to: destination.clone(),
            },
            &state,
        )
        .await
        .expect("rename event");

        let indexed = state
            .database
            .get_file_by_path(&destination)
            .await
            .unwrap()
            .expect("destination remains indexed");
        assert_eq!(indexed.id, Some(source_id));
        assert!(state.database.get_file_by_path(&source).await.unwrap().is_none());
        assert!(state
            .database
            .get_file_location_by_id(destination_id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            state
                .database
                .get_playlist_tracks(playlist)
                .await
                .unwrap()
                .iter()
                .filter_map(|file| file.id)
                .collect::<Vec<_>>(),
            vec![source_id]
        );
    }

    /// The same for a whole folder: every row moves with it, keeping its
    /// identifier and everything hanging off it.
    #[tokio::test]
    async fn renaming_a_folder_keeps_its_files_playlist_membership() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(temp.path()).expect("canonical root");
        let state = state_watching(&root).await;

        let before = root.join("album");
        std::fs::create_dir_all(before.join("disc 1")).expect("album dir");
        let track = before.join("disc 1").join("song.aiff");
        std::fs::write(&track, tagged_audio("Sixteen Tons", "wry", 44_100)).expect("write track");
        handle_file_system_event(FileSystemEvent::Created(track.clone()), &state)
            .await
            .expect("created");
        let id = state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .expect("indexed")
            .id
            .expect("id");

        let playlist = state
            .database
            .create_playlist("Favourites", None)
            .await
            .expect("playlist");
        state
            .database
            .add_to_playlist(playlist, id, None)
            .await
            .expect("add to playlist");

        let after = root.join("album (remastered)");
        std::fs::rename(&before, &after).expect("rename");
        handle_file_system_event(
            FileSystemEvent::Renamed {
                from: before.clone(),
                to: after.clone(),
            },
            &state,
        )
        .await
        .expect("renamed");

        let moved = after.join("disc 1").join("song.aiff");
        let indexed = state
            .database
            .get_file_by_path(&moved)
            .await
            .expect("query")
            .expect("indexed");
        assert_eq!(indexed.id, Some(id));
        assert!(state
            .database
            .get_file_by_path(&track)
            .await
            .expect("query")
            .is_none());
        let entries = state
            .database
            .get_playlist_tracks(playlist)
            .await
            .expect("playlist files");
        assert_eq!(
            entries.iter().filter_map(|file| file.id).collect::<Vec<_>>(),
            vec![id],
            "the playlist still holds the track under its new folder"
        );
    }
}
