//! The sample data of a bank being made: the pool, and where each sample is in it.

use crate::bank::BankError;
use crate::pool::{Pool, Stored};
use alloc::vec::Vec;
use tutti_soundfont_file::{SampleHeader, SampleSource, Sf2};
#[cfg(feature = "sf3")]
use {
    crate::pool::GUARD,
    crate::sf3::{self, UnusableSample},
    alloc::collections::BTreeMap,
    core::ops::Range,
    tutti_soundfont_file::{CompressedSpan, PcmSpan},
};

/// What a bank's samples become, filled a sample at a time, in file order.
pub(crate) struct Store {
    /// `smpl`, then each compressed sample decoded.
    pub(crate) pool: Pool,
    /// The points of `smpl`. A view of it ends with it, not in what is decoded after it.
    pcm: usize,
    /// Where each sample added is, by index: `None` for one that makes what uses it unusable.
    pub(crate) stored: Vec<Option<Stored>>,
    /// The points each byte range decoded to, so that a stream is decoded and kept once.
    #[cfg(feature = "sf3")]
    decoded: BTreeMap<(u32, u32), Range<usize>>,
    #[cfg(feature = "sf3")]
    pub(crate) unusable: Vec<UnusableSample>,
}

impl Store {
    /// The store of `sf2`, holding `smpl` and no sample yet.
    ///
    /// Without the `sf3` feature it refuses a bank with a compressed sample.
    pub(crate) fn new(sf2: &Sf2<'_>) -> Result<Self, BankError> {
        #[cfg(not(feature = "sf3"))]
        if let Some(sample) = sf2
            .samples()
            .iter()
            .position(|header| matches!(header.source, SampleSource::Compressed(_)))
        {
            return Err(BankError::CompressedSample { sample });
        }
        let pool = Pool::new(sf2.sample_data());
        Ok(Self {
            pcm: pool.len(),
            pool,
            stored: Vec::with_capacity(sf2.samples().len()),
            #[cfg(feature = "sf3")]
            decoded: BTreeMap::new(),
            #[cfg(feature = "sf3")]
            unusable: Vec::new(),
        })
    }

    /// Adds the next sample, which is number `sample`.
    #[cfg(not(feature = "sf3"))]
    pub(crate) fn add(&mut self, _sample: usize, header: &SampleHeader) {
        self.stored.push(match header.source {
            SampleSource::Pcm(span) => Some(Stored::pcm(span, self.pcm)),
            // Refused by `new`.
            SampleSource::Compressed(_) => None,
        });
    }

    /// Whether [`add`](Self::add) would decode a stream for `header`.
    #[cfg(feature = "sf3")]
    pub(crate) fn decodes(&self, header: &SampleHeader) -> bool {
        matches!(
            header.source,
            SampleSource::Compressed(span)
                if plays(header) && !self.decoded.contains_key(&bytes(span))
        )
    }

    /// Adds the next sample, which is number `sample`. `stream` holds its bytes if it is
    /// compressed; it is read only where [`decodes`](Self::decodes) says so.
    #[cfg(feature = "sf3")]
    pub(crate) fn add(&mut self, sample: usize, header: &SampleHeader, stream: Option<&[u8]>) {
        let stored = self.place(sample, header, stream);
        self.stored.push(stored);
    }

    #[cfg(feature = "sf3")]
    fn place(
        &mut self,
        sample: usize,
        header: &SampleHeader,
        stream: Option<&[u8]>,
    ) -> Option<Stored> {
        let span = match header.source {
            SampleSource::Pcm(span) => return Some(Stored::pcm(span, self.pcm)),
            SampleSource::Compressed(span) => span,
        };
        if !plays(header) {
            let none = PcmSpan {
                start: 0,
                end: 0,
                loop_start: 0,
                loop_end: 0,
            };
            return Some(Stored::pcm(none, 0));
        }
        let view = match self.decoded.get(&bytes(span)) {
            Some(view) => view.clone(),
            None => match sf3::decode(stream) {
                Ok(values) => {
                    let view = self.pool.push_sample(&values, GUARD as usize);
                    self.decoded.insert(bytes(span), view.clone());
                    view
                }
                Err(fault) => {
                    self.unusable.push(UnusableSample { sample, fault });
                    return None;
                }
            },
        };
        // A stream of more than `u32::MAX` frames is longer than any loop point reaches.
        let frames = view.len() - GUARD as usize;
        Some(Stored {
            span: PcmSpan {
                start: 0,
                end: u32::try_from(frames).unwrap_or(u32::MAX),
                loop_start: span.decoded_loop_start,
                loop_end: span.decoded_loop_end,
            },
            view,
        })
    }
}

/// Whether a compressed sample can be played: one of an unknown type or in ROM plays nothing
/// (§5.4, §10.3).
#[cfg(feature = "sf3")]
pub(crate) fn plays(header: &SampleHeader) -> bool {
    header.kind.is_some_and(|kind| !kind.rom)
}

/// What tells one stream from another.
#[cfg(feature = "sf3")]
fn bytes(span: CompressedSpan) -> (u32, u32) {
    (span.first_byte, span.end_byte)
}
