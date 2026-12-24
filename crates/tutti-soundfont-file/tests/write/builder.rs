//! What a bank takes and refuses.

use crate::{
    bank, holding, instrument, looping, name, preset, preset_zone, ramp, sample, text, zone,
};
use tutti_buffers::I24;
use tutti_soundfont_file::{
    Bank, BankError, BankInfo, Change, Content, Controller, Curve, Destination, Direction,
    EncodeError, Ignored, InfoText, InstrumentGlobal, InstrumentIndex, Level, Modulator,
    ModulatorIndex, Name, Pcm, PcmSpan, Points, Polarity, Preset, PresetGlobal, RomSpan,
    SampleChannel, SampleFault, SampleGenerators, SampleHz, SampleMode, Source, TextError,
    Transform, ValueGenerator, ValueGenerators, Version,
};

fn short(pcm: &Pcm) -> Vec<i16> {
    match pcm.points() {
        Points::Short(points) => points,
        Points::Wide(_) => panic!("16-bit points"),
    }
}

/// Spec: sf2/7.10#11
#[test]
fn sample_and_loop_minimums() {
    assert_eq!(Pcm::new(ramp(47)), Err(SampleFault::Short));
    let pcm = Pcm::new(ramp(48)).expect("48 points");
    assert_eq!(pcm.loop_range(), 8..40);
    let longer = Pcm::new(ramp(100)).expect("100 points");
    assert_eq!(longer.clone().looped(20..51), Err(SampleFault::LoopLength));
    assert_eq!(
        longer
            .clone()
            .looped(std::ops::Range { start: 60, end: 20 }),
        Err(SampleFault::LoopLength)
    );
    assert_eq!(longer.looped(20..52).map(|p| p.loop_range()), Ok(20..52));

    let rom = |end, loop_start, loop_end| {
        RomSpan::new(PcmSpan {
            start: 1_000,
            end,
            loop_start,
            loop_end,
        })
        .map(|_| ())
    };
    assert_eq!(rom(1_048, 1_008, 1_040), Ok(()));
    assert_eq!(rom(1_047, 1_008, 1_039), Err(SampleFault::Short));
    assert_eq!(rom(999, 1_008, 1_040), Err(SampleFault::Bounds));
    assert_eq!(rom(1_048, 1_009, 1_040), Err(SampleFault::LoopLength));
    assert_eq!(rom(1_048, 999, 1_040), Err(SampleFault::LoopStart));
}

/// Spec: sf2/6.3#1
#[test]
fn a_loop_needs_eight_points_each_side() {
    let pcm = Pcm::new(ramp(100)).expect("100 points");
    assert_eq!(pcm.clone().looped(7..60), Err(SampleFault::LoopStart));
    assert_eq!(pcm.clone().looped(40..93), Err(SampleFault::LoopEnd));
    assert_eq!(pcm.looped(8..92).map(|p| p.loop_range()), Ok(8..92));
}

/// Spec: sf2/6.3#1
#[test]
fn a_loop_an_offset_moves_needs_the_margins_too() {
    let (mut bank, sample, at, _) = bank();
    let moved = |start, end| {
        let mut zone = looping(sample);
        zone.sample_generators.loop_start = start;
        zone.sample_generators.loop_end = end;
        instrument(vec![zone])
    };
    let mut written = |instrument| {
        bank.set_instrument(at, instrument).expect("kept");
        bank.to_vec().map(|_| ())
    };
    let refused = |fault| {
        Err(EncodeError::PlayedLoop {
            instrument: at,
            zone: 0,
            sample,
            fault,
        })
    };
    // The header's loop is 8..92 of 100 points.
    assert_eq!(
        written(moved(Some(-1), None)),
        refused(SampleFault::LoopStart)
    );
    assert_eq!(written(moved(None, Some(1))), refused(SampleFault::LoopEnd));
    assert_eq!(written(moved(Some(1), Some(-1))), Ok(()));

    // A coarse offset counts 32,768 points, and a global zone's offset moves a local zone's loop.
    let mut far = moved(None, None);
    far.zones[0].sample_generators.loop_end_coarse = Some(1);
    assert_eq!(written(far), refused(SampleFault::LoopEnd));
    let mut global = moved(None, None);
    global.global = Some(InstrumentGlobal {
        keys: None,
        velocities: None,
        generators: Default::default(),
        sample_generators: SampleGenerators {
            loop_start: Some(-1),
            ..Default::default()
        },
        modulators: Vec::new(),
    });
    assert_eq!(written(global.clone()), refused(SampleFault::LoopStart));
    global.zones[0].sample_generators.loop_start = Some(1);
    assert_eq!(written(global), Ok(()));
}

/// Spec: sf2/6.3#2
#[test]
fn a_set_loop_has_its_points_forced_to_match() {
    let pcm = Pcm::new(ramp(100)).expect("100 points");
    assert!(!pcm.is_matched());
    let pcm = pcm.looped(20..60).expect("a loop");
    assert!(pcm.is_matched());
    let points = short(&pcm);
    // The nine points around the end are those around the start, and no other point changed.
    assert_eq!(points[56..=64], points[16..=24]);
    let mut expected = ramp(100);
    expected.copy_within(16..25, 56);
    assert_eq!(points, expected);

    let wide: Vec<_> = (1..=100)
        .map(|n| I24::new(n * 1_000).expect("24 bits"))
        .collect();
    let pcm = Pcm::new(wide).expect("100 points").looped(20..60);
    assert!(pcm.expect("a loop").is_matched());
}

#[test]
fn a_zone_loops_a_loop_whose_points_differ_and_they_stay() {
    let (mut bank, sample_index, ..) = bank();
    let looped = instrument(vec![zone(sample_index), looping(sample_index)]);
    bank.push_instrument(looped).expect("an instrument");
    let Some(Content::Pcm(kept)) = bank.sample(sample_index).map(|s| &s.content) else {
        panic!("the sample stays");
    };
    assert!(!kept.is_matched());
}

/// Spec: sf2/5.5#3
#[test]
fn a_rom_sample_needs_irom_and_iver() {
    let span = PcmSpan {
        start: 0,
        end: 100,
        loop_start: 8,
        loop_end: 92,
    };
    let rom = holding(Content::Rom(RomSpan::new(span).expect("a ROM sample")));
    let (mut bank, mono, ..) = bank();
    assert_eq!(bank.push_sample(rom.clone()), Err(BankError::NoRom));
    assert_eq!(
        bank.push_pair(sample(48), rom.clone()),
        Err(BankError::NoRom)
    );
    assert_eq!(bank.set_sample(mono, rom.clone()), Err(BankError::NoRom));
    assert_eq!(bank.samples().count(), 1);

    let without = bank.info().clone();
    let mut with = without.clone();
    with.rom = Some((
        text("1MGM"),
        Version {
            major: 1,
            minor: 36,
        },
    ));
    bank.set_info(with).expect("a ROM");
    let at = bank.push_sample(rom).expect("its sample");
    assert_eq!(bank.set_info(without.clone()), Err(BankError::NoRom));
    bank.remove_sample(at).expect("unused");
    bank.set_info(without).expect("no ROM sample left");
}

/// Spec: sf2/5#2
#[test]
fn date_and_tools_follow_the_conventions() {
    let date = InfoText::date(1995, 5, 1).expect("a date");
    assert_eq!(date.as_str(), "May 1, 1995");
    assert_eq!(
        InfoText::date(2000, 2, 29).map(|d| d.as_str().to_owned()),
        Ok("February 29, 2000".to_owned())
    );
    for (year, month, day) in [
        (1900, 2, 29),
        (1995, 4, 31),
        (1995, 0, 1),
        (1995, 13, 1),
        (1995, 1, 0),
    ] {
        assert_eq!(InfoText::date(year, month, day), Err(TextError::Date));
    }

    let created = InfoText::tools("Preditor 2.00a", "").expect("a creator");
    assert_eq!(created.as_str(), "Preditor 2.00a:");
    let modified = InfoText::tools("Preditor 2.00a", "Other 1").expect("two tools");
    assert_eq!(modified.as_str(), "Preditor 2.00a:Other 1");
    assert_eq!(InfoText::tools("a:b", ""), Err(TextError::Colon));
    assert_eq!(InfoText::tools("a", "b:c"), Err(TextError::Colon));
    assert_eq!(InfoText::tools("", "b"), Err(TextError::Empty));
}

#[test]
fn a_text_that_may_not_be_written_is_refused() {
    assert_eq!(InfoText::<255>::new(""), Err(TextError::Empty));
    assert!(InfoText::<255>::new(&"a".repeat(255)).is_ok());
    assert_eq!(
        InfoText::<255>::new(&"a".repeat(256)),
        Err(TextError::TooLong { limit: 255 })
    );
    assert!(InfoText::<65_535>::new(&"a".repeat(65_535)).is_ok());
    assert_eq!(InfoText::<255>::new("caf\u{e9}"), Err(TextError::NotAscii));
    assert_eq!(InfoText::<255>::new("a\0b"), Err(TextError::Zero));
    assert!(Name::new(&"a".repeat(20)).is_ok());
    assert_eq!(
        Name::new(&"a".repeat(21)),
        Err(TextError::TooLong { limit: 20 })
    );
    assert_eq!(Name::new("a\0"), Err(TextError::Zero));
    assert_eq!(Name::new("\u{e9}"), Err(TextError::NotAscii));
    assert_eq!(BankInfo::new(text("x")).engine.as_str(), "EMU8000");
}

/// Spec: sf2/7.2#8
#[test]
fn a_new_preset_has_zero_reserved_words() {
    let preset = Preset::new(name("p"), 3, 128);
    assert_eq!((preset.library, preset.genre, preset.morphology), (0, 0, 0));
    assert_eq!((preset.number, preset.bank), (3, 128));
}

#[test]
fn an_instrument_or_preset_needs_a_zone_and_its_target() {
    let (mut bank, sample_index, at, _) = bank();
    assert_eq!(
        bank.push_instrument(instrument(Vec::new())),
        Err(BankError::NoZone)
    );
    let mut empty = preset(at);
    empty.zones.clear();
    assert_eq!(bank.push_preset(empty), Err(BankError::NoZone));

    let mut other = crate::bank().0;
    let second = other.push_sample(sample(48)).expect("a sample");
    assert_eq!(
        bank.push_instrument(instrument(vec![zone(second)])),
        Err(BankError::NoSuchSample { index: 1 })
    );
    let second = other
        .push_instrument(instrument(vec![zone(second)]))
        .expect("an instrument");
    assert_eq!(
        bank.push_preset(preset(second)),
        Err(BankError::NoSuchInstrument { index: 1 })
    );
    assert_eq!(
        bank.set_instrument(second, instrument(vec![zone(sample_index)])),
        Err(BankError::NoSuchInstrument { index: 1 })
    );
    assert_eq!((bank.instruments().count(), bank.presets().count()), (1, 1));
}

#[test]
fn a_global_zone_states_something_and_no_sample_mode() {
    let (mut bank, sample_index, at, _) = bank();
    let global = InstrumentGlobal {
        keys: None,
        velocities: None,
        generators: Default::default(),
        sample_generators: Default::default(),
        modulators: Vec::new(),
    };
    let mut draft = instrument(vec![zone(sample_index)]);
    draft.global = Some(global.clone());
    assert_eq!(
        bank.push_instrument(draft.clone()),
        Err(BankError::EmptyGlobalZone)
    );
    draft.global = Some(InstrumentGlobal {
        sample_generators: SampleGenerators {
            mode: Some(SampleMode::NoLoop),
            ..Default::default()
        },
        ..global
    });
    assert_eq!(
        bank.push_instrument(draft),
        Err(BankError::GlobalSampleMode)
    );
    let mut draft = preset(at);
    draft.global = Some(PresetGlobal {
        keys: None,
        velocities: None,
        generators: Default::default(),
        modulators: Vec::new(),
    });
    assert_eq!(bank.push_preset(draft), Err(BankError::EmptyGlobalZone));
}

fn source(controller: Controller) -> Source {
    Source {
        controller,
        direction: Direction::Positive,
        polarity: Polarity::Unipolar,
        curve: Curve::Linear,
    }
}

fn modulator(from: Controller, destination: Destination) -> Modulator {
    Modulator {
        source: source(from),
        destination,
        amount: 1,
        amount_source: source(Controller::None),
        transform: Transform::Linear,
    }
}

#[test]
fn modulators_a_reader_would_ignore_are_refused() {
    let (mut bank, _, at, _) = bank();
    let pan = Destination::Generator(ValueGenerator::Pan);
    let to = |at| Destination::Link(ModulatorIndex::new(at));
    let velocity = Controller::NoteOnVelocity;
    let mut push = |modulators: Vec<Modulator>| {
        let mut draft = preset(at);
        draft.zones[0].modulators = modulators;
        bank.push_preset(draft).map(|_| ())
    };
    let level = Level::Preset;
    let refused = |fault| {
        Err(BankError::Modulator {
            zone: Some(0),
            fault,
        })
    };
    assert_eq!(
        push(vec![modulator(velocity, pan), modulator(velocity, pan)]),
        refused(Ignored::RepeatedModulator { level, record: 0 })
    );
    assert_eq!(
        push(vec![modulator(velocity, to(1))]),
        refused(Ignored::DanglingLink { level, record: 0 })
    );
    // 32,768 does not fit the 15 bits of a link, and must not wrap to the first.
    assert_eq!(
        push(vec![
            modulator(Controller::Link, pan),
            modulator(velocity, to(32_768))
        ]),
        refused(Ignored::DanglingLink { level, record: 1 })
    );
    assert_eq!(
        push(vec![modulator(Controller::Link, pan)]),
        refused(Ignored::UnlinkedSource { level, record: 0 })
    );
    assert_eq!(
        push(vec![modulator(Controller::Link, to(0))]),
        refused(Ignored::CircularLink { level, record: 0 })
    );
    let mut scaled = modulator(velocity, pan);
    scaled.amount_source = source(Controller::Link);
    assert_eq!(
        push(vec![scaled]),
        refused(Ignored::LinkedAmountSource { level, record: 0 })
    );
    assert_eq!(
        push(vec![
            modulator(velocity, to(1)),
            modulator(Controller::Link, pan)
        ]),
        Ok(())
    );
}

#[test]
fn a_pair_and_a_ring_are_linked_as_wholes() {
    let mut bank = Bank::new(text("links"));
    let [left, right] = bank.push_pair(sample(48), sample(48)).expect("a pair");
    assert_eq!(bank.channel(left), Some(SampleChannel::Left(right)));
    assert_eq!(bank.channel(right), Some(SampleChannel::Right(left)));
    assert_eq!(bank.push_ring(vec![sample(48)]), Err(BankError::ShortRing));
    let ring = bank
        .push_ring(vec![sample(48), sample(48), sample(48)])
        .expect("a ring");
    let next: Vec<_> = ring.iter().map(|&at| bank.channel(at)).collect();
    let linked = |at: usize| Some(SampleChannel::Linked(ring[at]));
    assert_eq!(next, [linked(1), linked(2), linked(0)]);

    bank.unlink(ring[1]).expect("a sample");
    assert!(
        ring.iter()
            .all(|&at| bank.channel(at) == Some(SampleChannel::Mono))
    );
    assert_eq!(bank.channel(left), Some(SampleChannel::Left(right)));
    assert_eq!(bank.remove_sample(right).map(|taken| taken.len()), Ok(2));
    assert_eq!(bank.sample(left), None);
}

#[test]
fn what_is_named_is_not_removed_and_other_indices_stay() {
    let (mut bank, first, at, preset_at) = bank();
    assert_eq!(
        bank.remove_sample(first),
        Err(BankError::SampleInUse { instrument: at })
    );
    assert_eq!(
        bank.remove_instrument(at),
        Err(BankError::InstrumentInUse { preset: preset_at })
    );
    let second = bank.push_sample(sample(48)).expect("a sample");
    let other = bank
        .push_instrument(instrument(vec![zone(second)]))
        .expect("an instrument");
    bank.remove_preset(preset_at).expect("a preset");
    bank.remove_instrument(at).expect("unused");
    bank.remove_sample(first).expect("unused");
    assert_eq!(bank.sample(first), None);
    assert_eq!(bank.instrument(at), None);
    assert_eq!(
        bank.instrument(other).map(|i| i.zones[0].sample),
        Some(second)
    );
    assert_eq!(
        bank.samples().map(|(index, _)| index).collect::<Vec<_>>(),
        [second]
    );
    assert_eq!(
        bank.remove_preset(preset_at),
        Err(BankError::NoSuchPreset { index: 0 })
    );
    assert_eq!(
        bank.remove_instrument(at),
        Err(BankError::NoSuchInstrument { index: 0 })
    );
    assert_eq!(
        bank.unlink(first),
        Err(BankError::NoSuchSample { index: 0 })
    );
    let again = bank.push_sample(sample(48)).expect("a sample");
    assert_eq!(again.get(), 2);
    let new: InstrumentIndex = bank
        .push_instrument(instrument(vec![zone(again)]))
        .expect("an instrument");
    assert_eq!(new.get(), 2);
}

#[test]
fn a_preset_and_an_instrument_are_put_in_place() {
    let (mut bank, sample_index, at, preset_at) = bank();
    let mut renamed = instrument(vec![zone(sample_index), zone(sample_index)]);
    renamed.name = name("two");
    bank.set_instrument(at, renamed.clone()).expect("in place");
    assert_eq!(bank.instrument(at), Some(&renamed));
    let mut draft = preset(at);
    draft.zones.push(preset_zone(at));
    bank.set_preset(preset_at, draft.clone()).expect("in place");
    assert_eq!(bank.preset(preset_at), Some(&draft));
    let mut values = ValueGenerators::default();
    values.set(ValueGenerator::Pan, -5);
    values.set(ValueGenerator::FineTune, 3);
    values.clear(ValueGenerator::Pan);
    assert_eq!(
        values.iter().collect::<Vec<_>>(),
        [(ValueGenerator::FineTune, 3)]
    );
}

/// A modulator of the velocity, the `number`th of a zone's: each has a destination of its own.
pub(crate) fn modulator_to(number: usize) -> Modulator {
    modulator(
        Controller::NoteOnVelocity,
        Destination::Generator(ValueGenerator::ALL[number]),
    )
}

#[test]
fn a_rate_is_any_but_0() {
    assert_eq!(SampleHz::new(0), None);
    for rate in [1, 399, 50_001, u32::MAX] {
        assert_eq!(SampleHz::new(rate).map(SampleHz::get), Some(rate));
    }
}

/// Spec: sf2/6.3#2
#[test]
fn a_bank_that_plays_an_unmatched_loop_is_written_as_it_is_and_listed() {
    let (mut bank, sample_index, at, _) = bank();
    // A loop that a zone's offsets move is not the header's.
    let mut moved = looping(sample_index);
    moved.sample_generators.loop_start = Some(1);
    bank.set_instrument(at, instrument(vec![moved]))
        .expect("kept");
    assert_eq!(bank.to_vec().expect("written").1, []);
    let zones = vec![looping(sample_index), looping(sample_index)];
    bank.set_instrument(at, instrument(zones)).expect("kept");
    let (file, changes) = bank.to_vec().expect("written");
    let sample = sample_index.get();
    assert_eq!(changes, [Change::LoopUnmatched { sample }]);
    let read = tutti_soundfont_file::parse(&file).expect("read");
    let points: Vec<i16> = read.sample_data().points().take(100).collect();
    assert_eq!(points, ramp(100));
    assert_eq!(bank.match_loop_points(sample_index), Ok(true));
    assert_eq!(bank.to_vec().expect("written").1, []);
}
