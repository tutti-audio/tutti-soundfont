//! A bank made from a file's bytes, a step at a time.

use crate::bank::{Bank, BankError};
use crate::store::Store;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::fmt;
use core::ops::ControlFlow;
use tutti_soundfont_file::ParseError;
#[cfg(feature = "std")]
use {
    crate::streamed::{self, Residence, SourceError, Stream},
    std::io,
    tutti_audio_paging::StreamSettings,
    tutti_units::Semitones,
};
#[cfg(feature = "sf3")]
use {
    crate::{sf3, store},
    alloc::collections::BTreeSet,
    core::ops::Range,
    tutti_soundfont_file::{SampleHeader, SampleSource, Sf2},
};

/// Why a [`BankLoader`] cannot make its bank.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// The bytes are not a bank that can be read.
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// The file was read, and no bank can be made of it.
    #[error(transparent)]
    Bank(#[from] BankError),
    /// The source of a streamed load was not read.
    #[cfg(feature = "std")]
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[error("the bank's source was not read")]
    Source(#[source] SourceError),
}

/// Loads a [`Bank`] from a file's bytes a step at a time.
///
/// Use it to show a progress bar, or to stop halfway. It does nothing until you call it, and makes
/// the same bank as [`parse`](tutti_soundfont_file::parse) and [`Bank::new`].
///
/// It starts no thread. It allocates, so keep it off the audio thread.
///
/// # Examples
///
/// ```
/// use tutti_soundfont::BankLoader;
/// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
///
/// let mut loader = BankLoader::new(bytes);
/// while loader.step()?.is_continue() {
///     // Drop `loader` here to give up.
///     if let Some(samples) = loader.samples() {
///         println!("{} of {samples}", loader.samples_decoded());
///     }
/// }
/// let bank = loader.run()?; // already made, so this returns at once
/// assert_eq!(bank.presets().len(), 1);
/// # Ok::<(), tutti_soundfont::LoadError>(())
/// ```
///
/// # The steps
///
/// There is one step that reads the file, one that builds the presets and, with `sf3`, one for each
/// compressed stream to decode (or for each sample of one that cannot be decoded). The first and
/// last take a time that grows with the whole file.
pub struct BankLoader {
    bytes: Vec<u8>,
    state: State,
    samples: Option<usize>,
    samples_decoded: usize,
    /// How much of `work` is done.
    done: u64,
    /// The work of the whole load, about one unit for each byte read or gone through, and
    /// `DECODE_WORK` for each byte decoded. 0 while it is not known.
    work: u64,
    /// The source of a load that leaves the samples in it.
    #[cfg(feature = "std")]
    stream: Option<Stream>,
}

/// The work of decoding a byte of a compressed stream, where reading a byte is 1: decoding costs
/// far more than copying.
#[cfg(feature = "sf3")]
const DECODE_WORK: u64 = 64;

/// Where a load is.
enum State {
    /// The bytes have not been read.
    Unread,
    Reading(Box<Reading>),
    /// The starts of a streamed bank's samples are being read, a sample a step.
    #[cfg(feature = "std")]
    Residing(Box<Residence>),
    Loaded(Box<Bank>),
    Failed(LoadError),
}

/// A file that has been read, its samples being added to the store.
struct Reading {
    store: Store,
    #[cfg(feature = "sf3")]
    headers: Vec<SampleHeader>,
    /// Where the stream of each compressed sample is in the file's bytes, by sample index.
    #[cfg(feature = "sf3")]
    streams: Vec<Option<Range<usize>>>,
    /// The streams whose work is counted as done, by first byte and one past the last.
    #[cfg(feature = "sf3")]
    counted: BTreeSet<(usize, usize)>,
}

#[cfg(feature = "sf3")]
impl Reading {
    /// The number of the next sample to add.
    fn next(&self) -> usize {
        self.store.stored.len()
    }

    /// Adds the next sample and answers whether it is a compressed one that can be played.
    fn add(&mut self, bytes: &[u8]) -> bool {
        let sample = self.next();
        let header = &self.headers[sample];
        let stream = self.streams[sample]
            .clone()
            .and_then(|range| bytes.get(range));
        self.store.add(sample, header, stream);
        matches!(header.source, SampleSource::Compressed(_)) && store::plays(header)
    }

    /// The work of decoding the stream of sample `sample`, or 0 where it has none or its work
    /// has been taken.
    fn take_work(&mut self, sample: usize) -> u64 {
        match &self.streams[sample] {
            Some(range) if self.counted.insert((range.start, range.end)) => {
                DECODE_WORK * range.len() as u64
            }
            _ => 0,
        }
    }

    /// Adds the samples that need no decoding, up to the next that does, and answers how many
    /// of them are compressed ones.
    fn add_free(&mut self, bytes: &[u8]) -> usize {
        let mut compressed = 0;
        while let Some(header) = self.headers.get(self.next()) {
            if self.store.decodes(header) {
                break;
            }
            compressed += usize::from(self.add(bytes));
        }
        compressed
    }
}

/// Where `part`, a slice of `whole`, is in it.
#[cfg(feature = "sf3")]
fn range_in(whole: &[u8], part: &[u8]) -> Range<usize> {
    let start = part.as_ptr().addr() - whole.as_ptr().addr();
    start..start + part.len()
}

/// Where the stream of each compressed sample of `sf2` is in `bytes`, the file it was read
/// from.
#[cfg(feature = "sf3")]
fn streams(bytes: &[u8], sf2: &Sf2<'_>) -> Vec<Option<Range<usize>>> {
    sf2.samples()
        .iter()
        .map(|header| sf3::stream(sf2, header).map(|stream| range_in(bytes, stream)))
        .collect()
}

impl BankLoader {
    /// Creates a loader of the bank in `bytes`, a whole file. Nothing is read yet.
    ///
    /// See [`BankLoader`] for an example.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            state: State::Unread,
            samples: None,
            samples_decoded: 0,
            done: 0,
            work: 0,
            #[cfg(feature = "std")]
            stream: None,
        }
    }

    /// Creates a loader of a bank that plays from disk.
    ///
    /// The start of each sample stays in memory, as much as a note can need in `settings.lead` (how
    /// long a first page may take to arrive). The rest is read from `source` while notes play.
    /// `source` opens the file anew at each call, so that several threads can read at once. Nothing
    /// is read yet.
    ///
    /// A sample that paging would save nothing of stays whole. A version 3 bank with a compressed
    /// sample is read and decoded whole, as by [`new`](Self::new), and
    /// [`into_parts`](Self::into_parts) gives its bytes. A step reads the records, or one sample's
    /// start.
    ///
    /// A streamed bank sounds as a whole one does, except where a page is late.
    ///
    /// # Examples
    ///
    /// A file on disk, opened as often as needed:
    ///
    /// ```no_run
    /// use std::fs::File;
    /// use tutti_soundfont::{BankLoader, StreamSettings};
    ///
    /// fn load(path: std::path::PathBuf) -> Result<tutti_soundfont::Bank, tutti_soundfont::LoadError> {
    ///     BankLoader::streamed(move || File::open(&path), StreamSettings::default()).run()
    /// }
    /// ```
    ///
    /// For what to do with such a bank, see [`Bank::upcoming`].
    #[cfg(feature = "std")]
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[must_use]
    pub fn streamed<R>(
        source: impl Fn() -> io::Result<R> + Send + Sync + 'static,
        settings: StreamSettings,
    ) -> Self
    where
        R: io::Read + io::Seek + Send + 'static,
    {
        Self {
            stream: Some(Stream::new(source, settings)),
            ..Self::new(Vec::new())
        }
    }

    /// Tells a loader of a bank that plays from disk how far a pitch bend can go.
    ///
    /// The start of each sample that stays in memory is as long as a note bent that far needs.
    /// Without this it is the usual two semitones
    /// ([`ChannelSettings::DEFAULT`](tutti_midi_receiver::ChannelSettings::DEFAULT)). Give the
    /// widest range a note may have: an MPE controller bends each note by up to 48 semitones. A
    /// wider range keeps more in memory. A range given after the first step, or to a loader of
    /// [`new`](Self::new), changes nothing.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::fs::File;
    /// use tutti_soundfont::tutti_units::Semitones;
    /// use tutti_soundfont::{BankLoader, StreamSettings};
    ///
    /// let open = || File::open("bank.sf2");
    /// let bank = BankLoader::streamed(open, StreamSettings::default())
    ///     .with_pitch_bend_sensitivity(Semitones::new(48.0))
    ///     .run()?;
    /// # Ok::<(), tutti_soundfont::LoadError>(())
    /// ```
    #[cfg(feature = "std")]
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[must_use]
    pub fn with_pitch_bend_sensitivity(mut self, range: Semitones) -> Self {
        if let Some(stream) = &mut self.stream {
            stream.bend = Some(range);
        }
        self
    }

    /// Returns how many compressed samples there are to decode, or `None` before the file is read.
    ///
    /// Samples of an unknown type or in ROM are not among them. A bank that is not compressed has
    /// none.
    #[must_use]
    pub const fn samples(&self) -> Option<usize> {
        self.samples
    }

    /// Returns how many of the [`samples`](Self::samples) have been decoded.
    ///
    /// One that cannot be decoded counts too, and so does one that shares an earlier one's stream.
    #[must_use]
    pub const fn samples_decoded(&self) -> usize {
        self.samples_decoded
    }

    /// Returns how much of the load is done, from 0 to 1, for a progress bar.
    ///
    /// It is roughly in proportion to the work: a step that decodes a longer stream, or reads
    /// more of a sample, adds more. It never goes back, not even at an error, and is 1 once the
    /// bank is made. A loader of a bank that plays from disk stays at 0 until it has read the
    /// records.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont::BankLoader;
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    ///
    /// let mut loader = BankLoader::new(bytes);
    /// assert_eq!(loader.progress(), 0.0);
    /// while loader.step()?.is_continue() {
    ///     assert!(loader.progress() < 1.0);
    /// }
    /// assert_eq!(loader.progress(), 1.0);
    /// # Ok::<(), tutti_soundfont::LoadError>(())
    /// ```
    #[must_use]
    pub fn progress(&self) -> f32 {
        if matches!(self.state, State::Loaded(_)) {
            1.0
        } else if self.work == 0 {
            0.0
        } else {
            (self.done as f64 / self.work as f64) as f32
        }
    }

    /// Does one part of the load: reads the file, decodes one compressed stream, or builds the
    /// presets.
    ///
    /// [`ControlFlow::Break`] means the bank is made, and every later call says so again. Samples
    /// that share a stream share its step, unless it cannot be decoded: each then takes a step of
    /// its own.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError`]: a [`ParseError`] from the step that reads the file, or a
    /// [`BankError`] as from [`Bank::new`]. Every later call returns the same error. A compressed
    /// sample that cannot be decoded is no error; the bank lists it.
    ///
    /// # Examples
    ///
    /// See [`BankLoader`] for an example.
    pub fn step(&mut self) -> Result<ControlFlow<()>, LoadError> {
        let step = match &mut self.state {
            State::Loaded(_) => return Ok(ControlFlow::Break(())),
            State::Failed(error) => return Err(error.clone()),
            #[cfg(feature = "std")]
            State::Unread if self.stream.is_some() => self.open(),
            State::Unread => self.read(),
            #[cfg(feature = "std")]
            State::Residing(residence) => match residence.step() {
                Ok(Some(bank)) => {
                    self.state = State::Loaded(Box::new(bank));
                    Ok(())
                }
                Ok(None) => {
                    (self.done, self.work) = residence.work();
                    Ok(())
                }
                Err(error) => Err(LoadError::Source(SourceError::new(error))),
            },
            #[cfg(feature = "sf3")]
            State::Reading(reading) if reading.next() < reading.headers.len() => {
                self.done += reading.take_work(reading.next());
                self.samples_decoded += usize::from(reading.add(&self.bytes));
                self.samples_decoded += reading.add_free(&self.bytes);
                Ok(())
            }
            State::Reading(_) => self.build(),
        };
        match step {
            Ok(()) if matches!(self.state, State::Loaded(_)) => Ok(ControlFlow::Break(())),
            Ok(()) => Ok(ControlFlow::Continue(())),
            Err(error) => {
                self.state = State::Failed(error.clone());
                Err(error)
            }
        }
    }

    /// Does all the steps left and returns the bank.
    ///
    /// # Errors
    ///
    /// Returns a [`LoadError`] as [`step`](Self::step) does.
    ///
    /// # Examples
    ///
    /// See [`BankLoader`] for an example.
    pub fn run(mut self) -> Result<Bank, LoadError> {
        loop {
            if self.step()?.is_break()
                && let State::Loaded(bank) = self.state
            {
                return Ok(*bank);
            }
        }
    }

    /// Returns the bank and the file's bytes.
    ///
    /// The bank is `None` unless a step has returned [`ControlFlow::Break`].
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont::BankLoader;
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// # let length = bytes.len();
    ///
    /// let mut loader = BankLoader::new(bytes);
    /// while loader.step()?.is_continue() {}
    /// let (bank, bytes) = loader.into_parts();
    /// assert!(bank.is_some());
    /// assert_eq!(bytes.len(), length);
    /// # Ok::<(), tutti_soundfont::LoadError>(())
    /// ```
    #[must_use]
    pub fn into_parts(self) -> (Option<Bank>, Vec<u8>) {
        let bank = match self.state {
            State::Loaded(bank) => Some(*bank),
            _ => None,
        };
        (bank, self.bytes)
    }

    /// Reads the records of a streamed bank. A bank with a compressed sample is read whole
    /// instead, and goes on as one that is not streamed.
    #[cfg(feature = "std")]
    fn open(&mut self) -> Result<(), LoadError> {
        let Some(stream) = self.stream.take() else {
            return Ok(());
        };
        match streamed::open(stream)? {
            streamed::Opened::Paged(residence) => {
                self.samples = Some(0);
                (self.done, self.work) = residence.work();
                self.state = State::Residing(residence);
            }
            streamed::Opened::Whole(bytes) => self.bytes = bytes,
        }
        Ok(())
    }

    /// Reads the file and makes its store.
    fn read(&mut self) -> Result<(), LoadError> {
        let sf2 = tutti_soundfont_file::parse(&self.bytes)?;
        #[cfg_attr(feature = "sf3", allow(unused_mut))]
        let mut store = Store::new(&sf2)?;
        // Reading goes through the whole file, and building through all of it but the points.
        let read = self.bytes.len() as u64;
        let points = 2 * sf2.sample_data().frames().get() as u64;
        self.done = read;
        self.work = read + read.saturating_sub(points);
        #[cfg(not(feature = "sf3"))]
        {
            // `Store::new` refused a compressed sample, so none takes a step of its own.
            for (sample, header) in sf2.samples().iter().enumerate() {
                store.add(sample, header);
            }
            self.samples = Some(0);
            self.state = State::Reading(Box::new(Reading { store }));
        }
        #[cfg(feature = "sf3")]
        {
            let mut reading = Reading {
                store,
                headers: sf2.samples().to_vec(),
                streams: streams(&self.bytes, &sf2),
                counted: BTreeSet::new(),
            };
            let compressed = reading.headers.iter().filter(|header| {
                matches!(header.source, SampleSource::Compressed(_)) && store::plays(header)
            });
            self.samples = Some(compressed.count());
            let decoded: BTreeSet<_> = reading
                .headers
                .iter()
                .zip(&reading.streams)
                .filter(|(header, _)| store::plays(header))
                .filter_map(|(_, stream)| stream.as_ref())
                .map(|range| (range.start, range.end))
                .collect();
            self.work += decoded
                .iter()
                .map(|(start, end)| DECODE_WORK * (end - start) as u64)
                .sum::<u64>();
            self.samples_decoded = reading.add_free(&self.bytes);
            self.state = State::Reading(Box::new(reading));
        }
        Ok(())
    }

    /// Builds the presets over the samples stored.
    fn build(&mut self) -> Result<(), LoadError> {
        // Read again, since the model borrows the bytes and so is not kept between steps.
        let sf2 = tutti_soundfont_file::parse(&self.bytes)?;
        let State::Reading(reading) = core::mem::replace(&mut self.state, State::Unread) else {
            return Ok(());
        };
        let bank = Bank::assemble(&sf2, reading.store)?;
        self.state = State::Loaded(Box::new(bank));
        Ok(())
    }
}

impl fmt::Debug for BankLoader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BankLoader")
            .field("bytes", &self.bytes.len())
            .field("samples", &self.samples)
            .field("samples_decoded", &self.samples_decoded)
            .field("loaded", &matches!(self.state, State::Loaded(_)))
            .finish_non_exhaustive()
    }
}
