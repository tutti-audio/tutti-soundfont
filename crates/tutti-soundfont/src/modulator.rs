//! Merging the modulators of the levels (§9.5) and evaluating them.

use crate::bank::BankError;
use crate::channel::ChannelInputs;
use crate::layer::{GENERATORS, NoteSources};
use alloc::boxed::Box;
use alloc::vec::Vec;
use tutti_dsp_interpolation::{Decades, Law};
use tutti_midi1::U7;
use tutti_midi1::control_change::ControllerNumber;
use tutti_soundfont_file::{
    Controller, Curve, Destination, Direction, Modulator, Polarity, Source, SourceController,
    Transform, ValueGenerator,
};

/// The most modulators of a chain, its last included.
pub(crate) const LONGEST_CHAIN: usize = 64;

/// The concave and convex sources' scale of 96 dB in units of the squared amplitude (§8.4.1).
const SOURCE_SCALE: Decades = Decades::new(96.0 / 40.0).unwrap();

/// A modulator and the ones linked into it.
#[derive(Debug, Clone)]
pub(crate) struct Tree {
    source: Source,
    amount_source: Source,
    amount: i32,
    transform: Transform,
    inputs: Vec<Tree>,
}

impl Tree {
    /// Whether `self` and `other` are the same function of the controllers, amounts of the last
    /// modulator apart.
    fn fed_alike(&self, other: &Self) -> bool {
        let mut untaken: Vec<&Tree> = other.inputs.iter().collect();
        self.inputs.len() == untaken.len()
            && self.inputs.iter().all(|input| {
                let at = untaken.iter().position(|two| {
                    input.source == two.source
                        && input.amount_source == two.amount_source
                        && input.amount == two.amount
                        && input.transform == two.transform
                        && input.fed_alike(two)
                });
                at.map(|at| untaken.swap_remove(at)).is_some()
            })
    }
}

/// A modulator that ends at a generator.
#[derive(Debug, Clone)]
pub(crate) struct Root {
    destination: ValueGenerator,
    tree: Tree,
}

impl Root {
    /// Whether the two are identical (§9.5.1).
    fn identical(&self, other: &Self) -> bool {
        self.destination == other.destination
            && self.tree.source == other.tree.source
            && self.tree.amount_source == other.tree.amount_source
            && self.tree.transform == other.tree.transform
    }
}

/// Modulator `at` of `zone` with what links to it, `depth` further links from its generator.
fn tree(zone: &[Modulator], at: usize, depth: usize) -> Result<Tree, BankError> {
    if depth >= LONGEST_CHAIN {
        return Err(BankError::LinkChain);
    }
    let modulator = zone[at];
    let inputs = zone
        .iter()
        .enumerate()
        .filter(|(_, input)| matches!(input.destination, Destination::Link(to) if to.get() == at))
        .map(|(input, _)| tree(zone, input, depth + 1))
        .collect::<Result<_, _>>()?;
    Ok(Tree {
        source: modulator.source,
        amount_source: modulator.amount_source,
        amount: i32::from(modulator.amount),
        transform: modulator.transform,
        inputs,
    })
}

/// The modulators of one zone as trees, one for each that ends at a generator. The parser leaves
/// no circle of links and no link to nowhere.
pub(crate) fn trees(zone: &[Modulator]) -> Result<Vec<Root>, BankError> {
    zone.iter()
        .enumerate()
        .filter_map(|(at, modulator)| match modulator.destination {
            Destination::Generator(destination) => {
                Some(tree(zone, at, 0).map(|tree| Root { destination, tree }))
            }
            Destination::Link(_) => None,
        })
        .collect()
}

/// Puts each of `over` in place of the identical one of `under`, or after them (§9.5.1).
pub(crate) fn replace(under: &mut Vec<Root>, over: Vec<Root>) {
    for root in over {
        match under.iter_mut().find(|one| one.identical(&root)) {
            Some(one) => *one = root,
            None => under.push(root),
        }
    }
}

/// Adds the preset level's `preset` to the instrument level's `under` (§9.5.1).
pub(crate) fn add(under: &mut Vec<Root>, preset: &[Root]) {
    for root in preset {
        match under
            .iter_mut()
            .find(|one| one.identical(root) && one.tree.fed_alike(&root.tree))
        {
            Some(one) => one.tree.amount = one.tree.amount.saturating_add(root.tree.amount),
            None => under.push(root.clone()),
        }
    }
}

/// One modulator of a layer's list.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Node {
    source: Source,
    amount_source: Source,
    amount: i32,
    transform: Transform,
    /// How many links lie between this modulator and its generator.
    depth: u8,
    /// The generator its chain ends at.
    destination: ValueGenerator,
}

/// The trees as one list, each modulator after the ones that feed it.
pub(crate) fn flatten(roots: &[Root]) -> Box<[Node]> {
    fn push(tree: &Tree, depth: u8, destination: ValueGenerator, out: &mut Vec<Node>) {
        for input in &tree.inputs {
            push(input, depth + 1, destination, out);
        }
        out.push(Node {
            source: tree.source,
            amount_source: tree.amount_source,
            amount: tree.amount,
            transform: tree.transform,
            depth,
            destination,
        });
    }
    let mut out = Vec::new();
    for root in roots {
        push(&root.tree, 0, root.destination, &mut out);
    }
    out.into_boxed_slice()
}

/// How far the modulators of `nodes` can raise the pitch, in cents, with `apart` keys between
/// the note's and the sample's: each at the full of its sources.
#[cfg(feature = "std")]
pub(crate) fn pitch_reach(nodes: &[Node], apart: f64) -> f64 {
    nodes
        .iter()
        .filter(|node| node.depth == 0)
        .map(|node| {
            let cents = match node.destination {
                ValueGenerator::CoarseTune => 100.0,
                ValueGenerator::ScaleTuning => apart.max(-apart),
                ValueGenerator::FineTune
                | ValueGenerator::ModEnvToPitch
                | ValueGenerator::ModLfoToPitch
                | ValueGenerator::VibLfoToPitch => 1.0,
                _ => 0.0,
            };
            f64::from(node.amount.unsigned_abs()) * cents
        })
        .sum()
}

/// Adds what each modulator of `nodes` gives to its generator in `values`.
pub(crate) fn evaluate(
    nodes: &[Node],
    note: NoteSources,
    channel: &impl ChannelInputs,
    values: &mut [f64; GENERATORS],
) {
    // At `d`, the sum of the outputs linked so far to the next modulator of depth `d - 1`.
    let mut linked = [0.0; LONGEST_CHAIN + 1];
    for node in nodes {
        let depth = usize::from(node.depth);
        let fed = core::mem::take(&mut linked[depth + 1]);
        let source = match node.source.controller {
            Controller::Link => fed,
            _ => map(node.source, note, channel),
        };
        let product = f64::from(node.amount) * source * map(node.amount_source, note, channel);
        let out = match node.transform {
            Transform::Linear => product,
            Transform::Absolute => product.max(-product),
        };
        match depth {
            0 => values[node.destination as usize] += out,
            _ => linked[depth] += out,
        }
    }
}

/// The value of a source that is not a link (§8.2, §9.5.3).
fn map(source: Source, note: NoteSources, channel: &impl ChannelInputs) -> f64 {
    let seven = |value: U7| (u16::from(value.get()), 127);
    let (value, most): (u16, u16) = match source.controller {
        Controller::NoteOnVelocity => seven(note.velocity),
        Controller::NoteOnKey => (u16::from(u8::from(note.key)), 127),
        Controller::PolyPressure => seven(note.pressure),
        Controller::ChannelPressure => seven(channel.channel_pressure()),
        Controller::PitchWheelSensitivity => seven(channel.pitch_wheel_sensitivity()),
        Controller::PitchWheel => (channel.pitch_wheel().get(), 16_383),
        Controller::ControlChange(controller) => seven(channel.control(controller)),
        // No controller, and a link, which the caller has taken.
        _ => return 1.0,
    };
    let falling = source.direction == Direction::Negative;
    let bipolar = source.polarity == Polarity::Bipolar;
    let (value, most) = (f64::from(value), f64::from(most));
    let middle = (most + 1.0) / 2.0;
    let directed = if falling { most - value } else { value };
    let signed = if falling {
        1.0 - value / middle
    } else {
        value / middle - 1.0
    };
    let curve = |shape: fn(f64) -> f64| {
        if bipolar {
            let magnitude = shape(signed.max(-signed));
            if signed < 0.0 { -magnitude } else { magnitude }
        } else {
            shape(directed / most)
        }
    };
    match source.curve {
        Curve::Concave => curve(concave),
        Curve::Convex => curve(convex),
        Curve::Switch => match ((value >= middle) != falling, bipolar) {
            (true, _) => 1.0,
            (false, true) => -1.0,
            (false, false) => 0.0,
        },
        Curve::Linear if bipolar => signed,
        Curve::Linear => directed / (most + 1.0),
    }
}

fn convex(p: f64) -> f64 {
    Law::Logarithmic(SOURCE_SCALE).eval_in(p)
}

fn concave(p: f64) -> f64 {
    1.0 - convex(1.0 - p)
}

/// The default modulators of the instrument level (§8.4.1 to §8.4.9).
pub(crate) fn defaults() -> Vec<Root> {
    use Controller::{ChannelPressure, NoteOnVelocity};
    use Curve::{Concave, Linear};
    use Direction::{Negative, Positive};
    use Polarity::{Bipolar, Unipolar};
    use ValueGenerator as G;

    // A controller that may be a source; the table names only such.
    let cc = |number: u8| {
        U7::new(number)
            .and_then(SourceController::new)
            .map_or(Controller::None, Controller::ControlChange)
    };
    let source = |controller, direction, polarity, curve| Source {
        controller,
        direction,
        polarity,
        curve,
    };
    let none = source(Controller::None, Positive, Unipolar, Linear);
    let velocity = NoteOnVelocity;
    [
        (
            source(velocity, Negative, Unipolar, Concave),
            G::InitialAttenuation,
            960,
        ),
        (
            source(velocity, Negative, Unipolar, Linear),
            G::InitialFilterFc,
            -2400,
        ),
        (
            source(ChannelPressure, Positive, Unipolar, Linear),
            G::VibLfoToPitch,
            50,
        ),
        (
            source(
                cc(ControllerNumber::MODULATION_WHEEL.get()),
                Positive,
                Unipolar,
                Linear,
            ),
            G::VibLfoToPitch,
            50,
        ),
        (
            source(
                cc(ControllerNumber::CHANNEL_VOLUME.get()),
                Negative,
                Unipolar,
                Concave,
            ),
            G::InitialAttenuation,
            960,
        ),
        (
            source(cc(ControllerNumber::PAN.get()), Positive, Bipolar, Linear),
            G::Pan,
            1000,
        ),
        (
            source(
                cc(ControllerNumber::EXPRESSION.get()),
                Negative,
                Unipolar,
                Concave,
            ),
            G::InitialAttenuation,
            960,
        ),
        (
            source(
                cc(ControllerNumber::EFFECTS_1_DEPTH.get()),
                Positive,
                Unipolar,
                Linear,
            ),
            G::ReverbEffectsSend,
            200,
        ),
        (
            source(
                cc(ControllerNumber::EFFECTS_3_DEPTH.get()),
                Positive,
                Unipolar,
                Linear,
            ),
            G::ChorusEffectsSend,
            200,
        ),
    ]
    .into_iter()
    .map(|(source, destination, amount)| Root {
        destination,
        tree: Tree {
            source,
            amount_source: none,
            amount,
            transform: Transform::Linear,
            inputs: Vec::new(),
        },
    })
    .collect()
}
