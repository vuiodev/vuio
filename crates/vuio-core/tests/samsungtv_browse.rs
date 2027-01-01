use axum::{
    body::to_bytes,
    extract::State,
    http::{header::USER_AGENT, HeaderMap, HeaderValue, StatusCode},
};
use std::sync::Arc;
use tempfile::tempdir;
use vuio_core::{
    config::{AppConfig, MonitoredDirectoryConfig, ValidationMode},
    database::{sqlite::SqliteDatabase, DatabaseManager, MediaFile, MediaRepository},
    lifecycle::ApplicationStats,
    platform::{
        diagnostics::SystemDiagnosticsSampler, filesystem::create_platform_filesystem_manager,
        PlatformInfo,
    },
    runtime_state::{
        ActiveCastRegistry, BookmarkRegistry, BrowseResponseCache, BOOKMARK_MAX_ENTRIES,
    },
    state::AppState,
    web::{diagnostics::WebHandlerMetrics, soap::content_directory_control},
};

fn browse_request(object_id: &str, starting_index: u32, requested_count: u32) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
  <s:Body>
    <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
      <ObjectID>{object_id}</ObjectID>
      <BrowseFlag>BrowseDirectChildren</BrowseFlag>
      <Filter>*</Filter>
      <StartingIndex>{starting_index}</StartingIndex>
      <RequestedCount>{requested_count}</RequestedCount>
      <SortCriteria></SortCriteria>
    </u:Browse>
  </s:Body>
</s:Envelope>"#
    )
}

fn browse_metadata_request(object_id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
  <s:Body>
    <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
      <ObjectID>{object_id}</ObjectID>
      <BrowseFlag>BrowseMetadata</BrowseFlag>
      <Filter>*</Filter>
      <StartingIndex>0</StartingIndex>
      <RequestedCount>0</RequestedCount>
      <SortCriteria></SortCriteria>
    </u:Browse>
  </s:Body>
</s:Envelope>"#
    )
}

async fn browse(state: AppState, object_id: &str, start: u32, count: u32) -> String {
    let mut headers = HeaderMap::new();
    headers.insert(
        "soapaction",
        HeaderValue::from_static("\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""),
    );
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("DLNADOC/1.50 SEC_HHP_[TV]UE40D7000/1.0"),
    );
    let response = content_directory_control(
        State(state),
        None,
        headers,
        browse_request(object_id, start, count),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    String::from_utf8(
        to_bytes(response.into_body(), 128 * 1024)
            .await
            .expect("read Browse response")
            .to_vec(),
    )
    .expect("Browse response is UTF-8")
}

async fn browse_samsung_metadata(state: AppState, object_id: &str) -> String {
    let mut headers = HeaderMap::new();
    headers.insert(
        "soapaction",
        HeaderValue::from_static("\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""),
    );
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("DLNADOC/1.50 SEC_HHP_[TV]UE40D7000/1.0"),
    );
    let response = content_directory_control(
        State(state),
        None,
        headers,
        browse_metadata_request(object_id),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    String::from_utf8(
        to_bytes(response.into_body(), 128 * 1024)
            .await
            .expect("read BrowseMetadata response")
            .to_vec(),
    )
    .expect("BrowseMetadata response is UTF-8")
}

async fn samsungtv_state_with_video(temp: &tempfile::TempDir) -> (AppState, i64) {
    let media_root = temp.path().join("mediatest");
    tokio::fs::create_dir(&media_root)
        .await
        .expect("create media directory");
    let canonical_root = media_root
        .canonicalize()
        .expect("canonical media directory");
    let video_path = canonical_root.join("movie.mkv");
    tokio::fs::write(&video_path, b"video")
        .await
        .expect("write video");
    tokio::fs::write(
        canonical_root.join("movie.srt"),
        "1\n00:00:00,000 --> 00:00:01,000\nHello\n",
    )
    .await
    .expect("write sidecar subtitle");

    let database = Arc::new(
        SqliteDatabase::new(temp.path().join("media.db"))
            .await
            .expect("create database"),
    );
    database.initialize().await.expect("initialize database");
    let file_id = database
        .store_media_file(&MediaFile::new(
            video_path,
            5,
            "video/x-matroska".to_string(),
        ))
        .await
        .expect("index video");

    let monitored_directory = MonitoredDirectoryConfig {
        path: media_root.to_string_lossy().into_owned(),
        recursive: false,
        case_sensitive: None,
        extensions: Some(vec!["mkv".to_string()]),
        exclude_patterns: None,
        validation_mode: ValidationMode::Warn,
    };
    let mut config = AppConfig::default();
    config.server.ip = Some("127.0.0.1".to_string());
    config.media.directories = vec![monitored_directory.clone()];
    let config = Arc::new(config);
    let state = AppState {
        config: config.clone(),
        config_source: std::sync::Arc::new(vuio_core::state::ConfigSource::default()),
        http_binding: std::sync::Arc::new(vuio_core::state::HttpBinding::new(8080)),
        live_config: Arc::new(vuio_core::state::LiveConfig::new(config.clone())),
        media_directories: Arc::new(tokio::sync::RwLock::new(vec![monitored_directory])),
        unavailable_roots: Arc::new(tokio::sync::RwLock::new(std::collections::HashSet::new())),
        database,
        auth: Arc::new(vuio_core::web::auth::AuthState::testing()),
        platform_info: Arc::new(PlatformInfo::detect().await.expect("detect platform")),
        filesystem_manager: Arc::from(create_platform_filesystem_manager()),
        content_update_id: Arc::new(std::sync::atomic::AtomicU32::new(1)),
        web_metrics: Arc::new(WebHandlerMetrics::new()),
        runtime_diagnostics: Arc::new(SystemDiagnosticsSampler::new()),
        lifecycle_stats: Arc::new(ApplicationStats::new()),
        bookmarks: Arc::new(tokio::sync::Mutex::new(BookmarkRegistry::new(
            BOOKMARK_MAX_ENTRIES,
        ))),
        log_file_path: temp.path().join("vuio.log"),
        browse_cache: Arc::new(tokio::sync::Mutex::new(BrowseResponseCache::new())),
        active_monitors: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        active_casts: Arc::new(tokio::sync::Mutex::new(ActiveCastRegistry::new())),
        #[cfg(feature = "mediainfo")]
        mediainfo_job: Arc::new(tokio::sync::Mutex::new(Default::default())),
        #[cfg(feature = "casting")]
        discovered_tvs: Arc::new(vuio_core::runtime_state::RendererCache::new()),
        upnp_subscriptions: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        #[cfg(feature = "radio")]
        radio: Arc::new(Default::default()),
        #[cfg(feature = "transcode")]
        transcode: Arc::new(Default::default()),
        cancellation: tokio_util::sync::CancellationToken::new(),
        background_tasks: tokio_util::task::TaskTracker::new(),
    };
    (state, file_id)
}

#[tokio::test]
#[cfg_attr(
    target_os = "freebsd",
    ignore = "SIGSEGV in FreeBSD CI QEMU guest (samsungtv browse harness)"
)]
async fn samsungtv_basicview_object_ids_alias_to_video_root() {
    let temp = tempdir().expect("temporary test directory");
    let (state, _file_id) = samsungtv_state_with_video(&temp).await;

    let expected = browse(state.clone(), "video", 0, 10).await;
    assert!(expected.contains("movie.mkv"));
    assert!(expected.contains("&lt;item "));

    // FeatureList id "2" and DCM10 id "V" must return the same video listing,
    // not an empty filesystem browse of path "2" / "V".
    for object_id in ["2", "V"] {
        let aliased = browse(state.clone(), object_id, 0, 10).await;
        assert!(
            aliased.contains("movie.mkv"),
            "ObjectID {object_id} should list video files"
        );
        assert!(
            aliased.contains("&lt;item "),
            "ObjectID {object_id} should return DIDL items"
        );
        assert_eq!(
            aliased.matches("&lt;item ").count(),
            expected.matches("&lt;item ").count()
        );
    }
}

#[tokio::test]
#[cfg_attr(
    target_os = "freebsd",
    ignore = "SIGSEGV in FreeBSD CI QEMU guest (samsungtv browse harness)"
)]
async fn samsungtv_browse_metadata_reports_child_count() {
    let temp = tempdir().expect("temporary test directory");
    let (state, _file_id) = samsungtv_state_with_video(&temp).await;

    let children = browse(state.clone(), "video", 0, 10).await;
    assert!(children.contains("movie.mkv"));

    let root = browse(state.clone(), "0", 0, 10).await;
    assert!(
        root.contains("childCount=&quot;1&quot;") || root.contains("childCount=\"1\""),
        "root containers must advertise childCount for Samsung"
    );

    let metadata = browse_samsung_metadata(state, "video").await;
    assert!(metadata.contains("<NumberReturned>1</NumberReturned>"));
    assert!(metadata.contains("<TotalMatches>1</TotalMatches>"));
    assert!(
        metadata.contains("childCount=&quot;1&quot;") || metadata.contains("childCount=\"1\""),
        "BrowseMetadata must include non-zero childCount, got: {metadata}"
    );
    assert!(
        !metadata.contains("movie.mkv"),
        "BrowseMetadata must return the container, not its children"
    );
}

/// Seed the renderer discovery of issue #79: `[TV] Samsung 7 Series (49)`
/// at 192.168.1.39, the address its empty-User-Agent requests come from.
#[cfg(feature = "casting")]
async fn seed_samsung_tv_async(state: &AppState) {
    use vuio_core::casting::{
        PairingStatus, PlaybackAction, RendererCapabilities, RendererDevice, RendererEndpoint,
        RendererProtocol,
    };
    let control_url = "http://192.168.1.39:9197/upnp/control/AVTransport1".to_string();
    let location_url = "http://192.168.1.39:9197/upnp/description.xml".to_string();
    state
        .discovered_tvs
        .replace(vec![RendererDevice {
            id: "uuid:samsung-tv".to_string(),
            friendly_name: "[TV] Samsung 7 Series (49)".to_string(),
            control_url: control_url.clone(),
            location_url: location_url.clone(),
            model_name: "UE49KS7000".to_string(),
            model_number: "AllShare1.0".to_string(),
            model_description: "Samsung TV DMR".to_string(),
            manufacturer: "Samsung Electronics".to_string(),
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

/// Issue #79: a Samsung set sends an empty User-Agent, so it used to be
/// browsed as `Standard` and never handed the `sec:CaptionInfoEx` element
/// that tells it where the sidecar subtitle is — even though discovery
/// knows the set by name at the very address it browses from.
#[cfg(feature = "casting")]
#[tokio::test]
async fn empty_user_agent_from_a_discovered_samsung_gets_the_subtitle_didl() {
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;
    use tower::ServiceExt;
    use vuio_core::web::create_router;

    let temp = tempdir().expect("temporary test directory");
    let (state, file_id) = samsungtv_state_with_video(&temp).await;
    state
        .database
        .set_subtitle_available(&[file_id], true)
        .await
        .expect("mark subtitle available");
    seed_samsung_tv_async(&state).await;

    let browse_from = |peer: SocketAddr| {
        axum::http::Request::builder()
            .method("POST")
            .uri("/control/ContentDirectory")
            .extension(ConnectInfo(peer))
            .header(
                "soapaction",
                "\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\"",
            )
            .header(USER_AGENT, "")
            .body(axum::body::Body::from(browse_request("video", 0, 10)))
            .expect("build browse request")
    };

    let router = create_router(state.clone());

    let from_tv: SocketAddr = "192.168.1.39:50000".parse().unwrap();
    let response = router
        .clone()
        .oneshot(browse_from(from_tv))
        .await
        .expect("browse through router");
    assert_eq!(response.status(), StatusCode::OK);
    let body = String::from_utf8(
        to_bytes(response.into_body(), 128 * 1024)
            .await
            .expect("read browse response")
            .to_vec(),
    )
    .expect("browse response is UTF-8");
    assert!(
        body.contains("CaptionInfoEx"),
        "the discovered Samsung set must be offered the subtitle: {body}"
    );
    assert!(
        body.contains(&format!("/media/{file_id}/subtitle")),
        "CaptionInfoEx must name the sidecar endpoint: {body}"
    );
    assert!(
        body.contains("video/x-mkv"),
        "and recognised as Samsung for its resource MIME too: {body}"
    );

    // The same request from an address discovery does not know is still
    // Standard, and gets neither.
    let from_stranger: SocketAddr = "192.168.1.99:50000".parse().unwrap();
    let response = router
        .oneshot(browse_from(from_stranger))
        .await
        .expect("browse through router");
    assert_eq!(response.status(), StatusCode::OK);
    let body = String::from_utf8(
        to_bytes(response.into_body(), 128 * 1024)
            .await
            .expect("read browse response")
            .to_vec(),
    )
    .expect("browse response is UTF-8");
    assert!(
        !body.contains("CaptionInfoEx"),
        "an unidentified stranger must not be handed the Samsung DIDL: {body}"
    );
    assert!(
        body.contains("video/x-matroska"),
        "the stranger keeps the stored MIME: {body}"
    );
}

/// The playback half of issue #79: the same empty-User-Agent set's media
/// GET must carry `CaptionInfo.sec` without it having to ask, because it
/// was never told in the DIDL that there was anything to ask for.
#[cfg(feature = "casting")]
#[tokio::test]
async fn empty_user_agent_from_a_discovered_samsung_gets_caption_info_header() {
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;
    use tower::ServiceExt;
    use vuio_core::web::create_router;

    let temp = tempdir().expect("temporary test directory");
    let (state, file_id) = samsungtv_state_with_video(&temp).await;
    state
        .database
        .set_subtitle_available(&[file_id], true)
        .await
        .expect("mark subtitle available");
    seed_samsung_tv_async(&state).await;

    let router = create_router(state.clone());
    let from_tv: SocketAddr = "192.168.1.39:50000".parse().unwrap();
    let request = axum::http::Request::builder()
        .method("GET")
        .uri(format!("/media/{file_id}"))
        .extension(ConnectInfo(from_tv))
        .header(USER_AGENT, "")
        .body(axum::body::Body::empty())
        .expect("build media request");
    let response = router.oneshot(request).await.expect("media through router");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("captioninfo.sec")
            .and_then(|value| value.to_str().ok()),
        Some(format!("http://127.0.0.1:8080/media/{file_id}/subtitle").as_str()),
        "a known Samsung set is told where the subtitle is, unasked"
    );
    assert_eq!(
        response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("video/x-mkv")
    );
}

/// Issue #79: the television asks `BrowseMetadata` for the video item (`35`)
/// right before playing it. That answer has to be the item's own DIDL, with
/// its `<res>` and `<sec:CaptionInfoEx>` — answering with a container leaves
/// the set without a subtitle to ask for, even after the folder listing and
/// media headers are right.
#[cfg(feature = "casting")]
#[tokio::test]
async fn browse_metadata_for_a_media_item_returns_the_item_didl_with_its_subtitle() {
    use axum::extract::{ConnectInfo, Extension};
    use std::net::SocketAddr;

    let temp = tempdir().expect("temporary test directory");
    let (state, file_id) = samsungtv_state_with_video(&temp).await;
    state
        .database
        .set_subtitle_available(&[file_id], true)
        .await
        .expect("mark subtitle available");
    seed_samsung_tv_async(&state).await;

    let mut headers = HeaderMap::new();
    headers.insert(
        "soapaction",
        HeaderValue::from_static("\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""),
    );
    let peer: SocketAddr = "192.168.1.39:50000".parse().unwrap();
    let response = content_directory_control(
        State(state),
        Some(Extension(ConnectInfo(peer))),
        headers,
        browse_metadata_request(&file_id.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = String::from_utf8(
        to_bytes(response.into_body(), 128 * 1024)
            .await
            .expect("read BrowseMetadata response")
            .to_vec(),
    )
    .expect("BrowseMetadata response is UTF-8");

    assert!(
        body.contains("&lt;item "),
        "BrowseMetadata for a file must return the item DIDL: {body}"
    );
    assert!(
        !body.contains("&lt;container "),
        "BrowseMetadata for a file must not return a container: {body}"
    );
    assert!(
        body.contains("CaptionInfoEx"),
        "the item DIDL must carry the subtitle advertisement: {body}"
    );
    assert!(
        body.contains(&format!("/media/{file_id}/subtitle")),
        "the advertisement must point at the sidecar endpoint: {body}"
    );
    assert!(
        body.contains(&format!("/media/{file_id}")),
        "the item DIDL must carry the media resource URL: {body}"
    );
    assert!(
        body.contains("&lt;NumberReturned&gt;1&lt;/NumberReturned&gt;")
            || body.contains("<NumberReturned>1</NumberReturned>"),
        "one item returned: {body}"
    );
}
