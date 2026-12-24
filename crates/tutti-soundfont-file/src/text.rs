//! The zero-terminated text fields of a bank.

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use core::fmt;
use core::str::Utf8Error;

/// The bytes of a text field up to its terminator: a name, or a string of the INFO list. Like a
/// [`CStr`](core::ffi::CStr), it promises no encoding.
///
/// [`Display`](fmt::Display) writes the bytes as
/// [`escape_ascii`](slice::escape_ascii) does, so that any field can be printed;
/// [`to_str`](Self::to_str) and [`to_string_lossy`](Self::to_string_lossy) read them as UTF-8.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Text<'a>(&'a [u8]);

impl<'a> Text<'a> {
    /// The text of `field`: its bytes before the first zero byte, or all of them.
    pub(crate) fn until_zero(field: &'a [u8]) -> Self {
        Self(field.split(|&b| b == 0).next().unwrap_or_default())
    }

    /// The bytes, without the terminator.
    #[must_use]
    pub fn to_bytes(self) -> &'a [u8] {
        self.0
    }

    /// The text, if it is UTF-8.
    ///
    /// # Errors
    ///
    /// A [`Utf8Error`] for bytes that are not.
    pub fn to_str(self) -> Result<&'a str, Utf8Error> {
        core::str::from_utf8(self.0)
    }

    /// The text, with U+FFFD in place of what is not UTF-8. It borrows when nothing is replaced.
    #[must_use]
    pub fn to_string_lossy(self) -> Cow<'a, str> {
        String::from_utf8_lossy(self.0)
    }
}

impl fmt::Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0.escape_ascii(), f)
    }
}

impl fmt::Debug for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\"{self}\"")
    }
}

/// Why a text cannot be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TextError {
    /// An INFO string with nothing in it: the sub-chunk is left out instead.
    #[error("the text is empty")]
    Empty,
    /// The text is over its field.
    #[error("the text is longer than {limit} bytes")]
    TooLong {
        /// The most bytes it may have.
        limit: usize,
    },
    /// A byte is not ASCII (§5, §7.2).
    #[error("the text is not ASCII")]
    NotAscii,
    /// A zero byte, which would end the text where it stands.
    #[error("the text holds a zero byte")]
    Zero,
    /// No day of the calendar.
    #[error("no such date")]
    Date,
    /// A colon in a tool's name, where it separates the two tools (§5.11).
    #[error("a tool's name holds a colon")]
    Colon,
}

impl TextError {
    /// The bytes of `text`, if they are ASCII, hold no zero and are at most `limit`.
    pub(crate) fn check(text: &str, limit: usize) -> Result<&[u8], Self> {
        let bytes = text.as_bytes();
        if bytes.len() > limit {
            Err(Self::TooLong { limit })
        } else if !bytes.is_ascii() {
            Err(Self::NotAscii)
        } else if bytes.contains(&0) {
            Err(Self::Zero)
        } else {
            Ok(bytes)
        }
    }
}

/// A string of the INFO list as it may be written (§5): ASCII, not empty, with no zero byte and
/// at most `N` bytes. `N` leaves room for the terminator: 255 for every string but the comment,
/// which has 65,535.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InfoText<const N: usize>(String);

impl<const N: usize> InfoText<N> {
    /// The string `text`.
    ///
    /// # Errors
    ///
    /// A [`TextError`] for text that is empty, over `N` bytes, not ASCII or with a zero byte.
    pub fn new(text: &str) -> Result<Self, TextError> {
        if text.is_empty() {
            return Err(TextError::Empty);
        }
        TextError::check(text, N)?;
        Ok(Self(String::from(text)))
    }

    /// The string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

const MONTHS: [(&str, u8); 12] = [
    ("January", 31),
    ("February", 29),
    ("March", 31),
    ("April", 30),
    ("May", 31),
    ("June", 30),
    ("July", 31),
    ("August", 31),
    ("September", 30),
    ("October", 31),
    ("November", 30),
    ("December", 31),
];

impl InfoText<255> {
    /// The engine a bank is for when nothing else is said (§5.2).
    pub(crate) fn default_engine() -> Self {
        Self(String::from("EMU8000"))
    }

    /// A date of creation as §5.6 has it by convention: the month's English name, the day, a
    /// comma and the year, as in `May 1, 1995`.
    ///
    /// # Errors
    ///
    /// [`TextError::Date`] for a `month` outside 1 to 12, or a `day` that month does not have in
    /// `year`.
    pub fn date(year: u16, month: u8, day: u8) -> Result<Self, TextError> {
        let (name, mut days) = *usize::from(month)
            .checked_sub(1)
            .and_then(|at| MONTHS.get(at))
            .ok_or(TextError::Date)?;
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        if month == 2 && !leap {
            days = 28;
        }
        if !(1..=days).contains(&day) {
            return Err(TextError::Date);
        }
        Self::new(&format!("{name} {day}, {year}"))
    }

    /// The tools of a bank as §5.11 has them by convention: the tool that created it, a colon,
    /// and the tool that last modified it. The creating tool passes an empty `modifier`; each
    /// tool that changes the bank later keeps `creator` and passes its own name. A name
    /// includes the tool's revision.
    ///
    /// # Errors
    ///
    /// A [`TextError`] for an empty `creator`, a colon in either name, or a string that cannot be
    /// written.
    pub fn tools(creator: &str, modifier: &str) -> Result<Self, TextError> {
        if creator.is_empty() {
            return Err(TextError::Empty);
        }
        if creator.contains(':') || modifier.contains(':') {
            return Err(TextError::Colon);
        }
        Self::new(&format!("{creator}:{modifier}"))
    }
}
