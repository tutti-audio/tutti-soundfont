# tutti-soundfont

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-soundfont/blob/main/Cargo.toml)

Play SoundFont files: load recorded instruments from a file and turn notes into audio.

- Pick a sound from the file and play any key, softly or hard.
- Envelopes, filters, vibrato and the other settings the file asks for.
- Play large files straight from disk.
- Play `.sf3` files, whose recordings are compressed.
- Safe in a real-time audio callback: playing never allocates.

## Example

```toml
[dependencies]
tutti-soundfont = { git = "https://github.com/tutti-audio/tutti-soundfont" }
tutti-soundfont-file = { git = "https://github.com/tutti-audio/tutti-soundfont" }
tutti-midi1 = { git = "https://github.com/tutti-audio/tutti-midi-spec", rev = "d361eac8f261bba60dfaf7f31cbbe60b7934d824" }
tutti-ump = { git = "https://github.com/tutti-audio/tutti-midi-spec", rev = "d361eac8f261bba60dfaf7f31cbbe60b7934d824" }
tutti-units = { git = "https://github.com/tutti-audio/tutti-units", rev = "3c1b1b05e59207b4966eac702d26c956ed9b8d39" }
```

Each `rev` must be the one in this repository's [`Cargo.toml`](https://github.com/tutti-audio/tutti-soundfont/blob/main/Cargo.toml), or Cargo builds two copies of a crate whose types do not match.

Play one note of a file:

```rust,no_run
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont::{Bank, Mix, Outputs, PresetBank, Strike, Voice, VoiceSettings, Window};
use tutti_ump::controller_state::{ControllerState, InitialValues};
use tutti_units::{Cents, SampleRate, Semitones};

/// One second of A4 on the first piano of the file at `path`, left and right.
fn play(path: &str) -> Result<[Vec<f32>; 2], Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    let bank = Bank::new(&tutti_soundfont_file::parse(&bytes)?)?;
    let preset = bank
        .preset(PresetBank::new(0).unwrap(), U7::new(0).unwrap())
        .ok_or("no preset 0")?;

    // The knobs of the MIDI channel, at their usual starting values.
    let channel = ControllerState::new(InitialValues {
        volume: U7::new(100).unwrap(),
        pan: U7::new(64).unwrap(),
        expression: U7::new(127).unwrap(),
        reverb_send: U7::new(40).unwrap(),
        chorus_send: U7::new(0).unwrap(),
        bend_range: Semitones::new(2.0),
        modulation_range: Cents::new(50.0),
    });

    // A note can start several sounds, one voice each. This plays the first.
    let key = NoteNumber::new(69).unwrap();
    let velocity = U7::new(100).unwrap();
    let region = bank.regions(preset, key, velocity).next().ok_or("silent key")?;
    let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    voice.start(&bank, strike, &channel);

    let mut planes = vec![vec![0.0f32; 48_000]; 6];
    let [dry_l, dry_r, reverb_l, reverb_r, chorus_l, chorus_r] = &mut planes[..] else {
        unreachable!()
    };
    let outputs = Outputs {
        dry: [dry_l, dry_r],
        reverb: [reverb_l, reverb_r],
        chorus: [chorus_l, chorus_r],
    };
    let window = Window::new(); // only used when playing from disk
    voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), outputs);
    planes.truncate(2);
    let right = planes.pop().unwrap();
    Ok([planes.pop().unwrap(), right])
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let [left, _right] = play("piano.sf2")?;
    assert!(left.iter().any(|&x| x != 0.0));
    Ok(())
}
```

The [documentation of the crate](https://github.com/tutti-audio/tutti-soundfont/blob/main/crates/tutti-soundfont/src/lib.rs) says which type to use for what. Build it with `cargo doc --open -p tutti-soundfont`.

The crate opens no sound device; you send the audio where you like. It is `no_std` (with `alloc`). The `std`, `sf3` and `serde` features are off by default. It needs Rust 1.100 or later.

"SoundFont" is a trademark registered to E-mu Systems, Inc. This crate is not affiliated with or endorsed by E-mu Systems or Creative Technology.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-soundfont/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-soundfont/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
