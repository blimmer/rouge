use framer::github::Step;
use framer::testing::render_preset;
use framer::{DiskFs, MemoryFs, Mode, Project};
use rouge_framer::{
    Action, Android, AndroidToolchain, Channel, Device, GitHubPages, GitHubReleases, Ios, Linux,
    Macos, Orientation, Packager, PlayInternal, PublishError, RougePublish, Target, TestFlight,
    Updates, Web,
};
use rouge_update::SecretKey;
use serde_json::{Value, json};
use std::error::Error;
use std::fs;
use std::io::Error as IoError;
use tempfile::tempdir;

#[test]
fn only_generates_enabled_targets() -> TestResult {
    let fs = render_preset(RougePublish::new(APP_ID).web(GitHubPages))?;
    let workflow = file(&fs, WORKFLOW)?;
    assert!(fs.get("PUBLISHING.md").is_none());
    workflow.has(&[
        "options: [all, web]",
        "actions/deploy-pages@d6db90164ac5ed86f2b6aed7e0febac5b3c0c03e",
    ]);
    workflow.lacks(&["secrets.", "cargo rouge build ios"]);
    workflow.ordered(&[
        "sudo apt-get update && sudo apt-get install -y binaryen brotli",
        "taiki-e/install-action@",
        "run: cargo rouge build web",
        "run: cargo rouge stage web",
        "actions/upload-pages-artifact@",
        "actions/deploy-pages@",
        "run: cargo rouge publish web",
    ])?;
    assert!(fs.get("mise.toml").is_none());
    assert!(fs.paths().all(|path| !path.starts_with(".rouge")));
    Ok(())
}

#[test]
fn renders_a_full_default_branch_workflow() -> TestResult {
    let fs = render_preset(all_targets())?;
    let workflow = file(&fs, WORKFLOW)?;
    workflow.has(&[
        "options: [all, web, linux, macos, ios, android]",
        "ROUGE_CHANNEL: ${{ inputs.channel }}",
        "ROUGE_BUILD_NUMBER: ${{ inputs.build_number || github.run_number }}",
        "permissions:\n  contents: read",
    ]);
    workflow.lacks(&[
        "@@",
        "pull_request",
        "secrets.IOS_PROFILE_BASE64",
        "PLAY_SERVICE_ACCOUNT_JSON",
    ]);
    assert_eq!(
        workflow
            .text
            .matches("github.event.repository.default_branch")
            .count(),
        6
    );
    assert_eq!(workflow.text.matches("id-token: write").count(), 2);
    for target in ["web", "linux", "macos"] {
        let job = workflow.job(target)?;
        job.has(&[
            &format!("run: cargo rouge build {target}"),
            &format!("run: cargo rouge publish {target}"),
        ]);
        assert_eq!(job.text.contains("id-token: write"), target == "web");
        job.lacks(&["include-hidden-files"]);
    }
    for (target, secret) in [
        ("ios", "APPLE_API_KEY"),
        ("android", "ANDROID_UPLOAD_KEYSTORE_BASE64"),
    ] {
        let job = workflow.job(target)?;
        job.has(&[
            "inputs.channel != 'production'",
            &format!("inputs.target == '{target}'"),
            &format!("inputs.channel == 'preview' && secrets.{secret} || ''"),
            "include-hidden-files",
        ]);
        assert_eq!(
            job.text
                .matches(&format!("run: cargo rouge build {target}"))
                .count(),
            1
        );
        job.lacks(&["id-token: write"]);
        for line in job.text.lines().filter(|line| line.contains("secrets.")) {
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
        workflow
            .job(target)?
            .ordered(&["name: Install cargo-binstall", setup])?;
    }
    workflow.job("linux")?.lacks(&["cargo-binstall"]);
    let preview = workflow.job("android-preview")?;
    preview.has(&[
        "inputs.channel == 'preview'",
        "rouge-android-preview",
        "id-token: write",
        "google-github-actions/auth@",
        "vars.GOOGLE_PLAY_WORKLOAD_IDENTITY_PROVIDER",
        "vars.GOOGLE_PLAY_SERVICE_ACCOUNT",
        "steps.auth.outputs.credentials_file_path",
        "r0adkll/upload-google-play@",
        "packageName: com.example.app",
    ]);
    preview.lacks(&["secrets.", "github.run_attempt"]);
    if let Some(path) = std::env::var_os("ROUGE_TEST_WORKFLOW") {
        fs::write(path, workflow.text)?;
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
fn adds_the_packaging_command_as_a_cargo_alias() -> TestResult {
    let fs = render_preset(RougePublish::new(APP_ID).web(GitHubPages))?;
    file(&fs, ".cargo/config.toml")?
        .has(&["rouge = \"run --quiet --locked --manifest-path .framer/Cargo.toml --\""]);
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
fn generated_files_pass_framer_check() -> TestResult {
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
fn adds_and_removes_only_the_simulator_task() -> TestResult {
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
fn only_publishes_preview_and_production_channels() -> TestResult {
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
fn platform_options_change_the_generated_workflow() -> TestResult {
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
    file(&fs, WORKFLOW)?.has(&[
        "timeout-minutes: 20",
        "apt-get install -y libfontconfig1-dev libasound2-dev",
        "runs-on: macos-15",
        "runs-on: macos-26-xlarge",
        "name: Install xcbeautify",
        "java-version: \"21\"",
    ]);
    Ok(())
}

#[test]
fn desktop_platforms_build_downloads_for_dist_releases() -> TestResult {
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
    let workflow = file(&fs, WORKFLOW)?;
    workflow.lacks(&["push:", "refs/tags/"]);
    workflow.has(&["ROUGE_CHANNEL: ${{ inputs.channel }}\n"]);
    workflow.job("macos")?.has(&["cargo rouge publish macos"]);

    let dist = file(&fs, DIST_WORKFLOW)?;
    dist.has(&[
        "on:\n  workflow_call:\n    inputs:\n      plan:\n        required: true\n        type: string\n",
        "ROUGE_CHANNEL: production\n",
        "permissions:\n  contents: read\n",
    ]);
    let job = dist.job("macos")?;
    assert!(
        job.text
            .starts_with("    if: ${{ startsWith(github.ref, 'refs/tags/app-desktop-v') }}\n")
    );
    job.has(&["    environment: rouge-macos-production\n"]);
    job.lacks(&["inputs.channel", "contents: write"]);
    job.ordered(&[
        "name: Custom setup",
        "name: Install cargo-binstall",
        "run: cargo rouge setup macos",
        "APPLE_CERTIFICATE_BASE64: ${{ secrets.APPLE_CERTIFICATE_BASE64 }}",
        "run: cargo rouge build macos",
        "run: cargo rouge stage macos",
        "name: artifacts-rouge-macos",
        "path: .rouge/out/macos/dist/*",
    ])?;

    let fs = render_preset(RougePublish::new(APP_ID).desktop(GitHubReleases))?;
    assert!(fs.get(DIST_WORKFLOW).is_none());
    assert!(fs.get(".github/workflows/rouge-linux-dist.yml").is_none());
    Ok(())
}

#[test]
fn rejects_platform_options_rouge_cannot_build() {
    let app = || RougePublish::new(APP_ID);
    let android = || Android::new(PlayInternal);
    let linux = || Linux::new(GitHubReleases);
    let macos = || Macos::new(GitHubReleases);
    let ios = || Ios::new(TestFlight::new("12345"));
    let ios_app = || app().icon("icon.png");
    let gradle = AndroidToolchain::new().gradle("9.5", "not-a-digest");
    for (bad, reason) in vec![
        (app().android(android().min_sdk(24)), "API level 30"),
        (app().android(android().target_sdk(27)), "target_sdk"),
        (app().android(android().compile_sdk(35)), "compile_sdk"),
        (
            app().android(android().toolchain(gradle)),
            "AndroidToolchain::gradle",
        ),
        (
            app().android(android().permission("INTERNET\" />")),
            "permission name",
        ),
        (ios_app().ios(ios().minimum_os("16.4")), "iOS 17.0"),
        (ios_app().ios(ios().devices([])), "Device::Phone"),
        (
            ios_app().ios(ios().orientations([Orientation::Portrait; 0])),
            "orientation",
        ),
        (app().macos(macos().minimum_os("latest")), "macOS version"),
        (
            app().linux(linux().apt_packages(["curl; rm -rf /"])),
            "apt package",
        ),
        (
            app().macos(macos().id("com.example.App")),
            "reverse-DNS app ID",
        ),
        (
            app().linux(linux().release_with_dist("v*")),
            "release tag prefix",
        ),
        (
            app().macos(macos().icon("../icon.png")),
            "repository-relative PNG",
        ),
        (
            app().name("App/Name").macos(GitHubReleases),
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
fn generates_an_xcode_project_from_typed_ios_options() -> TestResult {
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
    let project = file(&fs, "ios/RougeApp.xcodeproj/project.pbxproj")?;
    project.lacks(&["@@"]);
    project.has(&[
        "IPHONEOS_DEPLOYMENT_TARGET = \"17.2.1\";",
        "TARGETED_DEVICE_FAMILY = \"1\";",
        "PRODUCT_BUNDLE_IDENTIFIER = \"com.example.app\";",
        "ROUGE_DISPLAY_NAME = \"Fixture\";",
        "CODE_SIGN_ENTITLEMENTS = App.entitlements;",
        "path = \"PrivacyInfo.xcprivacy\";",
    ]);
    let info: Value = plist::from_bytes(file(&fs, "ios/Info.plist")?.text.as_bytes())?;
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
    let entitlements: Value =
        plist::from_bytes(file(&fs, "ios/App.entitlements")?.text.as_bytes())?;
    assert_eq!(entitlements["aps-environment"], "production");
    let _: Value = plist::from_bytes(file(&fs, "ios/PrivacyInfo.xcprivacy")?.text.as_bytes())?;
    file(&fs, "ios/cargo.sh")?.has(&["cp \"icon.png\""]);
    file(&fs, ".gitignore")?.has(&["/ios/Assets.xcassets/AppIcon.appiconset/icon.png"]);
    Ok(())
}

#[test]
fn generates_a_gradle_project_that_builds_the_rust_library() -> TestResult {
    let fs = render_preset(
        RougePublish::new(APP_ID)
            .name("It's an app")
            .icon("icon.png")
            .package("fixture-app")
            .android(Android::new(PlayInternal).permission("android.permission.INTERNET")),
    )?;
    let gradle = file(&fs, "android/build.gradle")?;
    gradle.lacks(&["@@"]);
    gradle.has(&[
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
    ]);
    file(&fs, "android/src/main/AndroidManifest.xml")?.has(&[
        "<uses-permission android:name=\"android.permission.INTERNET\" />",
        "android:icon=\"@drawable/rouge_icon\"",
        "android:name=\".RougeActivity\"",
        "android:windowSoftInputMode=\"adjustResize\"",
    ]);
    file(
        &fs,
        "android/src/main/java/com/example/app/RougeActivity.java",
    )?
    .has(&[
        "package com.example.app;",
        "class RougeActivity extends GameActivity",
        "public void stateChanged(State state, boolean dismissed)",
    ]);
    assert!(
        fs.paths()
            .all(|path| path != "android/src/main/java/rouge/webview/WebPage.java")
    );
    file(&fs, "android/proguard-rules.pro")?.has(&["-keep class com.example.app.RougeActivity"]);
    file(&fs, "android/gradle/wrapper/gradle-wrapper.properties")?.has(&["gradle-9.6.0-bin.zip"]);
    file(&fs, "android/settings.gradle")?.has(&["rootProject.name = 'RougeApp'"]);
    file(&fs, ".gitignore")?.has(&["/android/src/*/jniLibs/"]);
    let web = render_preset(RougePublish::new(APP_ID).web(GitHubPages))?;
    assert!(
        web.paths()
            .all(|path| !path.starts_with("ios") && !path.starts_with("android"))
    );
    Ok(())
}

#[test]
fn update_publishing_signs_manifests_in_desktop_jobs() -> TestResult {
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
    let workflow = file(&fs, WORKFLOW)?;
    for target in ["linux", "macos"] {
        let (build, after) = workflow.job(target)?.split("name: Publish download")?;
        build.lacks(&["ROUGE_UPDATE_SECRET_KEY"]);
        after.has(&[
            "ROUGE_UPDATE_SECRET_KEY: ${{ secrets.ROUGE_UPDATE_SECRET_KEY }}",
            "ROUGE_UPDATE_ROLLOUT: ${{ vars.ROUGE_UPDATE_ROLLOUT }}",
            "ROUGE_UPDATE_NOTES: ${{ vars.ROUGE_UPDATE_NOTES }}",
            "ROUGE_UPDATE_MINIMUM_VERSION: ${{ vars.ROUGE_UPDATE_MINIMUM_VERSION }}",
            "name: Upload updates",
            "aws s3 sync .rouge/out/updates s3://bucket/app",
        ]);
    }
    let plain = render_preset(all_targets())?;
    file(&plain, WORKFLOW)?.lacks(&["ROUGE_UPDATE"]);
    Ok(())
}

#[test]
fn rejects_update_settings_rouge_cannot_publish() -> TestResult {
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
fn dist_releases_sign_updates_and_publish_the_feed_once_released() -> TestResult {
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
    let (build, stage) = file(&fs, DIST_WORKFLOW)?
        .job("macos")?
        .split("name: Stage download for dist")?;
    stage.has(&[
        "ROUGE_UPDATE_SECRET_KEY: ${{ secrets.ROUGE_UPDATE_SECRET_KEY }}",
        "ROUGE_UPDATE_ROLLOUT: ${{ vars.ROUGE_UPDATE_ROLLOUT }}",
    ]);
    build.lacks(&["ROUGE_UPDATE_SECRET_KEY"]);
    stage.lacks(&["Upload updates"]);

    let updates = file(&fs, UPDATES_WORKFLOW)?;
    updates.has(&["on:\n  workflow_call:\n    inputs:\n      plan:\n        required: true\n        type: string\n"]);
    let job = updates.job("macos")?;
    assert!(
        job.text
            .starts_with("    if: ${{ startsWith(github.ref, 'refs/tags/app-desktop-v') }}\n")
    );
    job.has(&[
        "    environment: rouge-macos-production\n",
        "      contents: read\n",
        "      id-token: write\n",
    ]);
    job.lacks(&["ROUGE_UPDATE_SECRET_KEY", "cargo rouge setup"]);
    job.ordered(&[
        "name: Custom setup",
        "GH_TOKEN: ${{ github.token }}",
        "run: cargo rouge announce macos",
        "name: Upload updates",
    ])?;

    let github = render_preset(
        RougePublish::new(APP_ID)
            .macos(Macos::new(GitHubReleases).release_with_dist("app-desktop-v"))
            .updates(Updates::github(key)),
    )?;
    file(&github, UPDATES_WORKFLOW)?
        .job("macos")?
        .has(&["      contents: write\n"]);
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
fn android_checks_play_for_updates_only_when_enabled() -> TestResult {
    let activity = "android/src/main/java/com/example/app/RougeActivity.java";
    let enabled = render_preset(
        RougePublish::new(APP_ID)
            .android(PlayInternal)
            .updates(Updates::github(public_key()?)),
    )?;
    file(&enabled, "android/build.gradle")?
        .has(&["implementation 'com.google.android.play:app-update:2.1.0'"]);
    let java = file(&enabled, activity)?;
    java.has(&[
        "public int rougeCheckForUpdate()",
        "public int rougeUpdateState()",
        "public int rougeStartUpdate()",
    ]);
    java.lacks(&["@@"]);
    let disabled = render_preset(RougePublish::new(APP_ID).android(PlayInternal))?;
    file(&disabled, "android/build.gradle")?.lacks(&["app-update", "@@"]);
    file(&disabled, activity)?.lacks(&["rougeStartUpdate", "@@"]);
    Ok(())
}

type TestResult = Result<(), Box<dyn Error>>;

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

#[derive(Clone)]
struct Output<'a> {
    location: String,
    text: &'a str,
}

fn file<'a>(fs: &'a MemoryFs, path: &str) -> Result<Output<'a>, IoError> {
    let text = fs
        .get(path)
        .ok_or_else(|| IoError::other(format!("missing generated file {path}")))?;
    Ok(Output {
        location: path.to_owned(),
        text,
    })
}

impl<'a> Output<'a> {
    fn split_text(&self, text: &'a str, marker: &str) -> Result<(&'a str, &'a str), IoError> {
        text.split_once(marker)
            .ok_or_else(|| IoError::other(format!("{}: missing {marker:?}", self.location)))
    }

    fn job(&self, id: &str) -> Result<Self, IoError> {
        let (_, body) = self.split_text(self.text, &format!("\n  {id}:\n"))?;
        let len = body
            .split_inclusive('\n')
            .take_while(|line| line.starts_with("    "))
            .map(str::len)
            .sum();
        Ok(Self {
            location: format!("{} job {id}", self.location),
            text: &body[..len],
        })
    }

    fn split(self, marker: &str) -> Result<(Self, Self), IoError> {
        let (before, after) = self.split_text(self.text, marker)?;
        Ok((
            Self {
                text: before,
                ..self.clone()
            },
            Self {
                text: after,
                ..self
            },
        ))
    }

    fn ordered(&self, steps: &[&str]) -> Result<(), IoError> {
        let mut remaining = self.text;
        for step in steps {
            (_, remaining) = self.split_text(remaining, step)?;
        }
        Ok(())
    }

    #[track_caller]
    fn has(&self, expected: &[&str]) {
        let Self { location, text } = self;
        for part in expected {
            assert!(text.contains(part), "{location}: missing {part:?}");
        }
    }

    #[track_caller]
    fn lacks(&self, forbidden: &[&str]) {
        let Self { location, text } = self;
        for part in forbidden {
            assert!(!text.contains(part), "{location}: unexpected {part:?}");
        }
    }
}

fn public_key() -> Result<String, Box<dyn Error>> {
    Ok(SecretKey::generate()?.public_key().to_string())
}
