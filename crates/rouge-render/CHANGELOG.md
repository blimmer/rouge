# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.11.2](https://github.com/jcarver989/rouge/compare/rouge-render-v0.11.1...rouge-render-v0.11.2) - 2026-12-05

### Other

- *(rouge)* Adopt the reactive runtime test attribute
- *(render)* Share retained-frame checks and track live textures

## [0.11.1](https://github.com/jcarver989/rouge/compare/rouge-render-v0.11.0...rouge-render-v0.11.1) - 2026-12-05

### Other

- updated the following local packages: rouge-theme

## [0.11.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.10.1...rouge-render-v0.11.0) - 2026-12-04

### Added

- *(render)* Read back frames in any swapchain format
- Component workbench for stories (rouge-stories) ([#45](https://github.com/jcarver989/rouge/pull/45))

### Other

- Describe live sessions, the rouge command and script storage
- Describe fonts, emoji and the emoji-font feature

## [0.10.1](https://github.com/jcarver989/rouge/compare/rouge-render-v0.10.0...rouge-render-v0.10.1) - 2026-12-04

### Added

- Make verification cheap for agents (outline, steps, explain, work, shots, transcripts) ([#40](https://github.com/jcarver989/rouge/pull/40))

## [0.10.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.9.1...rouge-render-v0.10.0) - 2026-12-04

### Added

- *(rouge-render)* [**breaking**] Hand off resize frames through a presenter
- *(rouge-render)* [**breaking**] Draw sustained full-window frames straight to the target
- *(rouge-render)* [**breaking**] Evict render caches by time and add Renderer::trim
- [**breaking**] Build effect pipelines at startup and catch pipelines built mid-frame ([#37](https://github.com/jcarver989/rouge/pull/37))

### Fixed

- *(rouge-render)* [**breaking**] Evict the glyph atlas when it fills up and draw color emoji ([#35](https://github.com/jcarver989/rouge/pull/35))

### Other

- Describe app updates

## [0.9.1](https://github.com/jcarver989/rouge/compare/rouge-render-v0.9.0...rouge-render-v0.9.1) - 2026-12-01

### Other

- *(release)* Version each crate independently

## [0.8.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.7.0...rouge-render-v0.8.0) - 2026-11-30

### Added

- *(render)* add region-based pixel matching to headless images
- *(render)* split a rectangle around a hole

### Other

- consolidate integration binaries by crate
- *(design)* rewrite design.md as an architectural RFC

### Added

- *(render)* `Rect::around` splits a rect into the parts around a hole

## [0.7.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.6.0...rouge-render-v0.7.0) - 2026-11-28

### Added

- *(render)* scale a Rect by a factor

### Other

- *(webview)* describe web views, their engines and their limits
- *(render)* share draw geometry and recycle visible list uploads

## [0.6.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.5.0...rouge-render-v0.6.0) - 2026-11-25

### Added

- support host-styled widgets, optional grammars, and web size budgets

### Fixed

- *(render)* snap shared row edges in device space

## [0.4.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.3.0...rouge-render-v0.4.0) - 2026-11-23

### Other

- describe the mobile hosts, the editor contract and accessible text editing
- describe accessibility support and remaining platform gaps

## [0.3.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.2.0...rouge-render-v0.3.0) - 2026-11-21

### Added

- *(framer)* [**breaking**] stop generating PUBLISHING.md
- *(framer)* add Rouge app publishing preset

### Other

- migrate workspace tasks from Just to Mise
- describe mobile preview publishing and store promotion
- show and describe the mobile widgets

## [0.2.0](https://github.com/jcarver989/rouge/compare/rouge-render-v0.1.2...rouge-render-v0.2.0) - 2026-11-19

### Added

- *(web)* fall back to WebGL2 when WebGPU is unavailable
- *(render)* composite colors with source-over blending

### Other

- describe adaptive widgets and the updated design system
- unify example launch commands and namespace Just recipes
- describe Android support and the platform traits
