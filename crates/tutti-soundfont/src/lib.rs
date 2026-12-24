//! What a SoundFont 2 compatible bank sounds (*SoundFont Technical Specification* 2.04).
//!
//! A [`Bank`] is made once from a model that [`tutti_soundfont_file::parse`] read: it copies the sample data
//! into one allocation and lays every preset over its instruments (§9.4). A note is then a filter
//! over a preset's [`Region`]s by key and velocity. The crate does no input or output, knows no
//! graph, and is `no_std` with `alloc`.
//!
//! "SoundFont" is a trademark registered to E-mu Systems, Inc.
//!
//! # Readings of the specification
//!
//! Where the text is unclear or disagrees with itself, the item concerned states the reading and
//! cites the section: [`Layer::layout`] (where a sample ends and when it loops) and
//! [`Layer::is_instant`] (the time -32768).

#![cfg_attr(not(test), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![forbid(unsafe_code)]

extern crate alloc;

mod bank;
mod layer;
mod pool;
mod resolve;

pub use bank::{Bank, BankError, PresetBank, PresetId, PresetInfo, Region, RegionId};
pub use layer::Layer;
pub use pool::SamplePoints;
