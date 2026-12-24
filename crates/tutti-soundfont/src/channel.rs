//! What a modulator may read of its channel (§8.2.1, §9.6).

use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::Nrpn;
use tutti_midi1::{U7, U14};
use tutti_soundfont_file::{SourceController, ValueGenerator};
use tutti_ump::controller_state::ControllerState;
use tutti_ump::midi2::{BendValue, ControlValue};
use tutti_ump::soundfont_nrpn;
use tutti_units::RoundFrom;

/// The values of one channel that a bank's modulators read, at MIDI 1.0's widths, in which §8.2
/// and §9.5.3 define them. It is implemented for [`ControllerState`], so a host's channel is
/// read where it is kept.
pub trait ChannelInputs {
    /// A Control Change.
    fn control(&self, controller: SourceController) -> U7;
    /// Channel pressure.
    fn channel_pressure(&self) -> U7;
    /// The pitch wheel, 8192 at rest.
    fn pitch_wheel(&self) -> U14;
    /// The pitch wheel sensitivity in whole semitones (RPN 0).
    fn pitch_wheel_sensitivity(&self) -> U7;
    /// What SoundFont's NRPN messages add to `generator`, in its units (§9.6).
    fn nrpn_offset(&self, generator: ValueGenerator) -> i16;
}

impl ChannelInputs for ControllerState {
    fn control(&self, controller: SourceController) -> U7 {
        // Every source controller's number is one below 128.
        ControllerNumber::new(controller.get().get())
            .map_or(U7::MIN, |number| self.controller(number).to_u7())
    }

    fn channel_pressure(&self) -> U7 {
        ControlValue::round_from(self.pressure()).to_u7()
    }

    fn pitch_wheel(&self) -> U14 {
        BendValue::round_from(self.wheel()).to_u14()
    }

    fn pitch_wheel_sensitivity(&self) -> U7 {
        // The cast saturates, and `masked` then has nothing to take off.
        U7::masked((self.bend_range().get() as u8).min(127))
    }

    fn nrpn_offset(&self, generator: ValueGenerator) -> i16 {
        // Every operator is below 100.
        let index = U7::masked(generator as u8);
        self.assignable(Nrpn::new(soundfont_nrpn::BANK, index))
            .map_or(0, soundfont_nrpn::offset)
    }
}
