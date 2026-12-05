//! Issue #74: folders whose names hold `'` or `&` opened empty on a Panasonic TV.
//!
//! The listing names such a folder `video/Andy&apos;s Adventures` inside the
//! DIDL document, which the SOAP envelope escapes once more. The TV reads that
//! correctly and, as XML requires, sends the id back escaped:
//! `<ObjectID>video/Andy&apos;s Adventures</ObjectID>`. quick-xml hands that
//! text over in three pieces and the Browse parser kept only the last one, so
//! it looked up `s Adventures`, found nothing and answered with an empty folder.
//! These replay what the TV does, against a real scanned library.

mod common;

use axum::{
    body::to_bytes,
    extract::State,
    http::{header::USER_AGENT, HeaderMap, HeaderValue, StatusCode},
};
use vuio_core::{media::MediaScanner, state::AppState, web::soap::content_directory_control};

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

#[tokio::test]
async fn folders_named_with_xml_specials_open_with_their_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    // `'` and `&` are legal in file names on every platform CI runs on.
    let folders = [
        ("Andy's Adventures", "Andy&apos;s Adventures", 3),
        ("Tom & Jerry", "Tom &amp; Jerry", 2),
        (
            "Rock 'n' Roll & Blues",
            "Rock &apos;n&apos; Roll &amp; Blues",
            1,
        ),
    ];
    for (folder, _, episodes) in folders {
        for episode in 1..=episodes {
            write(
                root.join("potty viewing")
                    .join(folder)
                    .join(format!("e{episode}.mkv")),
            )
            .await;
        }
    }
    let root = root.canonicalize().unwrap();
    let state = common::state_over(temp.path(), &root).await;
    let scanner = MediaScanner::with_database(state.database.clone());
    scanner.scan_directory_recursive(&root).await.unwrap();

    let video = browse(&state, "video", "BrowseDirectChildren").await;
    let parent_id = container_id(&video, "potty viewing");
    let parent = browse(&state, &parent_id, "BrowseDirectChildren").await;

    for (folder, escaped, episodes) in folders {
        // The listing escapes the name inside the DIDL document, the way XML
        // says to, and the TV sends that spelling straight back.
        let id = container_id(&parent, escaped);
        assert_eq!(id, format!("video/potty viewing/{escaped}"), "{folder}");

        let listing = browse(&state, &id, "BrowseDirectChildren").await;
        let expected: Vec<String> = (1..=episodes).map(|e| format!("e{e}.mkv")).collect();
        let mut found = titles(&listing, "item");
        found.sort();
        assert_eq!(found, expected, "{folder}: {listing}");
        assert!(
            listing.contains(&format!("<TotalMatches>{episodes}</TotalMatches>")),
            "{folder}: {listing}"
        );

        let metadata = browse(&state, &id, "BrowseMetadata").await;
        assert_eq!(titles(&metadata, "container"), [escaped], "{folder}");
        assert!(
            metadata.contains(&format!("childCount=\"{episodes}\"")),
            "{folder}: {metadata}"
        );
    }
}
