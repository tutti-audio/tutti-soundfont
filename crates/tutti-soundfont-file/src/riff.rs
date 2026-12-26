//! The RIFF container (§3, §4): chunks, their sizes and their order.

use crate::error::{ChunkId, ParseError};
use alloc::vec::Vec;

pub(crate) const RIFF: ChunkId = ChunkId(*b"RIFF");
pub(crate) const LIST: ChunkId = ChunkId(*b"LIST");

/// A chunk's id and its data, or where that is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Chunk<D> {
    pub(crate) id: ChunkId,
    pub(crate) data: D,
}

/// Splits a four-character id off `data`.
fn id(data: &[u8]) -> Option<(ChunkId, &[u8])> {
    let (id, rest) = data.split_first_chunk::<4>()?;
    Some((ChunkId(*id), rest))
}

/// Whether a version 3 writer may leave out the pad byte after an odd chunk: `smpl`, and the
/// `sdta` list and the RIFF chunk around it, whose sizes are then odd. A pad byte is a zero,
/// which starts no chunk id, so the two layouts are told apart without knowing the version. A
/// version 2 file with an odd `smpl` is refused for that size.
fn may_be_unpadded(id: ChunkId, data: &[u8]) -> bool {
    id == ChunkId(*b"smpl") || id == RIFF || (id == LIST && data.starts_with(b"sdta"))
}

/// The chunk at the start of `data` and what follows its pad byte. `parent` is named when not
/// even a header is there.
fn chunk(data: &[u8], parent: ChunkId) -> Result<(Chunk<&[u8]>, &[u8]), ParseError> {
    let cut = ParseError::Truncated { chunk: parent };
    let (id, rest) = id(data).ok_or_else(|| cut.clone())?;
    let (size, rest) = rest.split_first_chunk::<4>().ok_or(cut)?;
    let cut = ParseError::Truncated { chunk: id };
    let size = usize::try_from(u32::from_le_bytes(*size)).map_err(|_| cut.clone())?;
    let (data, rest) = rest.split_at_checked(size).ok_or_else(|| cut.clone())?;
    let unpadded = may_be_unpadded(id, data) && rest.first() != Some(&0);
    let pad = if unpadded { 0 } else { size % 2 };
    let rest = rest.get(pad..).ok_or(cut)?;
    Ok((Chunk { id, data }, rest))
}

/// The chunks that fill `data`, the body of `parent`.
pub(crate) fn chunks(mut data: &[u8], parent: ChunkId) -> Result<Vec<Chunk<&[u8]>>, ParseError> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let (next, rest) = chunk(data, parent)?;
        out.push(next);
        data = rest;
    }
    Ok(out)
}

/// The three LIST chunks of a `sfbk` file, by form (§4.1).
pub(crate) fn lists(bytes: &[u8]) -> Result<[&[u8]; 3], ParseError> {
    if !bytes.starts_with(&RIFF.0) || bytes.len() < 8 {
        return Err(ParseError::NotRiff);
    }
    let (riff, rest) = chunk(bytes, RIFF)?;
    if !rest.is_empty() {
        return Err(ParseError::TrailingBytes { bytes: rest.len() });
    }
    let body = match id(riff.data) {
        Some((form, body)) if form.0 == *b"sfbk" => body,
        _ => return Err(ParseError::NotSoundFont),
    };
    let mut forms = Vec::new();
    for list in chunks(body, RIFF)? {
        if list.id != LIST {
            return Err(ParseError::UnknownChunk {
                chunk: list.id,
                list: RIFF,
            });
        }
        let (form, data) = id(list.data).ok_or(ParseError::Truncated { chunk: LIST })?;
        forms.push(Chunk { id: form, data });
    }
    let ids = [*b"INFO", *b"sdta", *b"pdta"].map(ChunkId);
    let [info, sdta, pdta] = ordered(&forms, ids, RIFF)?;
    Ok([
        required(info, ids[0])?,
        required(sdta, ids[1])?,
        required(pdta, ids[2])?,
    ])
}

/// Matches `chunks` to `ids`, which they follow in order; each may be absent.
pub(crate) fn ordered<D: Clone, const N: usize>(
    chunks: &[Chunk<D>],
    ids: [ChunkId; N],
    list: ChunkId,
) -> Result<[Option<D>; N], ParseError> {
    let mut found = [const { None }; N];
    let mut next = 0;
    for chunk in chunks {
        let unknown = ParseError::UnknownChunk {
            chunk: chunk.id,
            list,
        };
        let at = ids
            .iter()
            .position(|&id| id == chunk.id)
            .ok_or_else(|| unknown.clone())?;
        if found[at].is_some() {
            return Err(unknown);
        }
        if at < next {
            return Err(ParseError::ChunkOrder { chunk: chunk.id });
        }
        found[at] = Some(chunk.data.clone());
        next = at + 1;
    }
    Ok(found)
}

pub(crate) fn required<D>(data: Option<D>, chunk: ChunkId) -> Result<D, ParseError> {
    data.ok_or(ParseError::MissingChunk { chunk })
}

/// The same container walked in a source, which is read only for the headers of its chunks.
#[cfg(feature = "std")]
pub(crate) mod seek {
    use super::{Chunk, LIST, RIFF, may_be_unpadded, ordered, required};
    use crate::error::{ChunkId, ParseError};
    use crate::io::ReadError;
    use alloc::vec::Vec;
    use core::ops::Range;
    use std::io::{Read, Seek, SeekFrom};

    /// The bytes of `source` in `range`, which lies in it.
    pub(crate) fn bytes<R: Read + Seek>(
        source: &mut R,
        range: Range<u64>,
    ) -> Result<Vec<u8>, ReadError> {
        source.seek(SeekFrom::Start(range.start))?;
        let len = range.end - range.start;
        let mut out = Vec::new();
        source.take(len).read_to_end(&mut out)?;
        if out.len() as u64 != len {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        Ok(out)
    }

    /// Up to the first four bytes of `range`.
    fn head<R: Read + Seek>(source: &mut R, range: Range<u64>) -> Result<Vec<u8>, ReadError> {
        bytes(
            source,
            range.start..range.end.min(range.start.saturating_add(4)),
        )
    }

    /// The chunk at the start of `data` and where what follows its pad byte starts.
    fn chunk<R: Read + Seek>(
        source: &mut R,
        data: Range<u64>,
        parent: ChunkId,
    ) -> Result<(Chunk<Range<u64>>, u64), ReadError> {
        let cut = |chunk| ParseError::Truncated { chunk };
        if data.end - data.start < 8 {
            return Err(cut(parent).into());
        }
        let header = bytes(source, data.start..data.start + 8)?;
        let (id, size) = header.split_at(4);
        let id = ChunkId(id.try_into().map_err(|_| cut(parent))?);
        let size = u32::from_le_bytes(size.try_into().map_err(|_| cut(parent))?);
        let body = data.start + 8..data.start + 8 + u64::from(size);
        if body.end > data.end {
            return Err(cut(id).into());
        }
        let form = head(source, body.clone())?;
        let after = head(source, body.end..data.end)?;
        let unpadded = may_be_unpadded(id, &form) && after.first() != Some(&0);
        let next = body.end + if unpadded { 0 } else { u64::from(size % 2) };
        if next > data.end {
            return Err(cut(id).into());
        }
        Ok((Chunk { id, data: body }, next))
    }

    /// The chunks that fill `data`, the body of `parent`.
    pub(crate) fn chunks<R: Read + Seek>(
        source: &mut R,
        mut data: Range<u64>,
        parent: ChunkId,
    ) -> Result<Vec<Chunk<Range<u64>>>, ReadError> {
        let mut out = Vec::new();
        while !data.is_empty() {
            let (next, rest) = chunk(source, data.clone(), parent)?;
            out.push(next);
            data.start = rest;
        }
        Ok(out)
    }

    /// Where the three LIST chunks of a `sfbk` file are, as [`super::lists`] gives them.
    pub(crate) fn lists<R: Read + Seek>(source: &mut R) -> Result<[Range<u64>; 3], ReadError> {
        let len = source.seek(SeekFrom::End(0))?;
        if len < 8 || head(source, 0..len)? != RIFF.0 {
            return Err(ParseError::NotRiff.into());
        }
        let (riff, next) = chunk(source, 0..len, RIFF)?;
        if next != len {
            let bytes = usize::try_from(len - next).unwrap_or(usize::MAX);
            return Err(ParseError::TrailingBytes { bytes }.into());
        }
        let form = head(source, riff.data.clone())?;
        if form != *b"sfbk" {
            return Err(ParseError::NotSoundFont.into());
        }
        let mut forms = Vec::new();
        for list in chunks(source, riff.data.start + 4..riff.data.end, RIFF)? {
            if list.id != LIST {
                return Err(ParseError::UnknownChunk {
                    chunk: list.id,
                    list: RIFF,
                }
                .into());
            }
            let form = head(source, list.data.clone())?;
            let id = ChunkId(
                form.try_into()
                    .map_err(|_| ParseError::Truncated { chunk: LIST })?,
            );
            let data = list.data.start + 4..list.data.end;
            forms.push(Chunk { id, data });
        }
        let ids = [*b"INFO", *b"sdta", *b"pdta"].map(ChunkId);
        let [info, sdta, pdta] = ordered(&forms, ids, RIFF)?;
        Ok([
            required(info, ids[0])?,
            required(sdta, ids[1])?,
            required(pdta, ids[2])?,
        ])
    }
}
