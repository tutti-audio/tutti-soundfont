# tutti-soundfont-file

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-soundfont/blob/main/Cargo.toml)

Read, change and make SoundFont files: the files that hold recorded instruments for a synthesizer.

- List the instruments in an `.sf2` or `.sf3` file.
- Make a new SoundFont from your own recordings.
- Change one and write it back, with each change checked.
- Get a list of what is wrong with a damaged file, instead of a silent guess.

## Example

```toml
[dependencies]
tutti-soundfont-file = { git = "https://github.com/tutti-audio/tutti-soundfont" }
```

List the presets (the sounds a player can pick) of a file:

```rust,no_run
fn list(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    let bank = tutti_soundfont_file::parse(&bytes)?;
    for preset in bank.presets() {
        println!("{:>3} {:>3}  {}", preset.bank, preset.number, preset.name.as_text());
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    list("piano.sf2")?;
    Ok(())
}
```

To hear a file, use [`tutti-soundfont`](https://github.com/tutti-audio/tutti-soundfont/tree/main/crates/tutti-soundfont). The [documentation of the crate](https://github.com/tutti-audio/tutti-soundfont/blob/main/crates/tutti-soundfont-file/src/lib.rs) explains what is in a file and builds one from nothing. Build it with `cargo doc --open -p tutti-soundfont-file`.

The crate is `no_std` (with `alloc`). The `std` feature adds reading and writing through `std::io`, and `sf3` adds compression. It needs Rust 1.100 or later.

"SoundFont" is a trademark registered to E-mu Systems, Inc. This crate is not affiliated with or endorsed by E-mu Systems or Creative Technology.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-soundfont/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-soundfont/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
