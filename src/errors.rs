//! Error types for user-facing failures vs internal/I/O failures.

use std::fmt;
use std::io;

#[derive(Debug)]
pub enum AppError {
    /// A problem the user can fix; printed without a stack trace and exits 2.
    User(String),
    /// An underlying OS/IO failure; exits 1.
    Io(io::Error),
    /// An internal invariant violation (e.g. post-prune byte mismatch).
    Internal(String),
}

impl AppError {
    pub fn user(msg: impl Into<String>) -> Self {
        Self::User(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    pub fn exit_code(&self) -> i32 {
        match self {
            Self::User(_) => 2,
            Self::Io(_) | Self::Internal(_) => 1,
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User(msg) | Self::Internal(msg) => f.write_str(msg),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<io::Error> for AppError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

pub type Result<T> = std::result::Result<T, AppError>;
