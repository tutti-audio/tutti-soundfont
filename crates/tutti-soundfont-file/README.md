# tutti-soundfont-file

Reads SoundFont 2 compatible banks (*SoundFont Technical Specification* 2.04), and the
compressed version 3 (SF3) banks that extend them, into a validated model. It opens no file and does no synthesis, and it is `no_std` with `alloc`; the
`std` feature, off by default, adds `Bank::read` and `Bank::write` over `std::io`.

A `Bank` owns its samples and records, to make or change a bank: every change is checked against
what a file may state, and it is written as a version 2.04 file. A bank that was read becomes
one, with what cannot be carried over left out and listed. Compressed samples are not written.

"SoundFont" is a trademark registered to E-mu Systems, Inc. This crate is not affiliated with or
endorsed by E-mu Systems or Creative Technology.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
