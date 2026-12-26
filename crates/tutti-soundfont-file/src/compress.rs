//! Encoding a sample as Ogg Vorbis, for a version 3 bank.

use crate::content::{Pcm, Runs, SampleHz};
use crate::stream::Stream;
use alloc::sync::Arc;
use alloc::vec::Vec;
use tutti_buffers::AudioBuf;
use tutti_units::SampleRate;
use tutti_vorbis::Quality;

/// The value of a 16-bit point at full scale, and of a 24-bit one. Each point of either width
/// divided by it is an `f32` exactly, from -1 to 1.
const SHORT_SCALE: f32 = 32_768.0;
const WIDE_SCALE: f32 = 8_388_608.0;

impl Pcm {
    /// Encodes the sample at `quality` as a mono Ogg Vorbis [`Stream`], with this sample's loop.
    ///
    /// Put it in [`Content::Stream`](crate::Content::Stream) to have a bank write it compressed.
    /// `rate` is the sample's, which the encoder uses to choose what may be lost.
    ///
    /// Set the loop with [`looped`](Self::looped) first, since a stream's audio cannot be changed.
    ///
    /// # What is lost
    ///
    /// The stream decodes to as many points as were encoded, close to them but not equal. So the
    /// points around the two ends of the loop are no longer identical (§6.3), and the step across
    /// the loop can be heard as a click. It tends to grow as `quality` falls. For a low tone, whose
    /// own steps are small, it can be several times the largest of them even at the default
    /// quality.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{Pcm, Quality, SampleHz};
    ///
    /// let points: Vec<i16> = (0..4410).map(|n| if n % 100 < 50 { 8000 } else { -8000 }).collect();
    /// let pcm = Pcm::new(points)?.looped(100..4300)?;
    /// let stream = pcm.compress(SampleHz::new(44_100).unwrap(), Quality::default());
    ///
    /// assert!(stream.bytes().starts_with(b"OggS"));
    /// assert_eq!(stream.length(), 4410);
    /// assert_eq!(stream.loop_range(), 100..4300);
    /// # Ok::<(), tutti_soundfont_file::SampleFault>(())
    /// ```
    #[must_use]
    #[cfg_attr(docsrs, doc(cfg(feature = "sf3")))]
    pub fn compress(&self, rate: SampleHz, quality: Quality) -> Stream {
        let values: Vec<f32> = match self.runs() {
            Runs::Short(runs) => {
                let points = runs.into_iter().flatten();
                points.map(|&p| f32::from(p) / SHORT_SCALE).collect()
            }
            Runs::Wide(runs) => {
                let points = runs.into_iter().flatten();
                points.map(|p| p.get() as f32 / WIDE_SCALE).collect()
            }
        };
        let bytes: Arc<[u8]> = encode(&values, rate, quality).into();
        let size = bytes.len();
        Stream::view(bytes, 0, size, self.length(), self.loop_range())
    }
}

/// The Ogg Vorbis file of the mono `values`, each from -1 to 1.
fn encode(values: &[f32], rate: SampleHz, quality: Quality) -> Vec<u8> {
    // The encoder refuses a rate that is not a whole number of hertz, channels it has no order
    // for and a value past 1024, and none of the three can be given here.
    let rate = SampleRate::from_hz(rate.get()).expect("400 to 50,000 Hz is a rate");
    tutti_vorbis::encode(&AudioBuf::from_mono(rate, values), quality)
        .expect("a mono buffer at a whole rate of values from -1 to 1 is encoded")
}
