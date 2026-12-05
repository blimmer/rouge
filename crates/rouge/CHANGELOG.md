# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.12.3](https://github.com/jcarver989/rouge/compare/rouge-v0.12.2...rouge-v0.12.3) - 2026-12-05

### Other

- updated the following local packages: rouge-widgets

## [0.12.2](https://github.com/jcarver989/rouge/compare/rouge-v0.12.1...rouge-v0.12.2) - 2026-12-05

### Fixed

- *(render)* Pace web frames with the browser

## [0.12.1](https://github.com/jcarver989/rouge/compare/rouge-v0.12.0...rouge-v0.12.1) - 2026-12-05

### Other

- updated the following local packages: rouge-core, rouge-webview, rouge-widgets

## [0.12.0](https://github.com/jcarver989/rouge/compare/rouge-v0.11.2...rouge-v0.12.0) - 2026-12-05

### Added

- *(stories)* Preview widgets in framed containers
- *(web)* Track browser safe areas, keyboard insets, and input kind
- *(widgets)* [**breaking**] Adapt controls and split panes to their container
- *(core)* [**breaking**] Make responsive layout and overlays container-aware

### Other

- *(rouge)* Adopt the reactive runtime test attribute
- *(examples)* Simplify diff syntax tokenization

## [0.11.2](https://github.com/jcarver989/rouge/compare/rouge-v0.11.1...rouge-v0.11.2) - 2026-12-05

### Added

- *(rouge)* Follow the desktop portal's text scale and colour scheme on Linux

### Fixed

- *(rouge)* Enter the app's tokio runtime when running a script

## [0.11.1](https://github.com/jcarver989/rouge/compare/rouge-v0.11.0...rouge-v0.11.1) - 2026-12-04

### Other

- Rich text composer: formatting stored as marks, sent as Markdown ([#48](https://github.com/jcarver989/rouge/pull/48))

## [0.11.0](https://github.com/jcarver989/rouge/compare/rouge-v0.10.0...rouge-v0.11.0) - 2026-12-04

### Added

- *(rouge)* Serve a live session from apps built with devtools
- Run scripts, examples tests and benches without system fonts
- Opt-in bundled emoji font so emoji draw on the web
- [**breaking**] Font roles and an opt-out of system fonts in TextSystem
- Component workbench for stories (rouge-stories) ([#45](https://github.com/jcarver989/rouge/pull/45))

### Fixed

- *(persist)* Keep nothing in app_storage while a script runs

### Other

- Describe live sessions, the rouge command and script storage
- Describe fonts, emoji and the emoji-font feature

## [0.10.0](https://github.com/jcarver989/rouge/compare/rouge-v0.9.1...rouge-v0.10.0) - 2026-12-04

### Added

- *(rouge)* Check the App Store and Google Play for updates
- *(rouge)* Add an updater for desktop apps
- *(rouge-render)* [**breaking**] Hand off resize frames through a presenter
- *(rouge-core)* Pace frames using measured encode time
- *(rouge)* Free render memory on memory warnings and in the background
- *(rouge-core)* [**breaking**] Start in the system appearance and follow it with the root theme
- [**breaking**] Build effect pipelines at startup and catch pipelines built mid-frame ([#37](https://github.com/jcarver989/rouge/pull/37))

### Fixed

- *(rouge)* Present Apple resize frames in the window transaction
- *(rouge)* Wait for the matching frame during native resize
- *(rouge-core)* [**breaking**] Commit window geometry with its layout
- *(rouge-render)* [**breaking**] Evict the glyph atlas when it fills up and draw color emoji ([#35](https://github.com/jcarver989/rouge/pull/35))

### Other

- Describe app updates
- *(rouge)* Check live resize frames on screen
- *(rouge)* Drop per-example theme following now the root theme does it

## [0.9.1](https://github.com/jcarver989/rouge/compare/rouge-v0.9.0...rouge-v0.9.1) - 2026-12-01

### Other

- *(release)* Version each crate independently

## [0.8.0](https://github.com/jcarver989/rouge/compare/rouge-v0.7.0...rouge-v0.8.0) - 2026-11-30

### Added

- *(widgets)* add a code editor widget
- *(rouge)* add phase percentiles to the profile summary
- *(core)* report per-phase frame timings
- *(examples)* add a multiplayer collab example
- *(core)* bind editable to rouge-editor documents
- *(examples)* demonstrate nested sortable queues
- *(core)* [**breaking**] distinguish canceled drags from drops
- *(widgets)* add a pannable web artboard canvas
- *(widgets)* [**breaking**] let full-screen web cards leave room for a dock
- *(webview)* [**breaking**] support isolated content scripts
- *(core)* [**breaking**] coordinate keyboard focus with embedded pages
- *(core)* dispatch trackpad and ctrl-wheel pinch gestures

### Other

- consolidate integration binaries by crate
- *(design)* rewrite design.md as an architectural RFC

## [0.7.0](https://github.com/jcarver989/rouge/compare/rouge-v0.6.0...rouge-v0.7.0) - 2026-11-28

### Added

- *(webview)* add exclusive web views and pages laid out at a fixed size
- *(rouge)* install the window's web engine behind the webview feature

### Other

- *(webview)* describe web views, their engines and their limits

## [0.6.0](https://github.com/jcarver989/rouge/compare/rouge-v0.5.0...rouge-v0.6.0) - 2026-11-25

### Added

- support host-styled widgets, optional grammars, and web size budgets

## [0.4.0](https://github.com/jcarver989/rouge/compare/rouge-v0.3.0...rouge-v0.4.0) - 2026-11-23

### Added

- *(android)* run on a GameActivity host with IME text input and accessibility
- *(ios)* edit text through a UITextInput responder
- *(core)* expose editable text, caret and selection to assistive technology
- *(widgets)* pass input hints from text_input to the platform keyboard
- *(native)* route AccessKit events through each window’s winit adapter

### Other

- describe the mobile hosts, the editor contract and accessible text editing
- *(rouge)* split host plumbing out of the winit runner
- *(core)* key virtual list rows by model identity without enumerating keys
- describe accessibility support and remaining platform gaps
- *(gallery)* require every interactive control to have a role and name
- add AccessKit dependencies for tree consumers and native hosts

## [0.3.0](https://github.com/jcarver989/rouge/compare/rouge-v0.2.0...rouge-v0.3.0) - 2026-11-21

### Added

- *(framer)* [**breaking**] stop generating PUBLISHING.md
- *(rouge)* set desktop app icons from PNGs
- *(core)* expose the keyboard inset and the window scope
- *(widgets)* [**breaking**] add a Stop control for busy composers
- *(framer)* add Rouge app publishing preset

### Fixed

- *(ios)* follow the system appearance

### Other

- migrate workspace tasks from Just to Mise
- describe mobile preview publishing and store promotion
- show and describe the mobile widgets

## [0.2.0](https://github.com/jcarver989/rouge/compare/rouge-v0.1.2...rouge-v0.2.0) - 2026-11-19

### Added

- *(web)* fall back to WebGL2 when WebGPU is unavailable
- *(examples)* refresh TodoMVC with animated rings and waves
- *(examples)* rebuild the component gallery with interactive demos
- *(widgets)* [**breaking**] add responsive sheets and richer control interactions
- *(theme)* refine control colors and improve accent contrast
- *(core)* [**breaking**] expose window presentation and improve touch gestures
- *(rouge)* add Android support

### Fixed

- *(rouge)* tighten the Android surface, JNI and packaging contracts

### Other

- describe adaptive widgets and the updated design system
- unify example launch commands and namespace Just recipes
- *(examples)* extract the shared snapshot camera
- describe Android support and the platform traits
- *(rouge)* [**breaking**] isolate platform code behind Platform traits

## [0.1.1](https://github.com/jcarver989/rouge/compare/rouge-v0.1.0...rouge-v0.1.1) - 2026-11-18

### Added

- *(bench)* replace the bench example with a headless rouge-bench crate
