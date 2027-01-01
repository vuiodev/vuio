//! How the HTTP layer asks which DLNA client is on the other end.
//!
//! The recognition rules themselves live in [`crate::device`]; this module
//! extracts the identifying headers from an axum request and adds the
//! request-scoped pieces — the [`CURRENT_CLIENT`] task local and the renderer
//! log line.

use axum::http::HeaderMap;

use crate::device::{recognize_headers, ClientHeaders};
pub use crate::device::{DlnaClientProfile, RecognizedClient};

/// Identify a client from the headers on a request.
pub fn recognize_request(headers: &HeaderMap) -> RecognizedClient {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
    };
    recognize_headers(&ClientHeaders {
        user_agent: header(axum::http::header::USER_AGENT.as_str()),
        x_av_client_info: header("x-av-client-info"),
        x_av_physical_unit_info: header("x-av-physical-unit-info"),
    })
}

/// The behaviour profile for a client identified from its headers.
pub fn detect_client(headers: &HeaderMap) -> DlnaClientProfile {
    recognize_request(headers).profile
}

/// The profile for one request: what its headers said, unless they said
/// nothing recognisable — which is what [`DlnaClientProfile::Standard`] means
/// here — in which case the profile of the discovered renderer at the issuing
/// address, if there is one. An explicit identification in the headers always
/// wins over the address, so a player running on a television is still itself.
///
/// The header detection is passed in rather than made here so a caller can
/// skip the address lookup entirely when the headers already answered.
pub fn resolve_client_profile(
    detected: DlnaClientProfile,
    discovered: Option<DlnaClientProfile>,
) -> DlnaClientProfile {
    if detected != DlnaClientProfile::Standard {
        return detected;
    }
    discovered.unwrap_or(DlnaClientProfile::Standard)
}

tokio::task_local! {
    pub static CURRENT_CLIENT: DlnaClientProfile;
}

/// One line saying what a renderer asked for, and how it asked.
///
/// A television that will not seek is nearly always a disagreement about one of
/// two things: which `<res>` it actually fetched, and which seek mechanism it
/// used to scrub. Neither is visible from this end unless it is written down —
/// the DIDL offers two resources and says both are seekable, and what the set
/// arrives at is its own business until it makes a request. So this records the
/// request as it came in: who sent it, what they asked for, and every header
/// that bears on seeking, including the ones we do not honour. A `Range: bytes=`
/// on a resource advertised as time-seek-only is not a bug in the renderer; it
/// is the answer to why the scrub bar does nothing.
pub fn log_renderer_request(
    resource: &str,
    method: &axum::http::Method,
    headers: &HeaderMap,
) -> DlnaClientProfile {
    log_renderer_request_with_profile(resource, method, headers, detect_client(headers))
}

/// [`log_renderer_request`] for a caller that has already resolved the
/// profile — including the discovered-renderer fallback — so the line says
/// the profile the response was actually shaped by, not the one the headers
/// alone would have given.
pub fn log_renderer_request_with_profile(
    resource: &str,
    method: &axum::http::Method,
    headers: &HeaderMap,
    profile: DlnaClientProfile,
) -> DlnaClientProfile {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("-")
            .to_string()
    };
    tracing::info!(
        target: "vuio::renderer",
        "{method} {resource} | profile={profile:?} | ua={:?} | av-client={:?} | \
         TimeSeekRange={:?} | Range={:?} | getcontentFeatures={:?} | \
         getCaptionInfo.sec={:?} | transferMode={:?}",
        header("user-agent"),
        header("x-av-client-info"),
        header("timeseekrange.dlna.org"),
        header("range"),
        header("getcontentfeatures.dlna.org"),
        header("getcaptioninfo.sec"),
        header("transfermode.dlna.org"),
    );
    profile
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Brand, DeviceKind};

    #[test]
    fn fallback_applies_only_when_the_headers_say_nothing() {
        // No User-Agent at all, as the Samsung set sends: the discovered
        // renderer at its address decides.
        let headers = HeaderMap::new();
        assert_eq!(
            resolve_client_profile(detect_client(&headers), Some(DlnaClientProfile::SamsungTv)),
            DlnaClientProfile::SamsungTv
        );
        assert_eq!(
            resolve_client_profile(detect_client(&headers), None),
            DlnaClientProfile::Standard
        );

        // An identified player on a known television is still itself: the
        // headers outrank the address.
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::USER_AGENT,
            "Panasonic MIL DLNA CP UPnP/1.0 DLNADOC/1.50"
                .parse()
                .unwrap(),
        );
        assert_eq!(
            resolve_client_profile(detect_client(&headers), Some(DlnaClientProfile::SamsungTv)),
            DlnaClientProfile::PanasonicTv
        );
    }

    #[test]
    fn recognize_request_reads_the_identifying_headers() {
        let mut headers = HeaderMap::new();
        headers.insert("x-av-client-info", r#"av=5.0; cn="Sony Corporation"; mn="BRAVIA KDL-40NX800"; mv="1.7";"#.parse().unwrap());
        let recognized = recognize_request(&headers);
        assert_eq!(recognized.brand, Brand::Sony);
        assert_eq!(recognized.kind, DeviceKind::Television);
        assert_eq!(recognized.profile, DlnaClientProfile::SonyBravia);
    }
}
