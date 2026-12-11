use std::{
    alloc::LayoutError,
    error::Error as StdError,
    fmt::Display,
    io,
    sync::{MutexGuard, PoisonError, RwLockReadGuard, RwLockWriteGuard},
};

use crate::Error::{
    InvalidData, InvalidSyntax, Io, LockPoisoned, MemoryAllocateFailed, Mutex, UnexpectedEof,
    Unknown,
};

#[derive(Debug)]
pub enum Error {
    ReadFileFailed(String),
    InvalidSyntax(String),
    InvalidData(String),
    UnexpectedEof(String),
    Io(String),
    Unknown(String),
    Mutex(String),
    MemoryAllocateFailed(String),
    UnallocatedMemory(&'static str),
    OutOfRange(&'static str),
    InvalidArgument(&'static str),
    InvalidCasting(&'static str),
    LockPoisoned(String),
    WrongType(String),
    SearchFail(&'static str),
    ExpiredRefError(&'static str),
    /// The game rules refuse the action. Searches expect this and drop the branch, unlike the
    /// other variants, which point to a bug or bad data.
    Rejected(Rejection),
    NotFound,
    Empty,
}

/// Why the game rules refuse an Ex skill use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rejection {
    /// The cost left after the skill would fall below the caster's floor.
    NotEnoughCost,
    OnCooldown,
    NotInHand,
    /// The minimum interval since the previous input has not passed yet.
    TooSoon,
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        None
    }

    fn cause(&self) -> Option<&dyn StdError> {
        None
    }

    fn description(&self) -> &str {
        "Error"
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Error")
    }
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Error::ReadFileFailed(value.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(value: serde_json::Error) -> Self {
        if value.is_syntax() {
            InvalidSyntax(value.to_string())
        } else if value.is_data() {
            InvalidData(value.to_string())
        } else if value.is_eof() {
            UnexpectedEof(value.to_string())
        } else if value.is_io() {
            Io(value.to_string())
        } else {
            Unknown(value.to_string())
        }
    }
}

impl<T> From<std::sync::PoisonError<MutexGuard<'_, T>>> for Error {
    fn from(value: std::sync::PoisonError<MutexGuard<'_, T>>) -> Self {
        Mutex(value.to_string())
    }
}

impl From<LayoutError> for Error {
    fn from(value: LayoutError) -> Self {
        MemoryAllocateFailed(value.to_string())
    }
}

impl<T> From<PoisonError<RwLockWriteGuard<'_, T>>> for Error {
    fn from(value: PoisonError<RwLockWriteGuard<'_, T>>) -> Self {
        LockPoisoned(value.to_string())
    }
}

impl<T> From<PoisonError<RwLockReadGuard<'_, T>>> for Error {
    fn from(value: PoisonError<RwLockReadGuard<'_, T>>) -> Self {
        LockPoisoned(value.to_string())
    }
}
