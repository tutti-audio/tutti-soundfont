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
    tutti_dsp_paging::StreamSettings,
};
#[cfg(feature = "sf3")]
use {
    crate::{sf3, store},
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

/// A [`Bank`] being made from a file's bytes a step at a time: a value that does nothing until
/// the app runs it. It owns the bytes, and makes the bank that
/// [`parse`](tutti_soundfont_file::parse) and [`Bank::new`] make of them.
///
/// [`run`](Self::run) does all of it. To show progress, or to give up, call
/// [`step`](Self::step) instead, read [`samples_decoded`](Self::samples_decoded) against
/// [`samples`](Self::samples), and drop the loader to stop. Once a step has answered
/// [`ControlFlow::Break`], `run` gives the bank at once, and
/// [`into_parts`](Self::into_parts) gives it with the bytes.
///
/// The steps are: one that reads the file; with the `sf3` feature, one for each compressed
/// stream to decode, or for each sample of one that cannot be decoded; and one that builds the presets. The first and the last take a time that
/// grows with the whole file.
///
/// It starts no thread. It allocates, so it does not belong on the audio thread.
///
/// ```
/// use tutti_soundfont::BankLoader;
/// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
///
/// let mut loader = BankLoader::new(bytes);
/// while loader.step()?.is_continue() {
///     if let Some(samples) = loader.samples() {
///         println!("{} of {samples}", loader.samples_decoded());
///     }
/// }
/// let bank = loader.run()?;
/// println!("{} presets", bank.presets().len());
/// # Ok::<(), tutti_soundfont::LoadError>(())
/// ```
pub struct BankLoader {
    bytes: Vec<u8>,
    state: State,
    samples: Option<usize>,
    samples_decoded: usize,
    /// The source of a load that leaves the samples in it.
    #[cfg(feature = "std")]
    stream: Option<Stream>,
}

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
    /// Creates a loader of the bank in `bytes`, the whole of a file. Nothing is read yet.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            state: State::Unread,
            samples: None,
            samples_decoded: 0,
            #[cfg(feature = "std")]
            stream: None,
        }
    }

    /// Creates a loader of a streamed bank: the start of each sample stays in memory, as much as
    /// a note can need in `settings.lead`, and the bank keeps `source` to read the rest from
    /// while it plays ([`Bank::open_sample`]). `source` opens the file again at each call, so
    /// that threads can read it at once. Nothing is read yet.
    ///
    /// A sample that paging would save nothing of is kept whole. A version 3 bank with a
    /// compressed sample is read and decoded whole, as [`new`](Self::new) does it: it is not
    /// streamed, and [`into_parts`](Self::into_parts) gives the bytes. A streamed bank is made of
    /// the same records as a whole one and sounds as it does, but for a page that is late.
    ///
    /// A step reads the records, or one sample's start.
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

    /// Returns the number of compressed samples there are to decode, those of an unknown type
    /// or in ROM not among them: `None` until a step has read the file. A bank that is not
    /// compressed has none.
    #[must_use]
    pub const fn samples(&self) -> Option<usize> {
        self.samples
    }

    /// Returns how many of the [`samples`](Self::samples) have been decoded. One that cannot be
    /// decoded counts too, and so does one that shares the stream of an earlier one.
    #[must_use]
    pub const fn samples_decoded(&self) -> usize {
        self.samples_decoded
    }

    /// Does one bounded part of the load: reads the file, or decodes one compressed stream, or
    /// builds the presets. Samples that share a stream share its step, unless it cannot be decoded:
    /// each then takes a step of its own. [`ControlFlow::Break`] says the bank is made, and every later call
    /// says the same.
    ///
    /// # Errors
    ///
    /// [`LoadError`]: [`ParseError`] from the step that reads the file, and [`BankError`] as
    /// [`Bank::new`] gives it. Every later call gives the same error. A compressed sample that
    /// cannot be decoded is no error: the bank lists it, as for [`Bank::new`].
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
                Ok(None) => Ok(()),
                Err(error) => Err(LoadError::Source(SourceError::new(error))),
            },
            #[cfg(feature = "sf3")]
            State::Reading(reading) if reading.next() < reading.headers.len() => {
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

    /// Loads all that is left and returns the bank.
    ///
    /// # Errors
    ///
    /// [`LoadError`], as [`step`](Self::step) gives it.
    pub fn run(mut self) -> Result<Bank, LoadError> {
        loop {
            if self.step()?.is_break()
                && let State::Loaded(bank) = self.state
            {
                return Ok(*bank);
            }
        }
    }

    /// Returns the bank, `None` unless a step has answered [`ControlFlow::Break`], with the
    /// file's bytes.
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
            };
            let compressed = reading.headers.iter().filter(|header| {
                matches!(header.source, SampleSource::Compressed(_)) && store::plays(header)
            });
            self.samples = Some(compressed.count());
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
