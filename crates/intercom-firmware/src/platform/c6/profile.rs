//! ESP32-C6 values used by the shared firmware code.

use intercom_adapter_webrtc::opus::OpusEncoderConfig;

/// Hardware version string.
#[cfg(feature = "devkit")]
pub const HW_VER_STR: &str = "2.0-devkit";
#[cfg(not(feature = "devkit"))]
pub const HW_VER_STR: &str = "2.0";

/// Encoder profile for outbound WebRTC Listen audio.
pub const OPUS_ENCODER_CONFIG: OpusEncoderConfig = OpusEncoderConfig::C6_DEFAULT;

/// Internal heap budget, balancing runtime allocations with the main task stack.
///
/// Reclaimed DRAM (`64 KiB`) is shared with `DtlsSrtpResources` (`~41 KiB`). The rest must
/// keep `.stack >= 48,240` bytes for Opus Silk fixed-point pitch analysis.
pub const HEAP_SIZE: usize = 128 * 1024;

/// Active CPU cores.
pub const CORE_COUNT: usize = 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heap_leaves_room_for_the_main_stack() {
        // Arrange
        let largest_heap = 132 * 1024;

        // Act
        let heap = HEAP_SIZE;

        // Assert
        assert!(heap <= largest_heap);
    }

    #[test]
    fn hardware_version_identifies_the_board() {
        // Arrange
        let expected = if cfg!(feature = "devkit") {
            "2.0-devkit"
        } else {
            "2.0"
        };

        // Act
        let actual = HW_VER_STR;

        // Assert
        assert_eq!(actual, expected);
    }
}
