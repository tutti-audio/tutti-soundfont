//! A bank through `std::io`.

use crate::{bank, named, sample, text};
use std::io::{self, Cursor, Write};
use tutti_soundfont_file::{Bank, EncodeError, ParseError, ReadError, WriteError};

/// Takes `room` bytes and then fails; `flushes` says whether it can be flushed.
struct Full {
    room: usize,
    flushes: bool,
}

impl Write for Full {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.room {
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.room -= bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.flushes {
            Ok(())
        } else {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
}

/// A bank whose file takes several writes.
fn long_bank() -> Bank {
    let mut bank = bank().0;
    bank.push_sample(named(sample(20_000), "long"))
        .expect("a sample");
    bank
}

#[test]
fn a_bank_is_written_and_read_again() {
    let bank = long_bank();
    let mut file = Vec::new();
    bank.write(&mut file).expect("written");
    assert_eq!(file, bank.to_vec().expect("the same bytes").0);
    let (again, changes) = Bank::read(Cursor::new(file), text("fallback")).expect("read");
    assert_eq!(changes, []);
    assert!(again == bank);
}

#[test]
fn a_writers_error_is_passed_on() {
    let bank = long_bank();
    let length = bank.to_vec().expect("a file").0.len();
    for (room, flushes, kind) in [
        (0, true, io::ErrorKind::StorageFull),
        (length - 1, true, io::ErrorKind::StorageFull),
        (length, false, io::ErrorKind::BrokenPipe),
    ] {
        let failed = bank.write(Full { room, flushes });
        let Err(WriteError::Io(error)) = failed else {
            panic!("want the writer's error with room for {room}, got {failed:?}");
        };
        assert_eq!(error.kind(), kind);
    }
}

#[test]
fn a_bank_that_cannot_be_written_writes_nothing() {
    let mut file = Vec::new();
    let failed = Bank::new(text("empty")).write(&mut file);
    assert!(
        matches!(failed, Err(WriteError::Encode(EncodeError::NoPreset))),
        "{failed:?}"
    );
    assert_eq!(file, []);
}

#[test]
fn a_file_that_is_refused_or_not_read_is_an_error() {
    let refused = Bank::read(&b"RIFF\x04\0\0\0WAVE"[..], text("x"));
    assert!(
        matches!(refused, Err(ReadError::Parse(ParseError::NotSoundFont))),
        "{refused:?}"
    );

    struct Broken;
    impl io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
    let Err(ReadError::Io(error)) = Bank::read(Broken, text("x")) else {
        panic!("want the reader's error");
    };
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}
