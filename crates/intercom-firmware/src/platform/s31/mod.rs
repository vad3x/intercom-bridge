//! ESP32-S31 platform initialization and centralized pin mapping.

#[cfg(target_arch = "riscv32")]
pub mod board;
#[cfg(target_os = "none")]
pub mod parked_flash;
pub mod pins;
pub mod profile;
#[cfg(feature = "esp32s31")]
pub mod synthetic_audio;
pub mod test_clip;
#[cfg(target_arch = "riscv32")]
pub mod wireless;

#[cfg(not(target_arch = "riscv32"))]
pub struct S31Platform;

pub use S31Platform as ChipPlatform;

#[cfg(target_arch = "riscv32")]
mod target_init {
    use crate::platform::{PlatformDriver, PlatformDrivers};

    #[allow(non_snake_case)]
    pub struct S31Peripherals {
        pub WIFI: esp_hal::peripherals::WIFI<'static>,
        pub BT: esp_hal::peripherals::BT<'static>,
        pub RNG: esp_hal::peripherals::RNG<'static>,
        pub ADC1: esp_hal::peripherals::ADC1<'static>,
        pub GPIO2: esp_hal::peripherals::GPIO2<'static>,
        pub GPIO7: esp_hal::peripherals::GPIO7<'static>,
        pub GPIO61: esp_hal::peripherals::GPIO61<'static>,
        pub GPIO10: esp_hal::peripherals::GPIO10<'static>,
        pub GPIO48: esp_hal::peripherals::GPIO48<'static>,
        pub GPIO60: esp_hal::peripherals::GPIO60<'static>,
        pub RMT: esp_hal::peripherals::RMT<'static>,
        pub RMT_CH0: esp_hal::peripherals::RMT_CH0<'static>,
        pub timg0_wdt: esp_hal::timer::timg::Wdt<esp_hal::peripherals::TIMG0<'static>>,
    }

    pub struct S31Platform {
        cpu_control: Option<esp_hal::peripherals::CPU_CTRL<'static>>,
    }

    /// Allocate uninitialized storage for `T` in PSRAM for the lifetime of the firmware.
    pub fn alloc_psram_uninit<T: 'static>() -> &'static mut core::mem::MaybeUninit<T> {
        let layout = core::alloc::Layout::new::<core::mem::MaybeUninit<T>>();
        // SAFETY: every `T` stored here has a non-zero size.
        let allocation = unsafe {
            esp_alloc::HEAP.alloc_caps(esp_alloc::MemoryCapability::External.into(), layout)
        };
        assert!(!allocation.is_null(), "S31 PSRAM allocation failed");
        // SAFETY: the allocation is unique, never freed, and fits `MaybeUninit<T>`.
        unsafe { &mut *allocation.cast::<core::mem::MaybeUninit<T>>() }
    }

    /// Allocate a zeroed byte buffer in PSRAM for the lifetime of the firmware.
    pub fn alloc_psram_bytes(len: usize) -> &'static mut [u8] {
        assert!(len > 0, "S31 PSRAM buffer must not be empty");
        let layout = core::alloc::Layout::array::<u8>(len).expect("S31 PSRAM buffer size");
        // SAFETY: the layout has a non-zero size.
        let allocation = unsafe {
            esp_alloc::HEAP.alloc_caps(esp_alloc::MemoryCapability::External.into(), layout)
        };
        assert!(!allocation.is_null(), "S31 PSRAM allocation failed");
        // SAFETY: the allocation is unique, never freed, and `len` bytes long.
        unsafe {
            allocation.write_bytes(0, len);
            core::slice::from_raw_parts_mut(allocation, len)
        }
    }

    pub fn allocate_webrtc_jitter_buffer(
    ) -> &'static mut intercom_adapter_webrtc::session::WebRtcJitterBuffer {
        alloc_psram_uninit().write(intercom_adapter_webrtc::session::WebRtcJitterBuffer::new(0))
    }

    static APP_CORE_STACK: static_cell::StaticCell<esp_hal::system::Stack<49_152>> =
        static_cell::StaticCell::new();

    static CORE1_EXECUTOR: static_cell::StaticCell<esp_rtos::embassy::Executor> =
        static_cell::StaticCell::new();

    impl PlatformDriver for S31Platform {
        type Drivers = PlatformDrivers<S31Peripherals>;

        // Sized for concurrent BLE and Wi-Fi commissioning. The pool is in PSRAM.
        const MATTER_BUMP_SIZE: usize = 64_000;

        fn is_wdt_reset() -> bool {
            use esp_hal::rtc_cntl::SocResetReason;
            matches!(
                esp_hal::system::reset_reason(),
                Some(
                    SocResetReason::CoreMwdt0
                        | SocResetReason::CoreMwdt1
                        | SocResetReason::CoreRwdt
                        | SocResetReason::CpuMwdt
                        | SocResetReason::CpuRwdt
                )
            )
        }

        fn init() -> (Self, Self::Drivers) {
            let peripherals = esp_hal::init(
                esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::max()),
            );
            super::board::mark_gpio_clocked();
            // Internal RAM must be the first heap region. The Bluetooth controller allocates its
            // link-layer blocks from the first region with space and asserts if one is in PSRAM.
            super::board::init_heap();
            let psram = esp_hal::psram::Psram::new(peripherals.PSRAM, Default::default());
            let (psram_start, psram_size) = psram.raw_parts();
            assert!(psram_size > 0, "S31 PSRAM initialization failed");
            unsafe {
                esp_alloc::HEAP.add_region(esp_alloc::HeapRegion::new(
                    psram_start,
                    psram_size,
                    esp_alloc::MemoryCapability::External.into(),
                ));
            }

            let mut timg0 = esp_hal::timer::timg::TimerGroup::new(peripherals.TIMG0);
            edf_diag::start_startup_watchdog(&mut timg0.wdt);
            esp_rtos::start(timg0.timer0);
            Self::force_bus_relays_low();

            let cpu_control = peripherals.CPU_CTRL;
            let esp_hal::peripherals::Peripherals {
                WIFI,
                BT,
                RNG,
                ADC1,
                GPIO2,
                GPIO7,
                GPIO61,
                GPIO10,
                GPIO48,
                GPIO60,
                RMT,
                RMT_CH0,
                ..
            } = peripherals;

            let drivers = PlatformDrivers {
                peripherals: S31Peripherals {
                    WIFI,
                    BT,
                    RNG,
                    ADC1,
                    GPIO2,
                    GPIO7,
                    GPIO61,
                    GPIO10,
                    GPIO48,
                    GPIO60,
                    RMT,
                    RMT_CH0,
                    timg0_wdt: timg0.wdt,
                },
            };

            (
                Self {
                    cpu_control: Some(cpu_control),
                },
                drivers,
            )
        }

        fn force_bus_relays_low() {
            super::board::force_bus_relays_low();
        }

        fn software_reset() -> ! {
            esp_hal::system::software_reset();
        }

        fn spawn_audio_worker(
            &mut self,
            _spawner: embassy_executor::Spawner,
            worker: impl FnOnce(embassy_executor::Spawner) + Send + 'static,
        ) {
            let cpu_control = self
                .cpu_control
                .take()
                .expect("Core 1 can only be started once");
            let stack = APP_CORE_STACK.init(esp_hal::system::Stack::new());

            // esp-rtos provides the second-core scheduler and routes the Embassy
            // executor's wakeups through Core 1's software interrupt.
            esp_rtos::start_second_core(cpu_control, stack, move || {
                let executor = CORE1_EXECUTOR.init(esp_rtos::embassy::Executor::new());
                executor.run(|core1_spawner| worker(core1_spawner));
            });
        }
    }
}

#[cfg(target_arch = "riscv32")]
pub use target_init::{
    alloc_psram_bytes, alloc_psram_uninit, allocate_webrtc_jitter_buffer, S31Peripherals,
    S31Platform,
};
