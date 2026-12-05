# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.2](https://github.com/jcarver989/rouge/compare/rouge-cli-v0.1.1...rouge-cli-v0.1.2) - 2026-12-05

### Other

- *(rouge)* Adopt the reactive runtime test attribute

## [0.1.1](https://github.com/jcarver989/rouge/compare/rouge-cli-v0.1.0...rouge-cli-v0.1.1) - 2026-12-04

### Other

- Rich text composer: formatting stored as marks, sent as Markdown ([#48](https://github.com/jcarver989/rouge/pull/48))

## [0.1.0](https://github.com/jcarver989/rouge/releases/tag/rouge-cli-v0.1.0) - 2026-12-04

### Added

- *(cli)* Add the rouge command for driving running apps
- Component workbench for stories (rouge-stories) ([#45](https://github.com/jcarver989/rouge/pull/45))
- Make verification cheap for agents (outline, steps, explain, work, shots, transcripts) ([#40](https://github.com/jcarver989/rouge/pull/40))
- support host-styled widgets, optional grammars, and web size budgets
- *(framer)* [**breaking**] stop generating PUBLISHING.md
- *(framer)* add Rouge app publishing preset
- *(web)* fall back to WebGL2 when WebGPU is unavailable

### Fixed

- *(rouge-render)* [**breaking**] Evict the glyph atlas when it fills up and draw color emoji ([#35](https://github.com/jcarver989/rouge/pull/35))

### Other

- Build the rouge CLI as a binary on GitHub releases
- Describe live sessions, the rouge command and script storage
- Describe fonts, emoji and the emoji-font feature
- Describe app updates
- *(design)* rewrite design.md as an architectural RFC
- *(webview)* describe web views, their engines and their limits
- describe the mobile hosts, the editor contract and accessible text editing
- describe accessibility support and remaining platform gaps
- migrate workspace tasks from Just to Mise
- describe mobile preview publishing and store promotion
- show and describe the mobile widgets
- describe adaptive widgets and the updated design system
- unify example launch commands and namespace Just recipes
- describe Android support and the platform traits
- prepare crates for publishing to crates.io
- *(widgets)* fold rouge-picker into rouge-widgets
- relicense under MIT and add crate publishing metadata
- remove cross-crate development dependency cycles
- add a README
