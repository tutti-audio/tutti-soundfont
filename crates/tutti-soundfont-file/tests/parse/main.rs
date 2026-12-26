//! The parser against files built from the specification's layouts.

mod info;
mod modulators;
#[cfg(feature = "std")]
mod records;
mod samples;
mod sf3;
mod std_traits;
mod structure;
mod zones;

use tutti_soundfont_file::{Ignored, ParseError, Sf2, parse};
use tutti_soundfont_file_testing::Bank;

/// The bytes of `bank`, which a test leaks so that the model can borrow them.
fn bytes(bank: &Bank) -> &'static [u8] {
    bank.bytes().leak()
}

/// The model of a bank that is read.
#[track_caller]
fn read(bank: &Bank) -> Sf2<'static> {
    parse(bytes(bank)).expect("the bank is read")
}

/// The fault a bank is refused for.
#[track_caller]
fn refused(bytes: &[u8]) -> ParseError {
    parse(bytes).expect_err("the file is refused")
}

/// The one thing ignored in `bank`, and its model.
#[track_caller]
fn one_ignored(bank: &Bank) -> (Sf2<'static>, Ignored) {
    let sf2 = read(bank);
    let &[what] = sf2.ignored() else {
        panic!("want one thing ignored, got {:?}", sf2.ignored());
    };
    (sf2, what)
}
