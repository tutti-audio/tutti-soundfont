# tutti-soundfont-file

Reads SoundFont 2 compatible banks (*SoundFont Technical Specification* 2.04), and the
compressed version 3 (SF3) banks that extend them, into a validated model. It opens no file and does no synthesis, and it is `no_std` with `alloc`; the
`std` feature, off by default, adds `Bank::read` and `Bank::write` over `std::io`, and the `sf3`
feature adds `Pcm::compress`, which encodes a sample as Ogg Vorbis.

A `Bank` owns its samples and records, to make or change a bank: every change is checked against
what a file may state. A bank that was read becomes one, with what cannot be carried over left
out and listed. It is written as a version 2.04 file, or as a version 3 file when a sample is
compressed; a compressed sample that was read is written byte for byte, not encoded again, and a
sample is compressed only when the caller asks, at the quality they give.

"SoundFont" is a trademark registered to E-mu Systems, Inc. This crate is not affiliated with or
endorsed by E-mu Systems or Creative Technology.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
