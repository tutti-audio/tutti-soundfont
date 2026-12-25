//! Banks that are made: what a [`Bank`] takes and refuses, and what a read bank becomes.

mod builder;
mod compressed;
mod convert;
#[cfg(feature = "sf3")]
mod encode;
mod layout;
mod repair;
mod round_trip;
#[cfg(feature = "std")]
mod std_io;

use tutti_soundfont_file::{
    Bank, Content, InfoText, Instrument, InstrumentIndex, InstrumentZone, Name, Pcm, Preset,
    PresetIndex, PresetZone, Sample, SampleHz, SampleIndex, SampleMode,
};

fn name(text: &str) -> Name {
    Name::new(text).expect("a name")
}

#[track_caller]
fn text<const N: usize>(text: &str) -> InfoText<N> {
    InfoText::new(text).expect("a text")
}

/// `count` points that all differ.
fn ramp(count: i16) -> Vec<i16> {
    (1..=count).collect()
}

fn holding(content: Content) -> Sample {
    Sample {
        name: name("sample"),
        content,
        sample_rate: SampleHz::new(44_100).expect("a rate"),
        original_key: None,
        correction: 0,
    }
}

/// `sample` under another name: a written bank has no two alike.
fn named(mut sample: Sample, other: &str) -> Sample {
    sample.name = name(other);
    sample
}

/// A sample of `count` points with no loop set.
fn sample(count: i16) -> Sample {
    holding(Content::Pcm(Pcm::new(ramp(count)).expect("long enough")))
}

fn zone(sample: SampleIndex) -> InstrumentZone {
    InstrumentZone {
        keys: None,
        velocities: None,
        generators: Default::default(),
        sample_generators: Default::default(),
        modulators: Vec::new(),
        sample,
    }
}

/// `zone`, looping its sample for as long as the note.
fn looping(sample: SampleIndex) -> InstrumentZone {
    let mut zone = zone(sample);
    zone.sample_generators.mode = Some(SampleMode::Continuous);
    zone
}

fn instrument(zones: Vec<InstrumentZone>) -> Instrument {
    Instrument {
        name: name("instrument"),
        global: None,
        zones,
    }
}

fn preset_zone(instrument: InstrumentIndex) -> PresetZone {
    PresetZone {
        keys: None,
        velocities: None,
        generators: Default::default(),
        modulators: Vec::new(),
        instrument,
    }
}

fn preset(instrument: InstrumentIndex) -> Preset {
    let mut preset = Preset::new(name("preset"), 0, 0);
    preset.zones.push(preset_zone(instrument));
    preset
}

/// A bank of one preset on one instrument on one sample of 100 points.
fn bank() -> (Bank, SampleIndex, InstrumentIndex, PresetIndex) {
    let mut bank = Bank::new(text("test"));
    let sample = bank.push_sample(sample(100)).expect("a sample");
    let instrument = bank
        .push_instrument(instrument(vec![zone(sample)]))
        .expect("an instrument");
    let preset = bank.push_preset(preset(instrument)).expect("a preset");
    (bank, sample, instrument, preset)
}
