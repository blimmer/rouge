use crate::error::UpdateError;
use crate::keys::{PublicKey, SecretKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[cfg(all(
    any(feature = "http", feature = "testing"),
    not(target_arch = "wasm32")
))]
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub app: String,
    pub channel: String,
    pub version: Version,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_version: Option<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout: Option<f64>,
    #[serde(default)]
    pub artifacts: BTreeMap<String, Artifact>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    payload: String,
    signatures: Vec<String>,
}

impl Manifest {
    pub fn new(app: impl Into<String>, channel: impl Into<String>, version: Version) -> Self {
        Self {
            app: app.into(),
            channel: channel.into(),
            version,
            notes: None,
            minimum_version: None,
            rollout: None,
            artifacts: BTreeMap::new(),
        }
    }

    pub fn sign(&self, keys: &[SecretKey]) -> Result<String, UpdateError> {
        self.validate()?;
        if keys.is_empty() {
            return Err(UpdateError::Key(
                "sign the manifest with at least one key".into(),
            ));
        }
        let payload = serde_json::to_string(self).map_err(manifest_error)?;
        let signatures = keys
            .iter()
            .map(|key| key.sign(payload.as_bytes()))
            .collect();
        serde_json::to_string_pretty(&Envelope {
            payload,
            signatures,
        })
        .map_err(manifest_error)
    }

    pub fn verify(signed: &[u8], keys: &[PublicKey]) -> Result<Self, UpdateError> {
        let envelope: Envelope = serde_json::from_slice(signed).map_err(manifest_error)?;
        let trusted = envelope.signatures.iter().any(|signature| {
            keys.iter()
                .any(|key| key.verify(envelope.payload.as_bytes(), signature))
        });
        if !trusted {
            return Err(UpdateError::Untrusted);
        }
        let manifest: Self = serde_json::from_str(&envelope.payload).map_err(manifest_error)?;
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), UpdateError> {
        if self.app.trim().is_empty() || self.channel.trim().is_empty() {
            return Err(UpdateError::Manifest(
                "missing application or channel".into(),
            ));
        }
        if let Some(rollout) = self.rollout
            && !(0.0..=1.0).contains(&rollout)
        {
            return Err(UpdateError::Manifest(format!(
                "rollout {rollout} is not between 0 and 1"
            )));
        }
        for (target, artifact) in &self.artifacts {
            let hex = artifact.sha256.len() == 64
                && artifact
                    .sha256
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
            if !hex {
                return Err(UpdateError::Manifest(format!(
                    "{target} has no lowercase hex sha256"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(all(
    any(feature = "http", feature = "testing"),
    not(target_arch = "wasm32")
))]
pub(crate) fn lowercase_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

fn manifest_error(error: serde_json::Error) -> UpdateError {
    UpdateError::Manifest(error.to_string())
}
