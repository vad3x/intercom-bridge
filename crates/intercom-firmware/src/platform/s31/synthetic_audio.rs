//! S31 synthetic audio and Opus codec path used while HAL I2S support is unavailable.

use intercom_adapter_audio::SyntheticAudioPipeline;
use intercom_adapter_webrtc::opus::{HalfDuplexOpusCodec, OpusError};
use intercom_media::{OpusPacket, PcmFrame};

/// Encodes test audio to Opus and decodes it again.
///
/// The two directions have their own codec: a `HalfDuplexOpusCodec` loses its history when it
/// changes direction, which would restart the outbound stream on every frame.
pub struct S31SyntheticAudioPipeline {
    source: SyntheticAudioPipeline,
    encoder: HalfDuplexOpusCodec,
    decoder: HalfDuplexOpusCodec,
}

impl S31SyntheticAudioPipeline {
    pub const fn new() -> Self {
        Self {
            source: SyntheticAudioPipeline::new(),
            encoder: HalfDuplexOpusCodec::with_encoder_config(crate::config::OPUS_ENCODER_CONFIG),
            decoder: HalfDuplexOpusCodec::new(),
        }
    }

    /// Runs `playback` through the codec, or a generated benchmark frame if there is none.
    pub fn next_frame(
        &mut self,
        playback: Option<PcmFrame>,
    ) -> Result<(PcmFrame, OpusPacket, PcmFrame), OpusError> {
        let source = playback.unwrap_or_else(|| self.source.next_capture_frame());
        let mut packet = OpusPacket {
            len: 0,
            payload: [0; intercom_media::MAX_OPUS_PACKET_BYTES],
        };
        let encoded = packet
            .payload
            .first_chunk_mut()
            .expect("an Opus packet holds one encoded frame");
        let len = self.encoder.encode_listen_frame(&source, encoded)?;
        packet.len = len as u16;

        let (decoded_frames, decoded_count) = self
            .decoder
            .decode_talk_frames(Some(&packet.payload[..len]))?;
        debug_assert!(decoded_count > 0);

        Ok((source, packet, decoded_frames[0]))
    }
}

#[cfg(test)]
mod tests {
    use super::S31SyntheticAudioPipeline;
    use intercom_adapter_webrtc::opus::{HalfDuplexOpusCodec, MAX_OPUS_PACKET_BYTES};
    use intercom_media::{compute_frame_levels_dbfs, OpusChannel, PcmFrame};

    #[test]
    fn s31_pipeline_opus_roundtrip_crosses_the_ipc_channel() {
        let mut pipeline = S31SyntheticAudioPipeline::new();
        let (source, packet, decoded) = pipeline.next_frame(None).expect("Opus roundtrip");
        let channel = OpusChannel::new();

        channel.try_send(packet).expect("enqueue encoded frame");
        let transferred = channel.try_receive().expect("receive encoded frame");

        assert_eq!(compute_frame_levels_dbfs(&source).peak_dbfs, -3);
        assert!(transferred.len > 0);
        assert_eq!(transferred, packet);
        assert!(compute_frame_levels_dbfs(&decoded).rms_dbfs > -20);
    }

    #[test]
    fn s31_pipeline_plays_the_given_frame_instead_of_the_benchmark_tone() {
        // Arrange
        let mut pipeline = S31SyntheticAudioPipeline::new();

        // Act
        let (source, packet, _) = pipeline
            .next_frame(Some(PcmFrame::SILENCE))
            .expect("Opus roundtrip");

        // Assert
        assert_eq!(source, PcmFrame::SILENCE);
        assert!(packet.len > 0);
    }

    #[test]
    fn s31_pipeline_keeps_encoder_history_between_frames() {
        // Arrange
        let mut pipeline = S31SyntheticAudioPipeline::new();
        let mut reference = HalfDuplexOpusCodec::new();
        reference.set_encoder_config(crate::config::OPUS_ENCODER_CONFIG);

        for index in 0..10 {
            // Act
            let (source, packet, _) = pipeline.next_frame(None).expect("Opus roundtrip");

            // Assert
            let mut expected = [0u8; MAX_OPUS_PACKET_BYTES];
            let len = reference
                .encode_listen_frame(&source, &mut expected)
                .expect("reference encode");
            assert_eq!(
                &packet.payload[..usize::from(packet.len)],
                &expected[..len],
                "frame {index} differs from an uninterrupted encoder"
            );
        }
    }
}
