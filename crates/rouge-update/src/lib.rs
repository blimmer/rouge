#![doc = include_str!("../README.md")]

mod error;
mod feed;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
mod http;
#[cfg(unix)]
mod install;
mod keys;
mod manifest;
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
pub mod testing;

pub use error::UpdateError;
pub use feed::{Download, Feed, Offer, current_target};
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use http::fetch_text;
#[cfg(unix)]
pub use install::{Installer, Staged};
pub use keys::{PublicKey, SecretKey};
pub use manifest::{Artifact, Manifest};
pub use semver::Version;
pub use url::Url;
