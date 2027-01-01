//! Issue #74: folders whose names hold `'` or `&` opened empty on a Panasonic TV.
//!
//! The listing named such a folder `video/Andy&apos;s Adventures` inside the
//! DIDL document, which the SOAP envelope escapes once more. The TV read that
//! correctly and, as XML requires, sent the id back escaped:
//! `<ObjectID>video/Andy&apos;s Adventures</ObjectID>`. quick-xml hands that
//! text over in three pieces and the Browse parser kept only the last one, so
//! it looked up `s Adventures`, found nothing and answered with an empty folder.
//!
//! Folder names are now percent-encoded in ids (`video/Andy%27s Adventures`),
//! so there is nothing left for a TV to escape, and the parser reads escaped
//! ids whole for the ids TVs already hold. Encoding also settles a collision
//! the old ids had: a folder called `d0` read as "library 0".
//!
//! These replay what the TV does, against a real scanned library.

mod common;

use axum::{
    body::to_bytes,
    extract::State,
    http::{header::USER_AGENT, HeaderMap, HeaderValue, StatusCode},
};
use vuio_core::{
    config::{MonitoredDirectoryConfig, ValidationMode},
    media::MediaScanner,
    state::AppState,
    web::soap::content_directory_control,
};

/// The Browse request a Panasonic VIERA sends, with `object_id` written into the
/// envelope as it is, so the caller controls how it is escaped.
fn panasonic_browse(object_id: &str, flag: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
 <s:Body>
  <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
   <ObjectID>{object_id}</ObjectID>
   <BrowseFlag>{flag}</BrowseFlag>
   <Filter>dc:title,dc:date,res,res@protocolInfo,res@size,res@duration,res@resolution,upnp:albumArtURI</Filter>
   <StartingIndex>0</StartingIndex>
   <RequestedCount>20</RequestedCount>
   <SortCriteria>+upnp:class,+dc:date</SortCriteria>
  </u:Browse>
 </s:Body>
</s:Envelope>"#
    )
}

/// The DIDL document of a Browse response, with the envelope's escaping undone
/// and the DIDL's own left in place: what the TV holds after reading `Result`.
async fn browse(state: &AppState, object_id: &str, flag: &str) -> String {
    let mut headers = HeaderMap::new();
    headers.insert(
        "soapaction",
        HeaderValue::from_static("\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""),
    );
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("Panasonic MIL DLNA CP UPnP/1.0 DLNADOC/1.50"),
    );
    let response = content_directory_control(
        State(state.clone()),
        None,
        headers,
        panasonic_browse(object_id, flag),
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

/// The `id` attribute of the container titled `title`, exactly as the DIDL
/// document spells it: still escaped, which is how the TV sends it back.
fn container_id(didl: &str, title: &str) -> String {
    didl.split("<container ")
        .find(|container| container.contains(&format!("<dc:title>{title}</dc:title>")))
        .and_then(|container| container.split("id=\"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_else(|| panic!("no container titled {title}: {didl}"))
        .to_owned()
}

fn titles(didl: &str, element: &str) -> Vec<String> {
    didl.split(&format!("<{element} "))
        .skip(1)
        .filter_map(|entry| entry.split("<dc:title>").nth(1))
        .filter_map(|rest| rest.split("</dc:title>").next())
        .map(str::to_owned)
        .collect()
}

async fn write(path: std::path::PathBuf) {
    tokio::fs::create_dir_all(path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(path, b"video").await.unwrap();
}

/// Browse `id` both ways a TV does and check it is the folder `title` (as the
/// DIDL spells it) holding `files`.
async fn assert_folder(state: &AppState, id: &str, title: &str, files: &[&str]) {
    let listing = browse(state, id, "BrowseDirectChildren").await;
    let mut found = titles(&listing, "item");
    found.sort();
    assert_eq!(found, files, "{id}: {listing}");
    assert!(
        listing.contains(&format!("<TotalMatches>{}</TotalMatches>", files.len())),
        "{id}: {listing}"
    );

    let metadata = browse(state, id, "BrowseMetadata").await;
    assert_eq!(titles(&metadata, "container"), [title], "{id}: {metadata}");
    assert!(
        metadata.contains(&format!("childCount=\"{}\"", files.len())),
        "{id}: {metadata}"
    );
}

#[tokio::test]
async fn folders_named_with_xml_specials_open_with_their_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    // `'` and `&` are legal in file names on every platform CI runs on.
    let folders = [
        (
            "Andy's Adventures",
            "Andy%27s Adventures",
            "Andy&apos;s Adventures",
            &["e1.mkv", "e2.mkv", "e3.mkv"][..],
        ),
        (
            "Tom & Jerry",
            "Tom %26 Jerry",
            "Tom &amp; Jerry",
            &["e1.mkv", "e2.mkv"][..],
        ),
        (
            "Rock 'n' Roll & Blues",
            "Rock %27n%27 Roll %26 Blues",
            "Rock &apos;n&apos; Roll &amp; Blues",
            &["e1.mkv"][..],
        ),
    ];
    for (folder, _, _, files) in folders {
        for file in files {
            write(root.join("potty viewing").join(folder).join(file)).await;
        }
    }
    let root = root.canonicalize().unwrap();
    let state = common::state_over(temp.path(), &root).await;
    let scanner = MediaScanner::with_database(state.database.clone());
    scanner.scan_directory_recursive(&root).await.unwrap();

    let video = browse(&state, "video", "BrowseDirectChildren").await;
    let parent_id = container_id(&video, "potty viewing");
    assert_eq!(parent_id, "video/potty viewing");
    let parent = browse(&state, &parent_id, "BrowseDirectChildren").await;

    for (folder, encoded, title, files) in folders {
        // The id carries the name percent-encoded: nothing in it for XML to
        // escape, so the TV sends back exactly what it was given.
        let id = container_id(&parent, title);
        assert_eq!(id, format!("video/potty viewing/{encoded}"), "{folder}");
        assert_folder(&state, &id, title, files).await;

        // An id from before the encoding, which a TV may still hold, written
        // into the request escaped as the Panasonic does.
        assert_folder(
            &state,
            &format!("video/potty viewing/{title}"),
            title,
            files,
        )
        .await;
    }
}

/// With more than one library, `video/d1` is "the second library". A folder
/// really called `d1` used to be read as that marker and opened the library
/// instead of itself; with one library, a folder `d0` opened the library root.
#[tokio::test]
async fn folders_named_like_library_markers_open_themselves() {
    let temp = tempfile::tempdir().unwrap();
    let films = temp.path().join("Films");
    write(films.join("d0/a.mkv")).await;
    write(films.join("d1/b.mkv")).await;
    write(films.join("d1/c.mkv")).await;
    write(films.join("d1 Extras/x.mkv")).await;
    write(films.join("top.mkv")).await;
    let films = films.canonicalize().unwrap();
    let state = common::state_over(temp.path(), &films).await;
    let scanner = MediaScanner::with_database(state.database.clone());
    scanner.scan_directory_recursive(&films).await.unwrap();

    // One library: its folders sit right under `video`.
    let video = browse(&state, "video", "BrowseDirectChildren").await;
    assert_eq!(container_id(&video, "d0"), "video/%640");
    assert_eq!(container_id(&video, "d1"), "video/%641");
    assert_eq!(container_id(&video, "d1 Extras"), "video/d1 Extras");
    assert_folder(&state, "video/%640", "d0", &["a.mkv"]).await;
    assert_folder(&state, "video/%641", "d1", &["b.mkv", "c.mkv"]).await;
    assert_folder(&state, "video/d1 Extras", "d1 Extras", &["x.mkv"]).await;

    // Two libraries: `d0` and `d1` now also name Films and Series.
    let series = temp.path().join("Series");
    write(series.join("e1.mkv")).await;
    write(series.join("e2.mkv")).await;
    write(series.join("e3.mkv")).await;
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
    scanner.scan_directory_recursive(&series).await.unwrap();
    // What the server does when the library set changes: cached listings of
    // the one-library layout are stale.
    state
        .content_update_id
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);

    let video = browse(&state, "video", "BrowseDirectChildren").await;
    assert_eq!(container_id(&video, "Films"), "video/d0");
    assert_eq!(container_id(&video, "Series"), "video/d1");
    // A library's own BrowseMetadata names it, not `d1`.
    assert_folder(
        &state,
        "video/d1",
        "Series",
        &["e1.mkv", "e2.mkv", "e3.mkv"],
    )
    .await;

    let films_listing = browse(&state, "video/d0", "BrowseDirectChildren").await;
    assert_eq!(container_id(&films_listing, "d0"), "video/d0/%640");
    assert_eq!(container_id(&films_listing, "d1"), "video/d0/%641");
    assert_folder(&state, "video/d0/%640", "d0", &["a.mkv"]).await;
    assert_folder(&state, "video/d0/%641", "d1", &["b.mkv", "c.mkv"]).await;
    assert_folder(&state, "video/d0/d1 Extras", "d1 Extras", &["x.mkv"]).await;
}

/// An id no listing could mint, such as one that climbs out of the library, is
/// an empty folder rather than a path joined onto the library root.
#[tokio::test]
async fn ids_that_leave_the_library_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    write(root.join("Movies/a.mkv")).await;
    write(temp.path().join("outside/b.mkv")).await;
    let root = root.canonicalize().unwrap();
    let state = common::state_over(temp.path(), &root).await;
    let scanner = MediaScanner::with_database(state.database.clone());
    scanner.scan_directory_recursive(&root).await.unwrap();

    for id in [
        "video/..",
        "video/%2E%2E",
        "video/Movies/%2E%2E/%2E%2E/outside",
    ] {
        let listing = browse(&state, id, "BrowseDirectChildren").await;
        assert!(
            listing.contains("<TotalMatches>0</TotalMatches>"),
            "{id}: {listing}"
        );
    }
}
