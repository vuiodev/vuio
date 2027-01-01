//! End-to-end checks for sidecar subtitle discovery: language-tagged names,
//! subtitle subfolders, and selecting/serving a specific track.

#![cfg(feature = "casting")]

mod common;

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use tempfile::tempdir;
use tower::ServiceExt;
use vuio_core::state::AppState;
use vuio_core::web::create_router;

async fn get(state: &AppState, uri: &str) -> (StatusCode, Vec<u8>, Option<String>) {
    let response = create_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(uri)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("serve request");
    let status = response.status();
    let content_type = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("read body")
        .to_vec();
    (status, body, content_type)
}

async fn write(path: &std::path::Path, contents: &str) {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.expect("create dir");
    }
    tokio::fs::write(path, contents).await.expect("write file");
}

#[tokio::test]
async fn subtitles_in_language_tags_and_subfolders_are_listed_and_selectable() {
    let temp = tempdir().expect("temp");
    let media_root = temp.path().join("media");
    tokio::fs::create_dir_all(&media_root)
        .await
        .expect("create media dir");
    let root = std::fs::canonicalize(&media_root).expect("canonical root");
    let video = root.join("Episode 1.mkv");
    write(&video, "video").await;
    write(
        &root.join("Episode 1.es.srt"),
        "1\n00:00:00,000 --> 00:00:01,000\nHola\n",
    )
    .await;
    write(
        &root.join("Subtitles/English/Episode 1.srt"),
        "1\n00:00:00,000 --> 00:00:01,000\nHello\n",
    )
    .await;
    write(
        &root.join("Subs/Episode 1.en.forced.srt"),
        "1\n00:00:00,000 --> 00:00:01,000\nForced English\n",
    )
    .await;
    let other = root.join("Other.mkv");
    write(&other, "video").await;

    let state = common::state_over(temp.path(), &root).await;
    let files = common::scan_into(&state).await;
    let id = files
        .iter()
        .find(|file| file.filename == "Episode 1.mkv")
        .and_then(|file| file.id)
        .expect("episode id");
    let other_id = files
        .iter()
        .find(|file| file.filename == "Other.mkv")
        .and_then(|file| file.id)
        .expect("other id");

    let (status, body, content_type) = get(&state, &format!("/media/{id}/subtitles")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(content_type
        .as_deref()
        .is_some_and(|value| value.starts_with("application/json")));
    let listing: serde_json::Value = serde_json::from_slice(&body).expect("listing json");
    let subtitles = listing["subtitles"].as_array().expect("subtitles array");
    assert_eq!(subtitles.len(), 3, "{listing}");
    let spanish = subtitles
        .iter()
        .find(|entry| entry["language"] == "es")
        .expect("Spanish track");
    let english = subtitles
        .iter()
        .find(|entry| entry["language"] == "en" && entry["forced"] == false)
        .expect("English track");
    let forced = subtitles
        .iter()
        .find(|entry| entry["language"] == "en" && entry["forced"] == true)
        .expect("forced English track");
    assert_eq!(english["label"], "English");
    assert_eq!(forced["label"], "English (Forced)");
    assert_eq!(spanish["default"], true);

    // Default endpoint serves the preferred (same-folder) track.
    let (status, body, _) = get(&state, &format!("/media/{id}/subtitle")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        String::from_utf8_lossy(&body),
        "1\n00:00:00,000 --> 00:00:01,000\nHola\n"
    );

    // Language selection, including matching a primary subtag.
    let (status, body, _) = get(&state, &format!("/media/{id}/subtitle?lang=en")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Hello"));
    let (status, body, _) = get(&state, &format!("/media/{id}/subtitle?lang=EN")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Hello"));

    // Explicit track index, and WebVTT conversion of a selected track.
    let forced_index = forced["index"].as_u64().expect("forced index");
    let (status, body, _) = get(
        &state,
        &format!("/media/{id}/subtitle?track={forced_index}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Forced English"));
    let (status, body, content_type) =
        get(&state, &format!("/media/{id}/subtitle.vtt?lang=es")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(content_type
        .as_deref()
        .is_some_and(|value| value.starts_with("text/vtt")));
    let body = String::from_utf8_lossy(&body);
    assert!(body.starts_with("WEBVTT"));
    assert!(body.contains("Hola"));

    // Unknown selection and media with no sidecars both 404 / list empty.
    let (status, _, _) = get(&state, &format!("/media/{id}/subtitle?lang=xx")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body, _) = get(&state, &format!("/media/{other_id}/subtitles")).await;
    assert_eq!(status, StatusCode::OK);
    let listing: serde_json::Value = serde_json::from_slice(&body).expect("listing json");
    assert!(listing["subtitles"].as_array().is_some_and(Vec::is_empty));
    let (status, _, _) = get(&state, &format!("/media/{other_id}/subtitle")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
