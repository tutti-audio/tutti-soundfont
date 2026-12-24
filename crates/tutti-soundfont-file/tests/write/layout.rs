//! The bytes of a written file, chunk by chunk.

use crate::{bank, holding, instrument, looping, name, preset, ramp, sample, text, zone};
use tutti_buffers::I24;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{
    Bank, BankInfo, Content, EncodeError, ExclusiveClass, InfoText, InstrumentGlobal, KeyRange,
    Pcm, PcmSpan, RomSpan, SampleGenerators, SampleMode, ValueGenerator, VelocityRange, Version,
};
use tutti_soundfont_file_testing as testing;

/// The chunks that fill `data`: their ids and their bytes.
fn chunks(mut data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    while let Some((header, rest)) = data.split_first_chunk::<8>() {
        let [a, b, c, d, size @ ..] = *header;
        let size = u32::from_le_bytes(size) as usize;
        assert_eq!(size % 2, 0, "every written chunk has an even size");
        out.push(([a, b, c, d], &rest[..size]));
        data = &rest[size..];
    }
    assert_eq!(data, [], "nothing after the last chunk");
    out
}

/// The sub-chunks of the list `form` of a file.
fn list<'a>(file: &'a [u8], form: &[u8; 4]) -> Vec<([u8; 4], &'a [u8])> {
    let riff = chunks(file)[0].1;
    let found = chunks(&riff[4..])
        .into_iter()
        .find(|(_, data)| data.starts_with(form));
    chunks(&found.expect("the list").1[4..])
}

fn find<'a>(file: &'a [u8], form: &[u8; 4], id: &[u8; 4]) -> Option<&'a [u8]> {
    let found = list(file, form).into_iter().find(|(name, _)| name == id);
    found.map(|(_, data)| data)
}

/// The generator records of a chunk as operators and amounts.
fn generators(data: &[u8]) -> Vec<(u16, i16)> {
    let records = data.as_chunks::<4>().0.iter();
    records
        .map(|r| {
            (
                u16::from_le_bytes([r[0], r[1]]),
                i16::from_le_bytes([r[2], r[3]]),
            )
        })
        .collect()
}

fn info_of_every_string() -> BankInfo {
    let mut info = BankInfo::new(text("Name"));
    info.rom = Some((
        text("1MGM"),
        Version {
            major: 1,
            minor: 36,
        },
    ));
    info.date = Some(InfoText::date(1995, 5, 1).expect("a date"));
    info.engineers = Some(text("Tim"));
    info.product = Some(text("SBAWE32"));
    info.copyright = Some(text("(c)"));
    info.comments = Some(text(&"c".repeat(65_535)));
    info.tools = Some(InfoText::tools("tool 1", "").expect("a tool"));
    info
}

/// Spec: sf2/3.1#3
#[test]
fn info_is_written_in_document_order() {
    let mut bank = bank().0;
    bank.set_info(info_of_every_string()).expect("an INFO list");
    let file = bank.to_vec().expect("a file");
    let ids: Vec<_> = list(&file, b"INFO").into_iter().map(|c| c.0).collect();
    let order = [
        b"ifil", b"isng", b"INAM", b"irom", b"iver", b"ICRD", b"IENG", b"IPRD", b"ICOP", b"ICMT",
        b"ISFT",
    ];
    assert_eq!(ids, order.map(|id| *id));
    let forms: Vec<_> = chunks(&chunks(&file)[0].1[4..])
        .iter()
        .map(|(id, data)| (*id, data[..4].to_vec()))
        .collect();
    assert_eq!(
        forms,
        [b"INFO", b"sdta", b"pdta"].map(|form| (*b"LIST", form.to_vec()))
    );
}

#[test]
fn info_strings_are_terminated_to_an_even_size_and_ifil_is_2_04() {
    let mut bank = bank().0;
    bank.set_info(info_of_every_string()).expect("an INFO list");
    let file = bank.to_vec().expect("a file");
    let get = |id| find(&file, b"INFO", id).expect("written");
    assert_eq!(get(b"ifil"), [2, 0, 4, 0]);
    assert_eq!(get(b"iver"), [1, 0, 36, 0]);
    // An odd string takes one terminator and an even one two.
    assert_eq!(get(b"IENG"), b"Tim\0");
    assert_eq!(get(b"INAM"), b"Name\0\0");
    assert_eq!(get(b"ICMT").len(), 65_536);
    assert_eq!(get(b"isng"), b"EMU8000\0");
}

/// Spec: sf2/6.1#2
#[test]
fn zero_points_follow_every_sample() {
    let (mut bank, _, _, _) = bank();
    bank.push_sample(sample(49)).expect("a sample");
    let file = bank.to_vec().expect("a file");
    let smpl = find(&file, b"sdta", b"smpl").expect("sample data");
    let points: Vec<_> = smpl
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| i16::from_le_bytes(p))
        .collect();
    let zeros = [0; 46];
    assert_eq!(points, [&ramp(100)[..], &zeros, &ramp(49), &zeros].concat());
    let shdr = find(&file, b"pdta", b"shdr").expect("sample headers");
    let word = |record: usize, at: usize| {
        let from = 46 * record + 20 + 4 * at;
        u32::from_le_bytes(shdr[from..from + 4].try_into().expect("four bytes"))
    };
    let header = |record| [0, 1, 2, 3].map(|at| word(record, at));
    assert_eq!(header(0), [0, 100, 8, 92]);
    assert_eq!(header(1), [146, 195, 154, 187]);
    assert_eq!(find(&file, b"sdta", b"sm24"), None);
}

#[test]
fn wide_points_are_split_and_sm24_is_rounded_up_to_even() {
    let mut bank = bank().0;
    let wide: Vec<_> = (0..49)
        .map(|n| I24::new(0x01_0203 * (n - 20)).expect("24 bits"))
        .collect();
    let pcm = Pcm::new(wide.clone()).expect("49 points");
    bank.push_sample(holding(Content::Pcm(pcm)))
        .expect("a sample");
    let file = bank.to_vec().expect("a file");
    let smpl = find(&file, b"sdta", b"smpl").expect("sample data");
    let low = find(&file, b"sdta", b"sm24").expect("low bytes");
    let points = 100 + 46 + 49 + 46;
    assert_eq!((smpl.len(), low.len()), (2 * points, points + 1));
    for (at, point) in wide.iter().enumerate() {
        let at = 146 + at;
        let [bottom, mid, top] = point.to_le_bytes();
        assert_eq!(
            (low[at], &smpl[2 * at..2 * at + 2]),
            (bottom, &[mid, top][..])
        );
    }
    // A 16-bit sample beside a wide one has zeros below.
    assert!(low[..146].iter().all(|&byte| byte == 0));
    assert_eq!(low[points], 0);
}

#[test]
fn a_bank_of_rom_samples_has_no_sample_data() {
    let mut bank = Bank::new(text("rom"));
    let mut info = bank.info().clone();
    info.rom = Some((text("1MGM"), Version { major: 1, minor: 0 }));
    bank.set_info(info).expect("a ROM");
    let span = PcmSpan {
        start: 5,
        end: 105,
        loop_start: 20,
        loop_end: 60,
    };
    let rom = holding(Content::Rom(RomSpan::new(span).expect("a ROM sample")));
    let at = bank.push_sample(rom).expect("a sample");
    let at = bank
        .push_instrument(instrument(vec![looping(at)]))
        .expect("an instrument");
    bank.push_preset(preset(at)).expect("a preset");
    let file = bank.to_vec().expect("a file");
    assert_eq!(list(&file, b"sdta"), []);
    let shdr = find(&file, b"pdta", b"shdr").expect("sample headers");
    assert_eq!(shdr[20..24], 5_u32.to_le_bytes());
    assert_eq!(shdr[44..46], 0x8001_u16.to_le_bytes());
}

#[test]
fn generators_are_written_in_order_and_the_global_zone_first() {
    let (mut bank, sample_index, at, _) = bank();
    let key = |n| NoteNumber::new(n).expect("a key");
    let mut local = zone(sample_index);
    local.keys = KeyRange::new(key(10), key(20));
    local.velocities = VelocityRange::new(U7::new(1).unwrap(), U7::new(2).unwrap());
    local.generators.set(ValueGenerator::ScaleTuning, 50);
    local.generators.set(ValueGenerator::Pan, -500);
    local.sample_generators = SampleGenerators {
        start: Some(1),
        end: Some(-1),
        loop_start: Some(2),
        loop_end: Some(-2),
        start_coarse: Some(0),
        end_coarse: Some(0),
        loop_start_coarse: Some(0),
        loop_end_coarse: Some(0),
        key: Some(Some(key(61))),
        velocity: Some(None),
        mode: Some(SampleMode::UntilRelease),
        exclusive_class: Some(ExclusiveClass::new(3)),
        root_key: Some(None),
    };
    let mut whole = instrument(vec![local]);
    whole.global = Some(InstrumentGlobal {
        keys: None,
        velocities: None,
        generators: Default::default(),
        sample_generators: SampleGenerators {
            exclusive_class: Some(None),
            ..Default::default()
        },
        modulators: Vec::new(),
    });
    bank.set_instrument(at, whole).expect("in place");
    let file = bank.to_vec().expect("a file");
    let igen = generators(find(&file, b"pdta", b"igen").expect("generators"));
    let range = |low, high| i16::from_le_bytes([low, high]);
    assert_eq!(
        igen,
        [
            (57, 0),
            (43, range(10, 20)),
            (44, range(1, 2)),
            (0, 1),
            (1, -1),
            (2, 2),
            (3, -2),
            (4, 0),
            (12, 0),
            (17, -500),
            (45, 0),
            (46, 61),
            (47, -1),
            (50, 0),
            (54, 3),
            (56, 50),
            (57, 3),
            (58, -1),
            (53, 0),
            (0, 0),
        ]
    );
}

#[test]
fn each_chunk_ends_with_its_terminal_record() {
    let file = bank().0.to_vec().expect("a file");
    let get = |id| find(&file, b"pdta", id).expect("written");
    let named = |name: &[u8], rest: &[u8], size: usize| {
        let mut record = vec![0; size];
        record[..name.len()].copy_from_slice(name);
        record[20..20 + rest.len()].copy_from_slice(rest);
        record
    };
    // One zone at each level: the terminal header's bag index is 1.
    assert_eq!(get(b"phdr")[38..], named(b"EOP", &[0, 0, 0, 0, 1, 0], 38));
    assert_eq!(get(b"inst")[22..], named(b"EOI", &[1, 0], 22));
    assert_eq!(get(b"shdr")[46..], named(b"EOS", &[], 46));
    assert_eq!(get(b"pbag")[4..], [1, 0, 0, 0]);
    assert_eq!(get(b"ibag")[4..], [1, 0, 0, 0]);
    assert_eq!(get(b"pgen")[4..], [0; 4]);
    assert_eq!(get(b"igen")[4..], [0; 4]);
    assert_eq!(get(b"pmod"), [0; 10]);
    assert_eq!(get(b"imod"), [0; 10]);
    // A mono sample links nowhere, and a name's unused bytes are zero.
    assert_eq!(get(b"shdr")[..20], named(b"sample", &[], 20));
    assert_eq!(get(b"shdr")[42..46], [0, 0, 1, 0]);
}

/// The same bank stated to the testing crate, which lays records out on its own.
#[test]
fn default_bank_bytes_match_the_layout_builder() {
    let mut made = Bank::new(text("test"));
    let mut first = sample(48);
    first.original_key = NoteNumber::new(60);
    let at = made.push_sample(first).expect("a sample");
    let at = made
        .push_instrument(instrument(vec![zone(at)]))
        .expect("an instrument");
    let mut stated = preset(at);
    stated.name = name("preset");
    made.push_preset(stated).expect("a preset");
    assert_eq!(
        made.to_vec().expect("a file"),
        testing::Bank::default().bytes()
    );
}

#[test]
fn a_bank_needs_a_preset_and_an_instrument() {
    assert_eq!(Bank::new(text("x")).to_vec(), Err(EncodeError::NoPreset));
    let (mut bank, _, at, preset_at) = bank();
    bank.remove_preset(preset_at).expect("a preset");
    assert_eq!(bank.to_vec(), Err(EncodeError::NoPreset));
    bank.remove_instrument(at).expect("unused");
    assert_eq!(bank.to_vec(), Err(EncodeError::NoPreset));
}

/// Spec: sf2/7.10#12
#[test]
fn a_stereo_pair_is_in_one_instrument() {
    let (mut bank, mono, at, _) = bank();
    let [left, right] = bank.push_pair(sample(48), sample(48)).expect("a pair");
    // A pair no instrument uses is no fault.
    assert!(bank.to_vec().is_ok());
    bank.set_instrument(at, instrument(vec![zone(mono), zone(right)]))
        .expect("in place");
    let split = Err(EncodeError::SplitPair {
        instrument: at,
        sample: right,
    });
    assert_eq!(bank.to_vec(), split);
    // The other side in another instrument does not mend it.
    bank.push_instrument(instrument(vec![zone(left), zone(right)]))
        .expect("an instrument");
    assert_eq!(bank.to_vec(), split);
    bank.set_instrument(at, instrument(vec![zone(right), zone(left)]))
        .expect("in place");
    assert!(bank.to_vec().is_ok());
}

#[test]
fn a_count_past_sixteen_bits_is_refused() {
    let with = |zones: usize, stated: usize, modulators: usize| {
        let (mut bank, at, instrument_at, _) = bank();
        let mut one = zone(at);
        for &generator in &ValueGenerator::ALL[..stated] {
            one.generators.set(generator, 0);
        }
        one.modulators = (0..modulators).map(crate::builder::modulator_to).collect();
        bank.set_instrument(instrument_at, instrument(vec![one; zones]))
            .expect("in place");
        bank.to_vec().map(|_| ())
    };
    assert_eq!(with(65_535, 0, 0), Ok(()));
    assert_eq!(with(65_536, 0, 0), Err(EncodeError::TooManyZones));
    assert_eq!(with(32_768, 1, 0), Err(EncodeError::TooManyGenerators));
    assert_eq!(with(8_192, 0, 8), Err(EncodeError::TooManyModulators));
}

#[test]
fn removed_places_are_numbered_over() {
    let (mut bank, first, at, preset_at) = bank();
    let second = bank.push_sample(sample(48)).expect("a sample");
    let other = bank
        .push_instrument(instrument(vec![zone(second)]))
        .expect("an instrument");
    bank.push_preset(preset(other)).expect("a preset");
    bank.remove_preset(preset_at).expect("a preset");
    bank.remove_instrument(at).expect("unused");
    bank.remove_sample(first).expect("unused");
    let file = bank.to_vec().expect("a file");
    let closing = |id| {
        let all = generators(find(&file, b"pdta", id).expect("generators"));
        all[0]
    };
    assert_eq!((closing(b"pgen"), closing(b"igen")), ((41, 0), (53, 0)));
}
