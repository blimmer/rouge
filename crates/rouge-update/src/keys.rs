use crate::error::UpdateError;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use ssh_key::PrivateKey;
use ssh_key::public::{Ed25519PublicKey, KeyData, PublicKey as SshPublicKey};
use std::fmt::{self, Debug, Display, Formatter};
#[cfg(not(target_arch = "wasm32"))]
use std::io::Error as IoError;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKey(VerifyingKey);

#[derive(Clone)]
pub struct SecretKey(SigningKey);

impl PublicKey {
    pub(crate) fn verify(&self, message: &[u8], signature: &str) -> bool {
        STANDARD
            .decode(signature)
            .ok()
            .and_then(|bytes| Signature::from_slice(&bytes).ok())
            .is_some_and(|signature| self.0.verify(message, &signature).is_ok())
    }
}

impl SecretKey {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn generate() -> Result<Self, UpdateError> {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).map_err(IoError::from)?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.0.verifying_key())
    }

    pub(crate) fn sign(&self, message: &[u8]) -> String {
        STANDARD.encode(self.0.sign(message).to_bytes())
    }
}

impl Display for PublicKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let key = SshPublicKey::from(KeyData::Ed25519(Ed25519PublicKey(self.0.to_bytes())));
        f.write_str(&key.to_openssh().map_err(|_| fmt::Error)?)
    }
}

impl Debug for SecretKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

impl FromStr for PublicKey {
    type Err = UpdateError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        SshPublicKey::from_openssh(text.trim())
            .ok()
            .and_then(|key| VerifyingKey::from_bytes(&key.key_data().ed25519()?.0).ok())
            .map(Self)
            .ok_or_else(|| {
                UpdateError::Key(
                    "expected the ssh-ed25519 public key written by ssh-keygen -t ed25519".into(),
                )
            })
    }
}

impl FromStr for SecretKey {
    type Err = UpdateError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = |reason: &str| {
            UpdateError::Key(format!(
                "expected the private key file written by ssh-keygen -t ed25519 -N \"\": {reason}"
            ))
        };
        let key =
            PrivateKey::from_openssh(text.trim()).map_err(|error| invalid(&error.to_string()))?;
        let pair = key
            .key_data()
            .ed25519()
            .ok_or_else(|| invalid("it has a passphrase or is not an Ed25519 key"))?;
        Ok(Self(SigningKey::from_bytes(&pair.private.to_bytes())))
    }
}
