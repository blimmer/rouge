# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.13.3](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.13.2...rouge-widgets-v0.13.3) - 2026-12-05

### Fixed

- *(widgets)* Name popover triggers and report whether they are open ([#54](https://github.com/jcarver989/rouge/pull/54))

## [0.13.2](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.13.1...rouge-widgets-v0.13.2) - 2026-12-05

### Other

- updated the following local packages: rouge-core, rouge-webview

## [0.13.1](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.13.0...rouge-widgets-v0.13.1) - 2026-12-05

### Other

- updated the following local packages: rouge-core, rouge-webview

## [0.13.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.12.0...rouge-widgets-v0.13.0) - 2026-12-05

### Added

- *(widgets)* Animate sending a composer draft
- *(widgets)* [**breaking**] Adapt controls and split panes to their container

### Fixed

- *(widgets)* Virtualize the emoji picker grid

### Other

- *(rouge)* Adopt the reactive runtime test attribute

## [0.12.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.11.1...rouge-widgets-v0.12.0) - 2026-12-05

### Added

- *(widgets)* Let a host provide its own type scale
- *(widgets)* Add Sun and Moon icons

## [0.11.1](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.11.0...rouge-widgets-v0.11.1) - 2026-12-04

### Other

- Rich text composer: formatting stored as marks, sent as Markdown ([#48](https://github.com/jcarver989/rouge/pull/48))

## [0.11.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.10.0...rouge-widgets-v0.11.0) - 2026-12-04

### Added

- Opt-in bundled emoji font so emoji draw on the web
- [**breaking**] Font roles and an opt-out of system fonts in TextSystem
- Component workbench for stories (rouge-stories) ([#45](https://github.com/jcarver989/rouge/pull/45))

### Other

- Describe live sessions, the rouge command and script storage
- Describe fonts, emoji and the emoji-font feature

## [0.10.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.9.1...rouge-widgets-v0.10.0) - 2026-12-04

### Added

- [**breaking**] Build effect pipelines at startup and catch pipelines built mid-frame ([#37](https://github.com/jcarver989/rouge/pull/37))

### Fixed

- *(rouge-render)* [**breaking**] Evict the glyph atlas when it fills up and draw color emoji ([#35](https://github.com/jcarver989/rouge/pull/35))

### Other

- Describe app updates

## [0.9.1](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.9.0...rouge-widgets-v0.9.1) - 2026-12-01

### Other

- *(release)* Version each crate independently

## [0.8.3](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.8.2...rouge-widgets-v0.8.3) - 2026-12-01

### Fixed

- *(rouge-core)* Editing and scrolling bugs

## [0.8.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.7.0...rouge-widgets-v0.8.0) - 2026-11-30

### Added

- *(widgets)* add a code editor widget
- *(widgets)* present a web card full screen from outside the card
- *(widgets)* let callers drive a board's camera, reveal and selection
- *(widgets)* [**breaking**] add controlled sortable lists with custom grips
- *(core)* [**breaking**] distinguish canceled drags from drops
- *(widgets)* add a pannable web artboard canvas
- *(widgets)* [**breaking**] let full-screen web cards leave room for a dock

### Fixed

- *(ci)* restore sortable grip roles and sync framer test-ci source

### Other

- consolidate integration binaries by crate
- *(design)* rewrite design.md as an architectural RFC

### Added

- *(widgets)* `WebCard::bottom_dock` leaves the composer dock uncovered and in reach while a page is full screen
- *(widgets)* `WebCard::footer` adds a bar below the page, and `WebCard::awake` keeps it interactive without focus
- *(widgets)* `board(artboards)` lays out web pages on a canvas that pans, zooms and fits

## [0.7.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.6.0...rouge-widgets-v0.7.0) - 2026-11-28

### Added

- *(widgets)* grow a full-screen web_card as a container transform
- *(widgets)* open a web_card's page full screen
- *(widgets)* place popovers clear of occluded regions
- *(widgets)* add web_card behind the webview feature

### Other

- *(webview)* describe web views, their engines and their limits

## [0.6.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.5.0...rouge-widgets-v0.6.0) - 2026-11-25

### Added

- *(widgets)* handle overlay collisions at window edges
- support host-styled widgets, optional grammars, and web size budgets

### Fixed

- *(ci)* resolve Clippy warning in popover test

## [0.4.1](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.4.0...rouge-widgets-v0.4.1) - 2026-11-24

### Fixed

- Make popover not wrap

## [0.4.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.3.0...rouge-widgets-v0.4.0) - 2026-11-23

### Added

- *(widgets)* pass input hints from text_input to the platform keyboard
- *(widgets)* drive transcript and data table rows from keyed list order
- *(widgets)* label window chrome and announce dialogs and status
- *(widgets)* expose range values and share accessible step actions
- *(widgets)* expose roles and selection state for choices and collections
- *(widgets)* give editable controls explicit and inherited field names

### Other

- describe the mobile hosts, the editor contract and accessible text editing
- *(core)* key virtual list rows by model identity without enumerating keys
- describe accessibility support and remaining platform gaps

## [0.3.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.2.0...rouge-widgets-v0.3.0) - 2026-11-21

### Added

- *(framer)* [**breaking**] stop generating PUBLISHING.md
- *(widgets)* snap the picker highlight to a hovered row
- *(widgets)* adapt toasts and side panels to handhelds
- *(widgets)* add mobile navigation, lists, pickers and bottom chrome
- *(widgets)* size controls for touch and open context menus by long press
- *(widgets)* [**breaking**] add a Stop control for busy composers
- *(framer)* add Rouge app publishing preset

### Fixed

- *(widgets)* show Stop only when the composer can cancel

### Other

- migrate workspace tasks from Just to Mise
- describe mobile preview publishing and store promotion
- *(widgets)* replace the spinner helpers with one Spinner view
- show and describe the mobile widgets
- *(widgets)* share drag and overlay helpers

## [0.2.0](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.1.2...rouge-widgets-v0.2.0) - 2026-11-19

### Added

- *(widgets)* add a circular progress indicator
- *(widgets)* let inline editors start in editing mode
- *(widgets)* [**breaking**] allow custom picker footers with keyboard hints
- *(widgets)* add trailing content and icon-only list row actions
- *(widgets)* support labels and badges in segments
- *(widgets)* add hold-to-confirm icon buttons
- *(widgets)* add reactive grid placement and centered reading cells
- *(web)* fall back to WebGL2 when WebGPU is unavailable
- *(widgets)* add streaming transcripts and a message composer
- *(widgets)* add avatars, badges, breadcrumbs, and toasts
- *(widgets)* add virtualized data tables and reorderable lists
- *(widgets)* add validated fields and number, tag, and code inputs
- *(widgets)* add mobile tabs, pull to refresh, and animated indicators
- *(widgets)* [**breaking**] add responsive sheets and richer control interactions
- *(widgets)* add spacing and motion tokens, grid helpers, and materials

### Fixed

- *(widgets)* clip long current breadcrumb labels
- *(widgets)* align Markdown blocks and scrollbar thumbs to the spacing grid
- *(widgets)* restore missing arc commands in icon paths

### Other

- describe adaptive widgets and the updated design system
- unify example launch commands and namespace Just recipes
- *(widgets)* enforce spacing tokens and cover grid alignment
- describe Android support and the platform traits

## [0.1.2](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.1.1...rouge-widgets-v0.1.2) - 2026-11-18

### Other

- Merge pull request #5 from jcarver989/ci/install-fontconfig

## [0.1.1](https://github.com/jcarver989/rouge/compare/rouge-widgets-v0.1.0...rouge-widgets-v0.1.1) - 2026-11-18

### Added

- *(widgets)* make Markdown text selectable and copyable

### Fixed

- *(widgets)* keep rendered and copied Markdown text in sync
- *(core)* bind virtual selections to their list and pointer gesture
