use crate::error::{Result, ensure, invalid};
use crate::packager::Build;
use crate::workflow::{self, Ci, PUBLISHING};
use crate::{Channel, ICON_PATH, Target, app_id, icon_path};
use framer::github::{Job, Step};
use serde_json::json;
use std::env;
use std::thread;
use std::time::{Duration, Instant};
use xshell::cmd;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GitHubReleases;

#[derive(Clone, Debug, Default)]
pub(crate) struct Desktop {
    pub(crate) id: Option<String>,
    pub(crate) icon: Option<String>,
    pub(crate) package: Option<String>,
    pub(crate) binary: Option<String>,
    pub(crate) release_tag: Option<String>,
}

impl Desktop {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(id) = &self.id
            && !app_id(id)
        {
            return Err(format!(
                "`{id}` is not a lowercase reverse-DNS app ID such as com.example.myapp"
            ));
        }
        if let Some(path) = &self.icon
            && !icon_path(path)
        {
            return Err(ICON_PATH.into());
        }
        match &self.release_tag {
            Some(prefix)
                if prefix.is_empty()
                    || !prefix
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c)) =>
            {
                Err(format!(
                    "`{prefix}` is not a release tag prefix such as my-app-v"
                ))
            }
            _ => Ok(()),
        }
    }
}

macro_rules! desktop_options {
    ($platform:ty) => {
        impl $platform {
            pub fn id(mut self, id: impl Into<String>) -> Self {
                self.desktop.id = Some(id.into());
                self
            }

            pub fn icon(mut self, path: impl Into<String>) -> Self {
                self.desktop.icon = Some(path.into());
                self
            }

            pub fn package(mut self, package: impl Into<String>) -> Self {
                self.desktop.package = Some(package.into());
                self
            }

            pub fn binary(mut self, binary: impl Into<String>) -> Self {
                self.desktop.binary = Some(binary.into());
                self
            }

            pub fn release_on_tag(mut self, prefix: impl Into<String>) -> Self {
                self.desktop.release_tag = Some(prefix.into());
                self
            }
        }
    };
}
pub(crate) use desktop_options;

pub(crate) fn job(
    target: Target,
    ci: &Ci,
    runner: &str,
    setup: impl IntoIterator<Item = Step>,
    secrets: &[&str],
) -> Job {
    let build = workflow::rouge(&format!("Package {target}"), "build", target);
    let job = ci
        .job(target, runner, 60, workflow::checkout())
        .permission("contents", "write");
    setup
        .into_iter()
        .fold(job, Job::step)
        .step(workflow::secrets(build, secrets))
        .step(workflow::inspect(target, "*"))
        .step(
            workflow::rouge("Publish download", "publish", target)
                .condition(PUBLISHING)
                .env("GH_TOKEN", "${{ github.token }}"),
        )
}

const RECEIPT: &str = ".release.json";

fn receipt(build: &Build, head: &str, checksum: &str) -> String {
    json!({
        "channel": build.channel.to_string(),
        "commit": head,
        "package": build.app.package,
        "version": build.app.version.to_string(),
        "build_number": build.number,
        "sha256sum": checksum,
    })
    .to_string()
}

pub(crate) fn record(build: &Build, package: &str) -> Result<()> {
    let sh = &build.sh;
    let head = cmd!(sh, "git rev-parse HEAD").read()?;
    let _out = sh.push_dir(&build.out);
    let checksum = cmd!(sh, "shasum -a 256 -- {package}").read()?;
    Ok(sh.write_file(RECEIPT, receipt(build, &head, &checksum))?)
}

pub(crate) fn publish(build: &Build, desktop: &Desktop, package: &str) -> Result<()> {
    let (sh, platform) = (&build.sh, build.target);
    let pushed = pushed_tag(build, desktop)?;
    let head = cmd!(sh, "git rev-parse HEAD").read()?;
    let _out = sh.push_dir(&build.out);
    let rebuild = || {
        format!(
            "Run cargo rouge build {platform} --channel {} for this release before publishing",
            build.channel
        )
    };
    let Ok(recorded) = sh.read_file(RECEIPT) else {
        return invalid(rebuild());
    };
    ensure(sh.path_exists(package), rebuild())?;
    let checksum = cmd!(sh, "shasum -a 256 -- {package}").read()?;
    ensure(recorded == receipt(build, &head, &checksum), rebuild())?;
    let checksums = format!("{package}.sha256");
    sh.write_file(&checksums, format!("{checksum}\n"))?;
    let link = if let Some(tag) = pushed {
        let link = release_link(build, &tag)?;
        cmd!(
            sh,
            "gh release upload {tag} --clobber -- {package} {checksums}"
        )
        .run()?;
        link
    } else {
        let (tag, flags) = own_tag(build)?;
        cmd!(
            sh,
            "gh release create {tag} --title {tag} --generate-notes --target {head} {flags...} -- {package} {checksums}"
        )
        .read()?
    };
    build.summarize(&format!("[Download the {platform} app]({link})"))
}

fn pushed_tag(build: &Build, desktop: &Desktop) -> Result<Option<String>> {
    let (Some(prefix), Ok(kind), Ok(tag)) = (
        &desktop.release_tag,
        env::var("GITHUB_REF_TYPE"),
        env::var("GITHUB_REF_NAME"),
    ) else {
        return Ok(None);
    };
    if kind != "tag" || build.channel != Channel::Production || !tag.starts_with(prefix.as_str()) {
        return Ok(None);
    }
    let expected = format!("{prefix}{}", build.app.version);
    ensure(
        tag == expected,
        format!("Tag {tag} does not match the package version; expected {expected}"),
    )?;
    Ok(Some(tag))
}

fn own_tag(build: &Build) -> Result<(String, Vec<&'static str>)> {
    let (package, platform) = (&build.app.package, build.target);
    if build.channel != Channel::Preview {
        return Ok((
            format!("{package}-{platform}-v{}", build.app.version),
            Vec::new(),
        ));
    }
    let (Ok(run), Ok(attempt)) = (env::var("GITHUB_RUN_ID"), env::var("GITHUB_RUN_ATTEMPT")) else {
        return invalid("Preview releases are created by the GitHub workflow");
    };
    Ok((
        format!("{package}-{platform}-preview-{run}-{attempt}"),
        vec!["--prerelease", "--latest=false"],
    ))
}

fn release_link(build: &Build, tag: &str) -> Result<String> {
    let sh = &build.sh;
    let deadline = Instant::now() + RELEASE_PATIENCE;
    loop {
        if let Ok(link) = cmd!(sh, "gh release view {tag} --json url --jq .url")
            .quiet()
            .ignore_stderr()
            .read()
        {
            return Ok(link);
        }
        ensure(
            Instant::now() < deadline,
            format!("No GitHub release for {tag} appeared; check the workflow that creates it"),
        )?;
        thread::sleep(RELEASE_POLL);
    }
}

const RELEASE_PATIENCE: Duration = Duration::from_mins(40);
const RELEASE_POLL: Duration = Duration::from_secs(20);
