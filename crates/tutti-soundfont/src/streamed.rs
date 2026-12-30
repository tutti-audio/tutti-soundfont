//! A streamed bank: the starts of its samples in memory, and the rest read from the bank's source
//! while it plays.

use crate::bank::{Bank, Data, Source};
use crate::loader::LoadError;
use crate::pool::{SamplePoints, Spans, Stored};
use crate::resident::{self, Planned};
use crate::resolve::Model;
use crate::voice::Playhead;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::ops::Range;
use std::io::{self, Read, Seek, SeekFrom};
use tutti_audio_paging::{AnyPage, PagedSample, SampleId, StreamSettings, WindowFilling};
use tutti_buffers::{ChannelCount, I24, SampleFormat};
use tutti_dsp_sample::{Interpolation, SampleReader, TouchedSpans};
use tutti_soundfont_file::{Name, ReadError, Records, SampleDataAt, SampleSource};
use tutti_units::Semitones;
use tutti_units::{Real, Samples};

/// A reader of a bank's file that any thread may have.
pub trait ReadSeek: Read + Seek + Send {}

impl<T: Read + Seek + Send + ?Sized> ReadSeek for T {}

/// Opens a bank's file again.
type Open = Arc<dyn Fn() -> io::Result<Box<dyn ReadSeek>> + Send + Sync>;

/// The source of a streamed load, and what is asked of it.
pub(crate) struct Stream {
    settings: StreamSettings,
    open: Open,
    /// The pitch bend range the heads are planned for; `None` for the usual one.
    pub(crate) bend: Option<Semitones>,
}

impl Stream {
    pub(crate) fn new<R: Read + Seek + Send + 'static>(
        source: impl Fn() -> io::Result<R> + Send + Sync + 'static,
        settings: StreamSettings,
    ) -> Self {
        let open: Open = Arc::new(move || Ok(Box::new(source()?) as Box<dyn ReadSeek>));
        Self {
            settings,
            open,
            bend: None,
        }
    }
}

/// An error from the source of a streamed bank.
///
/// Two are equal when their kinds are.
#[derive(Debug, Clone)]
pub struct SourceError(Arc<io::Error>);

impl SourceError {
    pub(crate) fn new(error: io::Error) -> Self {
        Self(Arc::new(error))
    }

    /// The kind of the error.
    #[must_use]
    pub fn kind(&self) -> io::ErrorKind {
        self.0.kind()
    }
}

impl PartialEq for SourceError {
    fn eq(&self, other: &Self) -> bool {
        self.kind() == other.kind()
    }
}

impl Eq for SourceError {}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl core::error::Error for SourceError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        self.0.source()
    }
}

/// Why [`Bank::open_sample`] gives no file, or [`SampleFile::fill`] no points.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenSampleError {
    /// The bank pages no such sample: it is another bank's, or the sample is whole.
    #[error("the bank pages no such sample")]
    NotPaged,
    /// The file is not the one that was loaded: its length in bytes differs.
    #[error("the file is not the one that was loaded")]
    Changed,
    /// The source did not open the file, or the file was not read.
    #[error("the bank's source was not read")]
    Io(#[from] io::Error),
}

/// The points of one sample that stay in memory, in the format the file has them in.
#[derive(Debug)]
pub(crate) enum Frames {
    Short(Spans<i16>),
    Wide(Spans<I24>),
}

impl Frames {
    fn format(&self) -> SampleFormat {
        match self {
            Self::Short(_) => SampleFormat::I16,
            Self::Wide(_) => SampleFormat::I24,
        }
    }

    fn length(&self) -> usize {
        match self {
            Self::Short(spans) => spans.length,
            Self::Wide(spans) => spans.length,
        }
    }

    fn all(&self) -> Option<SamplePoints<'_>> {
        match self {
            Self::Short(spans) => spans.all().map(SamplePoints::Short),
            Self::Wide(spans) => spans.all().map(SamplePoints::Wide),
        }
    }

    fn bytes(&self) -> usize {
        fn points<S>(spans: &Spans<S>) -> usize {
            spans.spans.iter().map(|(_, points)| points.len()).sum()
        }
        match self {
            Self::Short(spans) => points(spans) * size_of::<i16>(),
            Self::Wide(spans) => points(spans) * size_of::<I24>(),
        }
    }
}

/// One sample of a streamed bank.
#[derive(Debug)]
struct Kept {
    name: Name,
    /// Where it is in the points of the file.
    view: Range<usize>,
    frames: Frames,
    /// The points in memory.
    resident: Vec<Range<Samples>>,
}

/// What a streamed bank keeps of its file.
pub(crate) struct Streamed {
    settings: StreamSettings,
    open: Open,
    /// The bytes of the file.
    file_len: u64,
    at: SampleDataAt,
    /// By the sample's index, `None` for one that no region plays.
    samples: Vec<Option<Kept>>,
}

impl fmt::Debug for Streamed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Streamed")
            .field("settings", &self.settings)
            .field("samples", &self.samples.len())
            .finish_non_exhaustive()
    }
}

impl Streamed {
    /// What the voices read `sample` from.
    #[inline]
    pub(crate) fn source(&self, sample: SampleId) -> Source<'_> {
        match self.samples.get(sample.sample as usize) {
            Some(Some(kept)) => kept
                .frames
                .all()
                .map_or(Source::Paged(sample, &kept.frames), Source::Points),
            // Every layer's sample is read before the bank is made.
            _ => Source::Points(SamplePoints::Short(&[])),
        }
    }
}

/// What the first step of a streamed load came to.
pub(crate) enum Opened {
    /// The records are read, and the starts of the samples are to be.
    Paged(Box<Residence>),
    /// The bank has compressed samples, and here are the bytes of all its file.
    Whole(Vec<u8>),
}

/// A streamed bank whose samples' starts are being read.
pub(crate) struct Residence {
    bank: Option<Bank>,
    reader: Box<dyn ReadSeek>,
    /// What is still to be read, the last first.
    todo: Vec<(usize, Name, Planned)>,
    /// The bytes read, those of the records among them, and the bytes there are to read.
    done: u64,
    work: u64,
}

/// Reads the records of `stream`'s file and lays its presets.
pub(crate) fn open(stream: Stream) -> Result<Opened, LoadError> {
    let source = |error| LoadError::Source(SourceError::new(error));
    let mut reader = (stream.open)().map_err(source)?;
    let records = Records::read(&mut reader).map_err(|error| match error {
        ReadError::Parse(error) => LoadError::Parse(error),
        ReadError::Io(error) => source(error),
        error => source(io::Error::other(error)),
    })?;
    let compressed = |header: &tutti_soundfont_file::SampleHeader| {
        matches!(header.source, SampleSource::Compressed(_))
    };
    if records.samples().iter().any(compressed) {
        let mut bytes = Vec::new();
        reader.seek(SeekFrom::Start(0)).map_err(source)?;
        reader.read_to_end(&mut bytes).map_err(source)?;
        return Ok(Opened::Whole(bytes));
    }
    let at = records.sample_data();
    let stored: Vec<_> = records
        .samples()
        .iter()
        .map(|header| match header.source {
            SampleSource::Pcm(span) => Some(Stored::pcm(span, at.points.get())),
            SampleSource::Compressed(_) => None,
        })
        .collect();
    let model = Model {
        instruments: records.instruments(),
        samples: records.samples(),
    };
    let laid = Bank::lay(model, records.presets(), &stored)?;
    let file_len = reader.seek(SeekFrom::End(0)).map_err(source)?;
    let streamed = Streamed {
        settings: stream.settings,
        open: stream.open,
        file_len,
        at,
        samples: records.samples().iter().map(|_| None).collect(),
    };
    let bank = Bank::from_laid(
        Data::Streamed(Box::new(streamed)),
        laid,
        #[cfg(feature = "sf3")]
        Vec::new(),
    );
    let format = if at.sm24.is_some() {
        SampleFormat::I24
    } else {
        SampleFormat::I16
    };
    let todo: Vec<_> = resident::plan(&bank.regions, format, stream.settings.lead, stream.bend)
        .into_iter()
        .rev()
        .map(|(sample, planned)| (sample, records.samples()[sample].name, planned))
        .collect();
    let records_len = file_len.saturating_sub(at.points.get() as u64 * point_len(at));
    let starts: u64 = todo
        .iter()
        .map(|(_, _, planned)| stays(planned) * point_len(at))
        .sum();
    Ok(Opened::Paged(Box::new(Residence {
        bank: Some(bank),
        reader,
        todo,
        done: records_len,
        work: records_len + starts,
    })))
}

impl Residence {
    /// How much of the load is done, and the whole of it, in bytes.
    pub(crate) fn work(&self) -> (u64, u64) {
        (self.done, self.work)
    }

    /// Reads the start of one sample, and gives the bank once there is none left to read.
    pub(crate) fn step(&mut self) -> io::Result<Option<Bank>> {
        let Some(Bank {
            data: Data::Streamed(streamed),
            ..
        }) = &mut self.bank
        else {
            return Ok(None);
        };
        if let Some((sample, name, planned)) = self.todo.last() {
            let at = streamed.at;
            let mut scratch = Vec::new();
            let length = planned.view.len();
            let frames = if at.sm24.is_some() {
                let mut spans = Vec::with_capacity(planned.spans.len());
                for span in &planned.spans {
                    let mut points = vec![I24::default(); span.len()];
                    let from = planned.view.start + span.start;
                    whole(
                        wide_points(&mut self.reader, at, from, &mut points, &mut scratch)?,
                        span.len(),
                    )?;
                    spans.push((span.start, points.into_boxed_slice()));
                }
                Frames::Wide(Spans { length, spans })
            } else {
                let mut spans = Vec::with_capacity(planned.spans.len());
                for span in &planned.spans {
                    let mut points = vec![0_i16; span.len()];
                    let from = planned.view.start + span.start;
                    whole(
                        short_points(&mut self.reader, at, from, &mut points, &mut scratch)?,
                        span.len(),
                    )?;
                    spans.push((span.start, points.into_boxed_slice()));
                }
                Frames::Short(Spans { length, spans })
            };
            let resident = planned
                .spans
                .iter()
                .map(|span| Samples::new(span.start)..Samples::new(span.end))
                .collect();
            if let Some(slot) = streamed.samples.get_mut(*sample) {
                *slot = Some(Kept {
                    name: *name,
                    view: planned.view.clone(),
                    frames,
                    resident,
                });
            }
            self.done += stays(planned) * point_len(at);
            self.todo.pop();
        }
        Ok(if self.todo.is_empty() {
            self.bank.take()
        } else {
            None
        })
    }
}

/// The bytes a point takes in the file.
fn point_len(at: SampleDataAt) -> u64 {
    if at.sm24.is_some() { 3 } else { 2 }
}

/// The points of a sample that stay in memory.
fn stays(planned: &Planned) -> u64 {
    planned.spans.iter().map(|span| span.len() as u64).sum()
}

/// An error unless `read` points are the `wanted` ones.
fn whole(read: usize, wanted: usize) -> io::Result<()> {
    if read == wanted {
        Ok(())
    } else {
        Err(io::ErrorKind::UnexpectedEof.into())
    }
}

/// Reads up to `len` bytes from byte `at` into `into`, which is emptied first.
fn bytes_at(
    reader: &mut Box<dyn ReadSeek>,
    at: u64,
    len: usize,
    into: &mut Vec<u8>,
) -> io::Result<()> {
    reader.seek(SeekFrom::Start(at))?;
    into.clear();
    reader.take(len as u64).read_to_end(into)?;
    Ok(())
}

/// Reads the 16-bit points from point `from` of the sample data into `out`, and returns how many
/// the file has.
fn short_points(
    reader: &mut Box<dyn ReadSeek>,
    at: SampleDataAt,
    from: usize,
    out: &mut [i16],
    scratch: &mut Vec<u8>,
) -> io::Result<usize> {
    bytes_at(reader, at.smpl + 2 * from as u64, 2 * out.len(), scratch)?;
    let (points, _) = scratch.as_chunks::<2>();
    for (out, &point) in out.iter_mut().zip(points) {
        *out = i16::from_le_bytes(point);
    }
    Ok(points.len().min(out.len()))
}

/// [`short_points`] of 24-bit points: two reads, of `smpl` and of `sm24`, joined (§6.2).
fn wide_points(
    reader: &mut Box<dyn ReadSeek>,
    at: SampleDataAt,
    from: usize,
    out: &mut [I24],
    scratch: &mut Vec<u8>,
) -> io::Result<usize> {
    let Some(sm24) = at.sm24 else {
        return Ok(0);
    };
    let mut low = Vec::with_capacity(out.len());
    bytes_at(reader, sm24 + from as u64, out.len(), &mut low)?;
    bytes_at(reader, at.smpl + 2 * from as u64, 2 * out.len(), scratch)?;
    let (points, _) = scratch.as_chunks::<2>();
    let mut read = 0;
    for ((out, &[mid, high]), &low) in out.iter_mut().zip(points).zip(&low) {
        *out = I24::from_le_bytes([low, mid, high]);
        read += 1;
    }
    Ok(read)
}

/// One sample of a streamed bank, open for reading its pages.
///
/// [`Bank::open_sample`] gives it. Open one for each sample you are loading, on the thread that
/// loads. See [`Bank::upcoming`] for an example.
pub struct SampleFile {
    reader: Box<dyn ReadSeek>,
    at: SampleDataAt,
    view: Range<usize>,
    format: SampleFormat,
    scratch: Vec<u8>,
}

impl fmt::Debug for SampleFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SampleFile")
            .field("format", &self.format)
            .field("frames", &self.view.len())
            .finish_non_exhaustive()
    }
}

impl SampleFile {
    /// Returns the format [`fill`](Self::fill) writes: `i16` or [`I24`].
    #[must_use]
    pub fn format(&self) -> SampleFormat {
        self.format
    }

    /// Returns how many points the sample has.
    #[must_use]
    pub fn frames(&self) -> Samples {
        Samples::new(self.view.len())
    }

    /// Writes the points from `from` into `page`, and returns how many it wrote.
    ///
    /// It writes as many as the page has room for and the sample has, and fewer where the file ends
    /// early.
    ///
    /// # Errors
    ///
    /// Returns [`OpenSampleError::Io`] if the file cannot be read, and
    /// [`OpenSampleError::NotPaged`] for a page of another format. Cancel the page then.
    ///
    /// # Examples
    ///
    /// See [`Bank::upcoming`] for an example.
    pub fn fill(
        &mut self,
        from: Samples,
        page: &mut WindowFilling<'_>,
    ) -> Result<Samples, OpenSampleError> {
        let from = from.get().min(self.view.len());
        let left = self.view.len() - from;
        let at = self.view.start + from;
        let read = match self.format {
            SampleFormat::I24 => {
                let plane = page.plane_mut::<I24>(0).ok_or(OpenSampleError::NotPaged)?;
                let count = plane.len().min(left);
                wide_points(
                    &mut self.reader,
                    self.at,
                    at,
                    &mut plane[..count],
                    &mut self.scratch,
                )?
            }
            _ => {
                let plane = page.plane_mut::<i16>(0).ok_or(OpenSampleError::NotPaged)?;
                let count = plane.len().min(left);
                short_points(
                    &mut self.reader,
                    self.at,
                    at,
                    &mut plane[..count],
                    &mut self.scratch,
                )?
            }
        };
        Ok(Samples::new(read))
    }
}

impl Bank {
    fn streamed_data(&self) -> Option<&Streamed> {
        match &self.data {
            Data::Streamed(streamed) => Some(streamed),
            Data::Pool(_) => None,
        }
    }

    /// The sample of `id`, where this bank pages it.
    fn paged(&self, id: SampleId) -> Option<&Kept> {
        if id.instrument != self.instrument() {
            return None;
        }
        let kept = self
            .streamed_data()?
            .samples
            .get(id.sample as usize)?
            .as_ref()?;
        kept.frames.all().is_none().then_some(kept)
    }

    /// Returns how the bank is streamed, or `None` for one loaded whole.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[must_use]
    pub fn stream_settings(&self) -> Option<StreamSettings> {
        self.streamed_data().map(|streamed| streamed.settings)
    }

    /// Returns how many bytes of sample points the bank has in memory.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[must_use]
    pub fn resident_bytes(&self) -> usize {
        match &self.data {
            Data::Pool(pool) => pool.bytes(),
            Data::Streamed(streamed) => streamed
                .samples
                .iter()
                .flatten()
                .map(|kept| kept.frames.bytes())
                .sum(),
        }
    }

    /// Returns what a planner of pages needs of `sample`: the shape of its pages and what is in
    /// memory.
    ///
    /// `None` for another bank's sample, and for one that is whole.
    ///
    /// # Examples
    ///
    /// See [`upcoming`](Self::upcoming) for an example.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[must_use]
    pub fn paged_sample(&self, sample: SampleId) -> Option<PagedSample<'_>> {
        let kept = self.paged(sample)?;
        let shape = AnyPage::shape(
            kept.frames.format(),
            Samples::new(kept.frames.length()),
            ChannelCount::MONO,
        )
        .ok()?;
        Some(PagedSample {
            sample,
            shape,
            resident: &kept.resident,
        })
    }

    /// Returns the name the bank gives `sample`, or `None` as [`paged_sample`](Self::paged_sample)
    /// does.
    ///
    /// Use it to say which sample is late.
    ///
    /// # Examples
    ///
    /// See [`upcoming`](Self::upcoming) for an example.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[must_use]
    pub fn sample_name(&self, sample: SampleId) -> Option<&Name> {
        self.paged(sample).map(|kept| &kept.name)
    }

    /// Returns the points of its sample that the voice at `head` reads in its next `ahead` output
    /// frames.
    ///
    /// `None` if `head` is not of this bank. A release, or a change of pitch past the rate `head`
    /// states, cannot be known before it happens, so ask again after each block. It allocates
    /// nothing.
    ///
    /// # Examples
    ///
    /// Playing a note from disk: render, ask what comes next, load it.
    ///
    /// ```
    /// # use tutti_midi1::U7;
    /// # use tutti_midi1::channel_voice::NoteNumber;
    /// # use std::io::Cursor;
    /// # use tutti_soundfont::{BankLoader, Lead, Mix, Outputs, PresetBank, Strike, StreamSettings};
    /// # use tutti_soundfont::{Voice, VoiceSettings, Window};
    /// # let mut file = tutti_soundfont_file_testing::Bank::default();
    /// # // A sample long enough to be left on disk.
    /// # let points = 200_000;
    /// # file.smpl = Some(vec![1; (points + 46) * 2]);
    /// # file.samples[0].points = [0, points as u32, 8, 40];
    /// # let bytes = file.bytes();
    /// # use tutti_midi1::control_change::ControllerNumber;
    /// # use tutti_midi_receiver::ChannelSettings;
    /// # use tutti_units::{Cents, SampleRate, Semitones};
    /// # let channel = ChannelSettings::DEFAULT
    /// #     .with_midi1(ControllerNumber::CHANNEL_VOLUME, U7::new(127).unwrap());
    /// use tutti_audio_paging::{AnyPage, WindowPlanner, WindowStep};
    /// use tutti_units::Samples;
    ///
    /// let settings = StreamSettings { lead: Lead::MIN, ..Default::default() };
    /// let bank = BankLoader::streamed(move || Ok(Cursor::new(bytes.clone())), settings).run()?;
    /// # let preset = bank.preset(PresetBank::new(0).unwrap(), U7::new(0).unwrap()).unwrap();
    /// # let key = NoteNumber::new(60).unwrap();
    /// # let velocity = U7::new(127).unwrap();
    /// # let region = bank.regions(preset, key, velocity).next().unwrap();
    /// assert!(bank.resident_bytes() < points); // far less than the whole sample
    ///
    /// // One window and one planner for each sample a voice plays.
    /// let mut window = Window::new();
    /// let mut planner = WindowPlanner::new();
    /// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    /// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    /// voice.start(&bank, strike, &channel);
    ///
    /// // The first block comes from memory. After it, the voice says where it reads.
    /// let mut planes = [[0.0f32; 64]; 6];
    /// let [a, b, c, d, e, f] = &mut planes;
    /// let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
    /// let windows = [&window, &window];
    /// voice.render(&bank, windows, &channel, Cents::new(0.0), Mix::default(), out);
    ///
    /// // What it reads next, and so which pages to load.
    /// let head = voice.playheads()[0].unwrap();
    /// let spans = bank.upcoming(&head, Samples::new(40_000)).unwrap();
    /// let paged = bank.paged_sample(head.sample).unwrap();
    /// assert_eq!(bank.sample_name(head.sample).unwrap().as_text().to_str()?, "sample");
    ///
    /// // Load them, normally on another thread.
    /// let mut source = bank.open_sample(head.sample)?;
    /// loop {
    ///     let mut plan = planner.plan();
    ///     plan.want(&paged, spans.as_slice()).unwrap();
    ///     let swap = match plan.step() {
    ///         WindowStep::Load(loading) => {
    ///             let from = loading.frames().start;
    ///             let page = AnyPage::new(source.format()).unwrap();
    ///             let Ok(mut page) = loading.fill(page) else { unreachable!() };
    ///             assert!(source.fill(from, &mut page)?.get() > 0);
    ///             page.send()
    ///         }
    ///         WindowStep::Empty(emptying) => emptying.send(),
    ///         WindowStep::Waiting | WindowStep::Sent => break,
    ///     };
    ///     let answer = window.install(swap); // on the audio thread
    ///     planner.answered(answer).unwrap(); // back on the loading thread
    /// }
    /// assert_eq!(voice.missing(), Samples::ZERO);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    #[must_use]
    pub fn upcoming(&self, head: &Playhead, ahead: Samples) -> Option<TouchedSpans> {
        if head.sample.instrument != self.instrument() {
            return None;
        }
        let reader = SampleReader::from_state(head.reader)?;
        let points = <f64 as Real>::ceil(ahead.get() as f64 * head.rate.get()) as usize;
        Some(reader.upcoming(
            Samples::new(points),
            Interpolation::<f64>::CubicHermite,
            head.rate,
        ))
    }

    /// Opens the file again, to read the pages of `sample`.
    ///
    /// It blocks on the source and takes no lock of the bank's, so threads can read at once. Only
    /// the length of the file is compared with the one loaded: another content of the same length
    /// is not told apart.
    ///
    /// # Errors
    ///
    /// Returns [`OpenSampleError::NotPaged`] if the bank pages no such sample,
    /// [`OpenSampleError::Changed`] if the file's length differs, and [`OpenSampleError::Io`] if
    /// the source fails.
    ///
    /// # Examples
    ///
    /// See [`upcoming`](Self::upcoming) for an example.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    pub fn open_sample(&self, sample: SampleId) -> Result<SampleFile, OpenSampleError> {
        let kept = self.paged(sample).ok_or(OpenSampleError::NotPaged)?;
        let streamed = self.streamed_data().ok_or(OpenSampleError::NotPaged)?;
        let mut reader = (streamed.open)()?;
        if reader.seek(SeekFrom::End(0))? != streamed.file_len {
            return Err(OpenSampleError::Changed);
        }
        Ok(SampleFile {
            reader,
            at: streamed.at,
            view: kept.view.clone(),
            format: kept.frames.format(),
            scratch: Vec::new(),
        })
    }
}
