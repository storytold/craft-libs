use std::io;

/// Why a subcommand ended without success. `Usage` exits 2, `Failed` exits 1.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("{0}")]
    Usage(String),
    #[error("{0}")]
    Failed(String),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    pub(crate) fn code(&self) -> i32 {
        match self {
            Error::Usage(_) => 2,
            Error::Failed(_) | Error::Io(_) | Error::Json(_) => 1,
        }
    }
}

pub(crate) type Result<T = ()> = std::result::Result<T, Error>;
