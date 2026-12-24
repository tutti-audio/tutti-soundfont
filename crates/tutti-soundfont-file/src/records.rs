//! The fixed-size records of the nine `pdta` chunks (§4.4, §7), decoded and not yet checked.

use crate::error::{ChunkId, ParseError};
use crate::riff;
use alloc::vec::Vec;

pub(crate) const PHDR: ChunkId = ChunkId(*b"phdr");
pub(crate) const PBAG: ChunkId = ChunkId(*b"pbag");
pub(crate) const PMOD: ChunkId = ChunkId(*b"pmod");
pub(crate) const PGEN: ChunkId = ChunkId(*b"pgen");
pub(crate) const INST: ChunkId = ChunkId(*b"inst");
pub(crate) const IBAG: ChunkId = ChunkId(*b"ibag");
pub(crate) const IMOD: ChunkId = ChunkId(*b"imod");
pub(crate) const IGEN: ChunkId = ChunkId(*b"igen");
pub(crate) const SHDR: ChunkId = ChunkId(*b"shdr");

/// The fields of one record, read in order.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    /// The next `N` bytes. A record type reads no more than its size, so none are missing.
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0; N];
        if let Some((head, rest)) = self.0.split_first_chunk::<N>() {
            out = *head;
            self.0 = rest;
        }
        out
    }

    fn byte(&mut self) -> u8 {
        self.take::<1>()[0]
    }

    fn word(&mut self) -> u16 {
        u16::from_le_bytes(self.take())
    }

    fn short(&mut self) -> i16 {
        i16::from_le_bytes(self.take())
    }

    fn dword(&mut self) -> u32 {
        u32::from_le_bytes(self.take())
    }
}

/// `sfPresetHeader` (§7.2).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PresetRecord {
    pub(crate) name: [u8; 20],
    pub(crate) number: u16,
    pub(crate) bank: u16,
    pub(crate) bag: u16,
    pub(crate) library: u32,
    pub(crate) genre: u32,
    pub(crate) morphology: u32,
}

/// `sfPresetBag`, `sfInstBag` (§7.3, §7.7).
#[derive(Debug, Clone, Copy)]
pub(crate) struct BagRecord {
    pub(crate) generator: u16,
    pub(crate) modulator: u16,
}

/// `sfGenList`, `sfInstGenList` (§7.5, §7.9).
#[derive(Debug, Clone, Copy)]
pub(crate) struct GeneratorRecord {
    pub(crate) operator: u16,
    pub(crate) amount: [u8; 2],
}

/// `sfModList`, `sfInstModList` (§7.4, §7.8).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ModulatorRecord {
    pub(crate) source: u16,
    pub(crate) destination: u16,
    pub(crate) amount: i16,
    pub(crate) amount_source: u16,
    pub(crate) transform: u16,
}

/// `sfInst` (§7.6).
#[derive(Debug, Clone, Copy)]
pub(crate) struct InstrumentRecord {
    pub(crate) name: [u8; 20],
    pub(crate) bag: u16,
}

/// `sfSample` (§7.10).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SampleRecord {
    pub(crate) name: [u8; 20],
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) loop_start: u32,
    pub(crate) loop_end: u32,
    pub(crate) rate: u32,
    pub(crate) original_key: u8,
    pub(crate) correction: i8,
    pub(crate) link: u16,
    pub(crate) kind: u16,
}

/// The nine chunks as records.
#[derive(Debug)]
pub(crate) struct Hydra {
    pub(crate) phdr: Vec<PresetRecord>,
    pub(crate) pbag: Vec<BagRecord>,
    pub(crate) pmod: Vec<ModulatorRecord>,
    pub(crate) pgen: Vec<GeneratorRecord>,
    pub(crate) inst: Vec<InstrumentRecord>,
    pub(crate) ibag: Vec<BagRecord>,
    pub(crate) imod: Vec<ModulatorRecord>,
    pub(crate) igen: Vec<GeneratorRecord>,
    pub(crate) shdr: Vec<SampleRecord>,
}

/// The records of `N` bytes that fill `data`, at least `least` of them.
fn records<const N: usize, T>(
    data: &[u8],
    chunk: ChunkId,
    least: usize,
    read: impl Fn(Fields<'_>) -> T,
) -> Result<Vec<T>, ParseError> {
    let (records, rest) = data.as_chunks::<N>();
    if !rest.is_empty() {
        return Err(ParseError::RecordSize {
            chunk,
            size: data.len(),
        });
    }
    if records.len() < least {
        return Err(ParseError::TooFewRecords {
            chunk,
            records: records.len(),
        });
    }
    Ok(records.iter().map(|record| read(Fields(record))).collect())
}

fn bag(mut f: Fields<'_>) -> BagRecord {
    BagRecord {
        generator: f.word(),
        modulator: f.word(),
    }
}

fn generator(mut f: Fields<'_>) -> GeneratorRecord {
    GeneratorRecord {
        operator: f.word(),
        amount: f.take(),
    }
}

fn modulator(mut f: Fields<'_>) -> ModulatorRecord {
    ModulatorRecord {
        source: f.word(),
        destination: f.word(),
        amount: f.short(),
        amount_source: f.word(),
        transform: f.word(),
    }
}

/// Reads the `pdta` list: its nine chunks, each required and in order (§3.2, §4.2).
pub(crate) fn read(list: &[u8]) -> Result<Hydra, ParseError> {
    let pdta = ChunkId(*b"pdta");
    let ids = [PHDR, PBAG, PMOD, PGEN, INST, IBAG, IMOD, IGEN, SHDR];
    let found = riff::ordered(&riff::chunks(list, pdta)?, ids, pdta)?;
    let mut data = [&[][..]; 9];
    for ((slot, found), id) in data.iter_mut().zip(found).zip(ids) {
        *slot = riff::required(found, id)?;
    }
    let [phdr, pbag, pmod, pgen, inst, ibag, imod, igen, shdr] = data;
    Ok(Hydra {
        phdr: records::<38, _>(phdr, PHDR, 2, |mut f| PresetRecord {
            name: f.take(),
            number: f.word(),
            bank: f.word(),
            bag: f.word(),
            library: f.dword(),
            genre: f.dword(),
            morphology: f.dword(),
        })?,
        pbag: records::<4, _>(pbag, PBAG, 0, bag)?,
        pmod: records::<10, _>(pmod, PMOD, 0, modulator)?,
        pgen: records::<4, _>(pgen, PGEN, 0, generator)?,
        inst: records::<22, _>(inst, INST, 2, |mut f| InstrumentRecord {
            name: f.take(),
            bag: f.word(),
        })?,
        ibag: records::<4, _>(ibag, IBAG, 0, bag)?,
        imod: records::<10, _>(imod, IMOD, 0, modulator)?,
        igen: records::<4, _>(igen, IGEN, 0, generator)?,
        shdr: records::<46, _>(shdr, SHDR, 1, |mut f| SampleRecord {
            name: f.take(),
            start: f.dword(),
            end: f.dword(),
            loop_start: f.dword(),
            loop_end: f.dword(),
            rate: f.dword(),
            original_key: f.byte(),
            correction: i8::from_le_bytes([f.byte()]),
            link: f.word(),
            kind: f.word(),
        })?,
    })
}
