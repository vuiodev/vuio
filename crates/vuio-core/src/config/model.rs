use serde::{Deserialize, Serialize};

pub(super) fn default_cleanup_deleted_files() -> bool {
    true
}

pub(super) fn default_mdns_enabled() -> bool {
    true
}

pub(super) fn default_false() -> bool {
    false
}

pub(super) fn default_session_ttl_hours() -> u64 {
    12
}

pub(super) fn default_autoplay_enabled() -> bool {
    true
}

pub(super) fn default_scan_playlists() -> bool {
    true
}

/// How often to sweep every root regardless of what the watcher reported.
///
/// Off by default (0): the watcher is authoritative, and a scheduled re-walk
/// of every library is exactly the idle cost a NAS or a slow spinning disk
/// should not pay every five minutes either. Enable an interval only on a mount that
/// cannot deliver filesystem events — a network filesystem whose changes
/// happen on another machine never will. Roots the watcher reports as having
/// lost events (a queue overflow or a rescan signal) are swept and reconciled
/// at the next reconciliation tick no matter what this is.
pub(super) fn default_full_rescan_interval_hours() -> u64 {
    0
}

pub(super) fn default_unavailable_root_grace_hours() -> u64 {
    168
}

/// Page cache per connection, in mebibytes.
///
/// The budget is per connection — one writer and two to four readers — but a
/// connection only allocates pages it actually reads, and on a normal workload
/// one reader does the heavy queries. Measured on a 500,000-file library, going
/// from 8 to 128 moved resident memory by about 160 MB, not by five times the
/// difference.
///
/// Folder browsing is index-served and flat across every setting. Full-text
/// search is the one thing that responds, and as a step rather than a curve: it
/// stays slow until the search index fits, then roughly halves. At 500,000 files
/// that step fell between 160 and 192.
///
/// So the default is small. A larger one bought nothing measurable below the
/// step — at 500,000 files, 128 cost 170 MB more than 8 and left search exactly
/// as slow — and a server that wants the faster search has to be raised past the
/// step, not merely raised.
pub(super) fn default_cache_mb() -> usize {
    8
}

pub(super) fn default_true() -> bool {
    true
}

/// High enough not to refuse anything a household actually does.
///
/// This began as a tuning figure — two, on the reasoning that a small box should
/// not run four decoders while serving the library. What that missed is that a
/// renderer does not open one connection per film. A television opens three
/// within a second of pressing play: one to play on, one to read the end of the
/// file, and one to play on again. Against a ceiling of two, the third is
/// refused, and what the viewer sees is a film that will not start.
///
/// It also over-charged for the work. The picture is passed through and so is
/// Dolby, so most sessions are a remux costing almost nothing; only a DTS
/// soundtrack is really decoded, at about a hundredth of a core per track. A low
/// ceiling was mostly refusing work that was nearly free.
///
/// So this is no longer a tuning knob but a guard against something having gone
/// wrong — a renderer looping on a failure, or a crawler. Anyone with a genuine
/// reason to cap the CPU can still set it, and zero is rejected outright by
/// [`crate::config::validation`] because it would refuse every transcode.
pub(super) fn default_transcode_max_concurrent() -> usize {
    100
}

pub(super) fn default_web_ui_port() -> u16 {
    8090
}

/// The providers that need no account. Everything else stays off until the
/// operator supplies a credential, so the default configuration cannot produce a
/// run that fails half its lookups on 401.
pub(super) fn default_mediainfo_providers() -> Vec<String> {
    crate::mediainfo::DEFAULT_PROVIDER_IDS
        .iter()
        .map(|id| (*id).to_string())
        .collect()
}

pub(super) fn default_min_confidence() -> u8 {
    60
}

pub(super) fn default_mediainfo_timeout_seconds() -> u64 {
    15
}

/// Settings the host supplied on the command line, which win over the file for the
/// lifetime of the run.
///
/// These are re-applied after every load rather than baked into the file: the file
/// stays the durable configuration and remains editable, and `--port` stops meaning
/// "silently freeze everything else too".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigOverrides {
    pub port: Option<u16>,
    pub server_name: Option<String>,
    pub media_dirs: Vec<std::path::PathBuf>,
}

impl ConfigOverrides {
    pub fn is_empty(&self) -> bool {
        self.port.is_none() && self.server_name.is_none() && self.media_dirs.is_empty()
    }

    /// Apply whatever was set onto an already-loaded configuration.
    pub fn apply(&self, config: &mut AppConfig) {
        if let Some(port) = self.port {
            config.server.port = port;
        }
        if let Some(name) = &self.server_name {
            config.server.name = name.clone();
        }
        if !self.media_dirs.is_empty() {
            config.media.directories = self
                .media_dirs
                .iter()
                .map(|path| {
                    if !path.is_dir() {
                        tracing::warn!("Media directory is not available: {}", path.display());
                    }
                    MonitoredDirectoryConfig {
                        path: path.to_string_lossy().into_owned(),
                        recursive: true,
                        case_sensitive: None,
                        extensions: None,
                        exclude_patterns: None,
                        validation_mode: ValidationMode::Warn,
                    }
                })
                .collect();
        }
        if let Ok(v) = std::env::var("VUIO_TRANSCODE")
            .or_else(|_| std::env::var("VUIO_TRANSCODE_MODE"))
            .or_else(|_| std::env::var("VUIO_TRANSCODE_PREFER"))
        {
            if let Some(mode) = TranscodeMode::parse(&v) {
                config.transcode.mode = mode;
                if mode == TranscodeMode::Disabled {
                    config.transcode.enabled = false;
                }
            }
        }
        if let Ok(v) = std::env::var("VUIO_TRANSCODE_AUDIO_FORMAT") {
            if let Some(fmt) = TranscodeAudioFormat::parse(&v) {
                config.transcode.audio_format = fmt;
            }
        }
    }

    /// The settings this forces, as dotted config keys and the value in force, so a
    /// settings screen can say why an edit will not take hold until the next start.
    pub fn in_force(&self) -> Vec<(&'static str, String)> {
        let mut forced = Vec::new();
        if let Some(port) = self.port {
            forced.push(("server.port", port.to_string()));
        }
        if let Some(name) = &self.server_name {
            forced.push(("server.name", name.clone()));
        }
        if !self.media_dirs.is_empty() {
            forced.push((
                "media.directories",
                self.media_dirs
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
        forced
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub network: NetworkConfig,
    pub media: MediaConfig,
    pub database: DatabaseConfig,
    #[serde(default)]
    pub management: ManagementConfig,
    #[serde(default)]
    pub mediainfo: MediaInfoConfig,
    #[serde(default)]
    pub web_ui: WebUiConfig,
    #[serde(default)]
    pub mcp: McpConfig,
    #[serde(default)]
    pub transcode: TranscodeConfig,
}

/// The Model Context Protocol server, which lets an AI agent browse, search and
/// cast the library.
///
/// Defaulted as a whole, like `[management]` and `[web_ui]`: a config file
/// written before this existed has no `[mcp]` table and must keep loading, with
/// the behaviour it had then.
///
/// The tools are not all read-only — playlists can be deleted and casting drives
/// real devices on the network — so `read_only` exists to hand an agent the
/// browsing half without the rest, and `require_auth` exists to demand a token
/// for it even on a server that leaves the dashboard open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Hide every mutating and casting tool. They vanish from `tools/list` and
    /// are refused by `tools/call`, so an agent cannot reach them by guessing a
    /// name it saw elsewhere.
    #[serde(default = "default_false")]
    pub read_only: bool,
    /// Require `Authorization: Bearer <admin token>` on the MCP endpoint even
    /// when `[management].enabled` is false.
    #[serde(default = "default_false")]
    pub require_auth: bool,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            read_only: false,
            require_auth: false,
        }
    }
}

/// Decoding AC-3, E-AC-3 and DTS for renderers that cannot play them.
///
/// Defaulted as a whole, like `[mcp]` and `[web_ui]`: a config file written
/// before this existed has no `[transcode]` table and must keep loading.
///
/// Parsed in every build, including one compiled without any decoder — the same
/// rule `[mediainfo]` follows. A server that cannot decode still reads the
/// section, still reports it to the dashboard, and simply never advertises a
/// transcoded resource; an operator moving a config file between builds should
/// not have it rejected by the leaner one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscodeConfig {
    /// Offer a decoded resource beside the original for AC-3/E-AC-3/DTS items.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Operating mode: enabled (default/auto), forced (transcode always listed first / primary), or disabled.
    #[serde(default, alias = "prefer")]
    pub mode: TranscodeMode,
    /// What the decoded resource is delivered as.
    #[serde(default)]
    pub audio_format: TranscodeAudioFormat,
    /// Ceiling on simultaneous transcode sessions.
    ///
    /// A guard against a renderer looping on a failure rather than a tuning
    /// figure — see [`default_transcode_max_concurrent`] for why it is set where
    /// it is, and what a television does that a low ceiling breaks.
    #[serde(default = "default_transcode_max_concurrent")]
    pub max_concurrent: usize,
}

impl Default for TranscodeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: TranscodeMode::default(),
            audio_format: TranscodeAudioFormat::default(),
            max_concurrent: default_transcode_max_concurrent(),
        }
    }
}

/// What VuIO re-encodes to, wherever it has to re-encode.
///
/// One setting for two resources, because it is one decision: a film whose
/// soundtrack the renderer cannot decode, and a standalone audio file in the
/// same position, both want the same answer to "then what should it get
/// instead".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscodeAudioFormat {
    /// AC-3 (Dolby Digital).
    ///
    /// The default, and the only one of the three a television is likely to
    /// have been built to decode — which is the whole situation this feature
    /// exists for. It is also the only one that keeps a film's surround
    /// channels: a DTS 5.1 soundtrack becomes AC-3 5.1 at 640 kbps rather than
    /// being folded down to stereo, and a 2.0 soundtrack becomes AC-3 2.0 at
    /// 192. Standalone audio files are still delivered as stereo — see
    /// [`crate::media::transcode::plan`] for why a renderer that needed the
    /// decode is not one with a surround set behind it.
    #[default]
    Ac3,
    /// AAC-LC in ADTS framing.
    ///
    /// What this used to do, kept for a renderer that turns out to prefer it.
    /// Roughly a third of AC-3's bitrate, folded down to stereo in every case,
    /// and non-seekable — the encoder's output size is not known ahead of time,
    /// so the resource is streamed without a `Content-Length`.
    Aac,
    /// Linear PCM in a WAV container.
    ///
    /// Lossless, and the only one that is not a re-encode at all: a byte offset
    /// divides straight back into a sample, so the response carries an exact
    /// `Content-Length` and real byte-range seeking. It costs about 1.5 Mbps,
    /// which is nothing on a wired or 5 GHz LAN and noticeable over 2.4 GHz,
    /// and it applies only to standalone audio — a film's soundtrack has to
    /// share a transport stream with its picture, and PCM will not fit.
    Lpcm,
}

impl TranscodeAudioFormat {
    /// Parse an environment-variable or TOML value, case- and space-insensitively.
    ///
    /// `None` for anything unrecognised, so the caller decides between falling
    /// back and refusing — Docker falls back, a config file refuses.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ac3" | "ac-3" | "dolby" | "dd" => Some(Self::Ac3),
            "aac" => Some(Self::Aac),
            "lpcm" | "pcm" | "wav" => Some(Self::Lpcm),
            _ => None,
        }
    }

    /// The value as it is written in a config file.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ac3 => "ac3",
            Self::Aac => "aac",
            Self::Lpcm => "lpcm",
        }
    }

    /// What a film's soundtrack becomes when it has to be re-encoded.
    ///
    /// PCM is not among the answers: a transport stream carries the soundtrack
    /// beside the picture, and LPCM at 1.5 Mbps a channel does not belong
    /// there. An operator who asked for `lpcm` is answering a question about
    /// standalone audio files, so a film falls back to the default.
    pub fn soundtrack(self) -> Self {
        match self {
            Self::Lpcm => Self::Ac3,
            other => other,
        }
    }
}

/// Operating mode for transcode advertisement and delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscodeMode {
    /// Transcoding is enabled and offered alongside the original format.
    #[default]
    #[serde(alias = "original", alias = "auto", alias = "true")]
    Enabled,
    /// Transcoding is forced: transcoded streams are listed first so any TV is forced to play the transcoded version.
    #[serde(alias = "transcoded", alias = "force", alias = "always")]
    Forced,
    /// Transcoding is disabled.
    #[serde(alias = "disable", alias = "off", alias = "false")]
    Disabled,
}

impl TranscodeMode {
    /// Parse an environment-variable or TOML value, case- and space-insensitively.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "enabled" | "enable" | "auto" | "true" | "original" => Some(Self::Enabled),
            "forced" | "force" | "always" | "transcoded" => Some(Self::Forced),
            "disabled" | "disable" | "off" | "false" => Some(Self::Disabled),
            _ => None,
        }
    }

    /// The value as it is written in a config file.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Forced => "forced",
            Self::Disabled => "disabled",
        }
    }
}

/// The second HTTP listener, carrying the Svelte browser interface.
///
/// Defaulted as a whole, like `[management]` and `[mediainfo]`: a config file
/// written before this existed has no `[web_ui]` table and must keep loading.
///
/// It is a second front end, not a second server. The listener serves the same
/// router over the same state as the main port, so the interface reaches the
/// database through the same in-process handlers — there is no proxy between
/// the two ports and nothing is duplicated but the socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebUiConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Deliberately not `server.port`: the two listeners would fight over the
    /// address, and the validator rejects that rather than letting one of them
    /// lose the race at startup.
    #[serde(default = "default_web_ui_port")]
    pub port: u16,
}

impl Default for WebUiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: default_web_ui_port(),
        }
    }
}

/// Fetching titles, synopses and artwork from public metadata APIs.
///
/// Defaulted as a whole, like `[management]`: a config file written before this
/// existed has no `[mediainfo]` table and must keep loading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaInfoConfig {
    /// Whether the feature may run at all. Off until asked for — this is the only
    /// part of VuIO that talks to anything outside the local network.
    #[serde(default = "default_false")]
    pub enabled: bool,
    /// Provider ids to consult, in preference order. Empty means the key-free set.
    #[serde(default = "default_mediainfo_providers")]
    pub providers: Vec<String>,
    #[serde(default = "default_true")]
    pub artwork_enabled: bool,
    /// Where downloaded posters are cached. Filled in from the database directory
    /// by `apply_platform_defaults` when absent.
    pub artwork_path: Option<String>,
    /// Below this score a match is stored but flagged rather than trusted.
    #[serde(default = "default_min_confidence")]
    pub min_confidence: u8,
    /// Whether a fetched title outranks the one read from local tags.
    #[serde(default = "default_true")]
    pub prefer_online_titles: bool,
    #[serde(default = "default_mediainfo_timeout_seconds")]
    pub request_timeout_seconds: u64,
}

impl Default for MediaInfoConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            providers: default_mediainfo_providers(),
            artwork_enabled: true,
            artwork_path: None,
            min_confidence: default_min_confidence(),
            prefer_online_titles: true,
            request_timeout_seconds: default_mediainfo_timeout_seconds(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManagementConfig {
    #[serde(default = "default_false")]
    pub enabled: bool,
    pub token_file: Option<String>,
    #[serde(default = "default_session_ttl_hours")]
    pub session_ttl_hours: u64,
    #[serde(default)]
    pub allowed_networks: Vec<String>,
}

impl Default for ManagementConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            token_file: None,
            session_ttl_hours: default_session_ttl_hours(),
            allowed_networks: Vec::new(),
        }
    }
}

fn default_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub port: u16,
    pub interface: String,
    pub name: String,
    #[serde(default = "default_uuid")]
    pub uuid: String,
    pub ip: Option<String>,
    /// What a DLNA client sees when it opens the server (ObjectID `0`).
    #[serde(default)]
    pub root_container: RootContainer,
}

/// The layout of the ContentDirectory root, the first screen a client shows.
///
/// Defaulted, so a config file written before this existed keeps the layout it
/// had then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RootContainer {
    /// Video, Music, Pictures and Radio, each filtered to its own kind of media.
    #[default]
    Standard,
    /// The configured libraries themselves, unfiltered: one folder per library,
    /// or with a single library its contents. MiniDLNA's `root_container=B`.
    ///
    /// Radio stations are not files in a folder, so nothing in this layout
    /// reaches them.
    Folders,
}

impl RootContainer {
    /// Parse an environment-variable value, case- and space-insensitively.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "standard" => Some(Self::Standard),
            "folders" => Some(Self::Folders),
            _ => None,
        }
    }

    /// The value as it is written in a config file.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Folders => "folders",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkConfig {
    pub interface_selection: NetworkInterfaceConfig,
    pub multicast_ttl: u8,
    pub announce_interval_seconds: u64,
    #[serde(default)]
    pub upnp_callback_allowed_networks: Vec<String>,
    /// Advertise the server over mDNS/DNS-SD in addition to SSDP.
    #[serde(default = "default_mdns_enabled")]
    pub mdns_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum NetworkInterfaceConfig {
    Auto,
    #[serde(rename = "All")]
    All,
    #[serde(untagged)]
    Specific(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaConfig {
    pub directories: Vec<MonitoredDirectoryConfig>,
    pub scan_on_startup: bool,
    pub watch_for_changes: bool,
    #[serde(default = "default_cleanup_deleted_files")]
    pub cleanup_deleted_files: bool,
    #[serde(default = "default_autoplay_enabled")]
    pub autoplay_enabled: bool,
    #[serde(default = "default_scan_playlists")]
    pub scan_playlists: bool,
    /// How long a library root that has gone offline keeps the rows it held. `0`
    /// keeps them indefinitely, as `0` disables the full rescan below; it used to
    /// mean the opposite, dropping a library the moment one `read_dir` failed.
    ///
    /// Nothing is dropped while `cleanup_deleted_files` is off, whatever this says.
    #[serde(default = "default_unavailable_root_grace_hours")]
    pub unavailable_root_grace_hours: u64,
    /// Hours between full sweeps of every root. `0` disables them, leaving
    /// discovery entirely to the watcher.
    #[serde(default = "default_full_rescan_interval_hours")]
    pub full_rescan_interval_hours: u64,
    pub supported_extensions: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum ValidationMode {
    Strict,
    #[default]
    Warn,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitoredDirectoryConfig {
    pub path: String,
    pub recursive: bool,
    #[serde(default)]
    pub case_sensitive: Option<bool>,
    pub extensions: Option<Vec<String>>,
    pub exclude_patterns: Option<Vec<String>>,
    #[serde(default)]
    pub validation_mode: ValidationMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatabaseConfig {
    pub path: Option<String>,
    pub vacuum_on_startup: bool,
    pub backup_enabled: bool,
    /// Page-cache budget in MiB.
    #[serde(default = "default_cache_mb")]
    pub cache_mb: usize,
}
