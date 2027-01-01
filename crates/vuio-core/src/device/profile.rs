/// The behaviour profile of a DLNA client: the renderer-specific adjustments
/// its responses need beyond plain DLNA.
///
/// A profile is not the maker — that is [`crate::Brand`] — and not the kind of
/// device — that is [`crate::DeviceKind`]. It groups clients by what has to be
/// written differently for them, so two sets from the same maker with
/// different quirks can have different profiles, and two makes with the same
/// quirk can share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DlnaClientProfile {
    /// An Xbox: `video/x-msvideo` is advertised as `video/avi`.
    Xbox,
    /// A PlayStation: containers carry Sony's `<av:mediaClass>`.
    PlayStation,
    /// A Samsung television before the Q range: reads `sec:CaptionInfoEx`
    /// and the `CaptionInfo.sec` header, wants titles stripped of matching
    /// extensions, and counts `sec:dcmInfo` bookmarks in seconds.
    SamsungTv,
    /// A Samsung Q-series television: the same as [`Self::SamsungTv`], with
    /// bookmarks in milliseconds.
    SamsungTvQ,
    /// A Sony Blu-ray player: `video/x-matroska` and `video/mpeg` are
    /// advertised as `video/divx`, and containers carry `<av:mediaClass>`.
    SonyBdp,
    /// A Sony BRAVIA television: containers carry `<av:mediaClass>`.
    SonyBravia,
    /// An LG television: advertises the sidecar subtitle through
    /// `pv:subtitleFileUri`, a `text/srt` `<res>`, and a trailing dot on the
    /// title.
    LgTv,
    /// A Panasonic television: advertises the sidecar subtitle through
    /// `pv:subtitleFileUri`.
    PanasonicTv,
    /// A Philips television: like Samsung, reads `sec:CaptionInfoEx` and the
    /// `CaptionInfo.sec` header (their UMS profiles enable both).
    PhilipsTv,
    /// A recognised television with no brand-specific quirk: offered the
    /// sidecar subtitle as an ordinary `text/srt` `<res>`.
    GenericTv,
    /// VLC, desktop or mobile: browses UPnP through libupnp, whose default
    /// User-Agent is all it states while browsing, and loads a `text/srt`
    /// `<res>` from the item's DIDL as its subtitle slave.
    Vlc,
    /// Anything not recognised, or with nothing to adjust.
    Standard,
}

impl DlnaClientProfile {
    /// The MIME type to advertise in place of `mime`, or `mime` itself when
    /// the client takes it as stored.
    pub fn wire_mime<'a>(&self, mime: &'a str) -> &'a str {
        match (self, mime) {
            (Self::SamsungTv | Self::SamsungTvQ, "video/x-matroska") => "video/x-mkv",
            (Self::SamsungTv | Self::SamsungTvQ, "video/x-msvideo") => "video/mpeg",
            (Self::SonyBdp, "video/x-matroska" | "video/mpeg") => "video/divx",
            (Self::Xbox, "video/x-msvideo") => "video/avi",
            _ => mime,
        }
    }

    /// Whether the client reads Samsung's `sec:CaptionInfoEx` element and
    /// answers the `getCaptionInfo.sec` handshake with a `CaptionInfo.sec`
    /// response header.
    pub fn uses_caption_info(&self) -> bool {
        matches!(self, Self::SamsungTv | Self::SamsungTvQ | Self::PhilipsTv)
    }

    /// Whether video `<res>` elements carry `pv:subtitleFileUri` and
    /// `pv:subtitleFileType` attributes.
    pub fn advertises_pv_subtitle_file(&self) -> bool {
        matches!(self, Self::LgTv | Self::PanasonicTv)
    }

    /// Whether the sidecar subtitle is advertised as its own
    /// `http-get:*:text/srt:*` `<res>`.
    pub fn offers_srt_resource(&self) -> bool {
        matches!(self, Self::LgTv | Self::GenericTv | Self::Vlc)
    }

    /// Whether a trailing `.` is appended to the title when a subtitle exists.
    pub fn appends_dot_to_subtitled_title(&self) -> bool {
        matches!(self, Self::LgTv)
    }

    /// Whether a filename extension matching the media file is stripped from
    /// the DIDL title.
    pub fn strips_title_extension(&self) -> bool {
        matches!(self, Self::SamsungTv | Self::SamsungTvQ)
    }

    /// Whether containers carry Sony's `<av:mediaClass>` element.
    pub fn uses_sony_media_class(&self) -> bool {
        matches!(self, Self::SonyBdp | Self::SonyBravia | Self::PlayStation)
    }

    /// Whether items carry Samsung's `<sec:dcmInfo>` bookmark element and the
    /// server has to keep per-client bookmark state for this client.
    pub fn uses_bookmarks(&self) -> bool {
        matches!(self, Self::SamsungTv | Self::SamsungTvQ)
    }

    /// The unit `<sec:dcmInfo>` bookmark values are stated in: milliseconds
    /// for the Q range, seconds for the rest.
    pub fn bookmark_scale(&self) -> u32 {
        if matches!(self, Self::SamsungTvQ) {
            1000
        } else {
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_mime_maps_only_the_known_containers() {
        assert_eq!(
            DlnaClientProfile::SamsungTv.wire_mime("video/x-matroska"),
            "video/x-mkv"
        );
        assert_eq!(
            DlnaClientProfile::SamsungTvQ.wire_mime("video/x-msvideo"),
            "video/mpeg"
        );
        assert_eq!(
            DlnaClientProfile::SonyBdp.wire_mime("video/x-matroska"),
            "video/divx"
        );
        assert_eq!(
            DlnaClientProfile::SonyBdp.wire_mime("video/mpeg"),
            "video/divx"
        );
        assert_eq!(
            DlnaClientProfile::Xbox.wire_mime("video/x-msvideo"),
            "video/avi"
        );
        // Everything else is passed through untouched.
        assert_eq!(
            DlnaClientProfile::SamsungTv.wire_mime("video/mp4"),
            "video/mp4"
        );
        assert_eq!(
            DlnaClientProfile::Standard.wire_mime("video/x-matroska"),
            "video/x-matroska"
        );
        assert_eq!(
            DlnaClientProfile::SonyBravia.wire_mime("video/x-matroska"),
            "video/x-matroska"
        );
    }

    #[test]
    fn caption_quirks_stay_with_samsung_and_philips() {
        for profile in [
            DlnaClientProfile::SamsungTv,
            DlnaClientProfile::SamsungTvQ,
            DlnaClientProfile::PhilipsTv,
        ] {
            assert!(profile.uses_caption_info(), "{profile:?}");
        }
        assert!(!DlnaClientProfile::LgTv.uses_caption_info());
        assert!(!DlnaClientProfile::Standard.uses_caption_info());
    }

    #[test]
    fn subtitle_quirks_are_per_profile() {
        assert!(DlnaClientProfile::LgTv.advertises_pv_subtitle_file());
        assert!(DlnaClientProfile::PanasonicTv.advertises_pv_subtitle_file());
        assert!(!DlnaClientProfile::GenericTv.advertises_pv_subtitle_file());

        assert!(DlnaClientProfile::LgTv.offers_srt_resource());
        assert!(DlnaClientProfile::GenericTv.offers_srt_resource());
        assert!(DlnaClientProfile::Vlc.offers_srt_resource());
        assert!(!DlnaClientProfile::SamsungTv.offers_srt_resource());

        assert!(DlnaClientProfile::LgTv.appends_dot_to_subtitled_title());
        assert!(!DlnaClientProfile::GenericTv.appends_dot_to_subtitled_title());
    }

    #[test]
    fn samsung_bookmarks_scale_by_profile() {
        assert!(DlnaClientProfile::SamsungTv.uses_bookmarks());
        assert_eq!(DlnaClientProfile::SamsungTv.bookmark_scale(), 1);
        assert_eq!(DlnaClientProfile::SamsungTvQ.bookmark_scale(), 1000);
        assert!(!DlnaClientProfile::PhilipsTv.uses_bookmarks());
        assert!(DlnaClientProfile::SonyBravia.uses_sony_media_class());
        assert!(DlnaClientProfile::PlayStation.uses_sony_media_class());
        assert!(!DlnaClientProfile::Xbox.uses_sony_media_class());
    }
}
