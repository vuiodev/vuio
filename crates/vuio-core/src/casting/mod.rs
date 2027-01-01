//! Protocol-neutral discovery and playback control.

pub mod airplay;
pub mod chromecast;
mod dlna;

use async_trait::async_trait;
use serde::Serialize;
use std::{net::SocketAddr, sync::Arc, time::Duration};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RendererProtocol {
    Dlna,
    Chromecast,
    Airplay,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingStatus {
    NotRequired,
    Required,
    Paired,
}

#[derive(Clone, Debug, Serialize)]
pub struct PairingChallenge {
    pub id: String,
    pub renderer_id: String,
    pub expires_in_seconds: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RendererCapabilities {
    pub video: bool,
    pub audio: bool,
    pub image: bool,
    pub playlists: bool,
    pub controls: Vec<PlaybackAction>,
}

#[derive(Clone, Debug)]
pub enum RendererEndpoint {
    Dlna {
        control_url: String,
        location_url: String,
    },
    Socket(SocketAddr),
}

#[derive(Clone, Debug, Serialize)]
pub struct RendererDevice {
    pub id: String,
    pub friendly_name: String,
    pub control_url: String,
    pub location_url: String,
    pub model_name: String,
    /// The `<modelNumber>` the device's own description states, when its
    /// protocol carries one. Evidence for client recognition, not part of the
    /// public renderer listing.
    #[serde(skip)]
    pub model_number: String,
    /// The `<modelDescription>` the device's own description states, e.g.
    /// `Samsung TV DMR`. Evidence for client recognition.
    #[serde(skip)]
    pub model_description: String,
    /// The maker the device's own description names, when its protocol states
    /// one. Not part of the public renderer listing: it is evidence for client
    /// recognition (a television that sends no User-Agent still says what it
    /// is here), not something a caller of the casting API picks by.
    #[serde(skip)]
    pub manufacturer: String,
    pub protocol: RendererProtocol,
    pub pairing: PairingStatus,
    pub capabilities: RendererCapabilities,
    #[serde(skip)]
    pub endpoint: RendererEndpoint,
}

impl RendererDevice {
    pub fn peer_ip(&self) -> Option<std::net::IpAddr> {
        match &self.endpoint {
            RendererEndpoint::Socket(address) => Some(address.ip()),
            RendererEndpoint::Dlna { location_url, .. } => location_url
                .parse::<http::Uri>()
                .ok()?
                .host()?
                .parse()
                .ok(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlaybackItem {
    pub id: i64,
    pub url: String,
    /// On-disk location. AirPlay audio is a push protocol, so the sender has to
    /// decode the file itself rather than hand the receiver a URL.
    pub local_path: std::path::PathBuf,
    pub title: String,
    pub filename: String,
    pub mime_type: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackAction {
    Play,
    Pause,
    Stop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
    Finished,
    Error,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct PlaybackStatus {
    pub state: PlaybackState,
    pub current_url: Option<String>,
}

#[async_trait]
pub trait CastProvider: Send + Sync {
    fn protocol(&self) -> RendererProtocol;
    async fn discover(&self, timeout: Duration) -> anyhow::Result<Vec<RendererDevice>>;
    fn validate(&self, item: &PlaybackItem) -> Result<(), String>;
    async fn play(&self, device: &RendererDevice, item: &PlaybackItem) -> anyhow::Result<()>;
    async fn control(&self, device: &RendererDevice, action: PlaybackAction) -> anyhow::Result<()>;
    async fn status(&self, device: &RendererDevice) -> anyhow::Result<PlaybackStatus>;
    async fn begin_pairing(&self, _device: &RendererDevice) -> anyhow::Result<PairingChallenge> {
        anyhow::bail!("this renderer protocol does not support pairing")
    }
    async fn finish_pairing(&self, _challenge_id: &str, _pin: &str) -> anyhow::Result<()> {
        anyhow::bail!("this renderer protocol does not support pairing")
    }
    async fn forget_pairing(&self, _device: &RendererDevice) -> anyhow::Result<bool> {
        anyhow::bail!("this renderer protocol does not support pairing")
    }
    async fn queue_next(
        &self,
        _device: &RendererDevice,
        _item: &PlaybackItem,
    ) -> anyhow::Result<bool> {
        Ok(false)
    }
    async fn shutdown(&self) {}
}

pub struct CastingManager {
    providers: Vec<Arc<dyn CastProvider>>,
}

pub struct DiscoveryBatch {
    pub devices: Vec<RendererDevice>,
    pub failed_protocols: Vec<RendererProtocol>,
}

impl CastingManager {
    pub fn new() -> Self {
        Self::with_airplay(airplay::AirplayProvider::new())
    }

    pub async fn persistent(
        secrets: Arc<dyn crate::database::SecretStore>,
    ) -> anyhow::Result<Self> {
        Ok(Self::with_airplay(
            airplay::AirplayProvider::persistent(secrets).await?,
        ))
    }

    fn with_airplay(airplay: airplay::AirplayProvider) -> Self {
        Self {
            providers: vec![
                Arc::new(dlna::DlnaProvider),
                Arc::new(chromecast::ChromecastProvider::new()),
                Arc::new(airplay),
            ],
        }
    }

    pub async fn discover(&self, timeout: Duration) -> anyhow::Result<DiscoveryBatch> {
        let results =
            futures_util::future::join_all(self.providers.iter().map(|provider| async move {
                (provider.protocol(), provider.discover(timeout).await)
            }))
            .await;
        let mut devices = Vec::new();
        let mut errors = Vec::new();
        let mut failed_protocols = Vec::new();
        for (protocol, result) in results {
            match result {
                Ok(mut discovered) => devices.append(&mut discovered),
                Err(error) => {
                    failed_protocols.push(protocol);
                    errors.push(error);
                }
            }
        }
        if devices.is_empty() && errors.len() == self.providers.len() {
            anyhow::bail!(
                "all renderer discovery providers failed: {}",
                errors
                    .iter()
                    .map(|error| error.to_string())
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
        for error in errors {
            tracing::warn!(%error, "Renderer discovery provider failed");
        }
        Ok(DiscoveryBatch {
            devices,
            failed_protocols,
        })
    }

    fn provider(&self, protocol: RendererProtocol) -> anyhow::Result<&Arc<dyn CastProvider>> {
        self.providers
            .iter()
            .find(|provider| provider.protocol() == protocol)
            .ok_or_else(|| anyhow::anyhow!("renderer protocol is unavailable"))
    }

    pub fn validate(&self, device: &RendererDevice, item: &PlaybackItem) -> Result<(), String> {
        self.provider(device.protocol)
            .map_err(|error| error.to_string())?
            .validate(item)
    }

    pub async fn play(&self, device: &RendererDevice, item: &PlaybackItem) -> anyhow::Result<()> {
        self.provider(device.protocol)?.play(device, item).await
    }

    pub async fn control(
        &self,
        device: &RendererDevice,
        action: PlaybackAction,
    ) -> anyhow::Result<()> {
        self.provider(device.protocol)?
            .control(device, action)
            .await
    }

    pub async fn status(&self, device: &RendererDevice) -> anyhow::Result<PlaybackStatus> {
        self.provider(device.protocol)?.status(device).await
    }

    pub async fn begin_pairing(&self, device: &RendererDevice) -> anyhow::Result<PairingChallenge> {
        self.provider(device.protocol)?.begin_pairing(device).await
    }

    pub async fn finish_pairing(
        &self,
        protocol: RendererProtocol,
        challenge_id: &str,
        pin: &str,
    ) -> anyhow::Result<()> {
        self.provider(protocol)?
            .finish_pairing(challenge_id, pin)
            .await
    }

    pub async fn forget_pairing(&self, device: &RendererDevice) -> anyhow::Result<bool> {
        self.provider(device.protocol)?.forget_pairing(device).await
    }

    pub async fn queue_next(
        &self,
        device: &RendererDevice,
        item: &PlaybackItem,
    ) -> anyhow::Result<bool> {
        self.provider(device.protocol)?
            .queue_next(device, item)
            .await
    }

    pub async fn shutdown(&self) {
        for provider in &self.providers {
            provider.shutdown().await;
        }
    }
}

impl Default for CastingManager {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn is_safe_renderer_address(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(ip) => {
            !ip.is_loopback()
                && !ip.is_unspecified()
                && !ip.is_link_local()
                && !ip.is_multicast()
                && ip != std::net::Ipv4Addr::BROADCAST
        }
        std::net::IpAddr::V6(ip) => {
            !ip.is_loopback()
                && !ip.is_unspecified()
                && !ip.is_unicast_link_local()
                && !ip.is_multicast()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_protocol_serializes_for_public_apis() {
        assert_eq!(
            serde_json::to_string(&RendererProtocol::Chromecast).unwrap(),
            "\"chromecast\""
        );
        assert_eq!(
            serde_json::to_string(&RendererProtocol::Airplay).unwrap(),
            "\"airplay\""
        );
    }

    #[test]
    fn unsafe_renderer_addresses_are_rejected() {
        assert!(!is_safe_renderer_address("127.0.0.1".parse().unwrap()));
        assert!(!is_safe_renderer_address("169.254.1.1".parse().unwrap()));
        assert!(is_safe_renderer_address("192.168.1.20".parse().unwrap()));
    }
}
