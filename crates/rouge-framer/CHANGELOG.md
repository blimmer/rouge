# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.10.2](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.10.1...rouge-framer-v0.10.2) - 2026-12-05

### Fixed

- *(framer)* Skip unusable web postprocessing tools

## [0.10.1](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.10.0...rouge-framer-v0.10.1) - 2026-12-05

### Other

- *(framer)* Simplify generated workflow assertions

## [0.10.0](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.9.1...rouge-framer-v0.10.0) - 2026-12-04

### Added

- *(rouge-framer)* Add Google Play in-app updates to Android projects
- *(rouge-framer)* Publish signed updates for desktop apps

### Other

- Describe app updates

## [0.9.1](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.9.0...rouge-framer-v0.9.1) - 2026-12-01

### Other

- *(release)* Version each crate independently

## [0.9.0](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.8.3...rouge-framer-v0.9.0) - 2026-12-01

### Added

- *(rouge-framer)* [**breaking**] Integrate desktop releases with cargo-dist

### Fixed

- *(rouge-framer)* Let install-action's pinned manifest choose the cargo-binstall version
- *(rouge-framer)* Install cargo-binstall with taiki-e/install-action

### Other

- *(rouge-framer)* Install prebuilt tool binaries with cargo-binstall

## [0.8.2](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.8.1...rouge-framer-v0.8.2) - 2026-11-30

### Fixed

- *(rouge-framer)* Do not put rouge in the release name of a downstream appd

## [0.8.1](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.8.0...rouge-framer-v0.8.1) - 2026-11-30

### Added

- *(rouge-framer)* Enable mac singing and publishing

## [0.8.0](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.7.0...rouge-framer-v0.8.0) - 2026-11-30

### Fixed

- *(framer)* package the Android WebView bridge from rouge-webview

### Other

- consolidate integration binaries by crate

## [0.7.0](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.6.0...rouge-framer-v0.7.0) - 2026-11-28

### Added

- *(webview)* fade a page with page_opacity
- *(framer)* generate the Android half of the web view engine

## [0.6.0](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.5.0...rouge-framer-v0.6.0) - 2026-11-25

### Added

- support host-styled widgets, optional grammars, and web size budgets

### Fixed

- *(ci)* restore generated syntax checks and web packaging test

## [0.4.0](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.3.0...rouge-framer-v0.4.0) - 2026-11-23

### Added

- *(framer)* package Android apps on a generated GameActivity

### Other

- *(framer)* turn the mobile smoke fixture into a form
- *(ios)* raise the deployment floor to iOS 17

## [0.3.0](https://github.com/jcarver989/rouge/compare/rouge-framer-v0.2.0...rouge-framer-v0.3.0) - 2026-11-21

### Added

- *(framer)* [**breaking**] stop generating PUBLISHING.md
- *(framer)* [**breaking**] generate a Mise task for the iOS simulator
- *(framer)* [**breaking**] build mobile apps from generated Xcode and Gradle projects
- *(framer)* run the app on the iOS Simulator
- *(framer)* make Linux and macOS independently selectable
- *(framer)* add Rouge app publishing preset

### Fixed

- *(framer)* verify desktop release artifacts before upload
- *(framer)* isolate signing credentials from tool installation
- *(framer)* promote Pages state only after deployment

### Other

- *(framer)* add a mobile smoke fixture app
- *(framer)* remove unused publishing templates
- *(framer)* explain how to sign the first Google Play upload
