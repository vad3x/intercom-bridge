//! PCB v2 TLV320AIC3204 I2C codec driver and ESP32-C6 16 kHz I2S GDMA audio pipeline.

#![cfg_attr(not(test), no_std)]
#![allow(async_fn_in_trait)]

pub mod aic3204;
#[cfg(all(target_os = "none", feature = "i2s"))]
pub mod i2s_pipeline;
pub mod registers;
#[cfg(feature = "synthetic")]
pub mod synthetic_pipeline;

pub use aic3204::{Aic3204AudioDriver, CodecError};

#[cfg(all(target_os = "none", feature = "i2s"))]
pub use i2s_pipeline::I2sAudioPipeline;
#[cfg(feature = "synthetic")]
pub use synthetic_pipeline::SyntheticAudioPipeline;

#[cfg(any(test, target_os = "none"))]
#[cfg(feature = "i2s")]
mod pcm_slots;
