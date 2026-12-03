# rouge-update

`rouge-update` checks for, downloads and installs updates to Rouge apps. Most apps use it through `rouge`'s `updater` feature and publish updates with `rouge-framer`, so they do not depend on this crate directly.

## Manifests

An update feed is one JSON file per platform and channel. It holds a signed manifest:

```json
{
  "payload": "{\"app\":\"com.example.myapp\",\"channel\":\"production\",\"version\":\"1.4.0\",\"minimum_version\":\"1.2.0\",\"rollout\":0.25,\"artifacts\":{\"macos-aarch64\":{\"url\":\"MyApp-1.4.0-macos-arm64.dmg\",\"size\":1234,\"sha256\":\"…\"}}}",
  "signatures": ["…"]
}
```

`payload` is the manifest exactly as it was signed. Each entry in `signatures` is an Ed25519 signature of those bytes. An app trusts a manifest if any signature is made by one of its trusted public keys, so a new key can sign alongside the old one while apps move over.

| Field | Meaning |
| --- | --- |
| `app`, `channel` | Required. Clients reject manifests for another app ID or channel, even when the signature is trusted. |
| `version` | The version on offer. Apps only offer versions newer than their own. |
| `notes` | Optional release notes. |
| `minimum_version` | Optional. Apps older than this must update; the offer ignores `rollout`. |
| `rollout` | Optional fraction from 0 to 1. Each install keeps a random bucket and sees the update once its bucket is below the fraction. A partial, non-required rollout cannot be offered without persistent bucket storage. |
| `artifacts` | Downloads by target (`macos-aarch64`, `linux-x86_64`). `url` may be relative to the manifest. |

Signing the whole manifest, not each download, means a host cannot serve an older release as if it were new.

## Keys

Manifests are signed with an Ed25519 SSH key without a passphrase, as written by `ssh-keygen -t ed25519 -N ""`. The app trusts the `ssh-ed25519` line from the `.pub` file; keep the private key out of the repository. `rouge-framer` describes setting up keys for publishing.

## Installing

`Installer::current()` finds the running copy of the app. On macOS it replaces the `.app` bundle with the one in the downloaded disk image, after checking that the update is signed by the same Apple team as the running app. On Linux it replaces the running binary with the one in the downloaded `.tar.gz`. Each download owns a private temporary directory beside the app until it is installed or dropped. Installation uses one atomic rename on Linux or an atomic bundle exchange on macOS. Copies that cannot replace themselves, such as Flatpak and Snap installs or apps run from a disk image, report `UpdateError::Unsupported`.
