//! What a modulator may read of its channel (§8.2.1, §9.6).

use tutti_midi_receiver::{ChannelSettings, Generator};
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::{DataEntry, Rpn};
use tutti_midi1::{U7, U14};
use tutti_soundfont_file::{SourceController, ValueGenerator};
use tutti_ump::midi2::{BendValue, ControlValue};
use tutti_units::RoundFrom;

/// The settings of a MIDI channel that a bank's modulators read.
///
/// The values have MIDI 1.0's sizes, which is how §8.2 and §9.5.3 define modulators. It is
/// implemented for [`ChannelSettings`], so you pass the channel settings you already keep. See
/// [the crate's quick start](crate#quick-start) for an example.
pub trait ChannelInputs {
    /// Returns a Control Change, such as a knob or a pedal.
    fn control(&self, controller: SourceController) -> U7;
    /// Returns the channel pressure (how hard the keys are pressed, for all of them).
    fn channel_pressure(&self) -> U7;
    /// Returns the pitch wheel, 8192 at rest.
    fn pitch_wheel(&self) -> U14;
    /// Returns how far the pitch wheel reaches, in whole semitones (RPN 0).
    fn pitch_wheel_sensitivity(&self) -> U7;
    /// Returns what SoundFont's NRPN messages add to `generator`, in its units (§9.6).
    fn nrpn_offset(&self, generator: ValueGenerator) -> i16;
}

impl ChannelInputs for ChannelSettings {
    fn control(&self, controller: SourceController) -> U7 {
        // Every source controller's number is one below 128.
        ControllerNumber::new(controller.get().get())
            .map_or(U7::MIN, |number| self.controller(number).to_u7())
    }

    fn channel_pressure(&self) -> U7 {
        ControlValue::round_from(self.pressure()).to_u7()
    }

    fn pitch_wheel(&self) -> U14 {
        BendValue::round_from(self.pitch_bend()).to_u14()
    }

    fn pitch_wheel_sensitivity(&self) -> U7 {
        // RPN 0 always has data here: the semitones are its MSB.
        self.registered_data(Rpn::PITCH_BEND_SENSITIVITY)
            .map_or(U7::MIN, DataEntry::msb)
    }

    fn nrpn_offset(&self, generator: ValueGenerator) -> i16 {
        // Every value generator's number is below 100.
        Generator::new(generator as u8).map_or(0, |number| self.generator_offset(number))
    }
}

#[cfg(test)]
mod tests {
    use tutti_units::Semitones;

    use super::*;

    /// A range a modulator reads is the semitones RPN 0 would state, which is to the nearest cent:
    /// 11.999 semitones are 12 semitones and 0 cents.
    #[test]
    fn a_range_just_below_a_semitone_reads_as_that_semitone() {
        let settings = ChannelSettings::DEFAULT.with_pitch_bend_sensitivity(Semitones::new(11.999));
        assert_eq!(ChannelInputs::pitch_wheel_sensitivity(&settings).get(), 12);
    }
}
