//! I2S codec audio worker.

use crate::platform::{ActivePlatform, PlatformDriver};

#[embassy_executor::task]
pub async fn i2s_audio_worker(
    pipeline: intercom_adapter_audio::I2sAudioPipeline,
    rx_audio: &'static intercom_media::RxAudioChannel,
    tx_audio: &'static intercom_media::TxAudioChannel,
) {
    if let Err(error) = pipeline.run(rx_audio.sender(), tx_audio.receiver()).await {
        log::warn!("I2S DMA stream failed: {:?}", error);
        <ActivePlatform as PlatformDriver>::software_reset();
    }
}
