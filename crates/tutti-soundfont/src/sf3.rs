//! The compressed samples of a version 3 bank, decoded into the pool.

use alloc::vec::Vec;
use tutti_buffers::InterleavedMut;
use tutti_soundfont_file::{SampleHeader, SampleSource, Sf2};
use tutti_units::SampleRate;
use tutti_vorbis::{DecodeError, Decoder, SliceReader};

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
    /// The bytes are not Ogg Vorbis streams that decode to their end.
    #[error("its stream cannot be decoded")]
    Decode(#[source] DecodeError),
    /// The stream is not mono.
    #[error("its stream has {0} channels, and a sample has one")]
    Channels(usize),
    /// A later stream of the chain has another sample rate than the first, and a sample has one.
    #[error("a later stream of it is at {} Hz, after {} Hz", later.get(), first.get())]
    PartRate {
        /// The rate of the first stream.
        first: SampleRate,
        /// The rate of the later one.
        later: SampleRate,
    },
}

/// The frames to decode at a time.
const BLOCK: usize = 4096;

/// The bytes of the compressed sample `header` names, `None` where it names none.
pub(crate) fn stream<'a>(sf2: &Sf2<'a>, header: &SampleHeader) -> Option<&'a [u8]> {
    match header.source {
        SampleSource::Compressed(span) => sf2.sample_data().stream(span),
        SampleSource::Pcm(_) => None,
    }
}

/// The values of the sample whose bytes are `stream`: those of its mono stream, and of each
/// stream chained after it (RFC 3533 §4, Vorbis I §A.1.1), one after the other.
pub(crate) fn decode(stream: Option<&[u8]>) -> Result<Vec<f32>, SampleFault> {
    let stream = stream.ok_or(SampleFault::NoStream)?;
    let mut decoder = Decoder::new(SliceReader::new(stream)).map_err(SampleFault::Decode)?;
    let rate = decoder.spec().sample_rate;
    let mut values = Vec::new();
    loop {
        let spec = decoder.spec();
        let channels = spec.channels.channels().count();
        if channels != 1 {
            return Err(SampleFault::Channels(channels));
        }
        if spec.sample_rate != rate {
            return Err(SampleFault::PartRate {
                first: rate,
                later: spec.sample_rate,
            });
        }
        loop {
            let at = values.len();
            let position = decoder.position().get();
            values.resize(at + BLOCK, 0.0);
            let result = decoder.decode(InterleavedMut::mono(&mut values[at..]));
            // A part that ends within the block leaves frames in it beside the error.
            let frames = (decoder.position().get() - position) as usize;
            values.truncate(at + frames);
            match result {
                Ok(_) if frames == 0 => return Ok(values),
                Ok(_) => {}
                Err(DecodeError::PartEnd) => break,
                Err(error) => return Err(SampleFault::Decode(error)),
            }
        }
        if !decoder.next_part().map_err(SampleFault::Decode)? {
            return Ok(values);
        }
    }
}
