# Contributing to tutti-soundfont

## What belongs here

Reading and writing SoundFont files, and what a bank sounds: its regions, modulators and voice.
Which notes sound at once, which voice to take and the audio graph are the app's. No crate here
opens a file by its path, a device or a thread: a bank is read from bytes or from a source the
caller gives.

## Crates

A crate's level is one above the highest crate of this repository it depends on, and 0 if it
depends on none. Dependencies go one way: a crate depends only on crates at a lower level. CI runs
`ci/check-layers.sh`, which fails on a dependency that does not point to a lower level and on a row
of the table that is not at its crate's level. `ci/check-layers-test.sh` tests the check.

| Level | Crate | What it is |
|---|---|---|
| 0 | [`tutti-soundfont-file`](crates/tutti-soundfont-file) | Reads a bank from bytes into a validated model, and writes one: no synthesis. `no_std`. |
| 1 | [`tutti-soundfont`](crates/tutti-soundfont) | What a bank sounds: its regions, modulators and voice. Graph-free. `no_std`. |

`testing` builds files for tests and `xtask` holds the checks; neither is published.

## Checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
cargo deny check
ci/check-layers.sh
ci/check-layers-test.sh
cargo xtask check-revisions
cargo xtask check-conformance
```

`.github/workflows/ci.yml` also builds for `wasm32-unknown-unknown`, `x86_64-unknown-none` and
`thumbv7em-none-eabihf`, a target with no 64-bit atomics and no std: each crate builds for it with
no features and with every feature but `std`.

## Features

The `std` feature of each crate is the one that needs std: it adds what reads over `std::io`,
`Bank::read`, `Bank::write` and `Records` in the file crate and the streamed load in
`tutti-soundfont`. The `sf3` feature encodes (file crate) or decodes (`tutti-soundfont`) Ogg
Vorbis and needs no std.

## The specification

The specification is the oracle. A file is either refused with a named error or read with every
fault the specification tolerates listed. Where its text is unclear, the documentation of the item
concerned states the reading chosen and cites the section.

Its licence does not allow its text to be distributed: no sentence or table of it goes into this
repository. Say it in your own words and cite the section.

## Conformance

`conformance/<crate>.txt` lists the clauses each crate answers for, each one `covered` by a tagged
test, `missing`, `unverified` (tested, with its citation not yet checked), `informative` (no
requirement), `instrument` (only what the sound or the product does) or not applicable, the last
three with a citation. A test claims a clause with a `/// Spec: id` line. `cargo xtask
check-conformance` holds the lists and the tags to each other, prints the counts, and runs in CI;
the `missing` rows are the work list.

## Dependencies

The sibling tutti-audio repositories are git dependencies, pinned by revision. `Cargo.lock` takes
one revision of each repository, or the types do not unify; `cargo xtask check-revisions` checks
it.

The `[dependencies]` blocks of `README.md` and `crates/tutti-soundfont/README.md` name the
revisions of tutti-midi-spec and tutti-units. Move them together with the ones in `Cargo.toml`.
No check compares them.

## Documentation

The crates' README examples are compiled by `cargo test`. The one in the root `README.md` is the
same code as in `crates/tutti-soundfont/README.md`: change both.

## Open points

- On a damaged SF3 sample stream the two crates differ. Where a page has a wrong checksum or
  sequence number, or a stream has no last page before the first page of the next one,
  `tutti-soundfont-file` still counts a decoded length and `tutti-soundfont` refuses the stream.
  In the last case the length counted is that of the later stream alone. `tutti-soundfont-file`
  also takes the first page of a chain without checking its checksum. Closing this needs a way to
  read the streams of a file and their lengths without parsing the codec headers, which
  `tutti-vorbis` does not offer.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## Releasing

The sibling crates are git dependencies until they are published, and crates.io refuses a crate
with a git dependency, so those are published first. `release-plz.toml` publishes this repository's
crates in dependency order.
