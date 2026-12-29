use super::*;

/// Read a boolean environment variable, or `None` when it is unset.
///
/// Deliberately not `== "true"`: an operator turning something off writes 0, no
/// or off at least as often as false, and silently keeping it on is the worst
/// way to answer that.
fn env_flag(name: &str) -> Option<bool> {
    std::env::var(name).ok().map(|value| {
        !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        )
    })
}

/// Docker's default global media-extension list.
///
/// Kept in one function so an unset `VUIO_SUPPORTED_EXTENSIONS` remains exactly
/// backward-compatible while a set variable can replace the whole list.
fn default_docker_supported_extensions() -> Vec<String> {
    [
        "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "3gp", "ts", "mp3",
        "flac", "wav", "aac", "ogg", "wma", "ac3", "eac3", "ec3", "dts", "jpg", "jpeg",
        "png", "gif", "bmp", "webp", "heif", "heic", "avif",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Parse the comma-separated extension syntax used by the Docker environment.
///
/// The scanner already treats extensions case-insensitively and accepts either
/// `mkv` or `.mkv` in TOML. Normalising here makes the generated container
/// configuration unambiguous and prevents spelling variants becoming duplicate
/// entries.
fn parse_supported_extensions(value: &str) -> Vec<String> {
    let mut extensions = Vec::new();
    for value in value.split(',') {
        let extension = value
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if !extension.is_empty() && !extensions.contains(&extension) {
            extensions.push(extension);
        }
    }
    extensions
}

fn supported_extensions(value: Option<&str>) -> Vec<String> {
    value
        .map(parse_supported_extensions)
        .unwrap_or_else(default_docker_supported_extensions)
}

/// The address the HTTP server binds, under either name it is set by.
///
/// `VUIO_INTERFACE` wins when both are present: it is the one an operator sets
/// by hand, while `VUIO_BIND_INTERFACE` carries a default baked into the image.
fn bind_interface(interface: Option<&str>, bind_interface: Option<&str>) -> String {
    non_empty(interface)
        .or_else(|| non_empty(bind_interface))
        .unwrap_or("0.0.0.0")
        .to_owned()
}

fn bind_interface_from_env() -> String {
    let interface = std::env::var("VUIO_INTERFACE").ok();
    let bind = std::env::var("VUIO_BIND_INTERFACE").ok();
    bind_interface(interface.as_deref(), bind.as_deref())
}

/// Which interfaces SSDP announces on, from `VUIO_SSDP_INTERFACE`.
///
/// Spelled as in the config file: `Auto`, `All`, or an interface name. The
/// chart and the image both set it and the runtime used to hardcode `Auto`
/// regardless.
fn ssdp_interface(value: Option<&str>) -> NetworkInterfaceConfig {
    match non_empty(value) {
        None => NetworkInterfaceConfig::Auto,
        Some(value) if value.eq_ignore_ascii_case("auto") => NetworkInterfaceConfig::Auto,
        Some(value) if value.eq_ignore_ascii_case("all") => NetworkInterfaceConfig::All,
        Some(value) => NetworkInterfaceConfig::Specific(value.to_owned()),
    }
}

fn ssdp_interface_from_env() -> NetworkInterfaceConfig {
    let value = std::env::var("VUIO_SSDP_INTERFACE").ok();
    ssdp_interface(value.as_deref())
}

/// A variable that is set to something. A container that exports a variable it
/// has no value for exports it empty, which is not a setting.
fn non_empty(value: Option<&str>) -> Option<&str> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn supported_extensions_from_env() -> Vec<String> {
    let value = std::env::var("VUIO_SUPPORTED_EXTENSIONS").ok();
    supported_extensions(value.as_deref())
}

impl AppConfig {
    /// Parse and validate a complete VuIO TOML document without writing it.
    pub fn from_toml_str(content: &str) -> Result<Self> {
        let config: Self = toml::from_str(content).context("Failed to parse configuration TOML")?;
        ConfigValidator::validate_flexible(&config)?;
        Ok(config)
    }

    /// Check if running in Docker container
    pub fn is_running_in_docker() -> bool {
        // Check for Docker-specific environment variables
        std::env::var("DOCKER_CONTAINER").is_ok()
            || std::env::var("CONTAINER").is_ok()
            || std::path::Path::new("/.dockerenv").exists()
            || std::fs::read_to_string("/proc/1/cgroup")
                .map(|content| content.contains("docker") || content.contains("containerd"))
                .unwrap_or(false)
    }

    /// Create configuration from environment variables (Docker mode)
    pub fn from_env() -> Result<Self> {
        let server = ServerConfig {
            port: std::env::var("VUIO_PORT")
                .unwrap_or_else(|_| "8080".to_string())
                .parse()
                .context("Invalid VUIO_PORT")?,
            // Both spellings, because both are deployed: the Dockerfile and the
            // Helm chart set VUIO_BIND_INTERFACE, docker-compose.yml sets
            // VUIO_INTERFACE, and only the latter used to be read — so an
            // operator restricting the chart to loopback got 0.0.0.0 anyway,
            // which with the chart's default hostNetwork exposed administration
            // on every interface of the host.
            interface: bind_interface_from_env(),
            name: std::env::var("VUIO_SERVER_NAME")
                .unwrap_or_else(|_| "VuIO DLNA Server".to_string()),
            uuid: std::env::var("VUIO_UUID").unwrap_or_else(|_| Uuid::new_v4().to_string()),
            ip: std::env::var("VUIO_IP").ok(),
            root_container: std::env::var("VUIO_ROOT_CONTAINER")
                .ok()
                .and_then(|value| {
                    let parsed = RootContainer::parse(&value);
                    if parsed.is_none() {
                        tracing::warn!(
                            "Ignoring VUIO_ROOT_CONTAINER={value:?}: expected standard or folders"
                        );
                    }
                    parsed
                })
                .unwrap_or_default(),
        };

        let network = NetworkConfig {
            interface_selection: ssdp_interface_from_env(),
            multicast_ttl: std::env::var("VUIO_MULTICAST_TTL")
                .unwrap_or_else(|_| "4".to_string())
                .parse()
                .context("Invalid VUIO_MULTICAST_TTL")?,
            announce_interval_seconds: std::env::var("VUIO_ANNOUNCE_INTERVAL")
                .unwrap_or_else(|_| "30".to_string())
                .parse()
                .context("Invalid VUIO_ANNOUNCE_INTERVAL")?,
            mdns_enabled: env_flag("VUIO_MDNS").unwrap_or(true),
            upnp_callback_allowed_networks: std::env::var("VUIO_UPNP_CALLBACK_ALLOWED_NETWORKS")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect(),
        };

        let media_dirs = std::env::var("VUIO_MEDIA_DIRS")
            .unwrap_or_else(|_| "/media".to_string())
            .split(',')
            .map(|path| MonitoredDirectoryConfig {
                path: path.trim().to_string(),
                recursive: true,
                case_sensitive: None,
                extensions: None,
                exclude_patterns: Some(vec![
                    ".*".to_string(),
                    "*.tmp".to_string(),
                    "*.part".to_string(),
                ]),
                validation_mode: ValidationMode::Warn,
            })
            .collect();

        let media = MediaConfig {
            directories: media_dirs,
            scan_on_startup: std::env::var("VUIO_SCAN_ON_STARTUP")
                .map(|v| v.to_lowercase() == "true")
                .unwrap_or(true),
            watch_for_changes: std::env::var("VUIO_WATCH_CHANGES")
                .map(|v| v.to_lowercase() == "true")
                .unwrap_or(true),
            cleanup_deleted_files: std::env::var("VUIO_CLEANUP_DELETED")
                .map(|v| v.to_lowercase() == "true")
                .unwrap_or(true),
            autoplay_enabled: std::env::var("VUIO_AUTOPLAY")
                .map(|v| v.to_lowercase() == "true")
                .unwrap_or(true),
            scan_playlists: std::env::var("VUIO_SCAN_PLAYLISTS")
                .map(|v| v.to_lowercase() == "true")
                .unwrap_or(true),
            unavailable_root_grace_hours: std::env::var("VUIO_UNAVAILABLE_ROOT_GRACE_HOURS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(default_unavailable_root_grace_hours),
            full_rescan_interval_hours: std::env::var("VUIO_FULL_RESCAN_INTERVAL_HOURS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(default_full_rescan_interval_hours),
            supported_extensions: supported_extensions_from_env(),
        };

        let database = DatabaseConfig {
            path: Some(
                std::env::var("VUIO_DB_PATH").unwrap_or_else(|_| "/data/vuio.db".to_string()),
            ),
            vacuum_on_startup: std::env::var("VUIO_DB_VACUUM")
                .map(|v| v.to_lowercase() == "true")
                .unwrap_or(false),
            backup_enabled: std::env::var("VUIO_DB_BACKUP")
                .map(|v| v.to_lowercase() == "true")
                .unwrap_or(false),
            cache_mb: std::env::var("VUIO_DB_CACHE_MB")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(default_cache_mb),
        };

        Ok(AppConfig {
            server,
            network,
            media,
            database,
            management: ManagementConfig {
                // Defaults off. It used to default on, which was harmless only
                // because nothing read it; now that it turns auth on, defaulting
                // on would lock every container out of its own dashboard.
                enabled: std::env::var("VUIO_MANAGEMENT_ENABLED")
                    .map(|value| value.eq_ignore_ascii_case("true"))
                    .unwrap_or(false),
                token_file: std::env::var("VUIO_ADMIN_TOKEN_FILE").ok(),
                session_ttl_hours: std::env::var("VUIO_ADMIN_SESSION_TTL_HOURS")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(default_session_ttl_hours),
                allowed_networks: std::env::var("VUIO_MANAGEMENT_ALLOWED_NETWORKS")
                    .unwrap_or_default()
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
            mediainfo: MediaInfoConfig {
                enabled: std::env::var("VUIO_MEDIAINFO_ENABLED")
                    .map(|value| value.eq_ignore_ascii_case("true"))
                    .unwrap_or(false),
                // An empty list would mean "consult nothing", which is not what an
                // unset variable asks for, so fall back to the key-free default.
                providers: std::env::var("VUIO_MEDIAINFO_PROVIDERS")
                    .ok()
                    .map(|value| {
                        value
                            .split(',')
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    })
                    .filter(|providers| !providers.is_empty())
                    .unwrap_or_else(default_mediainfo_providers),
                artwork_enabled: std::env::var("VUIO_MEDIAINFO_ARTWORK")
                    .map(|value| value.eq_ignore_ascii_case("true"))
                    .unwrap_or(true),
                artwork_path: std::env::var("VUIO_MEDIAINFO_ARTWORK_PATH").ok(),
                min_confidence: std::env::var("VUIO_MEDIAINFO_MIN_CONFIDENCE")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(default_min_confidence),
                prefer_online_titles: std::env::var("VUIO_MEDIAINFO_PREFER_ONLINE_TITLES")
                    .map(|value| value.eq_ignore_ascii_case("true"))
                    .unwrap_or(true),
                request_timeout_seconds: std::env::var("VUIO_MEDIAINFO_TIMEOUT_SECONDS")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(default_mediainfo_timeout_seconds),
            },
            web_ui: WebUiConfig {
                enabled: env_flag("VUIO_WEB_UI").unwrap_or(true),
                port: std::env::var("VUIO_WEB_PORT")
                    .ok()
                    .map(|value| value.parse().context("Invalid VUIO_WEB_PORT"))
                    .transpose()?
                    .unwrap_or_else(default_web_ui_port),
            },
            mcp: McpConfig {
                enabled: env_flag("VUIO_MCP_ENABLED").unwrap_or(true),
                read_only: env_flag("VUIO_MCP_READ_ONLY").unwrap_or(false),
                require_auth: env_flag("VUIO_MCP_REQUIRE_AUTH").unwrap_or(false),
            },
            transcode: TranscodeConfig {
                enabled: env_flag("VUIO_TRANSCODE_ENABLED").unwrap_or_else(|| {
                    if let Ok(v) = std::env::var("VUIO_TRANSCODE") {
                        !matches!(
                            v.trim().to_ascii_lowercase().as_str(),
                            "disabled" | "disable" | "off" | "false"
                        )
                    } else {
                        true
                    }
                }),
                mode: std::env::var("VUIO_TRANSCODE")
                    .or_else(|_| std::env::var("VUIO_TRANSCODE_MODE"))
                    .or_else(|_| std::env::var("VUIO_TRANSCODE_PREFER"))
                    .ok()
                    .and_then(|v| TranscodeMode::parse(&v))
                    .unwrap_or_default(),
                audio_format: std::env::var("VUIO_TRANSCODE_AUDIO_FORMAT")
                    .ok()
                    .and_then(|v| TranscodeAudioFormat::parse(&v))
                    .unwrap_or_default(),
                max_concurrent: std::env::var("VUIO_TRANSCODE_MAX_CONCURRENT")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(default_transcode_max_concurrent),
            },
        })
    }

    /// Get the primary media directory (for compatibility)
    pub fn get_primary_media_dir(&self) -> PathBuf {
        if let Some(first_dir) = self.media.directories.first() {
            PathBuf::from(&first_dir.path)
        } else {
            let platform_config = PlatformConfig::for_current_platform();
            platform_config.default_media_dir
        }
    }
    /// Load configuration from file or create with defaults
    pub fn load_or_create<P: AsRef<Path>>(config_path: P) -> Result<Self> {
        let config_path = config_path.as_ref();

        if config_path.exists() {
            let mut config = Self::load_from_file(config_path)?;

            // Ensure the loaded configuration uses platform-appropriate defaults for missing values
            config.apply_platform_defaults()?;

            Ok(config)
        } else {
            // Ensure platform directories exist before creating configuration
            AppConfig::ensure_platform_directories_exist()?;

            let default_config = Self::default_for_platform();
            default_config.save_to_file(config_path).with_context(|| {
                format!(
                    "Failed to create default configuration file at: {}",
                    config_path.display()
                )
            })?;

            tracing::info!(
                "Created default configuration file at: {}",
                config_path.display()
            );
            Ok(default_config)
        }
    }

    /// Load configuration from a TOML file
    pub fn load_from_file<P: AsRef<Path>>(config_path: P) -> Result<Self> {
        let content = std::fs::read_to_string(config_path.as_ref()).with_context(|| {
            format!(
                "Failed to read config file: {}",
                config_path.as_ref().display()
            )
        })?;

        let config: AppConfig = toml::from_str(&content).with_context(|| {
            format!(
                "Failed to parse config file: {}",
                config_path.as_ref().display()
            )
        })?;

        // Validate the loaded configuration with flexible directory validation
        ConfigValidator::validate_flexible(&config)?;

        Ok(config)
    }

    /// Save configuration to a TOML file with platform-specific comments
    pub fn save_to_file<P: AsRef<Path>>(&self, config_path: P) -> Result<()> {
        let config_path = config_path.as_ref();

        // Create parent directories if they don't exist
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create config directory: {}", parent.display())
            })?;
        }

        // Generate TOML content with platform-specific template using robust generator
        let mut generator =
            ConfigGenerator::new().context("Failed to create configuration generator")?;
        let content = generator
            .generate_config(self)
            .context("Failed to generate configuration TOML")?;

        std::fs::write(config_path, content)
            .with_context(|| format!("Failed to write config file: {}", config_path.display()))?;

        Ok(())
    }

    /// Create default configuration for the current platform
    pub fn default_for_platform() -> Self {
        let platform_config = PlatformConfig::for_current_platform();

        // Get all potential media directories for the platform
        let media_directories = platform_config.get_default_media_directories();
        let monitored_dirs = if media_directories.is_empty() {
            // Fallback to current directory if no platform directories found
            vec![MonitoredDirectoryConfig {
                path: std::env::current_dir()
                    .unwrap_or_else(|_| platform_config.default_media_dir.clone())
                    .to_string_lossy()
                    .to_string(),
                recursive: true,
                case_sensitive: None,
                extensions: None,
                exclude_patterns: Some(platform_config.get_default_exclude_patterns()),
                validation_mode: ValidationMode::Warn,
            }]
        } else {
            // Use the primary media directory (first one) as default
            vec![MonitoredDirectoryConfig {
                path: media_directories[0].to_string_lossy().to_string(),
                recursive: true,
                case_sensitive: None,
                extensions: None, // Use global supported_extensions
                exclude_patterns: Some(platform_config.get_default_exclude_patterns()),
                validation_mode: ValidationMode::Warn,
            }]
        };

        Self {
            transcode: TranscodeConfig::default(),
            server: ServerConfig {
                port: platform_config
                    .preferred_ports
                    .first()
                    .copied()
                    .unwrap_or(8080),
                interface: Self::get_platform_default_interface(&platform_config),
                name: Self::get_platform_server_name(&platform_config),
                uuid: Uuid::new_v4().to_string(),
                ip: None,
                root_container: RootContainer::default(),
            },
            network: NetworkConfig {
                interface_selection: NetworkInterfaceConfig::Auto,
                multicast_ttl: Self::get_platform_default_multicast_ttl(&platform_config),
                announce_interval_seconds: Self::get_platform_default_announce_interval(
                    &platform_config,
                ),
                mdns_enabled: true,
                upnp_callback_allowed_networks: Vec::new(),
            },
            media: MediaConfig {
                directories: monitored_dirs,
                scan_on_startup: true,
                watch_for_changes: true,
                cleanup_deleted_files: true,
                autoplay_enabled: true,
                scan_playlists: true,
                unavailable_root_grace_hours: default_unavailable_root_grace_hours(),
                full_rescan_interval_hours: default_full_rescan_interval_hours(),
                supported_extensions: platform_config.get_default_media_extensions(),
            },
            database: DatabaseConfig {
                path: Some(
                    platform_config
                        .get_database_path()
                        .to_string_lossy()
                        .to_string(),
                ),
                vacuum_on_startup: false,
                backup_enabled: false,
                cache_mb: default_cache_mb(),
            },
            management: ManagementConfig::default(),
            mediainfo: MediaInfoConfig::default(),
            web_ui: WebUiConfig::default(),
            mcp: McpConfig::default(),
        }
    }

    /// Get platform-appropriate server name
    pub(super) fn get_platform_server_name(platform_config: &PlatformConfig) -> String {
        let hostname = hostname::get()
            .ok()
            .and_then(|h| h.into_string().ok())
            .unwrap_or_else(|| "Unknown".to_string());

        match platform_config.os_type {
            crate::platform::OsType::Windows => format!("VuIO Server ({})", hostname),
            crate::platform::OsType::MacOS => format!("VuIO Server on {}", hostname),
            crate::platform::OsType::Linux => format!("VuIO Server - {}", hostname),
            crate::platform::OsType::Bsd => format!("VuIO Server - {}", hostname),
        }
    }

    /// Get platform-appropriate default interface
    pub(super) fn get_platform_default_interface(_platform_config: &PlatformConfig) -> String {
        "0.0.0.0".to_string()
    }

    /// Get platform-appropriate default multicast TTL
    pub(super) fn get_platform_default_multicast_ttl(_platform_config: &PlatformConfig) -> u8 {
        4
    }

    /// Get platform-appropriate default announce interval
    pub(super) fn get_platform_default_announce_interval(_platform_config: &PlatformConfig) -> u64 {
        30
    }

    /// Get the database file path, using platform default if not specified
    pub fn get_database_path(&self) -> PathBuf {
        match &self.database.path {
            Some(path) => PathBuf::from(path),
            None => {
                let platform_config = PlatformConfig::for_current_platform();
                platform_config.get_database_path()
            }
        }
    }

    /// Get all monitored directories as PathBuf objects
    pub fn get_monitored_directories(&self) -> Vec<PathBuf> {
        self.media
            .directories
            .iter()
            .map(|dir| PathBuf::from(&dir.path))
            .collect()
    }

    /// Get supported file extensions for a specific directory, or global defaults
    pub fn get_extensions_for_directory(&self, dir_path: &Path) -> Vec<String> {
        // Find the directory configuration
        for dir_config in &self.media.directories {
            if Path::new(&dir_config.path) == dir_path {
                if let Some(extensions) = &dir_config.extensions {
                    return extensions.clone();
                }
                break;
            }
        }

        // Fall back to global supported extensions
        self.media.supported_extensions.clone()
    }

    /// Get exclude patterns for a specific directory
    pub fn get_exclude_patterns_for_directory(&self, dir_path: &Path) -> Vec<String> {
        for dir_config in &self.media.directories {
            if Path::new(&dir_config.path) == dir_path {
                return dir_config.exclude_patterns.clone().unwrap_or_default();
            }
        }

        Vec::new()
    }

    /// Check if a file should be excluded based on patterns
    pub fn should_exclude_file(&self, file_path: &Path, dir_path: &Path) -> bool {
        let patterns = self.get_exclude_patterns_for_directory(dir_path);
        let file_name = file_path.file_name().and_then(|n| n.to_str()).unwrap_or("");

        for pattern in &patterns {
            if Self::matches_pattern(file_name, pattern) {
                return true;
            }
        }

        false
    }

    /// Simple pattern matching for exclude patterns
    fn matches_pattern(filename: &str, pattern: &str) -> bool {
        if let Some(ext) = pattern.strip_prefix("*.") {
            // Extension pattern like "*.tmp"
            filename.ends_with(&format!(".{}", ext))
        } else if pattern == ".*" {
            // Hidden file pattern - matches files starting with dot
            filename.starts_with('.')
        } else {
            // Exact match
            filename == pattern
        }
    }

    /// Get the platform configuration file path
    pub fn get_platform_config_file_path() -> PathBuf {
        let platform_config = PlatformConfig::for_current_platform();
        platform_config.get_config_file_path()
    }

    /// Create a configuration file with platform-specific template and examples
    pub fn create_platform_template<P: AsRef<Path>>(config_path: P) -> Result<()> {
        let config_path = config_path.as_ref();

        // Don't overwrite existing configuration
        if config_path.exists() {
            return Err(anyhow::anyhow!(
                "Configuration file already exists: {}",
                config_path.display()
            ));
        }

        // Ensure platform directories exist
        Self::ensure_platform_directories_exist()?;

        // Create default configuration with platform-specific settings
        let config = Self::default_for_platform();

        // Validate the configuration before saving
        config
            .validate_for_platform()
            .context("Generated platform configuration is invalid")?;

        // Save with platform-specific comments and examples
        config.save_to_file(config_path).with_context(|| {
            format!(
                "Failed to create configuration template at: {}",
                config_path.display()
            )
        })?;

        tracing::info!(
            "Created platform-specific configuration template at: {}",
            config_path.display()
        );

        Ok(())
    }

    /// Get all potential media directories for the current platform
    pub fn get_platform_media_directories() -> Vec<PathBuf> {
        let platform_config = PlatformConfig::for_current_platform();
        platform_config.get_default_media_directories()
    }
}

#[cfg(test)]
mod env_tests {
    use super::{bind_interface, parse_supported_extensions, ssdp_interface, supported_extensions};
    use crate::config::NetworkInterfaceConfig;

    #[test]
    fn docker_extensions_accept_the_same_human_friendly_forms_as_toml() {
        assert_eq!(
            parse_supported_extensions(" MP4, .Mkv,flac, FLAC, , .DTS "),
            ["mp4", "mkv", "flac", "dts"]
        );
    }

    #[test]
    fn an_unset_override_keeps_the_existing_docker_defaults() {
        let defaults = supported_extensions(None);
        assert!(defaults.contains(&"mp4".to_string()));
        assert!(defaults.contains(&"mkv".to_string()));
        assert!(defaults.contains(&"ac3".to_string()));
        assert!(defaults.contains(&"dts".to_string()));
        assert!(defaults.contains(&"ts".to_string()));
    }

    #[test]
    fn a_set_override_replaces_the_docker_defaults() {
        assert_eq!(
            supported_extensions(Some("mkv,flac")),
            ["mkv", "flac"]
        );
    }

    #[test]
    fn an_explicit_empty_list_can_disable_regular_media_scanning() {
        assert!(parse_supported_extensions(" , . , ").is_empty());
    }
    /// The Dockerfile and the Helm chart set `VUIO_BIND_INTERFACE`;
    /// docker-compose.yml sets `VUIO_INTERFACE`. Only the latter was read, so
    /// an operator who restricted the chart to loopback got 0.0.0.0 — and the
    /// chart defaults to host networking, which put administration on every
    /// interface of the host.
    #[test]
    fn either_spelling_restricts_the_bind_address() {
        assert_eq!(bind_interface(None, Some("127.0.0.1")), "127.0.0.1");
        assert_eq!(bind_interface(Some("127.0.0.1"), None), "127.0.0.1");
        // The hand-set one wins; the other carries a default baked into the image.
        assert_eq!(
            bind_interface(Some("192.168.1.5"), Some("0.0.0.0")),
            "192.168.1.5"
        );
        // A container exports a variable it has no value for as empty.
        assert_eq!(bind_interface(Some(""), Some("10.0.0.2")), "10.0.0.2");
        assert_eq!(bind_interface(None, None), "0.0.0.0");
    }

    /// `VUIO_SSDP_INTERFACE` was exported by the image and the chart and then
    /// discarded: the Docker path hardcoded `Auto`.
    #[test]
    fn the_ssdp_interface_selection_is_read() {
        assert_eq!(ssdp_interface(None), NetworkInterfaceConfig::Auto);
        assert_eq!(ssdp_interface(Some("")), NetworkInterfaceConfig::Auto);
        assert_eq!(ssdp_interface(Some("Auto")), NetworkInterfaceConfig::Auto);
        assert_eq!(ssdp_interface(Some("all")), NetworkInterfaceConfig::All);
        assert_eq!(
            ssdp_interface(Some("eth0")),
            NetworkInterfaceConfig::Specific("eth0".to_owned())
        );
    }
}
