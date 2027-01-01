use axum::http::HeaderMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DlnaClientProfile {
    Xbox,
    PlayStation,
    SamsungTv,
    SamsungTvQ,
    SonyBdp,
    SonyBravia,
    LgTv,
    PanasonicTv,
    Standard,
}

/// Whether `word` appears in `text` as a whole token, so that a name like
/// "LG" matches without every word that merely contains those letters doing so.
fn contains_word(text: &str, word: &str) -> bool {
    text.split(|character: char| !character.is_alphanumeric())
        .any(|token| token == word)
}

/// Whether a Samsung model number names the Q range: `QN…` and `QE…`/`QA…`
/// for the regional QLED lines, or a bare `Q` followed by the series digit.
/// Checked on the model alone because a television whose network name was
/// changed has a friendly name with nothing in it.
fn is_samsung_q_model(model: &str) -> bool {
    model.starts_with("qn")
        || model.starts_with("qe")
        || model.starts_with("qa")
        || matches!(model.as_bytes(), [b'q', next, ..] if next.is_ascii_digit())
}

impl DlnaClientProfile {
    /// The profile a discovered renderer belongs to, from what its UPnP
    /// description says about it: friendly name, model name and manufacturer.
    ///
    /// This is the fallback for renderers whose HTTP requests carry no usable
    /// `User-Agent` — a Samsung set, for instance, sends an empty one with its
    /// media requests, so header detection alone can only call it `Standard`
    /// and withhold the Samsung subtitle advertisement it would have acted on.
    /// SSDP discovery already has the device description at its address, which
    /// is what this reads. The manufacturer is consulted alongside the names
    /// because the friendly name is the operator's to change: a renamed
    /// Samsung still reports `Samsung Electronics` as its maker.
    /// `None` means the description says nothing recognisable, and the caller
    /// keeps whatever the headers said.
    pub fn from_renderer(friendly_name: &str, model_name: &str, manufacturer: &str) -> Option<Self> {
        let text = format!("{friendly_name} {model_name} {manufacturer}").to_lowercase();
        if text.contains("xbox") {
            Some(Self::Xbox)
        } else if text.contains("playstation") {
            Some(Self::PlayStation)
        } else if text.contains("samsung") || text.contains("sec_hhp") {
            // The Q range is the only distinction the two Samsung profiles
            // draw, and it is the bookmark unit; a plain set must not be
            // rounded up to it on a vague resemblance.
            let model = model_name.trim().to_ascii_lowercase();
            if text.contains("samsung q")
                || text.contains("series q")
                || text.contains("qled")
                || is_samsung_q_model(&model)
            {
                Some(Self::SamsungTvQ)
            } else {
                Some(Self::SamsungTv)
            }
        } else if text.contains("webos")
            || text.contains("lg-tv")
            || text.contains("lg tv")
            || contains_word(&text, "lg")
            || contains_word(&text, "lge")
        {
            Some(Self::LgTv)
        } else if text.contains("panasonic") || text.contains("viera") {
            Some(Self::PanasonicTv)
        } else if contains_word(&text, "bdp")
            || contains_word(&text, "ubp")
            || text.contains("blu-ray")
            || text.contains("bluray")
        {
            Some(Self::SonyBdp)
        } else if text.contains("bravia") || text.contains("sony") {
            Some(Self::SonyBravia)
        } else {
            None
        }
    }
}

/// The profile for one request: what its headers said, unless they said
/// nothing recognisable — which is what [`DlnaClientProfile::Standard`] means
/// here — in which case the profile of the discovered renderer at the issuing
/// address, if there is one. An explicit identification in the headers always
/// wins over the address, so a player running on a television is still itself.
///
/// The detection is passed in rather than made here so a caller can skip the
/// address lookup entirely when the headers already answered.
pub fn resolve_client_profile(
    detected: DlnaClientProfile,
    discovered: Option<DlnaClientProfile>,
) -> DlnaClientProfile {
    if detected != DlnaClientProfile::Standard {
        return detected;
    }
    discovered.unwrap_or(DlnaClientProfile::Standard)
}

pub fn detect_client(headers: &HeaderMap) -> DlnaClientProfile {
    // 1. Check X-AV-Client-Info header first (commonly used by Sony)
    if let Some(av_info) = headers
        .get("x-av-client-info")
        .and_then(|h| h.to_str().ok())
    {
        let av_info_lower = av_info.to_lowercase();
        if av_info_lower.contains("playstation 3") || av_info_lower.contains("playstation") {
            return DlnaClientProfile::PlayStation;
        } else if av_info_lower.contains("blu-ray disc player")
            || av_info_lower.contains("blu-ray home theatre system")
            || av_info_lower.contains("media player")
        {
            return DlnaClientProfile::SonyBdp;
        } else if av_info_lower.contains("bravia") || av_info_lower.contains("internet tv") {
            return DlnaClientProfile::SonyBravia;
        }
    }

    // 2. Check User-Agent header
    if let Some(user_agent) = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|h| h.to_str().ok())
    {
        let ua_lower = user_agent.to_lowercase();
        if ua_lower.contains("xbox") {
            return DlnaClientProfile::Xbox;
        } else if ua_lower.contains("playstation")
            || ua_lower.contains("ps3")
            || ua_lower.contains("ps4")
        {
            return DlnaClientProfile::PlayStation;
        } else if ua_lower.contains("sec_hhp_")
            || ua_lower.contains("samsungwiselinkpro")
            || ua_lower.contains("samsung")
        {
            if ua_lower.contains("samsung q")
                || ua_lower.contains("samsung qn")
                || ua_lower.contains("series q")
            {
                return DlnaClientProfile::SamsungTvQ;
            }
            return DlnaClientProfile::SamsungTv;
        } else if ua_lower.contains("lge_dlna_sdk")
            || ua_lower.contains("lg player")
            || ua_lower.contains("lg-tv")
        {
            return DlnaClientProfile::LgTv;
        } else if ua_lower.contains("panasonic") {
            return DlnaClientProfile::PanasonicTv;
        } else if ua_lower.contains("sony bdp") || ua_lower.contains("blu-ray") {
            return DlnaClientProfile::SonyBdp;
        } else if ua_lower.contains("bravia") {
            return DlnaClientProfile::SonyBravia;
        } else if ua_lower.contains("dlnadoc/1.50") {
            return DlnaClientProfile::Standard;
        }
    }

    DlnaClientProfile::Standard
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
    use axum::http::HeaderMap;

    #[test]
    fn test_detect_client_profiles() {
        let mut headers = HeaderMap::new();

        // Standard UPnP
        assert_eq!(detect_client(&headers), DlnaClientProfile::Standard);

        // Samsung Q Series TV User Agent
        headers.insert(
            axum::http::header::USER_AGENT,
            "DLNADOC/1.50 SEC_HHP_[TV] Samsung Q7 Series (49)/1.0"
                .parse()
                .unwrap(),
        );
        assert_eq!(detect_client(&headers), DlnaClientProfile::SamsungTvQ);

        // Standard Samsung TV User Agent
        headers.insert(
            axum::http::header::USER_AGENT,
            "DLNADOC/1.50 SEC_HHP_[TV]UE40D7000/1.0".parse().unwrap(),
        );
        assert_eq!(detect_client(&headers), DlnaClientProfile::SamsungTv);

        // Panasonic TV User Agent
        headers.insert(
            axum::http::header::USER_AGENT,
            "Panasonic MIL DLNA CP UPnP/1.0 DLNADOC/1.50"
                .parse()
                .unwrap(),
        );
        assert_eq!(detect_client(&headers), DlnaClientProfile::PanasonicTv);
    }

    #[test]
    fn discovered_descriptions_map_to_their_profiles() {
        // The set from issue #79: it discovers as this renderer, at the
        // address its requests come from, with an empty User-Agent.
        assert_eq!(
            DlnaClientProfile::from_renderer(
                "[TV] Samsung 7 Series (49)",
                "UE49KS7000",
                "Samsung Electronics"
            ),
            Some(DlnaClientProfile::SamsungTv)
        );
        assert_eq!(
            DlnaClientProfile::from_renderer(
                "[TV] Samsung Q7 Series (49)",
                "QN55Q7CN",
                "Samsung Electronics"
            ),
            Some(DlnaClientProfile::SamsungTvQ)
        );
        assert_eq!(
            DlnaClientProfile::from_renderer("[TV] Samsung QLED 4K", "QN90A", ""),
            Some(DlnaClientProfile::SamsungTvQ)
        );
        // A set whose network name the owner changed: the friendly name says
        // nothing, the manufacturer still does.
        assert_eq!(
            DlnaClientProfile::from_renderer("Living Room", "UE40D7000", "Samsung Electronics"),
            Some(DlnaClientProfile::SamsungTv)
        );
        // Likewise a renamed QLED with no "Q" series name to read.
        assert_eq!(
            DlnaClientProfile::from_renderer("Bedroom", "QN90A", "Samsung Electronics"),
            Some(DlnaClientProfile::SamsungTvQ)
        );
        assert_eq!(
            DlnaClientProfile::from_renderer("Living Room TV", "UE40D7000", ""),
            None,
            "a bare model number with no maker says nothing"
        );
        assert_eq!(
            DlnaClientProfile::from_renderer("[TV] LG webOS TV", "", "LG Electronics"),
            Some(DlnaClientProfile::LgTv)
        );
        assert_eq!(
            DlnaClientProfile::from_renderer("Living Room", "OLED55C1", "LG Electronics"),
            Some(DlnaClientProfile::LgTv)
        );
        assert_eq!(
            DlnaClientProfile::from_renderer("Sony BRAVIA", "KD-55XH9505", "Sony Corporation"),
            Some(DlnaClientProfile::SonyBravia)
        );
        assert_eq!(
            DlnaClientProfile::from_renderer("Sony UHD Player", "UBP-X700", "Sony Corporation"),
            Some(DlnaClientProfile::SonyBdp)
        );
        assert_eq!(
            DlnaClientProfile::from_renderer("Some Speaker", "SomeModel", ""),
            None
        );
    }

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
            "Panasonic MIL DLNA CP UPnP/1.0 DLNADOC/1.50".parse().unwrap(),
        );
        assert_eq!(
            resolve_client_profile(detect_client(&headers), Some(DlnaClientProfile::SamsungTv)),
            DlnaClientProfile::PanasonicTv
        );
    }
}
