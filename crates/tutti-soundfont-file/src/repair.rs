//! The changes to a sample's data a caller asks for: [`Bank::repair`], which adds to a sample the
//! points the minimum lengths of §7.10 ask for, and [`Bank::match_loop_points`].

use crate::content::{
    Content, LEAST_LOOP, LEAST_MARGIN, LEAST_POINTS, MATCHED, Pcm, Points, SampleFault, check_loop,
};
use crate::generator::{SampleGenerators, SampleMode};
use crate::owned::{Bank, Played};
use crate::zone::{InstrumentIndex, SampleIndex};
use alloc::vec::Vec;
use core::ops::Range;
use tutti_buffers::I24;

/// The points of one coarse address offset (§8.1.2).
const COARSE: i64 = 32_768;

/// Why [`Bank::repair`] or [`Bank::match_loop_points`] cannot change a sample.
///
/// Nothing is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RepairError {
    /// No sample has this index.
    #[error("there is no sample {index}")]
    NoSuchSample {
        /// The position.
        index: usize,
    },
    /// The points of a ROM sample are not in the bank.
    #[error("the points of a ROM sample are not here to add to")]
    Rom,
    /// The points of a compressed sample are not decoded: decode them, make a
    /// [`Pcm`] of the result and repair that.
    #[error("a compressed sample's points are not decoded")]
    Compressed,
    /// A zone loops the sample over a range that is empty or not within the sample, which no
    /// points can be copied from.
    #[error("zone {zone} of instrument {} plays a loop with no points to copy: {fault}", instrument.get())]
    NoLoop {
        /// The instrument.
        instrument: InstrumentIndex,
        /// The zone among those that are not global.
        zone: usize,
        /// What is wrong with the loop.
        fault: SampleFault,
    },
    /// Two zones loop the sample over different points, and one set of points added for one
    /// would change what the other plays. Give each its own copy of the sample.
    #[error("zone {zone} of instrument {} loops other points of the sample", instrument.get())]
    LoopsDiffer {
        /// The instrument of the second of the two.
        instrument: InstrumentIndex,
        /// The zone among those that are not global.
        zone: usize,
    },
    /// A zone plays the sample without looping it, and would play the points added after the
    /// loop. Give it its own copy of the sample.
    #[error("zone {zone} of instrument {} plays the sample without its loop", instrument.get())]
    AlsoUnlooped {
        /// The instrument.
        instrument: InstrumentIndex,
        /// The zone among those that are not global.
        zone: usize,
    },
    /// The sample or the loop its header states is under a minimum length of §7.10, so it has
    /// no points around its loop to match: [`repair`](crate::Bank::repair) it first.
    #[error("the loop cannot be matched as it is: {fault}")]
    BelowMinimum {
        /// What is wrong.
        fault: SampleFault,
    },
    /// The sample with the points added would be longer than a file can hold.
    #[error("the repaired sample would be longer than a file can hold")]
    TooLong,
}

/// `points` up to the loop's end, then `added` points that go on as the loop does, then, with
/// `keep_tail`, the points that followed the loop.
fn extended<T: Copy>(points: &[T], range: &Range<usize>, added: usize, keep_tail: bool) -> Vec<T> {
    let period = &points[range.clone()];
    let mut out = points[..range.end].to_vec();
    out.extend(period.iter().copied().cycle().take(added));
    if keep_tail {
        out.extend_from_slice(&points[range.end..]);
    }
    out
}

/// The loop a repaired sample states, and the points added for it.
struct Extension {
    range: Range<i64>,
    added: i64,
}

/// The extension of a sample of `length` points that loops `range`, which lies in it.
///
/// The new loop starts far enough in for the guard before it, and for the four points before it
/// to be copies of the loop's own, and is as many whole periods long as make 32 points. Points
/// that go on as the loop does follow the old loop's end, so what a loop plays is, point for
/// point, what it played before, and the four on each side of the new ends match (§6.3).
fn extension(length: i64, range: &Range<i64>, keep_tail: bool) -> Extension {
    let period = range.end - range.start;
    let start = LEAST_MARGIN.max(range.start + MATCHED as i64);
    let end = start + period * (LEAST_LOOP + period - 1).div_euclid(period);
    let added = if keep_tail {
        // Whole periods, so that the tail follows the point it followed.
        let matched = end + MATCHED as i64 + 1 - range.end;
        let guard = end + LEAST_MARGIN - length;
        period * (matched.max(guard) + period - 1).div_euclid(period)
    } else {
        end + LEAST_MARGIN - range.end
    };
    Extension {
        range: start..end,
        added,
    }
}

/// An address offset as its fine and coarse amounts (§8.1.2).
fn split(offset: i64) -> Option<(i16, i16)> {
    let coarse = (offset + COARSE / 2).div_euclid(COARSE);
    let fine = i16::try_from(offset - COARSE * coarse).ok()?;
    Some((fine, i16::try_from(coarse).ok()?))
}

/// The offset a zone's amount and its global zone's give, the zone's standing in place (§9.4).
fn offset(
    zone: &SampleGenerators,
    global: &SampleGenerators,
    field: fn(&SampleGenerators) -> Option<i16>,
) -> i64 {
    i64::from(field(zone).or_else(|| field(global)).unwrap_or(0))
}

/// Takes the offset away from a zone: its own amounts are removed, or are 0 where its global
/// zone states one.
fn clear(zone: &mut Option<i16>, global: Option<i16>) {
    *zone = global.map(|_| 0);
}

impl Bank {
    /// Adds points to the sample at `index` so that the bank can be written.
    ///
    /// Use it when [`to_vec`](Self::to_vec) refuses a sample. It returns `false` if nothing needed
    /// doing. **It changes the sample's data**, so it is never applied on its own.
    ///
    /// # What is added
    ///
    /// - A loop that zones play, but that is under the minimum lengths of §7.10, gets points after
    ///   it that go on as the loop does, and a new loop further on. The loop offsets of those zones
    ///   are cleared. What a loop plays is, point for point, what it played before.
    /// - Where a zone loops until release, whole periods of the loop are added, and the points that
    ///   followed it still do. Where every zone loops continuously, what followed the loop is never
    ///   played, and is dropped with the zones' end offsets.
    /// - A sample under 48 points that no zone loops gets zeros up to 48. Its zones' end offsets
    ///   move by as many, so each ends where it did.
    ///
    /// # Errors
    ///
    /// Returns a [`RepairError`] for a ROM or compressed sample, for zones that no one set of added
    /// points suits, and for a loop with no points to copy.
    ///
    /// # Examples
    ///
    /// A zone moves the loop to start 4 points in, too near the edge to be written:
    ///
    /// ```
    /// # use tutti_soundfont_file::{Bank, InfoText, parse};
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// // A bank of one preset, one instrument and one sample of 48 points.
    /// # let (mut bank, _) = Bank::from_sf2(&parse(&bytes)?, InfoText::new("test")?);
    /// # use tutti_soundfont_file::{SampleGenerators, SampleMode};
    /// let (index, instrument) = bank.instruments().next().unwrap();
    /// let mut instrument = instrument.clone();
    /// instrument.zones[0].sample_generators = SampleGenerators {
    ///     mode: Some(SampleMode::Continuous),
    ///     loop_start: Some(-4), // the sample's own loop is 8..40
    ///     ..Default::default()
    /// };
    /// bank.set_instrument(index, instrument)?;
    /// assert!(bank.to_vec().is_err());
    ///
    /// let (sample, _) = bank.samples().next().unwrap();
    /// assert!(bank.repair(sample)?);
    /// assert!(bank.to_vec().is_ok());
    /// assert!(!bank.repair(sample)?); // nothing left to do
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn repair(&mut self, index: SampleIndex) -> Result<bool, RepairError> {
        let missing = RepairError::NoSuchSample { index: index.get() };
        let sample = self.sample(index).ok_or(missing)?;
        let (length, ..) = sample.length_and_loop();
        let looped: Vec<Played<'_>> = self
            .played()
            .filter(|played| played.entry.sample == index)
            .collect();
        let refused = sample.fault() == Some(SampleFault::Short)
            || looped.iter().any(|played| {
                let (start, end) = played.range;
                sample.fault().is_some() || check_loop(length, start, end).is_err()
            });
        if !refused {
            return Ok(false);
        }
        let pcm = match &sample.content {
            Content::Pcm(pcm) => pcm,
            Content::Stream(_) => return Err(RepairError::Compressed),
            Content::Rom(_) => return Err(RepairError::Rom),
        };

        let Some(first) = looped.first() else {
            let added = LEAST_POINTS - length;
            let pad = |points: Points| match points {
                Points::Short(mut points) => {
                    points.resize(LEAST_POINTS as usize, 0);
                    Points::Short(points)
                }
                Points::Wide(mut points) => {
                    points.resize(LEAST_POINTS as usize, I24::ZERO);
                    Points::Wide(points)
                }
            };
            let margin = LEAST_MARGIN;
            let repaired = repaired(pad(pcm.points()), margin..LEAST_POINTS - margin)?;
            self.end_offsets_moved(index, -added);
            self.put(index, repaired);
            return Ok(true);
        };

        let (start, end) = first.range;
        if start < 0 || end <= start || end > length {
            let fault = check_loop(length, start, end)
                .err()
                .unwrap_or(SampleFault::LoopLength);
            return Err(RepairError::NoLoop {
                instrument: first.instrument,
                zone: first.zone,
                fault,
            });
        }
        if let Some(other) = looped.iter().find(|played| played.range != first.range) {
            return Err(RepairError::LoopsDiffer {
                instrument: other.instrument,
                zone: other.zone,
            });
        }
        let places: Vec<_> = looped.iter().map(|p| (p.instrument, p.zone)).collect();
        for (instrument, entry) in self.instruments() {
            let mut zones = entry.zones.iter().enumerate();
            if let Some((zone, _)) = zones.find(|&(zone, entry)| {
                entry.sample == index && !places.contains(&(instrument, zone))
            }) {
                return Err(RepairError::AlsoUnlooped { instrument, zone });
            }
        }
        let keep_tail = looped
            .iter()
            .any(|p| p.entry.sample_generators.mode == Some(SampleMode::UntilRelease));

        let extension = extension(length, &(start..end), keep_tail);
        let old = start as usize..end as usize;
        let added = usize::try_from(extension.added).map_err(|_| RepairError::TooLong)?;
        let points = match pcm.points() {
            Points::Short(points) => Points::Short(extended(&points, &old, added, keep_tail)),
            Points::Wide(points) => Points::Wide(extended(&points, &old, added, keep_tail)),
        };
        let repaired = repaired(points, extension.range)?;
        for (instrument, zone) in places {
            self.loop_offsets_cleared(instrument, zone, !keep_tail);
        }
        self.put(index, repaired);
        Ok(true)
    }

    /// Makes the points around the two ends of a sample's loop identical (§6.3, §7.10).
    ///
    /// A loop sounds smooth when they are. It returns `false` if they already were. **It changes
    /// the sample's data**, so it is never applied on its own: reading keeps the points as they
    /// are.
    ///
    /// The four points on each side of the loop's end, and the point at it, become copies of those
    /// at its start, as [`Pcm::looped`](crate::Pcm::looped) makes them. The loop is the header's. A
    /// zone that plays the changed points plays them changed, whether or not it loops.
    ///
    /// # Errors
    ///
    /// Returns [`RepairError::NoSuchSample`], [`RepairError::Rom`], [`RepairError::Compressed`], or
    /// [`RepairError::BelowMinimum`] for a sample or loop under the minimum lengths.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_soundfont_file::{Bank, InfoText, parse};
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// // A bank of one preset, one instrument and one sample of 48 points.
    /// # let (mut bank, _) = Bank::from_sf2(&parse(&bytes)?, InfoText::new("test")?);
    /// let (sample, _) = bank.samples().next().unwrap();
    /// assert!(bank.match_loop_points(sample)?); // the sample is a ramp: its ends differ
    /// assert!(!bank.match_loop_points(sample)?);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn match_loop_points(&mut self, index: SampleIndex) -> Result<bool, RepairError> {
        let missing = RepairError::NoSuchSample { index: index.get() };
        let sample = self.sample(index).ok_or(missing)?;
        let pcm = match &sample.content {
            Content::Pcm(pcm) => pcm,
            Content::Stream(_) => return Err(RepairError::Compressed),
            Content::Rom(_) => return Err(RepairError::Rom),
        };
        if let Some(fault) = sample.fault() {
            return Err(RepairError::BelowMinimum { fault });
        }
        if pcm.is_matched() {
            return Ok(false);
        }
        let mut matched = pcm.clone();
        matched.force();
        self.put(index, matched);
        Ok(true)
    }

    /// Puts `pcm` in place of the points of the sample at `index`.
    fn put(&mut self, index: SampleIndex, pcm: Pcm) {
        if let Some(slot) = self.samples.get_mut(index.get()).and_then(Option::as_mut) {
            slot.sample.content = Content::Pcm(pcm);
        }
    }

    /// Clears the loop offsets of a zone, and with `ends` its end offsets too.
    fn loop_offsets_cleared(&mut self, instrument: InstrumentIndex, zone: usize, ends: bool) {
        let slot = self.instruments.get_mut(instrument.get());
        let Some(instrument) = slot.and_then(Option::as_mut) else {
            return;
        };
        let global = instrument.global.as_ref();
        let global = global.map(|g| g.sample_generators).unwrap_or_default();
        let Some(zone) = instrument.zones.get_mut(zone) else {
            return;
        };
        let own = &mut zone.sample_generators;
        clear(&mut own.loop_start, global.loop_start);
        clear(&mut own.loop_end, global.loop_end);
        clear(&mut own.loop_start_coarse, global.loop_start_coarse);
        clear(&mut own.loop_end_coarse, global.loop_end_coarse);
        if ends {
            clear(&mut own.end, global.end);
            clear(&mut own.end_coarse, global.end_coarse);
        }
    }

    /// Moves by `by` points each end offset that the zones of the sample at `index` state. A
    /// zone with none ends at the sample's end, past which there are zeros either way.
    fn end_offsets_moved(&mut self, index: SampleIndex, by: i64) {
        for instrument in self.instruments.iter_mut().flatten() {
            let global = instrument.global.as_ref();
            let global = global.map(|g| g.sample_generators).unwrap_or_default();
            for zone in instrument.zones.iter_mut().filter(|z| z.sample == index) {
                let own = &mut zone.sample_generators;
                let stated = offset(own, &global, |g| g.end)
                    + COARSE * offset(own, &global, |g| g.end_coarse);
                if stated == 0 {
                    continue;
                }
                // An offset the two amounts cannot state is past any sample's start.
                if let Some((fine, coarse)) = split(stated + by) {
                    own.end = Some(fine);
                    own.end_coarse = Some(coarse);
                }
            }
        }
    }
}

/// The sample of `points` with the loop `range`, which lies in it.
fn repaired(points: Points, range: Range<i64>) -> Result<Pcm, RepairError> {
    let length = u32::try_from(points.len()).map_err(|_| RepairError::TooLong)?;
    Ok(Pcm::view(points.into(), 0, length, range))
}
