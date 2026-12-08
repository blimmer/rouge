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

**The performance contract:** a signal update costs work proportional to what changed; each frame of a compositor animation or an external surface performs zero reactive, layout, or paint work; an idle application produces zero frames.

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
| **Compositor changes never trigger layout, and trigger paint only when they promote or demote.** | Updating a layer's transform, opacity, scroll offset, backing fill/radii, effect uniforms, or surface frame bypasses Taffy and draw-list generation. A pose or fill change that gives an element its own layer or takes it away again (7.3) repaints the layer the element paints into, once at each end, and never runs Taffy. |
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
   4. **Settle Layout:** Run Taffy if `Dirty::Layout`, update layer-relative bounds and hover under the pointer, hand the laid-out heights of measured virtual-list rows to their lists, publish geometry observers (`Anchor`, editor selections, `ScrollHandle`), and flush. Lay out again while that feedback dirtied layout, **at most four more times** (`MAX_RELAYOUTS`, with a warning if layout still has not settled), so layout feedback (e.g., virtual-list measurements or anchored overlays) lands without lag while remaining strictly bounded. Then resolve the leads of compositor links (6.3) and demote layers whose pose has come to rest (7.3).
   5. **Paint:** Regenerate `DrawList`s only for paint-dirty layers and collect newly packed atlas images. Inside a dirty layer, a container with at least 64 children paints them in segments of 32, each into draw lists of its own, and the tree keeps each segment's lists by container, with where each child sat and which instances it drew, until the container is painted again or removed. Marking an element paint-dirty stamps it and every ancestor up to the layer with the current paint epoch, and layout does the same when an element changes size or something inside it moves relative to it; an element that only moves keeps its stamp, so the check reads one stamp per child. A segment is reused as it is while it holds the same children at the same places under the same clip and none of them was stamped since it was painted. Otherwise it is rebuilt child by child: a child that is unstamped, moved by whole device pixels with its clip and drew no nested layer has its instances copied from the old lists at the offset it moved, and only the others are painted again. A window resize that reflows a wrapped grid, or a row that grows and pushes the rows below it, therefore copies instances rather than painting elements, each child at its own offset; a child that crosses into another segment, as on a prepend, is painted again. A large container inside a child keeps its own segments under its own id, and they are reused the same way when that child is painted again, so a change deep in nested lists repaints one child at each level. Unchanged segments keep their lists' revisions, so they upload nothing and damage nothing. If the atlas fills up, reset it and repaint every layer once, so it holds only the glyphs and path masks in use.
   6. **Place Surfaces:** Compute physical pixel placements and visibility for `surface` elements and queue `SurfaceOp` changes.
2. **`Ui::commit()`** extracts a `Commit` containing only what changed since the last commit (`LayerDelta`, dirty layer draw lists, new atlas images, `SurfaceOp`s, clear color, scale, pixel size). The pixel size is the one the tree was last laid out for, so the size and the content it belongs to always travel together: the compositor resizes its target only to the size of a commit it has applied, and a frame can never be composited at a size it was not laid out for. Hosts report geometry with `Ui::resize(pixels, scale)`, which keeps the exact pixel size; `Ui::set_size` derives it by rounding.
3. **`Driver` & Frame Credit:** Each window's `Driver` holds a `Credit` that numbers its commits, and the actor holds the other half, a `Debt`, for each window (7.2). `Credit::send` stamps the next `seq` on a `Commit`; the `CompositorActor` answers it with `CompositorEvent::Presented(Frame)` carrying the same `seq` and the size the target had when it was answered, and `Credit::acknowledge` takes the highest `seq` answered so far. The credit is available when the newest commit sent has been answered or a required commit (below) is still unsent, and `Driver` only runs UI layout/paint when it is available and `Ui::next_frame()` is due or a commit is required. This keeps one ordinary commit in flight per window and coalesces bursty input automatically. The actor answers a commit exactly once, and only the newest if several arrive before a present, so one answer returns the credit for all of them.
4. **Idle & Scheduled Wakes:** `Ui::next_frame()` returns `Wake::{Idle, At(f64), Now}`. Hosts translate `Wake::At` into OS wait timers (`ControlFlow::WaitUntil` on native, `setTimeout` in the browser). A blinking caret wakes twice per second for 10 seconds and then drops to zero frames.

```rust
pub enum Wake {
    Idle,
    At(f64),
    Now,
}

pub struct Commit {
    pub seq: u64,
    pub layers: LayerDelta,
    pub content: Vec<(LayerId, Vec<DrawList>)>,
    pub atlas: AtlasUploads,
    pub surfaces: Vec<SurfaceOp>,
    pub clear: Option<Color>,
    pub scale: Option<f32>,
    pub size: Option<(u32, u32)>,
}

pub struct Frame {
    pub seq: u64,
    pub size: (u32, u32),
    pub composite: Option<CompositeTiming>,
}

pub struct Credit { sent: u64, acknowledged: u64, required: u64 }           // the Driver's half
pub struct Debt { received: u64, answered: u64, shown: u64, required: u64 } // the actor's half, per window
```

The sequence number is the identity of a commit, and every other question either side asks is a comparison of sequence numbers. `Credit::require` makes the next commit (`sent + 1`) required: the host reported a new size or scale, a replacement device needs a full repaint, or the UI was updated outside a frame (an accessibility request while the window is hidden, a devtools step). A required commit is `due` until it is sent, is sent even when it is empty or another commit is in flight, and `Credit::settled` is true once it has been answered. "Has the frame I am waiting for been presented" is therefore never a coincidence of sizes, so a scale change at the same pixel size, or a commit answered at the size it was laid out for while a newer size waits, is never mistaken for the frame being waited on. Size still decides one thing: a geometry frame handed to the host is dropped when its size no longer matches the window or a required commit is still unsent. `composite` is `None` when the commit was answered without running the compositor, because the window could show nothing (hidden, detached, or between a lost device and its replacement).

### 3.3 Cost Model

| Change | Reactive Work | Layout | Paint | Composite |
|---|---|---|---|---|
| Compositor animation on a layer (transform, opacity, layer fill/radii, effect uniforms) | None | No | No | Yes |
| Pose or transitioned fill of an unlayered element leaves or returns to rest (hover, press, layout glide) | None for a state variant; 1 binding effect for a reactive value | No | Parent layer, on promotion and again on demotion | Yes |
| Scroll (wheel, trackpad drag, touch fling) | Only if a live `Effect` or `Memo` read `ScrollHandle::offset`, or the offset (or a fenced `Anchor`'s origin) leaves a fenced reader's `RectFence` | Only if a `virtual_list` range changes | No | Yes |
| External `Surface` submits a frame | None | No | No | Yes |
| Color/border on a non-layered element | 1 binding effect | No | Owning layer only | Yes |
| Text content change | 1 binding effect | Leaf + dirty ancestors | Owning layer only | Yes |
| Theme palette switch | None (roles resolve at paint) | No | Affected layers | Yes |
| Idle | None | No | No | 0 frames |

---

## 4. Reactivity and Ownership (`rouge-reactive`)

### 4.1 Graph Model and Propagation

The reactive graph is single-threaded and owned by an explicit `Runtime`. Calling `runtime.enter()` binds it to the current thread via an RAII guard; dropping the `Runtime` disposes all nodes and tasks.

- **`Copy` handles:** `Signal<T>`, `ReadSignal<T>` (alias for `Signal<T, ReadOnly>`; only the default `Signal<T, ReadWrite>` can be written), `Memo<T>` (alias for `ReadSignal<T>`), `Selector<K>`, `KeyedList<K, V>`, `Action<T, U>`, `Stored<T>`, `Callback<Args>`, and `Scope` are lightweight `Copy` handles backed by a `SlotMap` arena. Closures capture them freely without `Rc::clone` boilerplate.
- **Push-pull graph coloring:** Writes mark direct subscribers *dirty* and transitive subscribers *check*, queueing reachable effects. During flush, each effect pulls its dependencies; a `Memo` recomputes only if an upstream source actually changed (`PartialEq`). If a memo produces an equal value, its version does not change and downstream consumers do not run. Propagation is glitch-free and runs each node at most once per flush.
- **Unwatched memos:** A memo that no effect watches, directly or through other memos, is not linked into its sources' subscriber lists, so `is_observed()` is exact and a dropped scope leaves nothing behind. It keeps its value and the version of each source its last run read, and a read recomputes it only when one of those versions changed, checking at most once between writes. Reading it twice computes it once, and the first effect that reads it links it and its unwatched sources without recomputing them.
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

All style methods live on `Styled` and lower to `Declaration`s, except an element's name: `test_id` and `access_label` are on `Styled` too but are kept beside the declarations rather than among them. Wrapper views implement `DelegateStyle` to forward the full styling API, names included, without boilerplate:

```rust
pub trait Styled: Sized {
    fn declare(self, declaration: Prop<Declaration>) -> Self;
    fn restyle(self, state: StyleState, delta: StyleDelta) -> Self;
    fn test_id<T>(self, id: impl IntoProp<String, T>) -> Self;
    fn access_label<T>(self, label: impl IntoProp<String, T>) -> Self;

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
- **Names travel with the style:** a `StyleDelta` holds at most one `test_id` and one `access_label`, and `apply` sets them on its target after the declarations. Every `rouge-widgets` widget keeps its caller's style in a `StyleDelta`, so `.test_id(...)` and `.access_label(...)` reach it through `DelegateStyle` with no per-widget code. The widget applies the delta to its root, or takes the name off the delta and puts it where it belongs (a text field's label on its editable, a modal's id on its panel), and derives part ids such as `{id}-input` from it. A name says what an element is, not what state it is in, so a state or condition delta that sets one panics when it is applied.
- **Compositor declarations:** `opacity`, `scale`, `rotate`, `translate_x` and `translate_y` are declarations like any other, so a state delta can carry them (`.active(|s| s.scale(PRESS_SCALE))`, `.disabled(|s| s.opacity(DISABLED_OPACITY))`). They never dirty layout: a change is a compositor change on the element's layer, and an element without one is promoted only while its pose is off identity (7.3). The same methods also take a `Motion` or a mapped `Motion`, which binds the property in the compositor; a property bound by the element's own style stays bound while a state delta sets a plain value for it.
- **Minimal cascade:** Only text properties (`text_color`, `text_size`, `font`, `font_weight`, `italic`, `strikethrough`, `line_height`) inherit down the tree.
- **Paint-time theme resolution:** `Theme` wraps one `Signal<Palette>` (`UiPalette<Color>`) in context. Styles accept `Fill` — either a concrete `Color` or a semantic `Role` (`Role::Surface`, `Role::Accent`, `Role::TextMuted`). Roles resolve at paint time against the element's theme, so switching light/dark mode runs zero binding effects and simply repaints affected layers.
- **Logical pixels, zoom, and adaptive presentation:** All lengths are logical pixels; `zoom() -> Signal<f32>` multiplies device scale so layout and hit testing remain in zoomed logical space while text and paths rasterize crisply at `device_scale * zoom`. Space and input are separate questions. `is_compact()` and `container_size()` describe the nearest container: the window, or any `Div` marked `.contain()` (`COMPACT_WIDTH = 600.0`, or `.compact_below(width)`). `Container` keeps only its anchor and threshold, and each accessor (`size`, `is_compact`, `safe_area`, `keyboard_inset`) returns a memo made for its caller, so reading a size or compactness never follows the container's position and the insets follow it only while an effect reads them. `input() -> ReadSignal<InputKind>` reports `Pointer` or `Touch`. The `compact:`, `touch:` and `pointer:` style variants restyle an element from these without rebuilding it, and `hidden` takes an element out of layout while it stays mounted. Overlays open in the window unless a `.frame()` hosts them, and whether one is a popover or a sheet follows the host's width (`Container::overlay_host()`).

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
pub enum Dirty {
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

### 6.3 Demand-Driven Geometry Handles

Layout and compositor state are read through `Copy` handles -- `Anchor`, `ScrollHandle`, `Motion`, `FocusHandle` -- rather than pushed into `Signal`s every frame. Each handle is one `Stored` slot holding its state and one `Demand` per value it answers, and all four share one mechanism:

- **Pull on read.** A geometry handle answers from the compositor replica at `Clock::now()`, so it is exact even mid-fling, when the UI thread has not run for several frames; `FocusHandle` answers from the focus state the tree last published. Every read query on `LayerModel` takes the time it samples at, and every reader on the UI thread (hit testing, the tree's geometry queries, handles) passes the same `Clock::now()`. `Ui` pins that clock for the length of each turn (a frame, a flush, or one input event and its handlers) and catches the model up to it before applying patches, so within a turn a hit test, an anchor read and a command all see the same instant. `TestUi` keeps the clock pinned to its fake time throughout. An `Anchor` holds a snapshot of everything a layout pass fixes (its bounds, corner radii, paint order, and the chain of enclosing `(LayerId, pivot)` and clip rects) and resolves world bounds against `LayerModel` on demand. The tree's own geometry queries (`window_bounds`, `paint_region`, `to_local`, ...) fill the same snapshot and resolve it the same way, so there is one ancestor walk. Paint order is the element's preorder rank from the last layout pass: one `u32`, so `PaintRegion` is `Copy` and two regions compare with one integer comparison. A `TextRun::track_range` reports into an `Anchor` whose snapshot is the range's rect inside its canvas. Only `Ui` ever mutates the element tree; handles share the `LayerModel` alone, which is plain data that never calls back into user code, so there is nothing to re-enter.
- **Tracked only inside an observer.** A read from an `Effect` or `Memo` mirrors the live value into a backing signal and subscribes to it; a read from an event handler returns the value untracked. Reads that feed a command rather than a view belong in `untrack`. The backing signal is created on the first tracked read and owned by the handle's `Stored` slot, so a handle that is only ever read untracked allocates none, and one created by a short-lived reader outlives that reader.
- **Published only while observed.** `Signal::is_observed()` reports whether a node still has live subscribers, which `rouge-reactive` already tracks exactly and unlinks on branch drop or scope disposal. The publish pass consults it instead of keeping its own subscription counts, so a handle nobody reads costs nothing per frame, a handle whose observer is disposed stops costing anything, and `Tree::following` only keeps the UI thread awake for geometry somebody is actually watching.
- **Optimistic commands.** `ScrollHandle::scroll_to` and `Motion::set` are one-way patches, so each handle holds the requested value in an `Optimistic` slot until the patch is applied and acknowledged. A read between the two sees what was asked for, not the stale replica.

**Compositor anchor links.** One element follows another through `Div::linked(leader, link)` rather than by reading the leader's bounds into a reactive `translate`. The leader is a `Leader`: a `ScrollHandle`, `Scroller` (the follower's nearest scrolling ancestor), an `Anchor`, or a fixed `Rect` in window coordinates. After each layout the tree resolves it to a static `Lead` that the compositor can evaluate on its own: a scroll source key, or the leader's nearest enclosing layer and its rect in that layer's space (the root layer for a window rect, and a zero rect at the window origin while the leader is hidden, removed or inside the follower). Layout re-commits the lead only when it changes, so a leader that scrolls, flings or animates costs nothing on the UI thread. `LayerModel` evaluates the link in `look()`, on the UI-side model and the compositor replica alike, at the same `at` it samples everything else: the leader's world rect is mapped into the follower's parent layer and the `Link` turns it into a translation:

- `Linear` and `Fixed` follow the leader's scroll offset (scrollbar thumbs, pinned gutters).
- `Sticky { top }` works like CSS `position: sticky` for a follower inside the scroller: it keeps the follower at least `top` below the scroller's visible top, but never past the bottom of the follower's parent. Layout resolves the span from the follower's resting top to its parent's bottom into the lead, so the compositor pins it with one clamp and rows remeasured above it re-commit only that span. It is how a row's hover toolbar stays in view while the row is partly scrolled off.
- `Align { x, y }` puts the follower's own laid-out box at a fraction of the leader's spare room (`0, 0` covers the leader's top-left; `0, 1` sits on its bottom edge), which is how tab, segment and picker indicators follow their selection.
- `Offset { x, y, within }` puts the follower at the leader's origin plus a fixed offset, clamped into `within` when one is given. It is how every anchored overlay follows its trigger, and the compositor needs nothing else: no placement rules, no window size, no occlusion rects. The offset and the clamp are measured in the space the follower's parent rests in: a scale or rotation that is still animating on an ancestor (a panel's layer popping in) is left out, so a follower held against the window's edge appears where it will rest instead of sliding there as the ancestor settles. A layer that is exiting keeps the pose it has.

**Overlay placement.** Where a popover goes is decided once, on the UI thread. `Placement::solve(target, measured, within, gap, avoid)` returns a `Placed`: the side it chose (the preferred one, or the roomier one when the panel does not fit), the `offset` and clamp `within` that become its `Link::Offset`, the `max_size` its panel may take, and `safe`, the `RectFence` of trigger origins over which all of that stays true. The fence ends exactly where the decision would change: where the panel stops fitting on the side it took, where it starts fitting again on the preferred side it was flipped away from, and where it would touch a webview occlusion. Where the panel sits along its side (`within`) is clamped by the compositor, so an edge of the trigger meeting the window ends nothing, and `max_size` only needs to stay above the panel's height while it fits, so the room changing under it ends nothing either. A panel that an occlusion pushed off its side, or that overlaps one wherever it goes, holds a fence of one point. `Anchor::fenced_memo` is the reader: it wakes only when the trigger's window origin leaves the fence, and `Ui::next_frame` schedules that wake by mapping the fence onto the one scroller that is moving it (an origin moved by anything else, or by more than one thing, is followed frame by frame). So a popover over a fling rides on the compositor, and the frame its trigger crosses a flip boundary the UI thread wakes once and commits the new side, offset and `max_size` together. A panel that is being held to `max_size` has a fence of one point on its main axis, because its height has to follow the room it has. `rouge-widgets` builds every anchored overlay (`Popover`, `Tooltip`, `HoverCard`, menus, `ContextMenu`) through one `AnchoredOverlay`, and `Modal` and `Backdrop` take `open` and present through the same enter and exit as the rest (`backdrop(open, children)` is the public shell for a panel of one's own: centred or `align_top` over a blurred scrim, or `anchor_below` an `Anchor` with no scrim), switching between a dialog and a sheet whenever the overlay host crosses its compact width.

Because the translation is part of the layer's pose, hit testing, `Anchor` reads and `ui.rect_of` see exactly what the compositor draws at the same instant, and a popover over a fling stays on the compositor with the list instead of waking the UI thread every frame or trailing its trigger by one. A link whose leader changes slides with the follower's `layout_transition` through the ordinary FLIP channels, so an indicator glides between tabs (and turns back mid-slide) without a layout pass, while a follower that was hidden appears in place. Links are evaluated to a fixed depth, so a follower whose leader is itself a follower works and a cycle cannot recurse.

### 6.4 Compositor Scrolling and Virtual Lists

`scroll()` creates a `Div` whose children live inside a dedicated content layer. Its scroll offset is a compositor property, so wheel deltas, trackpad drags, touch pans, rubber-banding, and momentum flings execute without layout or paint.

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollExtent {
    pub viewport: Size,
    pub content: Size,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    Sticky { top: f32 },
    Linear { factor: f32, max: f32, horizontal: bool },
    Fixed { x: bool, y: bool },
    Align { x: f32, y: f32 },
    Offset { x: f32, y: f32, within: Option<Rect> },
}
```

- **Pull-on-read handle:** `scroll_handle()` creates a `Copy` `ScrollHandle` attached via `Scrollable::scroll_handle`. `handle.extent()` returns the layout-only `ScrollExtent` the same pull-on-read way (so scrollbars never wake the UI thread during flings, and a handle is one stored value), and `handle.scroll_to` / `handle.anchor_to` issue one-way commands. `handle.offset()` samples the exact compositor scroll offset at the moment of the call; read inside an `Effect` or `Memo` it also subscribes, so the UI thread wakes per frame only while something is actually watching. Wrap a read in `untrack` when the offset feeds a command rather than a view.
- **Compositor-linked chrome:** `Div::linked(leader, Link::...)` drives sticky headers and toolbars, pinned gutters, and scrollbar thumbs directly in the compositor with zero reactive work per scroll frame (see compositor anchor links in 6.3).
- **Anchored re-layout:** `ScrollHandle::anchor_to` shifts a scroller when content above the viewport changes height without cancelling an active fling's velocity.
- **Virtualization:** `virtual_list(rows, row_height, row)` mounts only visible rows plus overscan. `row_height` is a `RowHeight`: one `f32` for every row (or a signal or closure of one), or a `Fn(usize) -> f32` that estimates each row. `rows` is any `VirtualSource`: a count closure, a `KeyedList`, a `Signal<KeyOrder<T>>` or `Signal<Rc<KeyOrder<T>>>`, a `Signal<Vec<T>>`, `Signal<VecDeque<T>>`, or `ReadSignal` of either, a `Signal<Editor>`, `virtual_items(count, item)`, or one of those with `.keyed(|index| key, |key| index_of)` (bidirectional keying so rows are reused and relocated across insertions, prepends, removals, and reorders), `.keyed_by(|item| key)` on any `VirtualItems<T>` (keying by item value with a lazy untracked rank memo), and `.revised(|index| revision)` (a row whose revision changes is built again under the key it keeps). The source answers `len`, `key(index)`, `entry(index)` and `index_of(key)`. `key` is the row's stable key (the `KeyedList` or `KeyOrder` key, the item key, or the index), and `entry` pairs it with a generation that the list mounts rows by, so a `KeyedList` or `KeyOrder` key that is removed and inserted again remounts its row. The list reads keys only for mounted and measured rows, never for every row. Estimates are read once per row whenever the row count or keys change, and again only for mounted rows when what they read changes, so a row's estimate that changes while it is off screen is picked up when it next mounts. Measured heights replace estimates and follow their key when rows move. Offsets are prefix sums over one paged structure: rows are grouped in pages of 64, and a page is allocated only once one of its rows has a height other than the base height (the uniform row height, or the most common per-row estimate), and holds one height for each of its rows. Measurements are kept beside it by row key and generation, so a measured row keeps its height until a new width or revision forgets it and it falls back to its estimate. A Fenwick tree over each page's excess over the base height, accumulated in `f64`, gives a row's top by summing O(log pages) nodes and one partial page, and finds the row at an offset by descending the tree and walking at most one page. Ten million rows that nobody has estimated or measured allocate nothing and answer both by multiplication and division. Estimates are at least one pixel in a measured list, so a row estimated at zero still mounts and is measured. `VirtualListHandle` (a scroll handle, the attached list's heights, frame and mounted range in one signal, a pending row request and a cached `top_row` memo) answers geometry queries (`scroll_to_row`, `top_row`, `row_bounds`) on demand rather than broadcasting signals every frame.
- **Row data and selection:** `VirtualItems<T>` extends a source with `with_item(index, f)`, `for_each(f)`, and `.keyed_by(|item| key)`; `KeyedList`, `Signal<Vec<T>>`, `ReadSignal<Vec<T>>`, `Signal<VecDeque<T>>`, `ReadSignal<VecDeque<T>>`, `virtual_items`, `.keyed(...)`, `.keyed_by(...)`, and `.revised(...)` implement it. `data_table` takes any `VirtualItems<T>`, so a table and a list share one source abstraction. Its `selection` and `on_open` carry the source's key, and each row binds `is_selected` to one `Selector` over the selection and styles itself with `.selected(...)`, so changing the selection wakes the row it leaves and the row it enters, however many rows are mounted.
- **Measured rows:** `.measure_rows(revision)` sizes rows by their content instead of by `row_height`. Every mounted row carries its index as a tag, and the element the rows are children of carries a type-erased sink into the list's row heights and is registered with the tree; no row holds an `Anchor` and nothing is inserted into a signal as rows mount or unmount. The walk that places elements knows nothing of rows: after it, the tree reads each registered element's width, which is the width its rows are laid out in, and the laid-out height of each of its tagged children, and returns them with the pass. A list nested in a row of another reads only its own rows, and a list ignores a delivery whose width and heights it already has. `Ui` hands them to each list's sink once the pass is complete, before it publishes and flushes, so no signal fires and no user code runs inside layout, the sink never sees the tree, and a height that changes the content extent is laid out again in the same bounded settle loop before anything is painted. A delivery that changes heights re-anchors with `ScrollHandle::anchor_to` on the row under the top of the viewport, so rows that grow or are prepended above the viewport do not move what is in view, and a fling keeps its momentum. A new width or `revision` forgets the heights of rows that are not mounted; mounted rows keep theirs, because layout reports them after every pass. A list laid out at zero width (hidden) reports nothing, so hiding and showing it keeps what it measured. Three effects maintain the heights, and every other change to them is made directly by the sink. One rebuilds them when the count, the row height or the structure changes, sorting carried measurements by prior index and relocating both measurements and the scroll anchor via shift-predicted probes (trying the running shift, zero, and the count delta before falling back to `index_of`, keeping prepends and single-point edits O(1) per measured row without triggering full-list rank maps), one watches the keys of the mounted rows for structural changes that the count does not show, and one applies the mounted rows' estimates whenever the window moves, forgetting unmounted rows' heights when the revision changes. They stay apart because an effect knows only that one of its dependencies fired, not which, and keeps only the dependencies its last run read. The rebuild must stay subscribed to the keys of measured rows between rebuilds (a key can depend on a signal that no mounted row reads), which it would lose if it also ran each time the window moved, unless it read every measured key on every move. The key watcher treats a run in which the mounted rows did not change as a structural change somewhere else, so it cannot also read estimates: an estimate's dependency firing would then rebuild every row. A list that follows its end does so with one effect that reads the count, `following` and a fence around the offset.
- **Scroll fences:** A reader that only cares when the offset crosses a threshold does not follow it. `handle.fenced_memo(|offset| (value, fence))` returns a `Memo` whose closure hands back, with its value, the `RectFence` (a `SpanFence` of offsets on each axis) over which that value stays the same; `y_below(threshold)` and `y_above(threshold)` are the common cases. Each reader holds its own fence: the handle wakes a reader only when a published offset leaves it, then drops that fence until the reader runs again, so a memo nothing observes any more costs nothing. `Ui::next_frame` asks `LayerModel` when a fling first leaves the intersection of the armed fences and returns `Wake::At` that time. The answer is exact rather than sampled: a decay is monotonic, a spring or an overshooting bezier turns at most twice before it can no longer leave (the roots of its velocity, in closed form), so each stretch between turns is checked at its ends and bisected only when one is outside. A `virtual_list` fences its mounted window (the offsets over which the mounted rows, less one overscan's worth, still cover the viewport), `top_row` fences the current row, `track_rows` the visible range, `follow_end` its slop, `ScrollView`'s refresher reads the offset only while overscrolled past the top, `Transcript` wakes for its top edge and `NavBar` for the offsets where its large title folds and returns. A fling through a long list therefore wakes the UI thread once per window of rows instead of once per frame, on the same `LayerModel` replica whether the compositor runs inline or on its own thread, while anything that reads `ScrollHandle::offset` in an `Effect` or `Memo` still follows every frame.

---

## 7. Split-Replica Compositor and Sampled Animation

### 7.1 The Split-Replica Model

A core design problem in UI toolkits is balancing **synchronous UI queries** (hit testing, focus navigation, bounds measurement) against **non-blocking GPU presentation** (animating smoothly at 120 Hz even if the UI thread is busy or waiting on swapchain acquisition).

Rouge solves this by storing compositor state in a plain-data, GPU-free `LayerModel` with **two copies**:

1. **`Layers` (UI side):** The sole writer. Mutations from patches, layout, and paint update `Layers` and mark what they touched. Hit testing and geometry queries read synchronously from this copy without ever blocking on the compositor. `Layers::commit()` cuts a `LayerDelta` of everything touched since the last commit, at the granularity it changed: a layer's plain-`Copy` scalar state (resting property values, frame, scroll extent and offset, links), its child list and effects only when those changed, and each animation track that started, retargeted or ended. A scroll delta or an animation start therefore ships the layer's scalar state and the curves that changed, never its children or effects. Curves that settle on the UI side change nothing a replica would draw, so they ride along with the next commit that carries a real change instead of producing one of their own.
2. **`Compositor` (scene side, inside `CompositorActor`):** Owns a read-only replica of `LayerModel`, the retained `DrawLists`, and the retained command stream described in 8.2. Applying a `Commit` updates the replica in place, and binds/unbinds surfaces. Because both sides share one monotonic epoch `Instant` and `LayerDelta` is `Clone + Debug`, the replica cannot drift from the UI and delta streams can be recorded and replayed deterministically.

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
    Reconnect(Gpu),
    Trim(WindowId),
    Applied(WindowId),
    Resizing(WindowId),
    Capture(WindowId, f64, Captured),
    Wake,
    Shutdown,
}

pub struct WindowConfig {
    pub interval: Duration,
    pub visible: bool,
    pub pacing: Pacing,
}

pub enum CompositorEvent {
    Presented(Frame),
    Handed,
    Surface(SurfaceId, SurfaceStatus),
    Closed,
}
```

`Configure` carries pacing and visibility only. A window's size arrives in a `Commit`; the only places the actor resizes a `Target` are `commit()`, `Attach`, which fits an incoming target to the last committed size, and `Applied`, which does the fit a commit deferred while a frame was out with the host.

Each window paces itself (`Pacing::Compositor`): the next frame starts one refresh interval after the last present, less a lead that grows with the time recent frames took to encode (a quarter of the interval at least). The browser host uses `Pacing::Host` instead, because `requestAnimationFrame` already paces it, so the actor adds no lead or interval of its own. Blocking in drawable acquisition supplies the vsync phase, so no display link is used; on a 120 Hz Mac a `CADisplayLink` source measured the same frame intervals and only shortened the acquire wait by about a millisecond. A window with nothing to draw schedules no wake.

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

`geometry` marks a resize frame (one drawn while a commit that changed the size or scale is still unanswered) and any frame drawn within 100 ms of one, so a frame that follows a resize cannot queue ahead of the next resize's drawable. A resize frame is drawn at once, unpaced, and ordinary frames wait two intervals after one; the window's `FramePacing` keeps when the last was presented. `clear` lets a presenter keep the platform layer's background the colour of the content. `acquiring` runs immediately before a swapchain drawable is acquired and nowhere else, so a frame that draws nothing never touches platform layer state. A target without a presenter presents on the calling thread. A presenter that hands the frame to another thread returns `Pending`, and the `Target` stays pending until the host sends `Message::Applied`: meanwhile the window acquires no second drawable, leaves the target's size alone and schedules no wake, and dropping the target drops the pending frame with it. The actor still emits `Presented` at once so the credit returns; when no commit was waiting on the frame, `CompositorEvent::Handed` announces it instead.

The actor's half of the frame protocol (3.2) is one `Debt` per window: four sequence numbers in the same vocabulary as `Credit`, namely the newest commit `received`, the newest `answered`, the newest whose picture the target has `shown` (zero while it shows nothing the window knows of), and the `required` one, the first commit laid out for the newest size. Each decision the window makes is a comparison of those numbers, not a flag kept in step with them:

| Condition | Derived as |
|---|---|
| An answer is owed | `answered < received`. `Presented` carries `received`, so one answer covers every commit before it. |
| A frame is due now | `shown < received` (a commit not yet drawn, or a target that lost its picture) or a foreign surface produced a frame since the last present; otherwise the compositor's next change. |
| The window holds | `received < required`. `Message::Resizing` tells the actor the host has a size it has not committed yet: `Debt::require` makes the next commit (`received + 1`) required, as `Credit::require` does on the UI side, and nothing laid out for the old size is drawn until it arrives. The `Driver` sends that commit without waiting for the one in flight, so that one is not drawn on its own. |
| A resize frame is owed | `answered < required`. A commit that changes the size or scale requires itself. |
| The drawable is acquired even with no damage | `shown == 0`: a new target, a `Capture` that drew through the window's renderer, or an acquire that failed and is retried. |

A window that can show nothing (hidden, detached, or between a lost device and its replacement) answers each commit at once without drawing, and draws what it missed when it can show again, so no credit is stranded and no change is lost. Apart from that rule, `Detach`, `Attach`, `Reconnect`, `Capture` and a failed acquire only reset `shown`, so `Capture` neither answers nor consumes a commit. A commit for a window that has closed is dropped.

Every host runs the exact same actor via different transports:
- **Dedicated compositor thread (native default):** `rouge_core::spawn` runs `Mailbox::turn` on a `rouge-compositor` thread, keeping swapchain waits and compositor-only animations off the UI thread.
- **Inline (browser default, or `ROUGE_COMPOSITOR=inline`):** The host calls `Mailbox::turn` directly in its event loop / `requestAnimationFrame`.
- **Direct headless (`TestUi`):** Tests drive `CompositorActor::draw` and `frame(now)` synchronously on a fake clock, allowing tests to composite frames ahead of a stalled UI without sleeps or threads.

### 7.3 Layer Promotion

Elements paint into their nearest ancestor layer by default. An element gets its own layer for one of two kinds of reason:

- **Pinned:** `.layer()`, `.rasterize()`, `.animate`, any effect/backdrop/mask/blend, `.linked`, `surface`, enter/exit presence transitions, or a pose property bound to a `Motion`. The element keeps its layer while the reason holds.
- **Ephemeral:** `opacity`, `scale`, `rotate` and `translate_x/y` are style declarations (5.3), and `.transition` and `.layout_transition` only say how a change animates. An element with no pinned reason holds a layer only while its pose is off identity, a transitioned fill or corner radius is fading, or a layout move is gliding. A pose at zero opacity also rests: the element is neither painted nor hit, and a later change seeds the new layer from that pose, so it fades and grows in from where it was. Once it is back at rest, the UI thread demotes it when its last curve settles (`Ui::next_frame` schedules that wake), so resting buttons with press scales and transitions, unchecked checkmarks and hidden hover trays hold no layers.

Promotion and demotion repaint the layer the element paints into (and promotion paints the new layer), and both change the compositor's layer structure, so a hover or press that lifts an element costs one parent repaint and a rebuild of the commands of that parent and its ancestors (8.2) when it starts and again when it settles; every other layer's commands are copied, the frames in between are compositor-only, and neither end runs layout. The parent's draw list is split around the new layer, so the parent's content after the element moves to a new list, which is uploaded and damaged once at each end.

- **Direct layers (default):** Drawn directly into the parent render target with their transform and opacity in the per-draw uniform record. SDF primitives stay crisp at any scale and allocate zero offscreen textures.
- **Rasterized layers:** Rendered into a cached offscreen group texture and composited as one quad when content effects, masks, blend modes, multi-primitive group opacity, or `.rasterize()` require it (group opacity and `.rasterize()` are drawn directly instead when a nested layer reads the backdrop or blends with it). Group textures are cached by a structural + content + surface-frame signature and evicted once unused for 10 seconds, even while the window draws nothing. A low-memory warning (iOS memory warning, Android `onTrimMemory`), a mobile app moving to the background, or a detached window drops every cached texture except images still on screen, and waits for the GPU so the driver frees them; the next frame redraws in full. A hidden desktop window keeps its caches.

### 7.4 Sampled, Closed-Form Animation

Animations in Rouge are **sampled, not ticked**. A layer stores only its resting values; every running animation lives in one sparse table in `LayerModel`, keyed by its target (a layer channel such as a property, a FLIP axis, a scroll axis or an effect value, or a `Motion`), so an idle layer carries no animation state. Each entry is a curve with a start timestamp and a precomputed end, a `Keyframes` run, a property bound to a `Motion`, or an ambient effect clock. Settling, the time everything comes to rest, and the next time anything visible changes are each one pass over that table:

- **`Spring`** — closed-form analytical solution for under-, critically, and over-damped springs; retargeting mid-flight samples the current velocity and preserves momentum seamlessly.
- **`Tween`** — duration + `Ease` (`Linear`, `In`, `Out`, `InOut`, `cubic_bezier`).
- **`Decay` & Scroll Flings** — exponential decay `x0 + (v0 / rate) * (1 - e^(-rate * t))`. A fling is one curve: the decay, the closed-form time it crosses the scroll boundary, and the bounce spring that takes over there.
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

Layout-affecting properties (width, height, padding) are intentionally excluded from compositor animation; when needed, reading `Motion::get()` inside an `Effect` or `Memo` opts into per-frame reactive propagation to drive layout or external view placement.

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
| Group and surface composites | A cached group texture or a latched foreign surface frame drawn as a one-instance `ImageQuad` batch (opaque surfaces ignore their alpha), so compositing them between other primitives switches no pipeline |

To support WebGPU and WebGL2 from the exact same shaders without feature forks:
- **No storage buffers and no compute shaders.**
- **Paged 16 KiB uniform buffers:** Per-draw records (layer affine transform, opacity, backing fill/radii, effect uniforms) append into 16 KiB pages (WebGL2's maximum uniform block size) bound via dynamic offsets.
- **Slotted shared instance buffer:** Retained `DrawList`s upload into power-of-two slots in one shared instance buffer keyed by their `ListKey` and checked against the list's ID and revision. Clean layers upload zero bytes on subsequent frames; lists outside their scissor skip upload until visible. `DrawLists` counts its removals, and a renderer that sees the count change at the start of a draw frees the slots whose list is gone, so a turn that draws the same scene twice (a capture, then a present) sweeps once; slots a renderer stops using any other way expire after 10 idle seconds, and the buffer is emptied and refilled once less than half of it is in use. Group and surface composite quads are built each frame and written to a separate small buffer only when they differ from the ones it holds. Slots, group textures, images and backdrop copies all expire through one table of last-used stamps, which also tells the renderer whether anything it holds sat idle this frame and so when to trim next.
- **Gamma-space compositing:** Swapchains use non-sRGB formats (`Bgra8Unorm` / `Rgba8Unorm`) and blend sRGB-encoded premultiplied colors directly for parity with CSS and design tools.

### 8.2 Node-Indexed Scene

The compositor hands the renderer a retained command stream that refers to a per-frame node table instead of carrying window-space transforms:

```rust
pub struct Scene<'a> {
    pub nodes: &'a [Node],          // per frame: world transform, opacity, device scissor, group offset if grouped, backing fill/radii
    pub effects: &'a [EffectDraw],  // per frame: effect instances with their animated values and clocks
    pub commands: &'a [Command],    // retained: rebuilt only when the structure changes
    pub lists: &'a DrawLists,
}

pub enum Command {
    Draw(LayerDraw),      // node, retained ListKey, backdrop effect index
    Group(Group),         // node, key, content effect index, and the next `len` commands
    Surface(SurfaceDraw), // node, external SurfaceId, bounds
}
```

Layers nest strictly (a nested layer's clip is a rect in its parent's space, links and effects only add to a layer's own pose, and exiting layers stay children of their old parent), so one tree describes transforms, clips and effects alike, and the compositor keeps it as one array rather than separate transform, clip, effect and scroll trees that would all have the same shape. It is a flat root-first array of places, one per layer (two for a layer that can draw through a group: the group's composite and the space inside it), each holding the layer's clip, its last sampled look (pose, fill, radii) and local transform. Every frame it re-samples only the places whose layer has a running track or a link or was touched by a commit, then computes every node in one forward sweep: world transform, product opacity (zero once an exit has finished), device scissor, and for a layer drawn through a group the device-pixel offset its texture is drawn at (the space inside a group keeps only the sub-pixel remainder, so a group that moves by whole pixels keeps its cached texture). A `Group` whose node has no offset is drawn in place: its content follows it as ordinary commands. The sweep also answers when the window next needs a frame, counting an ambient (repeating) animation only while its swept bounds are on screen.

Commands change only when what they say changes: a commit that adds, removes or re-nests a layer, fills or empties one of its effect slots, changes a surface, rasterization, exit or link, or replaces a draw list with one that becomes empty or crosses one primitive; and a layer that draws more than one primitive starting or ending a fade (its opacity leaving 1 or an opacity curve starting, and coming to rest at 1 again), which adds or removes the group it can be drawn through. Whether such a layer is drawn through its group or in place, and whether a layer is hidden by zero opacity or a finished exit, is decided per frame from its node, so neither builds anything. Even then only the changed layers and their ancestors are built again: every place records the range of places, commands and effects its subtree occupies, and a subtree with no change inside it is copied from the previous plan with its indices shifted. Scrolling, flinging, animating transforms or opacity, and changing an effect's parameters therefore build no commands, however many promoted layers move, and lifting one element among thousands of layers builds only its branch (`RenderStats::emitted` counts the commands built in a frame). Culling by clip happens in the renderer: a command whose node's scissor or opacity hides it is skipped while planning the frame.

Each `Group` is followed by the commands of its content, whose nodes are in the group's own space. The renderer derives a group's bounds and signature from that content's device extents and fingerprints (including the current frame of any contained surface), digesting a top-level group's commands once per frame in reverse so each nested group's content is summarised before its parent's; if the cached texture matches, the content is not drawn again.

### 8.3 Persistent Scene Target, Damage Tracking, and Backdrop Effects

`Renderer` keeps the window's picture in an offscreen scene texture, redraws only what changed into it, and blits it to the swapchain only when work occurred. Whether it holds one is its one piece of canvas state, `Canvas`: `Empty` before the first frame and after its memory is released (a trim, or a renderer rebuilt for a new device or surface format); `Retained` while a scene texture holds exactly the picture the last frame's damage record describes, together with whether that frame redrew at least 70% of the window; or `Direct` while frames are drawn straight into the swapchain drawable with no scene and no final blit. A frame drawn into a scene that is missing or of another size allocates one and draws it whole, so no state change ever presents undrawn or stale pixels.

1. **Damage diffing:** Each top-level command that draws anything is fingerprinted from its draw list's identity and revision (or its surface frame, or its group's signature) together with its node's state, with its device-pixel extent taken from that node, and the sequence is diffed against the prior frame; commands outside their scissor are neither hashed nor recorded. Fingerprints the two frames share at the start and at the end are matched in place, so only the span between the first and last change is hashed. Changed, added, or removed extents produce up to 6 disjoint damage rectangles (collapsing to their union above 6). Layers untouched by damage are never encoded. If damage is empty, `Renderer` acquires no swapchain drawable and submits nothing.
2. **Direct frames:** A frame is drawn straight into the drawable when it redraws at least 70% of the window, re-blurs no backdrop from the scene (a backdrop whose blur is reused reads nothing), has a drawable, and there is no scene worth keeping: none (`Direct`), one of another size (a resize), or one the previous frame also redrew mostly (a full-window animation). Going direct releases the scene, so a live resize or a full-window animation holds no scene and does no full-window blit. Every other frame goes through the scene: the first frame drawn after `Direct` (the first partial-damage frame, a backdrop that must be re-blurred, or a frame with no drawable) allocates the scene again and draws it whole. The first frame of a window (`Empty`) and a one-off full frame over a settled scene (a theme switch) go through the scene, so the small changes that follow stay partial. `RenderStats::direct` counts direct frames, and `RenderMemory::scene` is zero while they last. Small changes always go through the scene: on an Apple M4 Pro at 5K, redrawing a caret blink straight into the target cost 3–8× the GPU time of the partial redraw plus blit once the window held ordinary panels, cards, or shadows, because a direct frame shades every covered pixel again while the blit of a compressed render target is cheap.
3. **Clear folding:** When the first thing drawn is an opaque, square-cornered quad covering the whole window (usually the app background), its color becomes the clear color and the quad is not drawn.
4. **Backdrop effects (`BackdropBlur`, `Glass`, custom backdrop shaders):** A backdrop blurs the rectangle behind it, the region behind the glass expanded by the blur reach and rounded out to the blur pyramid's alignment (the blur's footprint is not strictly bounded by its nominal reach, so the alignment padding is read too), via a reduced-resolution dual-Kawase down/up chain into the backdrop's own texture. That one rectangle is what the backdrop's signature hashes, what its damage covers when it moves or resizes, and what it copies. A backdrop whose signature is unchanged reuses its texture and reads nothing, and consecutive non-overlapping backdrops share a pass break. The blur must read only what lies below the glass, but outside a partial frame's damage the scene still holds the last finished picture, glass included, so a re-blurred backdrop reads either the scene or a full-resolution copy of the scene below it:

    | Backdrop in this frame | Reads | Its copy |
    |---|---|---|
    | Nothing it samples changed | nothing (texture reused) | untouched |
    | Re-blurred, the damage covers its rectangle, and it was re-blurred so in the previous frame too (scrolling or animating under the glass) | the scene, clamped to the rectangle | released |
    | Re-blurred, any other frame with a copy (a full frame copies the rectangle whole) | the copy, refreshed within the damage when the glass is reached | kept |
    | Re-blurred, no copy, and the damage does not cover its rectangle | the copy: the frame is drawn in full once and copies the rectangle whole | allocated |

    The copy is what lets a small change under wide glass, such as a blinking caret, redraw only the glass within its reach while the rest of the glass keeps the picture behind it. A copy no re-blur has refreshed for 10 seconds is released like an idle group texture, and is allocated again (with one full frame) by the next change behind the glass that needs it. Damage propagation accounts for each effect's `backdrop_reach()` (e.g., glass refraction offset).
5. **Custom `ShaderEffect`s:** Built-in effects (`Blur`, `BackdropBlur`, `ColorMatrix`, `Mask`, `BlendMode`, `Glass`) and user-defined WGSL shaders share one trait. A framework prelude injects `EffectInput` (`local`, `size`, `uv`, `distance`, `coverage`), `sample_content(local)`, `sample_backdrop(local)`, `shape_sdf(local)`, `scale_factor()`, and `param(i)` (4 `vec4<f32>`s = 16 floats). Pipelines cache by the `&'static` WGSL pointer in a device-wide `Pipelines` the compositor owns and every window of that surface format borrows, so a second window compiles no shader of its own, and effect uniforms interpolate smoothly in the compositor under `.transition(...)`.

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
- **Device replacement:** When the compositor moves to a new GPU device (`Surfaces::reconnect`, after a browser loses its WebGL context or WebGPU device), each attached producer receives `Attached` again, followed by its last `Configure`. Its buffer pool is dropped and `cx()` returns the new device, so a producer must rebuild any GPU resources it created and configure again before it submits.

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

A single `Driver` manages the window's `Ui`, swapchain `Target`, frame `Credit`, window commands (`WindowHandle`), menus, cursor changes, and profiling. Each platform implements the internal `Platform` trait (selected by one `cfg_select!`):

- **Desktop & iOS (`platform::native`):** Built on `winit`, sharing one `Runtime`, one `Gpu`, and one threaded `CompositorActor` across all windows. macOS integrates native menus via `muda`; Linux renders Rouge's `menu_bar`. iOS attaches a `UITextInput` responder directly backed by `Ui::editor()` / `Ui::edit_text()` and reports `keyboardLayoutGuide` into `keyboard_inset()`.
- **Browser (`platform::web`):** Custom DOM host with `App::run` and `App::mount().await`. Requests WebGPU first and falls back to WebGL2 (`?rouge_backend=gl`). Runs `CompositorActor` inline on demand via `requestAnimationFrame` only when dirty or animating. Uses a caret-positioned hidden `<textarea>` for IME and native DOM `copy`/`cut`/`paste` events for permission-free clipboard integration. Survives a lost GPU: on `webglcontextlost` (which it cancels so the browser restores the context) or a WebGPU device-lost callback, it stops drawing, keeps running the `Ui` without committing, and evicts the lost `Gpu` from its shared cache. Context events are handled outside the host's state borrow because the browser can fire them in the middle of a frame. An uncaptured GPU error is ignored when no window is live on its device or a WebGL context is lost, because a lost WebGPU device raises no errors and a lost WebGL context is seen at once by `isContextLost`; any other error is logged as a warning, except that a validation error while the device is live panics in a debug build, since it can only be a bug. The thread's one `SharedGpu` slot holds the cached `Gpu` and the state of the one link that may run at a time. A window that has lost its device is relinked once the page is visible and, for WebGL, the context has been restored: the device-lost callback, `webglcontextrestored` and the page becoming visible all take the same path, so a device lost while the page is hidden is replaced when it is next shown. The link connects a new `Gpu` to the same canvas and `Driver::reconnect` sends `Message::Reconnect`, which drops the device's pipeline cache, rebuilds each window's `Renderer` and re-attaches every surface while the compositor keeps its layers, followed by `Message::Attach` with the new swapchain. The surface format is negotiated again rather than pinned, because a WebGPU context that falls back to WebGL2 can offer a different one, and `Attach` rebuilds the window's renderer when it changes. `Driver::reconnect` also requires a commit (`Credit::require`), so the next frame's commit, carrying the repaint, is sent without waiting for the one in flight and reaches the compositor in the same turn as `Reconnect` and `Attach`; otherwise the replacement renderer would present once before `Ui::repaint_all` had refilled its glyph atlas. Left without a target by `Reconnect`, the actor answers the commit in flight without drawing it, and that answer cannot return credit for the newer commit because its `seq` is older. Only one link runs at a time, and each that finishes starts the next waiting window, so canvases that lose the device together converge on a single replacement `Gpu` instead of each building its own. A link that is still running when a device or context is lost is abandoned and neither cached nor attached, because the `Gpu` it built may be the one that was lost. A failed link stops relinking until the page next becomes visible, a context is restored or a device is lost.
- **Resize (`platform::native`):** On `Resized` or `ScaleFactorChanged` the runner records the new size (`Driver::resize`, which on every host requires a commit and sends `Message::Resizing`), pumps compositor events, lays out and commits at the new size without waiting for a commit in flight, and then waits inside the handler (`settle`, capped at 500 ms) until that commit has been answered (`Credit::settled`). A duplicate resize has nothing to wait for and returns at once. On macOS and iOS the window's `CAMetalLayer` is set to pin its contents to a corner instead of scaling them, with the clear color behind, so a frame that misses the wait shows a strip at the far edge rather than stretched content. Geometry frames there are acquired with `presentsWithTransaction` and handed to the main thread (in both threaded and inline modes), which waits for GPU completion and presents them inside the resize handler so the drawable and the layer's new bounds reach the screen in the same Core Animation transaction; a frame applied outside a resize handler flushes its explicit transaction immediately, and a handed-off frame whose size no longer matches the window is dropped. `ROUGE_RESIZE_SYNC=off` disables the transactional path for comparison, and `mise run perf:resize-proof` checks the result on screen: with `ROUGE_PROOF=1` the app draws a green edge and one-pixel rulers over its content, and `scripts/resize-proof.swift` resizes the window while recording every composed frame, failing unless each one has the edge on the window's edge (a misfit otherwise) and crisp rulers (scaled otherwise).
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
| **Backdrop pass breaks** (many overlapping glass layers increase GPU passes) | Mitigated by pass-break merging for non-overlapping backdrops, reuse of unchanged backdrop blurs, below-glass copies kept only while damage stays partial, reduced-resolution dual-Kawase blur, damage reach clipping, and `RenderStats` counters. |
| **Promotion repaints the parent layer** (an unpinned element gains a layer when its pose leaves identity, a transitioned fill fades or a layout move glides, and loses it once it settles) | Keeps resting elements in their parent's draw list, so a screen of buttons with press scales and transitions holds no idle layers. The cost is one repaint of the parent layer and a rebuild of that branch's commands when a hover or press lifts the element, and again when it settles; the parent's content after the element moves between draw lists, so it is uploaded and damaged at both ends. In a large container only the child holding the element is repainted and the rest of its segment is copied, and `.layer()` pins a layer on an element that animates constantly. |
| **A structural change rebuilds a branch of the command plan** (the plan is one root-first array of places and commands) | Adding, removing or re-nesting a layer, filling or emptying an effect slot, or a layer that draws more than one primitive starting or ending a fade rebuilds the places and commands of that layer and its ancestors, and copies every other subtree with its indices shifted, so the cost of the copy still grows with the plan (`RenderStats::emitted` counts only what was built). In exchange the per-frame sweep is one forward pass, and scrolling, flinging, animating and changing effect parameters rebuild nothing, however many layers move. |
| **One widened full frame after a covering run under glass** | While damage covers the whole rectangle a backdrop samples on consecutive frames (scrolling or animating under the glass), the backdrop blurs from the scene and keeps no below-glass copy. The first partial frame that then has to re-blur it has no history to blur from, so it is drawn in full once, which also restores the copy. |
| **Blur coverage is judged on the sampled rectangle** (`Kernel::reach()` is a slightly loose bound on the pixels a blur reads) | Whether damage covers a backdrop is tested against the region behind the glass rounded out to the blur pyramid's alignment, not the glass expanded by its nominal reach, so a frame whose damage covers the reach but not that padding keeps using the copy. The copy is released slightly less often than an exact footprint would allow, and the blur never reads pixels the frame did not redraw. |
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
