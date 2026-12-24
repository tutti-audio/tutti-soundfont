//! The Ogg framing of a compressed sample, read only for the decoded length and the channel
//! count of a Vorbis stream. Nothing is decoded.

/// The fixed part of a page header, up to and with the number of segments.
const HEADER: usize = 27;
/// The page flag of the last page of a stream.
const END_OF_STREAM: u8 = 0x04;
/// The start of the first packet of a Vorbis stream.
const VORBIS: &[u8] = b"\x01vorbis";

/// One page: its flags, granule position, body and what follows it.
fn page(data: &[u8]) -> Option<(u8, i64, &[u8], &[u8])> {
    let (header, rest) = data.split_first_chunk::<HEADER>()?;
    let [b'O', b'g', b'g', b'S', 0, flags, position @ ..] = header else {
        return None;
    };
    let position = i64::from_le_bytes(*position.first_chunk()?);
    let (table, rest) = rest.split_at_checked(usize::from(header[HEADER - 1]))?;
    let length = table.iter().map(|&segment| usize::from(segment)).sum();
    let (body, rest) = rest.split_at_checked(length)?;
    Some((*flags, position, body, rest))
}

/// The number of channels the identification header at the start of `stream` states, after the
/// signature and the 32 bits of the Vorbis version (Vorbis I §4.2.2). `None` for another codec
/// or a header cut short.
pub(crate) fn vorbis_channels(stream: &[u8]) -> Option<u8> {
    let (_, _, first, _) = page(stream)?;
    first.strip_prefix(VORBIS)?.get(4).copied()
}

/// The number of samples the Ogg Vorbis stream at the start of `stream` decodes to: the
/// granule position of its end-of-stream page. `None` when that cannot be known from the
/// framing: another codec, or pages that are damaged or stop short of the end.
pub(crate) fn vorbis_frames(stream: &[u8]) -> Option<u64> {
    let (_, _, first, _) = page(stream)?;
    if !first.starts_with(VORBIS) {
        return None;
    }
    let mut rest = stream;
    loop {
        let (flags, position, _, next) = page(rest)?;
        if flags & END_OF_STREAM != 0 {
            return u64::try_from(position).ok();
        }
        rest = next;
    }
}
