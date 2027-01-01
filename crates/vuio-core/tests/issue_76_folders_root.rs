//! Issue #76: `server.root_container = "folders"` puts the libraries' folders
//! at the root, as MiniDLNA's `root_container=B` does.
//!
//! The standard root is Video, Music, Pictures and Radio, each filtered to its
//! own kind of media. A library organised into its own top-level folders
//! (`AudioBooks`, `Comedy`, `Television`) wants those on the first screen
//! instead, holding every kind of media they contain. These browse a real
//! scanned library through the SOAP endpoint, as VLC does.

mod common;

use axum::{
    body::to_bytes,
    extract::State,
    http::{header::USER_AGENT, HeaderMap, HeaderValue, StatusCode},
};
use std::sync::Arc;
use vuio_core::{
    config::{MonitoredDirectoryConfig, RootContainer, ValidationMode},
    database::MediaRepository,
    media::MediaScanner,
    state::AppState,
    web::soap::content_directory_control,
};

fn browse_request(object_id: &str, flag: &str, start: u32, count: u32) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
      <ObjectID>{object_id}</ObjectID>
      <BrowseFlag>{flag}</BrowseFlag>
      <Filter>*</Filter>
      <StartingIndex>{start}</StartingIndex>
      <RequestedCount>{count}</RequestedCount>
      <SortCriteria></SortCriteria>
    </u:Browse>
  </s:Body>
</s:Envelope>"#
    )
}

/// The DIDL document of one page of a Browse response, unescaped.
async fn browse_page(
    state: &AppState,
    object_id: &str,
    flag: &str,
    start: u32,
    count: u32,
) -> String {
    let mut headers = HeaderMap::new();
    headers.insert(
        "soapaction",
        HeaderValue::from_static("\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""),
    );
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("VLC/3.0.21 LibVLC/3.0.21"),
    );
    let response = content_directory_control(
        State(state.clone()),
        None,
        headers,
        browse_request(object_id, flag, start, count),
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

async fn browse(state: &AppState, object_id: &str) -> String {
    browse_page(state, object_id, "BrowseDirectChildren", 0, 0).await
}

async fn metadata(state: &AppState, object_id: &str) -> Element {
    let didl = browse_page(state, object_id, "BrowseMetadata", 0, 0).await;
    let mut containers = elements(&didl, "container");
    assert_eq!(containers.len(), 1, "{didl}");
    containers.remove(0)
}

/// One `<container>` or `<item>` of a DIDL document.
#[derive(Debug)]
struct Element {
    id: String,
    parent: String,
    title: String,
    child_count: Option<usize>,
}

fn attribute(element: &str, name: &str) -> Option<String> {
    element
        .split(&format!(" {name}=\""))
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .map(str::to_owned)
}

fn elements(didl: &str, tag: &str) -> Vec<Element> {
    didl.split(&format!("<{tag} "))
        .skip(1)
        // The split takes the space before the first attribute with it.
        .map(|element| format!(" {element}"))
        .map(|element| Element {
            id: attribute(&element, "id").unwrap(),
            parent: attribute(&element, "parentID").unwrap(),
            title: element
                .split("<dc:title>")
                .nth(1)
                .and_then(|rest| rest.split("</dc:title>").next())
                .unwrap()
                .to_owned(),
            child_count: attribute(&element, "childCount").map(|count| count.parse().unwrap()),
        })
        .collect()
}

fn titles(elements: &[Element]) -> Vec<&str> {
    let mut titles: Vec<&str> = elements
        .iter()
        .map(|element| element.title.as_str())
        .collect();
    titles.sort_unstable();
    titles
}

fn element<'a>(elements: &'a [Element], title: &str) -> &'a Element {
    elements
        .iter()
        .find(|element| element.title == title)
        .unwrap_or_else(|| panic!("no {title} in {elements:?}"))
}

fn total_matches(didl: &str) -> usize {
    didl.split("<TotalMatches>")
        .nth(1)
        .and_then(|rest| rest.split('<').next())
        .unwrap()
        .parse()
        .unwrap()
}

fn set_root_container(state: &AppState, layout: RootContainer) {
    let mut config = (*state.current_config()).clone();
    config.server.root_container = layout;
    state.live_config.store(Arc::new(config));
}

async fn write(path: std::path::PathBuf) {
    tokio::fs::create_dir_all(path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(path, b"media").await.unwrap();
}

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

/// A library sorted by the operator rather than by media type, with a folder
/// called `videos` that must not be mistaken for the Video category, and a
/// film and a picture loose at the top.
async fn curated_library(root: &std::path::Path) {
    write(root.join("AudioBooks/Dune/part1.mp3")).await;
    write(root.join("AudioBooks/Dune/part2.mp3")).await;
    write(root.join("Comedy/special.mkv")).await;
    write(root.join("Comedy/poster.jpg")).await;
    write(root.join("Comedy/commentary.mp3")).await;
    write(root.join("Wallpapers/sunset.jpg")).await;
    write(root.join("videos/clip.mkv")).await;
    write(root.join("top.mkv")).await;
    write(root.join("cover.jpg")).await;
}

async fn curated_state(temp: &std::path::Path) -> AppState {
    let root = temp.join("library");
    curated_library(&root).await;
    let root = root.canonicalize().unwrap();
    let state = common::state_over(temp, &root).await;
    assert_eq!(scan(&state).await, 9);
    state
}

#[tokio::test]
async fn standard_layout_is_the_default_and_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let state = curated_state(temp.path()).await;
    assert_eq!(
        state.current_config().server.root_container,
        RootContainer::Standard
    );

    let root = browse(&state, "0").await;
    let containers = elements(&root, "container");
    assert_eq!(
        titles(&containers),
        ["Music", "Pictures", "Radio", "Video"],
        "{root}"
    );
    assert!(elements(&root, "item").is_empty(), "{root}");
    assert_eq!(metadata(&state, "0").await.child_count, Some(4));
}

#[tokio::test]
async fn folders_layout_lists_the_library_at_the_root() {
    let temp = tempfile::tempdir().unwrap();
    let state = curated_state(temp.path()).await;
    set_root_container(&state, RootContainer::Folders);

    // The library's own folders and loose files, every kind of media together,
    // all children of the root.
    let root = browse(&state, "0").await;
    let containers = elements(&root, "container");
    let items = elements(&root, "item");
    assert_eq!(
        titles(&containers),
        ["AudioBooks", "Comedy", "Wallpapers", "videos"],
        "{root}"
    );
    assert_eq!(titles(&items), ["cover.jpg", "top.mkv"], "{root}");
    assert_eq!(total_matches(&root), 6, "{root}");
    for element in containers.iter().chain(&items) {
        assert_eq!(element.parent, "0", "{element:?}");
    }
    for container in &containers {
        assert_eq!(container.id, format!("0/{}", container.title));
    }
    // Comedy holds a film, a picture and a track; each type is counted.
    assert_eq!(element(&containers, "Comedy").child_count, Some(3));

    // Inside a folder, nothing is filtered by type either. (A track's title
    // drops its extension, as everywhere else.)
    let comedy = browse(&state, "0/Comedy").await;
    let comedy_items = elements(&comedy, "item");
    assert_eq!(
        titles(&comedy_items),
        ["commentary", "poster.jpg", "special.mkv"],
        "{comedy}"
    );
    assert!(comedy_items.iter().all(|item| item.parent == "0/Comedy"));

    // Nested folders keep the same shape.
    let books = browse(&state, "0/AudioBooks").await;
    let dune = element(&elements(&books, "container"), "Dune").id.clone();
    assert_eq!(dune, "0/AudioBooks/Dune");
    let parts = browse(&state, &dune).await;
    assert_eq!(titles(&elements(&parts, "item")), ["part1", "part2"]);

    // A folder named like a category is still itself.
    let videos = browse(&state, "0/videos").await;
    assert_eq!(titles(&elements(&videos, "item")), ["clip.mkv"], "{videos}");

    // BrowseMetadata agrees with the listings.
    let root_metadata = metadata(&state, "0").await;
    assert_eq!(root_metadata.parent, "-1");
    assert_eq!(root_metadata.child_count, Some(6));
    let comedy_metadata = metadata(&state, "0/Comedy").await;
    assert_eq!(comedy_metadata.parent, "0");
    assert_eq!(comedy_metadata.title, "Comedy");
    assert_eq!(comedy_metadata.child_count, Some(3));
    let dune_metadata = metadata(&state, &dune).await;
    assert_eq!(dune_metadata.parent, "0/AudioBooks");
    assert_eq!(dune_metadata.title, "Dune");
    assert_eq!(dune_metadata.child_count, Some(2));

    // The categories are still reachable by id, for a client that kept one.
    let video = browse(&state, "video").await;
    assert_eq!(
        titles(&elements(&video, "container")),
        ["Comedy", "videos"],
        "{video}"
    );
}

#[tokio::test]
async fn folders_layout_root_pages() {
    let temp = tempfile::tempdir().unwrap();
    let state = curated_state(temp.path()).await;
    set_root_container(&state, RootContainer::Folders);

    let all = elements(&browse(&state, "0").await, "container");
    let mut seen = Vec::new();
    for start in (0..6).step_by(2) {
        let page = browse_page(&state, "0", "BrowseDirectChildren", start, 2).await;
        assert_eq!(total_matches(&page), 6, "{page}");
        let containers = elements(&page, "container");
        let items = elements(&page, "item");
        assert_eq!(containers.len() + items.len(), 2, "{page}");
        seen.extend(containers.into_iter().chain(items).map(|e| e.title));
    }
    seen.sort_unstable();
    let mut expected: Vec<String> = all.iter().map(|e| e.title.clone()).collect();
    expected.extend(["cover.jpg".to_owned(), "top.mkv".to_owned()]);
    expected.sort_unstable();
    assert_eq!(seen, expected);
}

#[tokio::test]
async fn folders_layout_lists_one_folder_per_library() {
    let temp = tempfile::tempdir().unwrap();
    let films = temp.path().join("Films");
    write(films.join("Heat.mkv")).await;
    write(films.join("Heat.jpg")).await;
    let films = films.canonicalize().unwrap();
    let state = common::state_over(temp.path(), &films).await;

    let radio = temp.path().join("OldTimeRadio");
    for episode in 1..=3 {
        write(radio.join(format!("Shadow/e{episode}.mp3"))).await;
    }
    let radio = radio.canonicalize().unwrap();
    state
        .media_directories
        .write()
        .await
        .push(MonitoredDirectoryConfig {
            path: radio.to_string_lossy().into_owned(),
            recursive: true,
            case_sensitive: None,
            extensions: None,
            exclude_patterns: None,
            validation_mode: ValidationMode::Skip,
        });
    assert_eq!(scan(&state).await, 5);
    set_root_container(&state, RootContainer::Folders);

    let root = browse(&state, "0").await;
    let libraries = elements(&root, "container");
    assert_eq!(titles(&libraries), ["Films", "OldTimeRadio"], "{root}");
    assert!(elements(&root, "item").is_empty(), "{root}");
    let films_id = &element(&libraries, "Films").id;
    let radio_id = &element(&libraries, "OldTimeRadio").id;
    assert_eq!(films_id, "0/d0");
    assert_eq!(radio_id, "0/d1");
    assert!(libraries.iter().all(|library| library.parent == "0"));
    assert_eq!(element(&libraries, "Films").child_count, Some(2));

    let heat = browse(&state, films_id).await;
    assert_eq!(
        titles(&elements(&heat, "item")),
        ["Heat.jpg", "Heat.mkv"],
        "{heat}"
    );

    let shows = browse(&state, radio_id).await;
    let shadow = element(&elements(&shows, "container"), "Shadow").id.clone();
    assert_eq!(shadow, "0/d1/Shadow");
    assert_eq!(elements(&browse(&state, &shadow).await, "item").len(), 3);

    let library_metadata = metadata(&state, radio_id).await;
    assert_eq!(library_metadata.parent, "0");
    assert_eq!(library_metadata.title, "OldTimeRadio");
    assert_eq!(library_metadata.child_count, Some(1));
    assert_eq!(metadata(&state, "0").await.child_count, Some(2));
}

#[tokio::test]
async fn switching_layout_takes_effect_on_the_next_browse() {
    let temp = tempfile::tempdir().unwrap();
    let state = curated_state(temp.path()).await;

    set_root_container(&state, RootContainer::Folders);
    let folders = browse(&state, "0").await;
    assert!(
        folders.contains("<dc:title>AudioBooks</dc:title>"),
        "{folders}"
    );

    // No content change in between, so nothing has cleared the browse cache:
    // the root must not be answered from what the other layout cached.
    set_root_container(&state, RootContainer::Standard);
    let standard = browse(&state, "0").await;
    assert_eq!(
        titles(&elements(&standard, "container")),
        ["Music", "Pictures", "Radio", "Video"],
        "{standard}"
    );

    // A folder id kept from the folders layout still opens.
    let comedy = browse(&state, "0/Comedy").await;
    assert_eq!(elements(&comedy, "item").len(), 3, "{comedy}");

    set_root_container(&state, RootContainer::Folders);
    let again = browse(&state, "0").await;
    assert_eq!(
        titles(&elements(&again, "container")),
        ["AudioBooks", "Comedy", "Wallpapers", "videos"],
        "{again}"
    );
}
