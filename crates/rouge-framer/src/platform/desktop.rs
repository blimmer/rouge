use crate::error::{Result, ensure, invalid};
use crate::packager::Build;
use crate::secrets::UPDATE;
use crate::updates::Updates;
use crate::workflow::{self, Ci, PUBLISHING};
use crate::{Channel, ICON_PATH, RougePublish, Target, app_id, icon_path};
use framer::github::{Job, Step};
use serde_json::json;
use std::env;
use std::path::Path;
use xshell::cmd;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GitHubReleases;

#[derive(Clone, Debug, Default)]
pub(crate) struct Desktop {
    pub(crate) id: Option<String>,
    pub(crate) icon: Option<String>,
    pub(crate) package: Option<String>,
    pub(crate) binary: Option<String>,
    pub(crate) dist_tag: Option<String>,
}

impl Desktop {
    pub(crate) fn validate(&self, _config: &RougePublish) -> Result<(), String> {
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
        match &self.dist_tag {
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

            pub fn release_with_dist(mut self, tag_prefix: impl Into<String>) -> Self {
                self.desktop.dist_tag = Some(tag_prefix.into());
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
    updates: Option<&Updates>,
) -> Job {
    let build = workflow::rouge(&format!("Package {target}"), "build", target);
    let job = ci
        .job(target, runner, 60, workflow::checkout())
        .permission("contents", "write");
    let job = updates
        .into_iter()
        .fold(job, |job, updates| updates.grant(job));
    let publish = workflow::rouge("Publish download", "publish", target)
        .condition(PUBLISHING)
        .env("GH_TOKEN", "${{ github.token }}");
    let job = setup
        .into_iter()
        .fold(job, Job::step)
        .step(workflow::secrets(build, secrets))
        .step(workflow::inspect(target, "*"))
        .step(signing(publish, updates));
    updates
        .into_iter()
        .flat_map(Updates::upload_steps)
        .cloned()
        .map(|step| step.condition(PUBLISHING))
        .fold(job, Job::step)
}

fn signing(step: Step, updates: Option<&Updates>) -> Step {
    if updates.is_none() {
        return step;
    }
    UPDATE_VARIABLES
        .into_iter()
        .fold(workflow::secrets(step, &[UPDATE]), |step, name| {
            step.env(name, format!("${{{{ vars.{name} }}}}"))
        })
}

const RECEIPT: &str = ".release.json";
const UPDATE_VARIABLES: [&str; 3] = [
    "ROUGE_UPDATE_NOTES",
    "ROUGE_UPDATE_ROLLOUT",
    "ROUGE_UPDATE_MINIMUM_VERSION",
];
const DIST: &str = "dist";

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

pub(crate) fn dist_job(
    target: Target,
    ci: &Ci,
    runner: &str,
    setup: impl IntoIterator<Item = Step>,
    secrets: &[&str],
    updates: Option<&Updates>,
) -> Job {
    let build = workflow::rouge(&format!("Package {target}"), "build", target);
    let stage = workflow::rouge("Stage download for dist", "stage", target);
    let job = ci.job(target, runner, 60, workflow::checkout());
    setup
        .into_iter()
        .fold(job, Job::step)
        .step(workflow::secrets(build, secrets))
        .step(signing(stage, updates))
        .step(workflow::dist_artifact(target))
}

pub(crate) fn updates_job(target: Target, ci: &Ci, runner: &str, updates: &Updates) -> Job {
    let announce = workflow::rouge("Publish update feed", "announce", target)
        .env("GH_TOKEN", "${{ github.token }}");
    let job = ci
        .job(target, runner, 30, workflow::checkout())
        .permission("contents", updates.contents());
    let job = updates.grant(job).step(announce);
    updates.upload_steps().iter().cloned().fold(job, Job::step)
}

pub(crate) fn stage(build: &Build, desktop: &Desktop, package: &str) -> Result<()> {
    let tag = dist_tag(build, desktop, "Stage")?;
    let checksum = verify(build, package)?;
    let signed = build
        .updating()
        .map(|updates| {
            let sha256 = checksum.split_whitespace().next().unwrap_or_default();
            updates.sign_for_dist(build, package, sha256, &tag)
        })
        .transpose()?;
    let sh = &build.sh;
    let _out = sh.push_dir(&build.out);
    sh.remove_path(DIST)?;
    sh.create_dir(DIST)?;
    sh.copy_file(package, DIST)?;
    sh.write_file(format!("{DIST}/{package}.sha256"), format!("{checksum}\n"))?;
    if let Some((name, manifest)) = signed {
        sh.write_file(format!("{DIST}/{name}"), manifest)?;
    }
    Ok(())
}

pub(crate) fn announce(build: &Build, desktop: &Desktop, package: &str) -> Result<()> {
    let tag = dist_tag(build, desktop, "Announce")?;
    let Some(updates) = build.updating() else {
        return invalid("Add .updates(...) to RougePublish to announce updates");
    };
    let sh = &build.sh;
    let head = cmd!(sh, "git rev-parse HEAD").read()?;
    let link = updates.announce(build, &tag, &head, package)?;
    build.summarize(&format!(
        "Published the {} update feed for [{tag}]({link})",
        build.target
    ))
}

fn dist_tag(build: &Build, desktop: &Desktop, action: &str) -> Result<String> {
    let Some(prefix) = &desktop.dist_tag else {
        return invalid(format!(
            "{} downloads are staged only for dist; add .release_with_dist(...)",
            build.target
        ));
    };
    let expected = format!("{prefix}{}", build.app.version);
    let tag = match (env::var("GITHUB_REF_TYPE"), env::var("GITHUB_REF_NAME")) {
        (Ok(kind), Ok(tag)) if kind == "tag" => tag,
        _ => {
            return invalid(format!(
                "{action} from the dist workflow for tag {expected}"
            ));
        }
    };
    ensure(
        tag == expected,
        format!("Tag {tag} does not match the package version; expected {expected}"),
    )?;
    Ok(tag)
}

pub(crate) fn publish(build: &Build, package: &str) -> Result<()> {
    let checksum = verify(build, package)?;
    let (sh, platform) = (&build.sh, build.target);
    let head = cmd!(sh, "git rev-parse HEAD").read()?;
    let _out = sh.push_dir(&build.out);
    let checksums = format!("{package}.sha256");
    sh.write_file(&checksums, format!("{checksum}\n"))?;
    let (tag, flags) = own_tag(build)?;
    let create = |asset: Option<&Path>| -> Result<String> {
        Ok(cmd!(sh, "gh release create {tag} --title {tag} --generate-notes --target {head} {flags...} -- {package} {checksums} {asset...}").read()?)
    };
    let link = match build.updating() {
        Some(updates) => {
            let sha256 = checksum.split_whitespace().next().unwrap_or_default();
            updates.publish(build, package, sha256, &tag, &head, |manifest| {
                create(Some(manifest))
            })?
        }
        None => create(None)?,
    };
    build.summarize(&format!("[Download the {platform} app]({link})"))
}

fn verify(build: &Build, package: &str) -> Result<String> {
    let (sh, platform) = (&build.sh, build.target);
    let head = cmd!(sh, "git rev-parse HEAD").read()?;
    let _out = sh.push_dir(&build.out);
    let rebuild = || {
        format!(
            "Run cargo rouge build {platform} --channel {} for this release first",
            build.channel
        )
    };
    let Ok(recorded) = sh.read_file(RECEIPT) else {
        return invalid(rebuild());
    };
    ensure(sh.path_exists(package), rebuild())?;
    let checksum = cmd!(sh, "shasum -a 256 -- {package}").read()?;
    ensure(recorded == receipt(build, &head, &checksum), rebuild())?;
    Ok(checksum)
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
