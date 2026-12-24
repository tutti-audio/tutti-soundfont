//! A [`Bank`] from a bank that was read.

use crate::bank::Sf2;
use crate::bank_info::BankInfo;
use crate::content::{
    Block, Content, Pcm, Points, RomSpan, Sample, SampleFault, SampleHz, check_loop,
};
use crate::error::ChunkId;
use crate::generator::SampleGenerators;
use crate::ignored::Ignored;
use crate::info::Info;
use crate::ogg;
use crate::owned::{Bank, BankError, Slot, instrument_index, linked_to, played_loop, sample_index};
use crate::sample::{CompressedSpan, Name, PcmSpan, SampleChannel, SampleHeader, SampleSource};
use crate::stream::Stream;
use crate::text::{InfoText, Text};
use crate::zone::{Instrument, InstrumentZone};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;
use tutti_midi1::channel_voice::NoteNumber;

/// One thing [`Bank::from_sf2`] could not carry over as it was, or that is kept but breaks a
/// rule a written file holds to, or one [`Bank::to_vec`] writes otherwise than the bank has it.
/// A position is one in the parsed bank's lists, and the same one in the [`Bank`], which keeps
/// the place of what it leaves out empty.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Change {
    /// What the reader had already skipped or replaced ([`Sf2::ignored`]).
    Ignored(Ignored),
    /// `INAM` is absent, or not a text that may be written: the bank has the caller's name.
    Name,
    /// `isng` is not a text that may be written: the bank is for `EMU8000` (§5.2).
    Engine,
    /// A string of the INFO list that may not be written is left out. Without `irom`, the bank
    /// names no ROM.
    Info {
        /// The sub-chunk.
        chunk: ChunkId,
    },
    /// A sample is kept as read, though it or the loop its header states breaks a minimum of
    /// §7.10.
    BelowMinimum {
        /// Its position.
        sample: usize,
        /// Which.
        fault: SampleFault,
    },
    /// A zone of an instrument is kept as read, though the loop its address offsets give its
    /// sample breaks a minimum of §7.10.
    ZoneBelowMinimum {
        /// The instrument's position.
        instrument: usize,
        /// The zone among those that are not global.
        zone: usize,
        /// Which.
        fault: SampleFault,
    },
    /// Written, not read: the header of a sample no zone loops states a loop 8 points in from
    /// each end of the sample, for its own broke a minimum of §7.10. The audio is as it was.
    LoopRewritten {
        /// The sample's position.
        sample: usize,
    },
    /// Written, not read: an earlier sample has this one's name, and its header states a name of
    /// its own.
    NameRewritten {
        /// The sample's position.
        sample: usize,
    },
    /// Written, not read: as [`NameRewritten`](Self::NameRewritten), for an instrument.
    InstrumentNameRewritten {
        /// Its position.
        instrument: usize,
    },
    /// Written, not read: as [`NameRewritten`](Self::NameRewritten), for a preset.
    PresetNameRewritten {
        /// Its position.
        preset: usize,
    },
    /// Written, not read: an earlier preset has this one's bank and number, and its header
    /// states others.
    PresetRenumbered {
        /// Its position.
        preset: usize,
        /// The bank written.
        bank: u16,
        /// The number written.
        number: u16,
    },
    /// A sample is kept as read, at a rate under 400 Hz or over 50,000 Hz, which §7.10 advises
    /// against for what some hardware cannot reproduce. It is written as it is.
    ImpracticalRate {
        /// Its position.
        sample: usize,
    },
    /// A sample is left out, and every zone that names it.
    Sample {
        /// Its position.
        sample: usize,
        /// Why.
        fault: SampleFault,
    },
    /// A sample is mono: its link names a sample that is left out, or one that does not link
    /// back. Or, written and not read, it is one of a pair that instruments have the sides of
    /// only apart.
    Unlinked {
        /// The sample's position.
        sample: usize,
    },
    /// Points at the end of a sample's loop are now copies of those at its start, as a zone
    /// loops it (§6.3).
    LoopMatched {
        /// The sample's position.
        sample: usize,
    },
    /// A zone of an instrument is left out.
    Zone {
        /// The instrument's position.
        instrument: usize,
        /// The zone among those that are not global.
        zone: usize,
        /// Why: its sample is left out.
        fault: BankError,
    },
    /// An instrument is left out, and every preset zone that names it: none of its zones is
    /// left, or what remains is refused.
    Instrument {
        /// Its position.
        instrument: usize,
        /// Why.
        fault: BankError,
    },
    /// A zone is kept, and its address offsets (§8.1.2) start or end it outside its sample.
    /// In the file read they reached other sample data; a written file holds each sample apart,
    /// so what they reach there is not that data.
    OffsetOutside {
        /// The instrument's position.
        instrument: usize,
        /// The zone among those that are not global.
        zone: usize,
    },
    /// A preset zone is left out with the instrument it names.
    PresetZone {
        /// The preset's position.
        preset: usize,
        /// The zone among those that are not global.
        zone: usize,
    },
    /// A preset is left out: none of its zones is left, or what remains is refused.
    Preset {
        /// Its position.
        preset: usize,
        /// Why.
        fault: BankError,
    },
}

/// `text` as it may be written, if it may.
fn writable<const N: usize>(text: Text<'_>) -> Option<InfoText<N>> {
    InfoText::new(text.to_str().ok()?).ok()
}

/// An optional INFO string, listed when it cannot be kept.
fn optional<const N: usize>(
    text: Option<Text<'_>>,
    chunk: &[u8; 4],
    changes: &mut Vec<Change>,
) -> Option<InfoText<N>> {
    let kept = writable(text?);
    if kept.is_none() {
        changes.push(Change::Info {
            chunk: ChunkId(*chunk),
        });
    }
    kept
}

fn info(read: &Info<'_>, name: InfoText<255>, changes: &mut Vec<Change>) -> BankInfo {
    let name = read.name.and_then(writable).unwrap_or_else(|| {
        changes.push(Change::Name);
        name
    });
    let mut info = BankInfo::new(name);
    match writable(read.engine) {
        Some(engine) => info.engine = engine,
        None => changes.push(Change::Engine),
    }
    info.rom = read
        .rom
        .and_then(|(rom, version)| Some((optional(Some(rom), b"irom", changes)?, version)));
    info.date = optional(read.date, b"ICRD", changes);
    info.engineers = optional(read.engineers, b"IENG", changes);
    info.product = optional(read.product, b"IPRD", changes);
    info.copyright = optional(read.copyright, b"ICOP", changes);
    info.comments = optional(read.comments, b"ICMT", changes);
    info.tools = optional(read.tools, b"ISFT", changes);
    info
}

/// Where a sample that is kept has its points: the file's sample data, as points or as a
/// compressed stream, or the ROM.
enum Kept {
    Pcm {
        /// The points of the file's sample data.
        data: Range<usize>,
        /// The loop, counted from the first of them.
        range: Range<i64>,
    },
    Stream {
        /// The bytes of the file's `smpl`.
        bytes: Range<usize>,
        /// The number of points they decode to.
        length: u32,
        /// The loop, in those points.
        range: Range<i64>,
    },
    Rom(RomSpan),
}

/// A header that a bank can hold, before its points are copied.
struct Header {
    name: Name,
    kept: Kept,
    rate: SampleHz,
    original_key: Option<NoteNumber>,
    correction: i8,
    channel: SampleChannel,
}

/// The points and the loop of a header whose points are in the file.
fn pcm(sf2: &Sf2<'_>, span: PcmSpan) -> Result<Kept, SampleFault> {
    let at = |point: u32| usize::try_from(point).map_err(|_| SampleFault::Bounds);
    let (start, end) = (at(span.start)?, at(span.end)?);
    let frames = sf2.sample_data().frames().get();
    let outside = at(span.loop_start)? > frames || at(span.loop_end)? > frames;
    if start > end || end > frames || outside {
        return Err(SampleFault::Bounds);
    }
    let relative = |point: u32| i64::from(point) - i64::from(span.start);
    let range = relative(span.loop_start)..relative(span.loop_end);
    Ok(Kept::Pcm {
        data: start..end,
        range,
    })
}

/// The bytes, length and loop of a header of a compressed sample.
fn stream(sf2: &Sf2<'_>, span: CompressedSpan) -> Result<Kept, SampleFault> {
    let bytes = sf2.sample_data().stream(span).ok_or(SampleFault::Bounds)?;
    if ogg::vorbis_channels(bytes).ok_or(SampleFault::Stream)? != 1 {
        return Err(SampleFault::Channels);
    }
    let frames = ogg::vorbis_frames(bytes).ok_or(SampleFault::Stream)?;
    let length = u32::try_from(frames).map_err(|_| SampleFault::Long)?;
    let range = span.decoded_loop_start.into()..span.decoded_loop_end.into();
    Ok(Kept::Stream {
        bytes: span.byte_range(),
        length,
        range,
    })
}

fn header(sf2: &Sf2<'_>, header: &SampleHeader, has_rom: bool) -> Result<Header, SampleFault> {
    // A compressed sample in a ROM has no kind.
    let kind = header.kind.ok_or(SampleFault::UndefinedType)?;
    let kept = match header.source {
        SampleSource::Compressed(span) => stream(sf2, span)?,
        SampleSource::Pcm(span) if kind.rom => {
            if !has_rom {
                return Err(SampleFault::NoRom);
            }
            Kept::Rom(RomSpan::read(span)?)
        }
        SampleSource::Pcm(span) => pcm(sf2, span)?,
    };
    // Both are whole numbers: the header states a 32-bit rate, which the reader has made
    // nonzero, and a signed byte of cents.
    let rate = SampleHz::new(header.rate.get() as u32).expect("a parsed rate is not 0");
    Ok(Header {
        name: header.name,
        kept,
        rate,
        original_key: (!header.unpitched).then_some(header.original_key),
        correction: header.correction.get() as i8,
        channel: kind.channel,
    })
}

/// `ranges` with those that overlap or touch made one: in order, and no longer together than
/// what they are ranges of.
fn merged(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// The block that holds the range starting at `first`, the last that starts no later, and where
/// in it the range starts.
fn within<T>(blocks: &[(usize, T)], first: usize) -> (&T, usize) {
    let after = blocks.partition_point(|(start, _)| *start <= first);
    let (start, block) = &blocks[after - 1];
    (block, first - start)
}

/// The sample points the kept headers name, each point copied once: ranges that overlap are
/// copied as one block, so the whole is no longer than the file's sample data.
fn blocks(sf2: &Sf2<'_>, headers: &[Option<Header>]) -> Vec<(usize, Block)> {
    let ranges = headers.iter().flatten();
    let ranges = ranges.filter_map(|header| match &header.kept {
        Kept::Pcm { data, .. } => Some((data.start, data.end)),
        Kept::Stream { .. } | Kept::Rom(_) => None,
    });
    let data = sf2.sample_data();
    merged(ranges.collect())
        .into_iter()
        .map(|(start, end)| {
            let points = match data.wide_range(start..end) {
                Some(wide) => Points::Wide(wide),
                None => Points::Short(data.short_range(start..end)),
            };
            (start, points.into())
        })
        .collect()
}

/// The bytes of the streams the kept headers name, each byte copied once, as [`blocks`] does.
fn stream_blocks(sf2: &Sf2<'_>, headers: &[Option<Header>]) -> Vec<(usize, Arc<[u8]>)> {
    let ranges = headers.iter().flatten();
    let ranges = ranges.filter_map(|header| match &header.kept {
        Kept::Stream { bytes, .. } => Some((bytes.start, bytes.end)),
        Kept::Pcm { .. } | Kept::Rom(_) => None,
    });
    let data = sf2.sample_data();
    merged(ranges.collect())
        .into_iter()
        // Each range is in `smpl`, so each merged one is.
        .map(|(start, end)| (start, data.bytes_range(start..end).into()))
        .collect()
}

/// The sample of each header that is kept, at its place.
fn samples(sf2: &Sf2<'_>, has_rom: bool, changes: &mut Vec<Change>) -> Vec<Option<Slot>> {
    let headers: Vec<_> = sf2
        .samples()
        .iter()
        .enumerate()
        .map(|(at, read)| {
            header(sf2, read, has_rom)
                .map_err(|fault| changes.push(Change::Sample { sample: at, fault }))
                .ok()
        })
        .collect();
    let blocks = blocks(sf2, &headers);
    let streams = stream_blocks(sf2, &headers);
    headers
        .into_iter()
        .map(|header| {
            let header = header?;
            let content = match header.kept {
                Kept::Rom(rom) => Content::Rom(rom),
                Kept::Pcm { data, range } => {
                    let (block, first) = within(&blocks, data.start);
                    // The points are within a 32-bit span.
                    let length = data.len() as u32;
                    Content::Pcm(Pcm::view(block.clone(), first, length, range))
                }
                Kept::Stream {
                    bytes,
                    length,
                    range,
                } => {
                    let (block, first) = within(&streams, bytes.start);
                    let size = bytes.len();
                    Content::Stream(Stream::view(block.clone(), first, size, length, range))
                }
            };
            Some(Slot {
                sample: Sample {
                    name: header.name,
                    content,
                    rate: header.rate,
                    original_key: header.original_key,
                    correction: header.correction,
                },
                channel: header.channel,
            })
        })
        .collect()
}

/// Makes mono each sample whose link cannot be written.
fn relink(samples: &mut [Option<Slot>], changes: &mut Vec<Change>) {
    let channels: Vec<_> = samples
        .iter()
        .map(|slot| slot.as_ref().map(|s| s.channel))
        .collect();
    for (at, slot) in samples.iter_mut().enumerate() {
        let Some(slot) = slot else { continue };
        let Some(to) = linked_to(slot.channel) else {
            continue;
        };
        let back = sample_index(at);
        let other = channels.get(to.get()).copied().flatten();
        let holds = match slot.channel {
            SampleChannel::Left(_) => other == Some(SampleChannel::Right(back)),
            SampleChannel::Right(_) => other == Some(SampleChannel::Left(back)),
            _ => other.is_some(),
        };
        if !holds {
            slot.channel = SampleChannel::Mono;
            changes.push(Change::Unlinked { sample: at });
        }
    }
}

/// The rates §7.10 names as those any hardware reproduces.
const PRACTICAL: core::ops::RangeInclusive<u32> = 400..=50_000;

/// Lists each sample that breaks a minimum, and each at an impractical rate.
fn faults(bank: &Bank, changes: &mut Vec<Change>) {
    for (at, sample) in bank.samples() {
        if !PRACTICAL.contains(&sample.rate.get()) {
            changes.push(Change::ImpracticalRate { sample: at.get() });
        }
        if let Some(fault) = sample.fault() {
            changes.push(Change::BelowMinimum {
                sample: at.get(),
                fault,
            });
        }
    }
}

/// Matches the loop of each sample that a zone loops where its header says, when that loop meets
/// the minimum lengths.
fn match_loops(sf2: &Sf2<'_>, bank: &mut Bank, changes: &mut Vec<Change>) {
    for instrument in sf2.instruments() {
        let global = instrument.global.as_ref().map(|g| &g.sample_generators);
        for zone in &instrument.zones {
            let at = zone.sample.get();
            let Some(Some(slot)) = bank.samples.get_mut(at) else {
                continue;
            };
            let (_, start, end) = slot.sample.length_and_loop();
            let played = played_loop(global, &zone.sample_generators, (start, end));
            let legal = slot.sample.fault().is_none();
            if let Content::Pcm(pcm) = &mut slot.sample.content
                && let Some((_, false)) = played
                && legal
                && !pcm.is_matched()
            {
                pcm.force();
                changes.push(Change::LoopMatched { sample: at });
            }
        }
    }
}

/// Whether the address offsets of a zone start or end it outside its sample, when that sample
/// is in the file. A ROM sample's addresses stay the ROM's, so nothing is lost for one.
fn reaches_outside(bank: &Bank, global: Option<&SampleGenerators>, zone: &InstrumentZone) -> bool {
    let Some(sample) = bank.sample(zone.sample) else {
        return false;
    };
    let Content::Pcm(pcm) = &sample.content else {
        return false;
    };
    let length = i64::from(pcm.length());
    let offset = |field: fn(&SampleGenerators) -> Option<i16>| {
        let stated = field(&zone.sample_generators).or_else(|| global.and_then(field));
        i64::from(stated.unwrap_or(0))
    };
    let start = offset(|g| g.start) + 32_768 * offset(|g| g.start_coarse);
    let end = length + offset(|g| g.end) + 32_768 * offset(|g| g.end_coarse);
    [start, end].iter().any(|at| !(0..=length).contains(at))
}

fn instruments(sf2: &Sf2<'_>, bank: &mut Bank, changes: &mut Vec<Change>) {
    for (at, read) in sf2.instruments().iter().enumerate() {
        let mut instrument = Instrument {
            name: read.name,
            global: read.global.clone(),
            zones: Vec::new(),
        };
        // Each zone is tried alone, under the instrument's own global zone.
        let mut alone = instrument.clone();
        for (number, zone) in read.zones.iter().enumerate() {
            alone.zones.clear();
            alone.zones.push(zone.clone());
            match bank.check_instrument(&alone, Some(instrument_index(at))) {
                Ok(()) => {
                    let global = read.global.as_ref().map(|g| &g.sample_generators);
                    if reaches_outside(bank, global, zone) {
                        changes.push(Change::OffsetOutside {
                            instrument: at,
                            zone: number,
                        });
                    }
                    instrument.zones.push(zone.clone());
                }
                Err(fault) => changes.push(Change::Zone {
                    instrument: at,
                    zone: number,
                    fault,
                }),
            }
        }
        let kept = bank.check_instrument(&instrument, Some(instrument_index(at)));
        bank.instruments.push(match kept {
            Ok(()) => Some(instrument),
            Err(fault) => {
                changes.push(Change::Instrument {
                    instrument: at,
                    fault,
                });
                None
            }
        });
    }
}

/// Lists each zone whose offsets give a sample that meets the minimum lengths a loop that does
/// not.
fn zone_minimums(bank: &Bank, changes: &mut Vec<Change>) {
    for played in bank.played() {
        let Some(sample) = bank.sample(played.entry.sample) else {
            continue;
        };
        let (length, ..) = sample.length_and_loop();
        if sample.fault().is_none()
            && let Err(fault) = check_loop(length, played.range.0, played.range.1)
        {
            changes.push(Change::ZoneBelowMinimum {
                instrument: played.instrument.get(),
                zone: played.zone,
                fault,
            });
        }
    }
}

fn presets(sf2: &Sf2<'_>, bank: &mut Bank, changes: &mut Vec<Change>) {
    for (at, read) in sf2.presets().iter().enumerate() {
        let mut preset = read.clone();
        let mut zone = 0;
        preset.zones.retain(|z| {
            let kept = bank.instrument(z.instrument).is_some();
            if !kept {
                changes.push(Change::PresetZone { preset: at, zone });
            }
            zone += 1;
            kept
        });
        if let Err(fault) = bank.push_preset(preset) {
            changes.push(Change::Preset { preset: at, fault });
            bank.presets.push(None);
        }
    }
}

impl Bank {
    /// The bank `sf2` holds, and what could not be carried over as it was. A bank that needed
    /// no change answers an empty list: then only the layout of a written file differs from the
    /// one read.
    ///
    /// `name` names the bank when the file has no `INAM` that may be written (§5.3): the
    /// library makes up none.
    ///
    /// A compressed sample of a version 3 file is kept as the [`Stream`] of
    /// bytes it is, which a written file holds unchanged. Nothing is decoded: its length is the
    /// one its Ogg framing states.
    ///
    /// Nothing is repaired. A sample that breaks a minimum length of §7.10, or a loop around it,
    /// is kept as read, with its zones, and listed as [`Change::BelowMinimum`] or
    /// [`Change::ZoneBelowMinimum`]: §7.10 lets a reader leave one unplayed only where it cannot
    /// be played without artifacts, and software plays any length. A sample that a [`Bank`] does
    /// not hold (points outside the data, a compressed sample
    /// that is not a mono Ogg Vorbis stream of a known length) is left out with the zones that
    /// name it, and what that empties is left out too. Two things are changed rather than left out, and listed: a link to a
    /// sample that is gone, and the points around a loop that a zone plays.
    /// A rate under 400 Hz or over 50,000 Hz is kept and listed as
    /// [`Change::ImpracticalRate`]; a stated 0 has been read as 400 Hz, the nearest rate any
    /// hardware reproduces, and listed as [`Change::Ignored`].
    ///
    /// An instrument that has one side of a stereo pair without the other is carried over as it
    /// is: [`to_vec`](Self::to_vec) writes the pair as two mono samples, and refuses it only
    /// where another instrument has both sides, until that is put right with
    /// [`unlink`](Self::unlink) or [`set_instrument`](Self::set_instrument). So is a pair an instrument can sound twice, which is put right
    /// with [`set_instrument`](Self::set_instrument). Names two things share and presets with one
    /// bank and number are kept as read too, and written apart.
    #[must_use]
    pub fn from_sf2(sf2: &Sf2<'_>, name: InfoText<255>) -> (Self, Vec<Change>) {
        let mut changes: Vec<_> = sf2.ignored().iter().map(|&i| Change::Ignored(i)).collect();
        let info = info(sf2.info(), name, &mut changes);
        let has_rom = info.rom.is_some();
        let mut bank = Self::new(info.name.clone());
        bank.info = info;
        bank.samples = samples(sf2, has_rom, &mut changes);
        relink(&mut bank.samples, &mut changes);
        faults(&bank, &mut changes);
        match_loops(sf2, &mut bank, &mut changes);
        instruments(sf2, &mut bank, &mut changes);
        zone_minimums(&bank, &mut changes);
        presets(sf2, &mut bank, &mut changes);
        (bank, changes)
    }
}
