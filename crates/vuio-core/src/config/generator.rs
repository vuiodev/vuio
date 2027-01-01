use super::{AppConfig, MonitoredDirectoryConfig, ValidationMode};
use crate::platform::config::PlatformConfig;
use anyhow::{Context, Result};
use toml_edit::{value, Array, DocumentMut, Item, Table};

/// Robust configuration generator that preserves comments and structure
pub struct ConfigGenerator {
    template_doc: DocumentMut,
}

impl ConfigGenerator {
    /// Create a new ConfigGenerator with the embedded template
    pub fn new() -> Result<Self> {
        let template_content = include_str!("template.toml");
        let template_doc = template_content
            .parse::<DocumentMut>()
            .context("Failed to parse configuration template")?;

        Ok(Self { template_doc })
    }

    /// Generate configuration TOML with preserved comments and structure
    pub fn generate_config(&mut self, config: &AppConfig) -> Result<String> {
        let platform_config = PlatformConfig::for_current_platform();

        // Update server section
        self.update_server_config(config)?;

        // Update network section
        self.update_network_config(config)?;

        // Update media section
        self.update_media_config(config)?;

        // Update database section
        self.update_database_config(config)?;

        self.update_management_config(config)?;

        self.update_mcp_config(config)?;

        self.update_mediainfo_config(config)?;

        self.update_transcode_config(config)?;

        // Replace platform-specific placeholders
        let mut content = self.template_doc.to_string();
        content = self.replace_platform_placeholders(content, &platform_config)?;

        Ok(content)
    }

    /// Update server configuration values while preserving structure
    fn update_server_config(&mut self, config: &AppConfig) -> Result<()> {
        let server_table = self.template_doc["server"]
            .as_table_mut()
            .context("Server section not found in template")?;

        server_table["port"] = value(config.server.port as i64);
        server_table["interface"] = value(&config.server.interface);
        server_table["name"] = value(&config.server.name);
        server_table["uuid"] = value(&config.server.uuid);
        // `as_str` is the spelling the parser accepts, so the two cannot drift.
        server_table["root_container"] = value(config.server.root_container.as_str());

        // An omitted key is the only faithful encoding of `None`: `ip = ""` reloads as
        // `Some("")`, so a load/save/load cycle would not reproduce the config it
        // started from — and the reload watcher decides whether anything changed by
        // comparing exactly that.
        if let Some(ip) = &config.server.ip {
            server_table["ip"] = value(ip);
        } else {
            server_table.remove("ip");
        }

        Ok(())
    }

    /// Update network configuration values while preserving structure
    fn update_network_config(&mut self, config: &AppConfig) -> Result<()> {
        let network_table = self.template_doc["network"]
            .as_table_mut()
            .context("Network section not found in template")?;

        // Handle interface_selection enum
        let interface_selection = match &config.network.interface_selection {
            super::NetworkInterfaceConfig::Auto => "Auto",
            super::NetworkInterfaceConfig::All => "All",
            super::NetworkInterfaceConfig::Specific(name) => name,
        };
        network_table["interface_selection"] = value(interface_selection);

        network_table["multicast_ttl"] = value(config.network.multicast_ttl as i64);
        network_table["announce_interval_seconds"] =
            value(config.network.announce_interval_seconds as i64);
        network_table["mdns_enabled"] = value(config.network.mdns_enabled);
        let mut callback_networks = Array::new();
        for network in &config.network.upnp_callback_allowed_networks {
            callback_networks.push(network);
        }
        network_table["upnp_callback_allowed_networks"] = value(callback_networks);

        Ok(())
    }

    /// Update media configuration values while preserving structure
    fn update_media_config(&mut self, config: &AppConfig) -> Result<()> {
        let media_table = self.template_doc["media"]
            .as_table_mut()
            .context("Media section not found in template")?;

        media_table["scan_on_startup"] = value(config.media.scan_on_startup);
        media_table["watch_for_changes"] = value(config.media.watch_for_changes);
        media_table["cleanup_deleted_files"] = value(config.media.cleanup_deleted_files);
        media_table["autoplay_enabled"] = value(config.media.autoplay_enabled);
        media_table["scan_playlists"] = value(config.media.scan_playlists);
        media_table["subtitles_enabled"] = value(config.media.subtitles_enabled);
        media_table["unavailable_root_grace_hours"] =
            value(config.media.unavailable_root_grace_hours as i64);
        media_table["full_rescan_interval_hours"] =
            value(config.media.full_rescan_interval_hours as i64);

        // Update supported extensions array
        let mut extensions_array = Array::new();
        for ext in &config.media.supported_extensions {
            extensions_array.push(ext);
        }
        media_table["supported_extensions"] = value(extensions_array);

        if let Some(media_table) = self.template_doc["media"].as_table_mut() {
            if config.media.directories.is_empty() {
                media_table["directories"] = value(Array::new());
            } else {
                media_table.remove("directories");
            }
        }

        // Add directories as array of tables - only use the provided directories, not platform defaults
        for (index, dir_config) in config.media.directories.iter().enumerate() {
            self.add_directory_config(dir_config, index)?;
        }

        Ok(())
    }

    /// Add a directory configuration to the media.directories array
    fn add_directory_config(
        &mut self,
        dir_config: &MonitoredDirectoryConfig,
        _index: usize,
    ) -> Result<()> {
        let mut dir_table = Table::new();

        // The original string: `toml_edit` escapes what it writes, so doubling
        // the backslashes here would double them again in the file and the
        // reload would come back with twice as many as the path really has —
        // compounding on every save.
        dir_table["path"] = value(&dir_config.path);
        dir_table["recursive"] = value(dir_config.recursive);

        // Only an explicit override is written. Omitting the key is meaningful: it
        // leaves the root to per-volume auto-detection at scan time.
        if let Some(case_sensitive) = dir_config.case_sensitive {
            dir_table["case_sensitive"] = value(case_sensitive);
        } else {
            dir_table.remove("case_sensitive");
        }

        // Handle optional extensions - only set if there are actual extensions
        if let Some(extensions) = &dir_config.extensions {
            let mut ext_array = Array::new();
            for ext in extensions {
                ext_array.push(ext);
            }
            dir_table["extensions"] = value(ext_array);
        } else {
            // Don't set extensions field if None - let it use global defaults
            dir_table.remove("extensions");
        }

        // Handle optional exclude patterns - only set if there are actual patterns
        if let Some(patterns) = &dir_config.exclude_patterns {
            let mut patterns_array = Array::new();
            for pattern in patterns {
                patterns_array.push(pattern);
            }
            dir_table["exclude_patterns"] = value(patterns_array);
        } else {
            // Don't set exclude_patterns field if None
            dir_table.remove("exclude_patterns");
        }

        // Handle validation mode
        let validation_mode = match dir_config.validation_mode {
            ValidationMode::Strict => "Strict",
            ValidationMode::Warn => "Warn",
            ValidationMode::Skip => "Skip",
        };
        dir_table["validation_mode"] = value(validation_mode);

        // Add to document as array of tables
        if !self.template_doc.contains_key("media") {
            self.template_doc["media"] = Item::Table(Table::new());
        }

        let media_table = self.template_doc["media"]
            .as_table_mut()
            .context("Failed to get media table")?;

        if !media_table.contains_key("directories") {
            media_table["directories"] = Item::ArrayOfTables(toml_edit::ArrayOfTables::new());
        }

        let directories_array = media_table["directories"]
            .as_array_of_tables_mut()
            .context("Failed to get directories array")?;

        directories_array.push(dir_table);

        Ok(())
    }

    /// Update database configuration values while preserving structure
    fn update_database_config(&mut self, config: &AppConfig) -> Result<()> {
        let database_table = self.template_doc["database"]
            .as_table_mut()
            .context("Database section not found in template")?;

        if let Some(path) = &config.database.path {
            // Unescaped: see `add_directory_config`.
            database_table["path"] = value(path);
        } else {
            // `path = ""` would not round-trip: it reloads as Some("") and validation
            // rejects an empty path. Omitting the key is what `None` actually means.
            database_table.remove("path");
        }

        database_table["vacuum_on_startup"] = value(config.database.vacuum_on_startup);
        database_table["backup_enabled"] = value(config.database.backup_enabled);
        database_table["cache_mb"] = value(config.database.cache_mb as i64);

        Ok(())
    }

    fn update_management_config(&mut self, config: &AppConfig) -> Result<()> {
        let table = self.template_doc["management"]
            .as_table_mut()
            .context("Management section not found in template")?;
        table["enabled"] = value(config.management.enabled);
        if let Some(token_file) = &config.management.token_file {
            table["token_file"] = value(token_file);
        } else {
            table.remove("token_file");
        }
        table["session_ttl_hours"] = value(config.management.session_ttl_hours as i64);
        let mut networks = Array::new();
        for network in &config.management.allowed_networks {
            networks.push(network);
        }
        table["allowed_networks"] = value(networks);
        Ok(())
    }

    fn update_mcp_config(&mut self, config: &AppConfig) -> Result<()> {
        let table = self.template_doc["mcp"]
            .as_table_mut()
            .context("MCP section not found in template")?;
        table["enabled"] = value(config.mcp.enabled);
        table["read_only"] = value(config.mcp.read_only);
        table["require_auth"] = value(config.mcp.require_auth);
        Ok(())
    }

    /// Write `[mediainfo]` in full.
    ///
    /// Every field, not just the ones the template happens to name: this
    /// generator is what `AppConfig::save_to_file` writes through, so a field it
    /// skips is a setting that silently reverts to its template default on the
    /// next load. Under Docker that meant `VUIO_MEDIAINFO_ENABLED=true` was
    /// constructed from the environment, serialised without it, and reloaded
    /// disabled.
    fn update_mediainfo_config(&mut self, config: &AppConfig) -> Result<()> {
        let table = self.template_doc["mediainfo"]
            .as_table_mut()
            .context("Mediainfo section not found in template")?;
        table["enabled"] = value(config.mediainfo.enabled);
        let mut providers = Array::new();
        for provider in &config.mediainfo.providers {
            providers.push(provider);
        }
        table["providers"] = value(providers);
        table["artwork_enabled"] = value(config.mediainfo.artwork_enabled);
        // Absent means "beside the database", which `apply_platform_defaults`
        // fills in. Writing "" instead would reload as Some("").
        if let Some(path) = &config.mediainfo.artwork_path {
            table["artwork_path"] = value(path);
        } else {
            table.remove("artwork_path");
        }
        table["min_confidence"] = value(i64::from(config.mediainfo.min_confidence));
        table["prefer_online_titles"] = value(config.mediainfo.prefer_online_titles);
        table["request_timeout_seconds"] =
            value(config.mediainfo.request_timeout_seconds as i64);
        Ok(())
    }

    /// Write `[transcode]` in full. See [`Self::update_mediainfo_config`] for
    /// why a skipped field is a setting that does not survive a save.
    fn update_transcode_config(&mut self, config: &AppConfig) -> Result<()> {
        let table = self.template_doc["transcode"]
            .as_table_mut()
            .context("Transcode section not found in template")?;
        table["enabled"] = value(config.transcode.enabled);
        // `as_str` is the spelling the parser accepts, so the two cannot drift.
        table["mode"] = value(config.transcode.mode.as_str());
        table["audio_format"] = value(config.transcode.audio_format.as_str());
        table["max_concurrent"] = value(config.transcode.max_concurrent as i64);
        Ok(())
    }

    /// Replace platform-specific placeholders in the generated content
    fn replace_platform_placeholders(
        &self,
        mut content: String,
        platform_config: &PlatformConfig,
    ) -> Result<String> {
        // Replace platform name
        let platform_name = match platform_config.os_type {
            crate::platform::OsType::Windows => "Windows",
            crate::platform::OsType::MacOS => "macOS",
            crate::platform::OsType::Linux => "Linux",
            crate::platform::OsType::Bsd => "BSD",
        };
        content = content.replace("PLACEHOLDER_PLATFORM", platform_name);

        // Replace preferred ports
        let preferred_ports = format!("{:?}", platform_config.preferred_ports);
        content = content.replace("PLACEHOLDER_PREFERRED_PORTS", &preferred_ports);

        // Replace default media directories
        let default_media_dirs: Vec<String> = platform_config
            .get_default_media_directories()
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let default_media_dirs_str = format!("{:?}", default_media_dirs);
        content = content.replace(
            "PLACEHOLDER_DEFAULT_MEDIA_DIRECTORIES",
            &default_media_dirs_str,
        );

        // Replace default exclude patterns
        let default_exclude_patterns =
            format!("{:?}", platform_config.get_default_exclude_patterns());
        content = content.replace(
            "PLACEHOLDER_DEFAULT_EXCLUDE_PATTERNS",
            &default_exclude_patterns,
        );

        // Replace default media path (first directory or fallback)
        let default_media_path = platform_config
            .get_default_media_directories()
            .first()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| {
                platform_config
                    .default_media_dir
                    .to_string_lossy()
                    .to_string()
            });
        // Escape backslashes for TOML compatibility
        let escaped_default_media_path = default_media_path.replace("\\", "\\\\");
        content = content.replace(
            "PLACEHOLDER_DEFAULT_MEDIA_PATH",
            &escaped_default_media_path,
        );

        // Replace database path
        let database_path_buf = platform_config.get_database_path();
        let database_path = database_path_buf.to_string_lossy();
        // Escape backslashes for TOML compatibility
        let escaped_database_path = database_path.replace("\\", "\\\\");
        content = content.replace("PLACEHOLDER_DEFAULT_DATABASE_PATH", &escaped_database_path);
        content = content.replace("PLACEHOLDER_DATABASE_PATH", &escaped_database_path);

        // Replace platform-specific notes
        let platform_notes = self.get_platform_notes(platform_config);
        content = content.replace("PLACEHOLDER_PLATFORM_NOTES", &platform_notes);

        Ok(content)
    }

    /// Generate platform-specific notes section
    fn get_platform_notes(&self, platform_config: &PlatformConfig) -> String {
        let mut notes = String::new();

        match platform_config.os_type {
            crate::platform::OsType::Windows => {
                notes.push_str("# - Ports below 1024 may require administrator privileges\n");
                notes.push_str("# - Windows Firewall may block network access\n");
                notes.push_str("# - UNC paths (\\\\\\\\server\\\\share) are supported\n");
                notes.push_str("# - Consider excluding 'Thumbs.db' and 'desktop.ini' files\n");
                notes.push_str(&format!(
                    "# - Configuration directory: {}\n",
                    platform_config
                        .config_dir
                        .display()
                        .to_string()
                        .replace("\\", "\\\\")
                ));
                notes.push_str(&format!(
                    "# - Database directory: {}\n",
                    platform_config
                        .database_dir
                        .display()
                        .to_string()
                        .replace("\\", "\\\\")
                ));
                notes.push_str(&format!(
                    "# - Log directory: {}\n",
                    platform_config
                        .log_dir
                        .display()
                        .to_string()
                        .replace("\\", "\\\\")
                ));
                notes.push_str("# - All directories are relative to executable location");
            }
            crate::platform::OsType::MacOS => {
                notes.push_str("# - System may prompt for network access permissions\n");
                notes.push_str("# - Ports below 1024 require administrator privileges\n");
                notes.push_str("# - Network mounted volumes are supported\n");
                notes.push_str("# - Consider excluding '.DS_Store' and '.AppleDouble' files\n");
                notes.push_str(&format!(
                    "# - Configuration directory: {}\n",
                    platform_config.config_dir.display()
                ));
                notes.push_str(&format!(
                    "# - Database directory: {}\n",
                    platform_config.database_dir.display()
                ));
                notes.push_str(&format!(
                    "# - Log directory: {}\n",
                    platform_config.log_dir.display()
                ));
                notes.push_str("# - All directories are relative to executable location");
            }
            crate::platform::OsType::Linux => {
                notes.push_str("# - Ports below 1024 require root privileges\n");
                notes.push_str("# - SELinux/AppArmor policies may affect file access\n");
                notes.push_str("# - Mounted filesystems under /media and /mnt are supported\n");
                notes.push_str("# - Consider excluding 'lost+found' and '.Trash-*' directories\n");
                notes.push_str(&format!(
                    "# - Configuration directory: {}\n",
                    platform_config.config_dir.display()
                ));
                notes.push_str(&format!(
                    "# - Database directory: {}\n",
                    platform_config.database_dir.display()
                ));
                notes.push_str(&format!(
                    "# - Log directory: {}\n",
                    platform_config.log_dir.display()
                ));
                notes.push_str("# - All directories are relative to executable location");
            }
            crate::platform::OsType::Bsd => {
                notes.push_str("# - Ports below 1024 require root privileges\n");
                notes.push_str("# - pf firewall rules may affect network access\n");
                notes.push_str("# - Mounted filesystems under /mnt are supported\n");
                notes.push_str("# - Consider excluding 'lost+found' directories\n");
                notes.push_str(&format!(
                    "# - Configuration directory: {}\n",
                    platform_config.config_dir.display()
                ));
                notes.push_str(&format!(
                    "# - Database directory: {}\n",
                    platform_config.database_dir.display()
                ));
                notes.push_str(&format!(
                    "# - Log directory: {}\n",
                    platform_config.log_dir.display()
                ));
                notes.push_str("# - All directories are relative to executable location");
            }
        }

        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::validation::ConfigValidator;
    use crate::config::{
        AppConfig, DatabaseConfig, ManagementConfig, McpConfig, MediaConfig, MediaInfoConfig,
        MonitoredDirectoryConfig, NetworkConfig, NetworkInterfaceConfig, RootContainer,
        ServerConfig, TranscodeConfig, ValidationMode,
    };
    use uuid::Uuid;

    #[test]
    fn test_config_generator_creates_valid_toml() {
        let mut generator = ConfigGenerator::new().expect("Failed to create generator");

        // Create a test configuration
        let config = AppConfig {
            server: ServerConfig {
                port: 9090,
                interface: "127.0.0.1".to_string(),
                name: "Test Server".to_string(),
                uuid: Uuid::new_v4().to_string(),
                ip: Some("192.168.1.100".to_string()),
                root_container: RootContainer::Folders,
            },
            network: NetworkConfig {
                interface_selection: NetworkInterfaceConfig::Specific("eth0".to_string()),
                multicast_ttl: 8,
                announce_interval_seconds: 60,
                mdns_enabled: true,
                upnp_callback_allowed_networks: vec!["192.168.1.0/24".to_string()],
            },
            media: MediaConfig {
                directories: vec![MonitoredDirectoryConfig {
                    path: "/test/media".to_string(),
                    recursive: true,
                    case_sensitive: None,
                    extensions: Some(vec!["mp4".to_string(), "mkv".to_string()]),
                    exclude_patterns: Some(vec!["*.tmp".to_string()]),
                    validation_mode: ValidationMode::Strict,
                }],
                scan_on_startup: false,
                watch_for_changes: false,
                cleanup_deleted_files: false,
                autoplay_enabled: false,
                scan_playlists: false,
                subtitles_enabled: false,
                unavailable_root_grace_hours: 168,
                full_rescan_interval_hours: 24,
                supported_extensions: vec!["mp4".to_string(), "avi".to_string()],
            },
            database: DatabaseConfig {
                path: Some("/test/vuio.db".to_string()),
                vacuum_on_startup: true,
                backup_enabled: false,
                cache_mb: 128,
            },
            management: ManagementConfig::default(),
            mediainfo: MediaInfoConfig::default(),

            mcp: McpConfig::default(),
            transcode: TranscodeConfig::default(),
        };

        // Generate TOML
        let toml_content = generator
            .generate_config(&config)
            .expect("Failed to generate config");

        // Verify the generated TOML contains expected values
        assert!(toml_content.contains("port = 9090"));
        assert!(toml_content.contains("interface = \"127.0.0.1\""));
        assert!(toml_content.contains("name = \"Test Server\""));
        assert!(toml_content.contains("ip = \"192.168.1.100\""));
        assert!(toml_content.contains("root_container = \"folders\""));
        assert!(toml_content.contains("interface_selection = \"eth0\""));
        assert!(toml_content.contains("multicast_ttl = 8"));
        assert!(toml_content.contains("announce_interval_seconds = 60"));
        assert!(toml_content.contains("upnp_callback_allowed_networks = [\"192.168.1.0/24\"]"));
        assert!(toml_content.contains("scan_on_startup = false"));
        assert!(toml_content.contains("watch_for_changes = false"));
        assert!(toml_content.contains("cleanup_deleted_files = false"));
        assert!(toml_content.contains("autoplay_enabled = false"));
        assert!(toml_content.contains("path = \"/test/media\""));
        assert!(toml_content.contains("recursive = true"));
        assert!(toml_content.contains("validation_mode = \"Strict\""));
        assert!(toml_content.contains("path = \"/test/vuio.db\""));
        assert!(toml_content.contains("vacuum_on_startup = true"));
        assert!(toml_content.contains("backup_enabled = false"));

        // Verify comments are preserved
        assert!(toml_content.contains("# VuIO Server Configuration"));
        assert!(toml_content.contains("# Server configuration"));
        assert!(toml_content.contains("# Network configuration"));
        assert!(toml_content.contains("# Media configuration"));
        assert!(toml_content.contains("# Database configuration"));
        assert!(toml_content.contains("# Platform-specific notes:"));

        // Verify the generated TOML can be parsed back
        let parsed_config: AppConfig =
            toml::from_str(&toml_content).expect("Generated TOML should be parseable");

        // Verify key values match
        assert_eq!(parsed_config.server.port, 9090);
        assert_eq!(parsed_config.server.interface, "127.0.0.1");
        assert_eq!(parsed_config.server.name, "Test Server");
        assert_eq!(parsed_config.server.ip, Some("192.168.1.100".to_string()));
        assert_eq!(parsed_config.server.root_container, RootContainer::Folders);
        assert_eq!(parsed_config.network.multicast_ttl, 8);
        assert_eq!(parsed_config.network.announce_interval_seconds, 60);
        assert!(!parsed_config.media.scan_on_startup);
        assert!(!parsed_config.media.watch_for_changes);
        assert!(!parsed_config.media.cleanup_deleted_files);
        assert!(!parsed_config.media.autoplay_enabled);
        assert_eq!(parsed_config.media.directories.len(), 1);
        assert_eq!(parsed_config.media.directories[0].path, "/test/media");
        assert!(parsed_config.media.directories[0].recursive);
        assert_eq!(
            parsed_config.media.directories[0].validation_mode,
            ValidationMode::Strict
        );
        assert_eq!(
            parsed_config.database.path,
            Some("/test/vuio.db".to_string())
        );
        assert!(parsed_config.database.vacuum_on_startup);
        assert!(!parsed_config.database.backup_enabled);
    }

    #[test]
    fn test_config_generator_handles_empty_optional_fields() {
        let mut generator = ConfigGenerator::new().expect("Failed to create generator");

        // Create a minimal configuration with empty optional fields
        let config = AppConfig {
            server: ServerConfig {
                port: 8080,
                interface: "0.0.0.0".to_string(),
                name: "VuIO Server".to_string(),
                uuid: Uuid::new_v4().to_string(),
                ip: None, // Test None case
                root_container: RootContainer::Standard,
            },
            network: NetworkConfig {
                interface_selection: NetworkInterfaceConfig::Auto,
                multicast_ttl: 4,
                announce_interval_seconds: 30,
                mdns_enabled: true,
                upnp_callback_allowed_networks: Vec::new(),
            },
            media: MediaConfig {
                directories: vec![MonitoredDirectoryConfig {
                    path: "/media".to_string(),
                    recursive: true,
                    case_sensitive: None,
                    extensions: None,       // Test None case
                    exclude_patterns: None, // Test None case
                    validation_mode: ValidationMode::Warn,
                }],
                scan_on_startup: true,
                watch_for_changes: true,
                cleanup_deleted_files: true,
                autoplay_enabled: true,
                scan_playlists: true,
                subtitles_enabled: true,
                unavailable_root_grace_hours: 168,
                full_rescan_interval_hours: 24,
                supported_extensions: vec!["mp4".to_string()],
            },
            database: DatabaseConfig {
                path: None, // Test None case
                vacuum_on_startup: false,
                backup_enabled: true,
                cache_mb: 128,
            },
            management: ManagementConfig::default(),
            mediainfo: MediaInfoConfig::default(),

            mcp: McpConfig::default(),
            transcode: TranscodeConfig::default(),
        };

        // Generate TOML
        let toml_content = generator
            .generate_config(&config)
            .expect("Failed to generate config");

        // Verify empty optional fields are handled correctly
        assert!(!toml_content.contains("ip ="));
        // Dropping `ip` keeps the comment that explains the key after it.
        assert!(toml_content.contains(
            "# What a DLNA client shows when it opens the server.\n#   standard  Video, Music, Pictures and Radio\n"
        ));
        assert!(toml_content.contains("root_container = \"standard\""));
        assert!(toml_content.contains("interface_selection = \"Auto\""));
        // Extensions and exclude_patterns should not be present when None/empty
        assert!(!toml_content.contains("extensions = []"));
        assert!(!toml_content.contains("exclude_patterns = []"));
        assert!(toml_content.contains("validation_mode = \"Warn\""));

        // Verify the generated TOML can be parsed back
        let parsed_config: AppConfig =
            toml::from_str(&toml_content).expect("Generated TOML should be parseable");

        // Every `None` comes back as `None`. These used to be written as `= ""`, which
        // reloads as `Some("")` — a different config from the one that was saved, and in
        // the database's case one that then fails validation.
        assert_eq!(parsed_config.server.ip, None);
        assert_eq!(parsed_config.database.path, None);
        assert_eq!(parsed_config.management.token_file, None);
        assert_eq!(parsed_config.media.directories[0].extensions, None); // None for unspecified extensions
        assert_eq!(parsed_config.media.directories[0].exclude_patterns, None); // None for unspecified patterns
        assert!(ConfigValidator::validate_flexible(&parsed_config).is_ok());
    }

    /// Two keys used to be dropped by every write: an explicit `case_sensitive`
    /// override and the database cache size silently reverted to their defaults each
    /// time the file was regenerated.
    #[test]
    fn generated_config_round_trips_every_field() {
        let mut config = AppConfig::default_for_platform();
        config.database.cache_mb = 512;
        config.media.directories[0].case_sensitive = Some(true);

        let toml_content = ConfigGenerator::new()
            .expect("generator")
            .generate_config(&config)
            .expect("generate");
        let reloaded: AppConfig = toml::from_str(&toml_content).expect("parse");

        assert_eq!(reloaded.database.cache_mb, 512);
        assert_eq!(reloaded.media.directories[0].case_sensitive, Some(true));
        assert_eq!(reloaded, config);
    }

    #[test]
    fn subtitles_enabled_survives_a_save() {
        let mut config = AppConfig::default_for_platform();
        assert!(config.media.subtitles_enabled);
        config.media.subtitles_enabled = false;

        let toml_content = ConfigGenerator::new()
            .expect("generator")
            .generate_config(&config)
            .expect("generate");
        assert!(toml_content.contains("subtitles_enabled = false"));
        let reloaded: AppConfig = toml::from_str(&toml_content).expect("parse");
        assert!(!reloaded.media.subtitles_enabled);
    }

    /// `case_sensitive` is absent by default and must stay absent: the key's
    /// meaning is "override the per-volume auto-detection", so writing a guess
    /// would pin every root to whatever the generating host happened to be.
    #[test]
    fn unset_case_sensitivity_is_not_written() {
        let mut config = AppConfig::default_for_platform();
        config.media.directories[0].case_sensitive = None;

        let toml_content = ConfigGenerator::new()
            .expect("generator")
            .generate_config(&config)
            .expect("generate");

        assert!(!toml_content.contains("case_sensitive ="));
        let reloaded: AppConfig = toml::from_str(&toml_content).expect("parse");
        assert_eq!(reloaded.media.directories[0].case_sensitive, None);
    }
    /// Every field of `[transcode]` and `[mediainfo]` has to survive a save.
    ///
    /// The generator updated seven sections and not these two, and the template
    /// supplies their defaults — so a save dropped them and the reload put the
    /// defaults back. Under Docker that is the whole configuration path:
    /// `from_env` builds the settings, `save_to_file` writes them, and a
    /// `ConfigManager` reads them back, so `VUIO_TRANSCODE_ENABLED=false` left
    /// transcoding on and `VUIO_MEDIAINFO_ENABLED=true` left metadata off.
    #[test]
    fn transcode_and_mediainfo_survive_a_save() {
        let mut config = AppConfig::default_for_platform();
        config.transcode = TranscodeConfig {
            enabled: false,
            mode: crate::config::TranscodeMode::Forced,
            audio_format: crate::config::TranscodeAudioFormat::Lpcm,
            max_concurrent: 7,
        };
        config.mediainfo = MediaInfoConfig {
            enabled: true,
            providers: vec!["tmdb".to_owned(), "musicbrainz".to_owned()],
            artwork_enabled: false,
            artwork_path: Some("/var/lib/vuio/artwork".to_owned()),
            min_confidence: 91,
            prefer_online_titles: false,
            request_timeout_seconds: 42,
        };
        // Nothing here is a default, so a section that is skipped cannot pass
        // by accident.
        assert_ne!(config.transcode, TranscodeConfig::default());
        assert_ne!(config.mediainfo, MediaInfoConfig::default());

        let toml_content = ConfigGenerator::new()
            .expect("generator")
            .generate_config(&config)
            .expect("generate");
        let reloaded: AppConfig = toml::from_str(&toml_content).expect("parse");

        assert_eq!(reloaded.transcode, config.transcode);
        assert_eq!(reloaded.mediainfo, config.mediainfo);
    }

    /// A path keeps its backslashes, however many times it is saved.
    ///
    /// They used to be doubled before being handed to `toml_edit`, whose
    /// serializer escapes what it is given — so every save doubled them again
    /// in the file and the reload came back with twice as many as the path
    /// really has. That breaks exact path matching, and compounds.
    #[test]
    fn backslashes_in_paths_survive_repeated_saves() {
        let mut config = AppConfig::default_for_platform();
        let media = r"C:\Users\alex\Media";
        let database = r"\\nas\share\vuio.db";
        config.media.directories[0].path = media.to_owned();
        config.database.path = Some(database.to_owned());

        for round in 0..3 {
            let toml_content = ConfigGenerator::new()
                .expect("generator")
                .generate_config(&config)
                .expect("generate");
            config = toml::from_str(&toml_content).expect("parse");
            assert_eq!(
                config.media.directories[0].path, media,
                "media path changed on save {round}"
            );
            assert_eq!(
                config.database.path.as_deref(),
                Some(database),
                "database path changed on save {round}"
            );
        }
    }
}
