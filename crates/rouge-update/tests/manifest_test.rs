use rouge_update::testing::{Release, sha256};
use rouge_update::{Artifact, Manifest, PublicKey, SecretKey, UpdateError};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn reads_the_keys_ssh_keygen_writes() -> TestResult {
    let dir = tempdir()?;
    let secret: SecretKey = ssh_keygen(&dir.path().join("key"), "")?.parse()?;
    let public: PublicKey = fs::read_to_string(dir.path().join("key.pub"))?.parse()?;
    assert_eq!(secret.public_key(), public);
    assert!(public.to_string().starts_with("ssh-ed25519 AAAA"));
    assert_eq!(public.to_string().parse::<PublicKey>()?, public);
    assert_eq!(format!("{secret:?}"), "SecretKey(..)");
    Ok(())
}

#[test]
fn rejects_keys_it_cannot_use() -> TestResult {
    let dir = tempdir()?;
    let secret = ssh_keygen(&dir.path().join("key"), "")?;
    let locked = ssh_keygen(&dir.path().join("locked"), "passphrase")?;
    let public = fs::read_to_string(dir.path().join("key.pub"))?;
    for text in [secret.as_str(), "ssh-ed25519 AAAA", "ssh-rsa AAAA"] {
        assert!(matches!(
            text.parse::<PublicKey>(),
            Err(UpdateError::Key(_))
        ));
    }
    for text in [public, locked] {
        assert!(matches!(
            text.parse::<SecretKey>(),
            Err(UpdateError::Key(_))
        ));
    }
    Ok(())
}

#[test]
fn verifies_manifests_signed_by_any_trusted_key() -> TestResult {
    let (old, new) = (SecretKey::generate()?, SecretKey::generate()?);
    let release = Release::new("1.4.0".parse()?)
        .notes("Faster startup")
        .download("linux-x86_64", "app.tar.gz", b"app");
    let manifest = Manifest::verify(&release.signed(&old)?, &[old.public_key()])?;
    assert_eq!(manifest.version, "1.4.0".parse()?);
    assert_eq!(manifest.notes.as_deref(), Some("Faster startup"));
    assert_eq!(
        manifest.artifacts.get("linux-x86_64"),
        Some(&Artifact {
            url: "app.tar.gz".into(),
            size: 3,
            sha256: sha256(b"app"),
        })
    );
    let rotating = manifest.sign(&[old.clone(), new.clone()])?;
    for trusted in [old.public_key(), new.public_key()] {
        assert_eq!(Manifest::verify(rotating.as_bytes(), &[trusted])?, manifest);
    }
    Ok(())
}

#[test]
fn rejects_manifests_it_cannot_trust() -> TestResult {
    let (key, other) = (SecretKey::generate()?, SecretKey::generate()?);
    let release = Release::new("1.4.0".parse()?);
    let tampered = String::from_utf8(release.signed(&key)?)?.replace("1.4.0", "9.9.9");
    for signed in [release.signed(&other)?, tampered.into_bytes()] {
        assert!(matches!(
            Manifest::verify(&signed, &[key.public_key()]),
            Err(UpdateError::Untrusted)
        ));
    }
    Ok(())
}

#[test]
fn refuses_to_sign_invalid_manifests() -> TestResult {
    let key = SecretKey::generate()?;
    for invalid in [
        Release::new("1.0.0".parse()?).rollout(1.5),
        Release::new("1.0.0".parse()?).advertised("linux-x86_64", "app", 1, "ABC"),
    ] {
        assert!(matches!(
            invalid.signed(&key),
            Err(UpdateError::Manifest(_))
        ));
    }
    assert!(matches!(
        Manifest::new("app", "production", "1.0.0".parse()?).sign(&[]),
        Err(UpdateError::Key(_))
    ));
    Ok(())
}

fn ssh_keygen(file: &Path, passphrase: &str) -> Result<String, Box<dyn Error>> {
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", passphrase, "-f"])
        .arg(file)
        .status()?;
    assert!(made.success());
    Ok(fs::read_to_string(file)?)
}
