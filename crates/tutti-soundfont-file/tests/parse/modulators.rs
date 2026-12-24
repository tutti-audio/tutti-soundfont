//! Modulators and their enumerators.

use crate::{one_ignored, read};
use tutti_midi1::U7;
use tutti_soundfont_file::{
    Controller, Curve, Destination, Direction, Ignored, Level, Modulator, Polarity, Source,
    SourceController, Transform, ValueGenerator,
};
use tutti_soundfont_file_testing::{Bank, sample, zone};
use tutti_soundfont_file_testing::{Modulator as Record, modulator};

/// The destination word of a link to record `index` of the zone.
const fn link(index: u16) -> u16 {
    0x8000 | index
}

/// The source word `link`.
const LINK: u16 = 127;
/// The source words note-on velocity and key number.
const VELOCITY: u16 = 2;
const KEY: u16 = 3;
const ATTENUATION: u16 = 48;
const LEVEL: Level = Level::Instrument;

/// The default bank with `records` in its instrument zone.
fn with(records: &[Record]) -> Bank {
    let mut bank = Bank::default();
    let mut inner = zone([sample(0)]);
    inner.modulators = records.to_vec();
    bank.instruments[0].zones = vec![inner];
    bank
}

/// The modulators read from `records`, and what was ignored.
fn modulators(records: &[Record]) -> (Vec<Modulator>, Vec<Ignored>) {
    let sf2 = read(&with(records));
    let modulators = sf2.instruments()[0].zones[0].modulators.clone();
    (modulators, sf2.ignored().to_vec())
}

fn cc(number: u8) -> Controller {
    Controller::ControlChange(SourceController::new(U7::new(number).unwrap()).unwrap())
}

fn source(controller: Controller, d: u8, p: u8, curve: Curve) -> Source {
    Source {
        controller,
        direction: [Direction::Positive, Direction::Negative][usize::from(d)],
        polarity: [Polarity::Unipolar, Polarity::Bipolar][usize::from(p)],
        curve,
    }
}

/// The source words of the default modulators (§8.4), with 0x0587 for CC 7: the word §8.4.5
/// gives, 0x0582, does not match the fields it lists for it (a continuous controller, number
/// 7), which make 0x0587.
///
/// Spec: sf2/8.2#1, sf2/8.2.2#1
#[test]
fn sources_decode_their_bits() {
    use Curve::{Concave, Linear};
    let words = [
        (0x0502, source(Controller::NoteOnVelocity, 1, 0, Concave)),
        (0x0102, source(Controller::NoteOnVelocity, 1, 0, Linear)),
        (0x000D, source(Controller::ChannelPressure, 0, 0, Linear)),
        (0x0081, source(cc(1), 0, 0, Linear)),
        (0x0587, source(cc(7), 1, 0, Concave)),
        (0x028A, source(cc(10), 0, 1, Linear)),
        (0x058B, source(cc(11), 1, 0, Concave)),
        (0x00DB, source(cc(91), 0, 0, Linear)),
        (0x00DD, source(cc(93), 0, 0, Linear)),
        (0x020E, source(Controller::PitchWheel, 0, 1, Linear)),
        (
            0x0010,
            source(Controller::PitchWheelSensitivity, 0, 0, Linear),
        ),
    ];
    for (word, expected) in words {
        let mut record = modulator(word, ATTENUATION, 960);
        record.amount_source = word;
        let (read, ignored) = modulators(&[record]);
        assert_eq!(ignored, []);
        let [read] = read[..] else { panic!("one") };
        assert_eq!(
            (read.source, read.amount_source),
            (expected, expected),
            "{word:#06x}"
        );
        assert_eq!(read.amount, 960);
        let generator = Destination::Generator(ValueGenerator::InitialAttenuation);
        assert_eq!(read.destination, generator);
    }
}

/// Spec: sf2/8.2.1#1
#[test]
fn the_general_controllers_are_eight() {
    let known = [0, 2, 3, 10, 13, 14, 16, 127];
    for index in 0..128 {
        // A link source needs a linker.
        let records = [
            modulator(index, ATTENUATION, 1),
            modulator(VELOCITY, link(0), 1),
        ];
        let (_, ignored) = modulators(&records[..if index == LINK { 2 } else { 1 }]);
        let unknown = Ignored::UnknownSource {
            level: LEVEL,
            record: 0,
        };
        let expected = if known.contains(&index) {
            vec![]
        } else {
            vec![unknown]
        };
        assert_eq!(ignored, expected, "{index}");
    }
}

/// Spec: sf2/8.2.1#2, sf2/7.4#2
#[test]
fn an_illegal_control_change_drops_the_modulator() {
    for number in 0..128_u8 {
        let illegal = matches!(number, 0 | 6 | 32..=63 | 98..=101 | 120..=127);
        let word = 0x80 | u16::from(number);
        let source_controller = SourceController::new(U7::new(number).unwrap());
        assert_eq!(source_controller.is_none(), illegal, "{number}");
        for as_amount in [false, true] {
            let mut record = modulator(VELOCITY, ATTENUATION, 1);
            if as_amount {
                record.amount_source = word;
            } else {
                record.source = word;
            }
            let (read, ignored) = modulators(&[record]);
            assert_eq!(
                (read.len(), ignored.len()),
                if illegal { (0, 1) } else { (1, 0) }
            );
        }
    }
}

/// Spec: sf2/8.2.4#1, sf2/7.4#2
#[test]
fn the_source_types_are_four() {
    use Curve::{Concave, Convex, Linear, Switch};
    for (kind, curve) in [Linear, Concave, Convex, Switch].into_iter().enumerate() {
        let word = VELOCITY | u16::try_from(kind).unwrap() << 10;
        let (read, _) = modulators(&[modulator(word, ATTENUATION, 1)]);
        assert_eq!(read[0].source.curve, curve);
    }
    for kind in [4, 8, 32, 63] {
        let (read, ignored) = modulators(&[modulator(VELOCITY | kind << 10, ATTENUATION, 1)]);
        let level = LEVEL;
        assert_eq!(ignored, [Ignored::UnknownSource { level, record: 0 }]);
        assert_eq!(read, []);
    }
}

/// Spec: sf2/8.3#1, sf2/7.4#4, sf2/10.3#1
#[test]
fn the_transforms_are_linear_and_absolute() {
    for (word, transform) in [(0, Transform::Linear), (2, Transform::Absolute)] {
        let mut record = modulator(VELOCITY, ATTENUATION, 1);
        record.transform = word;
        assert_eq!(modulators(&[record]).0[0].transform, transform);
    }
    for word in [1, 3, 0x8000] {
        let mut record = modulator(VELOCITY, ATTENUATION, 1);
        record.transform = word;
        let level = LEVEL;
        let unknown = Ignored::UnknownTransform { level, record: 0 };
        assert_eq!(modulators(&[record]), (vec![], vec![unknown]));
    }
}

/// Spec: sf2/7.4#3, sf2/10.3#1
#[test]
fn a_destination_is_a_value_generator() {
    // A sample generator, a range, an index, an unused one and one past the list.
    for destination in [0, 43, 53, 59, 61, 0x7fff] {
        let level = LEVEL;
        let unknown = Ignored::UnknownDestination { level, record: 0 };
        let records = [modulator(VELOCITY, destination, 1)];
        assert_eq!(modulators(&records), (vec![], vec![unknown]));
    }
}

/// Spec: sf2/7.4#1
#[test]
fn the_terminal_record_is_ignored() {
    let mut riff = Bank::default().riff();
    // A terminal record that would be a modulator, were it one.
    riff.data_mut(b"imod")
        .copy_from_slice(&[2, 0, 48, 0, 1, 0, 0, 0, 0, 0]);
    let sf2 = tutti_soundfont_file::parse(riff.bytes().leak()).unwrap();
    assert_eq!(sf2.instruments()[0].zones[0].modulators, []);
    assert_eq!(sf2.ignored(), []);
}

/// Spec: sf2/7.4#5
#[test]
fn the_later_of_two_identical_modulators_stands() {
    let mut later = modulator(VELOCITY, ATTENUATION, 2);
    // Not part of the identity.
    later.transform = 2;
    let (read, ignored) = modulators(&[modulator(VELOCITY, ATTENUATION, 1), later]);
    let level = LEVEL;
    assert_eq!(ignored, [Ignored::RepeatedModulator { level, record: 0 }]);
    assert_eq!((read.len(), read[0].amount), (1, 2));

    // Any of the three tells two apart.
    let mut other_amount_source = modulator(VELOCITY, ATTENUATION, 1);
    other_amount_source.amount_source = KEY;
    for other in [
        modulator(KEY, ATTENUATION, 1),
        modulator(VELOCITY, 17, 1),
        other_amount_source,
    ] {
        let (read, ignored) = modulators(&[modulator(VELOCITY, ATTENUATION, 1), other]);
        assert_eq!((read.len(), ignored), (2, vec![]));
    }
}

/// Spec: sf2/7.4#6, sf2/7.4#10
#[test]
fn links_name_modulators_of_the_zone() {
    let records = [
        // Ignored, so that the indices after it move down.
        modulator(1, ATTENUATION, 1),
        modulator(VELOCITY, link(3), 2),
        modulator(KEY, link(3), 3),
        modulator(LINK, link(4), 4),
        modulator(LINK, ATTENUATION, 5),
    ];
    let (read, ignored) = modulators(&records);
    assert_eq!(ignored.len(), 1);
    let to = |m: &Modulator| match m.destination {
        Destination::Link(to) => read[to.get()].amount,
        Destination::Generator(_) => 0,
    };
    assert_eq!(read.iter().map(to).collect::<Vec<_>>(), [4, 4, 5, 0]);

    let past = [modulator(VELOCITY, link(1), 1)];
    let level = LEVEL;
    let dangling = Ignored::DanglingLink { level, record: 0 };
    assert_eq!(modulators(&past), (vec![], vec![dangling]));
}

/// Spec: sf2/7.4#6
#[test]
fn a_link_to_a_source_that_takes_none_is_ignored() {
    let records = [
        modulator(VELOCITY, link(1), 1),
        modulator(KEY, ATTENUATION, 2),
    ];
    let (read, ignored) = modulators(&records);
    let level = LEVEL;
    assert_eq!(ignored, [Ignored::DanglingLink { level, record: 0 }]);
    assert_eq!(read[0].amount, 2);
}

/// A link destination falls with what it names, also one named before it falls.
///
/// Spec: sf2/7.4#6
#[test]
fn a_chain_that_ends_past_the_zone_is_ignored() {
    let records = [modulator(VELOCITY, link(1), 1), modulator(LINK, link(9), 2)];
    let level = LEVEL;
    let dangling = |record| Ignored::DanglingLink { level, record };
    assert_eq!(
        modulators(&records),
        (vec![], vec![dangling(0), dangling(1)])
    );
}

/// Spec: sf2/7.4#7
#[test]
fn a_link_source_with_nothing_linked_is_ignored() {
    let level = LEVEL;
    let unlinked = |record| Ignored::UnlinkedSource { level, record };
    let records = [modulator(LINK, ATTENUATION, 1)];
    assert_eq!(modulators(&records), (vec![], vec![unlinked(0)]));
    // A chain whose head is ignored falls link by link.
    let records = [
        modulator(1, link(1), 1),
        modulator(LINK, link(2), 2),
        modulator(LINK, ATTENUATION, 3),
    ];
    let (read, ignored) = modulators(&records);
    assert_eq!(read, []);
    assert_eq!(ignored[1..], [unlinked(1), unlinked(2)]);
    // And when the head is after what it feeds.
    let records = [modulator(LINK, ATTENUATION, 1), modulator(LINK, link(0), 2)];
    assert_eq!(
        modulators(&records),
        (vec![], vec![unlinked(0), unlinked(1)])
    );
}

/// Spec: sf2/7.4#8
#[test]
fn link_is_no_amount_source() {
    let mut record = modulator(VELOCITY, ATTENUATION, 1);
    record.amount_source = LINK;
    let (_, what) = one_ignored(&with(&[record]));
    let level = LEVEL;
    assert_eq!(what, Ignored::LinkedAmountSource { level, record: 0 });
}

/// Spec: sf2/7.4#9
#[test]
fn a_circle_of_links_is_ignored_whole() {
    let level = LEVEL;
    let circle = |record| Ignored::CircularLink { level, record };
    let records = [
        modulator(LINK, link(0), 1),
        modulator(LINK, link(2), 2),
        modulator(LINK, link(3), 3),
        modulator(LINK, link(1), 4),
        // Feeds the circle, and is no part of it.
        modulator(VELOCITY, link(1), 5),
        modulator(KEY, ATTENUATION, 6),
    ];
    let (read, ignored) = modulators(&records);
    assert_eq!(read.iter().map(|m| m.amount).collect::<Vec<_>>(), [6]);
    let dangling = Ignored::DanglingLink { level, record: 4 };
    assert_eq!(
        ignored,
        [circle(0), circle(1), circle(2), circle(3), dangling]
    );
}
