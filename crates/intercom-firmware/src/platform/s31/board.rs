//! ESP32-S31 board profile, heap init, synthetic audio worker, and peripheral wiring.

use core::mem::MaybeUninit;
use embassy_executor::Spawner;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use esp_alloc::heap_allocator;
use esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE;
use esp_hal::ram;
use intercom_adapter_gpio::{
    boot_button::{GpioBootButtonConfig, GpioBootButtonDriver},
    bus::{GpioBusConfig, GpioBusDriver},
    flash::EspFlash,
    ring::{GpioRingConfig, GpioRingDriver},
};
use intercom_adapter_matter::MatterStackStorage;
use intercom_adapter_webrtc::{
    dtls::{DtlsSrtpResourceCell, DtlsSrtpResources},
    session::{WebRtcMediaEngine, WebRtcMediaResources, WebRtcSessionConfig, WebRtcSessionHandle},
    signaling::SignalingError,
};
use intercom_core::{
    domain::policy::{RxPgaGain, TxDacGain},
    events::{CallStateWatch, SystemStateWatch},
    ports::{inbound::AccessControllerHandle, NoopAudioControlDriver},
    service::BusSafetyInterlock,
};
use log::{info, warn};
use portable_atomic::{AtomicBool, Ordering};
use static_cell::StaticCell;

pub use super::wireless::BoardWireless;
use super::{
    alloc_psram_bytes, alloc_psram_uninit, allocate_webrtc_jitter_buffer, pins, S31Peripherals,
    S31Platform,
};
use crate::config;
use crate::platform::{self, ActiveIndicator, ActiveOtaDriver, BoardHardware, PlatformDriver};

pub type BoardAudioCtrl = NoopAudioControlDriver;

pub use esp_wifi_sys_esp32s31::include as wifi_sys;

pub type BoardFlash = super::parked_flash::ParkedFlash;

pub type BoardOtaDriver = edf_ota::FlashOtaDriver;

pub fn create_board_ota_driver() -> BoardOtaDriver {
    edf_ota::FlashOtaDriver::new_with_profile(
        config::OTA_PUBLIC_KEY,
        edf_ota::OtaImageProfile::ESP32_S31,
    )
}

pub const ENABLE_SYNTHETIC_AUDIO_STREAM: bool = false;

/// The synthetic audio worker supplies all input.
pub async fn run_audio_input(_rx_audio: &'static intercom_media::RxAudioChannel) {
    core::future::pending::<()>().await;
}

static GPIO_CLOCKED: AtomicBool = AtomicBool::new(false);

static OPUS_CHANNEL: intercom_media::OpusChannel = intercom_media::OpusChannel::new();

pub fn init_heap() {
    heap_allocator!(size: config::HEAP_SIZE - RECLAIMED_MEMORY_SIZE);
    heap_allocator!(#[ram(reclaimed)] size: RECLAIMED_MEMORY_SIZE);
}

/// Record that `esp_hal::init` has run, so the GPIO registers can be accessed.
pub fn mark_gpio_clocked() {
    GPIO_CLOCKED.store(true, Ordering::Release);
}

#[inline(always)]
pub fn force_bus_relays_low() {
    if !GPIO_CLOCKED.load(Ordering::Acquire) {
        return;
    }
    let gpio = esp_hal::peripherals::GPIO::regs();
    // SAFETY: these registers are write-one-to-clear, so only the relay outputs change.
    unsafe {
        gpio.out_w1tc()
            .write(|w| w.bits((1 << pins::BUS_LISTEN) | (1 << pins::BUS_TALK)));
        gpio.out1_w1tc()
            .write(|w| w.bits(1 << (pins::BUS_DOOR - 32)));
    }
}

pub fn fill_secure_random(out: &mut [u8]) -> Result<(), SignalingError> {
    let trng = esp_hal::rng::Trng::try_new().map_err(|_| SignalingError::NotReady)?;
    trng.read(out);
    Ok(())
}

pub fn allocate_dtls_srtp_resources() -> &'static mut DtlsSrtpResources {
    alloc_psram_uninit().write(const { DtlsSrtpResources::new() })
}

pub fn allocate_webrtc_media_resources() -> &'static mut WebRtcMediaResources {
    WebRtcMediaResources::init_in(alloc_psram_uninit())
}

pub fn allocate_matter_stack_storage(
) -> &'static mut MaybeUninit<MatterStackStorage<{ S31Platform::MATTER_BUMP_SIZE }>> {
    alloc_psram_uninit()
}

#[inline(never)]
pub fn allocate_enet_resources() -> platform::EnetResources {
    use rs_matter_embassy::matter::utils::init::InitMaybeUninit;

    static ENET_POOL: StaticCell<rs_matter_embassy::enet::EnetPool<platform::EnetPacketPool>> =
        StaticCell::new();
    static ENET_STORAGE: StaticCell<rs_matter_embassy::enet::EnetStackStorage> = StaticCell::new();
    static LEGACY_DRIVER: StaticCell<
        rs_matter_embassy::enet::EnetLegacyDriver<platform::EspWifiDriver>,
    > = StaticCell::new();
    static TCP_CONFIG: rs_matter::transport::network::tcp::TcpConfig =
        rs_matter::transport::network::tcp::TcpConfig::new();

    platform::EnetResources {
        pool: ENET_POOL.init(rs_matter_embassy::enet::EnetPool::new(
            alloc_psram_uninit().write(const { platform::EnetPacketPool::new() }),
        )),
        storage: ENET_STORAGE.init(rs_matter_embassy::enet::EnetStackStorage::new()),
        legacy_driver: LEGACY_DRIVER.init(rs_matter_embassy::enet::EnetLegacyDriver::new(
            edf_matter::ipv6_compat::wrap_ipv6_compat(esp_radio::wifi::Interface::station()),
        )),
        buffers: platform::EnetMatterBuffers {
            tcp_buffers: alloc_psram_uninit()
                .init_with(rs_matter_embassy::enet::EnetMatterTcpBuffers::init()),
            matter_tcp_buffers: alloc_psram_uninit()
                .init_with(rs_matter_embassy::enet::EnetMatterTcpTransportBuffers::init()),
            tcp_config: &TCP_CONFIG,
            btp_gatt: alloc_psram_uninit()
                .init_with(rs_matter_embassy::ble::BtpGattContext::init()),
        },
    }
}

pub fn create_webrtc_engine(
    requests: &'static Channel<CriticalSectionRawMutex, WebRtcSessionConfig, 1>,
    state: &'static portable_atomic::AtomicU8,
    access_handle: AccessControllerHandle<'static>,
    rx_audio: &'static intercom_media::RxAudioChannel,
    tx_audio: &'static intercom_media::TxAudioChannel,
    webrtc_resources: &'static mut WebRtcMediaResources,
    dtls_resource_cell: &'static DtlsSrtpResourceCell<'static>,
) -> (WebRtcMediaEngine<'static>, WebRtcSessionHandle<'static>) {
    let webrtc_jitter_buffer = allocate_webrtc_jitter_buffer();
    WebRtcMediaEngine::new_with_opus_channel_and_jitter_buffer(
        requests,
        state,
        access_handle,
        rx_audio.receiver(),
        tx_audio.sender(),
        Some(&OPUS_CHANNEL),
        webrtc_jitter_buffer,
        webrtc_resources,
        dtls_resource_cell,
    )
}

pub fn log_pre_matter_heap() {}

#[embassy_executor::task]
async fn s31_synthetic_audio_worker(
    rx_audio: &'static intercom_media::RxAudioChannel,
    tx_audio: &'static intercom_media::TxAudioChannel,
    opus_channel: &'static intercom_media::OpusChannel,
    mut call_state: intercom_core::events::CallStateReceiver<'static>,
    mut system_state: intercom_core::events::SystemStateReceiver<'static>,
    mut test_clip: Option<intercom_media::Pcm16LeLoopingSource<'static>>,
) {
    let pipeline = alloc_psram_uninit()
        .write(const { super::synthetic_audio::S31SyntheticAudioPipeline::new() });
    #[cfg(feature = "bench-talk-loopback")]
    platform::bench_loopback::init();
    let rx_sender = rx_audio.sender();
    let tx_receiver = tx_audio.receiver();
    let mut schedule =
        intercom_media::AudioCaptureSchedule::new(embassy_time::Instant::now().as_millis());
    let mut drop_window = intercom_media::AudioFrameDropWindow::new();
    let mut simulated_overruns = 0u64;
    loop {
        let (call_update, system_update) =
            platform::take_audio_state_updates(&mut call_state, &mut system_state);
        if let Some(snapshot) = call_update {
            info!("S31 audio worker observed call state: {:?}", snapshot);
        }
        if let Some(state) = system_update {
            info!("S31 audio worker observed system state: {:?}", state);
        }

        let now_ms = embassy_time::Instant::now().as_millis();
        embassy_time::Timer::after_millis(schedule.delay_until_next_ms(now_ms)).await;
        let batch = schedule.take_due_frames(embassy_time::Instant::now().as_millis());
        simulated_overruns = simulated_overruns.saturating_add(batch.overruns);

        for _ in 0..batch.frames {
            #[cfg(feature = "bench-talk-loopback")]
            let playback = platform::bench_loopback::next_playback_frame(
                embassy_time::Instant::now().as_millis(),
            );
            #[cfg(not(feature = "bench-talk-loopback"))]
            let playback: Option<intercom_media::PcmFrame> = None;
            let playback = playback.or_else(|| test_clip.as_mut().map(|clip| clip.next_frame()));
            let (source, packet, decoded) = match pipeline.next_frame(playback) {
                Ok(frame) => frame,
                Err(error) => {
                    warn!("S31 synthetic Opus pipeline failed: {:?}", error);
                    super::S31Platform::software_reset();
                }
            };
            let levels = intercom_media::compute_frame_levels_dbfs(&source);
            intercom_core::domain::diagnostics::update_rx_levels_dbfs(
                levels.rms_dbfs,
                levels.peak_dbfs,
            );
            let decoded_levels = intercom_media::compute_frame_levels_dbfs(&decoded);
            let pcm_dropped = rx_sender.try_send(source).is_err();
            let opus_dropped = opus_channel.try_send(packet).is_err();
            let talk_frame = tx_receiver.try_receive();
            #[cfg(feature = "bench-talk-loopback")]
            if let Ok(frame) = &talk_frame {
                intercom_media::tap_bench_tx_frame(frame);
            }
            #[cfg(not(feature = "bench-talk-loopback"))]
            drop(talk_frame);

            if let Some(queue_drops) = drop_window.record(pcm_dropped || opus_dropped) {
                info!(
                    "S31 synthetic audio frames={} simulated_overruns={} queue_drops={} last_decoded_rms_dbfs={} internal_heap_free={}",
                    intercom_media::AUDIO_FRAME_DROP_WINDOW_FRAMES,
                    simulated_overruns,
                    queue_drops,
                    decoded_levels.rms_dbfs,
                esp_alloc::HEAP.free_caps(esp_alloc::MemoryCapability::Internal.into()),
            );
                simulated_overruns = 0;
            }
        }
    }
}

pub async fn wire_board(
    platform: &mut S31Platform,
    peripherals: S31Peripherals,
    spawner: Spawner,
    rx_audio: &'static intercom_media::RxAudioChannel,
    tx_audio: &'static intercom_media::TxAudioChannel,
    call_state: &'static CallStateWatch,
    system_state: &'static SystemStateWatch,
    _initial_rx_gain: RxPgaGain,
    _initial_tx_gain: TxDacGain,
) -> BoardHardware {
    let ring = GpioRingDriver::new(GpioRingConfig::new(peripherals.GPIO2));
    static BUS: StaticCell<BusSafetyInterlock<GpioBusDriver>> = StaticCell::new();
    let bus = &*BUS.init(BusSafetyInterlock::new(GpioBusDriver::new(
        GpioBusConfig::new(peripherals.GPIO7, peripherals.GPIO10, peripherals.GPIO48),
    )));

    // Read before the second core starts, so nothing else uses the flash.
    let mut clip_flash = EspFlash::new(super::test_clip::TEST_CLIP_RANGE);
    let test_clip = super::test_clip::load(&mut clip_flash, alloc_psram_bytes)
        .await
        .and_then(|pcm| intercom_media::Pcm16LeLoopingSource::new(pcm, 0));
    info!(
        "S31 test audio: {}",
        if test_clip.is_some() {
            "clip from flash"
        } else {
            "tone"
        }
    );

    let core1_call_state_receiver = call_state.receiver().unwrap();
    let core1_system_state_receiver = system_state.receiver().unwrap();
    platform.spawn_audio_worker(spawner, move |audio_spawner| {
        audio_spawner.spawn(
            s31_synthetic_audio_worker(
                rx_audio,
                tx_audio,
                &OPUS_CHANNEL,
                core1_call_state_receiver,
                core1_system_state_receiver,
                test_clip,
            )
            .expect("Failed to create S31 synthetic audio worker task"),
        );
    });

    let audio_ctrl = NoopAudioControlDriver;

    static INDICATOR: StaticCell<ActiveIndicator> = StaticCell::new();
    #[cfg(not(feature = "led-smartled"))]
    let indicator: &'static ActiveIndicator = &*INDICATOR.init(
        intercom_adapter_gpio::led::GpioLedDriver::new(peripherals.GPIO60),
    );
    #[cfg(feature = "led-smartled")]
    let indicator: &'static ActiveIndicator =
        &*INDICATOR.init(crate::devkit_led::DevKitLedDriver::new(
            peripherals.RMT,
            peripherals.RMT_CH0,
            peripherals.GPIO60,
        ));

    #[cfg(not(feature = "led-smartled"))]
    let boot_button = GpioBootButtonDriver::new(
        GpioBootButtonConfig::new(peripherals.GPIO61).with_indicator(indicator),
    );
    #[cfg(feature = "led-smartled")]
    let boot_button = GpioBootButtonDriver::new(
        GpioBootButtonConfig::new(peripherals.GPIO61).with_hold_feedback(indicator),
    );

    let ota_driver: ActiveOtaDriver = platform::create_ota_driver();

    static TRNG_SOURCE: StaticCell<esp_hal::rng::TrngSource<'static>> = StaticCell::new();
    TRNG_SOURCE.init(esp_hal::rng::TrngSource::new(
        peripherals.RNG,
        peripherals.ADC1,
    ));

    BoardHardware {
        wireless: BoardWireless {
            wifi: Some(peripherals.WIFI),
            bt: peripherals.BT,
            wifi_controller: None,
            enet_iface: None,
            enet_buffers: None,
        },
        bus,
        ring,
        audio_ctrl,
        indicator,
        boot_button,
        ota_driver,
        timg0_wdt: peripherals.timg0_wdt,
    }
}
