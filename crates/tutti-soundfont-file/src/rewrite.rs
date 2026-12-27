//! The header data a written file states otherwise than the bank has it, so that it complies:
//! loops no zone plays, links of pairs nothing plays as pairs, repeated names and repeated preset
//! numbers. No audio is changed.

use crate::convert::Change;
use crate::owned::Bank;
use crate::sample::Name;
use crate::zone::Preset;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::vec::Vec;

/// The most bytes of a rewritten name, which a zero byte then ends.
const MOST_NAMED: usize = 19;
/// The last preset number a MIDI message can name.
const LAST_PROGRAM: u16 = 127;

/// What is rewritten, each under its place in the bank.
#[derive(Debug, Default)]
pub(crate) struct Rewrites {
    /// The samples whose loops are stated 8 points in from each end, in order.
    pub(crate) loops: Vec<usize>,
    /// The samples written mono.
    pub(crate) mono: BTreeSet<usize>,
    pub(crate) sample_names: BTreeMap<usize, Name>,
    pub(crate) instrument_names: BTreeMap<usize, Name>,
    pub(crate) preset_names: BTreeMap<usize, Name>,
    /// The bank and the number of a preset.
    pub(crate) numbers: BTreeMap<usize, (u16, u16)>,
}

impl Rewrites {
    /// Each rewrite as a change.
    pub(crate) fn changes(&self) -> Vec<Change> {
        let loops = self.loops.iter();
        let loops = loops.map(|&sample| Change::LoopRewritten { sample });
        let mono = self.mono.iter();
        let mono = mono.map(|&sample| Change::Unlinked { sample });
        let samples = self.sample_names.keys();
        let samples = samples.map(|&sample| Change::NameRewritten { sample });
        let instruments = self.instrument_names.keys();
        let instruments =
            instruments.map(|&instrument| Change::InstrumentNameRewritten { instrument });
        let presets = self.preset_names.keys();
        let presets = presets.map(|&preset| Change::PresetNameRewritten { preset });
        let numbers = self.numbers.iter();
        let numbers = numbers.map(|(&preset, &(bank, number))| Change::PresetRenumbered {
            preset,
            bank,
            number,
        });
        loops
            .chain(mono)
            .chain(samples)
            .chain(instruments)
            .chain(presets)
            .chain(numbers)
            .collect()
    }
}

/// A new name for each name that an earlier place has, by place: the name, cut to fit, with
/// `~2`, or the first such number that makes a name no place has or is given.
fn unique(names: impl Iterator<Item = (usize, Name)>) -> BTreeMap<usize, Name> {
    let names: Vec<_> = names.collect();
    let mut taken: BTreeSet<_> = names.iter().map(|(_, name)| name.field()).collect();
    let mut first = BTreeSet::new();
    let mut renamed = BTreeMap::new();
    for (place, name) in names {
        if first.insert(name.field()) {
            continue;
        }
        let field = name.field();
        let length = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        // A bank has at most 65535 of a kind, so a number of five digits is always free.
        let free = (2_u32..).find_map(|n| {
            let suffix = format!("~{n}");
            let kept = length.min(MOST_NAMED - suffix.len());
            let mut new = [0; 20];
            new[..kept].copy_from_slice(&field[..kept]);
            new[kept..kept + suffix.len()].copy_from_slice(suffix.as_bytes());
            taken.insert(new).then_some(new)
        });
        if let Some(new) = free {
            renamed.insert(place, Name::from_field(new));
        }
    }
    renamed
}

/// A bank and number for each preset whose own an earlier one has, by place.
///
/// The earlier one stays the active one (§7.2), so what a MIDI message selected it still does.
/// A preset that a message could name moves to a free bank and number that one can name: its own
/// number in the highest free bank, else another number. A percussion preset stays in bank 128.
/// One that no message could name, or finds no free place, goes where none can name it.
fn renumbered(presets: impl Iterator<Item = (usize, (u16, u16))>) -> BTreeMap<usize, (u16, u16)> {
    let presets: Vec<_> = presets.collect();
    let mut taken: BTreeSet<_> = presets.iter().map(|&(_, slot)| slot).collect();
    let mut first = BTreeSet::new();
    let mut moved = BTreeMap::new();
    for (place, slot @ (bank, number)) in presets {
        if first.insert(slot) {
            continue;
        }
        let banks = match bank {
            Preset::PERCUSSION_BANK => Preset::PERCUSSION_BANK..=Preset::PERCUSSION_BANK,
            _ => 0..=LAST_PROGRAM,
        };
        let playable = bank <= Preset::PERCUSSION_BANK && number <= LAST_PROGRAM;
        let numbers = core::iter::once(number).chain((0..=LAST_PROGRAM).rev());
        let named = playable.then(|| {
            numbers.flat_map(move |number| banks.clone().rev().map(move |bank| (bank, number)))
        });
        let unnamed = (Preset::PERCUSSION_BANK + 1..=u16::MAX)
            .rev()
            .flat_map(move |bank| {
                let numbers = core::iter::once(number).chain(0..=u16::MAX);
                numbers.map(move |number| (bank, number))
            });
        let mut places = named.into_iter().flatten().chain(unnamed);
        if let Some(free) = places.find(|free| !taken.contains(free)) {
            taken.insert(free);
            moved.insert(place, free);
        }
    }
    moved
}

impl Bank {
    /// What to rewrite, given the loops and the pairs: with them, the names and preset numbers,
    /// so that presets, instruments and samples each have names of their own and presets a bank
    /// and number of their own (§7.2, §7.6, §7.10).
    pub(crate) fn rewrites(&self, loops: Vec<usize>, mono: BTreeSet<usize>) -> Rewrites {
        Rewrites {
            loops,
            mono,
            sample_names: unique(self.samples().map(|(at, s)| (at.get(), s.name))),
            instrument_names: unique(self.instruments().map(|(at, i)| (at.get(), i.name))),
            preset_names: unique(self.presets().map(|(at, p)| (at.get(), p.name))),
            numbers: renumbered(self.presets().map(|(at, p)| (at.get(), (p.bank, p.number)))),
        }
    }
}
