//! The INFO list (§5).

use crate::error::{ChunkId, ParseError};
use crate::ignored::{Ignored, Log, Place};
use crate::riff;
use crate::text::Text;

/// The engine assumed when `isng` is unusable (§5.2).
const DEFAULT_ENGINE: &[u8] = b"EMU8000";

/// The limit of an INFO string's size in bytes, terminators included (§5.2 to §5.11).
const STRING: usize = 256;
/// The limit of the comment's size (§5.10).
const COMMENT: usize = 65_536;

/// A version number, `major.minor` (§5.1, §5.5).
///
/// Version 2.04 has a `minor` of 4, and 2.11 has 11. Versions order as numbers do.
///
/// # Examples
///
/// ```
/// use tutti_soundfont_file::Version;
///
/// let old = Version { major: 2, minor: 1 };
/// let new = Version { major: 2, minor: 4 };
/// assert!(old < new);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Version {
    /// The number left of the point.
    pub major: u16,
    /// The number right of the point.
    pub minor: u16,
}

/// The text that describes a bank, as a file that was read states it (§5).
///
/// Each string is a [`Text`]: its bytes up to the first zero byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Info<'a> {
    /// The version of the format the file follows.
    ///
    /// Its `major` is 2, or 3 for a bank that may hold compressed samples.
    pub version: Version,
    /// The sound chip or engine the bank was made for.
    ///
    /// It reads as `EMU8000` when the file states none, or a string with no terminator.
    ///
    /// §5.2 also asks for `EMU8000` when the engine named is unknown to the reader. The
    /// specification names no other, and which are known depends on the synthesizer. So a
    /// terminated name is given as written, and the synthesizer assumes `EMU8000` for one it does
    /// not know. Names are case-sensitive.
    pub engine: Text<'a>,
    /// `INAM`: the name of the bank.
    pub name: Option<Text<'a>>,
    /// `irom` and `iver`: the ROM that the bank's ROM samples are in, and its revision, when
    /// both are usable (§5.4, §5.5).
    pub rom: Option<(Text<'a>, Version)>,
    /// `ICRD`: the date of creation.
    pub date: Option<Text<'a>>,
    /// `IENG`: the sound designers and engineers.
    pub engineers: Option<Text<'a>>,
    /// `IPRD`: the product the bank is for.
    pub product: Option<Text<'a>>,
    /// `ICOP`: the copyright message.
    pub copyright: Option<Text<'a>>,
    /// `ICMT`: comments.
    pub comments: Option<Text<'a>>,
    /// `ISFT`: the tools that made and last changed the bank.
    pub tools: Option<Text<'a>>,
}

/// What [`read`] answers beside the model: a ROM sample needs `irom` alone to be legal (§7.10).
#[derive(Debug)]
pub(crate) struct Read<'a> {
    pub(crate) info: Info<'a>,
    pub(crate) has_irom: bool,
}

const IDS: [&[u8; 4]; 11] = [
    b"ifil", b"isng", b"INAM", b"irom", b"iver", b"ICRD", b"IENG", b"IPRD", b"ICOP", b"ICMT",
    b"ISFT",
];
const IFIL: usize = 0;
const ISNG: usize = 1;
const INAM: usize = 2;
const IROM: usize = 3;
const IVER: usize = 4;
const ICRD: usize = 5;
const IENG: usize = 6;
const IPRD: usize = 7;
const ICOP: usize = 8;
const ICMT: usize = 9;
const ISFT: usize = 10;

fn name(index: usize) -> ChunkId {
    ChunkId(*IDS[index])
}

fn version(data: &[u8]) -> Option<Version> {
    let &[a, b, c, d] = data else { return None };
    Some(Version {
        major: u16::from_le_bytes([a, b]),
        minor: u16::from_le_bytes([c, d]),
    })
}

/// The string in `data`, if its last byte is zero and it is no longer than `limit`.
fn terminated(data: &[u8], limit: usize) -> Option<Text<'_>> {
    if data.len() > limit || data.last() != Some(&0) {
        return None;
    }
    Some(Text::until_zero(data))
}

pub(crate) fn read<'a>(list: &'a [u8], log: &mut Log) -> Result<Read<'a>, ParseError> {
    let mut found = [None; IDS.len()];
    for (at, chunk) in riff::chunks(list, ChunkId(*b"INFO"))?.iter().enumerate() {
        match IDS.iter().position(|&id| *id == chunk.id.0) {
            Some(known) if found[known].is_none() => found[known] = Some((at, chunk.data)),
            _ => log.push(Place::Info, at, Ignored::InfoChunk { chunk: chunk.id }),
        }
    }

    let (_, ifil) = found[IFIL].ok_or(ParseError::MissingChunk { chunk: name(IFIL) })?;
    let version_tag = version(ifil).ok_or(ParseError::VersionSize { size: ifil.len() })?;
    if !matches!(version_tag.major, 2 | 3) {
        return Err(ParseError::UnsupportedVersion {
            version: version_tag,
        });
    }

    let mut string = |id: usize, limit: usize, ascii: bool| {
        let (at, data) = found[id]?;
        let string = terminated(data, limit).filter(|s| !ascii || s.to_bytes().is_ascii());
        if string.is_none() {
            log.push(Place::Info, at, Ignored::InfoString { chunk: name(id) });
        }
        string
    };
    let engine = string(ISNG, STRING, false);
    let bank_name = string(INAM, STRING, false);
    let date = string(ICRD, STRING, true);
    let engineers = string(IENG, STRING, true);
    let product = string(IPRD, STRING, true);
    let copyright = string(ICOP, STRING, true);
    let comments = string(ICMT, COMMENT, true);
    let tools = string(ISFT, STRING, true);

    for required in [ISNG, INAM] {
        if found[required].is_none() {
            let chunk = name(required);
            log.push(Place::Info, usize::MAX, Ignored::MissingInfo { chunk });
        }
    }

    let irom = found[IROM].and_then(|(_, data)| terminated(data, STRING));
    let iver = found[IVER].and_then(|(_, data)| version(data));
    for (chunk, partner, usable) in [(IROM, IVER, irom.is_some()), (IVER, IROM, iver.is_some())] {
        let at = match found[chunk] {
            Some((at, _)) if !usable => at,
            None if found[partner].is_some() => usize::MAX,
            _ => continue,
        };
        log.push(Place::Info, at, Ignored::Rom { chunk: name(chunk) });
    }

    Ok(Read {
        has_irom: irom.is_some(),
        info: Info {
            version: version_tag,
            engine: engine.unwrap_or(Text::until_zero(DEFAULT_ENGINE)),
            name: bank_name,
            rom: irom.zip(iver),
            date,
            engineers,
            product,
            copyright,
            comments,
            tools,
        },
    })
}
