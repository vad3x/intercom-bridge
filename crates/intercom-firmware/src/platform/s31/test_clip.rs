//! Test audio clip that `cargo s31 flash-audio` writes to flash outside the app partitions.

use core::ops::Range;

#[cfg(target_os = "none")]
use embedded_storage_async::nor_flash::ReadNorFlash;

/// Last 1 MiB of the 16 MB flash: up to 32 s of 16 kHz mono PCM.
pub const TEST_CLIP_RANGE: Range<u32> = 0xf0_0000..0x100_0000;

const HEADER_LEN: usize = 8;
const MAGIC: [u8; 4] = *b"ICTA";
#[cfg(target_os = "none")]
const READ_CHUNK_LEN: usize = 4096;

/// Reads the PCM bytes of the clip in [`TEST_CLIP_RANGE`] into the buffer that `alloc` returns.
///
/// `flash` takes absolute flash addresses. Returns `None` if there is no valid clip or if the flash cannot be read.
#[cfg(target_os = "none")]
pub async fn load<'a, F: ReadNorFlash>(
    flash: &mut F,
    alloc: fn(usize) -> &'a mut [u8],
) -> Option<&'a [u8]> {
    let mut header = [0u8; HEADER_LEN];
    flash.read(TEST_CLIP_RANGE.start, &mut header).await.ok()?;
    let len = pcm_len(&header, TEST_CLIP_RANGE.len())?;

    let pcm = alloc(len);
    let mut offset = TEST_CLIP_RANGE.start + HEADER_LEN as u32;
    for chunk in pcm.chunks_mut(READ_CHUNK_LEN) {
        flash.read(offset, chunk).await.ok()?;
        offset += chunk.len() as u32;
    }
    Some(pcm)
}

/// PCM byte count from a clip header: the magic, then a little-endian length.
fn pcm_len(header: &[u8; HEADER_LEN], capacity: usize) -> Option<usize> {
    let (magic, len) = header.split_at(MAGIC.len());
    let len = u32::from_le_bytes(len.try_into().ok()?) as usize;
    let fits = len <= capacity.checked_sub(HEADER_LEN)?;
    // Flash is read in 4-byte words.
    (magic == MAGIC && len > 0 && len % 4 == 0 && fits).then_some(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(magic: &[u8; 4], len: u32) -> [u8; HEADER_LEN] {
        let mut header = [0; HEADER_LEN];
        header[..4].copy_from_slice(magic);
        header[4..].copy_from_slice(&len.to_le_bytes());
        header
    }

    #[test]
    fn valid_header_gives_the_pcm_length() {
        // Arrange
        let header = header(b"ICTA", 640);

        // Act
        let len = pcm_len(&header, 4096);

        // Assert
        assert_eq!(len, Some(640));
    }

    #[test]
    fn invalid_headers_give_no_clip() {
        // Arrange
        let headers = [
            [0xff; HEADER_LEN],
            header(b"XXXX", 640),
            header(b"ICTA", 0),
            header(b"ICTA", 642),
            header(b"ICTA", 4092),
        ];

        // Act
        let lengths = headers.map(|header| pcm_len(&header, 4096));

        // Assert
        assert_eq!(lengths, [None; 5]);
    }
}
