use std::io;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("invalid update key: {0}")]
    Key(String),

    #[error("invalid update manifest: {0}")]
    Manifest(String),

    #[error("the update manifest is not signed by a trusted key")]
    Untrusted,

    #[error("invalid version: {0}")]
    Version(#[from] semver::Error),

    #[error("invalid update URL: {0}")]
    Url(#[from] url::ParseError),

    #[error("could not download {url}: {message}")]
    Http { url: String, message: String },

    #[error("the download does not match the signed manifest: {0}")]
    Mismatch(String),

    #[error("this copy of the app cannot update itself: {0}")]
    Unsupported(String),

    #[error("{0}")]
    Install(String),

    #[error(transparent)]
    Io(#[from] io::Error),
}
