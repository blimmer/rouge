# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.10.4](https://github.com/jcarver989/rouge/compare/rouge-editor-v0.10.3...rouge-editor-v0.10.4) - 2026-12-05

### Other

- *(rouge)* Adopt the reactive runtime test attribute

## [0.10.3](https://github.com/jcarver989/rouge/compare/rouge-editor-v0.10.2...rouge-editor-v0.10.3) - 2026-12-04

### Other

- Rich text composer: formatting stored as marks, sent as Markdown ([#48](https://github.com/jcarver989/rouge/pull/48))

## [0.10.2](https://github.com/jcarver989/rouge/compare/rouge-editor-v0.10.1...rouge-editor-v0.10.2) - 2026-12-04

### Added

- Component workbench for stories (rouge-stories) ([#45](https://github.com/jcarver989/rouge/pull/45))

### Other

- Describe live sessions, the rouge command and script storage
- Describe fonts, emoji and the emoji-font feature

## [0.10.1](https://github.com/jcarver989/rouge/compare/rouge-editor-v0.10.0...rouge-editor-v0.10.1) - 2026-12-04

### Added

- Make verification cheap for agents (outline, steps, explain, work, shots, transcripts) ([#40](https://github.com/jcarver989/rouge/pull/40))

## [0.10.0](https://github.com/jcarver989/rouge/compare/rouge-editor-v0.9.1...rouge-editor-v0.10.0) - 2026-12-04

### Fixed

- *(rouge-render)* [**breaking**] Evict the glyph atlas when it fills up and draw color emoji ([#35](https://github.com/jcarver989/rouge/pull/35))

### Other

- Describe app updates

## [0.9.1](https://github.com/jcarver989/rouge/compare/rouge-editor-v0.9.0...rouge-editor-v0.9.1) - 2026-12-01

### Other

- *(release)* Version each crate independently

## [0.8.0](https://github.com/jcarver989/rouge/compare/rouge-editor-v0.7.0...rouge-editor-v0.8.0) - 2026-11-30

### Added

- *(editor)* add set_text, AutoIndent and Mirror
- *(editor)* resync sessions with a Sync handshake and share a Peer test harness
- *(editor)* compare a rope range with a string

### Other

- consolidate integration binaries by crate
