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

/// Why [`Bank::read`] failed.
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
    /// Writes the bytes of [`to_vec`](Self::to_vec) to `sink` and flushes it, without holding
    /// them all at once, and answers its changes. A `&mut` writer is a writer too.
    ///
    /// # Errors
    ///
    /// [`WriteError::Encode`] as [`to_vec`](Self::to_vec), before the first byte, and
    /// [`WriteError::Io`] for the writer's error.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    pub fn write<W: Write>(&self, mut sink: W) -> Result<Vec<Change>, WriteError> {
        let plan = self.plan()?;
        plan.emit(|bytes| sink.write_all(bytes))?;
        sink.flush()?;
        Ok(plan.changes())
    }

    /// Reads a whole file from `source` into a bank: [`parse`], then
    /// [`from_sf2`](Self::from_sf2), whose list of changes and use of `name` these are.
    ///
    /// # Errors
    ///
    /// [`ReadError::Io`] for the reader's error, and [`ReadError::Parse`] for a file that is
    /// refused.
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
