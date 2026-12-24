//! The compressed samples of a version 3 bank, decoded into the pool.

use crate::pool::{GUARD, Pool, Stored};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use tutti_soundfont_file::{CompressedSpan, PcmSpan, SampleData, SampleSource, Sf2};
use tutti_vorbis::DecodeError;

/// A compressed sample that cannot play, from
/// [`Bank::unusable_samples`](crate::Bank::unusable_samples).
#[derive(Debug, thiserror::Error)]
#[error("sample {sample} is unusable")]
pub struct UnusableSample {
    /// The sample's position in the model's samples.
    pub sample: usize,
    /// Why.
    #[source]
    pub fault: SampleFault,
}

/// Why a compressed sample cannot play.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SampleFault {
    /// The header's byte range is empty or outside the sample data.
    #[error("its byte range is empty or outside the sample data")]
    NoStream,
    /// The bytes are not an Ogg Vorbis stream that decodes to its end.
    #[error("its stream cannot be decoded")]
    Decode(#[source] DecodeError),
    /// The stream is not mono.
    #[error("its stream has {0} channels, and a sample has one")]
    Channels(usize),
}

/// The values of the mono stream of the sample at `span`.
fn decode(data: SampleData<'_>, span: CompressedSpan) -> Result<Vec<f32>, SampleFault> {
    let stream = data.stream(span).ok_or(SampleFault::NoStream)?;
    let audio = tutti_vorbis::decode(stream).map_err(SampleFault::Decode)?;
    let channels = audio.channels().count();
    match audio.as_planes().get_plane(0) {
        Some(values) if channels == 1 => Ok(values.to_vec()),
        _ => Err(SampleFault::Channels(channels)),
    }
}

/// The pool of `sf2`: `smpl`, then each compressed sample decoded. With it, where each sample
/// is, by index (`None` for an unusable one), and why each unusable one is.
pub(crate) fn store(sf2: &Sf2<'_>) -> (Pool, Vec<Option<Stored>>, Vec<UnusableSample>) {
    let mut pool = Pool::new(sf2.sample_data());
    // A view of `smpl` ends with it, not in what is decoded after it.
    let pcm = pool.len();
    // The points each byte range decoded to, so that a stream is decoded and kept once.
    let mut decoded = BTreeMap::new();
    let mut unusable = Vec::new();
    let stored = sf2
        .samples()
        .iter()
        .enumerate()
        .map(|(sample, header)| {
            let span = match header.source {
                SampleSource::Pcm(span) => return Some(Stored::pcm(span, pcm)),
                SampleSource::Compressed(span) => span,
            };
            // A sample of an unknown type or in ROM plays nothing (§5.4, §10.3).
            if header.kind.is_none_or(|kind| kind.rom) {
                let none = PcmSpan {
                    start: 0,
                    end: 0,
                    loop_start: 0,
                    loop_end: 0,
                };
                return Some(Stored::pcm(none, 0));
            }
            let bytes = (span.first_byte, span.end_byte);
            let at = decoded.get(&bytes).cloned();
            let view = match at {
                Some(view) => view,
                None => match decode(sf2.sample_data(), span) {
                    Ok(values) => {
                        let view = pool.push_sample(&values, GUARD as usize);
                        decoded.insert(bytes, view.clone());
                        view
                    }
                    Err(fault) => {
                        unusable.push(UnusableSample { sample, fault });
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
        })
        .collect();
    pool.shrink();
    (pool, stored, unusable)
}
