# tutti-soundfont

[![CI](https://github.com/tutti-audio/tutti-soundfont/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-soundfont/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

SoundFont 2 compatible banks in Rust, written from the *SoundFont Technical Specification* 2.04,
and their compressed version 3 extension.
No crate here opens a file, a device or a thread: a bank is read from bytes the caller has.

"SoundFont" is a trademark registered to E-mu Systems, Inc. These crates are not affiliated with
or endorsed by E-mu Systems or Creative Technology. The specification is not distributed with them.

## Crates

A crate's level is one above the highest crate of this repository it depends on, and 0 if it
depends on none. Dependencies go one way: a crate depends only on crates at a lower level. CI runs
`ci/check-layers.sh`, which fails on a dependency that does not point to a lower level and on a row
of the table that is not at its crate's level.

| Level | Crate | What it is |
|---|---|---|
| 0 | [`tutti-soundfont-file`](crates/tutti-soundfont-file) | Reads a bank from bytes into a validated model, and writes one: no synthesis. `no_std`. |
| 1 | [`tutti-soundfont`](crates/tutti-soundfont) | What a bank sounds: its regions, modulators and voice. Graph-free. `no_std`. |

Both crates build for `thumbv7em-none-eabihf`, a target with no 64-bit atomics and no std, with `sf3` and without it. CI checks it.
Each crate's `std` feature, off by default, is the one that needs std: it adds what reads over
`std::io`, `Bank::read` and `Bank::write` in the file crate and the streamed load in
`tutti-soundfont`. Its `sf3` feature, off by default too, encodes samples as Ogg Vorbis and
needs no std.

## The specification

The specification is the oracle. A file is either refused with a named error or read with every
fault the specification tolerates listed. Where its text is unclear, the documentation of the item
concerned states the reading chosen and cites the section.

## Conformance

`conformance/<crate>.txt` lists the clauses each crate answers for, each one `covered` by a tagged
test, `missing`, `unverified` (tested, with its citation not yet checked), `informative` (no
requirement), `instrument` (only what the sound or the product does) or not applicable, the last
three with a citation. A test claims a clause with a `/// Spec: id` line. `cargo xtask
check-conformance` holds the lists and the tags to each other, prints the counts, and runs in CI;
the `missing` rows are the work list.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## Open points

- On a damaged SF3 sample stream the two crates differ. Where a page has a wrong checksum or
  sequence number, or a stream has no last page before the first page of the next one,
  `tutti-soundfont-file` still counts a decoded length and `tutti-soundfont` refuses the stream.
  In the last case the length counted is that of the later stream alone. `tutti-soundfont-file`
  also takes the first page of a chain without checking its checksum. Closing this needs a way to
  read the streams of a file and their lengths without parsing the codec headers, which
  `tutti-vorbis` does not offer.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
