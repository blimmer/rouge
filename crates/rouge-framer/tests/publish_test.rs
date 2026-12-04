use framer::github::Step;
use framer::testing::render_preset;
use framer::{DiskFs, Mode, Project};
use rouge_framer::{
    Action, Android, AndroidToolchain, Channel, Device, GitHubPages, GitHubReleases, Ios, Linux,
    Macos, Orientation, Packager, PlayInternal, PublishError, RougePublish, Target, TestFlight,
    Updates, Web,
};
use rouge_update::SecretKey;
use serde_json::{Value, json};
use std::fs;
use std::io::Error;
use tempfile::tempdir;

#[test]
fn only_generates_enabled_targets() -> Result<(), Box<dyn std::error::Error>> {
    let fs = render_preset(RougePublish::new(APP_ID).web(GitHubPages))?;
    let workflow = fs.get(WORKFLOW).ok_or_else(|| missing(WORKFLOW))?;
    assert!(fs.get("PUBLISHING.md").is_none());
    assert!(workflow.contains("options: [all, web]"));
    assert!(workflow.contains("actions/deploy-pages@d6db90164ac5ed86f2b6aed7e0febac5b3c0c03e"));
    assert!(!workflow.contains("secrets."));
    let steps = [
        "sudo apt-get update && sudo apt-get install -y binaryen brotli",
        "taiki-e/install-action@",
        "run: cargo rouge build web",
        "run: cargo rouge stage web",
        "actions/upload-pages-artifact@",
        "actions/deploy-pages@",
        "run: cargo rouge publish web",
    ];
    let mut remaining = workflow;
    for step in steps {
        (_, remaining) = remaining.split_once(step).ok_or_else(|| missing(step))?;
    }
    assert!(!workflow.contains("cargo rouge build ios"));
    assert!(fs.get("mise.toml").is_none());
    assert!(fs.paths().all(|path| !path.starts_with(".rouge")));
    Ok(())
}

#[test]
fn renders_a_full_default_branch_workflow() -> Result<(), Box<dyn std::error::Error>> {
    let fs = render_preset(all_targets())?;
    let workflow = fs.get(WORKFLOW).ok_or_else(|| missing(WORKFLOW))?;
    assert!(workflow.contains("options: [all, web, linux, macos, ios, android]"));
    assert!(!workflow.contains("@@"));
    assert!(!workflow.contains("pull_request"));
    assert_eq!(
        workflow
            .matches("github.event.repository.default_branch")
            .count(),
        6
    );
    assert!(workflow.contains("ROUGE_CHANNEL: ${{ inputs.channel }}"));
    assert!(
        workflow.contains("ROUGE_BUILD_NUMBER: ${{ inputs.build_number || github.run_number }}")
    );
    assert!(workflow.contains("permissions:\n  contents: read"));
    assert_eq!(workflow.matches("id-token: write").count(), 2);
    for target in ["web", "linux", "macos"] {
        let job = workflow_job(workflow, target)?;
        assert!(job.contains(&format!("run: cargo rouge build {target}")));
        assert!(job.contains(&format!("run: cargo rouge publish {target}")));
        assert_eq!(job.contains("id-token: write"), target == "web");
        assert!(!job.contains("include-hidden-files"));
    }
    for (target, secret) in [
        ("ios", "APPLE_API_KEY"),
        ("android", "ANDROID_UPLOAD_KEYSTORE_BASE64"),
    ] {
        let job = workflow_job(workflow, target)?;
        for expected in [
            "inputs.channel != 'production'",
            &format!("inputs.target == '{target}'"),
            &format!("inputs.channel == 'preview' && secrets.{secret} || ''"),
            "include-hidden-files",
        ] {
            assert!(job.contains(expected), "missing {expected} in {job}");
        }
        assert_eq!(
            job.matches(&format!("run: cargo rouge build {target}"))
                .count(),
            1
        );
        assert!(!job.contains("id-token: write"));
        for line in job.lines().filter(|line| line.contains("secrets.")) {
            assert!(line.contains("inputs.channel == 'preview'"), "{line}");
        }
    }
    for (target, setup) in [
        (
            "macos",
            "if: ${{ inputs.channel != 'check' }}\n        run: cargo rouge setup macos",
        ),
        ("android", "run: cargo rouge setup android"),
    ] {
        let job = workflow_job(workflow, target)?;
        let (_, after) = job
            .split_once("name: Install cargo-binstall")
            .ok_or_else(|| missing("cargo-binstall"))?;
        assert!(after.contains(setup), "missing {setup} in {job}");
    }
    assert!(!workflow_job(workflow, "linux")?.contains("cargo-binstall"));
    let preview = workflow_job(workflow, "android-preview")?;
    for expected in [
        "inputs.channel == 'preview'",
        "rouge-android-preview",
        "id-token: write",
        "google-github-actions/auth@",
        "vars.GOOGLE_PLAY_WORKLOAD_IDENTITY_PROVIDER",
        "vars.GOOGLE_PLAY_SERVICE_ACCOUNT",
        "steps.auth.outputs.credentials_file_path",
        "r0adkll/upload-google-play@",
        "packageName: com.example.app",
    ] {
        assert!(
            preview.contains(expected),
            "missing {expected} in {preview}"
        );
    }
    assert!(!preview.contains("secrets."));
    assert!(!preview.contains("github.run_attempt"));
    assert!(!workflow.contains("secrets.IOS_PROFILE_BASE64"));
    assert!(!workflow.contains("PLAY_SERVICE_ACCOUNT_JSON"));
    if let Some(path) = std::env::var_os("ROUGE_TEST_WORKFLOW") {
        std::fs::write(path, workflow).map_err(|source| framer::FramerError::Io {
            path: WORKFLOW.into(),
            source,
        })?;
    }
    Ok(())
}

#[test]
fn validates_identity_and_platform_requirements() {
    for bad in [
        RougePublish::new("bad/path").web(GitHubPages),
        RougePublish::new(APP_ID),
        RougePublish::new(APP_ID).ios(TestFlight::new("1234")),
        RougePublish::new(APP_ID)
            .icon("../secrets.png")
            .web(GitHubPages),
        RougePublish::new(APP_ID)
            .icon("icon.png")
            .ios(TestFlight::new("x")),
        RougePublish::new(APP_ID)
            .icon("icon.png")
            .ios(TestFlight::new("1234").invite_url("https://elsewhere.example")),
        RougePublish::new(APP_ID).web(Web::new(GitHubPages).max_wasm_bytes(0)),
        RougePublish::new(APP_ID).web(Web::new(GitHubPages).max_brotli_bytes(0)),
    ] {
        assert!(matches!(
            render_preset(bad),
            Err(framer::FramerError::Invalid { .. })
        ));
    }
}

#[test]
fn adds_the_packaging_command_as_a_cargo_alias() -> Result<(), Box<dyn std::error::Error>> {
    let fs = render_preset(RougePublish::new(APP_ID).web(GitHubPages))?;
    let config = fs
        .get(".cargo/config.toml")
        .ok_or_else(|| missing(".cargo/config.toml"))?;
    assert!(
        config.contains("rouge = \"run --quiet --locked --manifest-path .framer/Cargo.toml --\"")
    );
    Ok(())
}

#[test]
fn rejects_targets_that_are_not_enabled() {
    let packager = Packager::new(RougePublish::new(APP_ID).web(GitHubPages), ".");
    for target in [Target::Linux, Target::Macos, Target::Ios, Target::Android] {
        assert!(matches!(
            packager.run(Action::Doctor, target),
            Err(PublishError::Invalid(message)) if message.contains("not enabled")
        ));
    }
}

#[test]
fn generated_files_pass_framer_check() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempdir()?;
    let mut fs = DiskFs::new(root.path());
    let mut project = Project::new();
    project.apply(
        RougePublish::new(APP_ID)
            .web(GitHubPages)
            .linux(GitHubReleases),
    );
    project.synth_with(&mut fs, Mode::Write)?;
    let report = project.synth_with(&mut fs, Mode::Check)?;
    assert!(report.is_clean(), "{}", report.diff());
    Ok(())
}

#[test]
fn adds_and_removes_only_the_simulator_task() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempdir()?;
    let mut fs = DiskFs::new(root.path());
    let mise_config = root.path().join("mise.toml");
    let existing = "[tasks.hello]\nrun = \"echo hello\"\n";
    fs::write(&mise_config, existing)?;
    let config = RougePublish::new(APP_ID).web(GitHubPages).icon("icon.png");
    let mut project = Project::new();
    project.apply(config.clone().ios(TestFlight::new("0")));
    project.synth_with(&mut fs, Mode::Write)?;

    let generated = fs::read_to_string(&mise_config)?;
    assert!(generated.starts_with(existing));
    assert!(generated.contains("[tasks.ios-sim]"));
    assert!(generated.contains("run = \"cargo rouge run ios\""));
    assert!(!root.path().join("justfile").exists());
    let workflow = fs::read_to_string(root.path().join(WORKFLOW))?;
    assert!(workflow.contains("run: cargo rouge build ios"));
    assert!(!workflow.contains("ios-sim"));
    assert!(!workflow.contains("cargo rouge run ios"));
    let report = project.synth_with(&mut fs, Mode::Check)?;
    assert!(report.is_clean(), "{}", report.diff());

    let mut project = Project::new();
    project.apply(config);
    let report = project.synth_with(&mut fs, Mode::Check)?;
    assert!(!report.is_clean());
    project.synth_with(&mut fs, Mode::Write)?;
    assert_eq!(fs::read_to_string(&mise_config)?, existing);
    let report = project.synth_with(&mut fs, Mode::Check)?;
    assert!(report.is_clean(), "{}", report.diff());
    Ok(())
}

#[test]
fn only_publishes_preview_and_production_channels() -> Result<(), Box<dyn std::error::Error>> {
    let app = tempdir()?;
    fs::create_dir(app.path().join("src"))?;
    fs::write(
        app.path().join("Cargo.toml"),
        "[package]\nname = \"publish-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n",
    )?;
    fs::write(app.path().join("src/lib.rs"), "")?;
    fs::write(
        app.path().join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"publish-fixture\"\nversion = \"0.1.0\"\n",
    )?;
    let packager = Packager::new(
        RougePublish::new(APP_ID)
            .web(GitHubPages)
            .android(PlayInternal),
        app.path(),
    );
    assert!(matches!(
        packager.run(Action::Publish, Target::Web),
        Err(PublishError::Invalid(message)) if message.contains("ROUGE_CHANNEL")
    ));
    assert!(matches!(
        packager.channel(Channel::Preview).run(Action::Publish, Target::Android),
        Err(PublishError::Invalid(message)) if message.contains("Google Play")
    ));
    Ok(())
}

#[test]
fn platform_options_change_the_generated_workflow() -> Result<(), Box<dyn std::error::Error>> {
    let fs = render_preset(
        RougePublish::new(APP_ID)
            .icon("assets/icon.png")
            .web(Web::new(GitHubPages).timeout_minutes(20))
            .linux(Linux::new(GitHubReleases).apt_packages(["libasound2-dev"]))
            .macos(Macos::new(GitHubReleases).runner("macos-15"))
            .ios(
                Ios::new(TestFlight::new("12345"))
                    .runner("macos-26-xlarge")
                    .setup(Step::run("brew install xcbeautify").name("Install xcbeautify")),
            )
            .android(
                Android::new(PlayInternal).target_sdk(37).toolchain(
                    AndroidToolchain::new()
                        .gradle("9.5", "b".repeat(64))
                        .java("21")
                        .ndk("29.0.1"),
                ),
            ),
    )?;
    let workflow = fs.get(WORKFLOW).ok_or_else(|| missing(WORKFLOW))?;
    for expected in [
        "timeout-minutes: 20",
        "apt-get install -y libfontconfig1-dev libasound2-dev",
        "runs-on: macos-15",
        "runs-on: macos-26-xlarge",
        "name: Install xcbeautify",
        "java-version: \"21\"",
    ] {
        assert!(workflow.contains(expected), "missing {expected}");
    }
    Ok(())
}

#[test]
fn desktop_platforms_build_downloads_for_dist_releases() -> Result<(), Box<dyn std::error::Error>> {
    let fs = render_preset(
        RougePublish::new(APP_ID)
            .icon("assets/icon.png")
            .ios(TestFlight::new("12345"))
            .macos(
                Macos::new(GitHubReleases)
                    .setup(Step::run("echo setup").name("Custom setup"))
                    .release_with_dist("app-desktop-v"),
            ),
    )?;
    let workflow = fs.get(WORKFLOW).ok_or_else(|| missing(WORKFLOW))?;
    assert!(!workflow.contains("push:"));
    assert!(!workflow.contains("refs/tags/"));
    assert!(workflow.contains("ROUGE_CHANNEL: ${{ inputs.channel }}\n"));
    assert!(workflow_job(workflow, "macos")?.contains("cargo rouge publish macos"));

    let dist = fs
        .get(DIST_WORKFLOW)
        .ok_or_else(|| missing(DIST_WORKFLOW))?;
    for expected in [
        "on:\n  workflow_call:\n    inputs:\n      plan:\n        required: true\n        type: string\n",
        "ROUGE_CHANNEL: production\n",
        "permissions:\n  contents: read\n",
    ] {
        assert!(dist.contains(expected), "missing {expected} in {dist}");
    }
    let job = workflow_job(dist, "macos")?;
    assert!(job.starts_with("    if: ${{ startsWith(github.ref, 'refs/tags/app-desktop-v') }}\n"));
    assert!(job.contains("    environment: rouge-macos-production\n"));
    assert!(!job.contains("inputs.channel"));
    assert!(!job.contains("contents: write"));
    let steps = [
        "name: Custom setup",
        "name: Install cargo-binstall",
        "run: cargo rouge setup macos",
        "APPLE_CERTIFICATE_BASE64: ${{ secrets.APPLE_CERTIFICATE_BASE64 }}",
        "run: cargo rouge build macos",
        "run: cargo rouge stage macos",
        "name: artifacts-rouge-macos",
        "path: .rouge/out/macos/dist/*",
    ];
    let mut remaining = job;
    for step in steps {
        (_, remaining) = remaining.split_once(step).ok_or_else(|| missing(step))?;
    }

    let fs = render_preset(RougePublish::new(APP_ID).desktop(GitHubReleases))?;
    assert!(fs.get(DIST_WORKFLOW).is_none());
    assert!(fs.get(".github/workflows/rouge-linux-dist.yml").is_none());
    Ok(())
}

#[test]
fn rejects_platform_options_rouge_cannot_build() {
    let ios = || Ios::new(TestFlight::new("12345"));
    for (bad, reason) in vec![
        (
            RougePublish::new(APP_ID).android(Android::new(PlayInternal).min_sdk(24)),
            "API level 30",
        ),
        (
            RougePublish::new(APP_ID).android(Android::new(PlayInternal).target_sdk(27)),
            "target_sdk",
        ),
        (
            RougePublish::new(APP_ID).android(Android::new(PlayInternal).compile_sdk(35)),
            "compile_sdk",
        ),
        (
            RougePublish::new(APP_ID).android(
                Android::new(PlayInternal)
                    .toolchain(AndroidToolchain::new().gradle("9.5", "not-a-digest")),
            ),
            "AndroidToolchain::gradle",
        ),
        (
            RougePublish::new(APP_ID)
                .android(Android::new(PlayInternal).permission("INTERNET\" />")),
            "permission name",
        ),
        (
            RougePublish::new(APP_ID)
                .icon("icon.png")
                .ios(ios().minimum_os("16.4")),
            "iOS 17.0",
        ),
        (
            RougePublish::new(APP_ID)
                .icon("icon.png")
                .ios(ios().devices([])),
            "Device::Phone",
        ),
        (
            RougePublish::new(APP_ID)
                .icon("icon.png")
                .ios(ios().orientations([Orientation::Portrait; 0])),
            "orientation",
        ),
        (
            RougePublish::new(APP_ID).macos(Macos::new(GitHubReleases).minimum_os("latest")),
            "macOS version",
        ),
        (
            RougePublish::new(APP_ID)
                .linux(Linux::new(GitHubReleases).apt_packages(["curl; rm -rf /"])),
            "apt package",
        ),
        (
            RougePublish::new(APP_ID).macos(Macos::new(GitHubReleases).id("com.example.App")),
            "reverse-DNS app ID",
        ),
        (
            RougePublish::new(APP_ID).linux(Linux::new(GitHubReleases).release_with_dist("v*")),
            "release tag prefix",
        ),
        (
            RougePublish::new(APP_ID).macos(Macos::new(GitHubReleases).icon("../icon.png")),
            "repository-relative PNG",
        ),
        (
            RougePublish::new(APP_ID)
                .name("App/Name")
                .macos(GitHubReleases),
            "without / or :",
        ),
    ] {
        match render_preset(bad) {
            Err(framer::FramerError::Invalid { message, .. }) => {
                assert!(message.contains(reason), "{message}");
            }
            other => panic!("expected `{reason}`, got {:?}", other.map(|_| ())),
        }
    }
}

#[test]
fn generates_an_xcode_project_from_typed_ios_options() -> Result<(), Box<dyn std::error::Error>> {
    let fs = render_preset(
        RougePublish::new(APP_ID)
            .name("Fixture")
            .icon("icon.png")
            .ios(
                Ios::new(TestFlight::new("12345"))
                    .minimum_os("17.2.1")
                    .devices([Device::Phone])
                    .orientations([Orientation::Portrait])
                    .info("NSCameraUsageDescription", "Scan receipts")
                    .info("CFBundleSupportedPlatforms", "iPhoneOS")
                    .info("DTSDKName", "iphoneos")
                    .entitlement("aps-environment", "production"),
            ),
    )?;
    let file = |path: &'static str| fs.get(path).ok_or_else(|| missing(path));
    let project = file("ios/RougeApp.xcodeproj/project.pbxproj")?;
    assert!(!project.contains("@@"));
    for setting in [
        "IPHONEOS_DEPLOYMENT_TARGET = \"17.2.1\";",
        "TARGETED_DEVICE_FAMILY = \"1\";",
        "PRODUCT_BUNDLE_IDENTIFIER = \"com.example.app\";",
        "ROUGE_DISPLAY_NAME = \"Fixture\";",
        "CODE_SIGN_ENTITLEMENTS = App.entitlements;",
        "path = \"PrivacyInfo.xcprivacy\";",
    ] {
        assert_eq!(project.matches(setting).count().min(1), 1, "{setting}");
    }
    let info: Value = plist::from_bytes(file("ios/Info.plist")?.as_bytes())?;
    assert!(
        info.as_object()
            .is_some_and(|keys| keys.keys().all(|key| !key.starts_with("DT")))
    );
    for (key, value) in [
        ("CFBundleIdentifier", json!("$(PRODUCT_BUNDLE_IDENTIFIER)")),
        ("CFBundleDisplayName", json!("$(ROUGE_DISPLAY_NAME)")),
        ("CFBundleExecutable", json!("$(EXECUTABLE_NAME)")),
        ("CFBundleVersion", json!("$(CURRENT_PROJECT_VERSION)")),
        ("CFBundleSupportedPlatforms", Value::Null),
        (
            "UISupportedInterfaceOrientations",
            json!(["UIInterfaceOrientationPortrait"]),
        ),
        ("NSCameraUsageDescription", json!("Scan receipts")),
    ] {
        assert_eq!(info[key], value, "{key}");
    }
    let entitlements: Value = plist::from_bytes(file("ios/App.entitlements")?.as_bytes())?;
    assert_eq!(entitlements["aps-environment"], "production");
    let _: Value = plist::from_bytes(file("ios/PrivacyInfo.xcprivacy")?.as_bytes())?;
    assert!(file("ios/cargo.sh")?.contains("cp \"icon.png\""));
    assert!(file(".gitignore")?.contains("/ios/Assets.xcassets/AppIcon.appiconset/icon.png"));
    Ok(())
}

#[test]
fn generates_a_gradle_project_that_builds_the_rust_library()
-> Result<(), Box<dyn std::error::Error>> {
    let fs = render_preset(
        RougePublish::new(APP_ID)
            .name("It's an app")
            .icon("icon.png")
            .package("fixture-app")
            .android(Android::new(PlayInternal).permission("android.permission.INTERNET")),
    )?;
    let file = |path: &'static str| fs.get(path).ok_or_else(|| missing(path));
    let gradle = file("android/build.gradle")?;
    assert!(!gradle.contains("@@"));
    for expected in [
        "id 'com.android.application' version '9.5.1'",
        "namespace 'com.example.app'",
        "compileSdk { version = release(37) }",
        "ndkVersion '28.2.13676358'",
        "minSdk 30",
        "targetSdk 36",
        "env('APP_NAME', 'It\\'s an app')",
        "env('APP_TARGET', 'fixture-app')",
        "'cargo', 'ndk', '-t', 'arm64-v8a', '-P', '30'",
        "'--lib', '--package', 'fixture-app']",
        "from '../icon.png'",
        "implementation 'androidx.games:games-activity:4.4.0'",
        "implementation 'androidx.webkit:webkit:1.18.0'",
        "cargo', 'metadata', '--locked', '--format-version', '1', '--filter-platform', 'aarch64-linux-android",
        "android/src/main/java",
        "proguardFiles getDefaultProguardFile('proguard-android-optimize.txt'), 'proguard-rules.pro'",
    ] {
        assert!(gradle.contains(expected), "missing {expected} in {gradle}");
    }
    let manifest = file("android/src/main/AndroidManifest.xml")?;
    assert!(manifest.contains("<uses-permission android:name=\"android.permission.INTERNET\" />"));
    assert!(manifest.contains("android:icon=\"@drawable/rouge_icon\""));
    assert!(manifest.contains("android:name=\".RougeActivity\""));
    assert!(manifest.contains("android:windowSoftInputMode=\"adjustResize\""));
    let activity = file("android/src/main/java/com/example/app/RougeActivity.java")?;
    assert!(activity.contains("package com.example.app;"));
    assert!(activity.contains("class RougeActivity extends GameActivity"));
    assert!(activity.contains("public void stateChanged(State state, boolean dismissed)"));
    assert!(
        fs.paths()
            .all(|path| path != "android/src/main/java/rouge/webview/WebPage.java")
    );
    assert!(
        file("android/proguard-rules.pro")?.contains("-keep class com.example.app.RougeActivity")
    );
    assert!(
        file("android/gradle/wrapper/gradle-wrapper.properties")?.contains("gradle-9.6.0-bin.zip")
    );
    assert!(file("android/settings.gradle")?.contains("rootProject.name = 'RougeApp'"));
    assert!(file(".gitignore")?.contains("/android/src/*/jniLibs/"));
    let web = render_preset(RougePublish::new(APP_ID).web(GitHubPages))?;
    assert!(
        web.paths()
            .all(|path| !path.starts_with("ios") && !path.starts_with("android"))
    );
    Ok(())
}

#[test]
fn update_publishing_signs_manifests_in_desktop_jobs() -> Result<(), Box<dyn std::error::Error>> {
    let key = public_key()?;
    let fs = render_preset(
        RougePublish::new(APP_ID)
            .icon("assets/icon.png")
            .desktop(GitHubReleases)
            .updates(
                Updates::hosted("https://updates.example.com/app/", key.clone()).upload(
                    Step::run("aws s3 sync .rouge/out/updates s3://bucket/app")
                        .name("Upload updates"),
                ),
            ),
    )?;
    let workflow = fs.get(WORKFLOW).ok_or_else(|| missing(WORKFLOW))?;
    for target in ["linux", "macos"] {
        let job = workflow_job(workflow, target)?;
        let (_, after) = job
            .split_once("name: Publish download")
            .ok_or_else(|| missing("publish step"))?;
        for expected in [
            "ROUGE_UPDATE_SECRET_KEY: ${{ secrets.ROUGE_UPDATE_SECRET_KEY }}",
            "ROUGE_UPDATE_ROLLOUT: ${{ vars.ROUGE_UPDATE_ROLLOUT }}",
            "ROUGE_UPDATE_NOTES: ${{ vars.ROUGE_UPDATE_NOTES }}",
            "ROUGE_UPDATE_MINIMUM_VERSION: ${{ vars.ROUGE_UPDATE_MINIMUM_VERSION }}",
            "name: Upload updates",
            "aws s3 sync .rouge/out/updates s3://bucket/app",
        ] {
            assert!(after.contains(expected), "missing {expected} in {job}");
        }
        let (build, _) = job
            .split_once("name: Publish download")
            .ok_or_else(|| missing("publish step"))?;
        assert!(!build.contains("ROUGE_UPDATE_SECRET_KEY"));
    }
    let plain = render_preset(all_targets())?;
    let plain = plain.get(WORKFLOW).ok_or_else(|| missing(WORKFLOW))?;
    assert!(!plain.contains("ROUGE_UPDATE"));
    Ok(())
}

#[test]
fn rejects_update_settings_rouge_cannot_publish() -> Result<(), Box<dyn std::error::Error>> {
    let key = public_key()?;
    let linux = |updates| {
        RougePublish::new(APP_ID)
            .linux(GitHubReleases)
            .updates(updates)
    };
    for bad in [
        linux(Updates::github("not a key")),
        linux(Updates::github(key.clone()).trust("-----BEGIN OPENSSH PRIVATE KEY-----")),
        linux(Updates::hosted("http://updates.example.com", key.clone())),
        linux(Updates::github(key.clone()).upload(Step::run("true"))),
        linux(
            Updates::hosted("https://updates.example.com", key.clone())
                .permission("id-token", "write"),
        ),
    ] {
        assert!(matches!(
            render_preset(bad),
            Err(framer::FramerError::Invalid { .. })
        ));
    }
    render_preset(linux(Updates::github(key).trust(public_key()?)).macos(GitHubReleases))?;
    Ok(())
}

#[test]
fn dist_releases_sign_updates_and_publish_the_feed_once_released()
-> Result<(), Box<dyn std::error::Error>> {
    let key = public_key()?;
    let upload = Step::run("aws s3 sync .rouge/out/updates s3://bucket/app").name("Upload updates");
    let fs = render_preset(
        RougePublish::new(APP_ID)
            .macos(
                Macos::new(GitHubReleases)
                    .setup(Step::run("echo setup").name("Custom setup"))
                    .release_with_dist("app-desktop-v"),
            )
            .updates(
                Updates::hosted("https://updates.example.com/app", key.clone())
                    .upload(upload)
                    .permission("id-token", "write"),
            ),
    )?;
    let dist = fs
        .get(DIST_WORKFLOW)
        .ok_or_else(|| missing(DIST_WORKFLOW))?;
    let (build, stage) = workflow_job(dist, "macos")?
        .split_once("name: Stage download for dist")
        .ok_or_else(|| missing("stage step"))?;
    for expected in [
        "ROUGE_UPDATE_SECRET_KEY: ${{ secrets.ROUGE_UPDATE_SECRET_KEY }}",
        "ROUGE_UPDATE_ROLLOUT: ${{ vars.ROUGE_UPDATE_ROLLOUT }}",
    ] {
        assert!(stage.contains(expected), "missing {expected} in {stage}");
    }
    assert!(!build.contains("ROUGE_UPDATE_SECRET_KEY"));
    assert!(!stage.contains("Upload updates"));

    let updates = fs
        .get(UPDATES_WORKFLOW)
        .ok_or_else(|| missing(UPDATES_WORKFLOW))?;
    assert!(updates.contains(
        "on:\n  workflow_call:\n    inputs:\n      plan:\n        required: true\n        type: string\n"
    ));
    let job = workflow_job(updates, "macos")?;
    assert!(job.starts_with("    if: ${{ startsWith(github.ref, 'refs/tags/app-desktop-v') }}\n"));
    for expected in [
        "    environment: rouge-macos-production\n",
        "      contents: read\n",
        "      id-token: write\n",
    ] {
        assert!(job.contains(expected), "missing {expected} in {job}");
    }
    assert!(!job.contains("ROUGE_UPDATE_SECRET_KEY"));
    assert!(!job.contains("cargo rouge setup"));
    let mut remaining = job;
    for step in [
        "name: Custom setup",
        "GH_TOKEN: ${{ github.token }}",
        "run: cargo rouge announce macos",
        "name: Upload updates",
    ] {
        (_, remaining) = remaining.split_once(step).ok_or_else(|| missing(step))?;
    }

    let github = render_preset(
        RougePublish::new(APP_ID)
            .macos(Macos::new(GitHubReleases).release_with_dist("app-desktop-v"))
            .updates(Updates::github(key)),
    )?;
    let updates = github
        .get(UPDATES_WORKFLOW)
        .ok_or_else(|| missing(UPDATES_WORKFLOW))?;
    assert!(workflow_job(updates, "macos")?.contains("      contents: write\n"));
    let plain = render_preset(
        RougePublish::new(APP_ID).macos(Macos::new(GitHubReleases).release_with_dist("app-v")),
    )?;
    assert!(plain.get(UPDATES_WORKFLOW).is_none());
    assert!(
        !plain
            .get(DIST_WORKFLOW)
            .is_some_and(|dist| dist.contains("ROUGE_UPDATE"))
    );
    Ok(())
}

#[test]
fn android_checks_play_for_updates_only_when_enabled() -> Result<(), Box<dyn std::error::Error>> {
    let activity = "android/src/main/java/com/example/app/RougeActivity.java";
    let enabled = render_preset(
        RougePublish::new(APP_ID)
            .android(PlayInternal)
            .updates(Updates::github(public_key()?)),
    )?;
    let gradle = enabled
        .get("android/build.gradle")
        .ok_or_else(|| missing("android/build.gradle"))?;
    assert!(gradle.contains("implementation 'com.google.android.play:app-update:2.1.0'"));
    let java = enabled.get(activity).ok_or_else(|| missing(activity))?;
    for method in [
        "public int rougeCheckForUpdate()",
        "public int rougeUpdateState()",
        "public int rougeStartUpdate()",
    ] {
        assert!(java.contains(method), "missing {method}");
    }
    assert!(!java.contains("@@"));
    let disabled = render_preset(RougePublish::new(APP_ID).android(PlayInternal))?;
    let gradle = disabled
        .get("android/build.gradle")
        .ok_or_else(|| missing("android/build.gradle"))?;
    assert!(!gradle.contains("app-update"));
    assert!(!gradle.contains("@@"));
    let java = disabled.get(activity).ok_or_else(|| missing(activity))?;
    assert!(!java.contains("rougeStartUpdate"));
    assert!(!java.contains("@@"));
    Ok(())
}

const APP_ID: &str = "com.example.app";
const WORKFLOW: &str = ".github/workflows/rouge-publish.yml";
const DIST_WORKFLOW: &str = ".github/workflows/rouge-macos-dist.yml";
const UPDATES_WORKFLOW: &str = ".github/workflows/rouge-macos-updates.yml";

fn all_targets() -> RougePublish {
    RougePublish::new(APP_ID)
        .name("App Name")
        .icon("assets/icon.png")
        .web(GitHubPages)
        .desktop(GitHubReleases)
        .ios(TestFlight::new("12345").invite_url("https://testflight.apple.com/join/testCode"))
        .android(PlayInternal)
}

fn missing(path: &str) -> Error {
    Error::other(format!("Missing generated {path}"))
}

fn workflow_job<'a>(workflow: &'a str, id: &str) -> Result<&'a str, Error> {
    let (_, job) = workflow
        .split_once(&format!("\n  {id}:\n"))
        .ok_or_else(|| missing(id))?;
    let len = job
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("    "))
        .map(str::len)
        .sum();
    Ok(&job[..len])
}

fn public_key() -> Result<String, Box<dyn std::error::Error>> {
    Ok(SecretKey::generate()?.public_key().to_string())
}
