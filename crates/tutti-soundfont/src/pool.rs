//! The sample data of a bank, and the part of it one sample reads (§6, §7.10).

use alloc::boxed::Box;
use core::ops::Range;
use tutti_buffers::I24;
use tutti_soundfont_file::{PcmSpan, SampleData};

/// The zero points that follow every sample (§6.1), which a sample's view takes with it.
const GUARD: u64 = 46;

/// Every point of a bank, in one allocation.
#[derive(Debug)]
pub(crate) enum Pool {
    Points(Box<[i16]>),
    /// Only when `sm24` counts (§6.2).
    Wide(Box<[I24]>),
}

impl Pool {
    pub(crate) fn new(data: SampleData<'_>) -> Self {
        match data.wide_points() {
            Some(wide) => Self::Wide(wide.collect()),
            None => Self::Points(data.points().collect()),
        }
    }

    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Points(points) => points.len(),
            Self::Wide(points) => points.len(),
        }
    }

    pub(crate) fn get(&self, view: Range<usize>) -> SamplePoints<'_> {
        match self {
            Self::Points(points) => SamplePoints::Short(points.get(view).unwrap_or_default()),
            Self::Wide(points) => SamplePoints::Wide(points.get(view).unwrap_or_default()),
        }
    }
}

/// The points one sample is read from: from its first point to the last of the 46 that follow
/// its end, or to the end of the bank's sample data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SamplePoints<'a> {
    /// 16-bit points, from `smpl`.
    Short(&'a [i16]),
    /// 24-bit points, from `smpl` and `sm24`.
    Wide(&'a [I24]),
}

/// The part of the pool a sample is read from. It is empty for a header whose points are outside
/// the data or out of order.
pub(crate) fn view(span: PcmSpan, pool: usize) -> Range<usize> {
    let pool = pool as u64;
    let start = u64::from(span.start).min(pool);
    let end = if span.end > span.start {
        (u64::from(span.end) + GUARD).min(pool)
    } else {
        start
    };
    // Both are at most the pool's length, which is a `usize`.
    start as usize..end.max(start) as usize
}
