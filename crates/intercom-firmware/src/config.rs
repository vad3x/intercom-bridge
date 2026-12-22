//! Smart Intercom - Firmware Composition Root Configuration
//!
//! Target hardware version, product identification, and flash memory layout
//! for the Intercom Bridge firmware.

use core::ops::Range;

/// Values that differ between chips, from the active chip's folder.
pub use crate::platform::active_chip::profile::{HEAP_SIZE, HW_VER_STR, OPUS_ENCODER_CONFIG};

// ============================================================================
// Device identity (Basic Information cluster)
// ============================================================================

/// Numeric hardware version derived from `HW_VER_STR`.
pub const HW_VER: u16 = parse_version(HW_VER_STR) as u16;

/// Vendor name shown in smart home ecosystem controllers.
pub const VENDOR_NAME: &str = "Smart Intercom";

/// Product name shown in smart home ecosystem controllers.
pub const PRODUCT_NAME: &str = "Smart Intercom";

/// Device name shown in smart home ecosystem controllers.
pub const DEVICE_NAME: &str = "Smart Intercom";

/// Canonical device type identifier used for telemetry and OTA target validation.
pub const DEVICE_TYPE: &str = "intercom_bridge";

// ============================================================================
// Flash persistence & Partition Layout (from partitions.csv)
// ============================================================================

/// Start offset of the `otadata` partition in flash.
#[allow(dead_code)]
pub const OTA_DATA_OFFSET: u32 = 0x00f000;
/// Size of the `otadata` partition (8 KiB = 2 sectors).
#[allow(dead_code)]
pub const OTA_DATA_SIZE: u32 = 0x002000;

/// Start offset of `ota_0` app partition (Slot A).
#[allow(dead_code)]
pub const OTA_0_OFFSET: u32 = 0x020000;
/// Start offset of `ota_1` app partition (Slot B).
#[allow(dead_code)]
pub const OTA_1_OFFSET: u32 = 0x370000;
/// Size of each app partition (3.4 MiB = 896 sectors × 4 KiB).
#[allow(dead_code)]
pub const OTA_SLOT_SIZE: u32 = 0x350000;

/// Start offset of the `system_kvs` partition in flash (from partitions.csv / partitions-4mb.csv).
#[cfg(feature = "flash-4mb")]
pub const SYSTEM_KVS_OFFSET: u32 = 0x3d0000;
#[cfg(not(feature = "flash-4mb"))]
pub const SYSTEM_KVS_OFFSET: u32 = 0x6c0000;

/// Size of the `system_kvs` partition (8 KiB = 2 sectors × 4 KiB).
pub const SYSTEM_KVS_SIZE: u32 = 0x2000;

/// Flash range for the system settings and Wi-Fi credentials store.
pub const SYSTEM_KVS_RANGE: Range<u32> = SYSTEM_KVS_OFFSET..SYSTEM_KVS_OFFSET + SYSTEM_KVS_SIZE;

// Backward compatibility aliases:
#[allow(dead_code)]
pub const WIFI_KVS_OFFSET: u32 = SYSTEM_KVS_OFFSET;
#[allow(dead_code)]
pub const WIFI_KVS_SIZE: u32 = SYSTEM_KVS_SIZE;
#[allow(dead_code)]
pub const WIFI_KVS_RANGE: Range<u32> = SYSTEM_KVS_RANGE;

/// Start offset of the `matter_kvs` partition in flash (from partitions.csv / partitions-4mb.csv).
#[cfg(feature = "flash-4mb")]
pub const MATTER_KVS_OFFSET: u32 = 0x3d2000;
#[cfg(not(feature = "flash-4mb"))]
pub const MATTER_KVS_OFFSET: u32 = 0x6c2000;

/// Size of the `matter_kvs` partition (24 KiB = 6 sectors × 4 KiB).
pub const MATTER_KVS_SIZE: u32 = 0x6000;

/// Flash range for the Matter KV blob store.
pub const MATTER_KVS_RANGE: Range<u32> = MATTER_KVS_OFFSET..MATTER_KVS_OFFSET + MATTER_KVS_SIZE;

/// Persistent KV storage key for door unlock duration in seconds (stored in `system_kvs`).
pub const DOOR_DURATION_KEY: u16 = 0x1001;

/// Default door unlock duration in seconds.
#[allow(dead_code)]
pub const DEFAULT_DOOR_DURATION_SEC: u32 = intercom_core::config::DEFAULT_DOOR_UNLOCK_DURATION_SEC;

/// Transmit queue depth configured on `esp_radio::wifi::ControllerConfig` (default is 3).
pub const WIFI_TX_QUEUE_SIZE: usize = edf_matter::DEFAULT_WIFI_TX_QUEUE_SIZE;

/// Seconds a commissioned device may remain without link+IPv4 before rebooting.
pub const OFFLINE_RECOVERY_TIMEOUT_SECS: u64 =
    edf_core::offline_watchdog::DEFAULT_OFFLINE_RECOVERY_TIMEOUT_SECS;

/// Poll interval in seconds for the offline recovery watchdog.
pub const OFFLINE_RECOVERY_POLL_SECS: u64 = edf_core::offline_watchdog::DEFAULT_WATCHDOG_POLL_SECS;

// ============================================================================
// Memory & Logging Configuration
// ============================================================================

/// Diagnostic log history (2 KiB), leaving room for two HTTP sockets and audio.
pub const LOG_BUFFER_CAPACITY: usize = 2048;

// ============================================================================
// HTTP Server & Web Dashboard Configuration
// ============================================================================

use embassy_time::Duration;

/// TCP port on which the HTTP web dashboard and REST API listen.
pub const HTTP_PORT: u16 = 8080;

/// Delay on failed OTA transfer (tarpit to prevent brute-force DoS).
pub const HTTP_TARPIT_DELAY: Duration = Duration::from_secs(5);

/// Timeout for waiting for the first byte of a new request.
pub const HTTP_START_READ_TIMEOUT: Duration =
    intercom_adapter_http::config::DEFAULT_START_READ_TIMEOUT;

/// Timeout for waiting for the first byte of a persistent keep-alive request.
pub const HTTP_PERSISTENT_START_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum duration permitted for an entire HTTP request lifecycle (including OTA firmware flash).
pub const HTTP_READ_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// Timeout for writing HTTP responses.
pub const HTTP_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Socket-level timeout on accepted TCP connection (must cover `DEFAULT_OTA_READ_TIMEOUT`
/// so PSRAM-staged OTA flash writes do not trigger a premature TCP RST while awaiting 200 OK).
pub const HTTP_SOCKET_TIMEOUT: Duration = Duration::from_secs(360);

/// Delay before initiating hardware reboot after OTA commit to allow HTTP response flush.
pub const HTTP_REBOOT_DELAY: Duration = Duration::from_millis(500);

/// Backoff delay after a socket accept failure before re-listening.
pub const HTTP_ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

// ============================================================================
// OTA Firmware Update Security
// ============================================================================

/// Ed25519 public key used to verify incoming OTA firmware images.
/// Loaded at compile time from the gitignored `ota_public_key.bin` file.
/// If missing, generate using: `python3 scripts/generate_keys.py`
#[allow(dead_code)]
pub const OTA_PUBLIC_KEY: [u8; 32] = *include_bytes!("../ota_public_key.bin");

// ============================================================================
// Smart Home Ecosystems
// ============================================================================

#[cfg(target_os = "none")]
use intercom_adapter_matter::MATTER_ECOSYSTEM;
#[cfg(not(target_os = "none"))]
const MATTER_ECOSYSTEM: EcosystemId = EcosystemId::new("Matter");

use intercom_core::domain::{EcosystemId, EcosystemType};

/// Smart home ecosystems supported by this product configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportedEcosystem {
    Matter,
    HomeAssistant,
}

impl EcosystemType for SupportedEcosystem {
    fn id(&self) -> EcosystemId {
        match self {
            Self::Matter => MATTER_ECOSYSTEM,
            Self::HomeAssistant => EcosystemId::new("HomeAssistant"),
        }
    }
}

/// Ecosystems exposed in system diagnostics and the web dashboard.
pub const AVAILABLE_ECOSYSTEMS: &[SupportedEcosystem] = &[
    SupportedEcosystem::Matter,
    SupportedEcosystem::HomeAssistant,
];

// ============================================================================
// Private helpers
// ============================================================================

/// Parse a dotted version string (e.g. `"1.2.3"`, `"1.1"`, `"2.0-devkit"`) into a numeric
/// value at compile time: `major * 10000 + minor * 100 + patch`.
const fn parse_version(version: &str) -> u32 {
    let bytes = version.as_bytes();
    let mut i = 0;
    let mut parts = [0u32; 3];
    let mut part = 0;
    while i < bytes.len() {
        if bytes[i] == b'.' {
            part += 1;
            if part >= 3 {
                break;
            }
        } else if bytes[i] >= b'0' && bytes[i] <= b'9' {
            parts[part] = parts[part] * 10 + (bytes[i] - b'0') as u32;
        } else {
            // Stop at any non-numeric/non-dot separator (e.g. "-devkit")
            break;
        }
        i += 1;
    }
    parts[0] * 10000 + parts[1] * 100 + parts[2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matter_adapter_uses_no_removed_upstream_features() {
        let matter_cargo = include_str!("../../intercom-adapter-matter/Cargo.toml");
        assert!(
            !matter_cargo.contains("enet-extra-sockets-4"),
            "intercom-adapter-matter/Cargo.toml must not reference removed smoltcp feature enet-extra-sockets-4"
        );
        assert!(
            !matter_cargo.contains("wifi-only"),
            "intercom-adapter-matter/Cargo.toml must not reference wifi-only"
        );
        assert!(
            !matter_cargo.contains("dhcpv4-hostname"),
            "intercom-adapter-matter/Cargo.toml must not reference rs-matter-embassy/dhcpv4-hostname"
        );
    }

    #[test]
    fn test_supported_ecosystem_ids() {
        // Arrange
        let matter = SupportedEcosystem::Matter;
        let ha = SupportedEcosystem::HomeAssistant;

        // Act
        let matter_id = matter.id();
        let ha_id = ha.id();

        // Assert
        assert_eq!(matter_id.as_str(), "Matter");
        assert_eq!(ha_id.as_str(), "HomeAssistant");
    }

    #[test]
    fn test_available_ecosystems_list() {
        // Arrange
        let expected_count = 2;

        // Act
        let ecosystems = AVAILABLE_ECOSYSTEMS;

        // Assert
        assert_eq!(ecosystems.len(), expected_count);
        assert_eq!(ecosystems[0], SupportedEcosystem::Matter);
        assert_eq!(ecosystems[1], SupportedEcosystem::HomeAssistant);
    }

    #[test]
    fn test_flash_partitions_are_sector_aligned_and_non_overlapping() {
        // Arrange
        const SECTOR_SIZE: u32 = 4096;
        #[cfg(feature = "flash-4mb")]
        const FLASH_TOTAL_SIZE: u32 = 0x400000; // 4 MB
        #[cfg(not(feature = "flash-4mb"))]
        const FLASH_TOTAL_SIZE: u32 = 0x800000; // 8 MB

        // Act
        let system_offset_aligned = SYSTEM_KVS_OFFSET % SECTOR_SIZE == 0;
        let system_size_aligned = SYSTEM_KVS_SIZE % SECTOR_SIZE == 0;
        let matter_offset_aligned = MATTER_KVS_OFFSET % SECTOR_SIZE == 0;
        let matter_size_aligned = MATTER_KVS_SIZE % SECTOR_SIZE == 0;
        let partitions_adjacent = SYSTEM_KVS_OFFSET + SYSTEM_KVS_SIZE == MATTER_KVS_OFFSET;
        let non_overlapping = SYSTEM_KVS_RANGE.end <= MATTER_KVS_RANGE.start;
        let fits_in_flash = MATTER_KVS_RANGE.end <= FLASH_TOTAL_SIZE;

        // Assert
        assert!(system_offset_aligned);
        assert!(system_size_aligned);
        assert!(matter_offset_aligned);
        assert!(matter_size_aligned);
        assert!(partitions_adjacent);
        assert!(non_overlapping);
        assert!(fits_in_flash);
    }
}

pub const AUDIO_RX_GAIN_KEY: u16 = 0x1002;
pub const AUDIO_TX_GAIN_KEY: u16 = 0x1003;

#[cfg(test)]
mod wifi_recovery_config {
    use super::{OFFLINE_RECOVERY_TIMEOUT_SECS, WIFI_TX_QUEUE_SIZE};

    #[test]
    fn defines_wifi_tx_queue_headroom_and_offline_recovery_timeout_constants() {
        assert!(WIFI_TX_QUEUE_SIZE >= 16);
        assert_eq!(OFFLINE_RECOVERY_TIMEOUT_SECS, 300);
    }
}
