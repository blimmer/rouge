# RFC: Rouge Architecture and Core Design

- **Status:** Active design specification (matches current implementation; planned extensions are marked explicitly)
- **Targets:** macOS, Linux (Wayland / X11), Web (WebAssembly + WebGPU / WebGL2), with experimental iOS and Android hosts

## Abstract

Rouge is a signal-driven, GPU-composited UI framework for Rust. Rather than re-running component trees and diffing virtual nodes on every state change, Rouge executes components once to build a retained element tree and binds reactive properties as fine-grained effects that push typed patches into a single-threaded UI driver. Layout, painting, and compositing are separated across an explicit `Commit` boundary: the UI mutates elements and produces retained draw lists, while a split-replica compositor samples animations, latches external GPU surfaces, and renders frames on demand through a single WebGL2-compatible `wgpu` pipeline.

```text
signals ──▶ binding effects ──▶ patch queue ──▶ Ui (style, layout, paint)
                                                     │
                                                  Commit
                                       (LayerDelta, DrawLists, Atlas, Surfaces)
                                                     ▼
                                     CompositorActor ──▶ Scene ──▶ Renderer (wgpu)
                                            ▲
                                    SurfaceProducer(s)
```

---

## 1. Motivation and Core Ideas

Cross-platform UI frameworks typically force an awkward trade-off between ergonomics, frame-time predictability, and rendering fidelity:

- **Virtual-DOM / immediate-mode rebuilds** re-execute view trees and diff output on state updates, making CPU work scale with subtree size rather than change size.
- **Native widget wrappers** diverge in layout, styling, and compositing capabilities across platforms, making visual effects (backdrop glass, custom shaders, smooth compositor animations) impossible to unify.
- **Tightly coupled UI and render loops** stall animations whenever the UI thread is busy, or run continuous 60/120 Hz loops even when nothing on screen is changing.

Rouge resolves these trade-offs around five architectural ideas:

1. **Fine-grained, run-once reactivity.** Components run once per mount. Every reactive property installs a small effect that patches one field of one retained element. There is no re-render pass and no virtual-tree diffing.
2. **One builder API, with JSX-style markup lowered to it.** Typed Rust builder chains (`div().flex().gap(8.0).child(...)`) are the underlying view API. The `view!` macro and `#[component]` attribute expand to the exact same builder calls, so both styles are first-class and freely mixable.
3. **One WebGL2-compatible `wgpu` SDF renderer.** All platforms draw through a single WGSL instanced signed-distance-field pipeline using paged uniform buffers — no storage buffers, no compute shaders, and no per-OS drawing backends.
4. **A split-replica compositor with sampled animation.** Transforms, opacity, scroll offsets, effects, and external GPU surfaces live in a plain-data `LayerModel` replicated to a `CompositorActor`. Animations are closed-form functions of time sampled in the compositor without touching signals, layout, or paint.
5. **One frame driver across all hosts.** Native desktop/iOS (`winit`), Android (`GameActivity`), a custom browser DOM host, and headless `TestUi` all drive the same `Ui` and `CompositorActor` state machines on demand.

**The performance contract:** a signal update costs work proportional to what changed; a compositor animation or external surface frame performs zero reactive, layout, or paint work; an idle application produces zero frames.

---

## 2. Goals, Non-Goals, and Invariants

### 2.1 Goals

- **Fine-grained reactivity:** Automatic dependency tracking (the Solid / Svelte 5 model) with `Copy` handles, glitch-free propagation, and hierarchical scope disposal.
- **Ergonomic dual syntax:** Typed builder chains and `view!` / `#[component]` markup compiling to one underlying API.
- **Single codebase across desktop, web, and mobile:** macOS, Linux (Wayland and X11), and browser (`wasm32` targeting WebGPU with WebGL2 fallback) as primary targets; iOS and Android on shared core infrastructure.
- **Compositing and effects as primitives:** Blur, backdrop blur, liquid glass with refraction and dispersion, shadows, masks, blend modes, user-supplied WGSL `ShaderEffect`s, and zero-copy foreign GPU surfaces.
- **120 Hz responsiveness and zero-work idle:** 8.3 ms frame budget, under 2 ms CPU for compositor-only frames, and zero frames drawn when idle.
- **Self-hosted widget library:** `rouge-widgets` is built strictly on the public API of `rouge-core`, validating that application authors have the same capabilities as framework widgets.

### 2.2 Non-Goals

- **Windows support.** Nothing in the architecture precludes Windows, but it is not an active target.
- **Native-looking OS controls.** Rouge draws every widget itself through the GPU renderer.
- **Software rendering.** Rouge requires a GPU backend supported by `wgpu` (Metal, Vulkan, WebGPU, or WebGL2).
- **Compositing system web views.** Optional `rouge-webview` embeds OS web views (`WKWebView`, `WebKitGTK`, Android `WebView`) or browser `<iframe>`s positioned over the window by layout. Rouge cannot draw overlays or glass above them. Composited web content is instead designed to enter through shared GPU surfaces (Section 9).
- **Per-frame CPU pixel copies for foreign surfaces.** Surface pixels never pass through CPU memory on the frame path, even as a fallback.

### 2.3 Architectural Invariants

These constraints hold across the entire workspace:

| Invariant | Rationale |
|---|---|
| **Components run once per mount.** | Signal reads outside reactive closures evaluate once at build time. Reactivity is explicit at property and control-flow boundaries. |
| **Only `Ui` mutates the element tree.** | Binding effects, event handlers, and control-flow helpers never borrow the tree directly; they push typed `Patch` values onto a single queue drained by `Ui`. |
| **First reactive values apply inline.** | Building a reactive property evaluates its initial value during construction, so mounting an element costs one write and zero follow-up patches. |
| **Compositor changes never trigger layout or paint.** | Updating a layer's transform, opacity, scroll offset, backing fill/radii, effect uniforms, or surface frame bypasses Taffy and draw-list generation. |
| **Browser (`wasm32`) and WebGL2 limits are binding.** | `rouge-render` forbids storage buffers and compute shaders and packs per-draw uniforms into 16 KiB pages so WebGPU and WebGL2 execute the exact same pipeline. |
| **The browser host is custom, not `winit`.** | Caret-positioned IME composition requires a managed hidden `<textarea>`, and permission-free clipboard access requires native DOM `copy`/`cut`/`paste` events. |
| **Core utility crates are UI- and GPU-free.** | `rouge-reactive`, `rouge-theme`, `rouge-syntax`, and `rouge-markdown` carry no `rouge-core`, `wgpu`, or windowing dependencies and can be reused outside Rouge (e.g., in CLIs or TUIs). |
| **`unsafe` is denied workspace-wide.** | `#![deny(unsafe_code)]` is set at the workspace root and relaxed only at explicit FFI/interop boundaries (`rouge-render::interop` for IOSurface import, platform host FFI for macOS/iOS/Android, and `rouge-webview`). |

---

## 3. System Architecture

### 3.1 Crate Graph

Rouge is structured into layered crates with strict acyclic dependencies:

```text
                    ┌─────────────────────────────────────────┐
                    │                  rouge                  │
                    │   App, Driver, prelude, persist, hosts  │
                    └──────┬─────────────────────┬────────────┘
                           │                     │
             ┌─────────────▼─────────┐   ┌───────▼───────────┐
             │     rouge-widgets     │   │   rouge-webview   │ (optional)
             │  controls, overlays,  │   │  system web view  │
             │   tokens, materials   │   │   overlay bridge  │
             └─────────────┬─────────┘   └───────┬───────────┘
                           │                     │
      ┌────────────────────▼─────────────────────▼────────────────────┐
      │                          rouge-core                           │
      │  Ui, Tree, Taffy layout, View, Styled, Text, CompositorActor  │
      └───────┬──────────────────────────┬─────────────────────┬──────┘
              │                          │                     │
    ┌─────────▼────────┐       ┌─────────▼────────┐   ┌────────▼───────┐
    │   rouge-render   │       │   rouge-macros   │   │ rouge-reactive │
    │ wgpu, SDF, glass │       │ view!, component │   │ signals, memos │
    │ surfaces, damage │       └──────────────────┘   │ scopes, tasks  │
    └─────────┬────────┘                              └────────────────┘
              │
    ┌─────────▼────────┐       Standalone optional crates (UI/GPU-free):
    │   rouge-theme    │       • rouge-syntax   (incremental tree-sitter)
    │ Rgba, UiPalette  │       • rouge-markdown (incremental GFM stream)
    └──────────────────┘
```

| Crate | Responsibility |
|---|---|
| [`rouge-reactive`](crates/rouge-reactive) | Single-threaded reactive graph (`Signal`, `Memo`, `Effect`, `Scope`, `Selector`, `KeyedList`, `Action`, `Resource`), context tree, UI-thread task executor, blocking pool, optional Tokio bridge. |
| [`rouge-theme`](crates/rouge-theme) | Renderer-neutral `Rgba`, `UiPalette<T>`, `Role`, `Appearance`, `MarkdownPalette`, and semantic component states. |
| [`rouge-render`](crates/rouge-render) | `wgpu` device wrapper (`Gpu`), instanced SDF `Renderer`, retained `DrawLists`, `Atlas`, `ImageData`, built-in & custom `ShaderEffect`s, `Surfaces` protocol, `headless`, and `interop`. |
| [`rouge-core`](crates/rouge-core) | Retained element tree, Taffy layout adapter, `View` / `Styled` / `Prop` API, control-flow fragments, Parley/swash text & editing, `LayerModel`, `CompositorActor`, `Ui`, AccessKit semantics, and `TestUi`. |
| [`rouge-macros`](crates/rouge-macros) | `view!` JSX-style markup macro and `#[component]` attribute macro. |
| [`rouge-widgets`](crates/rouge-widgets) | Complete widget library, design tokens, materials, Lucide icons, bundled fonts, and widgets that adapt to their container's width and to the input kind — built purely on `rouge-core`'s public API. |
| [`rouge`](crates/rouge) | User-facing facade and prelude, `App`, `WindowOptions`, shared `Driver`, platform hosts (`native`, `web`, `android`), and optional `persist` storage. |
| [`rouge-syntax`](crates/rouge-syntax) / [`rouge-markdown`](crates/rouge-markdown) | Incremental, `Send`, renderer-neutral tree-sitter highlighting and GFM parsing (`SyntaxStream`, `MarkdownStream`). |
| [`rouge-webview`](crates/rouge-webview) | Optional system web view overlay (`web_page`, `web_view`, `WebEngine`, isolated content scripts). |
| [`rouge-inspect`](crates/rouge-inspect) / [`rouge-cli`](crates/rouge-cli) | The wire vocabulary of a live session (`Turn`, `Request`, `Reply`) with its socket client, and the `rouge` command built on it. Neither depends on the GPU or the UI crates. |
| [`rouge-stories`](crates/rouge-stories) | Optional component workbench built on the public API of `rouge`: `Stories`, workbench-owned `Controls`, and one `Workbench` view (a framed stage that is its own container and overlay host, with or without the chrome) that also backs headless shots and checks through `TestUi`. |

### 3.2 Two-Half Frame Pipeline and Pacing

Every window owns one `Ui`. A frame is split into a **UI half** and a **compositor half** joined by a `Commit`:

1. **`Ui::step(now)`** runs six linear phases inside `Ui::update` (wall clock) or `Ui::update_at` (deterministic test clock):
   1. **Advance:** Advance the UI's `Layers` clock to `now` (settling finished curves, resolving completed `Motion` futures, removing exited layers) and tick caret blink / selection timers.
   2. **Flush:** Poll ready UI-thread tasks, drain the patch queue inside one reactive `batch` in the window's root scope, settle focus, apply zoom changes, repeat until the queue is empty, then resolve dirty styles once and publish active key bindings.
   3. **Publish & Flush:** Push animated `Motion` values (only those explicitly observed) and scroll observers into their signals, then flush resulting patches.
   4. **Settle Layout:** Run Taffy if `Dirty::Layout`, update layer-relative bounds and hover under the pointer, publish geometry observers (`track_size`, `track_bounds`, `track_paint_region`, editor selections, scroll state), and flush. Allow **at most one feedback re-layout** in the same frame so layout feedback (e.g., virtual-list measurements or anchored overlays) lands without lag while remaining strictly bounded.
   5. **Paint:** Regenerate `DrawList`s only for paint-dirty layers and collect newly packed atlas images. If the atlas fills up, reset it and repaint every layer once, so it holds only the glyphs and path masks in use.
   6. **Place Surfaces:** Compute physical pixel placements and visibility for `surface` elements and queue `SurfaceOp` changes.
2. **`Ui::commit()`** extracts a `Commit` containing only what changed since the last commit (`LayerDelta`, dirty layer draw lists, new atlas images, `SurfaceOp`s, clear color, scale, pixel size). The pixel size is the one the tree was last laid out for, so the size and the content it belongs to always travel together: the compositor resizes its target when it applies the commit and at no other time, and a frame can never be composited at a size it was not laid out for. Hosts report geometry with `Ui::resize(pixels, scale)`, which keeps the exact pixel size; `Ui::set_size` derives it by rounding.
3. **`Driver` & Frame Token Backpressure:** Each window owns a single boolean frame token. `Driver` only runs UI layout/paint when it holds the token and `Ui::next_frame()` is due. Sending `Message::Commit` transfers the token to `CompositorActor`; receiving `CompositorEvent::Presented(Frame)` returns it, and the `Frame` says the size the target had when the commit was answered. This guarantees at most one UI commit in flight per window and coalesces bursty input automatically.
4. **Idle & Scheduled Wakes:** `Ui::next_frame()` returns `Wake::{Idle, At(f64), Now}`. Hosts translate `Wake::At` into OS wait timers (`ControlFlow::WaitUntil` on native, `setTimeout` in the browser). A blinking caret wakes twice per second for 10 seconds and then drops to zero frames.

```rust
pub enum Wake {
    Idle,
    At(f64),
    Now,
}

pub struct Commit {
    pub layers: LayerDelta,
    pub content: Vec<(LayerId, Vec<DrawList>)>,
    pub atlas: AtlasUploads,
    pub surfaces: Vec<SurfaceOp>,
    pub clear: Option<Color>,
    pub scale: Option<f32>,
    pub size: Option<(u32, u32)>,
}

pub struct Frame {
    pub size: (u32, u32),
    pub composite: Option<CompositeTiming>,
}
```

Size is the identity of a frame, as it is in Chromium, Flutter and Ghostty: "has the frame I am waiting for been presented" is `frame.size == window pixels`, and a frame handed to the host is dropped when its size no longer matches the window. `composite` is `None` when the commit was acknowledged without running the compositor (hidden or detached window, or a window whose resize is pending).

### 3.3 Cost Model

| Change | Reactive Work | Layout | Paint | Composite |
|---|---|---|---|---|
| Compositor animation (transform, opacity, layer fill/radii, effect uniforms) | None | No | No | Yes |
| Scroll (wheel, trackpad drag, touch fling) | Only if `ScrollState` is observed | Only if a `virtual_list` range changes | No | Yes |
| External `Surface` submits a frame | None | No | No | Yes |
| Color/border on a non-layered element | 1 binding effect | No | Owning layer only | Yes |
| Text content change | 1 binding effect | Leaf + dirty ancestors | Owning layer only | Yes |
| Theme palette switch | None (roles resolve at paint) | No | Affected layers | Yes |
| Idle | None | No | No | 0 frames |

---

## 4. Reactivity and Ownership (`rouge-reactive`)

### 4.1 Graph Model and Propagation

The reactive graph is single-threaded and owned by an explicit `Runtime`. Calling `runtime.enter()` binds it to the current thread via an RAII guard; dropping the `Runtime` disposes all nodes and tasks.

- **`Copy` handles:** `Signal<T>`, `ReadSignal<T>`, `Memo<T>` (alias for `ReadSignal<T>`), `Selector<K>`, `KeyedList<K, V>`, `Action<T, U>`, `Stored<T>`, `Callback<Args>`, and `Scope` are lightweight `Copy` handles backed by a `SlotMap` arena. Closures capture them freely without `Rc::clone` boilerplate.
- **Push-pull graph coloring:** Writes mark direct subscribers *dirty* and transitive subscribers *check*, queueing reachable effects. During flush, each effect pulls its dependencies; a `Memo` recomputes only if an upstream source actually changed (`PartialEq`). If a memo produces an equal value, downstream consumers do not run. Propagation is glitch-free and runs each node at most once per flush.
- **Dynamic tracking and batching:** Dependencies are collected dynamically on each run; dropped branches unlink in O(1) via insertion-ordered sets. `batch(|| { ... })` defers effects until the outermost batch completes. A safety limit of 1,000 flush rounds catches infinite reactive loops in debug builds.
- **Hierarchical `Scope` ownership:** Every signal, memo, effect, `on_cleanup` callback, context value, and async task is owned by the active `Scope`. Scopes mirror the UI tree (window root, component, `show` branch, `each` row). Disposing a scope frees all owned nodes, runs cleanups, and cancels tasks. Reading a disposed handle panics in debug builds with its `#[track_caller]` creation site; `try_get`/`try_set`/`try_update` handle disposal explicitly.

### 4.2 Collection and Concurrency Primitives

- **`Selector<K>`:** Tracks a reactive selection key in O(1) per change. Calling `sel.is(key)` returns a `ReadSignal<bool>` that only notifies the previously selected and newly selected keys rather than waking every row in a list.
- **`KeyedList<K, V>`:** An ordered keyed collection where per-entry reads (`with(key, f)`, `select(key, f)`) subscribe only to that entry, while `order()` publishes a persistent `Rc<KeyOrder<K>>` snapshot with origin-relative ranks so prepends and appends avoid renumbering existing entries.
- **Async and cross-thread bridging:** `spawn(future)` runs `!Send` futures on the UI-thread executor so signals can be accessed across `.await` points. `spawn_blocking(work)` offloads synchronous work to an elastic thread pool (or Tokio's blocking pool when `tokio-rt` is enabled). Background threads push updates safely via `signal.sender()` (`SignalSender<T>: Send`) without locking the reactive graph.

### 4.3 Core APIs

```rust
use rouge::prelude::*;

// Core primitives (all handles are Copy)
pub fn signal<T: 'static>(value: T) -> Signal<T>;
pub fn memo<T: PartialEq + 'static>(f: impl Fn() -> T + 'static) -> Memo<T>;
pub fn effect(f: impl FnMut() + 'static) -> Effect;
pub fn batch<T>(f: impl FnOnce() -> T) -> T;
pub fn untrack<T>(f: impl FnOnce() -> T) -> T;

// Ownership, context, and async
pub fn on_cleanup(f: impl FnOnce() + 'static);
pub fn provide_context<T: 'static>(value: T);
pub fn use_context<T: Clone + 'static>() -> Option<T>;
pub fn spawn<T: 'static>(future: impl Future<Output = T> + 'static) -> Task<T>;
pub fn spawn_blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<T>;

// Scalable state primitives
pub fn selector<K: Eq + Hash + Clone + 'static>(source: impl Fn() -> K + 'static) -> Selector<K>;
pub fn keyed_list<K: Eq + Hash + Clone + 'static, V: 'static>(
    key: impl Fn(&V) -> K + 'static,
) -> KeyedList<K, V>;
pub fn action<T: 'static, U: 'static, V: Future<Output = U> + 'static>(
    run: impl Fn(T) -> V + 'static,
) -> Action<T, U>;
```

```rust
// Example: derived state, O(1) row selection, and batched updates
let count = signal(0);
let doubled = memo(move || count.get() * 2);
let selected_id = signal(1u32);
let is_selected = selector(move || selected_id.get());

// Only row 1 and row 2 wake up on this change:
batch(|| {
    count.update(|n| *n += 1);
    selected_id.set(2);
});
let row_two_active: ReadSignal<bool> = is_selected.is(2);
```

---

## 5. View System, Styling, and Control Flow (`rouge-core`, `rouge-macros`)

### 5.1 Run-Once Views and Reactive Props

A `View` builds its elements directly into a parent via `BuildCx` rather than returning an intermediate virtual-DOM node. Static values and reactive expressions share a single method signature through `Prop<T>` and `IntoProp<T, U>`:

```rust
pub trait View: 'static {
    fn build(self, cx: &mut BuildCx<'_>);
    fn into_any(self) -> AnyView where Self: Sized;
}

pub enum Prop<T> {
    Static(T),
    Dynamic(Box<dyn Fn() -> T>),
}

pub trait PropFrom<T> {
    fn prop_from(value: T) -> Self;
}

pub trait IntoProp<T, U> {
    fn into_prop(self) -> Prop<T>;
}
```

`IntoProp<T, U>` is implemented for plain values (via `PropFrom`, converting `f32`/`i32` to `Length::Px`, `u32` hex to `Color`, `&str` to `String`, `ShaderEffect` to `AnyEffect`), `Signal<T>`, `ReadSignal<T>`, closures `Fn() -> U`, and `Prop<T>` itself. The marker parameter `U` keeps the value and closure impls coherent without affecting call sites.

When an element builds:
- A `Prop::Static(v)` writes its `Op` once with zero reactive overhead.
- A `Prop::Dynamic(f)` creates one binding effect. Its **first run** executes inline during build and applies directly to the new element; **subsequent runs** enqueue `Patch::Element(id, op)` onto the window's FIFO queue. Declarations apply in call order regardless of which ones are reactive (`.p(4.0).px(8.0)` always keeps horizontal padding at 8).

### 5.2 Builder API and `view!` Markup

Plain Rust functions returning `impl View` are components. `#[component]` exposes a function as a tag in `view!`, where attributes matching parameters pass arguments and remaining attributes lower to builder method calls (`flex`, `hover:bg=...`, `when:disabled=...`, string interpolation `"Count: {count}"`). Both styles produce identical code:

```rust
use rouge::prelude::*;

fn counter() -> impl View {
    let count = signal(0);
    let doubled = memo(move || count.get() * 2);

    div()
        .flex()
        .col()
        .gap(8.0)
        .p(16.0)
        .child(text(move || format!("Count: {}", count.get())).test_id("count"))
        .child(
            button("Add one")
                .test_id("add")
                .on_click(move || count.update(|n| *n += 1)),
        )
        .child(show(
            move || count.get() > 0,
            move || text(move || format!("Doubled: {}", doubled.get())),
        ))
}

#[component]
fn count_label(count: Signal<i32>) -> impl View {
    view! { <text test_id="count">"Count: {count}"</text> }
}
```

### 5.3 Styling, Variants, Theme, and Presentation

All style methods live on `Styled` and lower to `Declaration`s. Wrapper views implement `DelegateStyle` to forward the full styling API without boilerplate:

```rust
pub trait Styled: Sized {
    fn declare(self, declaration: Prop<Declaration>) -> Self;
    fn restyle(self, state: StyleState, delta: StyleDelta) -> Self;

    fn hover(self, f: impl FnOnce(StyleDelta) -> StyleDelta) -> Self;
    fn active(self, f: impl FnOnce(StyleDelta) -> StyleDelta) -> Self;
    fn selected(self, f: impl FnOnce(StyleDelta) -> StyleDelta) -> Self;
    fn focus_visible(self, f: impl FnOnce(StyleDelta) -> StyleDelta) -> Self;
    fn disabled(self, f: impl FnOnce(StyleDelta) -> StyleDelta) -> Self;
    // Plus flexbox, grid, sizing, spacing, borders, radii, shadows, typography...
}

pub trait DelegateStyle {
    fn style_target(&mut self) -> &mut (impl Styled + Default);
}
```

Key styling decisions:

- **Deferred resolution:** Style ops mutate an element's declarations and snapshot its previous effective style once. At the end of `Ui::flush`, dirty elements resolve once top-down, so multiple style writes in a batch incur one resolution.
- **State variants as recorded deltas:** `.hover(|s| s.bg(Role::SurfaceHover))`, `.active`, `.selected`, `.checked`, `.focus`, `.focus_visible`, `.disabled`, `.group_hover(name, ...)`, and `.when(cond, ...)` execute once at build time into a sparse `StyleDelta` overlaid while the state is active.
- **Minimal cascade:** Only text properties (`text_color`, `text_size`, `font`, `font_weight`, `italic`, `strikethrough`, `line_height`) inherit down the tree.
- **Paint-time theme resolution:** `Theme` wraps one `Signal<Palette>` (`UiPalette<Color>`) in context. Styles accept `Fill` — either a concrete `Color` or a semantic `Role` (`Role::Surface`, `Role::Accent`, `Role::TextMuted`). Roles resolve at paint time against the element's theme, so switching light/dark mode runs zero binding effects and simply repaints affected layers.
- **Logical pixels, zoom, and adaptive presentation:** All lengths are logical pixels; `zoom() -> Signal<f32>` multiplies device scale so layout and hit testing remain in zoomed logical space while text and paths rasterize crisply at `device_scale * zoom`. Space and input are separate questions. `is_compact()` and `container_size()` describe the nearest container: the window, or any `Div` marked `.contain()` (`COMPACT_WIDTH = 600.0`, or `.compact_below(width)`). `input() -> ReadSignal<InputKind>` reports `Pointer` or `Touch`. The `compact:`, `touch:` and `pointer:` style variants restyle an element from these without rebuilding it, and `hidden` takes an element out of layout while it stays mounted. Overlays open in the window unless a `.frame()` hosts them, and whether one is a popover or a sheet follows the host's width (`Container::overlay_host()`).

### 5.4 Structural Control Flow via Fragments

Because components run once, dynamic structure is managed by helpers that own **fragments** — contiguous child ranges tracked in a side table on the parent element with no wrapper element or layout node of their own:

- `show(when, then).otherwise(alt)` mounts/disposes conditional branches with optional `.enter(pose, timing)` / `.exit(pose, timing)`.
- `each(items, key_fn, row_fn)` reconciles keyed lists in place, moving existing fragments and passing each row a fine-grained `ReadSignal<T>`.
- `switch(on, view_fn)` remounts untracked when a memoized discriminant changes.
- `dynamic(view_fn)` replaces a subtree dynamically while preserving focus, caret, and scroll state across matching handles.
- `overlay(|| view)` portals content into the window's overlay root (used by popovers, menus, sheets, and modals).

```rust
fn reorderable_list(ids: Signal<Vec<u32>>) -> impl View {
    div()
        .flex()
        .col()
        .gap(8.0)
        .child(button("Reverse").on_click(move || ids.update(|v| v.reverse())))
        .child(each(
            ids,
            |id| *id,
            |id| {
                div()
                    .layout_transition(Spring::snappy())
                    .child(text(move || format!("Item {}", id.get())))
            },
        ))
}
```

---

## 6. Element Tree, Layout, and Scrolling

### 6.1 Arena Storage and Dirty Propagation

Elements live in a `SlotMap<ElementId, Element>`. Infrequently used metadata (event listeners, key bindings, focus config, variants, observers, test IDs) lives in one optional boxed `Extras` struct, and each element's Taffy style, cache, and unrounded placement live in a separate `SecondaryMap<ElementId, LayoutNode>`. Keeping layout state out-of-line shrinks `Element` from ~1.5 KB to ~300 bytes, keeping non-layout traversals (hit testing, painting, style resolution) cache-friendly.

The tree tracks a monotonic dirty level per frame:

```rust
pub(crate) enum Dirty {
    None,
    Composite, // Transform, opacity, scroll, layer backing fill/radii, effect values
    Paint,     // Colors, borders, shadows, canvas draw ops (re-paints owning layer only)
    Layout,    // Sizes, spacing, flex/grid, text content/metrics, tree structure
}
```

### 6.2 Direct Taffy Integration

Rouge maintains **no mirrored Taffy tree**. A lightweight borrowed view over the element arena and layout `SecondaryMap` directly implements Taffy's low-level traits (`TraversePartialTree`, `LayoutPartialTree`, `CacheTree`, `LayoutFlexboxContainer`, `LayoutGridContainer`, `LayoutBlockContainer`).

- Layout-affecting mutations invalidate Taffy's cache on the modified element and its ancestors up to the first already-dirty node.
- Text (`text`, `rich_text`, `editable`), `image`, `surface`, and measuring `canvas` elements act as Taffy leaf nodes.
- Bounds are resolved into **layer-relative coordinates** and pixel-snapped in a single pass. Moving a layer never invalidates its children's layout or painted draw lists; transforms never participate in layout.

### 6.3 Compositor Scrolling and Virtual Lists

`scroll()` creates a `Div` whose children live inside a dedicated content layer. Its scroll offset is a compositor property, so wheel deltas, trackpad drags, touch pans, rubber-banding, and momentum flings execute without layout or paint.

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollState {
    pub offset: Point,
    pub viewport: Size,
    pub content: Size,
    pub anchored: bool, // false = scroll_to (stops fling), true = anchor_to (preserves fling)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollLinked {
    Sticky { lo: f32, hi: f32 },
    Linear { factor: f32, max: f32, horizontal: bool },
}
```

- **Compositor-linked chrome:** `Div::scroll_linked(state, ScrollLinked::...)` drives sticky headers and scrollbar thumbs directly in the compositor with zero reactive work per scroll frame.
- **Anchored re-layout:** `ScrollState::anchor_to` shifts a scroller when content above the viewport changes height without cancelling an active fling's velocity.
- **Virtualization:** `virtual_list(keyed_list, row_height, row)` (or an indexed count source) mounts only visible rows plus overscan. Variable measured heights use prefix sums (storing only deviations from uniform estimates when uniform), `.row_identity(...)` preserves mounted rows by key across insertions/prepends, and `VirtualListHandle` answers geometry queries (`scroll_to_row`, `top_row`, `row_bounds`) on demand rather than broadcasting signals every frame.

---

## 7. Split-Replica Compositor and Sampled Animation

### 7.1 The Split-Replica Model

A core design problem in UI toolkits is balancing **synchronous UI queries** (hit testing, focus navigation, bounds measurement) against **non-blocking GPU presentation** (animating smoothly at 120 Hz even if the UI thread is busy or waiting on swapchain acquisition).

Rouge solves this by storing compositor state in a plain-data, GPU-free `LayerModel` with **two copies**:

1. **`Layers` (UI side):** The sole writer. Mutations from patches, layout, and paint update `Layers` and mark affected `LayerId`s and `MotionId`s as touched. Hit testing and geometry queries read synchronously from this copy without ever blocking on the compositor. `Layers::commit()` cuts a `LayerDelta` of everything touched since the last commit.
2. **`Compositor` (scene side, inside `CompositorActor`):** Owns a read-only replica of `LayerModel`, the retained `DrawLists`, and a reusable flat `Vec<Command>`. Applying a `Commit` updates the replica in place and binds/unbinds surfaces. Because both sides share one monotonic epoch `Instant` and `LayerDelta` is `Clone + Debug`, the replica cannot drift from the UI and delta streams can be recorded and replayed deterministically.

### 7.2 `CompositorActor` and Transports

`CompositorActor` is a pure state machine with no thread or clock of its own, driven through a `Mailbox`:

```rust
pub enum Message {
    Open(WindowId, Target, WindowConfig),
    Configure(WindowId, WindowConfig),
    Commit(WindowId, Commit),
    Close(WindowId),
    Detach(WindowId, Sender<()>),
    Attach(WindowId, Target),
    Trim(WindowId),
    Applied(WindowId),
    Resizing(WindowId),
    Wake,
    Shutdown,
}

pub struct WindowConfig {
    pub interval: Duration,
    pub visible: bool,
}

pub enum CompositorEvent {
    Presented(Frame),
    Handed,
    Surface(SurfaceId, SurfaceStatus),
    Closed,
}
```

`Configure` carries pacing and visibility only. A window's size arrives in a `Commit`; the only places the actor resizes a `Target` are `commit()` and `Attach`, which fits an incoming target to the last committed size.

Each window paces itself: the next frame starts one refresh interval after the last present, less a lead that grows with the time the previous frame took to encode (a quarter of the interval at least). Blocking in drawable acquisition supplies the vsync phase, so no display link is used; on a 120 Hz Mac a `CADisplayLink` source measured the same frame intervals and only shortened the acquire wait by about a millisecond. A window with nothing to draw schedules no wake.

Every `Target` presents through a `Presenter`:

```rust
pub struct Presenting {
    pub geometry: bool,
    pub clear: Color,
}

pub trait Presenter: Send {
    fn acquiring(&mut self, _surface: &Surface<'static>, _frame: Presenting) {}
    fn present(&mut self, gpu: &Gpu, frame: TargetFrame, _presenting: Presenting) -> Handoff {
        frame.present(gpu);
        Handoff::Shown
    }
}

pub enum Handoff {
    Shown,
    Pending,
}
```

`geometry` marks the first frame after a commit changed the size or scale, and any frame drawn within 100 ms of one, so a frame that follows a resize cannot queue ahead of the next resize's drawable; ordinary frames also wait two intervals after a geometry frame. `clear` lets a presenter keep the platform layer's background the colour of the content. `acquiring` runs immediately before a swapchain drawable is acquired and nowhere else, so a frame that draws nothing never touches platform layer state. A target without a presenter presents on the calling thread. `Message::Resizing` tells the actor that the host has a new size it has not committed yet: the window acknowledges any commit in flight without drawing it and draws nothing more until the next commit, so no frame laid out for the old size is presented while the host is waiting to show the new one. A presenter that hands the frame to another thread returns `Pending`; the actor still emits `Presented` at once so the frame token returns, but holds the window (no wake, no second drawable) until the host sends `Message::Applied`. When no commit was waiting on the frame, `CompositorEvent::Handed` announces it instead.

Every host runs the exact same actor via different transports:
- **Dedicated compositor thread (native default):** `rouge_core::spawn` runs `Mailbox::turn` on a `rouge-compositor` thread, keeping swapchain waits and compositor-only animations off the UI thread.
- **Inline (browser default, or `ROUGE_COMPOSITOR=inline`):** The host calls `Mailbox::turn` directly in its event loop / `requestAnimationFrame`.
- **Direct headless (`TestUi`):** Tests drive `CompositorActor::draw` and `frame(now)` synchronously on a fake clock, allowing tests to composite frames ahead of a stalled UI without sleeps or threads.

### 7.3 Layer Promotion

Elements paint into their nearest ancestor layer by default. An element promotes to its own layer when it declares a compositor property: `.layer()`, `.rasterize()`, `translate_x/y`, `scale`, `rotate`, `opacity`, `.transition`, `.layout_transition`, `.animate`, any effect/backdrop/mask/blend, `.scroll_linked`, `surface`, or enter/exit presence transitions.

- **Direct layers (default):** Drawn directly into the parent render target with their transform and opacity in the per-draw uniform record. SDF primitives stay crisp at any scale and allocate zero offscreen textures.
- **Rasterized layers:** Rendered into a cached offscreen group texture and composited as one quad when content effects, masks, blend modes, multi-primitive group opacity, or `.rasterize()` require it. Group textures are cached by a structural + content + surface-frame signature and evicted once unused for 10 seconds, even while the window draws nothing. A low-memory warning (iOS memory warning, Android `onTrimMemory`), a mobile app moving to the background, or a detached window drops every cached texture except images still on screen, and waits for the GPU so the driver frees them; the next frame redraws in full. A hidden desktop window keeps its caches.

### 7.4 Sampled, Closed-Form Animation

Animations in Rouge are **sampled, not ticked**. Every animated property is stored as a curve with a start timestamp and a precomputed settle time:

- **`Spring`** — closed-form analytical solution for under-, critically, and over-damped springs; retargeting mid-flight samples the current velocity and preserves momentum seamlessly.
- **`Tween`** — duration + `Ease` (`Linear`, `In`, `Out`, `InOut`, `cubic_bezier`).
- **`Decay` & Scroll Flings** — exponential decay `x0 + (v0 / rate) * (1 - e^(-rate * t))`, with closed-form boundary crossing into a bounce spring.
- **`Keyframes`** — declarative multi-stop `Pose` sequences; repeating loops phase-lock to the shared clock so commensurate animations coalesce onto the same frames.
- **`LayoutTransition` (FLIP)** — layout computes the final resting frame once, and the compositor animates a compensating offset (and optional scale stretch) from the previous position.
- **Enter / Exit presence** — exiting fragments dispose their reactive scopes immediately while leaving an orphaned, non-interactive layer in the compositor until the exit curve finishes.

Because every curve knows its exact settle time, `LayerModel::next_change(after)` tells `CompositorActor` precisely when to wake next and when to go idle.

```rust
use rouge::prelude::*;

// Declarative transition: binding runs once per change; spring runs in compositor
fn sliding_tile() -> impl View {
    let shifted = signal(false);

    div()
        .size(48.0)
        .bg(Role::Accent)
        .translate_x(shifted.pick(80.0, 0.0))
        .transition(Spring::snappy())
        .on_activate(move || shifted.toggle())
}

// Imperative compositor-owned motion + derived linear mapping
let drag_y = motion(0.0);
let scrim_opacity = drag_y.map([0.0, 300.0], [0.5, 0.0]);
// drag_y.animate_to(0.0, Spring::smooth()) or drag_y.fling_to(300.0, velocity, Spring::snappy())
```

Layout-affecting properties (width, height, padding) are intentionally excluded from compositor animation; when needed, reading `Motion::value()` opts into per-frame reactive propagation to drive layout or external view placement.

---

## 8. GPU Rendering, Effects, and Damage (`rouge-render`)

### 8.1 Instanced SDF Pipeline and WebGL2 Compatibility

`rouge-render` renders all UI primitives through one instanced WGSL pipeline (`primitive.wgsl`) with analytic signed-distance coverage:

| Primitive | Rendering Strategy |
|---|---|
| `Quad` | Per-corner radii, per-edge borders, solid fill, per-instance scissor clip |
| `Shadow` | Analytic blurred rounded-rectangle SDF (no offscreen blur pass) |
| `Sprite` | Pixel-snapped image drawn one texel per device pixel, from the atlas or its own texture: alpha masks take the color, color (emoji) images keep their own colors and take only its alpha. Draws glyphs and path masks |
| `ImageQuad` | RGBA or alpha-mask texture with source rect, tint, and rounded SDF clip |
| `Path` | CPU-rasterized via `zeno` at device scale, cached by path/stroke/scale/subpixel offset, drawn as an alpha `Sprite` |

To support WebGPU and WebGL2 from the exact same shaders without feature forks:
- **No storage buffers and no compute shaders.**
- **Paged 16 KiB uniform buffers:** Per-draw records (layer affine transform, opacity, backing fill/radii, effect uniforms) append into 16 KiB pages (WebGL2's maximum uniform block size) bound via dynamic offsets.
- **Slotted shared instance buffer:** Retained `DrawList`s upload into power-of-two slots in one shared instance buffer keyed by list ID and revision. Clean layers upload zero bytes on subsequent frames; lists outside their scissor skip upload until visible; idle slots are reclaimed and compacted automatically.
- **Gamma-space compositing:** Swapchains use non-sRGB formats (`Bgra8Unorm` / `Rgba8Unorm`) and blend sRGB-encoded premultiplied colors directly for parity with CSS and design tools.

### 8.2 Flat Scene Representation

Each frame, `Compositor::scene(scale, &surfaces, at)` refills a reusable flat command slice without building an intermediate scene tree:

```rust
pub struct Scene<'a> {
    pub commands: &'a [Command],
    pub lists: &'a DrawLists,
}

pub enum Command {
    Draw(LayerDraw),      // Retained ListKey, Affine transform, opacity, backing fill/radii, scissor, backdrop
    Group(Group),         // Header for the next `len` commands: key, signature, bounds, effect
    Surface(SurfaceDraw), // External SurfaceId, latched frame seq, bounds, transform, opacity, radii
}
```

Each `Group` carries a structural signature computed over its child commands (including the current frame counter of any contained `SurfaceDraw`). During planning, if a group's cached texture matches its signature, the renderer skips all `len` child commands in O(1).

### 8.3 Persistent Scene Target, Damage Tracking, and Backdrop Effects

`Renderer` renders into a persistent offscreen scene texture and blits to the swapchain only when work occurred:

1. **Damage diffing:** Top-level commands are fingerprinted with their device-pixel extents and diffed against the prior frame. Changed, added, or removed extents produce up to 6 disjoint damage rectangles (collapsing to their union above 6). Layers untouched by damage are never encoded. If damage is empty, `Renderer` acquires no swapchain drawable and submits nothing.
2. **Direct frames:** When at least 70% of the window is damaged in two frames in a row and nothing in the frame reads the scene (no backdrop effect), the second frame is drawn straight into the swapchain drawable, skipping the scene and its full-window blit. The scene is then stale, so the next frame drawn into it redraws in full. One-off full frames (first frame, resize, theme switch) still go through the scene, so the small changes that follow stay partial. `RenderStats::direct` counts these frames.
3. **Clear folding:** When the first thing drawn is an opaque, square-cornered quad covering the whole window (usually the app background), its color becomes the clear color and the quad is not drawn.
4. **Backdrop effects (`BackdropBlur`, `Glass`, custom backdrop shaders):** When a layer with a backdrop effect is reached, the damaged portion of the region behind it (expanded by the blur radius) is copied from the persistent scene into a retained clean-copy texture and blurred via a reduced-resolution dual-Kawase down/up chain. Consecutive non-overlapping backdrops share a pass break; unchanged backdrops skip re-blurring entirely. Damage propagation accounts for each effect's `backdrop_reach()` (e.g., glass refraction offset).
5. **Custom `ShaderEffect`s:** Built-in effects (`Blur`, `BackdropBlur`, `ColorMatrix`, `Mask`, `BlendMode`, `Glass`) and user-defined WGSL shaders share one trait. A framework prelude injects `EffectInput` (`local`, `size`, `uv`, `distance`, `coverage`), `sample_content(local)`, `sample_backdrop(local)`, `shape_sdf(local)`, `scale_factor()`, and `param(i)` (4 `vec4<f32>`s = 16 floats). Pipelines cache by the `&'static` WGSL pointer, and effect uniforms interpolate smoothly in the compositor under `.transition(...)`.

```rust
pub trait ShaderEffect: 'static {
    const WGSL: &'static str;
    const INPUTS: Inputs;                // Inputs::CONTENT | BACKDROP | BOTH
    const CLOCK: Option<usize> = None;   // Optional uniform index receiving elapsed seconds

    fn uniforms(&self, uniforms: &mut [f32; 16]) {}
    fn margin(&self) -> f32 { 0.0 }
    fn content_blur(&self) -> f32 { 0.0 }
    fn backdrop_blur(&self) -> f32 { 0.0 }
    fn backdrop_reach(&self) -> Option<f32> { None }
}
```

```rust
use rouge::prelude::*;

struct Dim(f32);

impl ShaderEffect for Dim {
    const INPUTS: Inputs = Inputs::CONTENT;
    const WGSL: &'static str = r#"
fn effect(in: EffectInput) -> vec4<f32> {
    let color = sample_content(in.local);
    return vec4<f32>(color.rgb * param(0).x, color.a);
}
"#;

    fn uniforms(&self, values: &mut [f32; 16]) {
        values[0] = self.0;
    }
}

fn dimmed_label() -> impl View {
    div().effect(Dim(0.5)).child(text("Dimmed"))
}
```

---

## 9. Shared GPU Surfaces and Web Views

### 9.1 Zero-Copy Foreign Surfaces (`rouge-render`, `rouge-core`)

A **surface** integrates externally produced GPU frames (3D viewports, video decoders, camera feeds, future composited web engines) as an ordinary compositor layer. Because it is a normal layer, rounded clipping, transforms, scroll containers, enter/exit animations, and backdrop glass work above and around it with zero special cases.

Surfaces use an explicit buffer-queue protocol between an isolated producer actor (`SurfaceProducer: Send`) and the compositor-owned `Surfaces` registry — no shared locks, no UI-thread round-trips on frame submission, and **no CPU pixel copies**:

```rust
pub fn surface_channel() -> (SurfaceProducer, SurfaceSource);

pub enum SurfaceEvent {
    Attached,
    Configure(SurfaceConfig),          // physical width, height, scale, visible
    FrameRequest { target: Instant },  // compositor pacing signal
    Detached,
}

impl SurfaceProducer {
    pub fn cx(&self) -> Option<&SurfaceCx>; // Rouge's wgpu Device, Queue, AdapterInfo
    pub fn configure(&mut self, desc: BufferDesc) -> Result<(), SurfaceError>;
    pub fn acquire(&mut self) -> Option<(BufferRef, &SharedBuffer)>;
    pub fn submit(&mut self, frame: Frame);
    pub fn request_frame(&self);
    pub fn fail(&self, error: SurfaceError);
    pub async fn recv(&mut self) -> Option<SurfaceEvent>; // also try_recv, blocking_recv
}
```

```rust
// Mounting a surface in a view:
fn viewport(source: SurfaceSource) -> impl View {
    surface(source)
        .w_full()
        .h(240.0)
        .rounded(Corners::all(12.0))
        .fallback(|error| text(error.to_string()))
}
```

Protocol semantics:
- **Allocation & Sharing:** `producer.configure(BufferDesc::new(w, h).sharing(s))` allocates a triple-buffered pool via `SurfaceCx`. `Sharing::Device` allocates `wgpu::Texture`s on Rouge's shared device (works everywhere, including the browser). `Sharing::Native` allocates OS-shareable GPU memory — `IOSurface` imported via `wgpu::hal::metal` on macOS (the sole Metal-specific interop module); DMA-BUF import on Linux is planned behind the same enum. Unsupported sharing or incompatible formats return a typed `SurfaceError`, mounting the element's `.fallback(...)` view.
- **Mailbox latching & compositor pacing:** The registry uses a mailbox queue: at composite time, the newest submitted frame wins and superseded frames recycle immediately. Producers never run wall-clock timers; they call `request_frame()` and receive `SurfaceEvent::FrameRequest { target }` after presentation only while the surface is visible.
- **GPU-ordered buffer recycling:** A buffer is read-only to the producer from `submit` until `acquire` returns it. Retired buffers return to the producer's free list only after `Queue::on_submitted_work_done` confirms GPU sampling has completed.

### 9.2 System Web Views (`rouge-webview`, optional)

For embedding live web pages without shipping a browser binary, optional `rouge-webview` provides `web_page(content)` and `web_view(page)` backed by the OS engine (`WKWebView` on macOS/iOS, `WebKitGTK` on Linux/X11, `WebView` on Android, `<iframe>` in the browser), including isolated-world content scripts with a `rouge` message bridge. Because the OS places these views above Rouge's GPU surface, `web_view` registers its bounds via `occlude(...)` so anchored popovers and menus route around it rather than drawing underneath.

---

## 10. Text, Input, Accessibility, and Platform Hosts

### 10.1 Text Shaping, Glyph Atlas, and Unified Editing

- **Shaping & Rasterization (`rouge_core::text`):** Parley handles bidi, Unicode line breaking, font fallback, rich spans, and hanging indents; `swash` rasterizes glyphs into four horizontal subpixel buckets: outlines as alpha masks, COLR outlines and color bitmaps as premultiplied RGBA.
- **Atlas (`rouge_render::Atlas`):** Glyphs and path masks share one per-window atlas with an alpha texture (2048 px wide) and a color texture (1024 px wide), each starting at 1 MiB and capped at 16 MiB. Images are shelf-packed, and each frame's new images are uploaded as one strip per shelf. Nothing is ever copied between textures: an atlas that has not been uploaded yet grows in place, and one that has is reset when it fills up. A reset doubles the full texture (up to the cap), drops the sprite cache and repaints every layer once, so the atlas holds only what is in use. Images over 256 device pixels on a side, and any that still do not fit after a reset, are drawn from their own texture through the same `Sprite` primitive, so a glyph is never dropped. Quads and shadows sample no texture and join whichever batch surrounds them, so a draw call breaks only when the texture changes.
- **Fonts (`Font`, `TextSystem::add_font`):** Text draws with the fonts registered on the `TextSystem`, plus the system fonts when it was built with them (`App::system_fonts`, on by default on native hosts; scripts, `component_test()` and stories turn them off so images match across machines, and the browser has none). A `Font` carries its bytes and its roles: `system_ui()` backs the default `system-ui` family, `emoji()` fills Parley's emoji slot (searched after the requested families for every emoji cluster, so spans with their own family get emoji too), and `fallback_for(scripts)` fills fontique's per-script fallback lists. Registered fonts come before system fonts for each role. Registering the same bytes again adds only the new roles. `rouge-widgets` bundles Inter (`system_ui`) and Lilex, and, behind the opt-in `emoji-font` feature, Twemoji as COLRv0, because swash draws COLRv0 and CBDT/sbix but not COLRv1. The browser host and the headless harnesses register it; desktop uses the OS emoji unless the app registers it.
- **Color-free shaping cache:** `TextSystem::layout` keys its two-generation cache on content, typography, wrapping, and span font attributes — never colors — so hover/theme color changes never reshape text.
- **Unified edit-transaction contract:** `editable(draft)` binds a `Signal<String>` to Parley's cursor/selection model with grouped undo/redo, clipboard, and IME support. Every platform input path (desktop keys/IME, browser hidden `<textarea>`, iOS `UITextInput`, Android `GameTextInput`) talks to the focused editor through one API on `Ui`:

```rust
impl Ui {
    pub fn editor(&self) -> Option<Editor<'_>>;
    pub fn edit_text(&mut self, transaction: EditTransaction);
}

impl EditTransaction {
    pub fn new() -> Self;
    pub fn between(before: &str, after: &str) -> Self; // minimal diff for whole-buffer IMEs
    pub fn replace(self, range: Range<usize>, text: impl Into<String>) -> Self;
    pub fn select(self, anchor: usize, focus: usize) -> Self;
    pub fn mark(self, range: Range<usize>) -> Self;    // authoritative IME composition range
}
```

Offsets are UTF-8 byte indices throughout core (clamped to character boundaries); hosts convert UTF-16 counts only at OS boundaries.

### 10.2 Input, Focus, Keymap, and Accessibility

`Ui` is the platform-independent input boundary — hosts call typed methods (`pointer_moved`, `pointer_down`, `scroll_drag`, `scroll_release`, `touch`, `key_down`, `ime`, `file_drop`, `set_size`, `set_device_scale`, `set_keyboard_inset`, `set_safe_area`, `set_appearance`, `set_route`) in logical zoomed coordinates.

- **Hit testing & dispatch:** Walks the element tree using the compositor's current animated layer transforms, respecting clips and `.pass_through()`. Events bubble to the root unless `stop_propagation()` is called; handlers execute untracked inside a reactive `batch`. Pointer capture and axis-locked drags (`.drag_axis(...)`) arbitrate cleanly with touch scrolling.
- **Focus & actions:** Focus traversal obeys `tab_index` and confines Tab navigation to the innermost `.focus_scope()`, restoring previous focus when a modal/popover unmounts. `.bind_key(chord, action)` and `.on_action(|a: &MyAction| ...)` resolve from the deepest focused element outward, followed by window menu shortcuts.
- **Clipboard & persistence:** `Clipboard` uses async `PasteRequest` tokens that automatically drop stale answers if focus or content changed before arrival. Optional `rouge::persist` provides `persisted(key, signal_or_keyed_list)` over an async `Storage` trait (`FileStorage` on native, `LocalStorage` on web, `MemoryStorage` in tests).
- **Accessibility:** Semantic roles, names, states, and editable text-run geometry are derived directly from the retained element tree and Parley layouts, exposed via AccessKit on desktop (`accesskit_winit`) and Android (`accesskit_android`), and queryable by role/name in `TestUi`.

### 10.3 Shared `Driver` and Platform Hosts (`rouge`)

Applications start through a single cross-platform entry point:

```rust
use rouge::prelude::*;

fn main() -> Result<(), rouge::AppError> {
    App::new()
        .window(WindowOptions::default().title("Counter").size(800.0, 600.0), counter)
        .run()
}
```

A single `Driver` manages the window's `Ui`, swapchain `Target`, frame token, window commands (`WindowHandle`), menus, cursor changes, and profiling. Each platform implements the internal `Platform` trait (selected by one `cfg_select!`):

- **Desktop & iOS (`platform::native`):** Built on `winit`, sharing one `Runtime`, one `Gpu`, and one threaded `CompositorActor` across all windows. macOS integrates native menus via `muda`; Linux renders Rouge's `menu_bar`. iOS attaches a `UITextInput` responder directly backed by `Ui::editor()` / `Ui::edit_text()` and reports `keyboardLayoutGuide` into `keyboard_inset()`.
- **Browser (`platform::web`):** Custom DOM host with `App::run` and `App::mount().await`. Requests WebGPU first and falls back to WebGL2 (`?rouge_backend=gl`). Runs `CompositorActor` inline on demand via `requestAnimationFrame` only when dirty or animating. Uses a caret-positioned hidden `<textarea>` for IME and native DOM `copy`/`cut`/`paste` events for permission-free clipboard integration.
- **Resize (`platform::native`):** On `Resized` or `ScaleFactorChanged` the runner records the new size, pumps compositor events, sends `Message::Resizing`, lays out at the new size, and then waits inside the handler (`settle`, capped at 500 ms) until the frame carrying that geometry has been presented, stepping again if an earlier commit was still in flight. A duplicate resize has nothing to wait for and returns at once. On macOS and iOS the window's `CAMetalLayer` is set to pin its contents to a corner instead of scaling them, with the clear color behind, so a frame that misses the wait shows a strip at the far edge rather than stretched content. Geometry frames there are acquired with `presentsWithTransaction` and handed to the main thread (in both threaded and inline modes), which waits for GPU completion and presents them inside the resize handler so the drawable and the layer's new bounds reach the screen in the same Core Animation transaction; a frame applied outside a resize handler flushes its explicit transaction immediately, and a handed-off frame whose size no longer matches the window is dropped. `ROUGE_RESIZE_SYNC=off` disables the transactional path for comparison, and `mise run perf:resize-proof` checks the result on screen: with `ROUGE_PROOF=1` the app draws a green edge and one-pixel rulers over its content, and `scripts/resize-proof.swift` resizes the window while recording every composed frame, failing unless each one has the edge on the window's edge (a misfit otherwise) and crisp rulers (scaled otherwise).
- **Android (`platform::android`):** Built on `android-activity` (`GameActivity`, no `winit`). Handles Android's ephemeral surface lifecycle by sending `Message::Detach` on `TerminateWindow` and `Message::Attach` on `InitWindow` without rebuilding `Ui`, preserving the entire element tree and compositor state across background/foreground transitions.

---

## 11. Verification, Testing, and Performance Budgets

### 11.1 Headless Deterministic Testing (`TestUi`)

`TestUi` runs the real `Ui`, `CompositorActor`, `Surfaces`, and `Renderer` on a headless GPU with a pinned deterministic clock. Tests assert both functional behavior and architectural invariants (e.g., verifying that scrolling, animations, and surface frames execute zero layouts, paints, or buffer uploads via `FrameStats` and `RenderStats`):

```rust
#[cfg(test)]
mod tests {
    use super::counter;
    use rouge::core::testing::TestResult;
    use rouge::widgets::testing::component_test;

    #[rouge::test]
    fn counter_updates_its_label() -> TestResult {
        let mut ui = component_test().build(counter);

        ui.click_on("add")?;
        assert_eq!(ui.text_of("count").as_deref(), Some("Count: 1"));

        // Deterministic clock & compositor-only sampling:
        let before = ui.stats();
        let _frame = ui.composite(0.016)?;
        let delta = ui.stats() - before;
        assert_eq!(delta.layouts, 0);
        assert_eq!(delta.paints, 0);
        Ok(())
    }
}
```

The same harness makes its evidence cheap to read and hard to dispute. `Ui::outline()` projects the element tree to one line per node, `TestUi::explain` records what a write caused, `TestUi::measure` counts the work, and `Image::diff` compares pixels. `rouge_core::inspect` defines one step vocabulary, and `TestUi::play` and `App::run_script` (or `ROUGE_SCRIPT`) both run it through the same `perform` function. [AGENTS.md](AGENTS.md#verifying-a-change) lists each tool and the steps.

A running desktop app built with the `devtools` feature speaks the same vocabulary over a Unix socket (`$XDG_RUNTIME_DIR/rouge/<app>-<pid>.sock`, JSON lines defined in `rouge-inspect`). `perform` is resumable: a `Stage` answers `advance`, `idle` and `image` with futures, which are ready at once for `TestUi` and span real frames for the live stage, so one implementation serves both and the event loop never blocks. Each `Ui` can own an `inspect::Journal` (`Ui::record`) that numbers every turn by the user, an agent or the app with its outline diff; with `Ui::lift_input` it turns raw input back into steps (a click becomes `click add`, keys become `type "…"`), and `TestUi` records its transcript in the same journal. Every request gets one reply: a thread per connection hands it to the UI thread, which holds the reply until the work is done (`do` until its steps have run and the window is calm, `wait` until someone has acted and paused, `pick` until an element is chosen), so the client never polls and the app remembers which turns it has already reported. An agent's input never moves the OS pointer, a real press or key cancels its step, and `Message::Capture` reads a frame back from the compositor for `shot` and `film`. The `rouge` command (`rouge-cli`) is the client for people and agents.

`TestSurface` exercises the full zero-copy surface protocol on the headless GPU, and [`rouge-bench`](crates/rouge-bench) runs regression workloads (keyed tables, virtual lists, large editors, scrolling, glass effects) through the same headless path, gating both CPU timings and exact work/memory counters.

### 11.2 Target Performance Budgets

On Apple Silicon or a mid-range Vulkan GPU targeting 120 Hz (8.3 ms frame interval):

| Workload | Budget |
|---|---|
| Idle window | 0 frames, 0% CPU |
| Compositor-only animation frame | < 2 ms CPU |
| Single signal update through paint | < 1 ms CPU (excluding GPU) |
| Scrolling a 100,000-row `virtual_list` | 0 dropped frames |
| 1,000 simultaneously animating layers | 0 dropped frames |
| Full-window `Glass` panel over scrolling content | 0 dropped frames |
| External GPU `Surface` frame (any resolution) | 0 bytes copied through CPU; compositor-only cost |
| Cold start to first presented frame | < 100 ms after window creation |

---

## 12. Trade-offs, Risks, and Future Directions

### 12.1 Known Architectural Trade-offs

| Trade-off | Rationale & Mitigation |
|---|---|
| **Run-once component footguns** (reading a signal outside a closure captures a stale value) | Fundamental cost of zero-diff reactivity; mitigated by `IntoProp` ergonomics, `view!` string interpolation, and a stale-read diagnostic that names the source line in tests and in debug builds. |
| **Backdrop pass breaks** (many overlapping glass layers increase GPU passes) | Mitigated by pass-break merging for non-overlapping backdrops, clean-copy caching, reduced-resolution dual-Kawase blur, damage reach clipping, and `RenderStats` counters. |
| **CPU-rasterized vector paths** (`zeno` alpha masks resample under compositor scale) | Keeps the WebGL2-compatible single pipeline simple and fast for icons and UI strokes; a GPU path tessellator/renderer can back the same primitive later without API changes. |
| **Gamma-space blending** (blends sRGB values instead of linear light) | Intentional choice for visual parity with CSS and design tools. |
| **Non-composited system web views** (`rouge-webview` sits above Rouge) | Avoids shipping a multi-hundred-megabyte browser engine today; mitigated by `occlude` and planned to be superseded by a surface-backed web engine. |

### 12.2 Planned Extensions

The architecture is designed to accommodate these extensions without breaking core abstractions:

- **Linux native surface sharing & cross-API fences:** DMA-BUF import (`VULKAN_EXTERNAL_MEMORY_DMA_BUF`) behind `Sharing::Native`, explicit sync fences on `Frame`, and timed presentation queues (`present_at`) for video and multi-planar YUV sources.
- **Composited web content:** Driving an embeddable engine (e.g., Servo) into `SurfaceProducer` behind the existing `web_view` API so web pages participate in glass, overlays, and compositor transforms.
- **Devtools (`rouge-devtools`):** A visual element/layer inspector, pass-break and invalidation visualizers, and deterministic frame replay powered directly by `LayerDelta` streams, built as another client of the live session in §11.1. Live sessions in the browser, on a phone and on Windows, the source location of an element in `inspect`, and redacting text typed into a secure field (there is no such field yet) are still to do.
- **Accessibility & text completeness:** Browser ARIA bridge, accessible canvas text, and COLRv1 color glyphs.
- **Compositor & renderer expansions:** Clip-rect animation, non-uniform scale, backdrop effects inside rasterized groups, and GPU timestamp queries in benchmarks.
