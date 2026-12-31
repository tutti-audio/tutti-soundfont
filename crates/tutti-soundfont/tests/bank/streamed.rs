//! A streamed bank: what of each sample stays in memory, and a voice that reads the rest a page
//! at a time, which gives to the bit what it gives over the same bank loaded whole.

use std::io::{self, Cursor};
use std::sync::{Arc, Mutex};

use assert_no_alloc::assert_no_alloc;
use tutti_audio_paging::{AnyPage, WindowPlanner, WindowStep};
use tutti_buffers::Float;
use tutti_midi_receiver::ChannelSettings;
use tutti_soundfont::{
    Bank, BankLoader, Lead, LoadError, Mix, OpenSampleError, Outputs, SampleFile, SampleId,
    StreamSettings, Strike, Voice, VoiceSettings, Window,
};
use tutti_soundfont_file::{ParseError, parse};
use tutti_soundfont_file_testing::{
    Bank as File, Generator, Sample, amount, instrument, keys, sample, zone,
};
use tutti_units::{Cents, SampleRate, Samples, Semitones};

use crate::modulators::channel;
use crate::{file, note, sounding, velocity};

const MOD_LFO_TO_PITCH: u16 = 5;
const MOD_ENV_TO_PITCH: u16 = 7;
const PAN: u16 = 17;
const FREQ_MOD_LFO: u16 = 22;
const RELEASE_VOL: u16 = 38;
const COARSE_TUNE: u16 = 51;
const MODES: u16 = 54;
const SCALE_TUNING: u16 = 56;

/// The points of the long sample.
const LENGTH: usize = 200_000;

/// The points of a page of a mono 16-bit sample.
const PAGE: usize = 32_768;

/// The head of a note at the sample's own key: 10 ms of 48 kHz at the ratio of 300 cents, which
/// are the wheel's two semitones and the 50 cents each that two default modulators give the
/// vibrato (§8.4).
const HEAD: usize = 571;

/// The bytes of a file, which a test can change under a bank.
#[derive(Clone)]
struct Disk(Arc<Mutex<Arc<[u8]>>>);

impl Disk {
    fn new(bytes: Vec<u8>) -> Self {
        Self(Arc::new(Mutex::new(bytes.into())))
    }

    fn open(&self) -> io::Result<Cursor<Arc<[u8]>>> {
        Ok(Cursor::new(Arc::clone(
            &self.0.lock().expect("not poisoned"),
        )))
    }

    fn streamed(&self) -> Bank {
        let disk = self.clone();
        let settings = StreamSettings {
            lead: Lead::MIN,
            ..StreamSettings::default()
        };
        BankLoader::streamed(move || disk.open(), settings)
            .run()
            .expect("a bank")
    }

    fn whole(&self) -> Bank {
        let bytes = Arc::clone(&self.0.lock().expect("not poisoned"));
        Bank::new(&parse(&bytes).expect("a sound file")).expect("a bank")
    }
}

/// Points no two places of which sound alike.
fn signal(at: usize) -> i16 {
    (((at * 7_919 + at * at / 251) % 40_000) as i32 - 20_000) as i16
}

/// The sample data of samples of `length` points each, one after the other with its 46 zeros.
fn smpl(length: usize, count: usize) -> Vec<u8> {
    (0..count)
        .flat_map(|sample| {
            (0..length)
                .map(move |at| signal(at + 977 * sample))
                .chain([0; 46])
        })
        .flat_map(i16::to_le_bytes)
        .collect()
}

/// A bank of one zone with `generators` over a sample of `LENGTH` points, looped over 5000 to
/// 90000, with 24-bit points where `wide`.
fn one(mut generators: Vec<Generator>, wide: bool) -> File {
    generators.push(sample(0));
    let mut file = file(vec![zone([instrument(0)])], vec![zone(generators)]);
    file.smpl = Some(smpl(LENGTH, 1));
    file.sm24 = wide.then(|| (0..LENGTH + 46).map(|at| (at * 31 % 251) as u8).collect());
    file.samples = vec![Sample {
        points: [0, LENGTH as u32, 5_000, 90_000],
        rate: 48_000,
        ..Sample::default()
    }];
    file
}

/// A linked pair of two samples, the left panned left and the right right.
fn pair(wide: bool) -> File {
    let header = |start: usize, link, kind| Sample {
        points: [
            start as u32,
            (start + LENGTH) as u32,
            (start + 5_000) as u32,
            (start + 90_000) as u32,
        ],
        rate: 48_000,
        link,
        kind,
        ..Sample::default()
    };
    let zones = vec![
        zone([amount(PAN, -500), amount(MODES, 1), sample(0)]),
        zone([amount(PAN, 500), amount(MODES, 1), sample(1)]),
    ];
    let mut file = file(vec![zone([instrument(0)])], zones);
    file.smpl = Some(smpl(LENGTH, 2));
    file.sm24 = wide.then(|| vec![0x5A; 2 * (LENGTH + 46)]);
    file.samples = vec![header(0, 1, 4), header(LENGTH + 46, 0, 2)];
    file
}

/// A voice over a bank, with a window and a planner for each layer.
struct Play {
    bank: Bank,
    channel: ChannelSettings,
    voice: Voice,
    windows: [Window; 2],
    planners: [WindowPlanner; 2],
    files: [Option<(SampleId, SampleFile)>; 2],
}

/// The dry signal, left and right.
type Planes<F> = [Vec<F>; 2];

impl Play {
    fn new(bank: Bank, key: u8) -> Self {
        Self::struck(bank, key, 100)
    }

    fn struck(bank: Bank, key: u8, at: u8) -> Self {
        let channel = channel();
        let mut voice = Voice::new(VoiceSettings {
            sample_rate: SampleRate::HZ_48000,
        });
        let strike = Strike {
            region: sounding(&bank, key, at)[0],
            key: note(key),
            velocity: velocity(at),
            offset: Cents::new(0.0),
            glide: None,
        };
        voice.start(&bank, strike, &channel);
        Self {
            bank,
            channel,
            voice,
            windows: [Window::new(), Window::new()],
            planners: [WindowPlanner::new(), WindowPlanner::new()],
            files: [None, None],
        }
    }

    /// Sends each window the pages of what its layer reads in its next `ahead` frames.
    fn feed(&mut self, ahead: usize) {
        let heads = assert_no_alloc(|| self.voice.playheads());
        for (at, head) in heads.into_iter().enumerate() {
            let Some(head) = head else {
                continue;
            };
            let paged = self.bank.paged_sample(head.sample).expect("a paged sample");
            let spans = assert_no_alloc(|| self.bank.upcoming(&head, Samples::new(ahead)))
                .expect("this bank's");
            loop {
                let mut plan = self.planners[at].plan();
                plan.want(&paged, spans.as_slice()).expect("spans in it");
                let swap = match plan.step() {
                    WindowStep::Load(loading) => {
                        let file = match &mut self.files[at] {
                            Some((of, file)) if *of == head.sample => file,
                            open => {
                                let file = self.bank.open_sample(head.sample).expect("a file");
                                &mut open.insert((head.sample, file)).1
                            }
                        };
                        let start = loading.frames().start;
                        let page = AnyPage::new(file.format()).expect("a page's format");
                        let mut page = loading.fill(page).expect("a page of this shape");
                        file.fill(start, &mut page).expect("read");
                        page.send()
                    }
                    WindowStep::Empty(emptying) => emptying.send(),
                    WindowStep::Waiting | WindowStep::Sent => break,
                };
                let answer = self.windows[at].install(swap);
                self.planners[at].answered(answer).expect("its own swap");
            }
        }
    }

    fn render<F: Float>(&mut self, frames: usize) -> Planes<F> {
        let mut planes: [Vec<F>; 6] = core::array::from_fn(|_| vec![F::ZERO; frames]);
        let [a, b, c, d, e, f] = &mut planes;
        let out = Outputs {
            dry: [a, b],
            reverb: [c, d],
            chorus: [e, f],
        };
        let [first, second] = &self.windows;
        assert_no_alloc(|| {
            self.voice.render(
                &self.bank,
                [first, second],
                &self.channel,
                Cents::new(0.0),
                Mix::default(),
                out,
            );
        });
        let [left, right, ..] = planes;
        [left, right]
    }

    /// Renders `frames` in blocks of `block`, fed before each, releasing the note before the
    /// first block at or past `release`. The first block is of 64 frames at most: nothing is fed
    /// before the voice has rendered.
    fn run<F: Float>(&mut self, frames: usize, block: usize, release: Option<usize>) -> Planes<F> {
        let mut all: Planes<F> = [Vec::new(), Vec::new()];
        let mut released = false;
        while all[0].len() < frames {
            if !released && release.is_some_and(|at| all[0].len() >= at) {
                released = true;
                self.voice.release();
            }
            self.feed(2 * (block + 64));
            let first = all[0].is_empty();
            let planes = self.render::<F>(if first { block.min(64) } else { block });
            for (all, plane) in all.iter_mut().zip(planes) {
                all.extend(plane);
            }
        }
        all
    }
}

/// The voice of `key` over `file` streamed gives, with nothing late, what it gives over `file`
/// loaded whole, to the bit.
fn equals_whole<F>(file: &File, key: u8, block: usize, release: Option<usize>, name: &str)
where
    F: Float + PartialEq,
{
    let disk = Disk::new(file.bytes());
    let (whole, streamed) = (disk.whole(), disk.streamed());
    assert!(
        streamed.resident_bytes() < whole.resident_bytes() / 2,
        "{name}: {} of {}",
        streamed.resident_bytes(),
        whole.resident_bytes()
    );
    let frames = if block == 1 { 2_000 } else { 120_000 };
    let mut over = [Play::new(whole, key), Play::new(streamed, key)];
    let [want, got] = over
        .each_mut()
        .map(|play| play.run::<F>(frames, block, release));
    assert!(want[0].iter().any(|&x| x != F::ZERO), "{name}: silent");
    for channel in 0..2 {
        let at = (0..want[channel].len()).find(|&i| got[channel][i] != want[channel][i]);
        assert_eq!(at, None, "{name}: channel {channel}");
    }
    assert_eq!(over[1].voice.missing(), Samples::ZERO, "{name}");
    assert_eq!(over[0].voice.is_ended(), over[1].voice.is_ended(), "{name}");
}

#[test]
fn a_streamed_voice_equals_a_whole_one_from_every_start() {
    for wide in [false, true] {
        for (generators, key) in [
            (vec![], 60),
            (vec![], 79),
            (vec![], 41),
            // Start and end address offsets (§8.1.2, generators 0, 4 and 1).
            (vec![amount(0, 1_000)], 60),
            (vec![amount(0, 7_232), amount(4, 1), amount(1, -20_000)], 67),
            (vec![amount(MOD_ENV_TO_PITCH, 700)], 60),
            (
                vec![amount(MOD_LFO_TO_PITCH, -600), amount(FREQ_MOD_LFO, 1_200)],
                72,
            ),
        ] {
            let name = format!("{generators:?} at {key}, wide: {wide}");
            equals_whole::<f32>(&one(generators, wide), key, 512, None, &name);
        }
    }
}

#[test]
fn a_streamed_voice_equals_a_whole_one_round_every_loop() {
    for wide in [false, true] {
        let long = one(vec![amount(MODES, 1)], wide);
        equals_whole::<f32>(&long, 72, 512, None, "a long loop");
        let mut short = one(vec![amount(MODES, 1)], wide);
        short.samples[0].points = [0, LENGTH as u32, 50_000, 50_999];
        equals_whole::<f32>(&short, 60, 512, None, "a short loop");
        let until = one(vec![amount(MODES, 3), amount(RELEASE_VOL, 3_600)], wide);
        equals_whole::<f32>(&until, 72, 512, Some(70_000), "a loop until release");
    }
}

#[test]
fn a_streamed_voice_equals_a_whole_one_in_any_blocks() {
    let looped = one(vec![amount(MODES, 1)], false);
    for block in [1, 64, 4_096] {
        equals_whole::<f32>(&looped, 67, block, None, &format!("blocks of {block}"));
        equals_whole::<f64>(&looped, 67, block, None, &format!("blocks of {block}, f64"));
    }
}

/// Each half of a linked pair reads its own sample through its own window.
#[test]
fn a_streamed_pair_equals_a_whole_one() {
    for wide in [false, true] {
        equals_whole::<f32>(&pair(wide), 65, 512, None, &format!("a pair, wide: {wide}"));
    }
}

/// A voice whose first page is not there slides to silence over 64 frames, counts what differs
/// from the sample's, fades back in over 64 once the page comes, and has kept its time.
#[test]
fn a_late_page_slides_to_silence_and_fades_back() {
    let disk = Disk::new(one(vec![keys(60, 60)], false).bytes());
    // At the highest velocity no modulator turns the filter on (§8.4.2).
    let want = Play::struck(disk.whole(), 60, 127).render::<f64>(2_000)[0].clone();
    let mut play = Play::struck(disk.streamed(), 60, 127);
    let late = play.render::<f64>(1_024)[0].clone();
    // At its own key the note reads one point a frame, and a whole position reads that point
    // alone: the head and its reach are the first absent frame's place.
    let from = HEAD + 2;
    assert_eq!(late[..from], want[..from]);
    let last = want[from - 1];
    // The envelope holds its sustain at full, so the frames after are the slide's alone.
    for (k, &got) in late[from..from + 64].iter().enumerate() {
        let slid = last * ((63 - k) as f64 / 64.0);
        assert!((got - slid).abs() < 1e-12, "{k}: {got} {slid}");
    }
    assert!(late[from + 64..].iter().all(|&x| x == 0.0));
    assert_eq!(play.voice.missing(), Samples::new(1_024 - from));
    assert!(!play.voice.is_ended());

    play.feed(4_000);
    let back = play.render::<f64>(512)[0].clone();
    for (k, &got) in back.iter().enumerate() {
        let gain = ((k + 1) as f64 / 64.0).min(1.0);
        let expected = want[1_024 + k] * gain;
        assert!((got - expected).abs() < 1e-12, "{k}: {got} {expected}");
    }
    // The fade back counts too, but for its last frame, which is at full level.
    assert_eq!(play.voice.missing(), Samples::new(1_024 - from + 63));
}

/// What stays in memory of one zone's sample, as the points of its pages' resident spans.
fn resident(
    zone_keys: (u8, u8),
    generators: Vec<Generator>,
    loop_: (u32, u32),
) -> Vec<(usize, usize)> {
    let mut all = vec![keys(zone_keys.0, zone_keys.1)];
    all.extend(generators);
    let mut file = one(all, false);
    file.samples[0].points = [0, LENGTH as u32, loop_.0, loop_.1];
    let bank = Disk::new(file.bytes()).streamed();
    let sample = SampleId {
        instrument: bank.instrument(),
        sample: 0,
    };
    let paged = bank.paged_sample(sample).expect("a paged sample");
    let spans: Vec<(usize, usize)> = paged
        .resident
        .iter()
        .map(|span| (span.start.get(), span.end.get()))
        .collect();
    let points: usize = spans.iter().map(|&(from, to)| to - from).sum();
    assert_eq!(bank.resident_bytes(), 2 * points);
    spans
}

/// Every point a note can start at has a head after it: 10 ms at the highest ratio its zone reads
/// at, and two points either side.
#[test]
fn a_head_is_at_the_start_of_every_zone() {
    let still = (5_000, 90_000);
    // 1500 cents: an octave over the 300 of `HEAD`.
    let octave = 1_142;
    for (zone_keys, generators, spans) in [
        ((60, 60), vec![], vec![(0, HEAD + 2)]),
        (
            (60, 60),
            vec![amount(0, 1_000)],
            vec![(998, 1_000 + HEAD + 2)],
        ),
        (
            (60, 60),
            vec![amount(COARSE_TUNE, 12)],
            vec![(0, octave + 2)],
        ),
        ((48, 72), vec![], vec![(0, octave + 2)]),
        ((48, 72), vec![amount(SCALE_TUNING, 0)], vec![(0, HEAD + 2)]),
        (
            (60, 60),
            vec![amount(MOD_LFO_TO_PITCH, -1_200)],
            vec![(0, octave + 2)],
        ),
        (
            (60, 60),
            vec![amount(MOD_ENV_TO_PITCH, -1_200)],
            vec![(0, HEAD + 2)],
        ),
        // Two octaves at most.
        (
            (60, 60),
            vec![amount(COARSE_TUNE, 48)],
            vec![(0, 4 * 480 + 2)],
        ),
    ] {
        assert_eq!(
            resident(zone_keys, generators.clone(), still),
            spans,
            "{zone_keys:?} {generators:?}"
        );
    }
}

/// A bank told of a wider bend range keeps a head as long as a note bent that far needs.
#[test]
fn a_wider_bend_range_lengthens_the_head() {
    let disk = Disk::new(one(vec![keys(60, 60)], false).bytes());
    let source = disk.clone();
    let settings = StreamSettings {
        lead: Lead::MIN,
        ..StreamSettings::default()
    };
    let bank = BankLoader::streamed(move || source.open(), settings)
        .with_pitch_bend_sensitivity(Semitones::new(48.0))
        .run()
        .expect("a bank");
    let sample = SampleId {
        instrument: bank.instrument(),
        sample: 0,
    };
    let paged = bank.paged_sample(sample).expect("a paged sample");
    // 10 ms of 48 kHz at four octaves of bend and the 100 cents of the two vibratos (§8.4).
    let head = (480.0 * 16.0 * 2f64.powf(100.0 / 1200.0)).ceil() as usize;
    assert_eq!(paged.resident[0].end.get(), head + 2);
}

/// A loop no longer than a page is in memory whole; after the end of a loop until release a head
/// is where a release leaves it.
#[test]
fn a_loop_keeps_what_comes_round_too_soon_for_a_page() {
    let head = (0, HEAD + 2);
    let continuous = || vec![amount(MODES, 1)];
    let at = |end| resident((60, 60), continuous(), (5_000, end));
    assert_eq!(at(5_999), [head, (4_998, 6_001)]);
    // A loop and its reach of exactly one page is short, one point more is not.
    assert_eq!(at(5_000 + PAGE as u32 - 4).len(), 2);
    assert_eq!(at(5_000 + PAGE as u32 - 3), [head]);
    assert_eq!(
        resident((60, 60), vec![amount(MODES, 3)], (5_000, 90_000)),
        [head, (89_998, 90_000 + HEAD + 2)]
    );
}

/// A sample that paging would leave no more than a page of out of is kept whole.
#[test]
fn a_short_sample_is_whole() {
    let paged = |length: usize| {
        let mut file = one(vec![keys(60, 60)], false);
        file.smpl = Some(smpl(length, 1));
        file.samples[0].points = [0, length as u32, 0, 0];
        let bank = Disk::new(file.bytes()).streamed();
        let sample = SampleId {
            instrument: bank.instrument(),
            sample: 0,
        };
        let region = sounding(&bank, 60, 100)[0];
        let layer = &bank.region(region).layers()[0];
        assert_eq!(
            bank.points(layer).is_none(),
            bank.paged_sample(sample).is_some()
        );
        bank.paged_sample(sample).is_some()
    };
    // The view is the sample and the 46 points after it.
    let most_whole = HEAD + 2 + PAGE - 46;
    assert!(!paged(most_whole));
    assert!(paged(most_whole + 1));
}

#[test]
fn a_file_that_changed_is_not_read() {
    let file = one(vec![], false);
    let disk = Disk::new(file.bytes());
    let bank = disk.streamed();
    let sample = SampleId {
        instrument: bank.instrument(),
        sample: 0,
    };
    assert!(bank.open_sample(sample).is_ok());
    let mut longer = file.bytes();
    longer.push(0);
    *disk.0.lock().unwrap() = longer.into();
    assert!(matches!(
        bank.open_sample(sample),
        Err(OpenSampleError::Changed)
    ));
    let other = disk_of_one().streamed();
    assert!(matches!(
        other.open_sample(sample),
        Err(OpenSampleError::NotPaged)
    ));
    assert!(other.paged_sample(sample).is_none());
}

fn disk_of_one() -> Disk {
    Disk::new(one(vec![], false).bytes())
}

/// A streamed load is refused as a whole one is, and by the source's error where it has one.
#[test]
fn a_streamed_load_says_why_it_failed() {
    let bytes = one(vec![], false).bytes();
    let load = |disk: Disk| {
        BankLoader::streamed(move || disk.open(), StreamSettings::default())
            .run()
            .map(drop)
    };
    assert_eq!(
        load(Disk::new(bytes[..bytes.len() - 1].to_vec())),
        Err(LoadError::Parse(
            parse(&bytes[..bytes.len() - 1]).expect_err("cut")
        ))
    );
    assert_eq!(
        load(Disk::new(Vec::new())),
        Err(LoadError::Parse(ParseError::NotRiff))
    );
    let refused = BankLoader::streamed(
        || Err::<Cursor<Vec<u8>>, _>(io::ErrorKind::PermissionDenied.into()),
        StreamSettings::default(),
    )
    .run();
    let Err(LoadError::Source(error)) = refused else {
        panic!("the source's error: {refused:?}");
    };
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}

/// A compressed bank is decoded whole, as it is without streaming.
#[cfg(feature = "sf3")]
#[test]
fn a_compressed_bank_is_loaded_whole() {
    let file = File::compressed();
    let bytes = file.bytes();
    let disk = Disk::new(bytes.clone());
    let source = disk.clone();
    let mut loader = BankLoader::streamed(move || source.open(), StreamSettings::default());
    while loader.step().expect("a bank").is_continue() {}
    let (bank, given) = loader.into_parts();
    let bank = bank.expect("loaded");
    assert_eq!(bank.stream_settings(), None);
    assert_eq!(given, bytes);
    assert_eq!(bank.resident_bytes(), disk.whole().resident_bytes());
}

/// A sample that ends while the voice slides to silence does not cut the slide.
#[test]
fn a_slide_outlasts_the_end_of_its_sample() {
    // An end two points past what stays in memory, so that it is reached before the next look at
    // the controls: `endAddrsOffset` and its coarse form (§8.1.2, generators 1 and 12) take the
    // end from 200000 to 575.
    let end = vec![keys(60, 60), amount(12, -6), amount(1, -2_817)];
    let disk = Disk::new(one(end, false).bytes());
    let want = Play::struck(disk.whole(), 60, 127).render::<f64>(1_024)[0].clone();
    let mut play = Play::struck(disk.streamed(), 60, 127);
    let late = play.render::<f64>(1_024)[0].clone();
    let from = HEAD + 2;
    assert_eq!(late[..from], want[..from]);
    assert!(
        want[575..].iter().all(|&x| x == 0.0),
        "the sample has ended"
    );
    for (k, &got) in late[from..from + 64].iter().enumerate() {
        let slid = want[from - 1] * ((63 - k) as f64 / 64.0);
        assert!((got - slid).abs() < 1e-12, "{k}: {got} {slid}");
    }
    assert!(play.voice.is_ended());
}

/// A sample too short for paging to save anything of stays whole, so a step reads all its
/// points, and adds to the progress in proportion to them.
#[test]
fn a_step_of_a_streamed_load_adds_progress_in_proportion_to_what_it_reads() {
    let sample_at = |start, end| Sample {
        points: [start, end, start + 1, end - 1],
        ..Sample::default()
    };
    let file = File {
        presets: vec![tutti_soundfont_file_testing::Preset {
            name: "preset",
            zones: vec![zone([instrument(0)])],
            ..Default::default()
        }],
        instruments: vec![tutti_soundfont_file_testing::Instrument {
            name: "instrument",
            zones: vec![zone([sample(0)]), zone([sample(1)])],
        }],
        samples: vec![sample_at(0, 100), sample_at(146, 446)],
        smpl: Some(vec![0; 2 * 492]),
        ..File::default()
    };
    let disk = Disk::new(file.bytes());
    let mut loader = BankLoader::streamed(move || disk.open(), StreamSettings::default());
    assert_eq!(loader.progress(), 0.0);
    let mut seen = Vec::new();
    while loader.step().expect("a step").is_continue() {
        seen.push(loader.progress());
    }
    seen.push(loader.progress());
    // The records, the first sample, then the other, which makes the bank.
    assert_eq!(seen.len(), 3);
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
    assert_eq!(seen[2], 1.0);
    // The samples are read in the file's order: 100 points and the 46 zeros after them (§6.1),
    // then 300 and theirs.
    let first = seen[1] - seen[0];
    let last = seen[2] - seen[1];
    assert!(
        (last / first - 346.0 / 146.0).abs() < 1e-4,
        "{first} {last} {seen:?}"
    );
}

/// A page that comes shortly before a sample ends, or never: past the end the sample is silence,
/// so no frame there is counted, and the count does not turn on the blocks.
#[test]
fn a_late_page_counts_no_frame_past_the_end_of_the_sample() {
    const END: usize = 100_000;
    let from = HEAD + 2;
    let mut file = one(vec![keys(60, 60)], false);
    file.samples[0].points = [0, END as u32, 0, 0];
    let disk = Disk::new(file.bytes());
    // How many frames before the end the page comes.
    for short in [0, 1, 10, 40, 100] {
        // With the page, the frames up to it and then those of the fade back but for its last.
        let want = END - short - from + short.min(63);
        for block in [1, 7, 64, 4_096] {
            let mut play = Play::struck(disk.streamed(), 60, 127);
            let mut at = 0;
            while at < END + 200 {
                let to = if at < END - short {
                    END - short
                } else {
                    END + 200
                };
                if at == END - short && short > 0 {
                    play.feed(2_000);
                }
                let frames = block.min(to - at);
                play.render::<f64>(frames);
                at += frames;
            }
            assert_eq!(
                play.voice.missing(),
                Samples::new(want),
                "page {short} frames before the end, blocks of {block}"
            );
        }
    }
}
