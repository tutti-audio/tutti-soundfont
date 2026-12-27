//! What a modulator may read of its channel (§8.2.1, §9.6).

use tutti_midi_receiver::ChannelSettings;
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::Nrpn;
use tutti_midi1::{U7, U14};
use tutti_soundfont_file::{SourceController, ValueGenerator};
use tutti_ump::midi2::{BendValue, ControlValue};
use tutti_ump::soundfont_nrpn;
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
        // The cast saturates, and `masked` then has nothing to take off.
        U7::masked((self.pitch_bend_sensitivity().get() as u8).min(127))
    }

    fn nrpn_offset(&self, generator: ValueGenerator) -> i16 {
        // Every operator is below 100.
        let index = U7::masked(generator as u8);
        self.assignable(Nrpn::new(soundfont_nrpn::BANK, index))
            .map_or(0, soundfont_nrpn::offset)
    }
}
