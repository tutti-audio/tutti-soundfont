//! [`Stream`], the points of a compressed sample of a version 3 bank.

use alloc::sync::Arc;
use core::fmt;
use core::ops::Range;

/// A compressed sample of a version 3 file: a mono Ogg Vorbis stream, and its loop.
///
/// [`Bank::from_sf2`](crate::Bank::from_sf2) makes one from a sample that was read, and a written
/// file holds its [`bytes`](Self::bytes) unchanged. So a sample you do not change is not encoded
/// again. `Pcm::compress`, with the `sf3` feature, makes one by encoding.
///
/// Its audio cannot be changed. To change it, decode the bytes with an Ogg Vorbis decoder, make a
/// [`Pcm`](crate::Pcm) from the result and compress that.
///
/// One made here meets the minimum lengths of §7.10, and one that was read may break them. The
/// points around a loop (§6.3) cannot be made identical in a lossy stream.
///
/// A clone copies no bytes, and samples of one bank that were read from the same bytes share them.
#[derive(Clone)]
pub struct Stream {
    block: Arc<[u8]>,
    /// The stream's first byte in the block, and how many it has.
    first: usize,
    size: usize,
    length: u32,
    range: Range<i64>,
}

impl Stream {
    /// The stream in the `size` bytes at `first` of `block`, which decodes to `length` points.
    /// The caller has checked the framing.
    pub(crate) fn view(
        block: Arc<[u8]>,
        first: usize,
        size: usize,
        length: u32,
        range: Range<i64>,
    ) -> Self {
        Self {
            block,
            first,
            size,
            length,
            range,
        }
    }

    /// Returns the bytes of the Ogg Vorbis stream.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.block[self.first..self.first + self.size]
    }

    /// The block the bytes are a part of.
    pub(crate) fn block(&self) -> &Arc<[u8]> {
        &self.block
    }

    /// Returns how many points the stream decodes to.
    #[must_use]
    pub fn length(&self) -> u32 {
        self.length
    }

    /// Returns the loop, from its first point to the point past its last.
    #[must_use]
    pub fn loop_range(&self) -> Range<i64> {
        self.range.clone()
    }
}

impl PartialEq for Stream {
    /// Two streams are equal when they have the same bytes, length and loop.
    fn eq(&self, other: &Self) -> bool {
        self.length == other.length && self.range == other.range && self.bytes() == other.bytes()
    }
}

impl Eq for Stream {}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("bytes", &self.size)
            .field("length", &self.length)
            .field("loop_range", &self.range)
            .finish_non_exhaustive()
    }
}
