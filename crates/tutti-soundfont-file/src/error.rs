//! Why a file is refused.

use crate::info::Version;
use core::fmt;

/// The four characters that name a part of a file (§3.1).
///
/// A SoundFont file is made of *chunks*, each with such a name. Errors use it to say where the
/// fault is.
///
/// # Examples
///
/// ```
/// use tutti_soundfont_file::ChunkId;
///
/// assert_eq!(ChunkId(*b"phdr").to_string(), "phdr");
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkId(pub [u8; 4]);

impl fmt::Display for ChunkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.escape_ascii())
    }
}

impl fmt::Debug for ChunkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChunkId(\"{self}\")")
    }
}

/// Why a file is refused: its structure is broken (§3.3, §10.1).
///
/// A `chunk` or `list` field names the part by its four characters. A list is named by its kind:
/// `INFO`, `sdta` or `pdta`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseError {
    /// The bytes do not start with a `RIFF` chunk header (§4.1).
    #[error("not a RIFF file")]
    NotRiff,
    /// The RIFF form is not `sfbk` (§4.1).
    #[error("the RIFF form is not sfbk")]
    NotSoundFont,
    /// A chunk's size, or its pad byte, runs past its parent, or a parent ends inside a chunk
    /// header (§3.3).
    #[error("the {chunk} chunk is truncated")]
    Truncated {
        /// The chunk whose bytes are not all there.
        chunk: ChunkId,
    },
    /// The file holds bytes past the end of its RIFF chunk: its two lengths disagree (§3.3).
    #[error("{bytes} bytes follow the RIFF chunk")]
    TrailingBytes {
        /// How many bytes.
        bytes: usize,
    },
    /// A mandatory chunk or sub-chunk is absent (§4, §5.1, §10.1).
    #[error("the {chunk} chunk is missing")]
    MissingChunk {
        /// The absent chunk.
        chunk: ChunkId,
    },
    /// A chunk comes after one it must precede (§3.1, §3.2).
    #[error("the {chunk} chunk is out of order")]
    ChunkOrder {
        /// The chunk that comes too late.
        chunk: ChunkId,
    },
    /// A chunk the format does not have there, or a second copy of one it does (§10.2).
    #[error("unexpected {chunk} chunk in {list}")]
    UnknownChunk {
        /// The chunk.
        chunk: ChunkId,
        /// The list, or the RIFF chunk, that holds it.
        list: ChunkId,
    },
    /// `ifil` is not four bytes (§5.1).
    #[error("ifil is {size} bytes, not 4")]
    VersionSize {
        /// Its size in bytes.
        size: usize,
    },
    /// The major version is not 2 or 3. A SoundFont 1.x file is a different format (§1.4);
    /// 3 is the compressed extension; no other is described. §5.1 has the version tell a reader
    /// whether it can use the file's format.
    #[error("SoundFont version {}.{} is not supported", version.major, version.minor)]
    UnsupportedVersion {
        /// The version `ifil` states.
        version: Version,
    },
    /// A chunk's size does not divide into whole records (§7.2 to §7.10).
    #[error("the {chunk} chunk's size of {size} is not a whole number of records")]
    RecordSize {
        /// The chunk.
        chunk: ChunkId,
        /// Its size in bytes.
        size: usize,
    },
    /// `phdr` or `inst` with fewer than two records, or `shdr` with no terminal record (§7.2,
    /// §7.6, §7.10).
    #[error("the {chunk} chunk has {records} records, too few")]
    TooFewRecords {
        /// The chunk.
        chunk: ChunkId,
        /// How many records it has.
        records: usize,
    },
    /// The indices a chunk holds into another go down, or the terminal one does not
    /// match that chunk's size (§7.2, §7.3, §7.6, §7.7).
    #[error("the indices of {chunk} into {into} go down or disagree with its size")]
    Indices {
        /// The chunk that holds the indices.
        chunk: ChunkId,
        /// The chunk they point into.
        into: ChunkId,
    },
    /// A preset zone names an instrument at or past the terminal one (§7.5).
    #[error("pgen names instrument {index}, which does not exist")]
    NoSuchInstrument {
        /// The index named.
        index: u16,
    },
    /// An instrument zone names a sample at or past the terminal one (§7.9).
    #[error("igen names sample {index}, which does not exist")]
    NoSuchSample {
        /// The index named.
        index: u16,
    },
    /// A sample is flagged as being in ROM and the file has no valid `irom` (§7.10).
    #[error("shdr record {sample} is a ROM sample and the file has no valid irom")]
    RomWithoutIrom {
        /// The sample header's index.
        sample: usize,
    },
    /// `smpl` of a version 2 file holds an odd number of bytes (§6). A version 3 file's may, for
    /// its compressed streams.
    #[error("smpl has an odd size of {size}")]
    OddSampleData {
        /// Its size in bytes.
        size: usize,
    },
}
