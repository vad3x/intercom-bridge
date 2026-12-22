//! Concrete hardware information provider.
//!
//! Queries runtime heap, bootloader active/valid slot, efuse MAC, timers,
//! and Wi-Fi diagnostics via platform and ESP-IDF / esp-radio APIs.

use core::sync::atomic::{AtomicU32, Ordering};
use intercom_core::domain::diagnostics::WifiSsid;
use intercom_core::ports::diagnostics::HardwareInfoDriver;

static CACHED_IPV4: AtomicU32 = AtomicU32::new(0);
static MEDIA_MIN_FREE_HEAP_BYTES: AtomicU32 = AtomicU32::new(u32::MAX);

/// Concrete hardware information provider querying runtime heap, bootloader, efuse, and timers.
pub struct FirmwareHardwareInfo;

impl FirmwareHardwareInfo {
    /// Return live allocator usage split by internal RAM and external PSRAM.
    pub fn memory_info() -> intercom_adapter_http::MemorySnapshot {
        target_impl::memory_info()
    }
}

/// Sample the internal heap during a call and return the least free memory seen since boot.
pub fn record_media_min_free_heap_bytes() -> u32 {
    let free = FirmwareHardwareInfo::memory_info().internal.free_bytes;
    record_low_water(&MEDIA_MIN_FREE_HEAP_BYTES, free)
}

impl HardwareInfoDriver for FirmwareHardwareInfo {
    fn device_type(&self) -> &'static str {
        crate::config::DEVICE_TYPE
    }

    fn uptime_secs(&self) -> u64 {
        embassy_time::Instant::now().as_secs()
    }

    fn free_heap_bytes(&self) -> usize {
        target_impl::free_heap_bytes()
    }

    fn total_heap_bytes(&self) -> usize {
        crate::config::HEAP_SIZE
    }

    fn wifi_ssid(&self) -> Option<WifiSsid> {
        crate::platform::wifi_ssid()
    }

    fn wifi_rssi(&self) -> Option<i8> {
        crate::platform::wifi_rssi()
    }

    fn ip_address(&self) -> Option<[u8; 4]> {
        cached_ip_address()
    }

    fn mac_address(&self) -> [u8; 6] {
        target_impl::mac_address()
    }

    fn active_slot(&self) -> &'static str {
        target_impl::active_slot()
    }

    fn is_slot_valid(&self) -> bool {
        target_impl::is_slot_valid()
    }

    fn firmware_version(&self) -> &'static str {
        crate::version::SW_VER_STR
    }

    fn git_commit(&self) -> &'static str {
        crate::version::GIT_HASH
    }

    fn build_date(&self) -> &'static str {
        crate::version::BUILD_DATE
    }
}

#[cfg(target_os = "none")]
mod target_impl {
    use core::sync::atomic::{AtomicU8, Ordering};

    static SLOT_CACHE: AtomicU8 = AtomicU8::new(0);
    static VALID_CACHE: AtomicU8 = AtomicU8::new(0);

    pub fn memory_info() -> intercom_adapter_http::MemorySnapshot {
        let mut internal = intercom_adapter_http::MemoryRegion {
            free_bytes: 0,
            total_bytes: 0,
        };
        let mut psram = None;
        for region in esp_alloc::HEAP.stats().region_stats.into_iter().flatten() {
            let stats = intercom_adapter_http::MemoryRegion {
                free_bytes: region.free,
                total_bytes: region.size,
            };
            if region
                .capabilities
                .contains(esp_alloc::MemoryCapability::External)
            {
                psram = Some(stats);
            } else if region
                .capabilities
                .contains(esp_alloc::MemoryCapability::Internal)
            {
                internal.free_bytes += stats.free_bytes;
                internal.total_bytes += stats.total_bytes;
            }
        }
        intercom_adapter_http::MemorySnapshot { internal, psram }
    }

    pub fn free_heap_bytes() -> usize {
        // Report internal-RAM free bytes so `free_heap_bytes` matches `total_heap_bytes`
        // (`config::HEAP_SIZE`) on targets with external PSRAM like ESP32-S31.
        let internal = memory_info().internal;
        if internal.total_bytes > 0 {
            internal.free_bytes
        } else {
            esp_alloc::HEAP.free()
        }
    }

    pub fn mac_address() -> [u8; 6] {
        let mac = esp_hal::efuse::base_mac_address();
        mac.as_bytes().try_into().unwrap_or([0u8; 6])
    }

    pub fn active_slot() -> &'static str {
        ensure_bootloader_cached();
        match SLOT_CACHE.load(Ordering::Relaxed) {
            2 => "ota_1",
            _ => "ota_0",
        }
    }

    pub fn is_slot_valid() -> bool {
        ensure_bootloader_cached();
        VALID_CACHE.load(Ordering::Relaxed) == 1
    }

    fn ensure_bootloader_cached() {
        if SLOT_CACHE.load(Ordering::Relaxed) != 0 {
            return;
        }
        match edf_ota::OtaBootloader::load() {
            Ok(bl) => {
                let slot_val = match bl.get_running_slot() {
                    edf_ota::Slot::Ota0 => 1,
                    edf_ota::Slot::Ota1 => 2,
                };
                SLOT_CACHE.store(slot_val, Ordering::Relaxed);
                let valid_val = if bl.get_active().state == edf_ota::OtaState::Valid {
                    1
                } else {
                    2
                };
                VALID_CACHE.store(valid_val, Ordering::Relaxed);
            }
            Err(_) => {
                SLOT_CACHE.store(1, Ordering::Relaxed);
                VALID_CACHE.store(1, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(not(target_os = "none"))]
mod target_impl {
    pub fn memory_info() -> intercom_adapter_http::MemorySnapshot {
        intercom_adapter_http::MemorySnapshot {
            internal: intercom_adapter_http::MemoryRegion {
                free_bytes: 0,
                total_bytes: 0,
            },
            psram: None,
        }
    }

    pub fn free_heap_bytes() -> usize {
        0
    }

    pub fn mac_address() -> [u8; 6] {
        [0u8; 6]
    }

    pub fn active_slot() -> &'static str {
        "ota_0"
    }

    pub fn is_slot_valid() -> bool {
        true
    }
}

/// Update the cached IPv4 address reported by `FirmwareHardwareInfo::ip_address()`.
#[inline]
pub fn set_cached_ip_address(ip: Option<[u8; 4]>) {
    let encoded = match ip {
        Some(octets) => u32::from_be_bytes(octets),
        None => 0,
    };
    CACHED_IPV4.store(encoded, Ordering::Relaxed);
}

/// Read the cached IPv4 address, returning `None` when unset (`0.0.0.0`).
#[inline]
pub fn cached_ip_address() -> Option<[u8; 4]> {
    let encoded = CACHED_IPV4.load(Ordering::Relaxed);
    if encoded == 0 {
        None
    } else {
        Some(encoded.to_be_bytes())
    }
}

/// Helper to update the active door unlock duration reflected in telemetry snapshots.
#[inline]
#[allow(dead_code)]
pub fn set_door_unlock_duration(duration_sec: u32) {
    intercom_core::domain::diagnostics::update_door_unlock_duration(duration_sec);
}

/// Helper to update the active door lock state reflected in telemetry snapshots.
#[inline]
#[allow(dead_code)]
pub fn set_door_locked(locked: bool) {
    intercom_core::domain::diagnostics::update_door_locked(locked);
}

fn record_low_water(mark: &AtomicU32, sample: usize) -> u32 {
    let sample = u32::try_from(sample).unwrap_or(u32::MAX);
    mark.fetch_min(sample, Ordering::Relaxed).min(sample)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_firmware_hardware_info_version_and_heap() {
        // Arrange
        let info = FirmwareHardwareInfo;

        // Act
        let version = info.firmware_version();
        let commit = info.git_commit();
        let date = info.build_date();
        let total_heap = info.total_heap_bytes();

        // Assert
        assert!(!version.is_empty());
        assert!(!commit.is_empty());
        assert!(!date.is_empty());
        assert_eq!(total_heap, crate::config::HEAP_SIZE);
    }

    #[test]
    fn test_telemetry_snapshot_door_unlock_duration() {
        set_door_unlock_duration(12);
        let state = intercom_core::domain::diagnostics::current_intercom_state();
        assert_eq!(state.door_unlock_duration_sec, 12);
        set_door_unlock_duration(intercom_core::config::DEFAULT_DOOR_UNLOCK_DURATION_SEC);
    }

    #[test]
    fn low_water_keeps_the_smallest_sample() {
        // Arrange
        let mark = AtomicU32::new(u32::MAX);

        // Act
        let results = [40_000, 32_000, 38_000].map(|free| record_low_water(&mark, free));

        // Assert
        assert_eq!(results, [40_000, 32_000, 32_000]);
    }

    #[test]
    fn cached_ipv4_address_roundtrips_without_global_stack() {
        let info = FirmwareHardwareInfo;

        set_cached_ip_address(Some([192, 168, 1, 42]));
        assert_eq!(info.ip_address(), Some([192, 168, 1, 42]));

        set_cached_ip_address(None);
        assert_eq!(info.ip_address(), None);

        let forbidden = concat!("rs_matter_embassy::enet::", "global_stack");
        assert!(
            !include_str!("hardware_info.rs").contains(forbidden),
            "hardware_info.rs must not reference {}",
            forbidden
        );
    }
}
