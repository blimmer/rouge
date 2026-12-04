use crate::error::{Result, ensure};
use crate::packager::Build;
use crate::platform::desktop::{self, Desktop, desktop_options};
use crate::platform::{GitHubReleases, Platform};
use crate::workflow::{Ci, ci_options};
use crate::{RougePublish, Target};
use framer::github::{Job, Step};
use std::path::Path;
use xshell::cmd;

const TRIPLE: &str = "x86_64-unknown-linux-gnu";
const RUNNER: &str = "ubuntu-24.04";
#[derive(Clone, Debug)]
pub struct Linux {
    apt_packages: Vec<String>,
    desktop: Desktop,
    ci: Ci,
}

impl Linux {
    pub fn new(_destination: GitHubReleases) -> Self {
        Self {
            apt_packages: vec!["libfontconfig1-dev".into()],
            desktop: Desktop::default(),
            ci: Ci::default(),
        }
    }

    pub fn apt_packages<T: Into<String>>(mut self, packages: impl IntoIterator<Item = T>) -> Self {
        self.apt_packages
            .extend(packages.into_iter().map(Into::into));
        self
    }

    fn install(&self) -> Step {
        Step::run(format!(
            "sudo apt-get update && sudo apt-get install -y {}",
            self.apt_packages.join(" ")
        ))
    }
}

impl From<GitHubReleases> for Linux {
    fn from(destination: GitHubReleases) -> Self {
        Self::new(destination)
    }
}

ci_options!(Linux);
desktop_options!(Linux);

impl Platform for Linux {
    fn target(&self) -> Target {
        Target::Linux
    }

    fn desktop(&self) -> Option<&Desktop> {
        Some(&self.desktop)
    }

    fn job(&self, config: &RougePublish) -> Job {
        let updates = config.updates.as_ref();
        desktop::job(
            self.target(),
            &self.ci,
            RUNNER,
            [self.install()],
            &[],
            updates,
        )
    }

    fn dist_job(&self, config: &RougePublish) -> Option<Job> {
        self.desktop.dist_tag.as_ref().map(|_| {
            desktop::dist_job(
                self.target(),
                &self.ci,
                RUNNER,
                [self.install()],
                &[],
                config.updates.as_ref(),
            )
        })
    }

    fn updates_job(&self, config: &RougePublish) -> Option<Job> {
        let updates = config.updates.as_ref()?;
        self.desktop
            .dist_tag
            .as_ref()
            .map(|_| desktop::updates_job(self.target(), &self.ci, RUNNER, updates))
    }

    fn validate(&self, config: &RougePublish) -> Result<(), String> {
        self.desktop.validate(config)?;
        let named = |package: &&String| {
            !package.is_empty()
                && package
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".+-:".contains(&c))
        };
        match self.apt_packages.iter().find(|package| !named(package)) {
            Some(package) => Err(format!("`{package}` is not an apt package name")),
            None => Ok(()),
        }
    }

    fn doctor(&self, _build: &Build) -> Result<()> {
        ensure(
            cfg!(all(target_os = "linux", target_arch = "x86_64")),
            "Use an x86-64 Linux host",
        )
    }

    fn build(&self, build: &Build) -> Result<()> {
        self.doctor(build)?;
        let stem = archive_stem(build);
        let staging = build.out.join(&stem);

        stage_release(build, &staging)?;
        archive_release(build, &stem, &staging)?;
        if build.publishing() {
            desktop::record(build, &format!("{stem}.tar.gz"))?;
        }
        Ok(())
    }

    fn stage(&self, build: &Build) -> Result<()> {
        desktop::stage(build, &self.desktop, &archive_name(build))
    }

    fn publish(&self, build: &Build) -> Result<()> {
        desktop::publish(build, &archive_name(build))
    }

    fn announce(&self, build: &Build) -> Result<()> {
        desktop::announce(build, &self.desktop, &archive_name(build))
    }
}

fn archive_name(build: &Build) -> String {
    format!("{}.tar.gz", archive_stem(build))
}

fn archive_stem(build: &Build) -> String {
    format!("{}-{}-linux-x86_64", build.app.target, build.app.version)
}

fn stage_release(build: &Build, staging: &Path) -> Result<()> {
    let sh = &build.sh;
    let binary = &build.app.target;
    build.copy(
        build.compile(TRIPLE, true)?.join(binary),
        staging.join(binary),
    )?;
    sh.write_file(
        staging.join("README.txt"),
        format!(
            "Launch ./{binary}. Requires a graphical Wayland or X11 session, a working GPU driver, and Fontconfig.\n"
        ),
    )?;
    Ok(())
}

fn archive_release(build: &Build, stem: &str, staging: &Path) -> Result<()> {
    let (sh, out) = (&build.sh, &build.out);
    cmd!(sh, "tar -C {out} -czf {staging}.tar.gz {stem}").run()?;
    Ok(sh.remove_path(staging)?)
}
