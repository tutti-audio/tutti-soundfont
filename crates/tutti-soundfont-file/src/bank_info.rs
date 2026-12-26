//! The INFO list of a [`Bank`](crate::Bank).

use crate::info::Version;
use crate::text::InfoText;

/// The text that describes a [`Bank`](crate::Bank), as it is written to a file (§5).
///
/// The version number is not here: the writer picks it.
///
/// # Examples
///
/// Set the author and the date of a bank:
///
/// ```
/// use tutti_soundfont_file::{Bank, BankInfo, InfoText};
///
/// let mut bank = Bank::new(InfoText::new("Saws")?);
/// let mut info = bank.info().clone();
/// info.engineers = Some(InfoText::new("Ada")?);
/// info.date = Some(InfoText::date(1995, 5, 1)?);
/// bank.set_info(info)?;
/// assert_eq!(bank.info().date.as_ref().unwrap().as_str(), "May 1, 1995");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankInfo {
    /// `INAM`: the name of the bank, which a file must have (§5.3).
    pub name: InfoText<255>,
    /// `isng`: the sound engine the bank was made for, `EMU8000` unless stated (§5.2).
    pub engine: InfoText<255>,
    /// `irom` and `iver`: the ROM the bank's ROM samples are in, and its revision. A bank with
    /// a ROM sample has both (§5.4, §5.5).
    pub rom: Option<(InfoText<255>, Version)>,
    /// `ICRD`: the date of creation, by convention as [`InfoText::date`] writes it.
    pub date: Option<InfoText<255>>,
    /// `IENG`: the sound designers and engineers.
    pub engineers: Option<InfoText<255>>,
    /// `IPRD`: the product the bank is for.
    pub product: Option<InfoText<255>>,
    /// `ICOP`: the copyright message.
    pub copyright: Option<InfoText<255>>,
    /// `ICMT`: comments.
    pub comments: Option<InfoText<65_535>>,
    /// `ISFT`: the tools that made and last changed the bank, by convention as
    /// [`InfoText::tools`] writes them. The library puts no name of its own here.
    pub tools: Option<InfoText<255>>,
}

impl BankInfo {
    /// Creates the text of a bank named `name`, for the `EMU8000` engine, with nothing else stated.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{BankInfo, InfoText};
    ///
    /// let info = BankInfo::new(InfoText::new("Saws")?);
    /// assert_eq!(info.engine.as_str(), "EMU8000");
    /// assert!(info.comments.is_none());
    /// # Ok::<(), tutti_soundfont_file::TextError>(())
    /// ```
    #[must_use]
    pub fn new(name: InfoText<255>) -> Self {
        Self {
            name,
            engine: InfoText::default_engine(),
            rom: None,
            date: None,
            engineers: None,
            product: None,
            copyright: None,
            comments: None,
            tools: None,
        }
    }
}
