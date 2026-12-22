//! Concrete system reset driver and Matter persistence management.
//!
//! Handles SPI flash Matter KVS sector erasure and software system reboot.

use edf_diag::{FailureStore, FailureStoreError};
use intercom_core::domain::intercom::{BusLineState, CallState, SessionOwner};
use intercom_core::domain::policy::{RxPgaGain, TxDacGain};

use intercom_core::ports::{IntercomReporter, LockState, ResetScope, SystemResetDriver};
use log::info;
use rs_matter::persist::{KvBlobStore, PersistError, NETWORKS_KEY};

/// Partitioned KV blob store routing system settings (Wi-Fi networks, door duration, audio gains)
/// to `system_store` and all Matter fabrics/credentials to `matter_store`.
pub struct PartitionedKvBlobStore<M, S> {
    pub matter_store: M,
    pub system_store: S,
}

impl<M, S> PartitionedKvBlobStore<M, S> {
    pub const fn new(matter_store: M, system_store: S) -> Self {
        Self {
            matter_store,
            system_store,
        }
    }
}

/// Compatibility alias for the partitioned Wi-Fi/system store.
#[allow(dead_code)]
pub type PartitionedWifiStore<M, S> = PartitionedKvBlobStore<M, S>;

impl<M: KvBlobStore, S: KvBlobStore> KvBlobStore for PartitionedKvBlobStore<M, S> {
    fn load<'a>(&mut self, key: u16, buf: &'a mut [u8]) -> Result<Option<&'a [u8]>, PersistError> {
        if is_system_key(key) {
            self.system_store.load(key, buf)
        } else {
            self.matter_store.load(key, buf)
        }
    }

    fn store(&mut self, key: u16, data: &[u8], buf: &mut [u8]) -> Result<(), PersistError> {
        if is_system_key(key) {
            self.system_store.store(key, data, buf)
        } else {
            self.matter_store.store(key, data, buf)
        }
    }

    fn remove(&mut self, key: u16, buf: &mut [u8]) -> Result<(), PersistError> {
        if is_system_key(key) {
            self.system_store.remove(key, buf)
        } else {
            self.matter_store.remove(key, buf)
        }
    }
}

/// Load half-dB gain settings, defaulting each missing or invalid value independently.
pub fn load_audio_gains<S: KvBlobStore>(store: &mut S) -> (RxPgaGain, TxDacGain) {
    let mut buf = [0u8; SYSTEM_KV_BUF_LEN];
    let rx = match store.load(crate::config::AUDIO_RX_GAIN_KEY, &mut buf) {
        Ok(Some(slice)) if !slice.is_empty() => RxPgaGain::try_new(slice[0]).unwrap_or_default(),
        _ => RxPgaGain::default(),
    };
    let tx = match store.load(crate::config::AUDIO_TX_GAIN_KEY, &mut buf) {
        Ok(Some(slice)) if !slice.is_empty() => {
            TxDacGain::try_new(slice[0] as i8).unwrap_or_default()
        }
        _ => TxDacGain::default(),
    };
    (rx, tx)
}

/// Store validated half-dB settings as one byte per gain in the system partition.
pub fn save_audio_gains<S: KvBlobStore>(
    store: &mut S,
    rx: RxPgaGain,
    tx: TxDacGain,
) -> Result<(), ()> {
    let mut buf = [0u8; SYSTEM_KV_BUF_LEN];
    store
        .store(crate::config::AUDIO_RX_GAIN_KEY, &[rx.half_db()], &mut buf)
        .map_err(|_| ())?;
    store
        .store(
            crate::config::AUDIO_TX_GAIN_KEY,
            &[tx.half_db() as u8],
            &mut buf,
        )
        .map_err(|_| ())
}

/// Persist gain changes to system flash (simulated for host and dummy persistence).
pub fn persist_audio_gains(rx: RxPgaGain, tx: TxDacGain) {
    kv_backend::persist_audio_gains(rx, tx);
}

/// Load the configured door unlock duration in seconds from the persistent KV store.
///
/// Falls back to [`intercom_core::config::DEFAULT_DOOR_UNLOCK_DURATION_SEC`] if the key
/// is missing, corrupted, or outside domain valid bounds [1, 30].
pub fn load_door_duration<S: KvBlobStore>(store: &mut S) -> u32 {
    let mut buf = [0u8; SYSTEM_KV_BUF_LEN];
    match store.load(crate::config::DOOR_DURATION_KEY, &mut buf) {
        Ok(Some(slice)) if slice.len() >= 4 => {
            let val = u32::from_le_bytes(slice[..4].try_into().unwrap());
            if intercom_core::config::is_valid_door_unlock_duration(val) {
                val
            } else {
                intercom_core::config::DEFAULT_DOOR_UNLOCK_DURATION_SEC
            }
        }
        _ => intercom_core::config::DEFAULT_DOOR_UNLOCK_DURATION_SEC,
    }
}

/// Persist the configured door unlock duration in seconds into the persistent KV store.
///
/// Clamps duration to domain valid bounds [1, 30] before persisting.
pub fn save_door_duration<S: KvBlobStore>(store: &mut S, duration_sec: u32) -> Result<(), ()> {
    let mut buf = [0u8; SYSTEM_KV_BUF_LEN];
    let clamped = intercom_core::config::clamp_door_unlock_duration(duration_sec);
    let bytes = clamped.to_le_bytes();
    store
        .store(crate::config::DOOR_DURATION_KEY, &bytes, &mut buf)
        .map_err(|_| ())
}

/// Persist door duration to the `system_kvs` partition in flash.
pub fn persist_door_duration(duration_sec: u32) {
    kv_backend::persist_door_duration(duration_sec);
}

/// Outbound reporter that synchronizes runtime lock and duration state with telemetry
/// and persists duration changes into system flash.
pub struct FirmwarePersistenceReporter;

impl IntercomReporter for FirmwarePersistenceReporter {
    fn report_audio_gain(&self, rx: RxPgaGain, tx: TxDacGain) {
        intercom_core::domain::diagnostics::update_audio_gains(rx, tx);
        persist_audio_gains(rx, tx);
    }

    fn report_session_state(&self, call_state: CallState, active_owner: Option<SessionOwner>) {
        let bench_tone = active_owner == Some(SessionOwner::BenchTone)
            && matches!(call_state, CallState::Talking | CallState::Settling);
        intercom_core::domain::diagnostics::update_tone_active(bench_tone);
    }

    fn report_ring(&self, _ringing: bool) {}

    fn report_lock_state(&self, state: LockState) {
        intercom_core::domain::diagnostics::update_door_locked(matches!(state, LockState::Locked));
    }

    fn report_unlock_duration(&self, duration_sec: u32) {
        intercom_core::domain::diagnostics::update_door_unlock_duration(duration_sec);
        persist_door_duration(duration_sec);
    }

    fn report_bus_state(&self, state: BusLineState) {
        intercom_core::domain::diagnostics::update_bus_state(state);
    }

    fn report_call_state(&self, state: CallState) {
        intercom_core::domain::diagnostics::update_call_state(state);
    }
}

use crate::platform::{ActivePlatform, PlatformDriver};

/// Outbound reset driver implementing persistent credential erasure and hardware reboot.
pub struct FirmwareResetDriver;

impl SystemResetDriver for FirmwareResetDriver {
    fn erase_credentials(&self, scope: ResetScope) {
        ActivePlatform::force_bus_relays_low();
        kv_backend::erase_scope(scope);
    }

    fn reboot(&self) -> ! {
        ActivePlatform::force_bus_relays_low();
        ActivePlatform::software_reset();
    }
}

/// Initialize persistence and load initial door duration and audio gains.
pub fn init_persistence() -> (impl KvBlobStore, u32, RxPgaGain, TxDacGain) {
    kv_backend::init_persistence()
}

#[cfg(all(target_os = "none", not(feature = "dummy-persist")))]
mod kv_backend {
    use super::*;
    pub(super) use crate::platform::target::ActiveFlash;
    use log::warn;
    pub(super) use rs_matter_embassy::persist::SeqMapKvBlobStore;

    pub fn init_persistence() -> (
        PartitionedKvBlobStore<SeqMapKvBlobStore<ActiveFlash>, SeqMapKvBlobStore<ActiveFlash>>,
        u32,
        RxPgaGain,
        TxDacGain,
    ) {
        let matter_flash = ActiveFlash::new(crate::config::MATTER_KVS_RANGE.clone());
        let system_flash = ActiveFlash::new(crate::config::SYSTEM_KVS_RANGE.clone());
        let mut store = PartitionedKvBlobStore::new(
            SeqMapKvBlobStore::new(matter_flash, crate::config::MATTER_KVS_RANGE),
            SeqMapKvBlobStore::new(system_flash, crate::config::SYSTEM_KVS_RANGE),
        );
        let duration = load_door_duration(&mut store);
        let (rx, tx) = load_audio_gains(&mut store);
        (store, duration, rx, tx)
    }

    pub fn persist_audio_gains(rx: RxPgaGain, tx: TxDacGain) {
        let system_flash = ActiveFlash::new(crate::config::SYSTEM_KVS_RANGE);
        let mut store = SeqMapKvBlobStore::new(system_flash, crate::config::SYSTEM_KVS_RANGE);
        if save_audio_gains(&mut store, rx, tx).is_err() {
            warn!("Failed to persist audio gains to system_kvs");
        } else {
            info!(
                "Persisted audio gains to system_kvs: rx_half_db={}, tx_half_db={}",
                rx.half_db(),
                tx.half_db()
            );
        }
    }

    pub fn persist_door_duration(duration_sec: u32) {
        let system_flash = ActiveFlash::new(crate::config::SYSTEM_KVS_RANGE);
        let mut store = SeqMapKvBlobStore::new(system_flash, crate::config::SYSTEM_KVS_RANGE);
        if save_door_duration(&mut store, duration_sec).is_err() {
            warn!("Failed to persist door duration to system_kvs");
        } else {
            info!("Persisted door duration to system_kvs: {}s", duration_sec);
        }
    }

    pub fn erase_scope(scope: ResetScope) {
        match scope {
            ResetScope::Ecosystem => {
                erase_flash_range(
                    &crate::config::MATTER_KVS_RANGE,
                    "Matter KVS (ecosystem only)",
                );
            }
            ResetScope::Factory => {
                erase_flash_range(&crate::config::MATTER_KVS_RANGE, "Matter KVS");
                erase_flash_range(&crate::config::SYSTEM_KVS_RANGE, "System KVS");
            }
        }
    }

    fn erase_flash_range(range: &core::ops::Range<u32>, label: &str) {
        const SECTOR_SIZE: u32 = 4096;

        info!(
            "Erasing {}: 0x{:x}..0x{:x} ({} sectors)",
            label,
            range.start,
            range.end,
            (range.end - range.start) / SECTOR_SIZE
        );

        let mut flash = ActiveFlash::new(range.clone());
        if let Err(err) = flash.erase_range_blocking() {
            warn!("Flash erase for {} failed: {:?}", label, err);
            return;
        }

        info!("{} erased successfully", label);
    }
}

#[cfg(not(all(target_os = "none", not(feature = "dummy-persist"))))]
mod kv_backend {
    use super::*;

    pub fn init_persistence() -> (
        rs_matter::persist::DummyKvBlobStore,
        u32,
        RxPgaGain,
        TxDacGain,
    ) {
        (
            rs_matter::persist::DummyKvBlobStore,
            intercom_core::config::DEFAULT_DOOR_UNLOCK_DURATION_SEC,
            RxPgaGain::default(),
            TxDacGain::default(),
        )
    }

    pub fn persist_audio_gains(rx: RxPgaGain, tx: TxDacGain) {
        info!(
            "Persisted audio gains (simulated): rx_half_db={}, tx_half_db={}",
            rx.half_db(),
            tx.half_db()
        );
    }

    pub fn persist_door_duration(duration_sec: u32) {
        info!("Persisted door duration (simulated): {}s", duration_sec);
    }

    pub fn erase_scope(scope: ResetScope) {
        info!("Reset {:?} simulated/skipped", scope);
    }
}

/// Buffer size for any access to the system partition.
///
/// The flash store reads neighboring records into the caller's buffer, so it must hold the
/// largest record in the partition (a 512-byte failure summary plus its key), not just the
/// value being accessed. A smaller one makes loads fail and settings fall back to defaults.
const SYSTEM_KV_BUF_LEN: usize = 1024;

fn is_system_key(key: u16) -> bool {
    key == NETWORKS_KEY
        || key == crate::config::DOOR_DURATION_KEY
        || key == crate::config::AUDIO_RX_GAIN_KEY
        || key == crate::config::AUDIO_TX_GAIN_KEY
}

#[cfg(all(target_os = "none", not(feature = "dummy-persist")))]
const LAST_FAILURE_KEY: u16 = 0x1004;

/// Outbound [`FailureStore`] backed by the `system_kvs` flash partition.
#[derive(Clone, Copy, Debug, Default)]
pub struct IntercomFailureStore;

impl FailureStore for IntercomFailureStore {
    fn persist(&self, summary: &str) -> Result<(), FailureStoreError> {
        #[cfg(all(target_os = "none", not(feature = "dummy-persist")))]
        {
            let system_flash = kv_backend::ActiveFlash::new(crate::config::SYSTEM_KVS_RANGE);
            let mut store =
                kv_backend::SeqMapKvBlobStore::new(system_flash, crate::config::SYSTEM_KVS_RANGE);
            let mut scratch = [0u8; SYSTEM_KV_BUF_LEN];
            let bytes = summary.as_bytes();
            let max_len = bytes.len().min(512);
            let mut end = max_len;
            while end > 0 && !summary.is_char_boundary(end) {
                end -= 1;
            }
            store
                .store(LAST_FAILURE_KEY, &bytes[..end], &mut scratch)
                .map_err(|_| FailureStoreError)?;
        }
        #[cfg(not(all(target_os = "none", not(feature = "dummy-persist"))))]
        {
            let _ = summary;
        }
        Ok(())
    }

    fn read<'a>(&self, buf: &'a mut [u8]) -> Option<&'a str> {
        #[cfg(all(target_os = "none", not(feature = "dummy-persist")))]
        {
            let system_flash = kv_backend::ActiveFlash::new(crate::config::SYSTEM_KVS_RANGE);
            let mut store =
                kv_backend::SeqMapKvBlobStore::new(system_flash, crate::config::SYSTEM_KVS_RANGE);
            match store.load(LAST_FAILURE_KEY, buf) {
                Ok(Some(slice)) => core::str::from_utf8(slice).ok(),
                _ => None,
            }
        }
        #[cfg(not(all(target_os = "none", not(feature = "dummy-persist"))))]
        {
            let _ = buf;
            None
        }
    }

    fn clear(&self) -> Result<(), FailureStoreError> {
        #[cfg(all(target_os = "none", not(feature = "dummy-persist")))]
        {
            let system_flash = kv_backend::ActiveFlash::new(crate::config::SYSTEM_KVS_RANGE);
            let mut store =
                kv_backend::SeqMapKvBlobStore::new(system_flash, crate::config::SYSTEM_KVS_RANGE);
            let mut scratch = [0u8; SYSTEM_KV_BUF_LEN];
            store
                .remove(LAST_FAILURE_KEY, &mut scratch)
                .map_err(|_| FailureStoreError)?;
        }
        Ok(())
    }
}

/// Copy the persisted last-failure summary into `out`, returning bytes written (`0` if none).
pub fn read_last_failure_bytes(out: &mut [u8]) -> usize {
    edf_diag::read_last_failure_bytes(&IntercomFailureStore, out)
}

/// Clear any persisted last-failure summary from flash.
pub fn clear_persisted_last_failure() {
    let _ = IntercomFailureStore.clear();
}

#[cfg(test)]
mod tests {
    use super::FirmwarePersistenceReporter;
    use intercom_core::domain::{
        diagnostics,
        intercom::{BusLineState, CallState},
    };
    use intercom_core::ports::IntercomReporter;

    #[test]
    fn persistence_reporter_forwards_bus_and_call_states_to_telemetry() {
        // Arrange
        let reporter = FirmwarePersistenceReporter;
        diagnostics::update_bus_state(BusLineState::Idle);
        diagnostics::update_call_state(CallState::Idle);

        // Act
        reporter.report_bus_state(BusLineState::Talk);
        reporter.report_call_state(CallState::Talking);
        let snapshot = diagnostics::current_intercom_state();
        diagnostics::update_bus_state(BusLineState::Idle);
        diagnostics::update_call_state(CallState::Idle);

        // Assert
        assert_eq!(snapshot.bus_state, BusLineState::Talk);
        assert_eq!(snapshot.call_state, CallState::Talking);
    }
}
