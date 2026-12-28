//! A bank loaded from bytes a step at a time is the bank that parsing and `Bank::new` give.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::sync::Arc;

use tutti_soundfont::{Bank, BankError, BankLoader, LoadError};
use tutti_soundfont_file_testing::{
    Bank as File, Instrument, Modulator, Preset, instrument, modulator, sample, zone,
};

use super::sampled;

/// Everything a bank says of itself and each sample it sounds.
fn described(bank: &Bank) -> String {
    let presets: Vec<_> = bank
        .presets()
        .map(|preset| {
            let regions: Vec<_> = bank
                .regions(preset.id, super::note(60), super::velocity(100))
                .map(|id| {
                    let region = bank.region(id);
                    let points: Vec<_> = region
                        .layers()
                        .iter()
                        .map(|layer| format!("{:?} {:?}", layer.layout(), bank.points(layer)))
                        .collect();
                    format!("{id:?} {region:?} {points:?}")
                })
                .collect();
            format!("{preset:?} {regions:?}")
        })
        .collect();
    #[cfg(feature = "sf3")]
    let unusable = format!("{:?}", bank.unusable_samples());
    #[cfg(not(feature = "sf3"))]
    let unusable = "";
    format!("{presets:?} {unusable}")
}

fn at_once(bytes: &[u8]) -> Bank {
    Bank::new(&tutti_soundfont_file::parse(bytes).expect("a sound file")).expect("a bank")
}

/// Steps a loader to its end and answers its progress after each step, and the bank.
fn stepped(bytes: Vec<u8>) -> (Vec<(Option<usize>, usize)>, Bank) {
    let mut loader = BankLoader::new(bytes.clone());
    assert_eq!((loader.samples(), loader.samples_decoded()), (None, 0));
    let mut progress = Vec::new();
    loop {
        let done = loader.step().expect("a step").is_break();
        progress.push((loader.samples(), loader.samples_decoded()));
        if done {
            break;
        }
    }
    assert!(loader.step().expect("a finished loader").is_break());
    let (bank, given) = loader.into_parts();
    assert_eq!(given, bytes);
    (progress, bank.expect("a loaded bank"))
}

fn pcm() -> Vec<u8> {
    let header = tutti_soundfont_file_testing::Sample {
        points: [0, 100, 10, 90],
        ..Default::default()
    };
    let mut file = sampled(header, 146, vec![]);
    file.smpl = Some((0..146_i16).flat_map(i16::to_le_bytes).collect());
    file.bytes()
}

#[test]
fn stepping_a_bank_of_points_reads_then_builds() {
    let bytes = pcm();
    let expected = described(&at_once(&bytes));
    let (progress, bank) = stepped(bytes.clone());
    assert_eq!(progress, [(Some(0), 0), (Some(0), 0)]);
    assert_eq!(described(&bank), expected);
    let run = BankLoader::new(bytes).run().expect("a bank");
    assert_eq!(described(&run), expected);
}

#[test]
fn bytes_that_are_no_bank_fail_the_first_step_and_every_later_one() {
    let mut loader = BankLoader::new(b"no bank".to_vec());
    let first = loader.step().unwrap_err();
    let parsed = tutti_soundfont_file::parse(b"no bank").unwrap_err();
    assert_eq!(first, LoadError::from(parsed));
    assert_eq!(loader.step().unwrap_err(), first);
    assert!(loader.into_parts().0.is_none());
    let run = BankLoader::new(Vec::new()).run().unwrap_err();
    assert!(matches!(run, LoadError::Parse(_)), "{run}");
}

/// A bank whose one zone has a chain of one modulator more than a voice follows.
fn long_chain() -> Vec<u8> {
    let longest = u16::try_from(Bank::LONGEST_CHAIN).unwrap();
    // Each feeds the next (§8.2.1: a destination with its top bit set), the last a generator.
    let modulators: Vec<Modulator> = (0..=longest)
        .map(|n| {
            let source = if n == 0 { 0x0081 } else { 127 };
            let destination = if n == longest { 48 } else { 0x8000 | (n + 1) };
            modulator(source, destination, 1)
        })
        .collect();
    let mut inner = zone([sample(0)]);
    inner.modulators = modulators;
    File {
        presets: vec![Preset {
            name: "preset",
            zones: vec![zone([instrument(0)])],
            ..Preset::default()
        }],
        instruments: vec![Instrument {
            name: "instrument",
            zones: vec![inner],
        }],
        ..File::default()
    }
    .bytes()
}

#[test]
fn a_bank_that_cannot_be_built_fails_the_step_that_builds_it() {
    let mut loader = BankLoader::new(long_chain());
    assert!(loader.step().expect("the file is read").is_continue());
    let read = loader.progress();
    let failed = LoadError::Bank(BankError::LinkChain);
    assert_eq!(loader.step(), Err(failed.clone()));
    assert_eq!(loader.step(), Err(failed));
    // Progress never goes back.
    assert_eq!(loader.progress(), read);
}

#[test]
fn a_loader_dropped_midway_has_no_bank() {
    let mut loader = BankLoader::new(pcm());
    assert!(loader.step().unwrap().is_continue());
    let (bank, bytes) = loader.into_parts();
    assert!(bank.is_none());
    let mut again = BankLoader::new(bytes);
    assert!(again.step().unwrap().is_continue());
    drop(again);
}

/// Without the feature that decodes it, a compressed sample fails the step that reads the file.
#[cfg(not(feature = "sf3"))]
#[test]
fn a_compressed_bank_fails_the_first_step_without_sf3() {
    let header = tutti_soundfont_file_testing::Sample::compressed(0, 4);
    let mut file = sampled(header, 4, vec![]);
    file.info[0].1 = tutti_soundfont_file_testing::version(3, 1);
    let mut loader = BankLoader::new(file.bytes());
    let refused = BankError::CompressedSample { sample: 0 };
    assert_eq!(loader.step(), Err(LoadError::Bank(refused)));
}

#[test]
fn a_bank_equals_itself_and_no_other_of_the_same_file() {
    let bytes = pcm();
    let (one, other) = (at_once(&bytes), at_once(&bytes));
    assert!(one == one);
    assert!(one != other);
    let hashed = |bank: &Bank| BuildHasherDefault::<DefaultHasher>::default().hash_one(bank);
    let before = hashed(&one);
    assert_ne!(before, hashed(&other));
    // The same bank wherever it is moved.
    let moved = Arc::new(one);
    assert_eq!(hashed(&moved), before);
}

/// Progress before the first step and after each one, to the end.
fn progress(mut loader: BankLoader) -> Vec<f32> {
    let mut seen = vec![loader.progress()];
    while loader.step().expect("a step").is_continue() {
        seen.push(loader.progress());
    }
    seen.push(loader.progress());
    seen
}

/// Reading copies the points, and building goes through the records alone: with 200 000 bytes of
/// points and a few hundred of records, the read is nearly all.
#[test]
fn the_progress_of_a_bank_of_points_is_nearly_all_the_read() {
    let header = tutti_soundfont_file_testing::Sample {
        points: [0, 100_000, 10, 90],
        ..Default::default()
    };
    let mut file = sampled(header, 100_046, vec![]);
    file.smpl = Some(vec![0; 200_092]);
    let seen = progress(BankLoader::new(file.bytes()));
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0], 0.0);
    assert!(seen[1] > 0.99 && seen[1] < 1.0, "{seen:?}");
    assert_eq!(seen[2], 1.0);
}
