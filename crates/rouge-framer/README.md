# rouge-framer

`rouge-framer` generates a GitHub Actions publishing workflow and a `cargo rouge` command for running and packaging your app.

## Setup

1. Install Framer with `cargo install cargo-framer`. If your repository has no `.framer/` directory, run `cargo framer init` from the root.
2. In `.framer/Cargo.toml`, set `framer = "0.1.4"` and add `rouge-framer` under `[dependencies]`. Do not add it to your app's manifest.
3. Apply `RougePublish` in `.framer/src/main.rs`. Call `rouge_framer::run(&project)` instead of `project.synth()` so the entry point can also handle `cargo rouge` commands.

```rust,no_run
use framer::Project;
use rouge_framer::{GitHubPages, GitHubReleases, RougePublish};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut project = Project::new();
    project.apply(
        RougePublish::new("com.example.myapp")
            .web(GitHubPages)
            .linux(GitHubReleases),
    );
    rouge_framer::run(&project)
}
```

Run `cargo framer` from the repository root and commit the generated files. For mobile targets these include native projects in `ios/` and `android/` whose builds call cargo, so Xcode, Android Studio and Gradle work on them directly. Run the workflow with the `check` channel to build without release credentials. To build locally, run `cargo rouge build web` or replace `web` with another enabled target. Run `cargo framer --check` in CI to catch stale generated files.

## Targets

| Configuration | Publishes to |
| --- | --- |
| `.web(GitHubPages)` | GitHub Pages |
| `.linux(GitHubReleases)` | GitHub Releases (x86-64 Linux) |
| `.macos(GitHubReleases)` | GitHub Releases (Apple Silicon) |
| `.ios(TestFlight::new("1234567890"))` | `TestFlight` and the App Store. Use your app's numeric Apple ID from App Store Connect. |
| `.android(PlayInternal)` | Google Play internal testing and production |

Use `.desktop(GitHubReleases)` to enable both Linux and macOS; each can be selected independently in the workflow. For iOS, set `.icon("assets/app-icon.png")` to an opaque 1024 × 1024 PNG. For Android, provide a `cdylib` that exports Rouge's `android_main` entry point.

If the workspace has more than one default package, select one with `.package(...)`. Use `.binary(...)` or `.android_library(...)` if the selected package has multiple targets of the required kind.

Pass a platform builder to change its defaults. For example, `.linux(Linux::new(GitHubReleases).apt_packages(["libasound2-dev"]))` adds a Linux build dependency. Every platform builder accepts `runner`, `timeout_minutes`, and `setup`.

## Desktop apps

A desktop app can live in a different crate from the mobile one. `Linux` and `Macos` accept `.package(...)`, `.binary(...)`, `.id(...)` and `.icon(...)`, which override the `RougePublish` settings for that platform only:

```rust,ignore
RougePublish::new("com.example.myapp")
    .package("myapp-mobile")
    .ios(TestFlight::new("1234567890"))
    .macos(Macos::new(GitHubReleases).package("myapp-desktop").id("com.example.myapp.desktop"))
```

Releases published by hand from the workflow are tagged `<package>-<platform>-v<version>`.

To ship a desktop download in the GitHub release [dist](https://opensource.axo.dev/cargo-dist/) creates for a tag, such as the `myapp-desktop-v1.2.0` tags release-plz pushes, add `.release_with_dist("myapp-desktop-v")` and list the generated workflow in dist's config:

```toml
[dist]
local-artifacts-jobs = ["./rouge-macos-dist"]
```

`rouge-<platform>-dist.yml` builds and signs the production package only for tags with that prefix, checks the tag matches the package version, and hands the package and its checksum to dist, which publishes them with its own artifacts in one release. Its job runs in the `rouge-<platform>-production` environment, so keep the signing secrets there.

The macOS download is a disk image holding `<name>.app` next to a link to `/Applications`. The app is signed with the hardened runtime, then the disk image is signed, notarized and stapled. Publishing needs a Developer ID Application certificate exported as a `.p12` (`APPLE_CERTIFICATE_BASE64`, base64-encoded, and `APPLE_CERTIFICATE_PASSWORD`) and an App Store Connect API key for notarization (`APPLE_API_KEY`, `APPLE_KEY_ID`, `APPLE_ISSUER_ID`).

## Updates

Desktop apps can update themselves when the app opts in with `rouge`'s `updater` feature and `provide_updater(updates!())`, and `RougePublish` is told where updates live. Updates are off unless both are set. Packages built with the `check` channel never update.

1. Run `ssh-keygen -t ed25519 -N "" -f rouge-update-key`. Save the contents of `rouge-update-key` as the `ROUGE_UPDATE_SECRET_KEY` secret in the `rouge-<platform>-preview` and `rouge-<platform>-production` environments. Never commit it.
2. Pass the public key, the contents of `rouge-update-key.pub`, to `Updates` in `.framer/src/main.rs`:

```rust,ignore
RougePublish::new("com.example.myapp")
    .icon("assets/app-icon.png")
    .desktop(GitHubReleases)
    .updates(Updates::github("ssh-ed25519 AAAA…"))
```

`Updates::github` needs the package's `repository` in `Cargo.toml` to be its `https://github.com/OWNER/REPO` URL. Each publish signs an app- and channel-specific manifest, attaches it to the versioned release alongside the package and checksum, then uploads it to a release tagged `<package>-updates`, replacing the previous `<platform>-<channel>.json`. A retry for an existing tag verifies its commit, signed manifest, and original package before publishing the feed. It does not replace the versioned download with a rebuild.

To serve updates from your own host, such as S3 or a CDN, use `Updates::hosted` with an `https` base URL and add steps that upload `.rouge/out/updates/`. They run in each desktop job after publishing:

```rust,ignore
Updates::hosted("https://updates.example.com/myapp", "ssh-ed25519 AAAA…").upload(
    Step::run("aws s3 sync .rouge/out/updates s3://my-bucket/myapp")
        .env("AWS_ACCESS_KEY_ID", "${{ secrets.AWS_ACCESS_KEY_ID }}")
        .env("AWS_SECRET_ACCESS_KEY", "${{ secrets.AWS_SECRET_ACCESS_KEY }}"),
)
```

The manifest is `<platform>-<channel>.json` and each download is under `artifacts/<sha256>/`, both relative to the base URL. Do not sync with `--delete`, because the Linux and macOS jobs each upload only their own files.

To rotate keys, add the new public key with `.trust(...)`, ship a release, then sign with the new secret key. `ROUGE_UPDATE_SECRET_KEY` may hold several private keys one after another; the manifest carries a signature from each.

Set these GitHub variables, per environment if you like, to change what a publish offers. Each is optional.

| Variable | Effect |
| --- | --- |
| `ROUGE_UPDATE_NOTES` | Release notes shown with the update. |
| `ROUGE_UPDATE_ROLLOUT` | Fraction from 0 to 1 of installs that see the update. The fraction is signed into the manifest when the release is published. |
| `ROUGE_UPDATE_MINIMUM_VERSION` | Installs older than this version must update, whatever the rollout. |

The update is the download each release already publishes: the disk image on macOS and the `.tar.gz` on Linux.

Jobs that run upload steps get `contents` access only. Add `.permission(...)` for anything else they need, such as `.permission("id-token", "write")` to assume an AWS role through GitHub's OIDC provider.

### Updates for dist releases

With `.release_with_dist(...)`, `rouge-<platform>-dist.yml` also signs the manifest and hands it to dist with the download, so the versioned release carries it. Nothing reaches the feed until dist has published the release. Then `rouge-<platform>-updates.yml` runs `cargo rouge announce <platform>`. That checks the released manifest against the release's download and publishes it: GitHub-hosted feeds upload it to the `<package>-updates` release, and hosted feeds lay it out in `.rouge/out/updates/` for the upload steps that follow. List both workflows in dist's config. If you added `.permission(...)`, grant it to the post-announce job too, because dist gives custom jobs only the release workflow's permissions:

```toml
[dist]
local-artifacts-jobs = ["./rouge-macos-dist"]
post-announce-jobs = ["./rouge-macos-updates"]
github-custom-job-permissions = { "rouge-macos-updates" = { contents = "read", id-token = "write" } }
```

Both jobs run in the `rouge-<platform>-production` environment. Only the dist job signs, so it alone reads `ROUGE_UPDATE_SECRET_KEY`.

Phones update through their stores. With `Updates` set, the Android project adds Google Play's in-app update library so the app can start Play's update flow.

## Run on the iOS Simulator

Apps with `.ios(...)` get a `mise run ios-sim` task after Framer synthesis. Install [Mise](https://mise.jdx.dev) and run `mise trust` from your app’s checkout to use the task. Use an Apple Silicon Mac with full Xcode selected and a compatible iOS simulator runtime installed in Xcode.

```sh
mise run ios-sim
ROUGE_IOS_DEVICE="iPhone 17 Pro" mise run ios-sim
cargo rouge run ios --device "iPhone 17 Pro"  # without Mise
```

The command builds the `ios/` project for the simulator with `xcodebuild` (output in `.rouge/out/ios-sim/`), opens Simulator, then installs and launches the app. By default it prefers a compatible booted simulator, then the newest compatible runtime. Use a name or UDID to override the selection; use a UDID if the name is ambiguous (`xcrun simctl list devices available`). No Apple account, valid App Store Connect ID, or distribution signing is needed. `cargo rouge build ios` still builds a separate device package.

## Run on Android

Set `ANDROID_HOME`, install the Android SDK command-line tools and JDK, and connect an arm64 device or emulator with debugging enabled.

```sh
cargo rouge setup android
cargo rouge run android --device <adb-serial>
```

You can omit `--device` when exactly one device is online, or set `ANDROID_SERIAL`. This runs the `android/` project's `assembleDebug`, then installs and launches the debug APK; it does not sign or publish a Play release.

## Promote a tested mobile build

`preview` uploads a signed build to App Store Connect or Play internal testing. Wait for store processing and test that build, then select the same build in the store console to submit and release it. The mobile jobs do not run for `production`, so nothing is rebuilt or uploaded twice. Desktop and web publishing are unchanged.
