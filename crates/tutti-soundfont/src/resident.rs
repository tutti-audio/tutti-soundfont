//! Which points of a streamed sample stay in memory: every point a voice can need before its
//! first page arrives, over every layer that plays the sample.

use crate::bank::Region;
use crate::layer::Layer;
use crate::modulator;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::ops::Range;
use tutti_audio_paging::{AnyPage, Lead};
use tutti_buffers::{ChannelCount, SampleFormat};
use tutti_dsp_sample::LoopMode;
use tutti_midi_receiver::ChannelSettings;
use tutti_soundfont_file::ValueGenerator as G;
use tutti_units::Semitones;
use tutti_units::{Real, Samples};

/// The points a cubic interpolation reads either side of where it is.
const REACH: usize = 2;

/// The most the pitch of a note is taken to be raised: two octaves, and what a pitch bend range
/// wider than the usual one adds.
const MAX_PITCH: f64 = 4.0;

/// The pitch bend range a bank is loaded for unless its loader is told another, in cents.
fn usual_bend() -> f64 {
    100.0 * ChannelSettings::DEFAULT.pitch_bend_sensitivity().get()
}

/// What of one sample stays in memory.
pub(crate) struct Planned {
    /// Where the sample is in the bank's points.
    pub(crate) view: Range<usize>,
    /// The points of the sample that stay, counted from its start: in order, no two of them
    /// touching.
    pub(crate) spans: Vec<Range<usize>>,
}

/// What stays of each sample that `regions` play, by the sample's index.
pub(crate) fn plan(
    regions: &[Region],
    format: SampleFormat,
    lead: Lead,
    bend: Option<Semitones>,
) -> BTreeMap<usize, Planned> {
    let bend = bend.map_or_else(usual_bend, |range| (100.0 * range.get()).max(0.0));
    let mut samples = BTreeMap::new();
    for region in regions {
        for layer in region.layers() {
            let planned = samples
                .entry(layer.sample.get())
                .or_insert_with(|| Planned {
                    view: layer.view.clone(),
                    spans: Vec::new(),
                });
            layer_spans(
                region,
                layer,
                page(format, layer.view.len()),
                lead,
                bend,
                &mut planned.spans,
            );
        }
    }
    for planned in samples.values_mut() {
        let length = planned.view.len();
        planned.spans = merged(core::mem::take(&mut planned.spans));
        let kept: usize = planned.spans.iter().map(Range::len).sum();
        if length - kept <= page(format, length) {
            planned.spans.clear();
            planned.spans.push(0..length);
        }
    }
    samples
}

/// The points of a page of a sample of `length` points; all of one that has no pages.
fn page(format: SampleFormat, length: usize) -> usize {
    AnyPage::shape(format, Samples::new(length), ChannelCount::MONO)
        .map_or(length, |shape| shape.page_frames().get())
}

/// `spans` in order, those that meet joined, the empty ones gone.
fn merged(mut spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    spans.retain(|span| !span.is_empty());
    spans.sort_unstable_by_key(|span| span.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for span in spans {
        match out.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => out.push(span),
        }
    }
    out
}

/// The highest ratio a note of `layer` in `region` reads its sample at, against the sample's own
/// rate, as far as the bank says, with a pitch bend of up to `bend` cents.
fn pitch_ratio(region: &Region, layer: &Layer, bend: f64) -> f64 {
    let amount = |generator: G| {
        let (low, high) = generator.range().into_inner();
        f64::from(layer.sum(generator).clamp(low.into(), high.into()))
    };
    let (low, high) = layer.forced_key().map_or_else(
        || (region.keys().start(), region.keys().end()),
        |key| (key, key),
    );
    let root = f64::from(u8::from(layer.root_key()));
    let apart = [low, high].map(|key| f64::from(u8::from(key)) - root);
    let farthest = apart.iter().fold(0.0, |most: f64, &a| most.max(a).max(-a));
    let scale = amount(G::ScaleTuning);
    let either = |depth: f64| depth.max(-depth);
    let cents = (apart[0] * scale).max(apart[1] * scale)
        + 100.0 * amount(G::CoarseTune)
        + amount(G::FineTune)
        + layer.correction().get()
        + amount(G::ModEnvToPitch).max(0.0)
        + either(amount(G::ModLfoToPitch))
        + either(amount(G::VibLfoToPitch))
        + modulator::pitch_reach(&layer.modulators, farthest)
        + bend;
    let most = MAX_PITCH * <f64 as Real>::exp2((bend - usual_bend()).max(0.0) / 1200.0);
    <f64 as Real>::exp2(cents / 1200.0).min(most)
}

/// The points of one layer's sample that stay in memory, onto `out`.
fn layer_spans(
    region: &Region,
    layer: &Layer,
    page: usize,
    lead: Lead,
    bend: f64,
    out: &mut Vec<Range<usize>>,
) {
    let length = layer.view.len();
    let layout = layer.layout();
    let plays = layout.region();
    let wanted = lead.get().get() * layer.sample_rate().get() * pitch_ratio(region, layer, bend);
    // A lead too long to count in points keeps all of the sample.
    let head = <f64 as Real>::ceil(wanted) as usize;
    let around =
        |from: usize, to: usize| from.saturating_sub(REACH)..to.saturating_add(REACH).min(length);
    let from = plays.start.get();
    out.push(around(from, from.saturating_add(head).min(plays.end.get())));
    let (looped, until_release) = match layout.loop_mode() {
        LoopMode::NoLoop => return,
        LoopMode::Continuous(looped) => (looped.span(), false),
        LoopMode::UntilRelease(looped) => (looped.span(), true),
    };
    let (start, end) = (looped.start.get(), looped.end.get());
    // A short loop is in memory whole: it comes round sooner than a page could.
    if end - start + 2 * REACH <= page {
        out.push(around(start, end));
    }
    // A release can come one point before the loop's end, before anyone knows.
    if until_release {
        out.push(around(end, end.saturating_add(head).min(plays.end.get())));
    }
}
