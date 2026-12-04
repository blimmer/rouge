use crate::app::App;
use crate::error::{Result, ensure, invalid};
use crate::updates::Updates;
use crate::{RougePublish, secrets};
use clap::ValueEnum;
use std::env;
use std::fmt::{self, Display, Formatter};
use std::path::{self, Path, PathBuf};
use xshell::{Cmd, Shell, cmd};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Action {
    Setup,
    Doctor,
    Build,
    Run,
    Stage,
    Publish,
    Announce,
    Link,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Target {
    Web,
    Linux,
    Macos,
    Ios,
    Android,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, ValueEnum)]
pub enum Channel {
    #[default]
    Check,
    Preview,
    Production,
}

impl Target {
    pub(crate) fn mobile(self) -> bool {
        matches!(self, Self::Ios | Self::Android)
    }
}

impl Display for Target {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&format!("{self:?}").to_lowercase())
    }
}

impl Display for Channel {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&format!("{self:?}").to_lowercase())
    }
}

#[derive(Clone, Debug)]
pub struct Packager {
    config: RougePublish,
    root: PathBuf,
    channel: Channel,
    build_number: u32,
    device: Option<String>,
}

pub(crate) struct Build {
    pub(crate) sh: Shell,
    pub(crate) app: App,
    pub(crate) target: Target,
    pub(crate) channel: Channel,
    pub(crate) number: u32,
    pub(crate) root: PathBuf,
    pub(crate) out: PathBuf,
    pub(crate) cargo_target: PathBuf,
    pub(crate) updates: Option<Updates>,
}

impl Packager {
    pub fn new(config: RougePublish, root: impl Into<PathBuf>) -> Self {
        Self {
            config,
            root: root.into(),
            channel: Channel::default(),
            build_number: 1,
            device: None,
        }
    }

    pub fn channel(mut self, channel: Channel) -> Self {
        self.channel = channel;
        self
    }

    pub fn build_number(mut self, build_number: u32) -> Self {
        self.build_number = build_number;
        self
    }

    pub fn device(mut self, device: impl Into<String>) -> Self {
        self.device = Some(device.into());
        self
    }

    pub fn run(&self, action: Action, target: Target) -> Result<()> {
        self.config.validate()?;
        let local = action == Action::Run;
        ensure(
            !local || target.mobile(),
            "run is only supported for iOS and Android",
        )?;
        let Some(platform) = self.config.platform(target) else {
            return invalid(format!(
                "{target} is not enabled; add it to RougePublish in .framer/src/main.rs"
            ));
        };
        ensure(
            !matches!(action, Action::Stage | Action::Publish | Action::Announce)
                || self.channel != Channel::Check,
            "Set ROUGE_CHANNEL to preview or production before publishing",
        )?;
        let build = self.prepare(target, local)?;
        match action {
            Action::Setup => platform.setup(&build),
            Action::Doctor => platform.doctor(&build),
            Action::Stage => platform.stage(&build),
            Action::Publish => platform.publish(&build),
            Action::Announce => platform.announce(&build),
            Action::Link => platform.link(&build),
            Action::Run => platform.run_local(&build, self.device.as_deref()),
            Action::Build => {
                build.sh.remove_path(&build.out)?;
                build.sh.create_dir(&build.out)?;
                platform.build(&build)?;
                println!("Packages: {}", build.out.display());
                Ok(())
            }
        }
    }

    fn prepare(&self, target: Target, local: bool) -> Result<Build> {
        let sh = Shell::new()?;
        let root = path::absolute(sh.current_dir().join(&self.root)).unwrap_or(self.root.clone());
        sh.change_dir(&root);
        let out = root.join(".rouge/out");
        Ok(Build {
            sh,
            app: App::resolve(&self.config, &root, target)?,
            target,
            channel: if local { Channel::Check } else { self.channel },
            number: if local { 1 } else { self.build_number },
            cargo_target: env::var_os("CARGO_TARGET_DIR")
                .map_or_else(|| out.join("cargo"), PathBuf::from),
            out: if local && target == Target::Ios {
                out.join("ios-sim")
            } else {
                out.join(target.to_string())
            },
            root,
            updates: self.config.updates.clone(),
        })
    }
}

impl Build {
    pub(crate) fn publishing(&self) -> bool {
        self.channel != Channel::Check
    }

    pub(crate) fn updating(&self) -> Option<&Updates> {
        let desktop = matches!(self.target, Target::Linux | Target::Macos);
        self.updates
            .as_ref()
            .filter(|_| desktop && self.publishing())
    }

    pub(crate) fn isolated<'a>(&self, command: Cmd<'a>) -> Cmd<'a> {
        secrets::all()
            .fold(command, Cmd::env_remove)
            .env("CARGO_TARGET_DIR", &self.cargo_target)
    }

    pub(crate) fn compile(&self, triple: &str, release: bool) -> Result<PathBuf> {
        let (sh, package, binary) = (&self.sh, &self.app.package, &self.app.target);
        let (profile, dir) = if release {
            (Some("--release"), "release")
        } else {
            (None, "debug")
        };
        let mut command = self.isolated(cmd!(
            sh,
            "cargo build --locked {profile...} --package {package} --bin {binary} --target {triple}"
        ));
        if let Some(updates) = self.updating() {
            command = command
                .env("ROUGE_UPDATE_APP", &self.app.id)
                .env("ROUGE_UPDATE_CHANNEL", self.channel.to_string())
                .env("ROUGE_UPDATE_FEED", updates.feed(self)?)
                .env("ROUGE_UPDATE_KEYS", updates.keys()?);
        }
        command.run()?;
        Ok(self.cargo_target.join(triple).join(dir))
    }

    pub(crate) fn tool(
        &self,
        binary: &str,
        package: &str,
        version: &str,
        release: &[&str],
    ) -> Result<PathBuf> {
        let sh = &self.sh;
        let found = self
            .isolated(cmd!(sh, "{binary} --version"))
            .quiet()
            .ignore_stderr()
            .read();
        if found.is_ok_and(|found| found.ends_with(&format!(" {version}"))) {
            return Ok(binary.into());
        }
        let tools = self
            .root
            .join(format!(".rouge/out/tools/{package}-{version}"));
        let installed = tools.join("bin").join(binary);
        if !installed.is_file() {
            self.install(package, version, Some(&tools), release)?;
        }
        Ok(installed)
    }

    pub(crate) fn install(
        &self,
        package: &str,
        version: &str,
        root: Option<&Path>,
        release: &[&str],
    ) -> Result<()> {
        let sh = &self.sh;
        let root = root
            .into_iter()
            .flat_map(|root| [Path::new("--root"), root]);
        let binstall = self
            .isolated(cmd!(sh, "cargo binstall -V"))
            .quiet()
            .ignore_stdout()
            .ignore_stderr()
            .run()
            .is_ok();
        let install = if binstall {
            cmd!(
                sh,
                "cargo binstall --no-confirm --locked --strategies crate-meta-data,compile --version ={version} {root...} {release...} {package}"
            )
        } else {
            cmd!(
                sh,
                "cargo install --locked --version ={version} {root...} {package}"
            )
        };
        self.isolated(install).run()?;
        Ok(())
    }

    pub(crate) fn copy(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        if let Some(parent) = to.as_ref().parent() {
            self.sh.create_dir(parent)?;
        }
        Ok(self.sh.copy_file(from, to)?)
    }

    pub(crate) fn summarize_mobile(&self, status: &str) -> Result<()> {
        let sh = &self.sh;
        let commit = self
            .isolated(cmd!(sh, "git rev-parse --verify HEAD"))
            .quiet()
            .read()
            .unwrap_or_else(|_| "unknown".into());
        let (id, version, number) = (&self.app.id, &self.app.version, self.number);
        self.summarize(&format!(
            "`{id}` · version `{version}` · build `{number}` · checkout `{commit}` — {status}"
        ))
    }

    pub(crate) fn summarize(&self, line: &str) -> Result<()> {
        println!("{line}");
        let Some(summary) = env::var_os("GITHUB_STEP_SUMMARY") else {
            return Ok(());
        };
        let existing = self.sh.read_file(&summary).unwrap_or_default();
        Ok(self.sh.write_file(summary, format!("{existing}{line}\n"))?)
    }
}

pub(crate) fn need(program: &str) -> Result<()> {
    let found = env::var_os("PATH")
        .is_some_and(|paths| env::split_paths(&paths).any(|dir| dir.join(program).is_file()));
    ensure(found, format!("Install {program} and put it on PATH"))
}
