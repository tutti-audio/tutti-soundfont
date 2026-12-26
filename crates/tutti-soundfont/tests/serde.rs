//! The `serde` feature: a bank number comes back equal as its number, and one the constructor
//! refuses is refused.

#![cfg(feature = "serde")]

use tutti_soundfont::PresetBank;

#[test]
fn a_bank_number_saves_as_its_number_and_reads_back() {
    for (number, json) in [(0, "0"), (1, "1"), (127, "127"), (128, "128")] {
        let bank = PresetBank::new(number).unwrap();
        assert_eq!(serde_json::to_string(&bank).unwrap(), json);
        assert_eq!(serde_json::from_str::<PresetBank>(json).unwrap(), bank);
    }
}

#[test]
fn a_number_that_names_no_bank_is_refused() {
    for json in ["129", "255", "-1", "\"0\""] {
        assert!(serde_json::from_str::<PresetBank>(json).is_err(), "{json}");
    }
}
