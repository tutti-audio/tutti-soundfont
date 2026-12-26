//! A [`Bank`] to and from [`std::io`].

use crate::bank::parse;
use crate::convert::Change;
use crate::error::ParseError;
use crate::owned::Bank;
use crate::text::InfoText;
use crate::write::EncodeError;
use alloc::vec::Vec;
use std::io::{self, Read, Write};

/// Why [`Bank::write`] failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WriteError {
    /// The bank cannot be written. Nothing went to the writer.
    #[error(transparent)]
    Encode(#[from] EncodeError),
    /// The writer failed, part of the file possibly written.
    #[error("the bank was not written")]
    Io(#[from] io::Error),
}

/// Why [`Bank::read`] or [`Records::read`](crate::Records::read) failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReadError {
    /// The reader failed.
    #[error("the bank was not read")]
    Io(#[from] io::Error),
    /// The bytes are not a bank that is read.
    #[error(transparent)]
    Parse(#[from] ParseError),
}

impl Bank {
    /// Writes the bank to `sink` as a file, flushes it, and returns the changes of
    /// [`to_vec`](Self::to_vec).
    ///
    /// The bytes are those of `to_vec`, written without holding them all at once. A `&mut` writer
    /// is a writer too.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Encode`] for what `to_vec` refuses, before the first byte is written,
    /// and [`WriteError::Io`] for the writer's error.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_soundfont_file::{Bank, InfoText, parse};
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// // A bank of one preset, one instrument and one sample of 48 points.
    /// # let (mut bank, _) = Bank::from_sf2(&parse(&bytes)?, InfoText::new("test")?);
    /// let mut file = Vec::new();
    /// bank.write(&mut file)?;
    /// let (again, changes) = Bank::read(&file[..], InfoText::new("test")?)?;
    /// assert!(changes.is_empty());
    /// assert_eq!(again, bank);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    pub fn write<W: Write>(&self, mut sink: W) -> Result<Vec<Change>, WriteError> {
        let plan = self.plan()?;
        plan.emit(|bytes| sink.write_all(bytes))?;
        sink.flush()?;
        Ok(plan.changes())
    }

    /// Reads a whole file from `source` into a bank.
    ///
    /// It is [`parse`] followed by [`from_sf2`](Self::from_sf2): the changes and the use of `name`
    /// are those of the latter.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError::Io`] for the reader's error, and [`ReadError::Parse`] for a file that
    /// is refused.
    ///
    /// # Examples
    ///
    /// See [`write`](Self::write) for an example.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    pub fn read<R: Read>(
        mut source: R,
        name: InfoText<255>,
    ) -> Result<(Self, Vec<Change>), ReadError> {
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes)?;
        Ok(Self::from_sf2(&parse(&bytes)?, name))
    }
}
