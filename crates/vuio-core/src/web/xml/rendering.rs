#![deny(clippy::string_slice)]

use super::*;
use std::fmt::Write as _;

pub(super) fn write_xml_escaped<W: std::fmt::Write>(
    target: &mut W,
    value: &str,
) -> std::fmt::Result {
    let mut unescaped_start = 0;
    for (offset, character) in value.char_indices() {
        let replacement = match character {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '"' => Some("&quot;"),
            '\'' => Some("&apos;"),
            value if !is_valid_xml_character(value) => Some("\u{fffd}"),
            _ => None,
        };
        if let Some(replacement) = replacement {
            target.write_str(
                value
                    .get(unescaped_start..offset)
                    .expect("char indices are UTF-8 boundaries"),
            )?;
            target.write_str(replacement)?;
            unescaped_start = offset + character.len_utf8();
        }
    }
    target.write_str(
        value
            .get(unescaped_start..)
            .expect("char indices are UTF-8 boundaries"),
    )
}

pub(super) fn is_valid_xml_character(character: char) -> bool {
    matches!(character, '\u{9}' | '\u{a}' | '\u{d}')
        || ('\u{20}'..='\u{d7ff}').contains(&character)
        || ('\u{e000}'..='\u{fffd}').contains(&character)
        || ('\u{10000}'..='\u{10ffff}').contains(&character)
}

pub(super) struct XmlEscaped<'a>(&'a str);

impl std::fmt::Display for XmlEscaped<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_xml_escaped(formatter, self.0)
    }
}

pub(super) fn xml_escape(value: &str) -> XmlEscaped<'_> {
    XmlEscaped(value)
}

/// Writes a complete DIDL document as the escaped text of SOAP's `<Result>`
/// directly into the final response buffer.
pub(super) struct ByteBuffer(Vec<u8>);

impl ByteBuffer {
    fn with_capacity(capacity: usize) -> Self {
        Self(Vec::with_capacity(capacity))
    }

    fn into_bytes(self) -> Bytes {
        Bytes::from(self.0)
    }
}

impl std::fmt::Write for ByteBuffer {
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        self.0.extend_from_slice(value.as_bytes());
        Ok(())
    }
}

pub(super) struct SoapResultWriter<'a, W: std::fmt::Write>(pub(super) &'a mut W);

impl<W: std::fmt::Write> SoapResultWriter<'_, W> {
    pub(super) fn push_str(&mut self, value: &str) {
        let _ = std::fmt::Write::write_str(self, value);
    }
}

impl<W: std::fmt::Write> std::fmt::Write for SoapResultWriter<'_, W> {
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        write_xml_escaped(self.0, value)
    }
}

/// Get the appropriate UPnP class for a given MIME type.
pub(super) fn get_upnp_class(mime_type: &str) -> &str {
    if mime_type.starts_with("video/") {
        "object.item.videoItem"
    } else if mime_type.starts_with("audio/") {
        "object.item.audioItem.musicTrack"
    } else if mime_type.starts_with("image/") {
        "object.item.imageItem.photo"
    } else {
        "object.item" // Generic item
    }
}

/// Format duration in seconds to HH:MM:SS format for DLNA
pub(super) fn format_duration(duration_seconds: u64) -> String {
    let hours = duration_seconds / 3600;
    let minutes = (duration_seconds % 3600) / 60;
    let seconds = duration_seconds % 60;
    format!("{:02}:{:02}:{:02}", hours, minutes, seconds)
}

/// Samsung TVs append a MIME-derived extension to `dc:title`. If the title already
/// ends with the file's extension (common when falling back to `filename`), strip it.
pub(super) fn strip_matching_media_extension(base: &str, filename: &str) -> String {
    let Some(ext) = std::path::Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
    else {
        return base.to_string();
    };
    if let Some((stem, base_ext)) = base.rsplit_once('.') {
        if !stem.is_empty() && base_ext.eq_ignore_ascii_case(ext) {
            return stem.to_string();
        }
    }
    base.to_string()
}

pub(super) fn didl_display_title(
    title: Option<&str>,
    filename: &str,
    client: crate::web::client::DlnaClientProfile,
) -> String {
    let base = title.unwrap_or(filename);
    if client.strips_title_extension() {
        strip_matching_media_extension(base, filename)
    } else {
        base.to_string()
    }
}

#[derive(Clone)]
pub struct BrowseRenderContext {
    pub client: crate::web::client::DlnaClientProfile,
    pub server_ip: String,
    pub server_port: u16,
    pub autoplay_enabled: bool,
    pub subtitles_enabled: bool,
    pub update_id: u32,
    pub bookmarks: HashMap<i64, u32>,
    /// Whether, and how, to offer a decoded alternative for AC-3/DTS items.
    ///
    /// `None` in a build with no decoder, or with `[transcode] enabled = false`
    /// — either way the writers emit exactly the one `<res>` they always did.
    pub transcode: Option<TranscodeAdvert>,
}

/// One resource this server can produce in place of an item it may not play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvertResource {
    /// MIME type of the produced resource.
    pub mime: &'static str,
    /// Path suffix under `/media/{id}/` that serves it.
    pub path: &'static str,
    /// The `DLNA.ORG_OP` value this resource can actually honour.
    ///
    /// Stated per resource, and it differs: constant-bitrate LPCM divides a byte
    /// offset straight back into a sample, so it is `11`; a re-encoded AAC
    /// stream has no length to seek within, so it is `00`; a remuxed film is
    /// `10`, time seek only, because a byte offset into a stream produced on
    /// demand does not name a fixed place in it.
    pub op: &'static str,
    /// Whether the `<res>` states a `size`.
    ///
    /// None of them do, and for three different reasons. Decoded LPCM has an
    /// exact length that only its plan knows; re-encoded AAC has no length at
    /// all until it exists; and the remuxed film has one the streaming handler
    /// works out from the file's soundtracks and then makes true by padding the
    /// body — which a browse response must not open the file to learn. A `size`
    /// here would be a second, worse answer to a question the response itself
    /// answers exactly.
    ///
    /// Kept as a field rather than deleted because it is the shape of the
    /// question, and a resource with a length known up front would state it.
    pub sized: bool,
}

/// The item a decoded alternative is being written for.
///
/// Grouped rather than passed loose because every one of these is a property of
/// the same row, and a `<res>` writer taking seven positional arguments is one
/// transposed pair away from advertising a film's duration as its size.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AdvertItem<'a> {
    pub file_id: i64,
    pub mime: &'a str,
    pub duration: Option<u64>,
    /// The stored file's size. Not written into any `<res>` today — see
    /// [`AdvertResource::sized`] — and kept because it is what a resource with a
    /// length known from the index would be sized from.
    pub source_size: u64,
    /// Whether this item's audio is AC-3 or E-AC-3, which decides between
    /// [`TranscodeAdvert::audio`] and [`TranscodeAdvert::audio_if_dolby`].
    pub audio_is_dolby: bool,
}

/// How a decoded alternative resource should be advertised.
///
/// A plain value rather than a read of the config, so the XML writers stay
/// feature-blind and a test can set up either case directly. It carries both
/// answers because one DIDL response mixes films and music: the item's own MIME
/// type selects between them at the point the `<res>` is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranscodeAdvert {
    /// What an audio item is offered instead.
    pub audio: AdvertResource,
    /// What an audio item already carrying Dolby is offered instead.
    ///
    /// The decoded alternative exists because the renderer may not decode the
    /// original, so offering an AC-3 file an AC-3 alternative offers it the one
    /// codec it is already known to be stuck on, re-encoded a second time —
    /// worse than the original and no more playable. Only `audio_format =
    /// "ac3"` can collide this way, since AC-3 and E-AC-3 are the only sources
    /// decoded here that AAC and LPCM are not; under the other two settings
    /// this is the same resource as [`Self::audio`] and the distinction costs
    /// nothing.
    pub audio_if_dolby: AdvertResource,
    /// What a video item is offered instead, where this build can produce one.
    ///
    /// `None` in a build with no remuxer or no encoder. A film then gets no
    /// second resource at all rather than being offered its own soundtrack in
    /// place of itself.
    pub video: Option<AdvertResource>,
    /// Whether the decoded resource is listed before the original.
    pub first: bool,
}

impl TranscodeAdvert {
    /// The resource to offer for an item of `mime`, if there is one.
    ///
    /// `is_dolby` is the caller's answer to whether the item's *audio* is AC-3
    /// or E-AC-3 — decided in `web::item_audio_is_dolby`, because resolving a
    /// stored codec name is exactly the feature-gated knowledge these writers
    /// are kept clear of. It is meaningless for video, where the soundtrack is
    /// re-encoded inside a container either way.
    pub(crate) fn resource_for(&self, mime: &str, is_dolby: bool) -> Option<AdvertResource> {
        if mime.starts_with("video/") {
            self.video
        } else if is_dolby {
            Some(self.audio_if_dolby)
        } else {
            Some(self.audio)
        }
    }

    /// Write the decoded alternative for `item`.
    fn write<W: std::fmt::Write>(
        &self,
        output: &mut W,
        context: &BrowseRenderContext,
        item: &AdvertItem<'_>,
    ) -> std::fmt::Result {
        self.write_didl(output, &context.server_ip, context.server_port, item)
    }

    /// The same, for the fallback writer, which carries its address loose rather
    /// than in a context.
    ///
    /// `DLNA.ORG_CI=1` is the conversion indicator: a renderer matching on
    /// protocolInfo has to be told these bytes were produced rather than stored,
    /// and every other `<res>` this server writes says `CI=0`.
    pub(crate) fn write_didl<W: std::fmt::Write>(
        &self,
        output: &mut W,
        server_ip: &str,
        server_port: u16,
        item: &AdvertItem<'_>,
    ) -> std::fmt::Result {
        let &AdvertItem {
            file_id,
            mime,
            duration,
            source_size,
            audio_is_dolby,
        } = item;
        let Some(resource) = self.resource_for(mime, audio_is_dolby) else {
            return Ok(());
        };
        write!(
            output,
            r#"<res protocolInfo="http-get:*:{}:DLNA.ORG_OP={};DLNA.ORG_CI=1;DLNA.ORG_FLAGS=01700000000000000000000000000000""#,
            resource.mime, resource.op
        )?;
        if resource.sized {
            write!(
                output,
                r#" size="{}""#,
                crate::web::promised_transcode_length(source_size)
            )?;
        }
        if let Some(seconds) = duration {
            write!(
                output,
                r#" duration="{:02}:{:02}:{:02}""#,
                seconds / 3600,
                (seconds % 3600) / 60,
                seconds % 60
            )?;
        }
        write!(
            output,
            ">http://{}:{}/media/{}/{}</res>",
            server_ip, server_port, file_id, resource.path
        )
    }
}

/// UPnP container classes.
///
/// Control points key display off these: a `musicAlbum` gets album art and
/// track listing, a `musicArtist` gets grouped under Artists, a
/// `playlistContainer` offers "play all". Announcing everything as a
/// `storageFolder` is what makes a categorized library look like a file tree.
pub mod container_class {
    pub const STORAGE_FOLDER: &str = "object.container.storageFolder";
    pub const MUSIC_ARTIST: &str = "object.container.person.musicArtist";
    pub const MUSIC_ALBUM: &str = "object.container.album.musicAlbum";
    pub const MUSIC_GENRE: &str = "object.container.genre.musicGenre";
    pub const PLAYLIST: &str = "object.container.playlistContainer";
}

/// One container as it will be rendered into a DIDL document.
#[derive(Clone, Debug)]
pub struct ContainerSpec {
    pub id: String,
    pub title: String,
    pub class: &'static str,
    pub child_count: usize,
    /// A record whose cover art represents this container, if it has one.
    pub album_art_id: Option<i64>,
}

impl ContainerSpec {
    pub fn folder(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            class: container_class::STORAGE_FOLDER,
            child_count: 1,
            album_art_id: None,
        }
    }

    pub fn with_class(mut self, class: &'static str) -> Self {
        self.class = class;
        self
    }

    pub fn with_child_count(mut self, child_count: usize) -> Self {
        self.child_count = child_count;
        self
    }

    pub fn with_album_art(mut self, album_art_id: Option<i64>) -> Self {
        self.album_art_id = album_art_id;
        self
    }
}

/// The one place a `<container>` element is written.
pub(super) fn write_container<W: std::fmt::Write>(
    output: &mut W,
    spec: &ContainerSpec,
    parent_id: &str,
    client: crate::web::client::DlnaClientProfile,
    server_ip: &str,
    server_port: u16,
) -> std::fmt::Result {
    write!(
        output,
        r#"<container id="{}" parentID="{}" restricted="1" searchable="0" childCount="{}"><dc:title>{}</dc:title><upnp:class>{}</upnp:class>"#,
        xml_escape(&spec.id),
        xml_escape(parent_id),
        spec.child_count,
        xml_escape(&spec.title),
        spec.class
    )?;
    if let Some(art_id) = spec.album_art_id {
        write!(
            output,
            "<upnp:albumArtURI>http://{server_ip}:{server_port}/media/{art_id}/cover</upnp:albumArtURI>"
        )?;
    }
    if client.uses_sony_media_class() {
        let class = if spec.id.contains("audio") || spec.id.contains("music") {
            "A"
        } else if spec.id.contains("image") || spec.id.contains("picture") {
            "P"
        } else {
            "V"
        };
        write!(
            output,
            r#"<av:mediaClass xmlns:av="urn:schemas-sony-com:av">{class}</av:mediaClass>"#
        )?;
    }
    output.write_str("</container>")
}

/// Derive the object id a filesystem-backed subdirectory browses under.
pub(crate) fn directory_container_id(object_id: &str, path: &str, name: &str) -> String {
    if path.starts_with("audio/")
        || path.starts_with("video/")
        || path.starts_with("image/")
        || path.starts_with("radio/")
        || path == "audio"
        || path == "video"
        || path == "image"
        || path == "radio"
    {
        path.to_owned()
    } else if path
        .strip_prefix('d')
        .is_some_and(|suffix| suffix.chars().all(|c| c.is_ascii_digit()))
    {
        format!("{}/{}", object_id.trim_end_matches('/'), path)
    } else {
        format!(
            "{}/{}",
            object_id.trim_end_matches('/'),
            crate::web::object_id::encode_folder_segment(name)
        )
    }
}

pub(super) fn write_directory<W: std::fmt::Write, D: DirectoryView>(
    output: &mut W,
    object_id: &str,
    container: &D,
    context: &BrowseRenderContext,
) -> std::fmt::Result {
    // A listed directory always holds something, so a backend that cannot
    // count (0) keeps the folder's non-empty default rather than claiming empty.
    let child_count = usize::try_from(container.child_count())
        .unwrap_or(usize::MAX)
        .max(1);
    let spec = ContainerSpec::folder(
        directory_container_id(object_id, container.path(), container.name()),
        container.name(),
    )
    .with_child_count(child_count);
    write_container(
        output,
        &spec,
        object_id,
        context.client,
        &context.server_ip,
        context.server_port,
    )
}

pub(super) fn write_media_view<W: std::fmt::Write, V: MediaFileView>(
    output: &mut W,
    object_id: &str,
    file: &V,
    context: &BrowseRenderContext,
) -> std::fmt::Result {
    let Some(file_id) = file.id().filter(|id| *id > 0) else {
        return Ok(());
    };
    let mime = file.mime_type();
    let is_radio = mime == "audio/radio";
    let has_srt = context.subtitles_enabled && file.subtitle_available();
    let title = didl_display_title(file.title(), file.filename(), context.client);
    write!(
        output,
        r#"<item id="{}" parentID="{}" restricted="1"><dc:title>{}"#,
        file_id,
        xml_escape(object_id),
        xml_escape(&title)
    )?;
    if context.client.appends_dot_to_subtitled_title() && has_srt {
        output.write_char('.')?;
    }
    output.write_str("</dc:title>")?;

    if mime.starts_with("audio/") {
        if let Some(value) = file.artist() {
            write!(output, "<upnp:artist>{}</upnp:artist>", xml_escape(value))?;
        }
        if let Some(value) = file.album() {
            write!(output, "<upnp:album>{}</upnp:album>", xml_escape(value))?;
        }
        if let Some(value) = file.genre() {
            write!(output, "<upnp:genre>{}</upnp:genre>", xml_escape(value))?;
        }
        if let Some(value) = file.track_number() {
            write!(
                output,
                "<upnp:originalTrackNumber>{value}</upnp:originalTrackNumber>"
            )?;
        }
        if let Some(value) = file.year() {
            write!(output, "<dc:date>{value}-01-01</dc:date>")?;
        }
        if let Some(value) = file.album_artist() {
            write!(
                output,
                "<upnp:albumArtist>{}</upnp:albumArtist>",
                xml_escape(value)
            )?;
        }
        if let Some(value) = file.composer() {
            write!(
                output,
                r#"<upnp:author role="Composer">{}</upnp:author>"#,
                xml_escape(value)
            )?;
        }
        write!(
            output,
            "<upnp:albumArtURI>http://{}:{}/media/{}/cover</upnp:albumArtURI>",
            context.server_ip, context.server_port, file_id
        )?;
    }
    write!(output, "<upnp:class>{}</upnp:class>", get_upnp_class(mime))?;

    let flags = if context.autoplay_enabled {
        "DLNA.ORG_OP=11;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000"
    } else {
        "DLNA.ORG_OP=11;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=00D00000000000000000000000000000"
    };
    let wire_mime = if is_radio {
        "audio/mpeg"
    } else {
        context.client.wire_mime(mime)
    };
    // A second resource for an item whose audio this renderer may not be able to
    // decode. Both are offered and the renderer picks — which is the whole point:
    // there is no reliable table of which television model licensed which codec,
    // and guessing wrong is worse than letting it choose. `prefer` decides the
    // order, for the renderers that take the first without looking.
    let audio_is_dolby = crate::web::item_audio_is_dolby(file.codec(), mime, file.filename());
    let transcoded = context
        .transcode
        .filter(|_| !is_radio)
        .filter(|_| crate::web::item_needs_transcode(file.codec(), mime, file.filename()))
        .filter(|advert| advert.resource_for(mime, audio_is_dolby).is_some())
        .filter(|_| {
            !mime.starts_with("video/") || crate::web::item_can_remux_video(file.video_codec())
        });
    let is_dts = !mime.starts_with("video/")
        || file
            .codec()
            .map(|c| c.trim().to_ascii_lowercase())
            .map(|c| c == "dca" || c == "dts" || c == "a_dts")
            .unwrap_or_else(|| {
                mime.contains("dts") || file.filename().to_ascii_lowercase().ends_with(".dts")
            });
    // See `browse.rs`: this decides whether to hide the original, not whether to
    // offer the decoded resource. The decoded resource is offered either way.
    let is_forced = transcoded.as_ref().is_some_and(|a| a.first && is_dts);
    let item_duration = file.duration_secs().map(|value| value as u64);
    if let Some(advert) = transcoded.filter(|a| a.first) {
        advert.write(
            output,
            context,
            &AdvertItem {
                file_id,
                mime,
                duration: item_duration,
                source_size: file.size(),
                audio_is_dolby,
            },
        )?;
    }

    if !is_forced {
        write!(
            output,
            r#"<res protocolInfo="http-get:*:{wire_mime}:{flags}" size="{}""#,
            if is_radio { 0 } else { file.size() }
        )?;
        if !is_radio && (mime.starts_with("video/") || mime.starts_with("audio/")) {
            if let Some(seconds) = file.duration_secs().map(|value| value as u64) {
                write!(
                    output,
                    r#" duration="{:02}:{:02}:{:02}""#,
                    seconds / 3600,
                    (seconds % 3600) / 60,
                    seconds % 60
                )?;
            }
        }
        if !is_radio {
            // Renderers use these to decide whether they can play a track before
            // fetching a byte of it. Note that DLNA's `res@bitrate` is *bytes* per
            // second, not bits, which is the usual thing to get wrong.
            if let Some(bits_per_second) = file.bit_rate().filter(|rate| *rate > 0) {
                write!(output, r#" bitrate="{}""#, bits_per_second / 8)?;
            }
            if let Some(sample_rate) = file.sample_rate().filter(|rate| *rate > 0) {
                write!(output, r#" sampleFrequency="{sample_rate}""#)?;
            }
            if let Some(channels) = file.channels().filter(|count| *count > 0) {
                write!(output, r#" nrAudioChannels="{channels}""#)?;
            }
            if let Some(bits) = file.bits_per_sample().filter(|bits| *bits > 0) {
                write!(output, r#" bitsPerSample="{bits}""#)?;
            }
        }
        if context.client.advertises_pv_subtitle_file() && has_srt {
            write!(
                output,
                r#" pv:subtitleFileUri="http://{}:{}/media/{}/subtitle" pv:subtitleFileType="SRT""#,
                context.server_ip, context.server_port, file_id
            )?;
        }
        write!(
            output,
            ">http://{}:{}/media/{}</res>",
            context.server_ip, context.server_port, file_id
        )?;
        if let Some(advert) = transcoded.filter(|a| !a.first) {
            advert.write(
            output,
            context,
            &AdvertItem {
                file_id,
                mime,
                duration: item_duration,
                source_size: file.size(),
                audio_is_dolby,
            },
        )?;
        }
    }
    if context.client.offers_srt_resource() && has_srt {
        write!(
            output,
            r#"<res protocolInfo="http-get:*:text/srt:*">http://{}:{}/media/{}/subtitle</res>"#,
            context.server_ip, context.server_port, file_id
        )?;
    }
    if context.client.uses_caption_info() && has_srt {
        write!(
            output,
            r#"<sec:CaptionInfoEx sec:type="srt">http://{}:{}/media/{}/subtitle</sec:CaptionInfoEx>"#,
            context.server_ip, context.server_port, file_id
        )?;
    }
    if context.client.uses_bookmarks() {
        let bookmark = context
            .bookmarks
            .get(&file_id)
            .copied()
            .unwrap_or(0)
            .saturating_mul(context.client.bookmark_scale());
        write!(
            output,
            "<sec:dcmInfo>CREATIONDATE=0,FOLDER={},BM={bookmark}</sec:dcmInfo>",
            xml_escape(file.filename())
        )?;
    }
    output.write_str("</item>")
}

/// A single media item as a BrowseMetadata response.
///
/// Samsung televisions ask for the metadata of the item they are about to play
/// before opening it. Answering with a container leaves them without the
/// item's `<res>` and its subtitle advertisement (`<sec:CaptionInfoEx>`), which
/// is why this is the item's own DIDL in the same SOAP envelope as any other
/// Browse response.
pub fn generate_media_item_metadata_response(
    parent_id: &str,
    file: &impl MediaFileView,
    context: &BrowseRenderContext,
) -> String {
    use std::fmt::Write as _;

    let mut response = String::with_capacity(1024);
    response.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
    <s:Body>
        <u:BrowseResponse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
            <Result>"#,
    );
    let mut didl = SoapResultWriter(&mut response);
    didl.push_str(r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:pv="http://www.pv.com/pvplay/" xmlns:sec="http://www.sec.co.kr/">"#);
    let _ = write_media_view(&mut didl, parent_id, file, context);
    didl.push_str("</DIDL-Lite>");
    let _ = write!(
        &mut response,
        r#"</Result>
            <NumberReturned>1</NumberReturned>
            <TotalMatches>1</TotalMatches>
            <UpdateID>{}</UpdateID>
        </u:BrowseResponse>
    </s:Body>
</s:Envelope>"#,
        context.update_id
    );
    response
}

pub fn generate_indexed_browse_response<S: DatabaseReadSession>(
    session: &mut S,
    canonical_parent: &str,
    mime_family: &str,
    object_id: &str,
    starting_index: usize,
    requested_count: usize,
    context: BrowseRenderContext,
) -> Result<Bytes> {
    let directory_count = session
        .visit_direct_subdirectories(
            canonical_parent,
            (!mime_family.is_empty()).then_some(mime_family),
            0,
            0,
            |_| Ok(()),
        )?
        .matched;
    let directory_limit = requested_count.min(directory_count.saturating_sub(starting_index));
    let file_offset = starting_index.saturating_sub(directory_count);
    let file_limit = requested_count.saturating_sub(directory_limit);

    let mut response = ByteBuffer::with_capacity(750 + requested_count.saturating_mul(500));
    response.write_str(r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
    <s:Body><u:BrowseResponse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1"><Result>"#)?;
    let mut result = SoapResultWriter(&mut response);
    result.push_str(r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:pv="http://www.pv.com/pvplay/" xmlns:sec="http://www.sec.co.kr/">"#);
    let directory_summary = session.visit_direct_subdirectories(
        canonical_parent,
        (!mime_family.is_empty()).then_some(mime_family),
        starting_index,
        directory_limit,
        |directory| {
            write_directory(&mut result, object_id, &directory, &context)
                .map_err(|_| anyhow::anyhow!("failed to construct directory XML"))
        },
    )?;
    let query = MediaFileQuery::Directory {
        path: canonical_parent.to_owned(),
        mime_family: (!mime_family.is_empty()).then(|| mime_family.to_owned()),
    };
    let summary = session.visit_files(&query, file_offset, file_limit, |file| {
        write_media_view(&mut result, object_id, &file, &context)
            .map_err(|_| anyhow::anyhow!("failed to construct browse XML"))
    })?;
    result.push_str("</DIDL-Lite>");
    let returned = directory_summary.visited + summary.visited;
    let total = directory_count + summary.matched;
    write!(&mut response, "</Result><NumberReturned>{returned}</NumberReturned><TotalMatches>{total}</TotalMatches><UpdateID>{}</UpdateID></u:BrowseResponse></s:Body></s:Envelope>", context.update_id)?;
    Ok(response.into_bytes())
}

pub fn generate_indexed_items_response<S: DatabaseReadSession>(
    session: &mut S,
    query: MediaFileQuery,
    object_id: &str,
    starting_index: usize,
    requested_count: usize,
    context: BrowseRenderContext,
) -> Result<Bytes> {
    let mut response = ByteBuffer::with_capacity(750 + requested_count.saturating_mul(500));
    response.write_str(r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
    <s:Body><u:BrowseResponse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1"><Result>"#)?;
    let mut result = SoapResultWriter(&mut response);
    result.push_str(r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:pv="http://www.pv.com/pvplay/" xmlns:sec="http://www.sec.co.kr/">"#);
    let summary = session.visit_files(&query, starting_index, requested_count, |file| {
        write_media_view(&mut result, object_id, &file, &context)
            .map_err(|_| anyhow::anyhow!("failed to construct browse XML"))
    })?;
    result.push_str("</DIDL-Lite>");
    write!(&mut response, "</Result><NumberReturned>{}</NumberReturned><TotalMatches>{}</TotalMatches><UpdateID>{}</UpdateID></u:BrowseResponse></s:Body></s:Envelope>", summary.visited, summary.matched, context.update_id)?;
    Ok(response.into_bytes())
}
