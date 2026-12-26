//! The sample data of a bank, and the part of it one sample reads (§6, §7.10).

use alloc::vec::Vec;
use core::ops::Range;
use tutti_buffers::I24;
#[cfg(any(feature = "std", feature = "sf3"))]
use tutti_buffers::Sample;
use tutti_soundfont_file::{PcmSpan, SampleData};
#[cfg(feature = "std")]
use {
    alloc::boxed::Box, tutti_buffers::ChannelCount, tutti_dsp_sample::FrameAccess,
    tutti_units::Samples,
};

/// The zero points that follow every sample (§6.1), which a sample's view takes with it.
pub(crate) const GUARD: u64 = 46;

/// Every point of a bank, in one allocation.
#[derive(Debug)]
pub(crate) enum Pool {
    Points(Vec<i16>),
    /// Only when `sm24` counts (§6.2).
    Wide(Vec<I24>),
}

impl Pool {
    pub(crate) fn new(data: SampleData<'_>) -> Self {
        match data.wide_points() {
            Some(wide) => Self::Wide(wide.collect()),
            None => Self::Points(data.points().collect()),
        }
    }

    /// Appends the decoded `values` and `guard` zeros, in this pool's format and with no dither
    /// ([`Sample::convert_to`]), and answers where they are.
    #[cfg(feature = "sf3")]
    pub(crate) fn push_sample(&mut self, values: &[f32], guard: usize) -> Range<usize> {
        let at = self.len();
        match self {
            Self::Points(points) => {
                points.extend(values.iter().map(|value| value.convert_to::<i16>()));
                points.resize(points.len() + guard, 0);
            }
            Self::Wide(points) => {
                points.extend(values.iter().map(|value| value.convert_to::<I24>()));
                points.resize(points.len() + guard, I24::ZERO);
            }
        }
        at..self.len()
    }

    /// Gives back what [`push_sample`](Self::push_sample) left spare.
    #[cfg(feature = "sf3")]
    pub(crate) fn shrink(&mut self) {
        match self {
            Self::Points(points) => points.shrink_to_fit(),
            Self::Wide(points) => points.shrink_to_fit(),
        }
    }

    /// The bytes the points take.
    #[cfg(feature = "std")]
    pub(crate) fn bytes(&self) -> usize {
        match self {
            Self::Points(points) => size_of_val(points.as_slice()),
            Self::Wide(points) => size_of_val(points.as_slice()),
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

/// The spans of one sample that a streamed bank keeps in memory: a [`FrameAccess`] that answers
/// `None` for the rest.
#[cfg(feature = "std")]
#[derive(Debug)]
pub(crate) struct Spans<S> {
    /// The points of the whole sample.
    pub(crate) length: usize,
    /// Each with the point it starts at, in order and apart.
    pub(crate) spans: Vec<(usize, Box<[S]>)>,
}

#[cfg(feature = "std")]
impl<S> Spans<S> {
    /// All of the sample, where all of it is here.
    pub(crate) fn all(&self) -> Option<&[S]> {
        match self.spans.as_slice() {
            [(0, points)] if points.len() == self.length => Some(points),
            _ => None,
        }
    }

    /// The span that has `frame`, from that frame on.
    #[inline]
    fn from(&self, frame: usize) -> Option<&[S]> {
        let after = self.spans.partition_point(|&(start, _)| start <= frame);
        let (start, points) = self.spans.get(after.checked_sub(1)?)?;
        points.get(frame - start..).filter(|rest| !rest.is_empty())
    }
}

#[cfg(feature = "std")]
impl<S: Sample> FrameAccess for Spans<S> {
    type Sample = S;

    #[inline]
    fn frames(&self) -> Samples {
        Samples::new(self.length)
    }

    #[inline]
    fn channels(&self) -> ChannelCount {
        ChannelCount::MONO
    }

    #[inline]
    fn get(&self, _channel: usize, frame: usize) -> Option<S> {
        self.from(frame)?.first().copied()
    }

    #[inline]
    fn frames_from(&self, _channel: usize, frame: usize) -> Option<&[S]> {
        self.from(frame)
    }
}

/// Where one sample is in the pool.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    /// The sample's start, end and loop points, all counted from one origin.
    pub(crate) span: PcmSpan,
    /// The points of the pool it is read from.
    pub(crate) view: Range<usize>,
}

impl Stored {
    /// A sample whose points `smpl` holds, in a pool of `pool` points.
    pub(crate) fn pcm(span: PcmSpan, pool: usize) -> Self {
        Self {
            span,
            view: view(span, pool),
        }
    }
}

/// The points one sample is read from.
///
/// They run from its first point to the last of the 46 that follow its end (§6.1), or to the end of
/// the file's sample data. A decoded sample is followed by 46 zeros.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SamplePoints<'a> {
    /// 16-bit points, from `smpl`.
    Short(&'a [i16]),
    /// 24-bit points, from `smpl` and `sm24`.
    Wide(&'a [I24]),
}

/// The part of the pool a sample is read from. It is empty for a header whose points are outside
/// the data or out of order.
fn view(span: PcmSpan, pool: usize) -> Range<usize> {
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

#[cfg(all(test, feature = "sf3"))]
mod tests {
    use super::*;
    use alloc::vec;

    /// A decoded value is scaled by full scale, rounded half to even and clipped, with no
    /// dither; its sample is followed by the zeros given.
    #[test]
    fn a_decoded_value_becomes_a_point_by_one_exact_rule() {
        let step = 1.0 / 32_768.0;
        let values = [
            0.5 * step,
            1.5 * step,
            -2.5 * step,
            0.75 * step,
            1.5,
            -1.0,
            f32::NAN,
        ];
        let mut pool = Pool::Points(vec![7]);
        assert_eq!(pool.push_sample(&values, 2), 1..10);
        let SamplePoints::Short(points) = pool.get(0..10) else {
            panic!("16-bit points");
        };
        assert_eq!(points, [7, 0, 2, -2, 1, i16::MAX, i16::MIN, 0, 0, 0]);
    }
}
