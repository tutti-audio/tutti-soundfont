//! A [`Bank`] from a bank that was read.

use crate::bank::Sf2;
use crate::bank_info::BankInfo;
use crate::content::{
    Block, Content, Pcm, Points, RomSpan, Sample, SampleFault, SampleHz, check_length, check_loop,
};
use crate::error::ChunkId;
use crate::generator::SampleGenerators;
use crate::ignored::Ignored;
use crate::info::Info;
use crate::owned::{Bank, BankError, Slot, instrument_index, linked_to, played_loop, sample_index};
use crate::sample::{Name, PcmSpan, SampleChannel, SampleHeader, SampleSource};
use crate::text::{InfoText, Text};
use crate::zone::{Instrument, InstrumentZone};
use alloc::vec::Vec;
use core::ops::Range;
use tutti_midi1::channel_voice::NoteNumber;

/// One thing [`Bank::from_sf2`] could not carry over as it was. A position is one in the
/// parsed bank's lists, and the same one in the [`Bank`], which keeps the place of what it
/// leaves out empty.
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
    /// A sample is left out, and every zone that names it.
    Sample {
        /// Its position.
        sample: usize,
        /// Why.
        fault: SampleFault,
    },
    /// A sample is mono: its link names a sample that is left out, or one that does not link
    /// back.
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
        /// Why: its sample is left out, or the loop it plays is under the minimum lengths.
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

/// Where a sample that is kept has its points: the file's sample data, or the ROM.
enum Kept {
    Pcm {
        /// The points of the file's sample data.
        data: Range<usize>,
        /// The loop, counted from the first of them.
        range: Range<u32>,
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
    if start > end || end > sf2.sample_data().frames().get() {
        return Err(SampleFault::Bounds);
    }
    let relative = |point: u32, fault| point.checked_sub(span.start).ok_or(fault);
    let range = relative(span.loop_start, SampleFault::LoopStart)?
        ..relative(span.loop_end, SampleFault::LoopLength)?;
    check_length(end - start)?;
    check_loop((end - start) as i64, range.start.into(), range.end.into())?;
    Ok(Kept::Pcm {
        data: start..end,
        range,
    })
}

fn header(sf2: &Sf2<'_>, header: &SampleHeader, has_rom: bool) -> Result<Header, SampleFault> {
    let SampleSource::Pcm(span) = header.source else {
        return Err(SampleFault::Compressed);
    };
    let kind = header.kind.ok_or(SampleFault::UndefinedType)?;
    let kept = if kind.rom {
        if !has_rom {
            return Err(SampleFault::NoRom);
        }
        Kept::Rom(RomSpan::new(span)?)
    } else {
        pcm(sf2, span)?
    };
    // Both are whole numbers: the header states a 32-bit rate and a signed byte of cents.
    let rate = SampleHz::new(header.rate.get() as u32).ok_or(SampleFault::Rate)?;
    Ok(Header {
        name: header.name,
        kept,
        rate,
        original_key: (!header.unpitched).then_some(header.original_key),
        correction: header.correction.get() as i8,
        channel: kind.channel,
    })
}

/// The sample data the kept headers name, each point copied once: ranges that overlap are
/// copied as one block, so the whole is no longer than the file's sample data.
fn blocks(sf2: &Sf2<'_>, headers: &[Option<Header>]) -> Vec<(usize, Block)> {
    let mut ranges: Vec<_> = headers
        .iter()
        .flatten()
        .filter_map(|header| match &header.kept {
            Kept::Pcm { data, .. } => Some((data.start, data.end)),
            Kept::Rom(_) => None,
        })
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let data = sf2.sample_data();
    merged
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
    headers
        .into_iter()
        .map(|header| {
            let header = header?;
            let content = match header.kept {
                Kept::Rom(rom) => Content::Rom(rom),
                Kept::Pcm { data, range } => {
                    // Every range lies in one block: the last that starts no later than it.
                    let after = blocks.partition_point(|(start, _)| *start <= data.start);
                    let (start, block) = &blocks[after - 1];
                    let length = data.len() as u32;
                    let first = data.start - start;
                    Content::Pcm(Pcm::view(block.clone(), first, length, range))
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

/// Matches the loop of each sample that a zone loops where its header says.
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
            if let Content::Pcm(pcm) = &mut slot.sample.content
                && let Some((_, false)) = played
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
                    fault: match fault {
                        BankError::Loop { fault, .. } => BankError::Loop {
                            instrument: Some(instrument_index(at)),
                            zone: number,
                            fault,
                        },
                        other => other,
                    },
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
    /// Nothing is repaired. A sample that a [`Bank`] does not hold (§7.10's minimum lengths and
    /// span of rates,
    /// points outside the data, a compressed sample, which this crate does not write) is left
    /// out with the zones that name it, and what that empties is left out too. Two things are
    /// changed rather than left out, and listed: a link to a sample that is gone, and the points
    /// around a loop that a zone plays.
    ///
    /// An instrument that has one side of a stereo pair without the other is carried over as it
    /// is: [`to_vec`](Self::to_vec) refuses it until the instrument has both or the pair is
    /// [unlinked](Self::unlink). So are names two things share, presets with one bank and number
    /// and a pair an instrument can sound twice: each is kept as read, refused when written, and
    /// put right with the `set_` methods.
    #[must_use]
    pub fn from_sf2(sf2: &Sf2<'_>, name: InfoText<255>) -> (Self, Vec<Change>) {
        let mut changes: Vec<_> = sf2.ignored().iter().map(|&i| Change::Ignored(i)).collect();
        let info = info(sf2.info(), name, &mut changes);
        let has_rom = info.rom.is_some();
        let mut bank = Self::new(info.name.clone());
        bank.info = info;
        bank.samples = samples(sf2, has_rom, &mut changes);
        relink(&mut bank.samples, &mut changes);
        match_loops(sf2, &mut bank, &mut changes);
        instruments(sf2, &mut bank, &mut changes);
        presets(sf2, &mut bank, &mut changes);
        (bank, changes)
    }
}
