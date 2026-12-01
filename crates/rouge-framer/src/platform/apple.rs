use crate::error::{Result, ensure};
use crate::packager::{Build, need};
use crate::platform::pinned;
use crate::secrets::{self, APPLE, APPLE_API, secret};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use xshell::cmd;

const RCODESIGN_RELEASE: [&str; 6] = [
    "--pkg-url",
    "{ repo }/releases/download/apple-codesign/{ version }/apple-codesign-{ version }-macos-universal.tar.gz",
    "--pkg-fmt",
    "tgz",
    "--bin-dir",
    "apple-codesign-{ version }-macos-universal/{ bin }",
];

#[derive(Clone, Debug)]
pub struct AppleToolchain {
    pub(crate) rcodesign: String,
}

impl Default for AppleToolchain {
    fn default() -> Self {
        Self::new()
    }
}

impl AppleToolchain {
    pub fn new() -> Self {
        Self {
            rcodesign: "0.29.0".into(),
        }
    }

    pub fn rcodesign(mut self, version: impl Into<String>) -> Self {
        self.rcodesign = version.into();
        self
    }

    pub(crate) fn signer(&self, build: &Build) -> Result<PathBuf> {
        build.tool(
            "rcodesign",
            "apple-codesign",
            &self.rcodesign,
            &RCODESIGN_RELEASE,
        )
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if pinned(&self.rcodesign) {
            Ok(())
        } else {
            Err(format!("`{}` is not a tool version", self.rcodesign))
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Bundle {
    pub(crate) info: Vec<(String, Value)>,
    pub(crate) entitlements: Vec<(String, Value)>,
    pub(crate) toolchain: AppleToolchain,
}

macro_rules! bundle_options {
    ($platform:ty) => {
        impl $platform {
            pub fn info(
                mut self,
                key: impl Into<String>,
                value: impl Into<serde_json::Value>,
            ) -> Self {
                self.bundle.info.push((key.into(), value.into()));
                self
            }

            pub fn entitlement(
                mut self,
                key: impl Into<String>,
                value: impl Into<serde_json::Value>,
            ) -> Self {
                self.bundle.entitlements.push((key.into(), value.into()));
                self
            }

            pub fn toolchain(mut self, toolchain: crate::AppleToolchain) -> Self {
                self.bundle.toolchain = toolchain;
                self
            }
        }
    };
}
pub(crate) use bundle_options;

pub(crate) fn extend(values: &mut Value, entries: &[(String, Value)]) {
    for (key, value) in entries {
        values[key.as_str()] = value.clone();
    }
}

pub(crate) struct ApiKey {
    pub(crate) file: PathBuf,
    pub(crate) id: String,
    pub(crate) issuer: String,
}

impl ApiKey {
    pub(crate) fn xcode_auth(&self) -> [&OsStr; 7] {
        [
            OsStr::new("-allowProvisioningUpdates"),
            OsStr::new("-authenticationKeyPath"),
            self.file.as_os_str(),
            OsStr::new("-authenticationKeyID"),
            OsStr::new(&self.id),
            OsStr::new("-authenticationKeyIssuerID"),
            OsStr::new(&self.issuer),
        ]
    }
}

pub(crate) fn doctor(build: &Build) -> Result<()> {
    ensure(cfg!(target_os = "macos"), "Use macOS with Xcode selected")?;
    need("xcrun")?;
    if build.publishing() {
        secrets::require(APPLE)?;
    }
    Ok(())
}

pub(crate) fn info(build: &Build) -> Value {
    let (app, version) = (&build.app, &build.app.version);
    json!({
        "CFBundleIdentifier": app.id,
        "CFBundleDisplayName": app.name,
        "CFBundleName": app.name,
        "CFBundleExecutable": app.target,
        "CFBundlePackageType": "APPL",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleShortVersionString": format!("{}.{}.{}", version.major, version.minor, version.patch),
        "CFBundleVersion": build.number.to_string(),
    })
}

pub(crate) fn sign(
    build: &Build,
    scratch: &Path,
    rcodesign: &Path,
    flags: &[&Path],
    path: &Path,
) -> Result<()> {
    let sh = &build.sh;
    let certificate = scratch.join("certificate.p12");
    let password = scratch.join("certificate.password");
    secrets::write(&certificate, secrets::decoded(APPLE[0])?)?;
    secrets::write(&password, secret(APPLE[1])?)?;
    cmd!(
        sh,
        "{rcodesign} sign --p12-file {certificate} --p12-password-file {password} {flags...} {path}"
    )
    .run()?;
    cmd!(sh, "codesign --verify --strict {path}").run()?;
    Ok(())
}

pub(crate) fn api_key(build: &Build, scratch: &Path) -> Result<ApiKey> {
    secrets::require(APPLE_API)?;
    let id = secret("APPLE_KEY_ID")?;
    ensure(
        id.bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()),
        "Invalid APPLE_KEY_ID",
    )?;
    let directory = scratch.join("private_keys");
    let file = directory.join(format!("AuthKey_{id}.p8"));
    let contents = secret("APPLE_API_KEY")?;
    build.sh.create_dir(&directory)?;
    secrets::write(&file, format!("{contents}\n"))?;
    Ok(ApiKey {
        file,
        id,
        issuer: secret("APPLE_ISSUER_ID")?,
    })
}
