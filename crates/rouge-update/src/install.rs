use crate::error::UpdateError;
use std::env::current_exe;
use std::ffi::OsString;
use std::fs::{File, Permissions, create_dir_all, read_dir, remove_dir_all};
use std::io::{Error as IoError, Result as IoResult};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::{Builder, NamedTempFile, TempDir};

const LEASE: &str = ".lease";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installer {
    target: PathBuf,
    parent: PathBuf,
    prefix: OsString,
}

#[derive(Debug)]
pub struct Staged {
    target: PathBuf,
    update: PathBuf,
    _staging: TempDir,
    _lease: File,
}

impl Installer {
    pub fn current() -> Result<Self, UpdateError> {
        Self::new(installed()?)
    }

    pub fn new(app: impl Into<PathBuf>) -> Result<Self, UpdateError> {
        let target = app.into();
        if target
            .components()
            .any(|part| part.as_os_str() == "AppTranslocation")
        {
            return Err(UpdateError::Unsupported(
                "move the app to the Applications folder to update it".into(),
            ));
        }
        let (Some(name), Some(parent)) = (target.file_name(), target.parent()) else {
            return Err(UpdateError::Unsupported(format!(
                "{} is not an installed app",
                target.display()
            )));
        };
        let mut prefix = OsString::from(".rouge-update-");
        prefix.push(name);
        prefix.push("-");
        let installer = Self {
            parent: parent.to_owned(),
            target,
            prefix,
        };
        installer.staging().map_err(|error| {
            UpdateError::Unsupported(format!(
                "cannot stage beside {}: {error}",
                installer.target.display()
            ))
        })?;
        Ok(installer)
    }

    fn staging(&self) -> IoResult<TempDir> {
        Builder::new()
            .prefix(&self.prefix)
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(&self.parent)
    }

    pub fn discard_abandoned(&self) -> Result<(), UpdateError> {
        for entry in read_dir(&self.parent)? {
            let entry = entry?;
            if !entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(self.prefix.as_encoded_bytes())
                || !entry.file_type()?.is_dir()
            {
                continue;
            }
            let path = entry.path();
            if let Ok(lease) = File::options()
                .read(true)
                .write(true)
                .open(path.join(LEASE))
                && lease.try_lock().is_ok()
            {
                remove_dir_all(path)?;
            }
        }
        Ok(())
    }

    pub fn stage(
        &self,
        fetch: impl FnOnce(&Path) -> Result<(), UpdateError>,
    ) -> Result<Staged, UpdateError> {
        let staging = self.staging()?;
        let lease = NamedTempFile::new_in(staging.path())?;
        lease.as_file().try_lock().map_err(IoError::from)?;
        let lease = lease
            .persist_noclobber(staging.path().join(LEASE))
            .map_err(|e| e.error)?;
        let download = staging.path().join(DOWNLOAD);
        fetch(&download)?;
        let unpacked = staging.path().join("unpacked");
        create_dir_all(&unpacked)?;
        Ok(Staged {
            target: self.target.clone(),
            update: unpack(&download, &unpacked, &self.target)?,
            _staging: staging,
            _lease: lease,
        })
    }
}

impl Staged {
    pub fn install(self, relaunch: bool) -> Result<(), UpdateError> {
        replace(&self.update, &self.target)?;
        if relaunch {
            launch(&self.target).spawn()?;
        }
        Ok(())
    }
}

cfg_select! {
    target_os = "macos" => {
        use rustix::fs::{CWD, RenameFlags, renameat_with};

        const DOWNLOAD: &str = "download.dmg";

        fn installed() -> Result<PathBuf, UpdateError> {
            current_exe()?
                .ancestors()
                .find(|dir| dir.extension().is_some_and(|extension| extension == "app"))
                .map(Path::to_owned)
                .ok_or_else(|| {
                    UpdateError::Unsupported("the app is not running from an .app bundle".into())
                })
        }

        fn unpack(image: &Path, unpacked: &Path, current: &Path) -> Result<PathBuf, UpdateError> {
            let volume = image.with_file_name("volume");
            create_dir_all(&volume)?;
            run(Command::new("/usr/bin/hdiutil")
                .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
                .arg(&volume)
                .arg(image))?;
            let copied = single_app(&volume).and_then(|app| {
                let update = unpacked.join(app.file_name().unwrap_or_default());
                run(Command::new("/usr/bin/ditto").arg(&app).arg(&update)).map(|()| update)
            });
            let _ = run(Command::new("/usr/bin/hdiutil").arg("detach").arg(&volume));
            let update = copied?;
            verify_signer(current, &update)?;
            Ok(update)
        }

        fn replace(update: &Path, target: &Path) -> Result<(), UpdateError> {
            renameat_with(CWD, update, CWD, target, RenameFlags::EXCHANGE).map_err(IoError::from)?;
            Ok(())
        }

        fn launch(target: &Path) -> Command {
            let mut command = Command::new("/usr/bin/open");
            command.arg("-n").arg(target);
            command
        }

        fn single_app(dir: &Path) -> Result<PathBuf, UpdateError> {
            let mut apps = read_dir(dir)?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|extension| extension == "app"));
            match (apps.next(), apps.next()) {
                (Some(app), None) => Ok(app),
                _ => Err(UpdateError::Install(
                    "the update disk image must hold exactly one .app bundle".into(),
                )),
            }
        }

        fn verify_signer(current: &Path, update: &Path) -> Result<(), UpdateError> {
            let Some(team) = team(current)? else {
                return Ok(());
            };
            run(Command::new("/usr/bin/codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(format!(
                    "-R=anchor apple generic and certificate leaf[subject.OU] = \"{team}\""
                ))
                .arg(update))
            .map_err(|_| {
                UpdateError::Mismatch("it is not signed by the same developer as this app".into())
            })
        }

        fn team(app: &Path) -> Result<Option<String>, UpdateError> {
            let output = Command::new("/usr/bin/codesign")
                .args(["-dv", "--verbose=2"])
                .arg(app)
                .output()?;
            if !output.status.success() {
                return Ok(None);
            }
            Ok(String::from_utf8_lossy(&output.stderr)
                .lines()
                .find_map(|line| line.strip_prefix("TeamIdentifier="))
                .map(str::trim)
                .filter(|team| !team.is_empty() && *team != "not set")
                .map(str::to_owned))
        }
    }
    _ => {
        use std::env::var_os;
        use std::fs::rename;

        const DOWNLOAD: &str = "download.tar.gz";

        fn installed() -> Result<PathBuf, UpdateError> {
            if !cfg!(target_os = "linux") {
                return Err(UpdateError::Unsupported(
                    "this platform cannot install updates in place".into(),
                ));
            }
            if var_os("FLATPAK_ID").is_some() || var_os("SNAP").is_some() {
                return Err(UpdateError::Unsupported(
                    "Flatpak and Snap installs are updated by their package manager".into(),
                ));
            }
            Ok(current_exe()?)
        }

        fn unpack(archive: &Path, unpacked: &Path, current: &Path) -> Result<PathBuf, UpdateError> {
            run(Command::new("tar")
                .arg("-xzf")
                .arg(archive)
                .arg("--strip-components=1")
                .arg("-C")
                .arg(unpacked))?;
            let update = unpacked.join(current.file_name().unwrap_or_default());
            if update.is_file() {
                Ok(update)
            } else {
                Err(UpdateError::Install(format!(
                    "the update archive does not hold {}",
                    current.display()
                )))
            }
        }

        fn replace(update: &Path, target: &Path) -> Result<(), UpdateError> {
            rename(update, target)?;
            Ok(())
        }

        fn launch(target: &Path) -> Command {
            Command::new(target)
        }
    }
}

fn run(command: &mut Command) -> Result<(), UpdateError> {
    let output = command.output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(UpdateError::Install(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}
