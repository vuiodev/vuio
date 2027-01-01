//! Recognition rules: which brand, kind of device and behaviour profile a
//! client is, from its HTTP headers or its UPnP device description.

use super::profile::DlnaClientProfile;

/// The maker a client's own description names, or the brand its identifying
/// strings point to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Brand {
    Samsung,
    Lg,
    Sony,
    Panasonic,
    Philips,
    Hisense,
    Tcl,
    Vizio,
    Sharp,
    Xiaomi,
    Toshiba,
    Grundig,
    Telefunken,
    Loewe,
    Beko,
    Apple,
    Google,
    Amazon,
    Roku,
    Microsoft,
    Unknown,
}

/// What kind of device a client is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    /// A television.
    Television,
    /// A disc player — Blu-ray, DVD/Blu-ray home theatre.
    DiscPlayer,
    /// A game console.
    GameConsole,
    /// A streaming stick or box (Chromecast, Fire TV, Apple TV, Roku box).
    StreamingPlayer,
    /// A speaker, soundbar or AV receiver.
    Speaker,
    /// A desktop, laptop, phone or software player rather than a device
    /// attached to a television.
    Computer,
    /// Not enough evidence to say.
    Unknown,
}

/// The HTTP request headers that can identify a renderer.
///
/// Each field is the header value verbatim, or the empty string when the
/// header is absent. Nothing here is required: an empty `user_agent` is the
/// normal case for a Samsung television's media requests.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClientHeaders<'a> {
    /// `User-Agent`.
    pub user_agent: &'a str,
    /// `X-AV-Client-Info`, Sony's out-of-band identification (BRAVIA,
    /// Blu-ray player, PlayStation).
    pub x_av_client_info: &'a str,
    /// `X-AV-Physical-Unit-Info`, e.g. `pa="BRAVIA KDL-40NX800";`.
    pub x_av_physical_unit_info: &'a str,
}

/// What a renderer's UPnP device description says about it.
///
/// All fields are optional; empty strings when the description does not
/// carry them. `manufacturer` is the strongest single signal because it is
/// the device's own claim and is not something an operator edits.
#[derive(Debug, Default, Clone, Copy)]
pub struct DeviceDescription<'a> {
    /// `<manufacturer>`.
    pub manufacturer: &'a str,
    /// `<modelName>`.
    pub model_name: &'a str,
    /// `<modelNumber>`.
    pub model_number: &'a str,
    /// `<modelDescription>`.
    pub model_description: &'a str,
    /// `<friendlyName>`.
    pub friendly_name: &'a str,
}

/// What recognition concluded about a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecognizedClient {
    /// The maker.
    pub brand: Brand,
    /// What kind of device it is.
    pub kind: DeviceKind,
    /// The behaviour profile shaping responses for it.
    pub profile: DlnaClientProfile,
}

impl RecognizedClient {
    /// Nothing recognisable: the baseline profile.
    pub const UNKNOWN: Self = Self {
        brand: Brand::Unknown,
        kind: DeviceKind::Unknown,
        profile: DlnaClientProfile::Standard,
    };

    const fn new(brand: Brand, kind: DeviceKind, profile: DlnaClientProfile) -> Self {
        Self {
            brand,
            kind,
            profile,
        }
    }
}

/// Recognise a client from the HTTP headers on its request.
///
/// Sony's `X-AV-Client-Info` (and `X-AV-Physical-Unit-Info`) are checked
/// first: they name the exact model and take precedence over a User-Agent
/// that is often just `UPnP/1.0 DLNADOC/1.50` on Sony televisions. Then the
/// User-Agent is matched against the brands and device families that state
/// themselves there. An empty `User-Agent` returns [`RecognizedClient::UNKNOWN`];
/// the caller may still recognise the device by address from discovery.
pub fn recognize_headers(headers: &ClientHeaders<'_>) -> RecognizedClient {
    if let Some(client) = recognize_sony_headers(headers) {
        return client;
    }
    let user_agent = headers.user_agent.trim();
    if user_agent.is_empty() {
        return RecognizedClient::UNKNOWN;
    }
    recognize_user_agent(&lower(user_agent))
}

/// Recognise a client from its UPnP device description.
///
/// The manufacturer is consulted first because it is the maker's own claim
/// and survives an operator renaming the set. Model, description and friendly
/// name fill in when the manufacturer is missing or unfamiliar, and also
/// distinguish variants within a maker (Samsung QLED vs the rest, a Sony
/// Blu-ray player vs a BRAVIA television).
pub fn recognize_description(description: &DeviceDescription<'_>) -> RecognizedClient {
    let manufacturer = lower(description.manufacturer);
    let model_name = lower(description.model_name);
    let model_number = lower(description.model_number);
    let model_description = lower(description.model_description);
    let friendly_name = lower(description.friendly_name);
    let text = format!(
        "{manufacturer} {model_name} {model_number} {model_description} {friendly_name}"
    );
    if text.trim().is_empty() {
        return RecognizedClient::UNKNOWN;
    }

    if text.contains("xbox") {
        return RecognizedClient::new(
            Brand::Microsoft,
            DeviceKind::GameConsole,
            DlnaClientProfile::Xbox,
        );
    }
    if is_playstation(&text) {
        return RecognizedClient::new(
            Brand::Sony,
            DeviceKind::GameConsole,
            DlnaClientProfile::PlayStation,
        );
    }

    let Some(brand) = brand_from_manufacturer(&manufacturer).or_else(|| brand_from_text(&text))
    else {
        return RecognizedClient::UNKNOWN;
    };
    classify(brand, &text, &model_name)
}

// ---------------------------------------------------------------------------
// Text helpers
// ---------------------------------------------------------------------------

fn lower(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// Whether `word` appears in `text` as a whole alphanumeric token, so "lg"
/// matches "LG Electronics" without matching every word that ends in "lg".
fn contains_word(text: &str, word: &str) -> bool {
    text.split(|character: char| !character.is_ascii_alphanumeric())
        .any(|token| token == word)
}

fn any_token(text: &str, mut predicate: impl FnMut(&str) -> bool) -> bool {
    text.split(|character: char| !character.is_ascii_alphanumeric())
        .any(|token| !token.is_empty() && predicate(token))
}

// ---------------------------------------------------------------------------
// Variant detectors shared by header and description recognition
// ---------------------------------------------------------------------------

fn is_playstation(text: &str) -> bool {
    text.contains("playstation")
        || ["ps3", "ps4", "ps5"]
            .iter()
            .any(|word| contains_word(text, word))
}

fn is_bluray(text: &str) -> bool {
    text.contains("blu-ray")
        || text.contains("bluray")
        || text.contains("blu ray")
        || ["bdp", "ubp", "bd", "dmp"]
            .iter()
            .any(|word| contains_word(text, word))
}

fn is_speaker(text: &str) -> bool {
    text.contains("soundbar")
        || text.contains("sound bar")
        || text.contains("home theatre")
        || text.contains("home theater")
        || text.contains("speaker")
        || contains_word(text, "receiver")
        || contains_word(text, "avr")
        || contains_word(text, "ht")
}

/// Whether a lowercased Samsung model number names a QLED.
///
/// The model is a region prefix, a two-digit size and the series:
/// `QN55Q7CN` (North America), `QE55QN95AATXXU` (Europe), `TQ43Q68CAUXXC`
/// (European retail), `GQ55Q90T`, `QA65Q60D` (Asia), `QN90A` or a bare
/// `Q90R`. `QN`/`QE` name QLED in their regions outright, and after any
/// regional prefix the series naming the set starts with `Q` for a QLED
/// (`TQ43Q68C…`) and something else for every other line (`QA65CU8500…` is
/// a Crystal UHD, `UA65DU8000…` likewise, `QA65S90C…` an OLED), so the size —
/// and only the size — is skipped.
fn is_samsung_q_model(model: &str) -> bool {
    let bytes = model.as_bytes();
    if model.starts_with("qn")
        || model.starts_with("qe")
        || matches!(bytes, [b'q', next, ..] if next.is_ascii_digit())
    {
        return true;
    }
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
        index += 1;
    }
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == 0 {
        return false;
    }
    let series = &bytes[index..];
    series.starts_with(b"qn")
        || series.starts_with(b"qe")
        || matches!(series, [b'q', next, ..] if next.is_ascii_digit())
}

/// Whether any token in `text` reads as a Samsung Q model — `QN90A`, `Q90R`,
/// `QE55QN95…`, `TQ43Q68C…` — rather than an unrelated word.
fn samsung_q_evidence(text: &str) -> bool {
    text.contains("samsung q")
        || text.contains("samsung qn")
        || text.contains("series q")
        || text.contains("qled")
        || any_token(text, |token| {
            token.len() >= 4
                && token.bytes().any(|byte| byte.is_ascii_digit())
                && is_samsung_q_model(token)
        })
}

/// Whether a token looks like a Samsung television model number: a regional
/// prefix (`UE`, `UN`, `UA`, `QN`, `QE`, `QA`, `TQ`, `GQ`, `PS`, `LN`, `PN`),
/// two size digits, then the series. Recognises Samsung sets described
/// without a manufacturer, e.g. from a friendly name alone.
fn looks_like_samsung_model(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 5
        && matches!(bytes[0], b'u' | b'q' | b't' | b'g' | b'p' | b'l')
        && matches!(bytes[1], b'n' | b'e' | b'a' | b's')
        && bytes[2].is_ascii_digit()
        && bytes[3].is_ascii_digit()
        // A series letter follows the size: `UE40D7000`, not a build number
        // such as `PS7646`.
        && bytes[4].is_ascii_alphabetic()
}

/// Whether a token looks like a Philips television model such as
/// `50PUS6523/12` or `55OLED803`: a two-digit size then a Philips series.
fn looks_like_philips_model(token: &str) -> bool {
    if token.len() < 6 || !token.as_bytes()[..2].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let Some(rest) = token.get(2..) else {
        return false;
    };
    ["pus", "pft", "pfl", "pfs", "pfk", "pud", "puk", "oled"]
        .iter()
        .any(|series| {
            rest.starts_with(series) && rest.bytes().any(|byte| byte.is_ascii_digit())
        })
}

/// Whether a token looks like an Amazon Fire TV model code (`AFTMM`, `AFTKA`,
/// `AFTSSS`, …).
fn looks_like_fire_tv_model(token: &str) -> bool {
    token.len() >= 4 && token.len() <= 12 && token.starts_with("aft") && token != "after"
}

fn is_lg_text(text: &str) -> bool {
    text.contains("webos tv")
        || text.contains("webostv")
        || text.contains("lg-webostv")
        || text.contains("lg smart tv")
        || text.contains("lge_dlna_sdk")
        || text.contains("lg player")
        || text.contains("lg-tv")
        || text.contains("netcast")
        || text.contains("[lg]")
        || text.contains("lge webos")
        || (contains_word(text, "lg") && text.contains("webos"))
}

// ---------------------------------------------------------------------------
// Brand rules
// ---------------------------------------------------------------------------

fn brand_from_manufacturer(manufacturer: &str) -> Option<Brand> {
    if manufacturer.is_empty() {
        return None;
    }
    if manufacturer.contains("samsung") {
        Some(Brand::Samsung)
    } else if manufacturer.contains("lg electronics")
        || manufacturer.contains("goldstar")
        || contains_word(manufacturer, "lg")
        || contains_word(manufacturer, "lge")
    {
        Some(Brand::Lg)
    } else if manufacturer.contains("sony") {
        Some(Brand::Sony)
    } else if manufacturer.contains("panasonic") || manufacturer.contains("matsushita") {
        Some(Brand::Panasonic)
    } else if manufacturer.contains("philips") || manufacturer.contains("tp vision") {
        Some(Brand::Philips)
    } else if manufacturer.contains("hisense") {
        Some(Brand::Hisense)
    } else if contains_word(manufacturer, "tcl")
        || manufacturer.contains("tte corporation")
        || manufacturer.contains("tte technology")
        || manufacturer.contains("tcl electronics")
    {
        Some(Brand::Tcl)
    } else if manufacturer.contains("vizio") {
        Some(Brand::Vizio)
    } else if manufacturer.contains("sharp") {
        Some(Brand::Sharp)
    } else if manufacturer.contains("xiaomi") {
        Some(Brand::Xiaomi)
    } else if manufacturer.contains("toshiba") {
        Some(Brand::Toshiba)
    } else if manufacturer.contains("grundig") {
        Some(Brand::Grundig)
    } else if manufacturer.contains("telefunken") {
        Some(Brand::Telefunken)
    } else if manufacturer.contains("loewe") {
        Some(Brand::Loewe)
    } else if manufacturer.contains("beko") {
        Some(Brand::Beko)
    } else if manufacturer.contains("roku") {
        Some(Brand::Roku)
    } else if manufacturer.contains("apple") {
        Some(Brand::Apple)
    } else if manufacturer.contains("google") {
        Some(Brand::Google)
    } else if manufacturer.contains("amazon") {
        Some(Brand::Amazon)
    } else if manufacturer.contains("microsoft") {
        Some(Brand::Microsoft)
    } else {
        None
    }
}

/// Brand evidence from names, model numbers and User-Agent strings, for when
/// the manufacturer is absent or unfamiliar.
fn brand_from_text(text: &str) -> Option<Brand> {
    if text.contains("bravia") || contains_word(text, "sony") {
        Some(Brand::Sony)
    } else if text.contains("samsung")
        || text.contains("sec_hhp")
        || text.contains("allshare")
        || (text.contains("tizen")
            && (text.contains("smart-tv") || text.contains("smarttv")))
        || any_token(text, looks_like_samsung_model)
    {
        Some(Brand::Samsung)
    } else if is_lg_text(text) {
        Some(Brand::Lg)
    } else if text.contains("panasonic") || text.contains("viera") || text.contains("matsushita") {
        Some(Brand::Panasonic)
    } else if text.contains("philips")
        || text.contains("tp vision")
        || any_token(text, looks_like_philips_model)
    {
        Some(Brand::Philips)
    } else if text.contains("hisense") || text.contains("vidaa") {
        Some(Brand::Hisense)
    } else if contains_word(text, "tcl")
        || text.contains("tte corporation")
        || text.contains("tte technology")
        || text.contains("tcl electronics")
    {
        Some(Brand::Tcl)
    } else if text.contains("vizio") || text.contains("smartcast") {
        Some(Brand::Vizio)
    } else if contains_word(text, "sharp") || text.contains("aquos") {
        Some(Brand::Sharp)
    } else if text.contains("xiaomi") || text.contains("mitv") || text.contains("mi tv") {
        Some(Brand::Xiaomi)
    } else if text.contains("toshiba") || text.contains("regza") {
        Some(Brand::Toshiba)
    } else if contains_word(text, "grundig") {
        Some(Brand::Grundig)
    } else if contains_word(text, "telefunken") {
        Some(Brand::Telefunken)
    } else if contains_word(text, "loewe") {
        Some(Brand::Loewe)
    } else if contains_word(text, "beko") {
        Some(Brand::Beko)
    } else if contains_word(text, "roku") || text.contains("roku/dvp") {
        Some(Brand::Roku)
    } else if text.contains("apple tv") || text.contains("appletv") || contains_word(text, "apple")
    {
        Some(Brand::Apple)
    } else if text.contains("chromecast") || text.starts_with("crkey") {
        Some(Brand::Google)
    } else if text.contains("fire tv")
        || text.contains("firetv")
        || any_token(text, looks_like_fire_tv_model)
    {
        Some(Brand::Amazon)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Classification
// ---------------------------------------------------------------------------

fn audio_or_television(text: &str) -> DeviceKind {
    if is_bluray(text) {
        DeviceKind::DiscPlayer
    } else if is_speaker(text) {
        DeviceKind::Speaker
    } else {
        DeviceKind::Television
    }
}

/// A TV brand with no quirk beyond the plain DLNA sidecar subtitle: a speaker
/// or disc player from the same maker keeps the baseline profile.
fn generic_television(brand: Brand, text: &str) -> RecognizedClient {
    match audio_or_television(text) {
        DeviceKind::Television => {
            RecognizedClient::new(brand, DeviceKind::Television, DlnaClientProfile::GenericTv)
        }
        kind => RecognizedClient::new(brand, kind, DlnaClientProfile::Standard),
    }
}

fn classify(brand: Brand, text: &str, model_name: &str) -> RecognizedClient {
    match brand {
        Brand::Microsoft => RecognizedClient::new(
            Brand::Microsoft,
            DeviceKind::Computer,
            DlnaClientProfile::Standard,
        ),
        Brand::Sony => {
            if is_bluray(text) {
                let kind = if is_speaker(text) {
                    DeviceKind::Speaker
                } else {
                    DeviceKind::DiscPlayer
                };
                RecognizedClient::new(Brand::Sony, kind, DlnaClientProfile::SonyBdp)
            } else if is_speaker(text) {
                RecognizedClient::new(Brand::Sony, DeviceKind::Speaker, DlnaClientProfile::Standard)
            } else {
                RecognizedClient::new(
                    Brand::Sony,
                    DeviceKind::Television,
                    DlnaClientProfile::SonyBravia,
                )
            }
        }
        Brand::Samsung => {
            // Samsung phones and tablets expose a Wi-Fi Display renderer
            // under the same maker; they are not televisions and need none
            // of the Samsung set's quirks.
            if text.contains("galaxy") || text.contains("sm-") {
                return RecognizedClient::new(
                    Brand::Samsung,
                    DeviceKind::Computer,
                    DlnaClientProfile::Standard,
                );
            }
            let q = samsung_q_evidence(text) || is_samsung_q_model(model_name);
            let profile = if q {
                DlnaClientProfile::SamsungTvQ
            } else {
                DlnaClientProfile::SamsungTv
            };
            RecognizedClient::new(Brand::Samsung, audio_or_television(text), profile)
        }
        Brand::Lg => RecognizedClient::new(
            Brand::Lg,
            audio_or_television(text),
            DlnaClientProfile::LgTv,
        ),
        Brand::Panasonic => RecognizedClient::new(
            Brand::Panasonic,
            audio_or_television(text),
            DlnaClientProfile::PanasonicTv,
        ),
        Brand::Philips => match audio_or_television(text) {
            DeviceKind::Television => RecognizedClient::new(
                Brand::Philips,
                DeviceKind::Television,
                DlnaClientProfile::PhilipsTv,
            ),
            kind => RecognizedClient::new(Brand::Philips, kind, DlnaClientProfile::Standard),
        },
        Brand::Hisense
        | Brand::Tcl
        | Brand::Vizio
        | Brand::Sharp
        | Brand::Xiaomi
        | Brand::Toshiba
        | Brand::Grundig
        | Brand::Telefunken
        | Brand::Loewe
        | Brand::Beko => generic_television(brand, text),
        Brand::Roku => {
            if text.contains("roku tv") {
                RecognizedClient::new(
                    Brand::Roku,
                    DeviceKind::Television,
                    DlnaClientProfile::GenericTv,
                )
            } else {
                RecognizedClient::new(
                    Brand::Roku,
                    DeviceKind::StreamingPlayer,
                    DlnaClientProfile::Standard,
                )
            }
        }
        Brand::Apple | Brand::Google | Brand::Amazon => {
            let kind = if is_speaker(text) {
                DeviceKind::Speaker
            } else {
                DeviceKind::StreamingPlayer
            };
            RecognizedClient::new(brand, kind, DlnaClientProfile::Standard)
        }
        Brand::Unknown => RecognizedClient::UNKNOWN,
    }
}

// ---------------------------------------------------------------------------
// Header recognition
// ---------------------------------------------------------------------------

fn recognize_sony_headers(headers: &ClientHeaders<'_>) -> Option<RecognizedClient> {
    let client_info = headers.x_av_client_info.trim();
    let unit_info = headers.x_av_physical_unit_info.trim();
    // Most requests carry neither: return before allocating anything.
    let text = match (client_info.is_empty(), unit_info.is_empty()) {
        (true, true) => return None,
        (true, false) => lower(unit_info),
        (false, true) => lower(client_info),
        (false, false) => lower(&format!("{client_info} {unit_info}")),
    };
    if is_playstation(&text) {
        return Some(RecognizedClient::new(
            Brand::Sony,
            DeviceKind::GameConsole,
            DlnaClientProfile::PlayStation,
        ));
    }
    let bluray = is_bluray(&text)
        || text.contains("disc player")
        || text.contains("home theatre")
        || text.contains("home theater")
        || text.contains("media player");
    if bluray {
        let kind = if text.contains("home theatre") || text.contains("home theater") {
            DeviceKind::Speaker
        } else {
            DeviceKind::DiscPlayer
        };
        return Some(RecognizedClient::new(
            Brand::Sony,
            kind,
            DlnaClientProfile::SonyBdp,
        ));
    }
    if text.contains("bravia") || text.contains("internet tv") {
        return Some(RecognizedClient::new(
            Brand::Sony,
            DeviceKind::Television,
            DlnaClientProfile::SonyBravia,
        ));
    }
    if text.contains("sony") {
        let kind = if is_speaker(&text) {
            DeviceKind::Speaker
        } else {
            DeviceKind::Television
        };
        let profile = if kind == DeviceKind::Television {
            DlnaClientProfile::SonyBravia
        } else {
            DlnaClientProfile::Standard
        };
        return Some(RecognizedClient::new(Brand::Sony, kind, profile));
    }
    None
}

fn recognize_user_agent(text: &str) -> RecognizedClient {
    if text.contains("xbox") {
        return RecognizedClient::new(
            Brand::Microsoft,
            DeviceKind::GameConsole,
            DlnaClientProfile::Xbox,
        );
    }
    if is_playstation(text) {
        return RecognizedClient::new(
            Brand::Sony,
            DeviceKind::GameConsole,
            DlnaClientProfile::PlayStation,
        );
    }
    // A Samsung phone's browser is not a television.
    if text.contains("samsungbrowser") {
        return RecognizedClient::new(
            Brand::Unknown,
            DeviceKind::Computer,
            DlnaClientProfile::Standard,
        );
    }
    if let Some(brand) = brand_from_text(text) {
        return classify(brand, text, "");
    }
    // VLC's UPnP browser sends libupnp's default User-Agent, which is the
    // only way it identifies itself when browsing. Its media requests and
    // mobile builds use the VLC/LibVLC User-Agent themselves.
    if text.contains("portable sdk for upnp devices")
        || text.contains("libvlc")
        || text.contains("vlc/")
    {
        return RecognizedClient::new(
            Brand::Unknown,
            DeviceKind::Computer,
            DlnaClientProfile::Vlc,
        );
    }
    if text.contains("windows nt")
        || text.contains("macintosh")
        || text.contains("iphone")
        || text.contains("ipad")
        || text.contains("kodi/")
    {
        return RecognizedClient::new(
            Brand::Unknown,
            DeviceKind::Computer,
            DlnaClientProfile::Standard,
        );
    }
    RecognizedClient::UNKNOWN
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers<'a>(
        user_agent: &'a str,
        x_av_client_info: &'a str,
        x_av_physical_unit_info: &'a str,
    ) -> ClientHeaders<'a> {
        ClientHeaders {
            user_agent,
            x_av_client_info,
            x_av_physical_unit_info,
        }
    }

    fn description<'a>(
        manufacturer: &'a str,
        model_name: &'a str,
        model_number: &'a str,
        model_description: &'a str,
        friendly_name: &'a str,
    ) -> DeviceDescription<'a> {
        DeviceDescription {
            manufacturer,
            model_name,
            model_number,
            model_description,
            friendly_name,
        }
    }

    // -----------------------------------------------------------------------
    // Header recognition
    // -----------------------------------------------------------------------

    #[test]
    fn empty_headers_are_unknown() {
        assert_eq!(
            recognize_headers(&headers("", "", "")),
            RecognizedClient::UNKNOWN
        );
    }

    #[test]
    fn samsung_user_agents_across_generations() {
        // Pre-Tizen DLNA UA, 2011: `SEC_HHP_[TV]UE40D7000/1.0`.
        assert_eq!(
            recognize_headers(&headers("DLNADOC/1.50 SEC_HHP_[TV]UE40D7000/1.0", "", "")),
            RecognizedClient::new(
                Brand::Samsung,
                DeviceKind::Television,
                DlnaClientProfile::SamsungTv
            )
        );
        // Renamed set: the UA carries the name, not the model.
        assert_eq!(
            recognize_headers(&headers("SEC_HHP_ Family TV/1.0", "", "")).profile,
            DlnaClientProfile::SamsungTv
        );
        // 2016 K series, whitespace variant.
        assert_eq!(
            recognize_headers(&headers(
                "DLNADOC/1.50 SEC_HHP_[TV] UE88KS9810/1.0 UPnP/1.0",
                "",
                ""
            ))
            .profile,
            DlnaClientProfile::SamsungTv
        );
        // Tizen (2019+): the browser UA names the platform.
        assert_eq!(
            recognize_headers(&headers(
                "Mozilla/5.0 (SMART-TV; LINUX; Tizen 6.0) AppleWebKit/537.36 (KHTML, like Gecko)",
                "",
                ""
            ))
            .profile,
            DlnaClientProfile::SamsungTv
        );
        // Q series.
        assert_eq!(
            recognize_headers(&headers(
                "DLNADOC/1.50 SEC_HHP_[TV] Samsung Q7 Series (49)/1.0",
                "",
                ""
            ))
            .profile,
            DlnaClientProfile::SamsungTvQ
        );
        // Q LED in the model inside the UA.
        assert_eq!(
            recognize_headers(&headers("SEC_HHP_UE55QN95AATXXU/1.0", "", "")).profile,
            DlnaClientProfile::SamsungTvQ
        );
        // Blu-ray and home theatre sets still speak the Samsung profile.
        let bdp = recognize_headers(&headers("SEC_HHP_[BD]D5300/1.0", "", ""));
        assert_eq!(bdp.kind, DeviceKind::DiscPlayer);
        assert_eq!(bdp.profile, DlnaClientProfile::SamsungTv);
        let ht = recognize_headers(&headers("SEC_HHP_[HT]D5500/1.0", "", ""));
        assert_eq!(ht.kind, DeviceKind::Speaker);
    }

    #[test]
    fn samsung_phone_browser_is_not_a_television() {
        let result = recognize_headers(&headers(
            "Mozilla/5.0 (Linux; Android 13; SM-S918B) AppleWebKit/537.36 SamsungBrowser/23.0",
            "",
            "",
        ));
        assert_eq!(result.brand, Brand::Unknown);
        assert_eq!(result.profile, DlnaClientProfile::Standard);
    }

    #[test]
    fn lg_user_agents() {
        // 2016-2020 webOS.
        let webos = recognize_headers(&headers(
            "Linux/3.10.19-32.afro.4 UPnP/1.0 LGE WebOS TV LGE_DLNA_SDK/1.6.0/04.30.13 DLNADOC/1.50",
            "",
            "",
        ));
        assert_eq!(
            webos,
            RecognizedClient::new(Brand::Lg, DeviceKind::Television, DlnaClientProfile::LgTv)
        );
        // 42UB820V (NetCast/webOS prototype era).
        assert_eq!(
            recognize_headers(&headers(
                "Linux/3.0.13 UPnP/1.0 LGE_DLNA_SDK/1.6.0 [TV][LG]42UB820V-ZH/04.02.00 DLNADOC/1.50",
                "",
                ""
            ))
            .profile,
            DlnaClientProfile::LgTv
        );
    }

    #[test]
    fn sony_headers_and_user_agents() {
        // BRAVIA via X-AV-Client-Info, even with no User-Agent at all.
        let bravia = recognize_headers(&headers(
            "",
            r#"av=5.0; cn="Sony Corporation"; mn="BRAVIA KDL-40NX800"; mv="1.7";"#,
            "",
        ));
        assert_eq!(
            bravia,
            RecognizedClient::new(
                Brand::Sony,
                DeviceKind::Television,
                DlnaClientProfile::SonyBravia
            )
        );
        // Only the physical unit header, e.g. X-AV-Physical-Unit-Info alone.
        assert_eq!(
            recognize_headers(&headers("", "", r#"pa="BRAVIA KD-85X80L";"#)).profile,
            DlnaClientProfile::SonyBravia
        );
        // Blu-ray Disc Player.
        let bdp = recognize_headers(&headers(
            "",
            r#"av=5.0; cn="Sony Corporation"; mn="Blu-ray Disc Player"; mv="1.0";"#,
            "",
        ));
        assert_eq!(bdp.kind, DeviceKind::DiscPlayer);
        assert_eq!(bdp.profile, DlnaClientProfile::SonyBdp);
        // PlayStation 3 (and 4/5 UAs).
        assert_eq!(
            recognize_headers(&headers(
                "PLAYSTATION 3",
                r#"av=5.0; cn="Sony Computer Entertainment Inc."; mn="PLAYSTATION 3"; mv="1.0";"#,
                ""
            ))
            .profile,
            DlnaClientProfile::PlayStation
        );
        assert_eq!(
            recognize_headers(&headers("Mozilla/5.0 (PlayStation 4 3.11) AppleWebKit", "", ""))
                .profile,
            DlnaClientProfile::PlayStation
        );
        assert_eq!(
            recognize_headers(&headers("PlayStation 5/1.0", "", "")).profile,
            DlnaClientProfile::PlayStation
        );
        // Android TV BRAVIA User-Agent.
        assert_eq!(
            recognize_headers(&headers(
                "Mozilla/5.0 (Linux; Android 9; BRAVIA 4K GB ATV3 Build/PTT1.190515.001.S52)",
                "",
                ""
            ))
            .profile,
            DlnaClientProfile::SonyBravia
        );
        // Sony Blu-ray via User-Agent alone.
        let bdp_ua = recognize_headers(&headers(
            "Linux/4.9 UPnP/1.0 Sony BDP-BX59 DLNADOC/1.50",
            "",
            "",
        ));
        assert_eq!(bdp_ua.kind, DeviceKind::DiscPlayer);
        assert_eq!(bdp_ua.profile, DlnaClientProfile::SonyBdp);
    }

    #[test]
    fn panasonic_user_agent() {
        let panasonic = recognize_headers(&headers(
            "Panasonic MIL DLNA CP UPnP/1.0 DLNADOC/1.50",
            "",
            "",
        ));
        assert_eq!(
            panasonic,
            RecognizedClient::new(
                Brand::Panasonic,
                DeviceKind::Television,
                DlnaClientProfile::PanasonicTv
            )
        );
    }

    #[test]
    fn philips_user_agents() {
        // Philips PUS television names itself with its model number in the UA.
        let pus = recognize_headers(&headers("49PUS8503/12", "", ""));
        assert_eq!(
            pus,
            RecognizedClient::new(
                Brand::Philips,
                DeviceKind::Television,
                DlnaClientProfile::PhilipsTv
            )
        );
        assert_eq!(
            recognize_headers(&headers("50PUS6523/12", "", "")).profile,
            DlnaClientProfile::PhilipsTv
        );
        assert_eq!(
            recognize_headers(&headers(
                "Windows2000/0.0 UPnP/1.0 PhilipsIntelSDK/1.4 DLNADOC/1.50",
                "",
                ""
            ))
            .profile,
            DlnaClientProfile::PhilipsTv
        );
    }

    #[test]
    fn other_television_brands_by_user_agent() {
        for (user_agent, brand) in [
            ("Hisense SmartTV/1.0", Brand::Hisense),
            ("VIDAA/4.0 (Hisense 55U8G)", Brand::Hisense),
            ("TCL SmartTV/1.0", Brand::Tcl),
            ("Vizio SmartCast/1.0", Brand::Vizio),
            ("AQUOS LC-60LE650U", Brand::Sharp),
            ("MiTV-AXFR0/1.0", Brand::Xiaomi),
            ("TOSHIBA REGZA 55Z770", Brand::Toshiba),
            ("Grundig TV/1.0", Brand::Grundig),
            ("Telefunken TV/1.0", Brand::Telefunken),
            ("Loewe tv/1.0", Brand::Loewe),
            ("Beko TV/1.0", Brand::Beko),
        ] {
            let result = recognize_headers(&headers(user_agent, "", ""));
            assert_eq!(result.brand, brand, "{user_agent}");
            assert_eq!(result.kind, DeviceKind::Television, "{user_agent}");
            assert_eq!(result.profile, DlnaClientProfile::GenericTv, "{user_agent}");
        }
    }

    #[test]
    fn streaming_devices_and_consoles_by_user_agent() {
        let xbox = recognize_headers(&headers("Xbox/8.10.2.172 (Windows 10)", "", ""));
        assert_eq!(
            xbox,
            RecognizedClient::new(
                Brand::Microsoft,
                DeviceKind::GameConsole,
                DlnaClientProfile::Xbox
            )
        );

        let roku = recognize_headers(&headers("Roku/DVP-9.10 (049.10E04119A)", "", ""));
        assert_eq!(roku.brand, Brand::Roku);
        assert_eq!(roku.kind, DeviceKind::StreamingPlayer);
        assert_eq!(roku.profile, DlnaClientProfile::Standard);

        let chromecast = recognize_headers(&headers("CrKey/1.56.46781", "", ""));
        assert_eq!(chromecast.brand, Brand::Google);
        assert_eq!(chromecast.kind, DeviceKind::StreamingPlayer);

        let apple_tv = recognize_headers(&headers(
            "AppleCoreMedia/1.0.0.21J46 (Apple TV; U; CPU OS 17_1 like Mac OS X; en_us)",
            "",
            "",
        ));
        assert_eq!(apple_tv.brand, Brand::Apple);
        assert_eq!(apple_tv.kind, DeviceKind::StreamingPlayer);

        let fire_tv = recognize_headers(&headers(
            "Mozilla/5.0 (Linux; Android 9; AFTMM Build/PS7646) AppleWebKit/537.36",
            "",
            "",
        ));
        assert_eq!(fire_tv.brand, Brand::Amazon);
        assert_eq!(fire_tv.kind, DeviceKind::StreamingPlayer);
    }

    #[test]
    fn desktop_and_software_clients_are_computers() {
        let windows = recognize_headers(&headers(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/120",
            "",
            "",
        ));
        assert_eq!(windows.brand, Brand::Unknown);
        assert_eq!(windows.kind, DeviceKind::Computer);
        assert_eq!(windows.profile, DlnaClientProfile::Standard);

        let vlc = recognize_headers(&headers("VLC/3.0.21 LibVLC/3.0.21", "", ""));
        assert_eq!(vlc.kind, DeviceKind::Computer);
        assert_eq!(vlc.profile, DlnaClientProfile::Vlc);

        // What VLC's UPnP browser actually sends while browsing.
        let vlc_upnp = recognize_headers(&headers(
            "Darwin/27.3.0, UPnP/1.0, Portable SDK for UPnP devices/1.14.13",
            "",
            "",
        ));
        assert_eq!(vlc_upnp.kind, DeviceKind::Computer);
        assert_eq!(vlc_upnp.profile, DlnaClientProfile::Vlc);

        assert_eq!(
            recognize_headers(&headers("UPnP/1.0 DLNADOC/1.50", "", "")),
            RecognizedClient::UNKNOWN
        );
    }

    // -----------------------------------------------------------------------
    // Device description recognition
    // -----------------------------------------------------------------------

    #[test]
    fn samsung_descriptions_across_generations() {
        // Issue #79's set.
        let seven = recognize_description(&description(
            "Samsung Electronics",
            "UE49KS7000",
            "AllShare1.0",
            "Samsung TV DMR",
            "[TV] Samsung 7 Series (49)",
        ));
        assert_eq!(
            seven,
            RecognizedClient::new(
                Brand::Samsung,
                DeviceKind::Television,
                DlnaClientProfile::SamsungTv
            )
        );
        // Renamed by its owner: the friendly name says nothing, the
        // manufacturer does.
        assert_eq!(
            recognize_description(&description(
                "Samsung Electronics",
                "UE40D7000",
                "AllShare1.0",
                "Samsung TV DMR",
                "Lounge",
            ))
            .profile,
            DlnaClientProfile::SamsungTv
        );
        // 2011 AllShare-era and 2023-2024 models.
        for model in [
            "UE40D7000",
            "UN46F8000",
            "UE55H6400",
            "UE65KS9590",
            "UN49M5300",
            "UN65TU7000FXZA",
            "QA65CU8500SXNZ",
            "TQ43CU7172UXXC",
            "UA65DU8000SXNZ",
            "UE55DU8000",
            "HG55BU800EUXEN",
            "QA65S90CASXNZ",
        ] {
            let result = recognize_description(&description(
                "Samsung Electronics",
                model,
                "AllShare1.0",
                "Samsung TV DMR",
                "Living Room",
            ));
            assert_eq!(result.profile, DlnaClientProfile::SamsungTv, "{model}");
        }
        // QLED across regions and retail codes, 2019 to 2025.
        for model in [
            "QN49Q70RAFXZA",
            "QN75Q90RAFXZA",
            "QE55Q90T",
            "QE55QN95AATXXU",
            "TQ43Q68CAUXXC",
            "GQ55Q90T",
            "QA65Q60D",
            "QN90A",
            "QN90F",
            "Q90R",
        ] {
            let result = recognize_description(&description(
                "Samsung Electronics",
                model,
                "AllShare1.0",
                "Samsung TV DMR",
                "Living Room",
            ));
            assert_eq!(result.profile, DlnaClientProfile::SamsungTvQ, "{model}");
        }
        // Samsung's own Blu-ray players and soundbars share the maker's
        // profile but are not televisions.
        let bdp = recognize_description(&description(
            "Samsung Electronics",
            "BD-J5900",
            "",
            "Samsung BD DMR",
            "Blu-ray Disc Player",
        ));
        assert_eq!(bdp.kind, DeviceKind::DiscPlayer);
        assert_eq!(bdp.profile, DlnaClientProfile::SamsungTv);
        let soundbar = recognize_description(&description(
            "Samsung Electronics",
            "HW-Q990B",
            "",
            "",
            "Soundbar",
        ));
        assert_eq!(soundbar.kind, DeviceKind::Speaker);
    }

    #[test]
    fn samsung_without_a_manufacturer_is_still_recognised() {
        let result = recognize_description(&description(
            "",
            "UE40D7000",
            "",
            "",
            "[TV] UE40D7000",
        ));
        assert_eq!(result.brand, Brand::Samsung);
        assert_eq!(result.profile, DlnaClientProfile::SamsungTv);
    }

    #[test]
    fn lg_description() {
        let webos = recognize_description(&description(
            "LG Electronics",
            "LG Smart TV",
            "55UJ652T-TB",
            "LG WebOSTV DMRplus",
            "[LG] webOS TV",
        ));
        assert_eq!(
            webos,
            RecognizedClient::new(Brand::Lg, DeviceKind::Television, DlnaClientProfile::LgTv)
        );
        // 55UH6030-UC: friendlyName and manufacturer identify it while
        // modelName is a generic "LG Smart TV".
        assert_eq!(
            recognize_description(&description(
                "LG Electronics",
                "LG Smart TV",
                "55UH6030-UC",
                "",
                "LG-webOSTV",
            ))
            .profile,
            DlnaClientProfile::LgTv
        );
    }

    #[test]
    fn sony_descriptions() {
        // 2010-era BRAVIA.
        let bravia = recognize_description(&description(
            "Sony Corporation",
            "KDL-40NX800",
            "",
            "BRAVIA",
            "BRAVIA KDL-40NX800",
        ));
        assert_eq!(
            bravia,
            RecognizedClient::new(
                Brand::Sony,
                DeviceKind::Television,
                DlnaClientProfile::SonyBravia
            )
        );
        // 2019+ X series.
        assert_eq!(
            recognize_description(&description(
                "Sony Corporation",
                "KD-50X80J",
                "",
                "",
                "BRAVIA 4K GB ATV3",
            ))
            .profile,
            DlnaClientProfile::SonyBravia
        );
        // 2023 L series.
        assert_eq!(
            recognize_description(&description(
                "Sony Corporation",
                "KD-85X80L",
                "",
                "BRAVIA",
                "KD-85X80L",
            ))
            .profile,
            DlnaClientProfile::SonyBravia
        );
        // Blu-ray Disc Player.
        let bdp = recognize_description(&description(
            "Sony Corporation",
            "Blu-ray Disc Player",
            "",
            "",
            "Blu-ray Disc Player",
        ));
        assert_eq!(bdp.kind, DeviceKind::DiscPlayer);
        assert_eq!(bdp.profile, DlnaClientProfile::SonyBdp);
        // PlayStation 3/4/5.
        let ps = recognize_description(&description(
            "Sony Computer Entertainment Inc.",
            "PLAYSTATION 3",
            "",
            "",
            "PLAYSTATION 3",
        ));
        assert_eq!(ps.kind, DeviceKind::GameConsole);
        assert_eq!(ps.profile, DlnaClientProfile::PlayStation);
    }

    #[test]
    fn panasonic_descriptions() {
        for (friendly, model) in [
            ("VIERA GT50 Series", "Panasonic VIErA"),
            ("55DX640_Series", "Panasonic VIErA"),
            ("HZ1500 Series", "Panasonic VIErA"),
        ] {
            let result = recognize_description(&description(
                "Panasonic",
                model,
                "TH-55DX640Z",
                "",
                friendly,
            ));
            assert_eq!(result.brand, Brand::Panasonic, "{friendly}");
            assert_eq!(result.kind, DeviceKind::Television, "{friendly}");
            assert_eq!(result.profile, DlnaClientProfile::PanasonicTv, "{friendly}");
        }
    }

    #[test]
    fn philips_descriptions() {
        // PUS 6500 / PUS 8503: friendlyName is the model number, modelName is
        // the generic "Philips TV DMR".
        for (model_number, friendly) in [("2k15MTK", "50PUS6523/12"), ("2k15MTK", "49PUS8503/12")] {
            let result = recognize_description(&description(
                "Philips",
                "Philips TV DMR",
                model_number,
                "UPnP Media Renderer 1.0",
                friendly,
            ));
            assert_eq!(
                result,
                RecognizedClient::new(
                    Brand::Philips,
                    DeviceKind::Television,
                    DlnaClientProfile::PhilipsTv
                ),
                "{friendly}"
            );
        }
        // Android TV build on a Philips panel, friendlyName "Android TV".
        let android = recognize_description(&description(
            "Philips",
            "Philips TV DMR",
            "2k15MTK",
            "IPI Media Renderer",
            "Android TV",
        ));
        assert_eq!(android.profile, DlnaClientProfile::PhilipsTv);
        // TP Vision builds Philips TVs.
        assert_eq!(
            recognize_description(&description(
                "TP Vision",
                "55PUS8007",
                "",
                "",
                "55PUS8007/12",
            ))
            .profile,
            DlnaClientProfile::PhilipsTv
        );
    }

    #[test]
    fn other_television_brands_from_descriptions() {
        for (manufacturer, model, friendly, brand) in [
            ("Hisense", "LTDN42K680XWSEU3D4742", "LTDN42K680XWSEU3D4742", Brand::Hisense),
            ("Hisense", "SmartTV 4K FFM", "Living Room", Brand::Hisense),
            ("TCL", "55R635", "TCL Roku TV", Brand::Tcl),
            ("TTE Technology", "55R635", "TCL 55R635", Brand::Tcl),
            ("Vizio", "V505-J09", "Vizio TV", Brand::Vizio),
            ("VIZIO Inc.", "M55-C2", "Vizio M55-C2", Brand::Vizio),
            ("SHARP", "LC-55Q7500U", "AQUOS 55", Brand::Sharp),
            ("Xiaomi", "MiTV-MSSP3", "Mi TV 4S", Brand::Xiaomi),
            ("Toshiba", "55C350KU", "REGZA 55C350KU", Brand::Toshiba),
            ("Grundig", "55GUB7060", "Grundig TV", Brand::Grundig),
            ("Telefunken", "XH55U700", "Telefunken TV", Brand::Telefunken),
            ("Loewe", "bild 3.55", "Loewe bild 3", Brand::Loewe),
            ("Beko", "B55D675B", "Beko TV", Brand::Beko),
        ] {
            let result = recognize_description(&description(
                manufacturer,
                model,
                "",
                "",
                friendly,
            ));
            assert_eq!(result.brand, brand, "{manufacturer}");
            assert_eq!(result.kind, DeviceKind::Television, "{manufacturer}");
            assert_eq!(
                result.profile,
                DlnaClientProfile::GenericTv,
                "{manufacturer}"
            );
        }
    }

    #[test]
    fn streaming_boxes_from_descriptions() {
        let roku_box = recognize_description(&description(
            "Roku",
            "3820X",
            "",
            "",
            "Roku Ultra",
        ));
        assert_eq!(roku_box.brand, Brand::Roku);
        assert_eq!(roku_box.kind, DeviceKind::StreamingPlayer);
        assert_eq!(roku_box.profile, DlnaClientProfile::Standard);

        let roku_tv = recognize_description(&description(
            "Roku",
            "55R4",
            "",
            "",
            "Roku TV",
        ));
        assert_eq!(roku_tv.kind, DeviceKind::Television);
        assert_eq!(roku_tv.profile, DlnaClientProfile::GenericTv);

        let chromecast = recognize_description(&description(
            "Google Inc.",
            "Chromecast",
            "",
            "",
            "Living Room",
        ));
        assert_eq!(chromecast.brand, Brand::Google);
        assert_eq!(chromecast.kind, DeviceKind::StreamingPlayer);

        let apple_tv = recognize_description(&description(
            "Apple Inc.",
            "AppleTV3,2",
            "",
            "",
            "Apple TV",
        ));
        assert_eq!(apple_tv.brand, Brand::Apple);
        assert_eq!(apple_tv.kind, DeviceKind::StreamingPlayer);

        let fire_tv = recognize_description(&description(
            "Amazon",
            "AFTMM",
            "",
            "",
            "Living Room",
        ));
        assert_eq!(fire_tv.brand, Brand::Amazon);
        assert_eq!(fire_tv.kind, DeviceKind::StreamingPlayer);
    }

    #[test]
    fn xbox_from_description() {
        let xbox = recognize_description(&description(
            "Microsoft Corporation",
            "Xbox Series X",
            "",
            "",
            "Xbox",
        ));
        assert_eq!(
            xbox,
            RecognizedClient::new(
                Brand::Microsoft,
                DeviceKind::GameConsole,
                DlnaClientProfile::Xbox
            )
        );
    }

    #[test]
    fn unknown_description_is_unknown() {
        assert_eq!(
            recognize_description(&description("", "", "", "", "")),
            RecognizedClient::UNKNOWN
        );
        let speaker = recognize_description(&description(
            "Acme Audio",
            "Speaker 3000",
            "",
            "",
            "Kitchen Speaker",
        ));
        assert_eq!(speaker.brand, Brand::Unknown);
        assert_eq!(speaker.profile, DlnaClientProfile::Standard);
    }

    #[test]
    fn manufacturer_outranks_a_friendly_name_that_mentions_another_brand() {
        // A Chromecast in a room whose owner named it after their television.
        let result = recognize_description(&description(
            "Google Inc.",
            "Chromecast",
            "",
            "",
            "Samsung TV",
        ));
        assert_eq!(result.brand, Brand::Google);
        assert_eq!(result.profile, DlnaClientProfile::Standard);
    }

    #[test]
    fn samsung_phone_description_is_not_a_television() {
        // Galaxy phones expose a MediaRenderer over Wi-Fi Display; the maker
        // is Samsung, but the model is not a set.
        let phone = recognize_description(&description(
            "Samsung Electronics",
            "SM-G991B",
            "",
            "",
            "Galaxy S21",
        ));
        assert_eq!(phone.brand, Brand::Samsung);
        assert_eq!(phone.kind, DeviceKind::Computer);
        assert_eq!(phone.profile, DlnaClientProfile::Standard);
    }
}
