//! The item count a television shows under a folder.
//!
//! TVs print a container's `childCount` as its size ("40 items"). Folder
//! listings used to write a placeholder 1 for every subfolder, so a folder of
//! forty files read "1 item" until it was opened. These scan a real library and
//! browse it through the SOAP endpoint, as a Sony Bravia does.

mod common;

use axum::{
    body::to_bytes,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
};
use vuio_core::{
    config::{MonitoredDirectoryConfig, ValidationMode},
    database::MediaRepository,
    media::MediaScanner,
    state::AppState,
    web::soap::content_directory_control,
};

fn browse_request(object_id: &str, flag: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
  <s:Body>
    <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
      <ObjectID>{object_id}</ObjectID>
      <BrowseFlag>{flag}</BrowseFlag>
      <Filter>*</Filter>
      <StartingIndex>0</StartingIndex>
      <RequestedCount>0</RequestedCount>
      <SortCriteria></SortCriteria>
    </u:Browse>
  </s:Body>
</s:Envelope>"#
    )
}

/// The DIDL document of a Browse response, unescaped.
async fn browse(state: &AppState, object_id: &str, flag: &str) -> String {
    let mut headers = HeaderMap::new();
    headers.insert(
        "soapaction",
        HeaderValue::from_static("\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""),
    );
    headers.insert(
        "x-av-client-info",
        HeaderValue::from_static(
            r#"av=5.0; cn="Sony Corporation"; mn="BRAVIA KD-55X85J"; mv="1.0";"#,
        ),
    );
    let response = content_directory_control(
        State(state.clone()),
        None,
        headers,
        browse_request(object_id, flag),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    String::from_utf8(body.to_vec())
        .unwrap()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// `childCount` of every container in a DIDL document, by title.
fn child_counts(didl: &str) -> Vec<(String, usize)> {
    didl.split("<container ")
        .skip(1)
        .map(|container| {
            let count = container
                .split("childCount=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .and_then(|count| count.parse().ok())
                .unwrap_or_else(|| panic!("container without childCount: {container}"));
            let title = container
                .split("<dc:title>")
                .nth(1)
                .and_then(|rest| rest.split("</dc:title>").next())
                .unwrap_or_else(|| panic!("container without title: {container}"))
                .to_owned();
            (title, count)
        })
        .collect()
}

/// The `id` of the container titled `title`.
fn container_id(didl: &str, title: &str) -> String {
    didl.split("<container ")
        .find(|container| container.contains(&format!("<dc:title>{title}</dc:title>")))
        .and_then(|container| container.split("id=\"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_else(|| panic!("no container titled {title}: {didl}"))
        .to_owned()
}

/// Index every configured root with its nested folders, and say how many
/// records that left.
async fn scan(state: &AppState) -> usize {
    let scanner = MediaScanner::with_database(state.database.clone());
    for directory in state.media_directories.read().await.iter() {
        scanner
            .scan_directory_recursive(std::path::Path::new(&directory.path))
            .await
            .unwrap();
    }
    state
        .database
        .collect_all_media_files()
        .await
        .unwrap()
        .len()
}

async fn write(path: std::path::PathBuf) {
    tokio::fs::create_dir_all(path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(path, b"video").await.unwrap();
}

/// `Movies/` holds 40 films, `Show/` two season folders and a trailer, and one
/// film sits at the top of the library.
async fn library(root: &std::path::Path) {
    for film in 1..=40 {
        write(root.join(format!("Movies/Film {film:02}.mkv"))).await;
    }
    write(root.join("Show/S01/e01.mkv")).await;
    write(root.join("Show/S01/e02.mkv")).await;
    write(root.join("Show/S02/e01.mkv")).await;
    write(root.join("Show/trailer.mkv")).await;
    write(root.join("top.mkv")).await;
}

#[tokio::test]
async fn folders_report_how_many_children_they_hold() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    library(&root).await;
    let root = root.canonicalize().unwrap();
    let state = common::state_over(temp.path(), &root).await;
    assert_eq!(scan(&state).await, 45);

    let video = browse(&state, "video", "BrowseDirectChildren").await;
    assert_eq!(
        child_counts(&video),
        [("Movies".to_owned(), 40), ("Show".to_owned(), 3)],
        "{video}"
    );

    // One level down, and the number agrees with what opening the folder and
    // probing it with BrowseMetadata both say.
    let show_id = container_id(&video, "Show");
    let show = browse(&state, &show_id, "BrowseDirectChildren").await;
    assert_eq!(
        child_counts(&show),
        [("S01".to_owned(), 2), ("S02".to_owned(), 1)],
        "{show}"
    );
    assert!(show.contains("<TotalMatches>3</TotalMatches>"), "{show}");
    let metadata = browse(&state, &show_id, "BrowseMetadata").await;
    assert_eq!(child_counts(&metadata), [("Show".to_owned(), 3)]);

    // The root's Video container counts Movies, Show and top.mkv. Pictures is
    // empty but keeps the non-empty floor BrowseMetadata reports for it.
    let root_listing = browse(&state, "0", "BrowseDirectChildren").await;
    let root_counts = child_counts(&root_listing);
    assert!(
        root_counts.contains(&("Video".to_owned(), 3)),
        "{root_counts:?}"
    );
    assert!(
        root_counts.contains(&("Pictures".to_owned(), 1)),
        "{root_counts:?}"
    );
}

#[tokio::test]
async fn library_roots_report_how_many_children_they_hold() {
    let temp = tempfile::tempdir().unwrap();
    let films = temp.path().join("Films");
    library(&films).await;
    let films = films.canonicalize().unwrap();
    let state = common::state_over(temp.path(), &films).await;

    let series = temp.path().join("Series");
    for episode in 1..=7 {
        write(series.join(format!("e{episode}.mkv"))).await;
    }
    let series = series.canonicalize().unwrap();
    state
        .media_directories
        .write()
        .await
        .push(MonitoredDirectoryConfig {
            path: series.to_string_lossy().into_owned(),
            recursive: true,
            case_sensitive: None,
            extensions: None,
            exclude_patterns: None,
            validation_mode: ValidationMode::Skip,
        });
    assert_eq!(scan(&state).await, 52);

    // With two roots the Video container lists one virtual folder per root.
    let video = browse(&state, "video", "BrowseDirectChildren").await;
    assert_eq!(
        child_counts(&video),
        [("Films".to_owned(), 3), ("Series".to_owned(), 7)],
        "{video}"
    );
    let series_id = container_id(&video, "Series");
    let metadata = browse(&state, &series_id, "BrowseMetadata").await;
    assert!(metadata.contains("childCount=\"7\""), "{metadata}");
}
