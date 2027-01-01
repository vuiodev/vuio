//! End-to-end checks that a television discovered by SSDP is recognised from
//! its UPnP description even when its HTTP requests carry no User-Agent, and
//! that the recognised profile reaches the DIDL and the media response.

#![cfg(feature = "casting")]

mod common;

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header::USER_AGENT, Request, StatusCode},
};
use std::net::SocketAddr;
use tempfile::tempdir;
use tower::ServiceExt;
use vuio_core::casting::{
    PairingStatus, PlaybackAction, RendererCapabilities, RendererDevice, RendererEndpoint,
    RendererProtocol,
};
use vuio_core::database::{MediaFile, MediaRepository};
use vuio_core::state::AppState;
use vuio_core::web::create_router;

fn browse_request() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
  <s:Body>
    <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
      <ObjectID>video</ObjectID>
      <BrowseFlag>BrowseDirectChildren</BrowseFlag>
      <Filter>*</Filter>
      <StartingIndex>0</StartingIndex>
      <RequestedCount>10</RequestedCount>
      <SortCriteria></SortCriteria>
    </u:Browse>
  </s:Body>
</s:Envelope>"#
        .to_string()
}

/// A library with one film and its sidecar subtitle, a real `AppState`, and
/// the film's media id.
async fn state_with_subtitled_film(temp: &tempfile::TempDir) -> (AppState, i64) {
    let media_root = temp.path().join("media");
    tokio::fs::create_dir_all(&media_root)
        .await
        .expect("create media directory");
    let root = std::fs::canonicalize(&media_root).expect("canonical media directory");
    let video = root.join("movie.mkv");
    tokio::fs::write(&video, b"video")
        .await
        .expect("write video");
    tokio::fs::write(
        root.join("movie.srt"),
        "1\n00:00:00,000 --> 00:00:01,000\nHello\n",
    )
    .await
    .expect("write subtitle");

    let state = common::state_over(temp.path(), &root).await;
    let file_id = state
        .database
        .store_media_file(&MediaFile::new(video, 5, "video/x-matroska".to_string()))
        .await
        .expect("index video");
    state
        .database
        .set_subtitle_available(&[file_id], true)
        .await
        .expect("mark subtitle available");
    (state, file_id)
}

async fn seed_tv(
    state: &AppState,
    ip: &str,
    manufacturer: &str,
    model_name: &str,
    model_number: &str,
    model_description: &str,
    friendly_name: &str,
) {
    let control_url = format!("http://{ip}:9197/upnp/control/AVTransport1");
    let location_url = format!("http://{ip}:9197/upnp/description.xml");
    state
        .discovered_tvs
        .replace(vec![RendererDevice {
            id: "uuid:tv".to_string(),
            friendly_name: friendly_name.to_string(),
            control_url: control_url.clone(),
            location_url: location_url.clone(),
            model_name: model_name.to_string(),
            model_number: model_number.to_string(),
            model_description: model_description.to_string(),
            manufacturer: manufacturer.to_string(),
            protocol: RendererProtocol::Dlna,
            pairing: PairingStatus::NotRequired,
            capabilities: RendererCapabilities {
                video: true,
                audio: true,
                image: true,
                playlists: true,
                controls: vec![PlaybackAction::Play],
            },
            endpoint: RendererEndpoint::Dlna {
                control_url,
                location_url,
            },
        }])
        .await;
}

async fn browse_from(state: &AppState, peer: SocketAddr) -> String {
    browse_from_with_user_agent(state, peer, "").await
}

async fn browse_from_with_user_agent(
    state: &AppState,
    peer: SocketAddr,
    user_agent: &'static str,
) -> String {
    let request = Request::builder()
        .method("POST")
        .uri("/control/ContentDirectory")
        .extension(ConnectInfo(peer))
        .header(
            "soapaction",
            "\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\"",
        )
        .header(USER_AGENT, user_agent)
        .body(Body::from(browse_request()))
        .expect("build browse request");
    let response = create_router(state.clone())
        .oneshot(request)
        .await
        .expect("browse through router");
    assert_eq!(response.status(), StatusCode::OK);
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("read browse response")
            .to_vec(),
    )
    .expect("browse response is UTF-8")
}

async fn media_get_from(
    state: &AppState,
    peer: SocketAddr,
    file_id: i64,
) -> axum::response::Response {
    media_get_from_with_user_agent(state, peer, file_id, "").await
}

async fn media_get_from_with_user_agent(
    state: &AppState,
    peer: SocketAddr,
    file_id: i64,
    user_agent: &'static str,
) -> axum::response::Response {
    let request = Request::builder()
        .method("GET")
        .uri(format!("/media/{file_id}"))
        .extension(ConnectInfo(peer))
        .header(USER_AGENT, user_agent)
        .body(Body::empty())
        .expect("build media request");
    create_router(state.clone())
        .oneshot(request)
        .await
        .expect("media through router")
}

#[tokio::test]
async fn discovered_philips_tv_gets_the_caption_handshake() {
    let temp = tempdir().expect("temporary directory");
    let (state, file_id) = state_with_subtitled_film(&temp).await;
    seed_tv(
        &state,
        "192.168.1.50",
        "Philips",
        "Philips TV DMR",
        "2k15MTK",
        "UPnP Media Renderer 1.0",
        "50PUS6523/12",
    )
    .await;
    let peer: SocketAddr = "192.168.1.50:50000".parse().unwrap();

    let browse = browse_from(&state, peer).await;
    assert!(
        browse.contains("CaptionInfoEx"),
        "a Philips television reads sec:CaptionInfoEx: {browse}"
    );
    assert!(browse.contains(&format!("/media/{file_id}/subtitle")));

    let media = media_get_from(&state, peer, file_id).await;
    let caption = media
        .headers()
        .get("captioninfo.sec")
        .and_then(|value| value.to_str().ok());
    assert!(
        caption.is_some_and(|url| url.ends_with(&format!("/media/{file_id}/subtitle"))),
        "a Philips television is told where the subtitle is, got {caption:?}"
    );
    // Philips does not take Samsung's MIME overrides.
    assert_eq!(
        media
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("video/x-matroska")
    );
}

#[tokio::test]
async fn disabling_subtitles_hides_didl_captions_and_caption_info_headers() {
    let temp = tempdir().expect("temporary directory");
    let (state, file_id) = state_with_subtitled_film(&temp).await;
    seed_tv(
        &state,
        "192.168.1.39",
        "Samsung Electronics",
        "UE49KS7000",
        "AllShare1.0",
        "Samsung TV DMR",
        "Living Room",
    )
    .await;
    let peer: SocketAddr = "192.168.1.39:50000".parse().unwrap();

    let mut config = (*state.current_config()).clone();
    config.media.subtitles_enabled = false;
    state.live_config.store(std::sync::Arc::new(config));

    let browse = browse_from(&state, peer).await;
    assert!(browse.contains(&format!("/media/{file_id}")), "{browse}");
    assert!(!browse.contains("CaptionInfoEx"), "{browse}");
    assert!(!browse.contains("text/srt"), "{browse}");
    assert!(!browse.contains("/subtitle"), "{browse}");

    let media = media_get_from(&state, peer, file_id).await;
    assert!(media.headers().get("captioninfo.sec").is_none());
}

#[tokio::test]
async fn vlc_upnp_browser_is_offered_the_srt_resource() {
    let temp = tempdir().expect("temporary directory");
    let (state, file_id) = state_with_subtitled_film(&temp).await;
    let peer: SocketAddr = "192.168.1.60:50000".parse().unwrap();

    // What VLC's UPnP browser sends on its Browse request: libupnp's default
    // User-Agent, with no VLC or LibVLC in it.
    let browse = browse_from_with_user_agent(
        &state,
        peer,
        "Darwin/27.3.0, UPnP/1.0, Portable SDK for UPnP devices/1.14.13",
    )
    .await;
    assert!(
        browse.contains("http-get:*:text/srt:*"),
        "VLC reads a text/srt resource as its subtitle slave: {browse}"
    );
    assert!(browse.contains(&format!("/media/{file_id}/subtitle")));
    assert!(
        !browse.contains("CaptionInfoEx"),
        "CaptionInfoEx is Samsung/Philips only: {browse}"
    );

    // VLC's media requests identify themselves with the VLC User-Agent; it
    // takes the subtitle from the DIDL resource, not the Samsung header.
    let media =
        media_get_from_with_user_agent(&state, peer, file_id, "VLC/3.0.21 LibVLC/3.0.21").await;
    assert!(media.headers().get("captioninfo.sec").is_none());
}

#[tokio::test]
async fn discovered_hisense_tv_gets_the_plain_srt_resource() {
    let temp = tempdir().expect("temporary directory");
    let (state, file_id) = state_with_subtitled_film(&temp).await;
    seed_tv(
        &state,
        "192.168.1.51",
        "Hisense",
        "LTDN42K680XWSEU3D4742",
        "",
        "",
        "LTDN42K680XWSEU3D4742",
    )
    .await;
    let peer: SocketAddr = "192.168.1.51:50000".parse().unwrap();

    let browse = browse_from(&state, peer).await;
    assert!(
        browse.contains("http-get:*:text/srt:*"),
        "a generic television is offered the standard sidecar subtitle resource: {browse}"
    );
    assert!(browse.contains(&format!("/media/{file_id}/subtitle")));
    assert!(
        !browse.contains("CaptionInfoEx"),
        "CaptionInfoEx is Samsung/Philips only: {browse}"
    );

    let media = media_get_from(&state, peer, file_id).await;
    assert!(media.headers().get("captioninfo.sec").is_none());
}

#[tokio::test]
async fn discovered_panasonic_tv_gets_pv_subtitle_attributes() {
    let temp = tempdir().expect("temporary directory");
    let (state, _file_id) = state_with_subtitled_film(&temp).await;
    seed_tv(
        &state,
        "192.168.1.52",
        "Panasonic",
        "Panasonic VIErA",
        "GT50",
        "",
        "VIERA GT50 Series",
    )
    .await;
    let peer: SocketAddr = "192.168.1.52:50000".parse().unwrap();

    let browse = browse_from(&state, peer).await;
    assert!(
        browse.contains("pv:subtitleFileUri"),
        "a Panasonic television reads pv:subtitleFileUri: {browse}"
    );
    assert!(browse.contains("pv:subtitleFileType=&quot;SRT&quot;"));
}

#[tokio::test]
async fn discovered_lg_tv_gets_its_subtitle_quirks() {
    let temp = tempdir().expect("temporary directory");
    let (state, file_id) = state_with_subtitled_film(&temp).await;
    seed_tv(
        &state,
        "192.168.1.53",
        "LG Electronics",
        "LG Smart TV",
        "55UJ652T-TB",
        "LG WebOSTV DMRplus",
        "[LG] webOS TV",
    )
    .await;
    let peer: SocketAddr = "192.168.1.53:50000".parse().unwrap();

    let browse = browse_from(&state, peer).await;
    assert!(browse.contains("pv:subtitleFileUri"));
    assert!(browse.contains("http-get:*:text/srt:*"));
    assert!(browse.contains(&format!("/media/{file_id}/subtitle")));
}

#[tokio::test]
async fn discovered_sony_bluray_player_gets_its_mime_override() {
    let temp = tempdir().expect("temporary directory");
    let (state, file_id) = state_with_subtitled_film(&temp).await;
    seed_tv(
        &state,
        "192.168.1.54",
        "Sony Corporation",
        "Blu-ray Disc Player",
        "",
        "",
        "Blu-ray Disc Player",
    )
    .await;
    let peer: SocketAddr = "192.168.1.54:50000".parse().unwrap();

    let media = media_get_from(&state, peer, file_id).await;
    assert_eq!(
        media
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("video/divx")
    );
}

#[tokio::test]
async fn discovered_samsung_tv_keeps_samsung_mime_and_captions() {
    let temp = tempdir().expect("temporary directory");
    let (state, file_id) = state_with_subtitled_film(&temp).await;
    seed_tv(
        &state,
        "192.168.1.39",
        "Samsung Electronics",
        "UE49KS7000",
        "AllShare1.0",
        "Samsung TV DMR",
        "Living Room",
    )
    .await;
    let peer: SocketAddr = "192.168.1.39:50000".parse().unwrap();

    let media = media_get_from(&state, peer, file_id).await;
    assert_eq!(
        media
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("video/x-mkv")
    );
    assert!(media.headers().get("captioninfo.sec").is_some());
}
