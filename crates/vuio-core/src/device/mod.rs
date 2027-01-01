//! Recognition of DLNA/UPnP clients — which television, player or console is
//! on the other end of a request — from what it says about itself.
//!
//! A renderer describes itself in two places: the HTTP headers on its
//! requests ([`ClientHeaders`]) and the UPnP device description it advertises
//! over SSDP ([`DeviceDescription`]). Either can be enough to recognise the
//! device; some televisions send an empty `User-Agent` with every media
//! request and can only be told apart by the description discovery already
//! fetched, which is what [`recognize_description`] is for.
//!
//! Recognition answers three questions at once, in [`RecognizedClient`]:
//!
//! * [`Brand`] — the maker, from the manufacturer the device states or from
//!   its model and names when it states none;
//! * [`DeviceKind`] — television, disc player, game console, streaming
//!   player, speaker, or an ordinary computer;
//! * [`DlnaClientProfile`] — the behaviour profile whose quirks shape the
//!   server's responses for that client.
//!
//! ```ignore
//! use crate::device::{
//!     recognize_description, Brand, DeviceDescription, DeviceKind, DlnaClientProfile,
//! };
//!
//! let recognised = recognize_description(&DeviceDescription {
//!     manufacturer: "Samsung Electronics",
//!     model_name: "UE49KS7000",
//!     friendly_name: "Living Room",
//!     ..DeviceDescription::default()
//! });
//! assert_eq!(recognised.brand, Brand::Samsung);
//! assert_eq!(recognised.kind, DeviceKind::Television);
//! assert_eq!(recognised.profile, DlnaClientProfile::SamsungTv);
//! ```
//!
//! No state, no sockets, no dependencies: the evidence goes in and a
//! classification comes out. The quirks a [`DlnaClientProfile`] carries live on
//! the profile itself, so the browse and streaming code never matches on
//! brands.

mod profile;
mod recognize;

pub use profile::DlnaClientProfile;
// Some recognition entry points are only consumed when casting is compiled in
// (the discovered-renderer fallback). The surface stays the same across
// feature sets rather than appearing and disappearing with the feature.
#[allow(unused_imports)]
pub use recognize::{
    recognize_description, recognize_headers, Brand, ClientHeaders, DeviceDescription, DeviceKind,
    RecognizedClient,
};
