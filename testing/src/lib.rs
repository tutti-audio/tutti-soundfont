//! SoundFont 2 files built in memory, from the specification's record layouts (§4.4).
//!
//! A [`Bank`] states the records; [`Bank::riff`] lays them out as a tree of chunks, with the
//! terminal records and the indices computed, which a test can then damage; [`Chunk::bytes`]
//! writes the file.

/// An Ogg page as the parser reads one. Its checksum and sequence number are left zero.
///
/// # Panics
///
/// If `body` is longer than a page's 255 segments hold.
pub fn page(flags: u8, position: i64, body: &[u8]) -> Vec<u8> {
    let mut table = vec![255; body.len() / 255];
    table.push(u8::try_from(body.len() % 255).expect("below 255"));
    let mut out = b"OggS".to_vec();
    out.extend([0, flags]);
    out.extend(position.to_le_bytes());
    out.extend([0; 12]);
    out.push(u8::try_from(table.len()).expect("a page's segments"));
    out.extend(table);
    out.extend(body);
    // The checksum, of the page with zeros in its place.
    let checksum = out.iter().fold(0_u32, |crc, &byte| {
        (0..8).fold(crc ^ (u32::from(byte) << 24), |crc, _| {
            (crc << 1) ^ (0x04C1_1DB7 * (crc >> 31))
        })
    });
    out[22..26].copy_from_slice(&checksum.to_le_bytes());
    out
}

/// The shape of an Ogg Vorbis stream of `frames` samples: a first page that opens with the
/// Vorbis identification signature, the version and one channel, a page of more than one segment, and an end-of-stream page
/// whose granule position is `frames`. Nothing of it can be decoded.
pub fn stream(frames: i64) -> Vec<u8> {
    [
        page(2, 0, b"\x01vorbis\0\0\0\0\x01\0"),
        page(0, 0, &[0; 300]),
        page(4, frames, &[0; 7]),
    ]
    .concat()
}

/// The number of samples the stream of [`Bank::compressed`] states.
pub const FRAMES: u32 = 200;

/// `sfGenOper` values a test names (§8.1.3).
pub mod generator {
    /// `instrument`.
    pub const INSTRUMENT: u16 = 41;
    /// `keyRange`.
    pub const KEY_RANGE: u16 = 43;
    /// `velRange`.
    pub const VELOCITY_RANGE: u16 = 44;
    /// `sampleID`.
    pub const SAMPLE_ID: u16 = 53;
}

/// A generator record.
#[derive(Debug, Clone, Copy)]
pub struct Generator {
    /// The operator.
    pub operator: u16,
    /// The two bytes of the amount, in file order.
    pub amount: [u8; 2],
}

/// A generator with a signed amount.
pub fn amount(operator: u16, amount: i16) -> Generator {
    Generator {
        operator,
        amount: amount.to_le_bytes(),
    }
}

/// A `keyRange` generator, the low key first.
pub fn keys(low: u8, high: u8) -> Generator {
    Generator {
        operator: generator::KEY_RANGE,
        amount: [low, high],
    }
}

/// A `velRange` generator, the low velocity first.
pub fn velocities(low: u8, high: u8) -> Generator {
    Generator {
        operator: generator::VELOCITY_RANGE,
        amount: [low, high],
    }
}

/// An `instrument` generator.
pub fn instrument(index: i16) -> Generator {
    amount(generator::INSTRUMENT, index)
}

/// A `sampleID` generator.
pub fn sample(index: i16) -> Generator {
    amount(generator::SAMPLE_ID, index)
}

/// A modulator record, its enumerators as words.
#[derive(Debug, Clone, Copy)]
pub struct Modulator {
    /// `sfModSrcOper`.
    pub source: u16,
    /// `sfModDestOper`.
    pub destination: u16,
    /// `modAmount`.
    pub amount: i16,
    /// `sfModAmtSrcOper`.
    pub amount_source: u16,
    /// `sfModTransOper`.
    pub transform: u16,
}

/// A linear modulator with no amount source.
pub fn modulator(source: u16, destination: u16, amount: i16) -> Modulator {
    Modulator {
        source,
        destination,
        amount,
        amount_source: 0,
        transform: 0,
    }
}

/// A bag with its generators and modulators.
#[derive(Debug, Clone, Default)]
pub struct Zone {
    /// The generators, in file order.
    pub generators: Vec<Generator>,
    /// The modulators, in file order.
    pub modulators: Vec<Modulator>,
}

/// A zone with these generators and no modulator.
pub fn zone(generators: impl IntoIterator<Item = Generator>) -> Zone {
    Zone {
        generators: generators.into_iter().collect(),
        modulators: Vec::new(),
    }
}

/// A preset header and its zones.
#[derive(Debug, Clone, Default)]
pub struct Preset {
    /// `achPresetName`, padded with zeros.
    pub name: &'static str,
    /// `wPreset`.
    pub number: u16,
    /// `wBank`.
    pub bank: u16,
    /// `dwLibrary`, `dwGenre` and `dwMorphology`.
    pub reserved: [u32; 3],
    /// The zones.
    pub zones: Vec<Zone>,
}

/// An instrument and its zones.
#[derive(Debug, Clone, Default)]
pub struct Instrument {
    /// `achInstName`, padded with zeros.
    pub name: &'static str,
    /// The zones.
    pub zones: Vec<Zone>,
}

/// A sample header.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    /// `achSampleName`, padded with zeros.
    pub name: &'static str,
    /// `dwStart`, `dwEnd`, `dwStartloop` and `dwEndloop`.
    pub points: [u32; 4],
    /// `dwSampleRate`.
    pub rate: u32,
    /// `byOriginalKey`.
    pub original_key: u8,
    /// `chCorrection`.
    pub correction: i8,
    /// `wSampleLink`.
    pub link: u16,
    /// `sfSampleType`.
    pub kind: u16,
}

impl Default for Sample {
    /// A mono sample over the 48 points of the default bank.
    fn default() -> Self {
        Self {
            name: "sample",
            points: [0, 48, 8, 40],
            rate: 44_100,
            original_key: 60,
            correction: 0,
            link: 0,
            kind: 1,
        }
    }
}

/// What a file is built from.
#[derive(Debug, Clone)]
pub struct Bank {
    /// The INFO sub-chunks, in order.
    pub info: Vec<([u8; 4], Vec<u8>)>,
    /// `smpl`.
    pub smpl: Option<Vec<u8>>,
    /// `sm24`.
    pub sm24: Option<Vec<u8>>,
    /// The presets, without the terminal one.
    pub presets: Vec<Preset>,
    /// The instruments, without the terminal one.
    pub instruments: Vec<Instrument>,
    /// The sample headers, without the terminal one.
    pub samples: Vec<Sample>,
}

impl Default for Bank {
    /// A sound 2.04 bank: one preset of one zone, on one instrument of one zone, on one sample
    /// of 48 points and the 46 zeros after it.
    fn default() -> Self {
        let points = (1..=48_i16).chain([0; 46]);
        Self {
            info: vec![
                (*b"ifil", version(2, 4)),
                (*b"isng", b"EMU8000\0".to_vec()),
                (*b"INAM", b"test\0\0".to_vec()),
            ],
            smpl: Some(points.flat_map(i16::to_le_bytes).collect()),
            sm24: None,
            presets: vec![Preset {
                name: "preset",
                zones: vec![zone([instrument(0)])],
                ..Preset::default()
            }],
            instruments: vec![Instrument {
                name: "instrument",
                zones: vec![zone([sample(0)])],
            }],
            samples: vec![Sample::default()],
        }
    }
}

impl Bank {
    /// A sound version 3.1 bank: the default one with its sample compressed, a [`stream`] of
    /// [`FRAMES`] samples as the whole of `smpl`.
    pub fn compressed() -> Self {
        let tone = stream(i64::from(FRAMES));
        let mut bank = Self {
            samples: vec![Sample::compressed(0, tone.len())],
            smpl: Some(tone),
            ..Self::default()
        };
        bank.info[0].1 = version(3, 1);
        bank
    }
}

impl Sample {
    /// A mono compressed sample in the `length` bytes at `first`, looped over samples 8 to 40.
    ///
    /// # Panics
    ///
    /// If the bytes do not fit 32-bit offsets.
    pub fn compressed(first: usize, length: usize) -> Self {
        let byte = |at: usize| u32::try_from(at).expect("an offset in 32 bits");
        Self {
            points: [byte(first), byte(first + length), 8, 40],
            kind: 0x11,
            ..Self::default()
        }
    }
}

/// The four bytes of an `sfVersionTag`.
pub fn version(major: u16, minor: u16) -> Vec<u8> {
    [major.to_le_bytes(), minor.to_le_bytes()].concat()
}

/// The 20 bytes of a name.
fn name(name: &str) -> [u8; 20] {
    let mut out = [0; 20];
    for (out, byte) in out.iter_mut().zip(name.bytes()) {
        *out = byte;
    }
    out
}

fn short(value: usize) -> [u8; 2] {
    u16::try_from(value)
        .expect("an index in 16 bits")
        .to_le_bytes()
}

/// The bag, modulator and generator chunks of one level, terminal records included, and each
/// object's first bag followed by the terminal one's.
fn level<'a>(objects: impl Iterator<Item = &'a [Zone]>) -> (Vec<usize>, [Vec<u8>; 3]) {
    let (mut first, mut bags, mut mods, mut gens) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut bag, mut modulators, mut generators) = (0, 0, 0);
    for zones in objects {
        first.push(bag);
        for zone in zones {
            bags.extend([short(generators), short(modulators)].concat());
            bag += 1;
            for g in &zone.generators {
                gens.extend(g.operator.to_le_bytes());
                gens.extend(g.amount);
                generators += 1;
            }
            for m in &zone.modulators {
                mods.extend(m.source.to_le_bytes());
                mods.extend(m.destination.to_le_bytes());
                mods.extend(m.amount.to_le_bytes());
                mods.extend(m.amount_source.to_le_bytes());
                mods.extend(m.transform.to_le_bytes());
                modulators += 1;
            }
        }
    }
    first.push(bag);
    bags.extend([short(generators), short(modulators)].concat());
    mods.extend([0; 10]);
    gens.extend([0; 4]);
    (first, [bags, mods, gens])
}

impl Bank {
    /// The file as a tree of chunks.
    ///
    /// # Panics
    ///
    /// If the records do not fit their 16-bit indices or 32-bit sizes.
    pub fn riff(&self) -> Chunk {
        let info = self
            .info
            .iter()
            .map(|(id, data)| Chunk::data(*id, data.clone()));
        let sdta = [(*b"smpl", &self.smpl), (*b"sm24", &self.sm24)]
            .into_iter()
            .filter_map(|(id, data)| Some(Chunk::data(id, data.clone()?)));

        let (first, [pbag, pmod, pgen]) = level(self.presets.iter().map(|p| &p.zones[..]));
        let mut phdr = Vec::new();
        let terminal = Preset {
            name: "EOP",
            ..Preset::default()
        };
        for (preset, bag) in self.presets.iter().chain([&terminal]).zip(first) {
            phdr.extend(name(preset.name));
            phdr.extend(preset.number.to_le_bytes());
            phdr.extend(preset.bank.to_le_bytes());
            phdr.extend(short(bag));
            phdr.extend(preset.reserved.into_iter().flat_map(u32::to_le_bytes));
        }

        let (first, [ibag, imod, igen]) = level(self.instruments.iter().map(|i| &i.zones[..]));
        let mut inst = Vec::new();
        let names = self.instruments.iter().map(|i| i.name).chain(["EOI"]);
        for (instrument, bag) in names.zip(first) {
            inst.extend(name(instrument));
            inst.extend(short(bag));
        }

        let mut shdr = Vec::new();
        let terminal = Sample {
            name: "EOS",
            points: [0; 4],
            rate: 0,
            original_key: 0,
            correction: 0,
            link: 0,
            kind: 0,
        };
        for sample in self.samples.iter().chain([&terminal]) {
            shdr.extend(name(sample.name));
            shdr.extend(sample.points.into_iter().flat_map(u32::to_le_bytes));
            shdr.extend(sample.rate.to_le_bytes());
            shdr.push(sample.original_key);
            shdr.extend(sample.correction.to_le_bytes());
            shdr.extend(sample.link.to_le_bytes());
            shdr.extend(sample.kind.to_le_bytes());
        }

        let pdta = [
            (*b"phdr", phdr),
            (*b"pbag", pbag),
            (*b"pmod", pmod),
            (*b"pgen", pgen),
            (*b"inst", inst),
            (*b"ibag", ibag),
            (*b"imod", imod),
            (*b"igen", igen),
            (*b"shdr", shdr),
        ]
        .map(|(id, data)| Chunk::data(id, data));

        Chunk::list(
            *b"RIFF",
            *b"sfbk",
            vec![
                Chunk::list(*b"LIST", *b"INFO", info.collect()),
                Chunk::list(*b"LIST", *b"sdta", sdta.collect()),
                Chunk::list(*b"LIST", *b"pdta", pdta.to_vec()),
            ],
        )
    }

    /// The file.
    ///
    /// # Panics
    ///
    /// If the records do not fit their 16-bit indices or 32-bit sizes.
    pub fn bytes(&self) -> Vec<u8> {
        self.riff().bytes()
    }
}

/// A RIFF chunk.
#[derive(Debug, Clone)]
pub struct Chunk {
    /// The chunk's id.
    pub id: [u8; 4],
    /// Its form type, when it is `RIFF` or `LIST`.
    pub form: Option<[u8; 4]>,
    /// Its data, when it has no form.
    pub data: Vec<u8>,
    /// Its sub-chunks, when it has a form.
    pub chunks: Vec<Chunk>,
    /// Whether an odd size is followed by the pad byte, as RIFF has it.
    pub pad: bool,
}

impl Chunk {
    /// A chunk of data.
    pub fn data(id: [u8; 4], data: Vec<u8>) -> Self {
        Self {
            id,
            form: None,
            data,
            chunks: Vec::new(),
            pad: true,
        }
    }

    /// A chunk of chunks.
    pub fn list(id: [u8; 4], form: [u8; 4], chunks: Vec<Chunk>) -> Self {
        Self {
            id,
            form: Some(form),
            data: Vec::new(),
            chunks,
            pad: true,
        }
    }

    /// The list of this file with the form `form`.
    ///
    /// # Panics
    ///
    /// If there is none.
    pub fn list_mut(&mut self, form: &[u8; 4]) -> &mut Chunk {
        self.chunks
            .iter_mut()
            .find(|c| c.form == Some(*form))
            .expect("the file has the list")
    }

    /// The data of the sub-chunk `id` of one of this file's lists.
    ///
    /// # Panics
    ///
    /// If there is none.
    pub fn data_mut(&mut self, id: &[u8; 4]) -> &mut Vec<u8> {
        &mut self
            .chunks
            .iter_mut()
            .flat_map(|list| &mut list.chunks)
            .find(|c| c.id == *id)
            .expect("the file has the sub-chunk")
            .data
    }

    /// The chunk as it is written: id, size, form or data, and a pad byte after an odd size
    /// unless [`pad`](Self::pad) is false.
    ///
    /// # Panics
    ///
    /// If the records do not fit their 16-bit indices or 32-bit sizes.
    pub fn bytes(&self) -> Vec<u8> {
        let mut body = Vec::new();
        if let Some(form) = self.form {
            body.extend(form);
            body.extend(self.chunks.iter().flat_map(Chunk::bytes));
        } else {
            body.extend(&self.data);
        }
        let size = u32::try_from(body.len()).expect("a size in 32 bits");
        let mut out = [self.id, size.to_le_bytes()].concat();
        out.extend(&body);
        if self.pad && body.len() % 2 == 1 {
            out.push(0);
        }
        out
    }
}
