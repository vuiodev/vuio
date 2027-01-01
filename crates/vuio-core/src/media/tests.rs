use super::*;
use crate::database::sqlite::SqliteDatabase;
use crate::database::MediaRepository;
use crate::platform::filesystem::BaseFileSystemManager;
#[cfg(target_os = "windows")]
use crate::platform::filesystem::WindowsPathNormalizer;
use futures_util::StreamExt;
use std::sync::Arc;
use tempfile::tempdir;

#[tokio::test]
async fn test_media_scanner_basic_functionality() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test.db");

    // Create database
    let db = Arc::new(SqliteDatabase::new(db_path).await.unwrap());
    db.initialize().await.unwrap();

    // Create scanner with base filesystem manager
    let filesystem_manager = Box::new(BaseFileSystemManager::new(true));
    let scanner = MediaScanner::with_filesystem_manager(filesystem_manager, db);

    // Test directory validation
    let invalid_path = Path::new("/nonexistent/directory");
    let result = scanner.scan_directory(invalid_path).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_media_scanner_path_normalization() {
    // Create temp directory and keep it alive
    let temp_dir = tempdir().unwrap();
    let temp_path = temp_dir.path().to_path_buf();

    // Use synchronous std::fs to ensure file is created before any async ops
    let db_path = temp_path.join("test.db");
    let test_file_path = temp_path.join("test.mp4");

    // Create test file synchronously to avoid race conditions
    std::fs::write(&test_file_path, b"fake video content").unwrap();

    // Verify directory and file exist before proceeding
    assert!(temp_path.exists(), "Temp directory should exist");
    assert!(test_file_path.exists(), "Test file should exist");

    // Create database
    let db = Arc::new(SqliteDatabase::new(db_path).await.unwrap());
    db.initialize().await.unwrap();

    // Create scanner with platform-appropriate path normalizer
    #[cfg(target_os = "windows")]
    let path_normalizer = Box::new(WindowsPathNormalizer::new());
    #[cfg(not(target_os = "windows"))]
    let path_normalizer = Box::new(crate::platform::filesystem::UnixPathNormalizer::new());

    // On Windows we want case-insensitivity (false), on Linux usually true but for this test we match the normalizer
    let case_sensitive = !cfg!(target_os = "windows");
    let filesystem_manager = Box::new(BaseFileSystemManager::with_normalizer(
        case_sensitive,
        path_normalizer,
    ));
    let scanner = MediaScanner::with_filesystem_manager(filesystem_manager, db.clone());

    // Verify directory still exists before scanning
    assert!(
        temp_path.exists(),
        "Temp directory should still exist before scan"
    );

    // Scan the directory
    let result = scanner.scan_directory(&temp_path).await.unwrap();

    // Verify that files were found and processed
    assert_eq!(result.new, 1);

    // Verify that the path was normalized (should be canonical format). The scan
    // reports counts, so the record itself is read back from the database — which
    // is where the normalization has to have landed for it to matter.
    let expected_canonical = scanner
        .filesystem_manager()
        .get_canonical_path(&test_file_path)
        .unwrap();
    let stored_file = db
        .get_file_by_path(Path::new(&expected_canonical))
        .await
        .unwrap()
        .expect("the scanned file must be stored under its canonical path");
    assert_eq!(stored_file.path.to_string_lossy(), expected_canonical);

    // temp_dir dropped here, auto-cleanup
}

#[tokio::test]
async fn test_scan_result_operations() {
    let mut result1 = ScanResult::new();
    result1.total_scanned = 5;
    result1.new = 1;
    result1.files_read = 1;

    let mut result2 = ScanResult::new();
    result2.total_scanned = 3;
    result2.updated = 1;
    result2.removed = 2;
    result2.unchanged = 2;
    result2.files_read = 1;
    result2.complete = false;

    // Test merge
    result1.merge(result2);
    assert_eq!(result1.total_scanned, 8);
    assert_eq!(result1.new, 1);
    assert_eq!(result1.updated, 1);
    assert_eq!(result1.removed, 2);
    assert_eq!(result1.unchanged, 2);
    assert_eq!(result1.files_read, 2);
    assert_eq!(result1.total_changes(), 4);
    assert!(
        !result1.complete,
        "one incomplete half must make the whole incomplete"
    );

    // Test summary
    let summary = result1.summary();
    assert!(summary.contains("8 files"));
    assert!(summary.contains("1 new"));
    assert!(summary.contains("1 updated"));
    assert!(summary.contains("2 removed"));
}

/// The scan reconciles what is on disk against what is indexed, and it does so
/// by marking the records the walk produced — so what is left unmarked is what
/// has been deleted. This is the destructive half of a scan and had no coverage
/// at all, which is uncomfortable for the one operation that removes user data.
#[tokio::test]
async fn recursive_scan_removes_what_is_gone_from_disk() {
    let temp_dir = tempdir().unwrap();
    let db = Arc::new(
        SqliteDatabase::new(temp_dir.path().join("deletions.db"))
            .await
            .unwrap(),
    );
    db.initialize().await.unwrap();
    let scanner =
        MediaScanner::with_filesystem_manager(Box::new(BaseFileSystemManager::new(true)), db.clone());

    let root = temp_dir.path().join("media");
    let keep_dir = root.join("keep");
    let doomed_dir = root.join("doomed");
    tokio::fs::create_dir_all(&keep_dir).await.unwrap();
    tokio::fs::create_dir_all(&doomed_dir).await.unwrap();

    tokio::fs::write(keep_dir.join("stays.mp4"), b"a").await.unwrap();
    let single = keep_dir.join("goes.mp4");
    tokio::fs::write(&single, b"b").await.unwrap();
    tokio::fs::write(doomed_dir.join("one.mp4"), b"c").await.unwrap();
    tokio::fs::write(doomed_dir.join("two.mp4"), b"d").await.unwrap();

    assert_eq!(scanner.scan_directory_recursive(&root).await.unwrap().new, 4);

    // One file, and then a whole directory.
    tokio::fs::remove_file(&single).await.unwrap();
    let after_file = scanner.scan_directory_recursive(&root).await.unwrap();
    assert_eq!(after_file.removed, 1, "a deleted file must leave the index");
    assert_eq!(after_file.unchanged, 3);
    assert!(db.get_file_by_path(&single).await.unwrap().is_none());

    tokio::fs::remove_dir_all(&doomed_dir).await.unwrap();
    let after_dir = scanner.scan_directory_recursive(&root).await.unwrap();
    assert_eq!(
        after_dir.removed, 2,
        "a directory deleted whole must take its files with it"
    );
    assert_eq!(after_dir.unchanged, 1);

    let mut remaining = db.stream_all_media_files();
    let mut survivors = Vec::new();
    while let Some(file) = remaining.next().await {
        survivors.push(file.unwrap());
    }
    assert_eq!(survivors.len(), 1);
    assert_eq!(survivors[0].filename, "stays.mp4");
}

/// The index and the walk have to agree on what a file is called. On Windows they
/// did not when a name held a capital: a rescan took every file for a new one,
/// then deleted the records it had just written, and the library came up empty.
#[tokio::test]
async fn recursive_rescan_recognizes_names_with_capitals() {
    let temp_dir = tempdir().unwrap();
    let db = Arc::new(
        SqliteDatabase::new(temp_dir.path().join("capitals.db"))
            .await
            .unwrap(),
    );
    db.initialize().await.unwrap();
    let scanner = MediaScanner::with_database(db.clone());

    let album = temp_dir.path().join("Music").join("Some Artist");
    tokio::fs::create_dir_all(&album).await.unwrap();
    let song = album.join("First Song.mp4");
    tokio::fs::write(&song, b"a").await.unwrap();
    let doomed = album.join("Second Song.mp4");
    tokio::fs::write(&doomed, b"b").await.unwrap();

    let root = temp_dir.path().join("Music");
    assert_eq!(scanner.scan_directory_recursive(&root).await.unwrap().new, 2);
    let id = db.get_file_by_path(&song).await.unwrap().unwrap().id;

    let rescan = scanner.scan_directory_recursive(&root).await.unwrap();
    assert_eq!((rescan.new, rescan.removed, rescan.unchanged), (0, 0, 2));

    tokio::fs::remove_file(&doomed).await.unwrap();
    let after_delete = scanner.scan_directory_recursive(&root).await.unwrap();
    assert_eq!((after_delete.removed, after_delete.unchanged), (1, 1));
    assert_eq!(db.get_file_by_path(&song).await.unwrap().unwrap().id, id);
}

#[tokio::test]
async fn scans_remove_the_last_media_from_a_readable_library() {
    for recursive in [false, true] {
        let temp = tempdir().unwrap();
        let db = Arc::new(
            SqliteDatabase::new(temp.path().join("empty.db"))
                .await
                .unwrap(),
        );
        db.initialize().await.unwrap();
        let scanner = MediaScanner::with_database(db.clone());
        let root = temp.path().join("library");
        let parent = if recursive {
            root.join("films/series")
        } else {
            root.clone()
        };
        std::fs::create_dir_all(&parent).unwrap();
        let file = parent.join("last.mp4");
        std::fs::write(&file, b"video").unwrap();
        let policy = ScanPolicy::platform_default(&root, recursive);
        let first = if recursive {
            scanner
                .scan_directory_recursive_with_policy(&policy)
                .await
                .unwrap()
        } else {
            scanner.scan_directory_with_policy(&policy).await.unwrap()
        };
        assert_eq!(first.new, 1);

        if recursive {
            std::fs::remove_dir_all(root.join("films")).unwrap();
        } else {
            std::fs::remove_file(&file).unwrap();
        }
        let rescan = if recursive {
            scanner
                .scan_directory_recursive_with_policy(&policy)
                .await
                .unwrap()
        } else {
            scanner.scan_directory_with_policy(&policy).await.unwrap()
        };
        assert!(
            rescan.complete,
            "an empty, readable library is a complete scan"
        );
        assert_eq!(rescan.removed, 1, "the last file must leave the index");
        assert!(db.get_file_by_path(&file).await.unwrap().is_none());
        let (directories, files) = db.get_directory_listing(&root, "video/").await.unwrap();
        assert!(
            directories.is_empty(),
            "deleted folders must leave TV listings"
        );
        assert!(files.is_empty());
    }
}

#[tokio::test]
async fn scans_keep_media_when_the_library_is_unreadable() {
    for recursive in [false, true] {
        let temp = tempdir().unwrap();
        let db = Arc::new(
            SqliteDatabase::new(temp.path().join("offline.db"))
                .await
                .unwrap(),
        );
        db.initialize().await.unwrap();
        let scanner = MediaScanner::with_database(db.clone());
        let root = temp.path().join("library");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("keep.mp4");
        std::fs::write(&file, b"video").unwrap();
        scanner.scan_directory(&root).await.unwrap();

        std::fs::rename(&root, temp.path().join("unmounted")).unwrap();
        let result = if recursive {
            scanner.scan_directory_recursive(&root).await
        } else {
            scanner.scan_directory(&root).await
        };
        if let Ok(result) = result {
            assert!(!result.complete);
            assert_eq!(result.removed, 0);
        }
        assert!(db.get_file_by_path(&file).await.unwrap().is_some());
    }
}

#[tokio::test]
async fn recursive_scan_reconciles_deletions_across_batches() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("media");
    std::fs::create_dir(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    std::fs::write(root.join("keep.mp4"), b"a").unwrap();
    let db = Arc::new(
        SqliteDatabase::new(temp.path().join("delete-batches.db"))
            .await
            .unwrap(),
    );
    db.initialize().await.unwrap();
    let scanner = MediaScanner::with_filesystem_manager(
        Box::new(BaseFileSystemManager::new(true)),
        db.clone(),
    );
    scanner.scan_directory_recursive(&root).await.unwrap();
    let missing: Vec<_> = (0..2501)
        .map(|i| {
            MediaFile::new(
                root.join(format!("gone/{i}.mp4")),
                1,
                "video/mp4".to_owned(),
            )
        })
        .collect();
    db.bulk_store_media_files(&missing).await.unwrap();
    drop(missing);
    let result = scanner.scan_directory_recursive(&root).await.unwrap();
    assert_eq!(result.removed, 2501);
    assert_eq!(result.unchanged, 1);
    assert!(db
        .get_file_by_path(&root.join("keep.mp4"))
        .await
        .unwrap()
        .is_some());
    assert_eq!(db.load_file_fingerprints().await.unwrap().len(), 1);
}

/// A scan compares one root against one root. It loads only that subtree's
/// records, and a sibling library — including one whose path is a string prefix
/// of this one — must be neither examined nor deleted.
#[tokio::test]
async fn recursive_scan_leaves_other_roots_alone() {
    let temp_dir = tempdir().unwrap();
    let db = Arc::new(
        SqliteDatabase::new(temp_dir.path().join("roots.db"))
            .await
            .unwrap(),
    );
    db.initialize().await.unwrap();
    let scanner =
        MediaScanner::with_filesystem_manager(Box::new(BaseFileSystemManager::new(true)), db.clone());

    // `Films` shares a prefix with `Film`, which a `LIKE 'path%'` would sweep up.
    let film = temp_dir.path().join("Film");
    let films = temp_dir.path().join("Films");
    tokio::fs::create_dir_all(&film).await.unwrap();
    tokio::fs::create_dir_all(&films).await.unwrap();
    tokio::fs::write(film.join("a.mp4"), b"a").await.unwrap();
    let sibling = films.join("b.mp4");
    tokio::fs::write(&sibling, b"b").await.unwrap();

    assert_eq!(scanner.scan_directory_recursive(&film).await.unwrap().new, 1);
    assert_eq!(scanner.scan_directory_recursive(&films).await.unwrap().new, 1);

    // Rescanning `Film` must not notice, touch, or remove anything under `Films`.
    let rescan = scanner.scan_directory_recursive(&film).await.unwrap();
    assert_eq!(rescan.unchanged, 1, "only its own root is compared");
    assert_eq!(rescan.removed, 0);
    assert_eq!(rescan.total_scanned, 1);
    assert!(
        db.get_file_by_path(&sibling).await.unwrap().is_some(),
        "the sibling root's file must survive a scan of Film"
    );
}

#[tokio::test]
async fn test_recursive_scan_optimization() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test.db");

    // Create database
    let db = Arc::new(SqliteDatabase::new(db_path).await.unwrap());
    db.initialize().await.unwrap();

    // Create scanner with base filesystem manager
    let filesystem_manager = Box::new(BaseFileSystemManager::new(true));
    let scanner = MediaScanner::with_filesystem_manager(filesystem_manager, db.clone());

    // Create a nested directory structure with test files
    let root_dir = temp_dir.path().join("media");
    let sub_dir1 = root_dir.join("videos");
    let sub_dir2 = root_dir.join("music");
    let sub_sub_dir = sub_dir1.join("movies");

    tokio::fs::create_dir_all(&sub_sub_dir).await.unwrap();
    tokio::fs::create_dir_all(&sub_dir2).await.unwrap();

    // Create test files in different directories
    tokio::fs::write(root_dir.join("root.mp4"), b"root video")
        .await
        .unwrap();
    tokio::fs::write(sub_dir1.join("video1.mp4"), b"video content")
        .await
        .unwrap();
    tokio::fs::write(sub_dir2.join("song1.mp3"), b"audio content")
        .await
        .unwrap();
    tokio::fs::write(sub_sub_dir.join("movie1.mkv"), b"movie content")
        .await
        .unwrap();

    // First scan to populate database
    let initial_result = scanner.scan_directory_recursive(&root_dir).await.unwrap();
    assert_eq!(initial_result.new, 4);
    assert_eq!(initial_result.total_changes(), 4);

    // Verify all files were stored in database
    let mut all_files_stream = db.stream_all_media_files();
    let mut stored_files = Vec::new();
    while let Some(result) = all_files_stream.next().await {
        stored_files.push(result.unwrap());
    }
    assert_eq!(stored_files.len(), 4);

    // Second scan should find no changes (tests that optimization works correctly)
    let second_result = scanner.scan_directory_recursive(&root_dir).await.unwrap();
    assert_eq!(second_result.new, 0);
    assert_eq!(second_result.updated, 0);
    assert_eq!(second_result.unchanged, 4);
    assert_eq!(second_result.total_changes(), 0);
    // The point of the second scan: it still visited all four files, and opened
    // none of them. Reading a file means canonicalizing its path, probing for a
    // subtitle sidecar and, for audio, parsing the whole container — which used
    // to happen on every scan of an unchanged library, and there is one every
    // five minutes.
    assert_eq!(second_result.total_scanned, 4);
    assert_eq!(
        second_result.files_read, 0,
        "a rescan of an unchanged library must not open any file"
    );

    // Verify the optimization is working by checking that we can handle the recursive scan
    // without making individual database queries for each directory
    assert!(second_result.errors.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn direct_scan_resolves_only_symlinked_media_entries() {
    use std::os::unix::fs::symlink;

    let temp = tempdir().unwrap();
    let media_root = temp.path().join("media");
    tokio::fs::create_dir(&media_root).await.unwrap();
    let target = temp.path().join("target.mp4");
    tokio::fs::write(&target, b"video").await.unwrap();
    let link = media_root.join("visible-name.mp4");
    symlink(&target, &link).unwrap();

    let database = Arc::new(
        SqliteDatabase::new(temp.path().join("symlink.db"))
            .await
            .unwrap(),
    );
    database.initialize().await.unwrap();
    let scanner = MediaScanner::with_filesystem_manager(
        Box::new(BaseFileSystemManager::new(true)),
        database.clone(),
    );

    let result = scanner.scan_directory(&media_root).await.unwrap();
    assert_eq!(result.new, 1);

    // Indexed under the link's target, but named for the link the user sees.
    let resolved = target.canonicalize().unwrap();
    let stored = database
        .get_file_by_path(&resolved)
        .await
        .unwrap()
        .expect("the symlinked entry must be indexed under its resolved target");
    assert_eq!(stored.filename, "visible-name.mp4");
    assert_eq!(stored.path, resolved);
}
#[test]
fn case_policy_compares_path_components_without_changing_boundaries() {
    assert!(path_components_equal(
        Path::new("/Media/Movies"),
        Path::new("/media/movies"),
        false
    ));
    assert!(!path_components_equal(
        Path::new("/Media/Movies"),
        Path::new("/media/movies"),
        true
    ));
    assert_eq!(swap_one_ascii_case("Movies"), Some("movies".to_string()));
}

#[tokio::test]
async fn content_version_changes_for_a_same_size_quick_replacement() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("film.mkv");
    std::fs::write(&path, b"old-film").unwrap();
    let first = ContentVersion::for_file(&path).await.unwrap();

    // Whole-second mtime plus size considered these identical on filesystems
    // that can perform both writes inside one second.
    std::thread::sleep(std::time::Duration::from_millis(2));
    std::fs::write(&path, b"new-film").unwrap();
    let second = ContentVersion::for_file(&path).await.unwrap();
    assert_eq!(first.size, second.size);
    assert_ne!(first, second);
    assert_ne!(first.token(), second.token());
}

#[cfg(unix)]
#[tokio::test]
async fn content_version_changes_when_a_copy_restores_the_mtime() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("film.mkv");
    std::fs::write(&path, b"old-film").unwrap();
    let original_mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    let first = ContentVersion::for_file(&path).await.unwrap();

    std::thread::sleep(std::time::Duration::from_millis(2));
    std::fs::write(&path, b"new-film").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(original_mtime)
        .unwrap();
    let second = ContentVersion::for_file(&path).await.unwrap();
    assert_ne!(first, second, "Unix change time must invalidate the cache");
}

/// A transport stream (a DVB, IPTV or HDHomeRun recording) is a film, and
/// listing one needs no configuration: the stock extension list and the
/// platform default policy both index it, as the `video/mpeg` a television
/// looks for. The header probe that follows cannot open a transport stream;
/// that must neither keep it out of the index nor leave it a codec, because a
/// recorded AC-3 or DTS codec is what would advertise a decoded alternative
/// that no demuxer here could produce.
#[tokio::test]
async fn transport_streams_are_indexed_as_video_by_default() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("recordings");
    std::fs::create_dir_all(&root).unwrap();
    // Null packets: 188 bytes each, every one opening on the 0x47 sync byte.
    let mut packet = [0xFF_u8; 188];
    packet[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
    std::fs::write(root.join("evening-news.ts"), packet.repeat(64)).unwrap();

    let mut config = AppConfig::default();
    config.media.directories = vec![MonitoredDirectoryConfig {
        path: root.to_string_lossy().into_owned(),
        recursive: true,
        case_sensitive: None,
        extensions: None,
        exclude_patterns: None,
        validation_mode: crate::config::ValidationMode::Skip,
    }];
    let policies = [
        (
            "stock config",
            ScanPolicy::from_config(&config, &config.media.directories[0]),
        ),
        (
            "platform default",
            ScanPolicy::platform_default(&root, true),
        ),
    ];

    for (name, policy) in policies {
        let db = Arc::new(
            SqliteDatabase::new(temp.path().join(format!("{name}.db")))
                .await
                .unwrap(),
        );
        db.initialize().await.unwrap();
        let scanner = MediaScanner::with_database(db.clone());
        let result = scanner
            .scan_directory_recursive_with_policy(&policy)
            .await
            .unwrap();
        assert_eq!(result.new, 1, "{name}: the recording must be indexed");

        let files = db.collect_all_media_files().await.unwrap();
        assert_eq!(files.len(), 1, "{name}");
        assert_eq!(files[0].filename, "evening-news.ts");
        assert_eq!(files[0].mime_type, "video/mpeg", "{name}");
        assert_eq!(
            files[0].stream.codec, None,
            "{name}: no codec may be read from a container nothing here demuxes"
        );
    }
}
