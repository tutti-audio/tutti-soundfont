# tutti-soundfont

What a SoundFont 2 compatible bank sounds: its presets resolved into regions, its modulators and
a voice that renders them (*SoundFont Technical Specification* 2.04). It reads a model made by
`tutti-soundfont-file`, does no input or output and knows no graph. It is `no_std` with `alloc`.

"SoundFont" is a trademark registered to E-mu Systems, Inc. This crate is not affiliated with or
endorsed by E-mu Systems or Creative Technology.

## Features

`sf3` (off by default) decodes the compressed samples of version 3 (SF3) banks, which are Ogg
Vorbis streams, with [`tutti-vorbis`](https://github.com/tutti-audio/tutti-audio-formats), when a
bank is made. Without it such a bank is refused.

`serde` (off by default) gives `Serialize` and `Deserialize` to `PresetBank` and to the MIDI
values of `tutti-midi1`, so an app saves a preset as its bank and program numbers.

## Loading

`Bank::new` makes a bank in one call. `BankLoader` makes the same bank from a file's bytes a step
at a time, for a host that shows progress or gives up midway.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
