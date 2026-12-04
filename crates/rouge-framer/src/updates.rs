use crate::error::{PublishError, Result, ensure, invalid};
use crate::packager::{Build, Channel, Target};
use crate::secrets::{UPDATE, secret};
use framer::github::{Job, Step};
use rouge_update::{Artifact, Manifest, PublicKey, SecretKey, Url};
use std::env;
use std::fs::{metadata, read_to_string};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use tempfile::tempdir;
use xshell::cmd;

const GITHUB: &str = "https://github.com/";
const UPDATES_DIR: &str = ".rouge/out/updates";

#[derive(Clone, Debug)]
enum Host {
    GitHub,
    Hosted(String),
}

#[derive(Clone, Debug)]
pub struct Updates {
    host: Host,
    keys: Vec<String>,
    upload: Vec<Step>,
    permissions: Vec<(String, String)>,
}

impl Updates {
    pub fn github(public_key: impl Into<String>) -> Self {
        Self::new(Host::GitHub, public_key)
    }

    pub fn hosted(base_url: impl Into<String>, public_key: impl Into<String>) -> Self {
        let base = base_url.into().trim_end_matches('/').to_owned();
        Self::new(Host::Hosted(base), public_key)
    }

    fn new(host: Host, public_key: impl Into<String>) -> Self {
        Self {
            host,
            keys: vec![public_key.into()],
            upload: Vec::new(),
            permissions: Vec::new(),
        }
    }

    pub fn trust(mut self, public_key: impl Into<String>) -> Self {
        self.keys.push(public_key.into());
        self
    }

    pub fn upload(mut self, step: Step) -> Self {
        self.upload.push(step);
        self
    }

    pub fn permission(mut self, scope: impl Into<String>, access: impl Into<String>) -> Self {
        self.permissions.push((scope.into(), access.into()));
        self
    }

    pub(crate) fn upload_steps(&self) -> &[Step] {
        &self.upload
    }

    pub(crate) fn grant(&self, job: Job) -> Job {
        self.permissions
            .iter()
            .fold(job, |job, (scope, access)| job.permission(scope, access))
    }

    pub(crate) fn contents(&self) -> &'static str {
        match self.host {
            Host::GitHub => "write",
            Host::Hosted(_) => "read",
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        self.trusted().map_err(|error| error.to_string())?;
        if let Host::Hosted(base) = &self.host {
            let url =
                Url::parse(base).map_err(|error| format!("`{base}` is not a URL: {error}"))?;
            if url.scheme() != "https" {
                return Err(format!("serve updates over https, not `{base}`"));
            }
        }
        if matches!(self.host, Host::GitHub) && !self.upload.is_empty() {
            return Err(
                "GitHub-hosted updates upload themselves; use Updates::hosted to run upload steps"
                    .into(),
            );
        }
        if self.upload.is_empty() && !self.permissions.is_empty() {
            return Err(
                "Updates::permission is for upload steps; add one with .upload(...)".into(),
            );
        }
        Ok(())
    }

    pub(crate) fn feed(&self, build: &Build) -> Result<String> {
        let file = manifest_name(build);
        match &self.host {
            Host::GitHub => release_url(build, &updates_tag(build), &file),
            Host::Hosted(base) => Ok(format!("{base}/{file}")),
        }
    }

    pub(crate) fn keys(&self) -> Result<String> {
        Ok(self
            .trusted()?
            .iter()
            .map(PublicKey::to_string)
            .collect::<Vec<_>>()
            .join(","))
    }

    pub(crate) fn publish(
        &self,
        build: &Build,
        package: &str,
        sha256: &str,
        tag: &str,
        head: &str,
        create: impl FnOnce(&Path) -> Result<String>,
    ) -> Result<String> {
        let file = build.out.join(package);
        let (signed, artifact) = self.sign(build, package, sha256, tag)?;
        let manifest = self.stage(build, &file, &artifact, signed)?;
        let link = match create(&manifest) {
            Ok(link) => link,
            Err(_) => self.resume(build, tag, head, package)?,
        };
        self.share(build)?;
        Ok(link)
    }

    pub(crate) fn sign_for_dist(
        &self,
        build: &Build,
        package: &str,
        sha256: &str,
        tag: &str,
    ) -> Result<(String, String)> {
        let (signed, _) = self.sign(build, package, sha256, tag)?;
        Ok((manifest_name(build), signed))
    }

    pub(crate) fn announce(
        &self,
        build: &Build,
        tag: &str,
        head: &str,
        package: &str,
    ) -> Result<String> {
        let link = self.resume(build, tag, head, package)?;
        self.share(build)?;
        Ok(link)
    }

    fn sign(
        &self,
        build: &Build,
        package: &str,
        sha256: &str,
        tag: &str,
    ) -> Result<(String, Artifact)> {
        let signing = signing_keys()?;
        let trusted = self.trusted()?;
        ensure(
            signing
                .iter()
                .any(|key| trusted.contains(&key.public_key())),
            format!("{UPDATE} does not match any public key in Updates"),
        )?;
        let artifact = Artifact {
            size: metadata(build.out.join(package))?.len(),
            sha256: sha256.to_owned(),
            url: self.artifact_url(build, tag, package, sha256)?,
        };
        let mut manifest = manifest(build)?;
        manifest
            .artifacts
            .insert(target_name(build).into(), artifact.clone());
        Ok((manifest.sign(&signing)?, artifact))
    }

    fn share(&self, build: &Build) -> Result<()> {
        match self.host {
            Host::GitHub => upload_to_github(build, &feed_file(build)),
            Host::Hosted(_) => Ok(()),
        }
    }

    fn artifact_url(&self, build: &Build, tag: &str, file: &str, digest: &str) -> Result<String> {
        match self.host {
            Host::GitHub => release_url(build, tag, file),
            Host::Hosted(_) => Ok(format!("artifacts/{digest}/{file}")),
        }
    }

    fn stage(
        &self,
        build: &Build,
        package: &Path,
        artifact: &Artifact,
        signed: String,
    ) -> Result<PathBuf> {
        let sh = &build.sh;
        let dir = build.root.join(UPDATES_DIR);
        sh.remove_path(&dir)?;
        sh.create_dir(&dir)?;
        if matches!(self.host, Host::Hosted(_)) {
            build.copy(package, dir.join(&artifact.url))?;
        }
        let manifest = feed_file(build);
        sh.write_file(&manifest, signed)?;
        Ok(manifest)
    }

    fn resume(&self, build: &Build, tag: &str, head: &str, package: &str) -> Result<String> {
        let sh = &build.sh;
        let commit = format!("repos/{{owner}}/{{repo}}/commits/{tag}");
        ensure(
            cmd!(sh, "gh api {commit} --jq .sha").read()? == head,
            format!("existing release {tag} belongs to a different commit"),
        )?;
        let scratch = tempdir()?;
        let dir = scratch.path();
        let name = manifest_name(build);
        let checksums = format!("{package}.sha256");
        cmd!(sh, "gh release download {tag} --dir {dir} --pattern {name} --pattern {package} --pattern {checksums}").run()?;
        let signed = read_to_string(dir.join(&name))?;
        let manifest = Manifest::verify(signed.as_bytes(), &self.trusted()?)?;
        let checksum = {
            let _dir = sh.push_dir(dir);
            cmd!(sh, "shasum -a 256 -- {package}").read()?
        };
        let artifact = manifest
            .artifacts
            .get(target_name(build))
            .filter(|artifact| {
                manifest.app == build.app.id
                    && manifest.channel == build.channel.to_string()
                    && manifest.version == build.app.version
                    && checksum.split_whitespace().next() == Some(&artifact.sha256)
                    && read_to_string(dir.join(&checksums))
                        .is_ok_and(|file| file.trim_end() == checksum)
                    && metadata(dir.join(package)).is_ok_and(|file| file.len() == artifact.size)
                    && self
                        .artifact_url(build, tag, package, &artifact.sha256)
                        .is_ok_and(|url| url == artifact.url)
            })
            .ok_or_else(|| {
                PublishError::Invalid(
                    "existing release does not match this build and its signed manifest".into(),
                )
            })?;
        self.stage(build, &dir.join(package), artifact, signed)?;
        Ok(cmd!(sh, "gh release view {tag} --json url --jq .url").read()?)
    }

    fn trusted(&self) -> Result<Vec<PublicKey>> {
        self.keys
            .iter()
            .map(|key| {
                PublicKey::from_str(key).or_else(|_| {
                    invalid(format!("`{key}` is not an update public key; use the .pub file written by ssh-keygen -t ed25519"))
                })
            })
            .collect()
    }
}

fn target_name(build: &Build) -> &'static str {
    match build.target {
        Target::Macos => "macos-aarch64",
        Target::Linux => "linux-x86_64",
        _ => unreachable!(),
    }
}

fn manifest(build: &Build) -> Result<Manifest> {
    Ok(Manifest {
        notes: optional("ROUGE_UPDATE_NOTES"),
        rollout: parsed("ROUGE_UPDATE_ROLLOUT", "between 0 and 1")?,
        minimum_version: parsed("ROUGE_UPDATE_MINIMUM_VERSION", "a version such as 1.2.0")?,
        ..Manifest::new(
            &build.app.id,
            build.channel.to_string(),
            build.app.version.clone(),
        )
    })
}

fn parsed<T: FromStr>(name: &str, hint: &str) -> Result<Option<T>> {
    optional(name)
        .map(|value| {
            value
                .parse()
                .or_else(|_| invalid(format!("{name} must be {hint}, not `{value}`")))
        })
        .transpose()
}

fn signing_keys() -> Result<Vec<SecretKey>> {
    secret(UPDATE)?
        .split_inclusive("-----END OPENSSH PRIVATE KEY-----")
        .filter(|key| !key.trim().is_empty())
        .map(|key| SecretKey::from_str(key).or_else(|error| invalid(format!("{UPDATE}: {error}"))))
        .collect()
}

fn optional(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn upload_to_github(build: &Build, file: &Path) -> Result<()> {
    let sh = &build.sh;
    let tag = updates_tag(build);
    let exists = cmd!(sh, "gh release view {tag}")
        .quiet()
        .ignore_stdout()
        .ignore_stderr()
        .run()
        .is_ok();
    if !exists {
        let notes = format!("Update manifests for {}", build.app.package);
        if let Err(error) = cmd!(
            sh,
            "gh release create {tag} --title {tag} --notes {notes} --latest=false"
        )
        .run()
            && cmd!(sh, "gh release view {tag}")
                .quiet()
                .ignore_stdout()
                .run()
                .is_err()
        {
            return Err(error.into());
        }
    }
    cmd!(sh, "gh release upload {tag} {file} --clobber").run()?;
    Ok(())
}

fn feed_file(build: &Build) -> PathBuf {
    build.root.join(UPDATES_DIR).join(manifest_name(build))
}

fn manifest_name(build: &Build) -> String {
    let channel = match build.channel {
        Channel::Preview => "preview",
        _ => "production",
    };
    format!("{}-{channel}.json", build.target)
}

fn updates_tag(build: &Build) -> String {
    format!("{}-updates", build.app.package)
}

fn release_url(build: &Build, tag: &str, file: &str) -> Result<String> {
    let repository = repository(build)?;
    Ok(format!(
        "{GITHUB}{repository}/releases/download/{tag}/{file}"
    ))
}

fn repository(build: &Build) -> Result<String> {
    let repository = build.app.repository.as_deref().unwrap_or_default();
    let path = repository
        .strip_prefix(GITHUB)
        .map(|path| path.trim_end_matches('/').trim_end_matches(".git"))
        .filter(|path| {
            let parts: Vec<_> = path.split('/').collect();
            parts.len() == 2 && parts.iter().all(|part| !part.is_empty())
        });
    match path {
        Some(path) => Ok(path.to_owned()),
        None => invalid(format!(
            "Set `repository` in {}'s Cargo.toml to its https://github.com/OWNER/REPO URL so apps can find GitHub-hosted updates",
            build.app.package
        )),
    }
}
