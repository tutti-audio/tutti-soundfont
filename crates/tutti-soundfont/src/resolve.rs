//! Laying a preset's zones over its instruments' (§9.4) and pairing linked samples (§7.10).

use crate::bank::{BankError, Region};
use crate::layer::{GENERATORS, Layer};
use crate::modulator::{self, Root};
use crate::pool::Stored;
use alloc::vec;
use alloc::vec::Vec;
use tutti_dsp_sample::{Loop, LoopMode, SampleLayout};
use tutti_soundfont_file::{
    Instrument, InstrumentGlobal, InstrumentZone, KeyRange, PcmSpan, Preset, PresetZone,
    SampleChannel, SampleGenerators, SampleHeader, SampleIndex, SampleMode, ValueGenerator,
    ValueGenerators, VelocityRange,
};
use tutti_units::Samples;

/// The amount that stands for no time (§8.1.2).
const INSTANT: i16 = -32_768;

/// The generators §8.1.2 gives -32768 that meaning.
const TIMES: [ValueGenerator; 8] = [
    ValueGenerator::DelayModLfo,
    ValueGenerator::DelayVibLfo,
    ValueGenerator::DelayModEnv,
    ValueGenerator::AttackModEnv,
    ValueGenerator::HoldModEnv,
    ValueGenerator::DelayVolEnv,
    ValueGenerator::AttackVolEnv,
    ValueGenerator::HoldVolEnv,
];

/// The points of one coarse address offset (§8.1.2).
const COARSE: i64 = 32_768;

/// What of a file's model the presets are laid over.
#[derive(Clone, Copy)]
pub(crate) struct Model<'a> {
    pub(crate) instruments: &'a [Instrument],
    pub(crate) samples: &'a [SampleHeader],
}

/// The first of `local` and `global` that is stated (§9.4).
fn stated<T>(local: Option<T>, global: Option<T>) -> Option<T> {
    local.or(global)
}

/// What an instrument zone says, its global zone filling what it does not state.
fn sample_generators(
    local: &SampleGenerators,
    global: Option<&SampleGenerators>,
) -> SampleGenerators {
    let global = global.copied().unwrap_or_default();
    SampleGenerators {
        start: stated(local.start, global.start),
        end: stated(local.end, global.end),
        loop_start: stated(local.loop_start, global.loop_start),
        loop_end: stated(local.loop_end, global.loop_end),
        start_coarse: stated(local.start_coarse, global.start_coarse),
        end_coarse: stated(local.end_coarse, global.end_coarse),
        loop_start_coarse: stated(local.loop_start_coarse, global.loop_start_coarse),
        loop_end_coarse: stated(local.loop_end_coarse, global.loop_end_coarse),
        key: stated(local.key, global.key),
        velocity: stated(local.velocity, global.velocity),
        mode: stated(local.mode, global.mode),
        exclusive_class: stated(local.exclusive_class, global.exclusive_class),
        root_key: stated(local.root_key, global.root_key),
    }
}

/// The layout of the sample at `span` in a view of `frames` points, or `None` if nothing plays.
fn layout(span: PcmSpan, set: &SampleGenerators, frames: usize) -> Option<SampleLayout> {
    // A point moved by its offsets, counted from the header's start.
    let moved = |point: u32, fine: Option<i16>, coarse: Option<i16>| {
        let offset = i64::from(fine.unwrap_or(0)) + COARSE * i64::from(coarse.unwrap_or(0));
        i64::from(point) - i64::from(span.start) + offset
    };
    // A view's length is a `usize`, and the clamp is between 0 and it.
    let most = i64::try_from(frames).unwrap_or(i64::MAX);
    let inside = |point: i64| point.clamp(0, most) as usize;
    let start = inside(moved(span.start, set.start, set.start_coarse));
    let end = inside(moved(span.end, set.end, set.end_coarse));
    // A loop point is not moved to an edge: that would make a loop the bank does not state.
    let point = |point: i64| usize::try_from(point).ok();
    let loop_start = point(moved(
        span.loop_start,
        set.loop_start,
        set.loop_start_coarse,
    ));
    let loop_end = point(moved(span.loop_end, set.loop_end, set.loop_end_coarse));
    let whole = SampleLayout::new(Samples::new(frames)).ok()?;
    let region = whole
        .with_region(Samples::new(start)..Samples::new(end))
        .ok()?;
    let looped = loop_start
        .zip(loop_end)
        .filter(|&(from, to)| start <= from && to <= end)
        .and_then(|(from, to)| Loop::new(Samples::new(from)..Samples::new(to)).ok());
    let mode = match (set.mode, looped) {
        (Some(SampleMode::Continuous), Some(looped)) => LoopMode::Continuous(looped),
        (Some(SampleMode::UntilRelease), Some(looped)) => LoopMode::UntilRelease(looped),
        _ => LoopMode::NoLoop,
    };
    region.with_loop(mode).ok()
}

/// The amounts of one level: a local zone's over its global zone's.
#[derive(Debug, Clone, Copy)]
struct Level<'a> {
    local: &'a ValueGenerators,
    global: Option<&'a ValueGenerators>,
}

impl Level<'_> {
    fn get(self, generator: ValueGenerator) -> Option<i16> {
        stated(
            self.local.get(generator),
            self.global.and_then(|global| global.get(generator)),
        )
    }
}

/// A layer and what pairs it, before the pairs of one preset zone are made.
struct Zoned {
    layer: Layer,
    keys: KeyRange,
    velocities: VelocityRange,
    class: Option<tutti_soundfont_file::ExclusiveClass>,
    channel: SampleChannel,
}

/// What one preset zone brings to each zone of its instrument.
struct Above<'a> {
    zone: &'a PresetZone,
    generators: Option<&'a ValueGenerators>,
    modulators: Vec<Root>,
}

/// The layer of one preset zone over one instrument zone, if anything can sound.
fn zoned(
    model: Model<'_>,
    stored: &[Option<Stored>],
    defaults: &[Root],
    above: &Above<'_>,
    ranges: (KeyRange, VelocityRange),
    zone: &InstrumentZone,
    global: Option<&InstrumentGlobal>,
) -> Result<Option<Zoned>, BankError> {
    let header = &model.samples[zone.sample.get()];
    // A sample of an unknown type, or one in a ROM the file does not carry, has nothing to play
    // (§5.4, §10.3).
    let Some(kind) = header.kind.filter(|kind| !kind.rom) else {
        return Ok(None);
    };
    // A preset that uses an unusable sample gets no layer at all.
    let Some(Some(Stored { span, view })) = stored.get(zone.sample.get()).cloned() else {
        return Ok(None);
    };
    let set = sample_generators(
        &zone.sample_generators,
        global.map(|global| &global.sample_generators),
    );
    let Some(layout) = layout(span, &set, view.len()) else {
        return Ok(None);
    };

    // The default modulators, then the global zone's over them, then the local zone's (§9.5.1).
    let mut modulators = defaults.to_vec();
    if let Some(global) = global {
        modulator::replace(&mut modulators, modulator::trees(&global.modulators)?);
    }
    modulator::replace(&mut modulators, modulator::trees(&zone.modulators)?);
    modulator::add(&mut modulators, &above.modulators);

    let instrument = Level {
        local: &zone.generators,
        global: global.map(|global| &global.generators),
    };
    let added = Level {
        local: &above.zone.generators,
        global: above.generators,
    };
    let mut sums = [0; GENERATORS];
    let mut instant = 0;
    for &generator in ValueGenerator::ALL {
        let own = instrument.get(generator);
        if own == Some(INSTANT) && TIMES.contains(&generator) {
            instant |= 1 << generator as u64;
        }
        let absolute = own.unwrap_or(generator.default_amount());
        sums[generator as usize] =
            i32::from(absolute) + i32::from(added.get(generator).unwrap_or(0));
    }

    let layer = Layer {
        sample: zone.sample,
        sums,
        instant,
        view,
        layout,
        sample_rate: header.sample_rate,
        correction: header.correction,
        root_key: set.root_key.flatten().unwrap_or(header.original_key),
        forced_key: set.key.flatten(),
        forced_velocity: set.velocity.flatten(),
        modulators: modulator::flatten(&modulators),
    };
    Ok(Some(Zoned {
        layer,
        keys: ranges.0,
        velocities: ranges.1,
        class: set.exclusive_class.flatten(),
        channel: kind.channel,
    }))
}

/// The position of the other half of the pair `zones[at]` belongs to: the first untaken zone
/// whose sample links back to it, over the same keys and velocities.
fn partner(zones: &[Zoned], taken: &[bool], at: usize) -> Option<usize> {
    let one = &zones[at];
    zones.iter().enumerate().position(|(other, two)| {
        let linked = match (one.channel, two.channel) {
            (SampleChannel::Left(right), SampleChannel::Right(left))
            | (SampleChannel::Right(left), SampleChannel::Left(right)) => {
                let (here, there) = (one.layer.sample, two.layer.sample);
                (right == there && left == here) || (right == here && left == there)
            }
            _ => false,
        };
        !taken[other] && linked && one.keys == two.keys && one.velocities == two.velocities
    })
}

/// The regions of one preset zone: each mono layer by itself, each linked pair together with the
/// left layer first, in the order of the first of each.
fn regions(mut zones: Vec<Zoned>, out: &mut Vec<Region>) {
    let mut taken = vec![false; zones.len()];
    let mut groups = Vec::new();
    for at in 0..zones.len() {
        if taken[at] {
            continue;
        }
        taken[at] = true;
        let other = partner(&zones, &taken, at);
        if let Some(other) = other {
            taken[other] = true;
        }
        groups.push(match other {
            Some(other) if matches!(zones[at].channel, SampleChannel::Right(_)) => {
                (other, Some(at))
            }
            _ => (at, other),
        });
    }
    let mut zones: Vec<Option<Zoned>> = zones.drain(..).map(Some).collect();
    for (first, second) in groups {
        let Some(first) = zones[first].take() else {
            continue;
        };
        let second = second.and_then(|second| zones[second].take());
        // The right half's class, else the left's: the pair is one note of one class.
        let class = second
            .as_ref()
            .and_then(|second| second.class)
            .or(first.class);
        out.push(Region {
            keys: first.keys,
            velocities: first.velocities,
            class,
            layers: core::iter::once(first.layer)
                .chain(second.map(|second| second.layer))
                .collect(),
        });
    }
}

/// Appends the regions of `preset`, in file order.
pub(crate) fn preset(
    model: Model<'_>,
    stored: &[Option<Stored>],
    defaults: &[Root],
    preset: &Preset,
    out: &mut Vec<Region>,
) -> Result<(), BankError> {
    // The description of version 3 has a reader reject every instrument and preset that uses a
    // sample it cannot decode.
    let unusable = |sample: SampleIndex| matches!(stored.get(sample.get()), Some(None));
    if preset.zones.iter().any(|zone| {
        model.instruments[zone.instrument.get()]
            .zones
            .iter()
            .any(|zone| unusable(zone.sample))
    }) {
        return Ok(());
    }
    let global = preset.global.as_ref();
    for preset_zone in &preset.zones {
        let instrument = &model.instruments[preset_zone.instrument.get()];
        let shared = instrument.global.as_ref();
        let keys = stated(preset_zone.keys, global.and_then(|g| g.keys)).unwrap_or(KeyRange::FULL);
        let velocities = stated(preset_zone.velocities, global.and_then(|g| g.velocities))
            .unwrap_or(VelocityRange::FULL);
        let mut modulators = match global {
            Some(global) => modulator::trees(&global.modulators)?,
            None => Vec::new(),
        };
        modulator::replace(&mut modulators, modulator::trees(&preset_zone.modulators)?);
        let above = Above {
            zone: preset_zone,
            generators: global.map(|g| &g.generators),
            modulators,
        };
        let zones = instrument
            .zones
            .iter()
            .filter_map(|zone| {
                let own = stated(zone.keys, shared.and_then(|g| g.keys)).unwrap_or(KeyRange::FULL);
                let own_velocities = stated(zone.velocities, shared.and_then(|g| g.velocities))
                    .unwrap_or(VelocityRange::FULL);
                // A preset's ranges filter the instrument's (§9.4).
                let ranges = (keys.intersect(own)?, velocities.intersect(own_velocities)?);
                zoned(model, stored, defaults, &above, ranges, zone, shared).transpose()
            })
            .collect::<Result<_, _>>()?;
        regions(zones, out);
    }
    Ok(())
}
