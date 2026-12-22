//! ESP32-S31 values used by the shared firmware code.

use intercom_adapter_webrtc::opus::OpusEncoderConfig;

/// Hardware version string.
pub const HW_VER_STR: &str = "2.0";

/// Encoder profile for outbound WebRTC Listen audio.
pub const OPUS_ENCODER_CONFIG: OpusEncoderConfig = OpusEncoderConfig::WIDEBAND_16KHZ;

/// Internal heap budget. PSRAM supplies a separate external heap region.
pub const HEAP_SIZE: usize = 128 * 1024;

/// Active CPU cores.
pub const CORE_COUNT: usize = 2;
