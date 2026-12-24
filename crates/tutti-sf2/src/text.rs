//! The zero-terminated text fields of a bank.

use alloc::borrow::Cow;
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
