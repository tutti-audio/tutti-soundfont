//! The zero-terminated text fields of a bank.

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use core::fmt;
use core::str::Utf8Error;

/// A string from a file: a name, or a line about the bank.
///
/// It is the bytes up to the first zero byte. Like a [`CStr`](core::ffi::CStr), it promises no
/// encoding, so [`Display`](fmt::Display) writes odd bytes as escapes.
///
/// # Examples
///
/// ```
/// use tutti_soundfont_file::Name;
///
/// let name = Name::new("Saw")?;
/// let text = name.as_text();
/// assert_eq!(text.to_bytes(), b"Saw");
/// assert_eq!(text.to_str()?, "Saw");
/// assert_eq!(text.to_string_lossy(), "Saw");
/// assert_eq!(text.to_string(), "Saw");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Text<'a>(&'a [u8]);

impl<'a> Text<'a> {
    /// The text of `field`: its bytes before the first zero byte, or all of them.
    pub(crate) fn until_zero(field: &'a [u8]) -> Self {
        Self(field.split(|&b| b == 0).next().unwrap_or_default())
    }

    /// Returns the bytes, without the terminator.
    ///
    /// See [`Text`] for an example.
    #[must_use]
    pub fn to_bytes(self) -> &'a [u8] {
        self.0
    }

    /// Returns the text, if it is UTF-8.
    ///
    /// # Errors
    ///
    /// Returns a [`Utf8Error`] if the bytes are not UTF-8.
    ///
    /// # Examples
    ///
    /// See [`Text`] for an example.
    pub fn to_str(self) -> Result<&'a str, Utf8Error> {
        core::str::from_utf8(self.0)
    }

    /// Returns the text with U+FFFD in place of what is not UTF-8.
    ///
    /// It borrows when nothing is replaced. See [`Text`] for an example.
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

/// Why a string cannot be written to a file.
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

/// A line about a bank that is safe to write: its name, its author, a comment.
///
/// It is ASCII, not empty, has no zero byte and is at most `N` bytes (§5). `N` leaves room for the
/// terminator: 255 for each string but the comment, which has 65535.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InfoText<const N: usize>(String);

impl<const N: usize> InfoText<N> {
    /// Creates a string from `text`.
    ///
    /// # Errors
    ///
    /// Returns a [`TextError`] if `text` is empty, over `N` bytes, not ASCII or has a zero byte.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{InfoText, TextError};
    ///
    /// assert_eq!(InfoText::<255>::new("Saws")?.as_str(), "Saws");
    /// assert_eq!(InfoText::<255>::new(""), Err(TextError::Empty));
    /// assert_eq!(InfoText::<2>::new("Saws"), Err(TextError::TooLong { limit: 2 }));
    /// assert_eq!(InfoText::<255>::new("Ωmega"), Err(TextError::NotAscii));
    /// # Ok::<(), TextError>(())
    /// ```
    pub fn new(text: &str) -> Result<Self, TextError> {
        if text.is_empty() {
            return Err(TextError::Empty);
        }
        TextError::check(text, N)?;
        Ok(Self(String::from(text)))
    }

    /// Returns the string.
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

    /// Creates a date of creation in the usual form, as in `May 1, 1995` (§5.6).
    ///
    /// # Errors
    ///
    /// Returns [`TextError::Date`] if `month` is not 1 to 12, or if that month of `year` has no
    /// such `day`.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{InfoText, TextError};
    ///
    /// assert_eq!(InfoText::date(2000, 2, 29)?.as_str(), "February 29, 2000"); // a leap year
    /// assert_eq!(InfoText::date(1900, 2, 29), Err(TextError::Date)); // not one
    /// # Ok::<(), TextError>(())
    /// ```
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

    /// Creates the line that names the tools of a bank, `creator:modifier` (§5.11).
    ///
    /// `creator` made the bank and `modifier` last changed it. A new bank has an empty `modifier`.
    /// A tool that changes a bank keeps `creator` and passes its own name, with its revision.
    ///
    /// # Errors
    ///
    /// Returns a [`TextError`] if `creator` is empty, if either name has a colon, or if the line
    /// cannot be written.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{InfoText, TextError};
    ///
    /// assert_eq!(InfoText::tools("Maker 1.0", "")?.as_str(), "Maker 1.0:");
    /// assert_eq!(InfoText::tools("Maker 1.0", "Fixer 2")?.as_str(), "Maker 1.0:Fixer 2");
    /// assert_eq!(InfoText::tools("a:b", ""), Err(TextError::Colon));
    /// # Ok::<(), TextError>(())
    /// ```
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
