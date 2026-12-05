use async_trait::async_trait;
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    new_debouncer_opt, Config, DebounceEventResult, DebouncedEvent, Debouncer,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, RwLock};
use tracing::{debug, error, info, warn};

use crate::error::AppResult as Result;
use crate::media::ScanPolicy;

mod file_ids;
#[allow(unused_imports)]
pub use file_ids::BoundedFileIdCache;

/// Events that can occur in the file system for media files
#[derive(Debug, Clone)]
pub enum FileSystemEvent {
    /// A new file was created
    Created(PathBuf),
    /// An existing file was modified
    Modified(PathBuf),
    /// A path was deleted. `is_directory` is unknown on watcher backends that
    /// do not preserve the remove kind.
    Deleted {
        path: PathBuf,
        is_directory: Option<bool>,
    },
    /// A file was renamed/moved
    Renamed { from: PathBuf, to: PathBuf },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaRenameKind {
    Ignore,
    Create,
    Remove,
    Replace,
}

/// Classify a file rename using both endpoints. Any unindexed non-media staging
/// name promoted to any supported media extension is treated as a creation.
pub fn classify_media_rename(from: &Path, to: &Path) -> MediaRenameKind {
    match (is_media_file(from), is_media_file(to)) {
        (false, false) => MediaRenameKind::Ignore,
        (false, true) => MediaRenameKind::Create,
        (true, false) => MediaRenameKind::Remove,
        (true, true) => MediaRenameKind::Replace,
    }
}

/// Trait for cross-platform file system watching
#[async_trait]
pub trait FileSystemWatcher: Send + Sync {
    /// Start watching the specified directories for changes
    async fn start_watching(&self, directories: &[PathBuf]) -> Result<()>;

    /// Stop watching all directories
    async fn stop_watching(&self) -> Result<()>;

    /// Take the sole receiver for file system events.
    async fn take_event_receiver(&self) -> Result<mpsc::Receiver<FileSystemEvent>>;

    /// Add a new path to watch
    async fn add_watch_path(&self, path: &Path) -> Result<()>;

    /// Remove a path from watching
    async fn remove_watch_path(&self, path: &Path) -> Result<()>;

    /// Check if a path is currently being watched
    async fn is_watching(&self, path: &Path) -> bool;
}

#[cfg(target_os = "linux")]
type ActiveFileIdCache = notify_debouncer_full::NoCache;

#[cfg(not(target_os = "linux"))]
type ActiveFileIdCache = self::file_ids::BoundedFileIdCache;

/// Cross-platform file system watcher implementation
pub struct CrossPlatformWatcher {
    debouncer: Arc<RwLock<Option<Debouncer<RecommendedWatcher, ActiveFileIdCache>>>>,
    event_sender: mpsc::Sender<FileSystemEvent>,
    event_receiver: Arc<RwLock<Option<mpsc::Receiver<FileSystemEvent>>>>,
    watched_paths: Arc<std::sync::Mutex<HashMap<PathBuf, WatchRegistration>>>,
    policies: Arc<std::sync::RwLock<Vec<ScanPolicy>>>,
    dirty_roots: Arc<std::sync::Mutex<HashSet<PathBuf>>>,
    debounce_duration: Duration,
}

#[derive(Debug, Clone)]
struct WatchRegistration {
    path: PathBuf,
    recursive: bool,
}

fn normalized_watch_key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        let mut normalized = PathBuf::new();
        for component in path.components() {
            match component {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    normalized.pop();
                }
                _ => normalized.push(component.as_os_str()),
            }
        }
        normalized
    })
}

impl CrossPlatformWatcher {
    /// Create a new cross-platform file system watcher
    pub fn new() -> Self {
        let (event_sender, event_receiver) = mpsc::channel(4096); // Buffer size scaled for large media bursts

        Self {
            debouncer: Arc::new(RwLock::new(None)),
            event_sender,
            event_receiver: Arc::new(RwLock::new(Some(event_receiver))),
            watched_paths: Arc::new(std::sync::Mutex::new(HashMap::with_capacity(16))),
            policies: Arc::new(std::sync::RwLock::new(Vec::new())),
            dirty_roots: Arc::new(std::sync::Mutex::new(HashSet::with_capacity(16))),
            debounce_duration: Duration::from_millis(250), // 250ms debounce for reduced event frequency
        }
    }

    pub fn with_policies(policies: Vec<ScanPolicy>) -> Self {
        let watcher = Self::new();
        *watcher
            .policies
            .write()
            .unwrap_or_else(|error| error.into_inner()) = policies;
        watcher
    }

    pub fn set_policies(&self, policies: Vec<ScanPolicy>) {
        *self
            .policies
            .write()
            .unwrap_or_else(|error| error.into_inner()) = policies;
    }

    pub async fn add_watch_policy(&self, policy: ScanPolicy) -> Result<()> {
        self.remove_watch_path(&policy.root).await?;
        {
            let mut policies = self
                .policies
                .write()
                .unwrap_or_else(|error| error.into_inner());
            policies.retain(|existing| existing.root != policy.root);
            policies.push(policy.clone());
        }
        self.add_watch_path_mode(&policy.root, policy.recursive)
            .await
    }

    async fn add_watch_path_mode(&self, path: &Path, recursive: bool) -> Result<()> {
        if !path.is_dir() {
            warn!(
                "Path does not exist or is not a directory, cannot watch: {}",
                path.display()
            );
            return Ok(());
        }
        let mut debouncer_guard = self.debouncer.write().await;
        if let Some(ref mut debouncer) = *debouncer_guard {
            let mut watched = self
                .watched_paths
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let key = normalized_watch_key(path);
            if let Some(existing) = watched.get(&key) {
                if existing.recursive == recursive {
                    return Ok(());
                }
                debouncer.unwatch(&existing.path)?;
                watched.remove(&key);
            }
            let mode = if recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            debouncer.watch(path, mode)?;
            watched.insert(
                key,
                WatchRegistration {
                    path: path.to_path_buf(),
                    recursive,
                },
            );
            info!(
                "Added {} watch path: {}",
                if recursive {
                    "recursive"
                } else {
                    "non-recursive"
                },
                path.display()
            );
        }
        Ok(())
    }

    /// Check if a file is a supported media file based on its extension
    pub fn is_media_file(&self, path: &Path) -> bool {
        is_media_file(path)
    }

    /// Roots that have lost watcher events since the last call, as configured.
    ///
    /// Returned in the form the configuration uses rather than the normalized
    /// key the watch is registered under, because the caller's next move is to
    /// match these against `media.directories`.
    pub fn take_dirty_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.dirty_roots.lock().unwrap_or_else(|e| e.into_inner());
        roots.drain().collect()
    }

    /// Mark roots as having lost events since the watch began, for tests.
    ///
    /// Production sets these flags from a debouncer error or a pathless rescan
    /// signal, neither of which a unit test can schedule on demand; the tick's
    /// response to a reported-dirty root — sweep the root, reconcile the index,
    /// publish the change — is the contract these tests verify.
    #[cfg(test)]
    pub fn mark_roots_dirty(&self, roots: impl IntoIterator<Item = PathBuf>) {
        let mut dirty = self.dirty_roots.lock().unwrap_or_else(|e| e.into_inner());
        dirty.extend(roots);
    }
}

/// Check if a file is a supported media file based on its extension (helper)
fn is_media_file(path: &Path) -> bool {
    if let Some(extension) = path.extension() {
        if let Some(ext_str) = extension.to_str() {
            return crate::platform::filesystem::is_supported_media_extension(ext_str);
        }
    }
    false
}

fn path_is_relevant(path: &Path, policies: &[ScanPolicy]) -> bool {
    ScanPolicy::for_path(policies, path).is_some_and(|policy| policy.allows_watched_path(path))
}

fn record_rescan_events(
    events: &[DebouncedEvent],
    watched_paths: &std::sync::Mutex<HashMap<PathBuf, WatchRegistration>>,
    dirty_roots: &std::sync::Mutex<HashSet<PathBuf>>,
) {
    if events.iter().any(|event| event.need_rescan()) {
        // Queue overflow is delivered as a successful event with no paths, not
        // an error. Record it before path filtering discards that signal.
        let watched = watched_paths
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        dirty_roots
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .extend(
                watched
                    .values()
                    .map(|registration| registration.path.clone()),
            );
    }
}

/// Convert notify events to our FileSystemEvent enum (helper)
fn convert_watcher_events(
    events: Vec<DebouncedEvent>,
    policies: &[ScanPolicy],
) -> Vec<FileSystemEvent> {
    let mut fs_events = Vec::with_capacity(events.len()); // Pre-allocate capacity

    for event in events {
        match event.event.kind {
            notify::EventKind::Access(_) => {
                // Ignore open, read, and close events completely.
                // Converting access into modified events causes recursive event storms.
                continue;
            }
            notify::EventKind::Create(_) => {
                for path in &event.event.paths {
                    if path.is_dir() {
                        // Handle directory creation - scan for media files
                        debug!(
                            "Directory created (detected by watcher): {}",
                            path.display()
                        );
                        fs_events.push(FileSystemEvent::Created(path.clone()));
                    } else if path_is_relevant(path, policies) {
                        debug!(
                            "Media file created (detected by watcher): {}",
                            path.display()
                        );
                        fs_events.push(FileSystemEvent::Created(path.clone()));
                    } else {
                        debug!("Non-media file created, ignoring: {}", path.display());
                    }
                }
            }
            notify::EventKind::Modify(modify_kind) => {
                match modify_kind {
                    notify::event::ModifyKind::Name(_) => {
                        if event.event.paths.len() >= 2 {
                            let from = event.event.paths[0].clone();
                            let to = event.event.paths[1].clone();
                            debug!(
                                "Path renamed (detected by watcher): {} -> {}",
                                from.display(),
                                to.display()
                            );
                            fs_events.push(FileSystemEvent::Renamed { from, to });
                        } else {
                            for path in &event.event.paths {
                                if path.exists() {
                                    if path.is_dir() || path_is_relevant(path, policies) {
                                        fs_events.push(FileSystemEvent::Created(path.clone()));
                                    }
                                } else {
                                    fs_events.push(FileSystemEvent::Deleted {
                                        path: path.clone(),
                                        is_directory: None,
                                    });
                                }
                            }
                        }
                    }
                    notify::event::ModifyKind::Data(_)
                    | notify::event::ModifyKind::Metadata(_)
                    | notify::event::ModifyKind::Any
                    | notify::event::ModifyKind::Other => {
                        for path in &event.event.paths {
                            // macOS reports a deletion as a metadata change on the
                            // removed path, and the debouncer can drop the matching
                            // Remove event when it coalesces a create+remove pair.
                            // A path that no longer exists is a deletion however the
                            // backend labelled it — otherwise a deleted folder is
                            // never retired from the index and the TV keeps listing
                            // it until a rescan. An I/O error does not establish a
                            // deletion, so only `Ok(false)` counts.
                            if matches!(path.try_exists(), Ok(false))
                                && ScanPolicy::for_path(policies, path).is_some()
                            {
                                debug!(
                                    "Path reported modified but missing; treating as deleted: {}",
                                    path.display()
                                );
                                fs_events.push(FileSystemEvent::Deleted {
                                    path: path.clone(),
                                    is_directory: None,
                                });
                            } else if path_is_relevant(path, policies) {
                                debug!("Media file modified: {}", path.display());
                                fs_events.push(FileSystemEvent::Modified(path.clone()));
                            }
                        }
                    }
                }
            }
            notify::EventKind::Remove(remove_kind) => {
                let is_directory = match remove_kind {
                    notify::event::RemoveKind::File => Some(false),
                    notify::event::RemoveKind::Folder => Some(true),
                    _ => None,
                };
                for path in &event.event.paths {
                    debug!("Path deleted (detected by watcher): {}", path.display());
                    fs_events.push(FileSystemEvent::Deleted {
                        path: path.clone(),
                        is_directory,
                    });
                }
            }
            notify::EventKind::Other | notify::EventKind::Any => {
                for path in &event.event.paths {
                    // Some backends cannot classify the change. A missing path
                    // still needs to remove indexed content, including a folder's
                    // descendants. An I/O error does not establish a deletion.
                    if matches!(path.try_exists(), Ok(false))
                        && ScanPolicy::for_path(policies, path).is_some()
                    {
                        fs_events.push(FileSystemEvent::Deleted {
                            path: path.clone(),
                            is_directory: None,
                        });
                    } else if path.is_file() && path_is_relevant(path, policies) {
                        debug!("Media file other event: {}", path.display());
                        fs_events.push(FileSystemEvent::Modified(path.clone()));
                    }
                }
            }
        }
    }

    let deleted_paths = fs_events
        .iter()
        .filter_map(|event| match event {
            FileSystemEvent::Deleted { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut emitted_deletions = HashSet::new();
    fs_events.retain(|event| match event {
        FileSystemEvent::Deleted { path, .. } => {
            emitted_deletions.insert(path.clone())
                && !deleted_paths
                    .iter()
                    .any(|parent| parent != path && path.starts_with(parent))
        }
        _ => true,
    });

    fs_events
}

impl CrossPlatformWatcher {
    /// Initialize the debounced watcher
    async fn initialize_watcher(&self) -> Result<()> {
        let event_sender = self.event_sender.clone();
        let dirty_roots = self.dirty_roots.clone();
        let watched_paths = self.watched_paths.clone();
        let policies = self.policies.clone();

        // The default tick rate, and the debouncer's default event mask, which
        // leaves out access (open/close) events: `convert_watcher_events`
        // discards those anyway.
        let debouncer = new_debouncer_opt(
            Config::default().with_timeout(self.debounce_duration),
            move |result: DebounceEventResult| {
                match result {
                    Ok(events) => {
                        record_rescan_events(&events, &watched_paths, &dirty_roots);
                        if !events.is_empty() {
                            debug!("Watcher callback triggered with {} events", events.len());
                            for event in &events {
                                debug!(
                                    "  Raw event: {:?} for paths: {:?}",
                                    event.event.kind,
                                    event
                                        .paths
                                        .iter()
                                        .map(|p| p.display().to_string())
                                        .collect::<Vec<_>>()
                                );
                            }
                        }

                        let policy_snapshot = policies
                            .read()
                            .unwrap_or_else(|error| error.into_inner())
                            .clone();
                        // Filter events through the same per-root policy used by scans.
                        let relevant_events: Vec<_> = events
                            .into_iter()
                            .filter(|event| {
                                event.paths.iter().any(|path| {
                                    // If the path does not exist, it was deleted or renamed/moved.
                                    // We must include it so the database can be cleaned up.
                                    if !path.exists()
                                        && ScanPolicy::for_path(&policy_snapshot, path).is_some()
                                    {
                                        debug!(
                                            "Including non-existent path (deleted or renamed): {}",
                                            path.display()
                                        );
                                        return true;
                                    }

                                    // Include directories and media files for other events
                                    if path.is_dir()
                                        && ScanPolicy::for_path(&policy_snapshot, path).is_some_and(
                                            |policy| policy.root == *path || policy.recursive,
                                        )
                                    {
                                        debug!(
                                            "Including directory event for path: {}",
                                            path.display()
                                        );
                                        return true;
                                    }

                                    if path_is_relevant(path, &policy_snapshot) {
                                        debug!(
                                            "Including configured file event for path: {}",
                                            path.display()
                                        );
                                        return true;
                                    }

                                    debug!(
                                        "Excluding non-media file event for path: {}",
                                        path.display()
                                    );
                                    false
                                })
                            })
                            .collect();

                        if !relevant_events.is_empty() {
                            debug!("Processing {} relevant events", relevant_events.len());

                            let fs_events =
                                convert_watcher_events(relevant_events, &policy_snapshot);
                            for fs_event in fs_events {
                                if let Err(e) = event_sender.try_send(fs_event) {
                                    warn!("File system event dropped (queue full, will reconcile on periodic sweep): {}", e);
                                    let failed_path = match e.into_inner() {
                                        FileSystemEvent::Created(path)
                                        | FileSystemEvent::Modified(path)
                                        | FileSystemEvent::Deleted { path, .. } => path,
                                        FileSystemEvent::Renamed { from, .. } => from,
                                    };
                                    let watched =
                                        watched_paths.lock().unwrap_or_else(|p| p.into_inner());
                                    let mut dirty =
                                        dirty_roots.lock().unwrap_or_else(|p| p.into_inner());
                                    // Matched on the normalized key, but recorded
                                    // as the configured path: the caller compares
                                    // this against the roots in the config.
                                    if let Some(registration) = watched
                                        .iter()
                                        .find(|(root, _)| failed_path.starts_with(root))
                                        .map(|(_, registration)| registration)
                                    {
                                        dirty.insert(registration.path.clone());
                                    }
                                }
                            }
                        }
                    }
                    Err(errors) => {
                        for error in errors {
                            error!("File watcher error: {:?}", error);
                        }
                        let watched = watched_paths.lock().unwrap_or_else(|p| p.into_inner());
                        dirty_roots
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .extend(watched.values().map(|registration| registration.path.clone()));
                    }
                }
            },
            ActiveFileIdCache::default(),
        )?;

        let mut debouncer_guard = self.debouncer.write().await;
        *debouncer_guard = Some(debouncer);

        info!(
            "File system watcher initialized with {}ms debounce",
            self.debounce_duration.as_millis()
        );
        info!("Watcher callback registered and ready to receive events");
        Ok(())
    }
}

#[async_trait]
impl FileSystemWatcher for CrossPlatformWatcher {
    async fn start_watching(&self, directories: &[PathBuf]) -> Result<()> {
        info!(
            "Starting file system watcher for {} directories",
            directories.len()
        );

        {
            let mut policies = self
                .policies
                .write()
                .unwrap_or_else(|error| error.into_inner());
            if policies.is_empty() {
                policies.extend(
                    directories
                        .iter()
                        .map(|directory| ScanPolicy::platform_default(directory, true)),
                );
            }
        }

        // Initialize the watcher if not already done
        if self.debouncer.read().await.is_none() {
            self.initialize_watcher().await?;
        }

        let mut debouncer_guard = self.debouncer.write().await;
        if let Some(ref mut debouncer) = *debouncer_guard {
            let policies = self
                .policies
                .read()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            let mut watched_paths = self
                .watched_paths
                .lock()
                .unwrap_or_else(|error| error.into_inner());

            for directory in directories {
                if !directory.exists() {
                    warn!(
                        "Directory does not exist, skipping: {}",
                        directory.display()
                    );
                    continue;
                }

                if !directory.is_dir() {
                    warn!("Path is not a directory, skipping: {}", directory.display());
                    continue;
                }

                let recursive = ScanPolicy::for_path(&policies, directory)
                    .is_none_or(|policy| policy.recursive);
                let mode = if recursive {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                match debouncer.watch(directory, mode) {
                    Ok(()) => {
                        watched_paths.insert(
                            normalized_watch_key(directory),
                            WatchRegistration {
                                path: directory.clone(),
                                recursive,
                            },
                        );
                        info!("Started watching directory: {}", directory.display());

                        // Test if directory is accessible
                        if directory.exists() && directory.is_dir() {
                            info!(
                                "Directory exists and is accessible: {}",
                                directory.display()
                            );
                        } else {
                            warn!("Directory may not be accessible: {}", directory.display());
                        }
                    }
                    Err(e) => {
                        error!("Failed to watch directory {}: {}", directory.display(), e);
                        return Err(e.into());
                    }
                }
            }
        }

        Ok(())
    }

    async fn stop_watching(&self) -> Result<()> {
        info!("Stopping file system watcher");

        let mut debouncer_guard = self.debouncer.write().await;
        if let Some(debouncer) = debouncer_guard.take() {
            // The debouncer will be dropped here, stopping the watcher
            drop(debouncer);
        }

        let mut watched_paths = self
            .watched_paths
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        watched_paths.clear();

        info!("File system watcher stopped");
        Ok(())
    }

    async fn take_event_receiver(&self) -> Result<mpsc::Receiver<FileSystemEvent>> {
        self.event_receiver.write().await.take().ok_or_else(|| {
            crate::error::AppError::Internal(anyhow::anyhow!(
                "file-system event receiver has already been taken"
            ))
        })
    }

    async fn add_watch_path(&self, path: &Path) -> Result<()> {
        let recursive = self
            .policies
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find(|policy| policy.root == path)
            .map_or(true, |policy| policy.recursive);
        self.add_watch_path_mode(path, recursive).await
    }

    async fn remove_watch_path(&self, path: &Path) -> Result<()> {
        let mut debouncer_guard = self.debouncer.write().await;
        if let Some(ref mut debouncer) = *debouncer_guard {
            let mut watched_paths = self
                .watched_paths
                .lock()
                .unwrap_or_else(|error| error.into_inner());

            let key = normalized_watch_key(path);
            let Some(registration) = watched_paths.get(&key).cloned() else {
                debug!("Path not being watched: {}", path.display());
                return Ok(());
            };

            match debouncer.unwatch(&registration.path) {
                Ok(()) => {
                    watched_paths.remove(&key);
                    info!("Removed watch path: {}", path.display());
                    Ok(())
                }
                Err(e) => {
                    error!("Failed to remove watch path {}: {}", path.display(), e);
                    Err(e.into())
                }
            }
        } else {
            warn!(
                "Watcher not initialized, cannot remove path: {}",
                path.display()
            );
            Ok(())
        }
    }

    async fn is_watching(&self, path: &Path) -> bool {
        let key = normalized_watch_key(path);
        self.watched_paths
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains_key(&key)
    }
}

impl Default for CrossPlatformWatcher {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
