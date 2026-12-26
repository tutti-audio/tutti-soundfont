//! A [`Bank`] as the bytes of a file (§3 to §7): version 2.04, or version 3.4 when a sample is
//! compressed.
//!
//! Version 3 is the unofficial SF3 format, written as FluidSynth's description of it and the
//! reading of this crate's parser have it. `smpl` holds the points of the PCM samples first,
//! then the compressed streams one after another with no zero points between them. A compressed
//! header has the flag `0x10` in its type, its start and end count bytes of `smpl`, the end one
//! past the last, and its loop counts points of the decoded sample. `smpl` is given an even size
//! with a zero byte after the last stream. `sm24`, when a PCM sample is wide, keeps the size
//! rule of version 2 (§6.2) over the whole of `smpl`, as the parser and FluidSynth ask, and is
//! zero beside the streams.

use crate::content::{Content, Pcm, Runs, SampleFault, check_loop};
use crate::convert::Change;
use crate::generator::{KeyRange, SampleGenerators, SampleMode, ValueGenerators, VelocityRange};
use crate::modulator::Modulator;
use crate::owned::{Bank, Played, Slot, linked_to};
use crate::rewrite::Rewrites;
use crate::sample::{PcmSpan, SampleChannel};
use crate::stream::Stream;
use crate::zone::{InstrumentIndex, SampleIndex};
use alloc::collections::BTreeSet;
use alloc::vec::Vec;

/// The version a written file states: 2.04, the one that has `sm24` (§5.1, §6.2).
const VERSION: [u8; 4] = [2, 0, 4, 0];
/// The version of a file with a compressed sample. The description of the format asks for major
/// version 3; minor 4 has `sm24` count, as in 2.04.
const COMPRESSED_VERSION: [u8; 4] = [3, 0, 4, 0];
/// The bit of `sfSampleType` that marks a compressed sample in a version 3 file.
const COMPRESSED: u16 = 0x10;
/// How far in from each end of its sample a rewritten loop starts and ends (§7.10).
const MARGIN: u32 = 8;
/// The zero points after each sample (§6.1).
const ZEROS: usize = 46;
/// The most records an index of 16 bits counts, the terminal one aside.
const MOST_RECORDS: usize = u16::MAX as usize;

const INSTRUMENT: usize = 41;
const SAMPLE_ID: usize = 53;
/// The number of operators §8.1.3 lists, `endOper` included.
const OPERATORS: usize = 61;

/// Why a [`Bank`] cannot be written as it stands.
///
/// Nothing is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EncodeError {
    /// A sample has fewer than 48 points (§7.10).
    #[error("sample {} has fewer than 48 points", sample.get())]
    ShortSample {
        /// The sample.
        sample: SampleIndex,
    },
    /// A zone loops its sample, and the loop it plays, or the one the sample's header states,
    /// breaks a minimum of §7.10.
    #[error(
        "zone {zone} of instrument {} loops sample {}: {fault}",
        instrument.get(),
        sample.get()
    )]
    PlayedLoop {
        /// The instrument.
        instrument: InstrumentIndex,
        /// The zone among those that are not global.
        zone: usize,
        /// The sample.
        sample: SampleIndex,
        /// What is wrong with the loop.
        fault: SampleFault,
    },
    /// A file has at least one preset (§7.2).
    #[error("the bank has no preset")]
    NoPreset,
    /// A file has at least one instrument (§7.6).
    #[error("the bank has no instrument")]
    NoInstrument,
    /// More preset or instrument zones than 16 bits count.
    #[error("there are more zones than a file can index")]
    TooManyZones,
    /// More generators at one level than 16 bits count.
    #[error("there are more generators than a file can index")]
    TooManyGenerators,
    /// More modulators at one level than 16 bits count.
    #[error("there are more modulators than a file can index")]
    TooManyModulators,
    /// More bytes than a 32-bit size states.
    #[error("the bank is larger than a file can be")]
    TooLarge,
}

/// The keys and velocities that zones have taken: the velocities of each key, one bit each.
struct Taken([u128; 128]);

impl Taken {
    /// Takes the keys and velocities of a zone, or answers `false` if one was taken.
    fn take(&mut self, keys: KeyRange, velocities: VelocityRange) -> bool {
        let (low, high) = (velocities.start().get(), velocities.end().get());
        let wanted = (u128::MAX >> (127 - (high - low))) << low;
        for key in keys.start().get()..=keys.end().get() {
            let taken = &mut self.0[usize::from(key)];
            if *taken & wanted != 0 {
                return false;
            }
            *taken |= wanted;
        }
        true
    }
}

/// The low 16 bits of a count. A count past them is refused before anything is written.
fn word(count: usize) -> [u8; 2] {
    (count as u16).to_le_bytes()
}

/// Appends the chunk `id` to `out`. Every chunk made here has an even size, so none is padded
/// (§3.1).
fn chunk(out: &mut Vec<u8>, id: &[u8; 4], data: &[u8]) -> Result<(), EncodeError> {
    out.extend(id);
    out.extend(size(data.len() as u64)?);
    out.extend(data);
    Ok(())
}

fn size(bytes: u64) -> Result<[u8; 4], EncodeError> {
    u32::try_from(bytes)
        .map(u32::to_le_bytes)
        .map_err(|_| EncodeError::TooLarge)
}

/// The INFO list, in the order of the document (§3.1).
fn info(bank: &Bank, version: [u8; 4]) -> Result<Vec<u8>, EncodeError> {
    let info = bank.info();
    let mut out = b"INFO".to_vec();
    chunk(&mut out, b"ifil", &version)?;
    let string = |out: &mut Vec<u8>, id: &[u8; 4], text: &str| {
        // One terminator or two, to an even size (§5.2 to §5.11).
        let mut data = text.as_bytes().to_vec();
        data.resize((data.len() + 1).next_multiple_of(2), 0);
        chunk(out, id, &data)
    };
    string(&mut out, b"isng", info.engine.as_str())?;
    string(&mut out, b"INAM", info.name.as_str())?;
    if let Some((rom, version)) = &info.rom {
        string(&mut out, b"irom", rom.as_str())?;
        let tag = [version.major.to_le_bytes(), version.minor.to_le_bytes()];
        chunk(&mut out, b"iver", tag.as_flattened())?;
    }
    let rest = [
        (b"ICRD", info.date.as_ref().map(|t| t.as_str())),
        (b"IENG", info.engineers.as_ref().map(|t| t.as_str())),
        (b"IPRD", info.product.as_ref().map(|t| t.as_str())),
        (b"ICOP", info.copyright.as_ref().map(|t| t.as_str())),
        (b"ICMT", info.comments.as_ref().map(|t| t.as_str())),
        (b"ISFT", info.tools.as_ref().map(|t| t.as_str())),
    ];
    for (id, text) in rest {
        if let Some(text) = text {
            string(&mut out, id, text)?;
        }
    }
    Ok(out)
}

/// What one zone states, as it goes into the three chunks of its level.
struct Zone<'a> {
    keys: Option<KeyRange>,
    velocities: Option<VelocityRange>,
    values: &'a ValueGenerators,
    samples: Option<&'a SampleGenerators>,
    /// The closing generator's operator and amount; a global zone has none.
    terminal: Option<(usize, usize)>,
    modulators: &'a [Modulator],
}

/// The amounts of the sample and substitution generators, each at its operator.
fn sample_amounts(samples: &SampleGenerators, amounts: &mut [Option<i16>; OPERATORS]) {
    amounts[0] = samples.start;
    amounts[1] = samples.end;
    amounts[2] = samples.loop_start;
    amounts[3] = samples.loop_end;
    amounts[4] = samples.start_coarse;
    amounts[12] = samples.end_coarse;
    amounts[45] = samples.loop_start_coarse;
    amounts[46] = samples.key.map(|k| k.map_or(-1, |k| k.get().into()));
    amounts[47] = samples.velocity.map(|v| v.map_or(-1, |v| v.get().into()));
    amounts[50] = samples.loop_end_coarse;
    amounts[54] = samples.mode.map(|mode| match mode {
        SampleMode::NoLoop => 0,
        SampleMode::Continuous => 1,
        SampleMode::UntilRelease => 3,
    });
    amounts[57] = samples
        .exclusive_class
        .map(|class| class.map_or(0, |c| c.get().into()));
    amounts[58] = samples.root_key.map(|k| k.map_or(-1, |k| k.get().into()));
}

/// The bag, modulator and generator chunks of one level.
#[derive(Default)]
struct Level {
    bags: Vec<u8>,
    modulators: Vec<u8>,
    generators: Vec<u8>,
    zones: usize,
}

impl Level {
    fn bag(&mut self) {
        self.bags.extend(word(self.generators.len() / 4));
        self.bags.extend(word(self.modulators.len() / 10));
    }

    fn generator(&mut self, operator: usize, amount: [u8; 2]) {
        self.generators.extend(word(operator));
        self.generators.extend(amount);
    }

    /// Appends a zone. The key range comes first and the velocity range next, then the other
    /// generators by ascending operator, and the closing one last (§7.5, §7.9).
    fn zone(&mut self, zone: &Zone<'_>) {
        self.bag();
        self.zones += 1;
        if let Some(keys) = zone.keys {
            self.generator(43, [keys.start().get(), keys.end().get()]);
        }
        if let Some(velocities) = zone.velocities {
            self.generator(44, [velocities.start().get(), velocities.end().get()]);
        }
        let mut amounts = [None; OPERATORS];
        for (generator, amount) in zone.values {
            amounts[generator as usize] = Some(amount);
        }
        if let Some(samples) = zone.samples {
            sample_amounts(samples, &mut amounts);
        }
        for (operator, amount) in amounts.into_iter().enumerate() {
            if let Some(amount) = amount {
                self.generator(operator, amount.to_le_bytes());
            }
        }
        if let Some((operator, amount)) = zone.terminal {
            self.generator(operator, word(amount));
        }
        for modulator in zone.modulators {
            let record = modulator.record();
            self.modulators.extend(record.source.to_le_bytes());
            self.modulators.extend(record.destination.to_le_bytes());
            self.modulators.extend(record.amount.to_le_bytes());
            self.modulators.extend(record.amount_source.to_le_bytes());
            self.modulators.extend(record.transform.to_le_bytes());
        }
    }

    /// Appends the terminal records, and refuses a level with more records than are indexed.
    fn close(&mut self) -> Result<(), EncodeError> {
        if self.zones > MOST_RECORDS {
            Err(EncodeError::TooManyZones)
        } else if self.generators.len() / 4 > MOST_RECORDS {
            Err(EncodeError::TooManyGenerators)
        } else if self.modulators.len() / 10 > MOST_RECORDS {
            Err(EncodeError::TooManyModulators)
        } else {
            self.bag();
            self.modulators.extend([0; 10]);
            self.generators.extend([0; 4]);
            Ok(())
        }
    }
}

/// Appends a preset header, its bag being the next of `level`.
fn preset_header(
    out: &mut Vec<u8>,
    name: [u8; 20],
    at: [u16; 2],
    zones: usize,
    reserved: [u32; 3],
) {
    out.extend(name);
    out.extend(at.into_iter().flat_map(u16::to_le_bytes));
    out.extend(word(zones));
    out.extend(reserved.into_iter().flat_map(u32::to_le_bytes));
}

/// The name of a terminal record.
fn terminal(name: &[u8; 3]) -> [u8; 20] {
    let mut field = [0; 20];
    field[..3].copy_from_slice(name);
    field
}

/// The number each sample or instrument that is left has in the file.
fn numbers<T>(places: &[Option<T>]) -> Vec<usize> {
    places
        .iter()
        .scan(0, |next, place| {
            let number = *next;
            *next += usize::from(place.is_some());
            Some(number)
        })
        .collect()
}

/// The `shdr` records, the number of points of the PCM samples in `smpl`, and the number of
/// bytes of the streams after them, with what `rewrites` states in place of the bank's.
fn sample_headers(slots: &[Option<Slot>], rewrites: &Rewrites) -> (Vec<u8>, u64, u64) {
    let number = numbers(slots);
    let mut out = Vec::new();
    let points: u64 = slots
        .iter()
        .flatten()
        .filter_map(|slot| match &slot.sample.content {
            Content::Pcm(pcm) => Some(u64::from(pcm.length()) + ZEROS as u64),
            Content::Stream(_) | Content::Rom(_) => None,
        })
        .sum();
    let mut next = 0_u64;
    // The streams follow the last PCM point. A position past 32 bits makes `smpl` too large,
    // which is refused.
    let mut next_byte = 2 * points;
    let mut record = |name: [u8; 20], span: PcmSpan, rate: u32, pitch: [u8; 2], link: [u16; 2]| {
        out.extend(name);
        let points = [span.start, span.end, span.loop_start, span.loop_end];
        out.extend(points.into_iter().flat_map(u32::to_le_bytes));
        out.extend(rate.to_le_bytes());
        out.extend(pitch);
        out.extend(link.into_iter().flat_map(u16::to_le_bytes));
    };
    let placed = slots.iter().enumerate();
    for (place, slot) in placed.filter_map(|(place, slot)| Some((place, slot.as_ref()?))) {
        let sample = &slot.sample;
        let rewrite = rewrites.loops.binary_search(&place).is_ok();
        // The loop as written, counted from the sample's first point. One that is rewritten
        // or meets the minimum lengths lies within the sample.
        let written = |range: core::ops::Range<i64>, length: u32| {
            if rewrite {
                (MARGIN, length - MARGIN)
            } else {
                (range.start as u32, range.end as u32)
            }
        };
        let (span, flags) = match &sample.content {
            Content::Pcm(pcm) => {
                // A position past 32 bits makes `smpl` too large, which is refused.
                let at = |point: u64| (next + point) as u32;
                let range = written(pcm.loop_range(), pcm.length());
                let length = u64::from(pcm.length());
                let span = PcmSpan {
                    start: at(0),
                    end: at(length),
                    loop_start: at(range.0.into()),
                    loop_end: at(range.1.into()),
                };
                next += length + ZEROS as u64;
                (span, 0)
            }
            Content::Stream(stream) => {
                let range = written(stream.loop_range(), stream.length());
                let first = next_byte;
                next_byte += stream.bytes().len() as u64;
                // The end is one past the last byte, and the loop counts decoded points.
                let span = PcmSpan {
                    start: first as u32,
                    end: next_byte as u32,
                    loop_start: range.0,
                    loop_end: range.1,
                };
                (span, COMPRESSED)
            }
            Content::Rom(rom) => {
                let mut span = rom.span();
                if rewrite {
                    span.loop_start = span.start + MARGIN;
                    span.loop_end = span.end - MARGIN;
                }
                (span, 0x8000)
            }
        };
        let channel = match rewrites.mono.contains(&place) {
            true => SampleChannel::Mono,
            false => slot.channel,
        };
        let kind: u16 = match channel {
            SampleChannel::Mono => 1,
            SampleChannel::Right(_) => 2,
            SampleChannel::Left(_) => 4,
            SampleChannel::Linked(_) => 8,
        };
        // The link of a mono sample is zero (§7.10).
        let link = linked_to(channel)
            .and_then(|to| number.get(to.get()))
            .map_or(0, |&to| to as u16);
        let key = sample.original_key.map_or(255, |key| key.get());
        let name = rewrites.sample_names.get(&place).unwrap_or(&sample.name);
        record(
            name.field(),
            span,
            sample.sample_rate.get(),
            [key, sample.correction.to_le_bytes()[0]],
            [link, kind | flags],
        );
    }
    let none = PcmSpan {
        start: 0,
        end: 0,
        loop_start: 0,
        loop_end: 0,
    };
    record(terminal(b"EOS"), none, 0, [0; 2], [0; 2]);
    (out, points, next_byte - 2 * points)
}

/// The `pdta` list's body, and what its sample headers say `smpl` holds.
struct Hydra {
    pdta: Vec<u8>,
    points: u64,
    stream_bytes: u64,
}

/// A file laid out: everything but the sample points and streams, which are copied out as they
/// are written.
pub(crate) struct Plan<'a> {
    info: Vec<u8>,
    pdta: Vec<u8>,
    samples: Vec<&'a Pcm>,
    streams: Vec<&'a Stream>,
    points: u64,
    stream_bytes: u64,
    wide: bool,
    rewrites: Rewrites,
    /// What is written as the bank has it and listed.
    kept: Vec<Change>,
}

/// Gathers small writes into larger ones.
struct Buffer<F> {
    bytes: [u8; 4096],
    used: usize,
    sink: F,
}

impl<E, F: FnMut(&[u8]) -> Result<(), E>> Buffer<F> {
    fn put(&mut self, mut data: &[u8]) -> Result<(), E> {
        while !data.is_empty() {
            let room = &mut self.bytes[self.used..];
            let fit = room.len().min(data.len());
            room[..fit].copy_from_slice(&data[..fit]);
            self.used += fit;
            data = &data[fit..];
            if self.used == self.bytes.len() {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), E> {
        let used = core::mem::take(&mut self.used);
        (self.sink)(&self.bytes[..used])
    }
}

impl Plan<'_> {
    /// The size of `smpl`, the zero byte that makes it even after an odd number of stream bytes
    /// included, and of `sm24` when there is one, the byte that rounds it up to even included
    /// (§6.2).
    fn data_sizes(&self) -> (u64, Option<u64>) {
        let high = (2 * self.points + self.stream_bytes).next_multiple_of(2);
        let low = self.wide.then(|| (high / 2).next_multiple_of(2));
        (high, low)
    }

    /// Whether there is any sample data, and so an `smpl`.
    fn has_data(&self) -> bool {
        !self.samples.is_empty() || !self.streams.is_empty()
    }

    /// The size of the `sdta` list's body.
    fn sdta_size(&self) -> u64 {
        let (high, low) = self.data_sizes();
        let high = if self.has_data() { 8 + high } else { 0 };
        4 + high + low.map_or(0, |low| 8 + low)
    }

    /// The size of the whole file.
    fn file_size(&self) -> u64 {
        let lists = self.info.len() as u64 + self.sdta_size() + self.pdta.len() as u64;
        8 + 4 + 3 * 8 + lists
    }

    /// What the file states otherwise than the bank has it.
    pub(crate) fn changes(&self) -> Vec<Change> {
        let mut changes = self.rewrites.changes();
        changes.extend(self.kept.iter().cloned());
        changes
    }

    /// Writes the file to `sink`. The sizes have been checked: each fits 32 bits.
    pub(crate) fn emit<E>(&self, sink: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        let mut out = Buffer {
            bytes: [0; 4096],
            used: 0,
            sink,
        };
        let size = |bytes: u64| (bytes as u32).to_le_bytes();
        out.put(b"RIFF")?;
        out.put(&size(self.file_size() - 8))?;
        out.put(b"sfbkLIST")?;
        out.put(&size(self.info.len() as u64))?;
        out.put(&self.info)?;
        out.put(b"LIST")?;
        out.put(&size(self.sdta_size()))?;
        out.put(b"sdta")?;
        let (high, low) = self.data_sizes();
        if self.has_data() {
            out.put(b"smpl")?;
            out.put(&size(high))?;
            for pcm in &self.samples {
                match pcm.runs() {
                    Runs::Short(runs) => {
                        for point in runs.into_iter().flatten() {
                            out.put(&point.to_le_bytes())?;
                        }
                    }
                    Runs::Wide(runs) => {
                        for point in runs.into_iter().flatten() {
                            let [_, mid, top] = point.to_le_bytes();
                            out.put(&[mid, top])?;
                        }
                    }
                }
                out.put(&[0; 2 * ZEROS])?;
            }
            for stream in &self.streams {
                out.put(stream.bytes())?;
            }
            if !self.stream_bytes.is_multiple_of(2) {
                out.put(&[0])?;
            }
        }
        if let Some(low) = low {
            out.put(b"sm24")?;
            out.put(&size(low))?;
            for pcm in &self.samples {
                match pcm.runs() {
                    Runs::Short(runs) => {
                        for _ in runs.into_iter().flatten() {
                            out.put(&[0])?;
                        }
                    }
                    Runs::Wide(runs) => {
                        for point in runs.into_iter().flatten() {
                            out.put(&point.to_le_bytes()[..1])?;
                        }
                    }
                }
                out.put(&[0; ZEROS])?;
            }
            // Beside the streams, and the byte that rounds the size up.
            for _ in self.points..low {
                out.put(&[0])?;
            }
        }
        out.put(b"LIST")?;
        out.put(&size(self.pdta.len() as u64))?;
        out.put(&self.pdta)?;
        out.flush()
    }
}

impl Bank {
    /// The places of the samples to write mono: both sides of each stereo pair that some
    /// instrument has one side of (§7.10) and none has both of. Nothing plays such a pair as
    /// one, so its link changes no sound. Beside them, each instrument that has one side alone
    /// of a pair that another has both sides of, with that side: the pair is written as it is.
    fn split_pairs(&self) -> (BTreeSet<usize>, Vec<(InstrumentIndex, SampleIndex)>) {
        let mut together = BTreeSet::new();
        let mut split = Vec::new();
        for (at, instrument) in self.instruments() {
            let mut used: Vec<_> = instrument.zones.iter().map(|z| z.sample).collect();
            used.sort_unstable();
            for zone in &instrument.zones {
                if let Some(SampleChannel::Left(other) | SampleChannel::Right(other)) =
                    self.channel(zone.sample)
                {
                    if used.binary_search(&other).is_ok() {
                        together.insert(zone.sample);
                    } else {
                        split.push((at, zone.sample, other));
                    }
                }
            }
        }
        let mut mono = BTreeSet::new();
        let mut mixed = Vec::new();
        for (instrument, sample, other) in split {
            if together.contains(&sample) || together.contains(&other) {
                mixed.push((instrument, sample));
            } else {
                mono.extend([sample.get(), other.get()]);
            }
        }
        // An instrument with two zones of one side is one fault.
        mixed.sort_unstable();
        mixed.dedup();
        (mono, mixed)
    }

    /// Each instrument in which one note could sound a stereo pair twice, with the side (§7.10):
    /// two zones of one side of it with a key and a velocity in common. A zone's ranges are its
    /// own, or its global zone's, or everything.
    fn pairs_twice(&self, mono: &BTreeSet<usize>) -> Vec<(InstrumentIndex, SampleIndex)> {
        let mut twice = Vec::new();
        for (at, instrument) in self.instruments() {
            let global = instrument.global.as_ref();
            let mut sides: Vec<_> = instrument
                .zones
                .iter()
                .filter(|zone| {
                    !mono.contains(&zone.sample.get())
                        && matches!(
                            self.channel(zone.sample),
                            Some(SampleChannel::Left(_) | SampleChannel::Right(_))
                        )
                })
                .collect();
            sides.sort_by_key(|zone| zone.sample);
            for side in sides.chunk_by(|a, b| a.sample == b.sample) {
                let mut taken = Taken([0; 128]);
                for zone in side {
                    let keys = zone.keys.or(global.and_then(|g| g.keys));
                    let velocities = zone.velocities.or(global.and_then(|g| g.velocities));
                    if !taken.take(
                        keys.unwrap_or(KeyRange::FULL),
                        velocities.unwrap_or(VelocityRange::FULL),
                    ) {
                        twice.push((at, zone.sample));
                        break;
                    }
                }
            }
        }
        twice
    }

    /// Each zone that plays its sample's header loop where the points around the two ends of it
    /// differ (§6.3, §7.10). A compressed sample's points are lossy and a ROM sample's are not
    /// here: neither is one. Nor is a loop that a zone's offsets move.
    fn unmatched(&self) -> impl Iterator<Item = Played<'_>> {
        self.played().filter(|played| {
            self.sample(played.entry.sample).is_some_and(|sample| {
                let (_, start, end) = sample.length_and_loop();
                matches!(&sample.content, Content::Pcm(pcm) if !pcm.is_matched())
                    && played.range == (start, end)
            })
        })
    }

    /// Refuses a sample under 48 points and a loop under the minimum lengths that a zone plays
    /// (§7.10), and answers the places, in order, of the samples whose header loops, which no
    /// zone plays, are to be rewritten.
    fn check_minimums(&self) -> Result<Vec<usize>, EncodeError> {
        for (at, sample) in self.samples() {
            if sample.fault() == Some(SampleFault::Short) {
                return Err(EncodeError::ShortSample { sample: at });
            }
        }
        let mut looped = Vec::new();
        for played in self.played() {
            let index = played.entry.sample;
            let Some(sample) = self.sample(index) else {
                continue;
            };
            let (length, ..) = sample.length_and_loop();
            let (start, end) = played.range;
            let fault = check_loop(length, start, end).err().or(sample.fault());
            if let Some(fault) = fault {
                return Err(EncodeError::PlayedLoop {
                    instrument: played.instrument,
                    zone: played.zone,
                    sample: index,
                    fault,
                });
            }
            looped.push(index);
        }
        looped.sort_unstable();
        Ok(self
            .samples()
            .filter(|(at, sample)| sample.fault().is_some() && looped.binary_search(at).is_err())
            .map(|(at, _)| at.get())
            .collect())
    }

    /// The `pdta` list, and what `smpl` holds.
    fn hydra(&self, rewrites: &Rewrites) -> Result<Hydra, EncodeError> {
        let mut presets = Level::default();
        let mut phdr = Vec::new();
        let number = numbers(&self.instruments);
        for (at, preset) in self.presets() {
            let place = at.get();
            let name = rewrites.preset_names.get(&place).unwrap_or(&preset.name);
            let slot = rewrites.numbers.get(&place);
            let (in_bank, program) = slot.copied().unwrap_or((preset.bank, preset.number));
            let reserved = [preset.library, preset.genre, preset.morphology];
            let zones = presets.zones;
            preset_header(&mut phdr, name.field(), [program, in_bank], zones, reserved);
            if let Some(global) = &preset.global {
                presets.zone(&Zone {
                    keys: global.keys,
                    velocities: global.velocities,
                    values: &global.generators,
                    samples: None,
                    terminal: None,
                    modulators: &global.modulators,
                });
            }
            for zone in &preset.zones {
                let instrument = number.get(zone.instrument.get()).copied().unwrap_or(0);
                presets.zone(&Zone {
                    keys: zone.keys,
                    velocities: zone.velocities,
                    values: &zone.generators,
                    samples: None,
                    terminal: Some((INSTRUMENT, instrument)),
                    modulators: &zone.modulators,
                });
            }
        }
        preset_header(&mut phdr, terminal(b"EOP"), [0; 2], presets.zones, [0; 3]);
        presets.close()?;

        let mut instruments = Level::default();
        let mut inst = Vec::new();
        let number = numbers(&self.samples);
        let mut header = |name: [u8; 20], zones: usize| {
            inst.extend(name);
            inst.extend(word(zones));
        };
        for (at, instrument) in self.instruments() {
            let name = rewrites.instrument_names.get(&at.get());
            header(name.unwrap_or(&instrument.name).field(), instruments.zones);
            if let Some(global) = &instrument.global {
                instruments.zone(&Zone {
                    keys: global.keys,
                    velocities: global.velocities,
                    values: &global.generators,
                    samples: Some(&global.sample_generators),
                    terminal: None,
                    modulators: &global.modulators,
                });
            }
            for zone in &instrument.zones {
                let sample = number.get(zone.sample.get()).copied().unwrap_or(0);
                instruments.zone(&Zone {
                    keys: zone.keys,
                    velocities: zone.velocities,
                    values: &zone.generators,
                    samples: Some(&zone.sample_generators),
                    terminal: Some((SAMPLE_ID, sample)),
                    modulators: &zone.modulators,
                });
            }
        }
        header(terminal(b"EOI"), instruments.zones);
        instruments.close()?;

        let (shdr, points, stream_bytes) = sample_headers(&self.samples, rewrites);
        let mut pdta = b"pdta".to_vec();
        let chunks: [(&[u8; 4], &[u8]); 9] = [
            (b"phdr", &phdr),
            (b"pbag", &presets.bags),
            (b"pmod", &presets.modulators),
            (b"pgen", &presets.generators),
            (b"inst", &inst),
            (b"ibag", &instruments.bags),
            (b"imod", &instruments.modulators),
            (b"igen", &instruments.generators),
            (b"shdr", &shdr),
        ];
        for (id, data) in chunks {
            chunk(&mut pdta, id, data)?;
        }
        Ok(Hydra {
            pdta,
            points,
            stream_bytes,
        })
    }

    /// Lays the file out, refusing what cannot be written.
    pub(crate) fn plan(&self) -> Result<Plan<'_>, EncodeError> {
        if self.presets().next().is_none() {
            return Err(EncodeError::NoPreset);
        }
        if self.instruments().next().is_none() {
            return Err(EncodeError::NoInstrument);
        }
        let (mono, mixed) = self.split_pairs();
        let twice = self.pairs_twice(&mono);
        let loops = self.check_minimums()?;
        // What breaks advice of the specification that no header rewrite meets, and is written
        // as it is.
        let unmatched: BTreeSet<_> = self.unmatched().map(|p| p.entry.sample).collect();
        let unmatched = unmatched.into_iter().map(|sample| Change::LoopUnmatched {
            sample: sample.get(),
        });
        let mixed = mixed.into_iter().map(|(at, sample)| Change::PairSplit {
            instrument: at.get(),
            sample: sample.get(),
        });
        let twice = twice.into_iter().map(|(at, sample)| Change::PairTwice {
            instrument: at.get(),
            sample: sample.get(),
        });
        let kept = unmatched.chain(mixed).chain(twice).collect();
        let rewrites = self.rewrites(loops, mono);
        let Hydra {
            pdta,
            points,
            stream_bytes,
        } = self.hydra(&rewrites)?;
        let mut samples = Vec::new();
        let mut streams = Vec::new();
        for (_, sample) in self.samples() {
            match &sample.content {
                Content::Pcm(pcm) => samples.push(pcm),
                Content::Stream(stream) => streams.push(stream),
                Content::Rom(_) => {}
            }
        }
        let version = if streams.is_empty() {
            VERSION
        } else {
            COMPRESSED_VERSION
        };
        let wide = samples
            .iter()
            .any(|pcm| matches!(pcm.runs(), Runs::Wide(_)));
        let plan = Plan {
            info: info(self, version)?,
            pdta,
            samples,
            streams,
            points,
            stream_bytes,
            wide,
            rewrites,
            kept,
        };
        // Every other size is a part of the file's, and every position is in `smpl`.
        size(plan.file_size())?;
        Ok(plan)
    }

    /// Returns the bank as the bytes of a file, and lists what the file states otherwise.
    ///
    /// The file is version 2.04, or version 3.4 when a sample is a [`Stream`]. The same bank gives
    /// the same bytes.
    ///
    /// # What is rewritten
    ///
    /// Where a rule is a requirement, a file never breaks it. Where it can be met without changing
    /// any sound, it is, and listed as a [`Change`]; the bank stays as it was.
    ///
    /// - A loop that breaks the minimum lengths of §7.10, on a sample no zone loops, is written 8
    ///   points in from each end ([`Change::LoopRewritten`]). A zone loops a sample when its
    ///   `sampleModes` says so.
    /// - A stereo pair that instruments only ever use one side of is written as two mono samples
    ///   ([`Change::Unlinked`]).
    /// - Of two presets, instruments or samples with one name, the later is cut to fit and ends in
    ///   `~2`, or the next free number.
    /// - Of two presets with one bank and number, the first keeps them, as the active one (§7.2). The
    ///   later one gets its own number in the highest free bank where it can; bank 128 stays 128. One no
    ///   MIDI message can name gets another such place.
    ///
    /// Three recommendations cannot be met without changing the sound. The bank is written as it is
    /// and each is listed: [`Change::LoopUnmatched`], [`Change::PairSplit`] and
    /// [`Change::PairTwice`].
    ///
    /// # Errors
    ///
    /// Returns an [`EncodeError`] for any of these:
    ///
    /// - A sample under 48 points.
    /// - A zone that loops a sample whose loop, from the header or the zone's offsets, breaks the
    ///   minimum lengths. [`repair`](Self::repair) can add the points.
    /// - No preset or no instrument.
    /// - A bank too large for the file's counts and sizes.
    ///
    /// # Examples
    ///
    /// An empty bank cannot be written:
    ///
    /// ```
    /// use tutti_soundfont_file::{Bank, EncodeError, InfoText};
    ///
    /// let bank = Bank::new(InfoText::new("Empty")?);
    /// assert_eq!(bank.to_vec().unwrap_err(), EncodeError::NoPreset);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// One that was read writes back with nothing to report:
    ///
    /// ```
    /// # use tutti_soundfont_file::{Bank, InfoText, parse};
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// // A bank of one preset, one instrument and one sample of 48 points.
    /// # let (mut bank, _) = Bank::from_sf2(&parse(&bytes)?, InfoText::new("test")?);
    /// let (file, changes) = bank.to_vec()?;
    /// assert!(changes.is_empty());
    /// assert_eq!(parse(&file)?.presets().len(), 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn to_vec(&self) -> Result<(Vec<u8>, Vec<Change>), EncodeError> {
        let plan = self.plan()?;
        let length = usize::try_from(plan.file_size()).map_err(|_| EncodeError::TooLarge)?;
        let mut out = Vec::with_capacity(length);
        let Ok(()) = plan.emit(|bytes| {
            out.extend_from_slice(bytes);
            Ok::<_, core::convert::Infallible>(())
        });
        Ok((out, plan.changes()))
    }
}
