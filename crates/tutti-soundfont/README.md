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

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
