use std::fmt;
use std::io;

use ekifo_core::{Problem, Refusal, Rejection};

#[derive(Debug)]
pub enum Error {
    /// The input breaks a contract. Nothing was written.
    Rejected(Rejection),
    /// A batch was refused as a whole. Nothing was written.
    Refused(Refusal),
    /// The file is not a world this version can use, or its journal is damaged.
    Unusable(String),
    /// Content was removed from the database, but a reader kept the write-ahead log from being cleared.
    ///
    /// Redact the same event again once other connections are closed.
    RedactionNotFlushed,
    Database(rusqlite::Error),
    Io(io::Error),
}

impl Error {
    /// The coded problems, when the input was refused.
    pub fn problems(&self) -> &[Problem] {
        match self {
            Self::Rejected(rejection) => &rejection.0,
            _ => &[],
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(rejection) => write!(f, "rejected: {rejection}"),
            Self::Refused(refusal) => write!(f, "refused: {refusal}"),
            Self::Unusable(reason) => f.write_str(reason),
            Self::RedactionNotFlushed => f.write_str(
                "content was redacted, but the write-ahead log is in use and may still hold it. \
                 Close other connections and redact again",
            ),
            Self::Database(error) => write!(f, "database error: {error}"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Rejection> for Error {
    fn from(rejection: Rejection) -> Self {
        Self::Rejected(rejection)
    }
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
