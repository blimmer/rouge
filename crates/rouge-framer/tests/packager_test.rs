#![cfg(unix)]

use framer::{DiskFs, Mode, Project};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use rouge_framer::Macos;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use rouge_framer::Updates;
use rouge_framer::{
    Action, Channel, GitHubPages, GitHubReleases, Linux, Packager, PlayInternal, PublishError,
    RougePublish, Target, TestFlight, Web,
};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use rouge_framer::{Device, Ios, Orientation};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use rouge_update::{Artifact, Manifest, PublicKey, SecretKey};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use serde_json::{Value, json};
use std::env;
use std::error::Error;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tempfile::tempdir;
use xshell::{Shell, cmd};

type Result = std::result::Result<(), Box<dyn Error>>;

#[test]
fn desktop_publishes_only_the_recorded_release() -> Result {
    in_app("desktop_publishes_only_the_recorded_release", |sh| {
        let packager = Packager::new(RougePublish::new(APP_ID).desktop(GitHubReleases), ".");
        let release = packager.clone().channel(Channel::Production);
        cmd!(sh, "git init --quiet").run()?;
        commit(sh)?;
        tool(
            sh,
            "gh",
            "printf '%s\\n' \"$@\" > \"$ROUGE_TEST_APP/upload\"",
        )?;
        sh.write_file(
            ".rouge/out/macos/app-1.0.0-macos-arm64.dmg",
            "unsigned check artifact",
        )?;
        assert!(matches!(
            release.run(Action::Publish, Target::Macos),
            Err(PublishError::Invalid(_))
        ));

        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            let target = Target::Linux;
            let archive = ".rouge/out/linux/app-1.0.0-linux-x86_64.tar.gz";
            packager.run(Action::Build, target)?;
            assert!(matches!(
                release.run(Action::Publish, target),
                Err(PublishError::Invalid(_))
            ));
            let preview = packager.channel(Channel::Preview);
            preview.run(Action::Build, target)?;
            assert!(matches!(
                release.run(Action::Publish, target),
                Err(PublishError::Invalid(_))
            ));
            release.run(Action::Build, target)?;
            sh.write_file(".rouge/out/linux/unrelated.txt", "not a release asset")?;
            release.run(Action::Publish, target)?;
            let uploaded = sh.read_file("upload")?;
            assert!(uploaded.starts_with("release\ncreate\napp-linux-v1.0.0\n"));
            assert!(uploaded.ends_with(
                "--\napp-1.0.0-linux-x86_64.tar.gz\napp-1.0.0-linux-x86_64.tar.gz.sha256\n"
            ));
            sh.remove_path("upload")?;
            fs::OpenOptions::new()
                .append(true)
                .open(archive)
                .and_then(|mut file| std::io::Write::write_all(&mut file, b"modified"))?;
            assert!(matches!(
                release.run(Action::Publish, target),
                Err(PublishError::Invalid(_))
            ));
            release.run(Action::Build, target)?;
            commit(sh)?;
            assert!(matches!(
                release.run(Action::Publish, target),
                Err(PublishError::Invalid(_))
            ));
        }
        assert!(!sh.path_exists("upload"));
        Ok(())
    })
}

#[test]
fn desktop_platforms_package_their_own_crate() -> Result {
    in_app("desktop_platforms_package_their_own_crate", |sh| {
        sh.write_file(
            "Cargo.toml",
            "[workspace]\nmembers=['desktop']\n[package]\nname='app'\nversion='1.0.0'\nedition='2024'\n[lib]\ncrate-type=['cdylib']\n",
        )?;
        sh.write_file(
            "desktop/Cargo.toml",
            "[package]\nname='desktop'\nversion='2.0.0'\nedition='2024'\n[[bin]]\nname='desktop-app'\npath='src/main.rs'\n",
        )?;
        sh.write_file("desktop/src/main.rs", "fn main() {}")?;
        sh.copy_file(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/mobile/icon.png"
            ),
            "desktop.png",
        )?;
        cmd!(sh, "cargo generate-lockfile --offline").run()?;
        let mobile = || {
            RougePublish::new(APP_ID)
                .name("App Name")
                .icon("missing-mobile-icon.png")
                .package("app")
                .binary("app")
        };

        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Packager::new(
                mobile().linux(
                    Linux::new(GitHubReleases)
                        .package("desktop")
                        .icon("desktop.png"),
                ),
                ".",
            )
            .run(Action::Build, Target::Linux)?;
            assert!(sh.path_exists(".rouge/out/linux/desktop-app-2.0.0-linux-x86_64.tar.gz"));
        }

        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            tool(
                sh,
                "hdiutil",
                r#"[ "$1 $2 $4 $5 $6 $7" = 'create -srcfolder -volname App Name -format UDZO' ]
cp -R "$3" "$ROUGE_TEST_APP/volume"
touch "$8""#,
            )?;
            Packager::new(
                mobile().macos(
                    Macos::new(GitHubReleases)
                        .package("desktop")
                        .icon("desktop.png")
                        .id("com.example.desktop"),
                ),
                ".",
            )
            .run(Action::Build, Target::Macos)?;
            assert!(sh.path_exists(".rouge/out/macos/desktop-app-2.0.0-macos-arm64.dmg"));
            let contents = sh.current_dir().join("volume/App Name.app/Contents");
            assert!(contents.join("MacOS/desktop-app").is_file());
            assert!(contents.join("Resources/AppIcon.icns").is_file());
            let info = plist::Value::from_file(contents.join("Info.plist"))?;
            let info = info
                .as_dictionary()
                .ok_or("Info.plist is not a dictionary")?;
            assert_eq!(
                info.get("CFBundleIdentifier")
                    .and_then(plist::Value::as_string),
                Some("com.example.desktop")
            );
            assert_eq!(
                info.get("NSHighResolutionCapable")
                    .and_then(plist::Value::as_boolean),
                Some(true)
            );
            assert_eq!(
                fs::read_link(sh.current_dir().join("volume/Applications"))?,
                Path::new("/Applications")
            );
        }
        Ok(())
    })
}

#[test]
fn desktop_stages_its_verified_download_for_dist() -> Result {
    in_app("desktop_stages_its_verified_download_for_dist", |sh| {
        cmd!(sh, "git init --quiet").run()?;
        commit(sh)?;
        tool(sh, "gh", "exit 1")?;
        let release = |linux: Linux| {
            Packager::new(RougePublish::new(APP_ID).linux(linux), ".").channel(Channel::Production)
        };
        assert!(matches!(
            release(Linux::new(GitHubReleases)).run(Action::Stage, Target::Linux),
            Err(PublishError::Invalid(message)) if message.contains("release_with_dist")
        ));

        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            let dist = |prefix: &str| release(Linux::new(GitHubReleases).release_with_dist(prefix));
            let archive = "app-1.0.0-linux-x86_64.tar.gz";
            assert!(matches!(
                dist("app-v").run(Action::Stage, Target::Linux),
                Err(PublishError::Invalid(_))
            ));
            dist("app-v").run(Action::Build, Target::Linux)?;
            dist("app-v").run(Action::Stage, Target::Linux)?;
            assert_eq!(
                fs::read(format!(".rouge/out/linux/dist/{archive}"))?,
                fs::read(format!(".rouge/out/linux/{archive}"))?
            );
            assert!(
                sh.read_file(format!(".rouge/out/linux/dist/{archive}.sha256"))?
                    .ends_with(&format!("  {archive}\n"))
            );
            assert_eq!(sh.read_dir(".rouge/out/linux/dist")?.len(), 2);
            assert!(matches!(
                dist("app-").run(Action::Stage, Target::Linux),
                Err(PublishError::Invalid(message)) if message.contains("app-1.0.0")
            ));
        }
        Ok(())
    })
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn linux_publishes_a_signed_update_manifest_to_github() -> Result {
    in_app("linux_publishes_a_signed_update_manifest_to_github", |sh| {
        update_fixture(sh)?;
        let key = update_key()?;
        let config = RougePublish::new(APP_ID)
            .linux(GitHubReleases)
            .updates(Updates::github(key.to_string()));
        let packager = Packager::new(config, ".");
        packager.run(Action::Build, Target::Linux)?;
        assert_eq!(baked_feed(sh)?, "none|none");

        let release = packager.channel(Channel::Production);
        release.run(Action::Build, Target::Linux)?;
        sh.write_file("fail-upload", "")?;
        assert!(release.run(Action::Publish, Target::Linux).is_err());
        sh.remove_path("fail-upload")?;
        let (baked, uploaded, manifest) = publish_update(sh, &release, "linux-production.json")?;
        assert!(uploaded.contains("release\ndownload\napp-linux-v1.0.0"));
        let releases = "https://github.com/example/app/releases/download";
        assert_eq!(
            baked,
            format!("{releases}/app-updates/linux-production.json|{key}")
        );
        let feed = sh
            .current_dir()
            .join(".rouge/out/updates/linux-production.json");
        for expected in [
            format!("--\n{ARCHIVE}\n{ARCHIVE}.sha256\n"),
            "release\nview\napp-updates\n".into(),
            "release\ncreate\napp-updates\n".into(),
            "--latest=false\n".into(),
            format!(
                "release\nupload\napp-updates\n{}\n--clobber\n",
                feed.display()
            ),
        ] {
            assert!(uploaded.contains(&expected), "{uploaded}");
        }
        let checksum = sh.read_file(format!("app-linux-v1.0.0/{ARCHIVE}.sha256"))?;
        assert_eq!(manifest.version.to_string(), "1.0.0");
        assert_eq!(manifest.rollout, Some(0.5));
        assert_eq!(
            manifest.artifacts.get("linux-x86_64"),
            Some(&Artifact {
                url: format!("{releases}/app-linux-v1.0.0/{ARCHIVE}"),
                size: fs::metadata(format!("app-linux-v1.0.0/{ARCHIVE}"))?.len(),
                sha256: checksum.split_whitespace().take(1).collect(),
            })
        );
        sh.write_file(format!("app-linux-v1.0.0/{ARCHIVE}"), "corrupt")?;
        assert!(release.run(Action::Publish, Target::Linux).is_err());
        Ok(())
    })
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn linux_lays_out_hosted_updates_for_upload() -> Result {
    in_app("linux_lays_out_hosted_updates_for_upload", |sh| {
        update_fixture(sh)?;
        let other = SecretKey::generate()?.public_key().to_string();
        let updates = Updates::hosted("https://updates.example.com/app", other)
            .trust(update_key()?.to_string());
        let config = RougePublish::new(APP_ID)
            .linux(GitHubReleases)
            .updates(updates);
        let release = Packager::new(config, ".").channel(Channel::Preview);
        assert!(matches!(
            release.run(Action::Publish, Target::Linux),
            Err(PublishError::Invalid(_))
        ));

        let (baked, uploaded, manifest) = publish_update(sh, &release, "linux-preview.json")?;
        let (feed, keys) = baked.split_once('|').ok_or("missing feed")?;
        assert_eq!(feed, "https://updates.example.com/app/linux-preview.json");
        assert_eq!(keys.split(',').count(), 2);
        assert!(!uploaded.contains("app-updates"), "{uploaded}");
        let artifact = manifest
            .artifacts
            .get("linux-x86_64")
            .ok_or("missing artifact")?;
        assert_eq!(
            artifact.url,
            format!("artifacts/{}/{ARCHIVE}", artifact.sha256)
        );
        assert_eq!(manifest.app, APP_ID);
        assert_eq!(manifest.channel, "preview");
        assert_eq!(
            fs::read(format!(".rouge/out/updates/{}", artifact.url))?,
            fs::read(format!(".rouge/out/linux/{ARCHIVE}"))?
        );
        Ok(())
    })
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn dist_releases_sign_updates_and_announce_them_once_released() -> Result {
    in_app(
        "dist_releases_sign_updates_and_announce_them_once_released",
        |sh| {
            update_fixture(sh)?;
            let config = RougePublish::new(APP_ID)
                .linux(Linux::new(GitHubReleases).release_with_dist("app-v"))
                .updates(Updates::github(update_key()?.to_string()));
            let release = Packager::new(config, ".").channel(Channel::Production);
            release.run(Action::Build, Target::Linux)?;
            let releases = "https://github.com/example/app/releases/download";
            assert!(
                baked_feed(sh)?
                    .starts_with(&format!("{releases}/app-updates/linux-production.json|"))
            );
            release.run(Action::Stage, Target::Linux)?;
            assert!(!sh.path_exists("upload"));
            assert!(!sh.path_exists(".rouge/out/updates"));
            let staged = sh.read_file(".rouge/out/linux/dist/linux-production.json")?;
            let manifest = Manifest::verify(staged.as_bytes(), &[update_key()?])?;
            let artifact = manifest
                .artifacts
                .get("linux-x86_64")
                .ok_or("missing artifact")?;
            assert_eq!(artifact.url, format!("{releases}/app-v1.0.0/{ARCHIVE}"));

            sh.create_dir("app-v1.0.0")?;
            for file in sh.read_dir(".rouge/out/linux/dist")? {
                sh.copy_file(file, "app-v1.0.0")?;
            }
            release.run(Action::Announce, Target::Linux)?;
            let feed = sh
                .current_dir()
                .join(".rouge/out/updates/linux-production.json");
            assert_eq!(sh.read_file(&feed)?, staged);
            let uploaded = sh.read_file("upload")?;
            let expected = format!(
                "release\nupload\napp-updates\n{}\n--clobber\n",
                feed.display()
            );
            assert!(uploaded.contains(&expected), "{uploaded}");

            sh.write_file(format!("app-v1.0.0/{ARCHIVE}"), "corrupt")?;
            assert!(release.run(Action::Announce, Target::Linux).is_err());
            Ok(())
        },
    )
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn dist_releases_lay_out_hosted_updates_once_released() -> Result {
    in_app("dist_releases_lay_out_hosted_updates_once_released", |sh| {
        update_fixture(sh)?;
        let config = RougePublish::new(APP_ID)
            .linux(Linux::new(GitHubReleases).release_with_dist("app-v"))
            .updates(Updates::hosted(
                "https://updates.example.com/app",
                update_key()?.to_string(),
            ));
        let release = Packager::new(config, ".").channel(Channel::Production);
        release.run(Action::Build, Target::Linux)?;
        release.run(Action::Stage, Target::Linux)?;
        sh.create_dir("app-v1.0.0")?;
        for file in sh.read_dir(".rouge/out/linux/dist")? {
            sh.copy_file(file, "app-v1.0.0")?;
        }
        release.run(Action::Announce, Target::Linux)?;
        let signed = fs::read(".rouge/out/updates/linux-production.json")?;
        let manifest = Manifest::verify(&signed, &[update_key()?])?;
        let artifact = manifest
            .artifacts
            .get("linux-x86_64")
            .ok_or("missing artifact")?;
        assert_eq!(
            artifact.url,
            format!("artifacts/{}/{ARCHIVE}", artifact.sha256)
        );
        assert_eq!(
            fs::read(format!(".rouge/out/updates/{}", artifact.url))?,
            fs::read(format!(".rouge/out/linux/{ARCHIVE}"))?
        );
        assert!(!sh.read_file("upload")?.contains("app-updates"));
        Ok(())
    })
}

#[test]
fn signing_tools_install_without_credentials_and_use_private_key_files() -> Result {
    in_app(
        "signing_tools_install_without_credentials_and_use_private_key_files",
        |sh| {
            let packager = Packager::new(
                RougePublish::new(APP_ID)
                    .icon("icon.png")
                    .ios(TestFlight::new("1234")),
                ".",
            )
            .channel(Channel::Preview);
            sh.write_file("icon.png", "unused during upload")?;
            #[cfg(target_os = "macos")]
            {
                tool(sh, "xcodebuild", "echo Xcode 26.2")?;
                tool(sh, "xcrun", "echo 26.2")?;
                tool(
                    sh,
                    "rustup",
                    r#"[ "$*" = 'target add aarch64-apple-ios' ]
[ -z "${APPLE_API_KEY+x}${IOS_PROFILE_BASE64+x}${ANDROID_UPLOAD_STORE_PASSWORD+x}${GH_TOKEN+x}" ]
touch "$ROUGE_TEST_APP/installed""#,
                )?;
                packager.run(Action::Setup, Target::Ios)?;
                assert!(sh.path_exists("installed"));
            }
            tool(
                sh,
                "xcodebuild",
                r#"python3 - "$@" <<'PY'
import pathlib, plistlib, stat, sys
args = sys.argv[1:]
assert args[0] == '-exportArchive'
assert pathlib.Path(args[args.index('-archivePath') + 1]).name == 'app.xcarchive'
assert args[args.index('-authenticationKeyID') + 1] == 'TEST'
options = plistlib.loads(pathlib.Path(args[args.index('-exportOptionsPlist') + 1]).read_bytes())
assert options['destination'] == 'upload' and options['teamID'] == 'TEAM123456'
key = pathlib.Path(args[args.index('-authenticationKeyPath') + 1])
scratch = key.parent.parent
assert stat.S_IMODE(scratch.stat().st_mode) == 0o700
assert stat.S_IMODE(key.stat().st_mode) == 0o600
assert key.read_text().strip() == 'test-only'
pathlib.Path('scratch-path').write_text(str(scratch))
PY"#,
            )?;
            assert!(matches!(
                packager.run(Action::Publish, Target::Ios),
                Err(PublishError::Invalid(message)) if message.contains("signed archive")
            ));
            assert!(!sh.path_exists("scratch-path"));
            sh.create_dir(".rouge/out/ios/app.xcarchive")?;
            assert!(matches!(
                packager.clone().channel(Channel::Production).run(Action::Publish, Target::Ios),
                Err(PublishError::Invalid(message)) if message.contains("App Store Connect")
            ));
            assert!(!sh.path_exists("scratch-path"));
            packager.run(Action::Publish, Target::Ios)?;
            assert!(!Path::new(&sh.read_file("scratch-path")?).exists());
            Ok(())
        },
    )
}

#[test]
fn tools_install_prebuilt_binaries_when_binstall_is_available() -> Result {
    in_app(
        "tools_install_prebuilt_binaries_when_binstall_is_available",
        |sh| {
            let packager = Packager::new(RougePublish::new(APP_ID).desktop(GitHubReleases), ".");
            tool(sh, "rcodesign", "exit 1")?;
            tool(
                sh,
                "cargo",
                r#"case "$1" in binstall|install) ;; *) exec "$REAL_CARGO" "$@" ;; esac
if [ "$2" = -V ]; then exec test -f "$ROUGE_TEST_APP/binstall"; fi
printf '%s\n' "$@" > "$ROUGE_TEST_APP/install"
while [ "$1" != --root ]; do shift; done
mkdir -p "$2/bin"
touch "$2/bin/rcodesign""#,
            )?;

            packager.run(Action::Setup, Target::Macos)?;
            let install = sh.read_file("install")?;
            assert!(install.starts_with("install\n--locked\n--version\n=0.29.0\n--root\n"));
            assert!(install.ends_with("\napple-codesign\n"));

            sh.remove_path(".rouge/out/tools")?;
            sh.write_file("binstall", "")?;
            packager.run(Action::Setup, Target::Macos)?;
            let install = sh.read_file("install")?;
            assert!(install.starts_with(
                "binstall\n--no-confirm\n--locked\n--strategies\ncrate-meta-data,compile\n--version\n=0.29.0\n--root\n"
            ));
            assert!(install.contains("\n--pkg-url\n{ repo }/releases/download/apple-codesign/{ version }/apple-codesign-{ version }-macos-universal.tar.gz\n"));
            assert!(install.ends_with("\napple-codesign\n"));
            Ok(())
        },
    )
}

#[test]
fn rejects_local_runs_for_other_targets() {
    let packager = Packager::new(RougePublish::new(APP_ID).desktop(GitHubReleases), ".");
    assert!(matches!(
        packager.run(Action::Run, Target::Macos),
        Err(PublishError::Invalid(message)) if message.contains("only supported for iOS")
    ));
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn builds_and_relaunches_on_the_best_matching_simulator() -> Result {
    in_app(
        "builds_and_relaunches_on_the_best_matching_simulator",
        |sh| {
            let ios = Ios::new(TestFlight::new("0"))
                .minimum_os("17.2.1")
                .devices([Device::Phone])
                .orientations([Orientation::Portrait])
                .info("NSCameraUsageDescription", "Scan receipts");
            let app = RougePublish::new(APP_ID)
                .name("Fixture")
                .icon("icon.png")
                .ios(ios);
            let packager = Packager::new(app.clone(), ".")
                .channel(Channel::Production)
                .build_number(123);
            let archive = ".rouge/out/ios/unsigned-app.zip";
            let root = sh.current_dir();
            let derived = root.join(".rouge/out/ios-sim/DerivedData");
            let bundle = derived.join("Build/Products/Debug-iphonesimulator/RougeApp.app");
            sh.write_file(archive, "preserve device artifact")?;
            sh.write_file("icon.png", "test icon")?;
            generate(sh, app)?;
            simulator_tools(sh)?;

            let older = simulator(1, "Shared name", "Booted", "iPhone", true);
            let newer = simulator(0xABC, "Shared name", "Shutdown", "iPhone", true);
            let pad = simulator(3, "Pad", "Booted", "iPad", true);
            sh.write_file("devices.json", json!({"devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-17-2": [simulator(4, "Old", "Booted", "iPhone", true)],
            "com.apple.CoreSimulator.SimRuntime.iOS-17-2-1": [older],
            "com.apple.CoreSimulator.SimRuntime.iOS-17-9": [simulator(5, "Middle", "Shutdown", "iPhone", true)],
            "com.apple.CoreSimulator.SimRuntime.iOS-17-10": [newer, pad, simulator(6, "Unavailable", "Booted", "iPhone", false)],
            "com.apple.CoreSimulator.SimRuntime.watchOS-99-0": [simulator(7, "Watch", "Booted", "iPhone", true)]
        }}).to_string())?;

            for (selector, message) in [
                ("Shared name", "use a UDID"),
                ("Pad", "No compatible iOS simulator"),
                ("Old", "17.2.1 or newer"),
            ] {
                assert!(matches!(
                    packager.clone().device(selector).run(Action::Run, Target::Ios),
                    Err(PublishError::Invalid(details)) if details.contains(message)
                ));
            }
            assert!(!sh.path_exists("commands"));
            packager.run(Action::Run, Target::Ios)?;
            assert_launch(sh, &bundle, 1)?;

            packager
                .clone()
                .device(udid(0xABC).to_ascii_lowercase())
                .run(Action::Run, Target::Ios)?;
            assert_launch(sh, &bundle, 0xABC)?;
            let commands = sh.read_file("commands")?;
            assert!(commands.contains("rustup target add aarch64-apple-ios-sim\n"));
            assert!(commands.contains(&format!(
                "xcodebuild -quiet -project {} -scheme RougeApp -derivedDataPath {} EXECUTABLE_NAME=app ROUGE_DISPLAY_NAME=Fixture MARKETING_VERSION=1.0.0 CURRENT_PROJECT_VERSION=1 CARGO_TARGET_DIR={} -configuration Debug -destination id={} build\n",
                root.join("ios/RougeApp.xcodeproj").display(),
                derived.display(),
                env::var("CARGO_TARGET_DIR")?,
                udid(0xABC),
            )), "{commands}");
            assert_eq!(sh.read_file(archive)?, "preserve device artifact");

            sh.write_file("devices.json", json!({"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-17-2": [simulator(4, "Old", "Booted", "iPhone", true)]}}).to_string())?;
            assert!(matches!(
                packager.run(Action::Run, Target::Ios),
                Err(PublishError::Invalid(message)) if message.contains("install an iOS 17.2.1 or newer runtime")
            ));
            assert_eq!(sh.read_file("commands")?, commands);

            let packager = Packager::new(
                RougePublish::new(APP_ID)
                    .icon("icon.png")
                    .ios(TestFlight::new("0")),
                ".",
            );
            sh.write_file("devices.json", json!({"devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-17-2": [simulator(1, "Old", "Shutdown", "iPhone", true)],
            "com.apple.CoreSimulator.SimRuntime.iOS-17-10": [
                simulator(2, "A Pad", "Shutdown", "iPad", true),
                simulator(3, "Phone", "Shutdown", "iPhone", true),
                simulator(4, "Other Phone", "Shutdown", "iPhone", true),
                simulator(5, "Other Phone", "Shutdown", "iPhone", true)
            ]
        }}).to_string())?;
            packager.run(Action::Run, Target::Ios)?;
            assert_launch(sh, &bundle, 4)?;
            packager.device("A Pad").run(Action::Run, Target::Ios)?;
            assert_launch(sh, &bundle, 2)?;
            Ok(())
        },
    )
}

#[test]
fn android_doctor_requires_the_configured_compile_sdk() -> Result {
    in_app("android_doctor_requires_the_configured_compile_sdk", |sh| {
        sh.create_dir("sdk/ndk/28.2.13676358")?;
        sh.create_dir("sdk/platforms/android-37")?;
        tool(sh, "java", "exit 1")?;
        let packager = Packager::new(RougePublish::new(APP_ID).android(PlayInternal), ".");
        assert!(
            matches!(packager.run(Action::Doctor, Target::Android), Err(PublishError::Invalid(message)) if message.contains("platform android-37.0"))
        );
        Ok(())
    })
}

#[test]
fn android_accepts_only_aligned_libraries_in_bundles_signed_with_the_build_key() -> Result {
    in_app(
        "android_accepts_only_aligned_libraries_in_bundles_signed_with_the_build_key",
        |sh| {
            if cmd!(sh, "java -version")
                .quiet()
                .ignore_stderr()
                .run()
                .is_err()
                || cmd!(sh, "javac -version")
                    .quiet()
                    .ignore_stdout()
                    .ignore_stderr()
                    .run()
                    .is_err()
            {
                return Ok(());
            }
            for path in ["platforms/android-37.0", "build-tools/36.0.0"] {
                sh.create_dir(format!("sdk/{path}"))?;
            }
            let readelf = sh
                .current_dir()
                .join("sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/host/bin/llvm-readelf");
            tool(
                sh,
                readelf.to_str().ok_or("non-UTF-8 NDK path")?,
                r#"align=0x4000
[ "$(cat "$ROUGE_TEST_APP/mode")" != misaligned ] || align=0x1000
echo "  LOAD 0x000000 0x0000000000000000 0x0000000000000000 0x001000 0x001000 R E $align""#,
            )?;
            tool(
                sh,
                "cargo",
                r#"if [ "$1" != ndk ]; then exec "$REAL_CARGO" "$@"; fi
echo 'cargo-ndk 4.1.2'"#,
            )?;
            tool(
                sh,
                "java",
                r#"[ "$3" = -jar ] && [ "$8" = bundleRelease ]
[ "$APP_TARGET" = app ] && [ "$APP_VERSION" = 1.0.0 ] && [ "$ROUGE_BUILD_NUMBER" = 1 ]
cd "$7"
[ -f build.gradle ] && [ -f gradle/wrapper/gradle-wrapper.jar ]
mkdir -p src/release/jniLibs/arm64-v8a
touch src/release/jniLibs/arm64-v8a/libapp.so
bundle=build/outputs/bundle/release/RougeApp-release.aab
mkdir -p "${bundle%/*}"
printf payload > payload
jar cf "$bundle" payload
mode=$(cat "$ROUGE_TEST_APP/mode")
[ "$mode" != unsigned ] || exit 0
key=$ROUGE_KEYSTORE
if [ "$mode" = wrong ]; then
    key=wrong.p12
    keytool -genkeypair -keystore "$key" -storepass "$ANDROID_UPLOAD_STORE_PASSWORD" -alias "$ANDROID_UPLOAD_KEY_ALIAS" -keyalg RSA -dname CN=Wrong
fi
jarsigner -keystore "$key" -storepass "$ANDROID_UPLOAD_STORE_PASSWORD" "$bundle" "$ANDROID_UPLOAD_KEY_ALIAS""#,
            )?;
            let app = RougePublish::new(APP_ID).android(PlayInternal);
            let packager = Packager::new(app.clone(), ".");
            assert!(matches!(
                packager.run(Action::Build, Target::Android),
                Err(PublishError::Invalid(message)) if message.contains("cargo framer")
            ));
            generate(sh, app)?;
            for (mode, expected) in [
                ("misaligned", "16 KB alignment"),
                ("unsigned", "not signed with the configured upload key"),
                ("wrong", "not signed with the configured upload key"),
            ] {
                sh.write_file("mode", mode)?;
                assert!(
                    matches!(packager.run(Action::Build, Target::Android), Err(PublishError::Invalid(message)) if message.contains(expected)),
                    "{mode}"
                );
                assert!(!sh.path_exists(".rouge/out/android/app.aab"));
            }
            sh.write_file("mode", "matching")?;
            packager.run(Action::Build, Target::Android)?;
            assert!(sh.path_exists(".rouge/out/android/app.aab"));
            Ok(())
        },
    )
}

const APP_ID: &str = "com.example.app";

#[test]
fn web_build_optimizes_precompresses_and_enforces_size_budgets() -> Result {
    in_app(
        "web_build_optimizes_precompresses_and_enforces_size_budgets",
        |sh| {
            sh.write_file(
                "Cargo.lock",
                "version = 4\n\n[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.100\"\n",
            )?;
            tool(sh, "rustup", "")?;
            tool(
                sh,
                "cargo",
                r#"if [ "$1" != build ]; then exec "$REAL_CARGO" "$@"; fi
mkdir -p "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release"
printf '0123456789abcdef0123456789abcdef' > "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/app.wasm""#,
            )?;
            tool(
                sh,
                "wasm-bindgen",
                r#"if [ "$1" = --version ]; then echo 'wasm-bindgen 0.2.100'; exit; fi
cp "$8" "$7/app_bg.wasm"
printf 'export default function init() {}\n' > "$7/app.js""#,
            )?;
            tool(
                sh,
                "wasm-opt",
                r#"if [ "$1" = --version ]; then exit; fi
[ "$1" = -O3 ]; printf '0123456789abcdef' > app_bg.wasm"#,
            )?;
            tool(
                sh,
                "brotli",
                r#"if [ "$1" = --version ]; then exit; fi
shift 3; for asset do printf 'br:%s' "$asset" > "$asset.br"; done"#,
            )?;
            let passing = Packager::new(
                RougePublish::new(APP_ID).web(
                    Web::new(GitHubPages)
                        .max_wasm_bytes(32)
                        .max_brotli_bytes(32),
                ),
                ".",
            );
            passing.run(Action::Build, Target::Web)?;

            assert_eq!(fs::metadata(".rouge/out/web/app_bg.wasm")?.len(), 16);
            for asset in ["app_bg.wasm.br", "app.js.br", "index.html.br"] {
                assert!(sh.path_exists(format!(".rouge/out/web/{asset}")), "{asset}");
            }

            for (web, asset) in [
                (Web::new(GitHubPages).max_wasm_bytes(8), "app_bg.wasm"),
                (Web::new(GitHubPages).max_brotli_bytes(4), "app_bg.wasm.br"),
            ] {
                let packager = Packager::new(RougePublish::new(APP_ID).web(web), ".");
                assert!(
                    matches!(packager.run(Action::Build, Target::Web), Err(PublishError::Invalid(message)) if message.starts_with(&format!("{asset} is ")))
                );
            }
            Ok(())
        },
    )
}

fn in_app(test: &str, run: impl FnOnce(&Shell) -> Result) -> Result {
    let sh = Shell::new()?;
    if env::var_os("ROUGE_TEST_APP").is_some() {
        return run(&sh);
    }
    let app = tempdir()?;
    let root = app.path();
    sh.change_dir(root);
    sh.write_file(
        "Cargo.toml",
        "[workspace]\n[package]\nname='app'\nversion='1.0.0'\nedition='2024'\n[lib]\ncrate-type=['cdylib']\n",
    )?;
    sh.write_file("src/main.rs", "fn main() {}")?;
    sh.write_file("src/lib.rs", "")?;
    cmd!(sh, "cargo generate-lockfile --offline").run()?;
    let bin = sh.create_dir("tools")?;
    let path = env::join_paths([bin].into_iter().chain(env::split_paths(
        &env::var_os("PATH").ok_or("missing PATH")?,
    )))?;
    let (keys, passphrase) = (tempdir()?, "");
    let key = keys.path().join("key");
    cmd!(sh, "ssh-keygen -q -t ed25519 -N {passphrase} -f {key}").run()?;
    let update_secret = sh.read_file(key)?;
    let exe = env::current_exe()?;
    let name = format!("packager_test::{test}");
    let output = cmd!(sh, "{exe} --exact {name} --nocapture")
        .env("ROUGE_TEST_APP", root)
        .env("PATH", path)
        .env("REAL_CARGO", env!("CARGO"))
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env_remove("GITHUB_STEP_SUMMARY")
        .env("ANDROID_HOME", root.join("sdk"))
        .env("IOS_PROFILE_BASE64", "test")
        .env("APPLE_API_KEY", "test-only")
        .env("APPLE_KEY_ID", "TEST")
        .env("APPLE_ISSUER_ID", "test")
        .env("APPLE_TEAM_ID", "TEAM123456")
        .env("APPLE_CERTIFICATE_PASSWORD", "test")
        .env("ANDROID_UPLOAD_STORE_PASSWORD", "test")
        .env("GH_TOKEN", "test")
        .env("ROUGE_UPDATE_SECRET_KEY", update_secret)
        .env("ROUGE_UPDATE_ROLLOUT", "0.5")
        .env("GITHUB_RUN_ID", "7")
        .env("GITHUB_RUN_ATTEMPT", "1")
        .env("GITHUB_REF_TYPE", "tag")
        .env("GITHUB_REF_NAME", "app-v1.0.0")
        .read()?;
    println!("{output}");
    if output.contains("test result: ok. 1 passed") {
        Ok(())
    } else {
        Err(format!("{name} did not run in the fixture app").into())
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const ARCHIVE: &str = "app-1.0.0-linux-x86_64.tar.gz";

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn update_key() -> std::result::Result<PublicKey, Box<dyn Error>> {
    Ok(env::var("ROUGE_UPDATE_SECRET_KEY")?
        .parse::<SecretKey>()?
        .public_key())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn update_fixture(sh: &Shell) -> Result {
    sh.write_file(
        "Cargo.toml",
        "[workspace]\n[package]\nname='app'\nversion='1.0.0'\nedition='2024'\nrepository='https://github.com/example/app'\n[lib]\ncrate-type=['cdylib']\n",
    )?;
    sh.write_file(
        "src/main.rs",
        r#"fn main() { print!("{}|{}", option_env!("ROUGE_UPDATE_FEED").unwrap_or("none"), option_env!("ROUGE_UPDATE_KEYS").unwrap_or("none")); }"#,
    )?;
    cmd!(sh, "git init --quiet").run()?;
    commit(sh)?;
    tool(
        sh,
        "gh",
        r#"printf '%s\n' "$@" >> "$ROUGE_TEST_APP/upload"
root="$ROUGE_TEST_APP"
case "$1 $2" in
    'api '*) git rev-parse HEAD ;;
    'release create')
        dest="$root/$3"
        mkdir "$dest" || exit 1
        if [ "$3" = app-updates ]; then exit 1; fi
        while [ "$1" != -- ]; do shift; done
        shift
        cp "$@" "$dest/" ;;
    'release view') test -d "$root/$3" && echo "https://example.com/$3" ;;
    'release download') cp "$root/$3/"* "$5/" ;;
    'release upload') test ! -f "$root/fail-upload" ;;
esac"#,
    )
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn baked_feed(sh: &Shell) -> std::result::Result<String, Box<dyn Error>> {
    let binary = sh
        .current_dir()
        .join("target/x86_64-unknown-linux-gnu/release/app");
    Ok(cmd!(sh, "{binary}").read()?)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn publish_update(
    sh: &Shell,
    release: &Packager,
    feed: &str,
) -> std::result::Result<(String, String, Manifest), Box<dyn Error>> {
    release.run(Action::Build, Target::Linux)?;
    let baked = baked_feed(sh)?;
    release.run(Action::Publish, Target::Linux)?;
    let signed = fs::read(format!(".rouge/out/updates/{feed}"))?;
    let manifest = Manifest::verify(&signed, &[update_key()?])?;
    Ok((baked, sh.read_file("upload")?, manifest))
}

fn generate(sh: &Shell, app: RougePublish) -> Result {
    let mut project = Project::new();
    project.apply(app);
    project.synth_with(&mut DiskFs::new(sh.current_dir()), Mode::Write)?;
    Ok(())
}

fn commit(sh: &Shell) -> Result {
    cmd!(sh, "git -c user.name=Test -c user.email=test@example.com commit --quiet --allow-empty -m fixture").run()?;
    Ok(())
}

fn tool(sh: &Shell, name: &str, script: &str) -> Result {
    let path = sh.current_dir().join("tools").join(name);
    sh.write_file(&path, format!("#!/bin/sh\nset -eu\n{script}\n"))?;
    fs::set_permissions(path, Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn udid(index: u32) -> String {
    format!("{index:08X}-0000-4000-8000-000000000000")
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn simulator(index: u32, name: &str, state: &str, family: &str, available: bool) -> Value {
    json!({
        "udid": udid(index), "name": name, "state": state, "isAvailable": available,
        "deviceTypeIdentifier": format!("com.apple.CoreSimulator.SimDeviceType.{family}-Test")
    })
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn assert_launch(sh: &Shell, bundle: &Path, index: u32) -> Result {
    let bundle = bundle.display();
    let udid = udid(index);
    let commands = sh.read_file("commands")?;
    assert!(commands.ends_with(&format!(
        " build\nxcrun simctl bootstatus {udid} -b\nopen -a Simulator\nxcrun simctl install {udid} {bundle}\nxcrun simctl launch --terminate-running-process {udid} {APP_ID}\n"
    )), "{commands}");
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn simulator_tools(sh: &Shell) -> Result {
    let isolated = r#"[ -z "${APPLE_API_KEY+x}${APPLE_CERTIFICATE_PASSWORD+x}${IOS_PROFILE_BASE64+x}${GH_TOKEN+x}" ]"#;
    let log = r#"printf '%s %s\n' "${0##*/}" "$*" >> "$ROUGE_TEST_APP/commands""#;
    for (name, script) in [
        (
            "xcrun",
            r#"case "$*" in
  '--find simctl') echo /fixture/simctl; exit ;;
  'simctl list devices available --json') cat "$ROUGE_TEST_APP/devices.json"; exit ;;
esac
case "$*" in
  'simctl bootstatus '*|'simctl install '*|'simctl launch '*) ;;
  *) exit 1 ;;
esac"#,
        ),
        ("rustup", ""),
        (
            "sips",
            "printf '%s\n' 'pixelWidth: 1024' 'pixelHeight: 1024' 'hasAlpha: no'",
        ),
        ("xcodebuild", ""),
        ("open", ""),
    ] {
        let skip_log = match name {
            "xcrun" => r#"[ "$1" = --find ] || [ "${2-}" = list ]"#,
            _ => "false",
        };
        tool(
            sh,
            name,
            &format!("{isolated}\nif ! ({skip_log}); then {log}; fi\n{script}"),
        )?;
    }
    Ok(())
}
