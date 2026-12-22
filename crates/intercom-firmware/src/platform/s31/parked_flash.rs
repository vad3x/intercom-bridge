//! Flash decorator that parks the other core during write/erase.

use core::ops::Range;

use embedded_storage::nor_flash::ErrorType;
use embedded_storage_async::nor_flash::{MultiwriteNorFlash, NorFlash, ReadNorFlash};
use esp_hal::peripherals::CPU_CTRL;
use esp_hal::system::CpuControl;
use intercom_adapter_gpio::flash::{EspFlash, EspFlashError};

/// [`EspFlash`] wrapper for dual-core chips that parks the other core around flash mutations.
pub struct ParkedFlash {
    inner: EspFlash,
}

impl ParkedFlash {
    pub fn new(range: Range<u32>) -> Self {
        Self {
            inner: EspFlash::new(range),
        }
    }

    pub fn erase_range_blocking(&mut self) -> Result<(), EspFlashError> {
        with_other_core_parked(|| self.inner.erase_range_blocking())
    }
}

impl ErrorType for ParkedFlash {
    type Error = EspFlashError;
}

impl ReadNorFlash for ParkedFlash {
    const READ_SIZE: usize = <EspFlash as ReadNorFlash>::READ_SIZE;

    async fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        self.inner.read(offset, bytes).await
    }

    fn capacity(&self) -> usize {
        self.inner.capacity()
    }
}

impl NorFlash for ParkedFlash {
    const WRITE_SIZE: usize = <EspFlash as NorFlash>::WRITE_SIZE;
    const ERASE_SIZE: usize = <EspFlash as NorFlash>::ERASE_SIZE;

    async fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        with_other_core_parked(|| self.inner.erase_blocking(from, to))
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        with_other_core_parked(|| self.inner.write_blocking(offset, bytes))
    }
}

impl MultiwriteNorFlash for ParkedFlash {}

fn with_other_core_parked<R>(op: impl FnOnce() -> R) -> R {
    // The guard unparks the other core when it drops. Parking is a no-op while the
    // other core is not running.
    let cpu_ctrl = CpuControl::new(unsafe { CPU_CTRL::steal() });
    let _parked = cpu_ctrl.park_other_core();

    op()
}
