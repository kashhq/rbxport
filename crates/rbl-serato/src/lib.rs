//! A Serato library, read-only. See `docs/perform/serato-format.md` for the formats.

pub mod library;
mod record;
pub mod tags;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the Serato library is damaged: {0}")]
    Damaged(&'static str),
    #[error("the Serato tags could not be read: {0}")]
    Tags(#[from] lofty::error::LoftyError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
