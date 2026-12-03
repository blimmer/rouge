use rouge_update::testing::{FeedServer, sha256};
use rouge_update::{Download, Installer, Staged, UpdateError};
use std::env::{current_exe, var_os};
use std::error::Error;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};
use tempfile::{TempDir, tempdir};

type TestResult = Result<(), Box<dyn Error>>;

const ARCHIVE: &str = "App-2.0.0-linux-x86_64.tar.gz";

#[test]
fn replaces_the_binary_with_the_verified_update() -> TestResult {
    let (dir, app) = installed()?;
    let update = stage(&app, &archive("App")?)??;
    assert_eq!(fs::read(&app)?, b"old");
    assert_eq!(staging(dir.path()).len(), 1);

    update.install(false)?;
    assert_eq!(fs::read(&app)?, b"new");
    assert_ne!(fs::metadata(&app)?.permissions().mode() & 0o100, 0);
    assert_eq!(staging(dir.path()), Vec::<String>::new());
    Ok(())
}

#[test]
fn staging_a_second_update_does_not_invalidate_the_first() -> TestResult {
    let (dir, app) = installed()?;
    let bytes = archive("App")?;
    let first = stage(&app, &bytes)??;
    let other = stage(&app, &bytes)??;
    Installer::new(&app)?.discard_abandoned()?;
    assert_eq!(staging(dir.path()).len(), 2);
    drop(other);
    first.install(false)?;
    assert_eq!(fs::read(&app)?, b"new");
    Ok(())
}

#[test]
fn leaves_the_app_alone_when_the_download_is_wrong() -> TestResult {
    let (dir, app) = installed()?;
    assert!(matches!(
        stage_signed(&app, &archive("App")?, &sha256(b"signed"))?,
        Err(UpdateError::Mismatch(_))
    ));
    assert!(matches!(
        stage(&app, &archive("Other")?)?,
        Err(UpdateError::Install(_))
    ));
    assert_eq!(fs::read(&app)?, b"old");
    assert_eq!(staging(dir.path()), Vec::<String>::new());
    Ok(())
}

#[test]
fn discards_an_update_that_was_never_installed() -> TestResult {
    let (dir, app) = installed()?;
    drop(stage(&app, &archive("App")?)??);

    assert_eq!(staging(dir.path()), Vec::<String>::new());
    assert_eq!(fs::read(&app)?, b"old");
    Ok(())
}

#[test]
fn will_not_update_a_translocated_bundle() {
    assert!(matches!(
        Installer::new("/private/var/folders/xy/AppTranslocation/1234/d/App.app"),
        Err(UpdateError::Unsupported(_))
    ));
}

#[test]
fn reclaims_the_stage_of_an_exited_process() -> TestResult {
    const CHILD: &str = "ROUGE_TEST_ABANDON_STAGE";
    if let Some(app) = var_os(CHILD) {
        let _staged = stage(Path::new(&app), &archive("App")?)??;
        exit(0);
    }
    let (dir, app) = installed()?;
    let status = Command::new(current_exe()?)
        .args([
            "--exact",
            "install_test::reclaims_the_stage_of_an_exited_process",
        ])
        .env(CHILD, &app)
        .status()?;
    assert!(status.success());
    assert_eq!(staging(dir.path()).len(), 1);
    Installer::new(app)?.discard_abandoned()?;
    assert_eq!(staging(dir.path()), Vec::<String>::new());
    Ok(())
}

#[test]
fn cannot_offer_an_install_without_a_writable_parent() -> TestResult {
    let (dir, app) = installed()?;
    fs::set_permissions(dir.path(), Permissions::from_mode(0o555))?;
    if fs::File::create(dir.path().join("probe")).is_err() {
        assert!(matches!(
            Installer::new(app),
            Err(UpdateError::Unsupported(_))
        ));
    }
    fs::set_permissions(dir.path(), Permissions::from_mode(0o755))?;
    Ok(())
}

fn installed() -> Result<(TempDir, PathBuf), Box<dyn Error>> {
    let dir = tempdir()?;
    let app = dir.path().join("App");
    fs::write(&app, "old")?;
    Ok((dir, app))
}

fn archive(binary: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let dir = tempdir()?;
    let file = dir.path().join("App-2.0.0").join(binary);
    fs::create_dir(dir.path().join("App-2.0.0"))?;
    fs::write(&file, "new")?;
    fs::set_permissions(&file, Permissions::from_mode(0o755))?;
    let archive = dir.path().join(ARCHIVE);
    let packed = Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(dir.path())
        .arg("App-2.0.0")
        .status()?;
    assert!(packed.success());
    Ok(fs::read(archive)?)
}

fn stage(app: &Path, archive: &[u8]) -> Result<Result<Staged, UpdateError>, Box<dyn Error>> {
    stage_signed(app, archive, &sha256(archive))
}

fn stage_signed(
    app: &Path,
    archive: &[u8],
    sha256: &str,
) -> Result<Result<Staged, UpdateError>, Box<dyn Error>> {
    let server = FeedServer::start([(ARCHIVE.to_owned(), archive.to_vec())])?;
    let download = Download {
        url: server.url(ARCHIVE).parse()?,
        size: archive.len() as u64,
        sha256: sha256.into(),
    };
    Ok(Installer::new(app)?.stage(|file| download.fetch(file, |_, _| {})))
}

fn staging(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".rouge-update-"))
        .collect()
}
