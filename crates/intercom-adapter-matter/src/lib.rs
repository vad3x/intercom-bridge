//! Smart Intercom - Matter Access Control Driver
//!
//! Encapsulates all rs-matter SDK details behind a clean interface,
//! mirroring the C++ `MatterAccessControlDriver`.
//!
//! Provides:
//! - Door Lock cluster (endpoint 2) — handles lock/unlock from HomeKit
//! - Momentary Switch and Chime clusters (endpoint 1) — expose doorbell ring and chime
//! - `MatterController` — builder+runner for the full Matter-over-WiFi stack

#![no_std]
#![allow(async_fn_in_trait)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod access_control;
mod audio_doorbell;
mod chime_handler;
pub mod commissioning;
pub mod config;
#[cfg(target_os = "none")]
mod controller;
mod door_lock;
mod doorbell_switch;
pub mod readiness;
mod time_sync;

use rs_matter::dm::{AsyncHandler, Cluster, DeviceType};

pub use access_control::MatterAccessControlDriver;
pub use audio_doorbell::{
    ActiveCallGate, IntercomAudioAvCluster, IntercomAudioHooks, IntercomWebRtcHooks,
    IntercomWebRtcProvCluster, MediaSessionPort,
};
pub use chime_handler::IntercomChime;
pub use commissioning::{
    derive_intercom_identity, DeviceIdentity, IdentityError, HOSTNAME_PREFIX, SERIAL_PREFIX,
};
pub use config::{AUDIO_DOORBELL_ENDPOINT_ID, DOOR_LOCK_ENDPOINT_ID, MATTER_ECOSYSTEM};
#[cfg(target_os = "none")]
pub use controller::MatterStackStorage;
#[cfg(target_os = "none")]
pub use controller::{DeviceInfo, MatterController, MatterControllerConfig, MatterWirelessDriver};
pub use door_lock::{IntercomDoorLock, IntercomDoorLockConfig};
pub use doorbell_switch::IntercomDoorbellSwitch;
pub use edf_matter::timed_net_ctl::{TimedNetCtl, DEFAULT_CONNECT_TIMEOUT, DEFAULT_SCAN_TIMEOUT};
pub use rand_core;
pub use readiness::ClusterReadinessBarrier;
pub use rs_matter::dm::clusters::app::webrtc_prov::WebRtcError;

// ============================================================================
// MatterCluster trait
// ============================================================================

/// Trait for Matter cluster handlers that can be registered with [`MatterController`].
///
/// Bridges the gap between your cluster handler and `MatterController::register()`.
/// Provides cluster metadata and the device type so `register()` can build
/// both the handler chain **and** the node descriptor automatically,
/// without leaking rs-matter types into `main`.
pub trait MatterCluster: AsyncHandler {
    /// The Matter endpoint ID this cluster is registered on.
    ///
    /// Used by [`MatterController::register()`] to wire the handler chain
    /// and build the node descriptor automatically.
    const ENDPOINT_ID: u16;

    /// The cluster definition (attributes, commands, revision).
    ///
    /// Used for the endpoint's cluster list in the node descriptor
    /// and to derive the cluster ID for handler matching.
    const CLUSTER_DEF: Cluster<'static>;

    /// The Matter device type for the endpoint this cluster belongs to.
    const DEVICE_TYPE: DeviceType;

    /// Optional client cluster IDs advertised in `Descriptor::ClientList` on `ENDPOINT_ID`
    /// (e.g. `WebRTCTransportRequestor` `0x0554` on Endpoint 1).
    const CLIENT_CLUSTERS: &'static [rs_matter::dm::ClusterId] = &[];
}
