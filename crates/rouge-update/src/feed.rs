use crate::error::UpdateError;
use crate::keys::PublicKey;
use crate::manifest::Manifest;
use semver::Version;
use std::env::consts::{ARCH, OS};
use url::Url;

#[derive(Clone, Debug)]
pub struct Feed {
    pub(crate) url: Url,
    app: String,
    channel: String,
    keys: Vec<PublicKey>,
    current: Version,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub notes: Option<String>,
    pub required: bool,
    pub download: Option<Download>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub url: Url,
    pub size: u64,
    pub sha256: String,
}

impl Feed {
    pub fn new(
        app: &str,
        channel: &str,
        url: &str,
        keys: impl IntoIterator<Item = PublicKey>,
        current: Version,
    ) -> Result<Self, UpdateError> {
        let keys: Vec<_> = keys.into_iter().collect();
        if keys.is_empty() {
            return Err(UpdateError::Key(
                "trust at least one public key to check for updates".into(),
            ));
        }
        Ok(Self {
            app: app.into(),
            channel: channel.into(),
            url: Url::parse(url)?,
            keys,
            current,
        })
    }

    pub fn offer(&self, signed: &[u8], bucket: Option<f64>) -> Result<Option<Offer>, UpdateError> {
        let manifest = Manifest::verify(signed, &self.keys)?;
        if manifest.app != self.app || manifest.channel != self.channel {
            return Err(UpdateError::Manifest(
                "release belongs to a different application or channel".into(),
            ));
        }
        let required = manifest
            .minimum_version
            .as_ref()
            .is_some_and(|minimum| self.current < *minimum);
        if manifest.version <= self.current {
            return Ok(None);
        }
        if !required
            && let Some(fraction) = manifest.rollout
            && fraction < 1.0
            && (fraction == 0.0
                || bucket.ok_or_else(|| {
                    UpdateError::Install("no storage for rollout assignment".into())
                })? >= fraction)
        {
            return Ok(None);
        }
        let download = manifest
            .artifacts
            .get(&current_target())
            .map(|artifact| {
                Ok::<_, UpdateError>(Download {
                    url: self.url.join(&artifact.url)?,
                    size: artifact.size,
                    sha256: artifact.sha256.clone(),
                })
            })
            .transpose()?;
        Ok(Some(Offer {
            version: manifest.version,
            notes: manifest.notes,
            required,
            download,
        }))
    }
}

pub fn current_target() -> String {
    format!("{OS}-{ARCH}")
}
