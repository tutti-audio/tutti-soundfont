//! The Ogg framing of a compressed sample, read only for the decoded length, the channel
//! count and the sample rate of its Vorbis streams. Nothing is decoded.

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

/// What the identification header at the start of the first page of a stream states: its
/// channels, and its rate where the header reaches it. They follow the signature and the 32
/// bits of the Vorbis version (Vorbis I §4.2.2). `None` for another codec or a header cut short.
fn identification(first: &[u8]) -> Option<(u8, Option<[u8; 4]>)> {
    let header = first.strip_prefix(VORBIS)?.get(4..)?;
    let (&channels, rest) = header.split_first()?;
    Some((channels, rest.first_chunk().copied()))
}

/// The identification of each Ogg Vorbis stream of the chain at the start of `stream`, in
/// their order (RFC 3533 §4, Vorbis I §A.1.1), and the samples the chain decodes to: the sum
/// of the granule positions of their end-of-stream pages. What follows a stream and is no
/// page ends the chain.
pub(crate) struct Chain<'a> {
    rest: &'a [u8],
}

/// One stream of a chain.
pub(crate) struct Link {
    pub(crate) channels: u8,
    pub(crate) rate: Option<[u8; 4]>,
    /// `None` when its pages are damaged or stop short of the end.
    pub(crate) frames: Option<u64>,
}

impl<'a> Chain<'a> {
    pub(crate) fn new(stream: &'a [u8]) -> Self {
        Self { rest: stream }
    }
}

impl Iterator for Chain<'_> {
    /// `None` for a stream of another codec, or without an identification header.
    type Item = Option<Link>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut rest = core::mem::take(&mut self.rest);
        if !rest.starts_with(b"OggS") {
            return None;
        }
        let Some((channels, rate)) = page(rest).and_then(|(_, _, first, _)| identification(first))
        else {
            return Some(None);
        };
        let frames = loop {
            let Some((flags, position, _, next)) = page(rest) else {
                break None;
            };
            rest = next;
            if flags & END_OF_STREAM != 0 {
                self.rest = next;
                break u64::try_from(position).ok();
            }
        };
        Some(Some(Link {
            channels,
            rate,
            frames,
        }))
    }
}

/// The number of samples the chain at the start of `stream` decodes to. `None` when that cannot
/// be known from the framing of each of its streams.
pub(crate) fn vorbis_frames(stream: &[u8]) -> Option<u64> {
    let mut chain = Chain::new(stream).peekable();
    chain.peek()?;
    chain.try_fold(0, |sum: u64, link| sum.checked_add(link?.frames?))
}
