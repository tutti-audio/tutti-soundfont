//! [`Stream`], the points of a compressed sample of a version 3 bank.

use alloc::sync::Arc;
use core::fmt;
use core::ops::Range;

/// A mono Ogg Vorbis stream that a version 3 file holds in place of a sample's points, with the
/// sample's loop, counted in the points it decodes to.
///
/// [`Bank::from_sf2`](crate::Bank::from_sf2) makes one of a compressed sample that was read, and
/// a written file holds its [`bytes`](Self::bytes) as they are, so a sample that is not changed
/// is not encoded again. `Pcm::compress`, with the `sf3` feature, makes one by encoding. Its
/// audio cannot be changed: to change it, decode the bytes with an Ogg Vorbis decoder, make a
/// [`Pcm`](crate::Pcm) of the result and compress that.
///
/// Like a [`Pcm`](crate::Pcm), it has at least 48 points and 8 before and after a loop of at
/// least 32. That the points around the two ends of the loop be identical (§6.3) cannot be
/// asked of a lossy stream.
///
/// A clone copies no bytes, and samples of one bank that were read from the same bytes share
/// them.
#[derive(Clone)]
pub struct Stream {
    block: Arc<[u8]>,
    /// The stream's first byte in the block, and how many it has.
    first: usize,
    size: usize,
    length: u32,
    range: Range<u32>,
}

impl Stream {
    /// The stream in the `size` bytes at `first` of `block`, which decodes to `length` points.
    /// The caller has checked the framing, the length and the loop.
    pub(crate) fn view(
        block: Arc<[u8]>,
        first: usize,
        size: usize,
        length: u32,
        range: Range<u32>,
    ) -> Self {
        Self {
            block,
            first,
            size,
            length,
            range,
        }
    }

    /// The bytes of the Ogg Vorbis stream.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.block[self.first..self.first + self.size]
    }

    /// The block the bytes are a part of.
    pub(crate) fn block(&self) -> &Arc<[u8]> {
        &self.block
    }

    /// How many points the stream decodes to.
    #[must_use]
    pub fn length(&self) -> u32 {
        self.length
    }

    /// The loop, from its first point to the point past its last.
    #[must_use]
    pub fn loop_range(&self) -> Range<u32> {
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
