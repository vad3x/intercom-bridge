//! ESP32-S31 board GPIO pin assignments.

/// S31 board GPIO assignments. Keep these together when aligning firmware to a PCB revision.
pub const RING_INPUT: u8 = 2;
pub const BUS_LISTEN: u8 = 7;
/// BOOT strapping pin of the chip.
pub const BOOT_BUTTON: u8 = 61;
pub const BUS_TALK: u8 = 10;
pub const CODEC_RESET_N: u8 = 11;
pub const I2S_MCLK: u8 = 15;
/// GPIO18 and GPIO19 are Ethernet receive lines (EMAC_RXD1/RXD0), which a PHY can drive.
pub const BUS_DOOR: u8 = 48;
/// Addressable RGB LED on the ESP32-S31-Function-CoreBoard-1.
pub const INDICATOR_LED: u8 = 60;
pub const I2S_BCLK: u8 = 20;
pub const I2S_WS: u8 = 21;
pub const I2S_DOUT: u8 = 22;
pub const I2S_DIN: u8 = 23;
pub const CODEC_I2C_SDA: u8 = 0;
pub const CODEC_I2C_SCL: u8 = 1;
