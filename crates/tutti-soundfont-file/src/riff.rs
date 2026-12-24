//! The RIFF container (§3, §4): chunks, their sizes and their order.

use crate::error::{ChunkId, ParseError};
use alloc::vec::Vec;

pub(crate) const RIFF: ChunkId = ChunkId(*b"RIFF");
pub(crate) const LIST: ChunkId = ChunkId(*b"LIST");

#[derive(Debug, Clone, Copy)]
pub(crate) struct Chunk<'a> {
    pub(crate) id: ChunkId,
    pub(crate) data: &'a [u8],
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
fn chunk(data: &[u8], parent: ChunkId) -> Result<(Chunk<'_>, &[u8]), ParseError> {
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
pub(crate) fn chunks(mut data: &[u8], parent: ChunkId) -> Result<Vec<Chunk<'_>>, ParseError> {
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
pub(crate) fn ordered<'a, const N: usize>(
    chunks: &[Chunk<'a>],
    ids: [ChunkId; N],
    list: ChunkId,
) -> Result<[Option<&'a [u8]>; N], ParseError> {
    let mut found = [None; N];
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
        found[at] = Some(chunk.data);
        next = at + 1;
    }
    Ok(found)
}

pub(crate) fn required(data: Option<&[u8]>, chunk: ChunkId) -> Result<&[u8], ParseError> {
    data.ok_or(ParseError::MissingChunk { chunk })
}
