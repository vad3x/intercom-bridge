//! Hardware platform selection and lifecycle abstraction.

/// A `MaybeUninit` wrapper that can reside in the bootloader-reclaimed RAM section
/// (which is not zero-initialized at startup, so it must not contain a `StaticCell` guard).
#[repr(transparent)]
pub struct ReclaimedCell<T>(core::cell::UnsafeCell<core::mem::MaybeUninit<T>>);

unsafe impl<T: Send> Sync for ReclaimedCell<T> {}

#[cfg(target_os = "none")]
// SAFETY: `ReclaimedCell` wraps `MaybeUninit<T>` behind `UnsafeCell`. Its
// constructor requires no initialized bytes, which is the reclaimed section's contract.
unsafe impl<T> esp_hal::Uninit for ReclaimedCell<T> {}

impl<T> ReclaimedCell<T> {
    pub const fn new() -> Self {
        Self(core::cell::UnsafeCell::new(core::mem::MaybeUninit::uninit()))
    }

    pub fn init(&'static self, value: T) -> &'static mut T {
        // SAFETY: callers invoke `init` once during single-threaded startup before any alias exists.
        unsafe { (*self.0.get()).write(value) }
    }
}

#[cfg(all(target_os = "none", feature = "bench-talk-loopback"))]
pub mod bench_loopback;
#[cfg(target_os = "none")]
pub mod network;
pub mod target_selection;

// Host builds compile every chip folder, so the tests of each one can run.
#[cfg(any(not(target_os = "none"), feature = "esp32c6"))]
pub mod c6;
#[cfg(not(target_os = "none"))]
pub mod mock;
#[cfg(any(not(target_os = "none"), feature = "esp32s31"))]
pub mod s31;

// The only place that selects a chip. `build.rs` rejects firmware builds without exactly one.
// Everything specific to a chip lives in its folder and is reached through `active_chip`.
#[cfg(feature = "esp32c6")]
pub use c6 as active_chip;
#[cfg(feature = "esp32s31")]
pub use s31 as active_chip;

/// Peripheral ownership transferred from platform startup to the application.
pub struct PlatformDrivers<P> {
    pub peripherals: P,
}

pub use edf_matter::sanitize_dhcp_hostname;

/// Consume the latest shared call and lifecycle state updates for an audio worker.
pub fn take_audio_state_updates(
    call_state: &mut intercom_core::events::CallStateReceiver<'_>,
    system_state: &mut intercom_core::events::SystemStateReceiver<'_>,
) -> (
    Option<intercom_core::events::SessionSnapshot>,
    Option<intercom_core::events::SystemState>,
) {
    (call_state.try_changed(), system_state.try_changed())
}

/// Initializes a hardware target and starts platform-specific worker tasks.
pub trait PlatformDriver: Sized {
    type Drivers;

    /// Bytes reserved for the Matter stack's bump allocator.
    const MATTER_BUMP_SIZE: usize;

    fn init() -> (Self, Self::Drivers);

    fn is_wdt_reset() -> bool;

    fn force_bus_relays_low();

    fn software_reset() -> !;

    fn spawn_audio_worker(
        &mut self,
        spawner: embassy_executor::Spawner,
        worker: impl FnOnce(embassy_executor::Spawner) + Send + 'static,
    );
}

#[cfg(target_os = "none")]
pub(crate) mod target {
    use super::active_chip::board as active_board;

    pub use super::network::*;
    pub use active_board::{
        allocate_dtls_srtp_resources, allocate_enet_resources, allocate_matter_stack_storage,
        allocate_webrtc_media_resources, create_webrtc_engine, log_pre_matter_heap,
        run_audio_input, wire_board, BoardAudioCtrl, BoardWireless, ENABLE_SYNTHETIC_AUDIO_STREAM,
    };

    #[cfg(not(feature = "led-smartled"))]
    pub type ActiveIndicator = intercom_adapter_gpio::led::GpioLedDriver;
    #[cfg(feature = "led-smartled")]
    pub type ActiveIndicator = crate::devkit_led::DevKitLedDriver;

    #[cfg(not(feature = "ota-disabled"))]
    pub type ActiveOtaDriver = active_board::BoardOtaDriver;
    #[cfg(feature = "ota-disabled")]
    pub type ActiveOtaDriver = crate::disabled_ota::DisabledOtaDriver;

    pub type ActiveFlash = active_board::BoardFlash;

    pub struct BoardHardware {
        pub wireless: BoardWireless,
        pub bus: &'static intercom_core::service::BusSafetyInterlock<
            intercom_adapter_gpio::bus::GpioBusDriver,
        >,
        pub ring: intercom_adapter_gpio::ring::GpioRingDriver,
        pub audio_ctrl: BoardAudioCtrl,
        pub indicator: &'static ActiveIndicator,
        pub boot_button: intercom_adapter_gpio::boot_button::GpioBootButtonDriver,
        pub ota_driver: ActiveOtaDriver,
        pub timg0_wdt: esp_hal::timer::timg::Wdt<esp_hal::peripherals::TIMG0<'static>>,
    }

    pub struct HardwareSecureRandom;

    impl intercom_adapter_webrtc::signaling::SecureRandom for HardwareSecureRandom {
        fn fill(
            &self,
            out: &mut [u8],
        ) -> Result<(), intercom_adapter_webrtc::signaling::SignalingError> {
            active_board::fill_secure_random(out)
        }
    }

    pub fn create_ota_driver() -> ActiveOtaDriver {
        #[cfg(not(feature = "ota-disabled"))]
        {
            active_board::create_board_ota_driver()
        }
        #[cfg(feature = "ota-disabled")]
        {
            crate::disabled_ota::DisabledOtaDriver
        }
    }

    /// Go back to the previous firmware if this update already restarted without being confirmed.
    ///
    /// Runs before the log timer starts, so it prints instead of logging.
    pub fn roll_back_failed_update() {
        #[cfg(not(feature = "ota-disabled"))]
        {
            use super::PlatformDriver;
            use edf_ota::BootDecision;

            match edf_ota::bootloader::begin_boot() {
                Ok(BootDecision::Normal) => {}
                Ok(BootDecision::Trial) => {
                    esp_println::println!("Update on trial until it is confirmed");
                }
                Ok(BootDecision::RolledBack) => {
                    esp_println::println!(
                        "Update failed to start; restarting the previous firmware"
                    );
                    super::ActivePlatform::software_reset();
                }
                Err(error) => {
                    esp_println::println!("Failed to check the update state: {error:?}");
                }
            }
        }
    }

    pub fn mark_running_slot_valid() {
        #[cfg(not(feature = "ota-disabled"))]
        {
            if let Err(e) = edf_ota::bootloader::mark_running_slot_valid() {
                log::warn!("Failed to mark running slot valid: {:?}", e);
            } else {
                log::info!("Running firmware slot confirmed valid (rollback cancelled)");
            }
        }
        #[cfg(feature = "ota-disabled")]
        {
            log::info!("OTA rollback check skipped (OTA updates disabled on this profile)");
        }
    }
}

#[cfg(target_os = "none")]
pub use target::*;

#[cfg(not(target_os = "none"))]
pub type ActivePlatform = mock::MockPlatform;

#[cfg(target_os = "none")]
pub type ActivePlatform = active_chip::ChipPlatform;

/// Query the connected or configured Wi-Fi station SSID from the active chip's radio bindings.
pub fn wifi_ssid() -> Option<intercom_core::domain::diagnostics::WifiSsid> {
    #[cfg(target_os = "none")]
    {
        use active_chip::board::wifi_sys;

        let mut record = core::mem::MaybeUninit::<wifi_sys::wifi_ap_record_t>::uninit();
        if unsafe { wifi_sys::esp_wifi_sta_get_ap_info(record.as_mut_ptr()) }
            == wifi_sys::ESP_OK as i32
        {
            let record = unsafe { record.assume_init() };
            let len = record
                .ssid
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(record.ssid.len());
            if len > 0 {
                if let Some(ssid) =
                    intercom_core::domain::diagnostics::WifiSsid::from_bytes(&record.ssid[..len])
                {
                    return Some(ssid);
                }
            }
        }

        let mut cfg = core::mem::MaybeUninit::<wifi_sys::wifi_config_t>::uninit();
        if unsafe {
            wifi_sys::esp_wifi_get_config(wifi_sys::wifi_interface_t_WIFI_IF_STA, cfg.as_mut_ptr())
        } == wifi_sys::ESP_OK as i32
        {
            let cfg = unsafe { cfg.assume_init() };
            let ssid_bytes = unsafe { cfg.sta.ssid };
            let len = ssid_bytes
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(ssid_bytes.len());
            if len > 0 {
                if let Some(ssid) =
                    intercom_core::domain::diagnostics::WifiSsid::from_bytes(&ssid_bytes[..len])
                {
                    return Some(ssid);
                }
            }
        }
    }
    None
}

/// Query the active Wi-Fi station RSSI in dBm.
pub fn wifi_rssi() -> Option<i8> {
    #[cfg(target_os = "none")]
    {
        extern "C" {
            fn esp_wifi_sta_get_rssi(rssi: *mut i32) -> i32;
        }
        let mut rssi: i32 = 0;
        if unsafe { esp_wifi_sta_get_rssi(&mut rssi) } == 0 {
            return Some(rssi as i8);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::boxed::Box;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use super::{mock::MockPlatform, PlatformDriver, ReclaimedCell};
    use embassy_executor::Executor;
    use intercom_core::domain::intercom::{CallState, SessionOwner};
    use intercom_core::events::{
        CallStateBroadcastReporter, CallStateWatch, SessionSnapshot, SystemState,
        SystemStateSender, SystemStateWatch,
    };
    use intercom_core::ports::IntercomReporter;

    #[test]
    fn reclaimed_cell_initializes_value_in_shared_platform_module() {
        static CELL: ReclaimedCell<u32> = ReclaimedCell::new();

        assert_eq!(*CELL.init(42), 42);
    }

    #[test]
    fn mock_platform_initializes_and_runs_audio_worker() {
        let (mut platform, _drivers) = MockPlatform::init();
        let worker_ran = Arc::new(AtomicBool::new(false));
        let worker_ran_from_task = Arc::clone(&worker_ran);
        let executor = Box::leak(Box::new(Executor::new()));

        executor.run_until(
            |spawner| {
                platform.spawn_audio_worker(spawner, move |_worker_spawner| {
                    worker_ran_from_task.store(true, Ordering::SeqCst);
                });
            },
            || worker_ran.load(Ordering::SeqCst),
        );

        assert!(worker_ran.load(Ordering::SeqCst));
    }

    #[test]
    fn audio_worker_receives_shared_call_and_system_state_updates() {
        let call_watch = CallStateWatch::new();
        let system_watch = SystemStateWatch::new();
        let mut call_receiver = call_watch.receiver().unwrap();
        let mut system_receiver = system_watch.receiver().unwrap();

        CallStateBroadcastReporter::new(&call_watch)
            .report_session_state(CallState::Listening, Some(SessionOwner::MatterCall));
        SystemStateSender::new(&system_watch).operational();

        let (call_update, system_update) =
            super::take_audio_state_updates(&mut call_receiver, &mut system_receiver);

        assert_eq!(
            call_update,
            Some(SessionSnapshot {
                call_state: CallState::Listening,
                active_owner: Some(SessionOwner::MatterCall),
            })
        );
        assert_eq!(system_update, Some(SystemState::Operational));
    }
}
