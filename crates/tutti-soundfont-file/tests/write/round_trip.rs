//! Writing is a fixed point, and a written bank reads back as itself.

use crate::text;
use tutti_buffers::I24;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{
    Bank, Change, Content, Controller, Curve, Destination, Direction, ExclusiveClass, InfoText,
    Instrument, InstrumentGlobal, InstrumentZone, KeyRange, Modulator, ModulatorIndex, Name, Pcm,
    PcmSpan, Points, Polarity, Preset, PresetGlobal, PresetZone, RomSpan, Sample, SampleChannel,
    SampleGenerators, SampleHz, SampleIndex, SampleMode, Source, SourceController, Transform,
    ValueGenerator, ValueGenerators, VelocityRange, Version, parse,
};
use tutti_soundfont_file_testing as testing;

/// Writes `bank`, reads it, and writes what was read: the two files are the same and nothing
/// was ignored or changed on the way. Answers the bank that was read.
#[track_caller]
fn fixed_point(bank: &Bank) -> Bank {
    let first = bank.to_vec().expect("the bank is written").0;
    let read = parse(&first).expect("a written file is read");
    assert_eq!(read.ignored(), []);
    let (again, changes) = Bank::from_sf2(&read, text("fallback"));
    // A bank may move a zone's start or end outside its sample, or have a sample at a rate
    // some hardware cannot reproduce: each is listed, and kept.
    let other: Vec<_> = changes
        .iter()
        .filter(|change| {
            !matches!(
                change,
                Change::OffsetOutside { .. } | Change::ImpracticalRate { .. }
            )
        })
        .collect();
    assert!(other.is_empty(), "{other:?}");
    assert!(
        again.to_vec().expect("written again").0 == first,
        "the second file differs from the first"
    );
    again
}

/// xorshift64*, from a fixed seed.
struct Random {
    state: u64,
    /// How many names and preset numbers have been given out: each is told apart by it.
    given: u16,
}

impl Random {
    fn next(&mut self) -> u64 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        self.state.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number in `0..count`.
    fn below(&mut self, count: usize) -> usize {
        (self.next() >> 32) as usize % count
    }

    fn chance(&mut self) -> bool {
        self.below(3) == 0
    }

    fn maybe<T>(&mut self, value: impl FnOnce(&mut Self) -> T) -> Option<T> {
        self.chance().then(|| value(self))
    }

    fn short(&mut self) -> i16 {
        self.next() as i16
    }

    fn u7(&mut self) -> U7 {
        U7::new(self.below(128) as u8).expect("seven bits")
    }

    fn key(&mut self) -> NoteNumber {
        NoteNumber::new(self.below(128) as u8).expect("a key")
    }

    fn seeded(state: u64) -> Self {
        Self { state, given: 0 }
    }

    /// A number no other call has answered.
    fn number(&mut self) -> u16 {
        self.given += 1;
        self.given
    }

    fn name(&mut self) -> Name {
        let length = self.below(14);
        let text: String = (0..length)
            .map(|_| char::from(b' ' + self.below(95) as u8))
            .collect();
        Name::new(&format!("{}:{text}", self.number())).expect("a name")
    }

    fn string<const N: usize>(&mut self) -> InfoText<N> {
        let length = 1 + self.below(12);
        let text: String = (0..length)
            .map(|_| char::from(1 + self.below(127) as u8))
            .collect();
        InfoText::new(&text).expect("a text")
    }

    fn keys(&mut self) -> Option<KeyRange> {
        self.maybe(|r| {
            let (a, b) = (r.key(), r.key());
            KeyRange::new(a.min(b), a.max(b)).expect("in order")
        })
    }

    fn velocities(&mut self) -> Option<VelocityRange> {
        self.maybe(|r| {
            let (a, b) = (r.u7(), r.u7());
            VelocityRange::new(a.min(b), a.max(b)).expect("in order")
        })
    }

    fn values(&mut self) -> ValueGenerators {
        let mut values = ValueGenerators::default();
        for &generator in ValueGenerator::ALL {
            if self.chance() {
                values.set(generator, self.short());
            }
        }
        values
    }

    fn source(&mut self) -> Source {
        let controllers = [
            Controller::None,
            Controller::NoteOnVelocity,
            Controller::NoteOnKey,
            Controller::PolyPressure,
            Controller::ChannelPressure,
            Controller::PitchWheel,
            Controller::PitchWheelSensitivity,
        ];
        let controller = match self.below(controllers.len() + 2) {
            at if at < controllers.len() => controllers[at],
            _ => {
                SourceController::new(self.u7()).map_or(Controller::None, Controller::ControlChange)
            }
        };
        Source {
            controller,
            direction: [Direction::Positive, Direction::Negative][self.below(2)],
            polarity: [Polarity::Unipolar, Polarity::Bipolar][self.below(2)],
            curve: [Curve::Linear, Curve::Concave, Curve::Convex, Curve::Switch][self.below(4)],
        }
    }

    /// Modulators of one zone, each with a destination or a source of its own, the later ones
    /// at times chained into the first.
    fn modulators(&mut self) -> Vec<Modulator> {
        let count = if self.chance() { 1 + self.below(5) } else { 0 };
        let mut out: Vec<Modulator> = Vec::new();
        for at in 0..count {
            let mut one = Modulator {
                source: self.source(),
                destination: Destination::Generator(ValueGenerator::ALL[at * 7]),
                amount: self.short(),
                amount_source: self.source(),
                transform: [Transform::Linear, Transform::Absolute][self.below(2)],
            };
            if at > 0 && self.chance() {
                // Into the one before, which now reads its links.
                out[at - 1].source.controller = Controller::Link;
                one.destination = Destination::Link(ModulatorIndex::new(at - 1));
            }
            out.push(one);
        }
        // Two links into one place may not state the same three things.
        let distinct = |(at, m): (usize, &Modulator)| {
            out[..at].iter().all(|other| {
                (other.source, other.destination, other.amount_source)
                    != (m.source, m.destination, m.amount_source)
            })
        };
        assert!(out.iter().enumerate().all(distinct));
        out
    }

    /// The sample generators of an instrument zone. A loop offset is within the margins the
    /// generated loops leave.
    fn sample_generators(&mut self) -> SampleGenerators {
        SampleGenerators {
            start: self.maybe(Self::short),
            end: self.maybe(Self::short),
            loop_start: self.maybe(|r| r.below(9) as i16 - 4),
            loop_end: self.maybe(|r| r.below(9) as i16 - 4),
            start_coarse: self.maybe(Self::short),
            end_coarse: self.maybe(Self::short),
            loop_start_coarse: self.maybe(|_| 0),
            loop_end_coarse: self.maybe(|_| 0),
            key: self.maybe(|r| r.maybe(Self::key)),
            velocity: self.maybe(|r| r.maybe(Self::u7)),
            mode: self.maybe(|r| {
                let modes = [
                    SampleMode::NoLoop,
                    SampleMode::Continuous,
                    SampleMode::UntilRelease,
                ];
                modes[r.below(3)]
            }),
            exclusive_class: self.maybe(|r| ExclusiveClass::new(r.below(128) as u8)),
            root_key: self.maybe(|r| r.maybe(Self::key)),
        }
    }

    /// A sample with a set loop 16 points in from each end or more, or a ROM sample.
    fn sample(&mut self, wide: bool) -> Sample {
        let length = 80 + self.below(40);
        let start = 16 + self.below(8) as u32;
        let end = length as u32 - 16 - self.below(8) as u32;
        let content = if self.below(8) == 0 {
            let first = self.below(1_000_000) as u32;
            let span = PcmSpan {
                start: first,
                end: first + length as u32,
                loop_start: first + start,
                loop_end: first + end,
            };
            Content::Rom(RomSpan::new(span).expect("a ROM sample"))
        } else {
            let points: Points = if wide {
                let point = |_| I24::new(self.below(1 << 24) as i32 - (1 << 23));
                let points: Option<Vec<_>> = (0..length).map(point).collect();
                points.expect("24 bits").into()
            } else {
                let points: Vec<_> = (0..length).map(|_| self.short()).collect();
                points.into()
            };
            let pcm = Pcm::new(points).and_then(|pcm| pcm.looped(start..end));
            Content::Pcm(pcm.expect("a loop"))
        };
        Sample {
            name: self.name(),
            content,
            sample_rate: SampleHz::new(1 + self.below(200_000) as u32).expect("a rate"),
            original_key: self.maybe(Self::key),
            correction: self.next() as i8,
        }
    }

    /// A bank of one point width, or of both when `mixed`.
    fn bank(&mut self, mixed: bool) -> Bank {
        let mut bank = Bank::new(self.string());
        let mut info = bank.info().clone();
        info.rom = Some((self.string(), Version { major: 2, minor: 8 }));
        info.engine = self.string();
        info.date = self.maybe(Self::string);
        info.engineers = self.maybe(Self::string);
        info.product = self.maybe(Self::string);
        info.copyright = self.maybe(Self::string);
        info.comments = self.maybe(Self::string);
        info.tools = self.maybe(Self::string);
        bank.set_info(info).expect("an INFO list");

        let wide = self.chance();
        let width = |r: &mut Self| if mixed { r.chance() } else { wide };
        // Each group goes into an instrument whole.
        let mut groups: Vec<Vec<SampleIndex>> = Vec::new();
        for _ in 0..1 + self.below(4) {
            let wide = width(self);
            groups.push(match self.below(4) {
                0 => {
                    let (left, right) = (self.sample(wide), self.sample(wide));
                    bank.push_pair(left, right).expect("a pair").to_vec()
                }
                1 => {
                    let ring = (0..2 + self.below(3)).map(|_| self.sample(wide)).collect();
                    bank.push_ring(ring).expect("a ring")
                }
                _ => vec![bank.push_sample(self.sample(wide)).expect("a sample")],
            });
        }

        let mut instruments = Vec::new();
        for _ in 0..1 + self.below(4) {
            let mut zones = Vec::new();
            // A pair goes in once, so that no note can sound it twice.
            let mut used = Vec::new();
            for _ in 0..1 + self.below(3) {
                let group = self.below(groups.len());
                let pair = matches!(bank.channel(groups[group][0]), Some(SampleChannel::Left(_)));
                if pair && used.contains(&group) {
                    continue;
                }
                used.push(group);
                for &sample in &groups[group] {
                    zones.push(InstrumentZone {
                        keys: self.keys(),
                        velocities: self.velocities(),
                        generators: self.values(),
                        sample_generators: self.sample_generators(),
                        modulators: self.modulators(),
                        sample,
                    });
                }
            }
            let global = self.maybe(|r| {
                let mut sample_generators = r.sample_generators();
                sample_generators.mode = None;
                // A global loop offset could move a local loop past the margins.
                sample_generators.loop_start = None;
                sample_generators.loop_end = None;
                let mut generators = r.values();
                generators.set(ValueGenerator::Pan, r.short());
                InstrumentGlobal {
                    keys: r.keys(),
                    velocities: r.velocities(),
                    generators,
                    sample_generators,
                    modulators: r.modulators(),
                }
            });
            let instrument = Instrument {
                name: self.name(),
                global,
                zones,
            };
            instruments.push(bank.push_instrument(instrument).expect("an instrument"));
        }

        for _ in 0..1 + self.below(4) {
            let mut preset = Preset::new(self.name(), self.number(), self.next() as u16);
            preset.library = self.next() as u32;
            preset.genre = self.next() as u32;
            preset.morphology = self.next() as u32;
            preset.global = self.maybe(|r| {
                let mut generators = r.values();
                generators.set(ValueGenerator::Pan, r.short());
                PresetGlobal {
                    keys: r.keys(),
                    velocities: r.velocities(),
                    generators,
                    modulators: r.modulators(),
                }
            });
            for _ in 0..1 + self.below(3) {
                preset.zones.push(PresetZone {
                    keys: self.keys(),
                    velocities: self.velocities(),
                    generators: self.values(),
                    modulators: self.modulators(),
                    instrument: instruments[self.below(instruments.len())],
                });
            }
            bank.push_preset(preset).expect("a preset");
        }
        bank
    }
}

#[test]
fn generated_banks_write_to_a_fixed_point() {
    let mut random = Random::seeded(0x5f37_59df_0bad_cafe);
    for case in 0..200 {
        let bank = random.bank(false);
        assert!(fixed_point(&bank) == bank, "bank {case} reads back changed");
    }
}

#[test]
fn banks_of_mixed_widths_and_removed_places_write_to_a_fixed_point() {
    let mut random = Random::seeded(0x0123_4567_89ab_cdef);
    for _ in 0..100 {
        let mut bank = random.bank(true);
        let presets: Vec<_> = bank.presets().map(|(at, _)| at).collect();
        if presets.len() > 1 {
            bank.remove_preset(presets[0]).expect("a preset");
        }
        let unused: Vec<_> = bank.instruments().map(|(at, _)| at).collect();
        for at in unused {
            if bank.instruments().count() > 1 {
                let _ = bank.remove_instrument(at);
            }
        }
        let samples: Vec<_> = bank.samples().map(|(at, _)| at).collect();
        for at in samples {
            let _ = bank.remove_sample(at);
        }
        fixed_point(&bank);
    }
}

#[test]
fn test_banks_write_to_a_fixed_point() {
    use testing::{amount, keys, modulator, sample, velocities, zone};
    let mut full = testing::Bank::default();
    let points = (1..=48_i16).chain([0; 46]);
    full.smpl = Some(points.flat_map(i16::to_le_bytes).collect());
    full.sm24 = Some((0..94).collect());
    full.info.push((*b"irom", b"1MGM\0\0".to_vec()));
    full.info.push((*b"iver", testing::version(1, 36)));
    full.info.push((*b"ICMT", b"comment\0".to_vec()));
    full.samples.push(testing::Sample {
        name: "rom",
        kind: 0x8001,
        points: [7, 107, 20, 60],
        original_key: 255,
        ..testing::Sample::default()
    });
    full.instruments[0].zones = vec![
        zone([amount(48, 10)]),
        zone([keys(0, 60), velocities(1, 9), amount(54, 0), sample(0)]),
        zone([keys(61, 127), sample(1)]),
    ];
    full.instruments[0].zones[1].modulators = vec![modulator(2, 48, 100)];
    for file in [testing::Bank::default(), full] {
        let bytes = file.bytes();
        let read = parse(&bytes).expect("the file is read");
        assert_eq!(read.ignored(), []);
        let (bank, changes) = Bank::from_sf2(&read, text("fallback"));
        assert_eq!(changes, []);
        assert!(fixed_point(&bank) == bank);
    }
}
