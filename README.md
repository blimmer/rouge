# Rouge

Rouge is a cross-platform UI framework for Rust whose goal is to be "write once; run anywhere". It uses the GPU to render the UI via [wgpu](https://wgpu.rs) and currently supports MacOS, Linux and web browsers. 

Rouge is heavily inspired by [Leptos](https://leptos.dev/) and [GPUI](https://gpui.rs/). It uses signals for fine-grained state tracking, is GPU accelerated, and supports compositing, shaders, animations and effects.

> **Status:** Rouge is in early development. The API can change at any time.

## Why Rouge?

- **Fast updates.** A component function runs one time. When a signal changes, Rouge changes only the properties that read it. Rouge does not re-render and does not diff.
- **No work when idle.** When nothing changes, Rouge draws no frames.
- **Smooth animation.** Springs, tweens and keyframes run in the compositor. Their frames do not cause layout or paint. Rouge has a target of 120 Hz.
- **Effects are built in.** You can use blur, backdrop blur, liquid glass, shadows, masks and blend modes. You can also write your own effects in WGSL.
- **One codebase for three platforms.** The same code runs on macOS, on Linux and in the browser (WebAssembly with WebGPU, or WebGL2 where WebGPU is missing).
- **Two ways to write views.** Use Rust builder chains, or use JSX-style markup with `view!`. Both make the same calls, so you can use them together.
- **A full set of widgets.** Rouge has buttons, text inputs, menus, popovers, tabs, modals, sheets, sliders and more. For phones it adds navigation bars and stacks, grouped lists, search fields, chips, pagers, wheel pickers, alerts and a floating action button. On a phone-sized touch window the same popovers, menus and modals present as bottom sheets, tabs become a floating tab bar, sidebars become drawers and controls grow to touch size. Markdown and syntax highlighting are optional features.
- **Easy to test.** `TestUi` runs your UI without a window. A test can click, type and press keys, and then examine the result as text, as pixels or as counted work.

## Quick start

Rouge needs Rust 1.100 or later. Add it to your `Cargo.toml`:

```toml
[dependencies]
rouge = "0.1"
```

Put this code in `src/main.rs`:

```rust
use rouge::prelude::*;

fn counter() -> impl View {
    let count = signal(0);

    div()
        .flex()
        .col()
        .items_center()
        .gap(12.0)
        .p(24.0)
        .child(text(move || format!("Count: {}", count.get())).text_size(24.0))
        .child(button("+ 1").on_click(move || count.update(|c| *c += 1)))
        .child(show(move || count.get() >= 5, || text("That is a lot of clicks.")))
}

fn main() -> Result<(), rouge::AppError> {
    App::new()
        .window(WindowOptions::default().title("Counter"), counter)
        .run()
}
```

Then run it:

```sh
cargo run
```

### How it works

1. `counter` runs one time. It makes the UI tree.
2. `signal(0)` makes a value that the UI can watch.
3. The closure in `text` reads `count`. When `count` changes, Rouge runs only this closure again and changes only this text.
4. `show` adds its child when the condition is true. It removes the child when the condition is false.

## Examples

### Use markup

This view is the same as the counter above. `#[component]` lets you use a function as a tag in `view!`.

```rust
#[component]
fn counter() -> impl View {
    let count = signal(0);

    view! {
        <div flex col items_center gap=12.0 p=24.0>
            <text text_size=24.0>"Count: {count}"</text>
            <button label="+ 1" on_click={move || count.update(|c| *c += 1)}/>
            <show when={move || count.get() >= 5}>
                <text>"That is a lot of clicks."</text>
            </show>
        </div>
    }
}
```

### Add a glass effect

A backdrop effect changes the content behind an element.

```rust
div()
    .p(16.0)
    .rounded(Corners::all(16.0))
    .backdrop(Glass::new().blur(24.0).refraction(0.4))
    .child(text("Frosted glass"))
```

### Brand shared widgets

Install `UiStyle` inside the window's root view, before constructing its children. For example, `UiStyle { radii: Radii::SHARP, materials: Materials::Solid, ..UiStyle::default() }.provide()` gives shared panels square corners and opaque surfaces. Set `fonts.ui` and `fonts.code` to family names registered with `App::fonts`. The style is chosen at mount; the palette and a `floating_panel`’s emphasis remain reactive. Without a provider, widgets use the original rounded glass style and bundled font families.

### Fonts and emoji

`App::new()` registers Inter and Lilex, and Inter is the `system-ui` font. `App::fonts` adds more fonts. Each one is a `Font`, or bytes for a font you choose by family name:

```rust
App::new().fonts([
    Font::new(brand_bytes).system_ui(),
    Font::new(arabic_bytes).fallback_for([Script::new(*b"Arab")]),
])
```

`fallback_for` draws a script's glyphs when the requested family lacks them, and `emoji()` draws emoji for every family, including spans and code. Fonts you register come before the system's.

On desktop, iOS and Android, text falls back to the system fonts, so emoji look native. A browser has no system fonts. Enable the `emoji-font` feature on `rouge` to bundle Twemoji (about 2 MB); web apps then register it by default. To draw the same emoji on every platform, add it yourself with `App::new().fonts([rouge::widgets::emoji_font()])`, and add `.system_fonts(false)` to use only the fonts you register.

Scripts, `component_test()` and stories ignore the system fonts, so their images look the same on every machine. Without `emoji-font` they draw no emoji.

### Keep data between launches

Turn on the `persist` feature:

```toml
rouge = { version = "0.1", features = ["persist"] }
```

Give each window a storage, then wrap a signal or a keyed list in `persisted`. On macOS and Linux, Rouge keeps the data in files. In the browser, Rouge keeps the data in `localStorage`.

```rust
App::new().window(WindowOptions::default(), || {
    provide_storage(app_storage("My App"));
    todo_app()
})
```

```rust
let todos = persisted("todos", keyed_list(|todo: &Todo| todo.id));
let remaining = memo(move || todos.with_values(|all| all.iter().filter(|t| !t.done).count()));
```

### Update the app

Turn on the `updater` feature:

```toml
rouge = { version = "0.1", features = ["updater"] }
```

Updates are off until a window calls `provide_updater`. `updates!()` reads the feed and public keys that `cargo rouge build` builds into packaged desktop apps, so development builds do not update. For a custom publisher, use `Updates::new(app_id, version).feed(url, channel, keys)`; the signed app ID and channel must match.

```rust
App::new().window(WindowOptions::default(), || {
    provide_updater(updates!());
    my_app()
})
```

The updater checks when the app starts and every six hours; use `check_every` or `manual_checks` to change that, and `download_automatically` to download without asking. Read `status()` to show progress, call `install()` when an update is `Available`, and `relaunch()` once it is `Ready`. A ready update is also installed when the app quits.

```rust
let updater = use_updater().expect("the root view provides the updater");
show(
    move || matches!(updater.status().get(), UpdateStatus::Ready(_)),
    move || button("Restart to update").on_click(move || updater.relaunch()),
)
```

Desktop apps replace themselves in place; copies that cannot, such as Flatpak and Snap installs, report the update with `installable: false`. iOS apps open their App Store page and Android apps use Google Play's in-app updates. See `rouge-update` for how installs work and `rouge-framer` for publishing updates.

### Test a view

`component_test()` makes a `TestUi` with the bundled fonts. It does not open a window. `#[rouge::test]` runs the test inside a reactive runtime.

```rust
use rouge::core::testing::TestResult;
use rouge::prelude::*;
use rouge::widgets::testing::component_test;

#[rouge::test]
fn the_button_adds_one() -> TestResult {
    let count = signal(0);
    let mut ui = component_test().build(move || {
        button("+ 1")
            .test_id("add")
            .on_click(move || count.update(|c| *c += 1))
    });

    ui.click_on("add")?;

    assert_eq!(count.get(), 1);
    Ok(())
}
```

A test can also show what is on screen, what an action changed and what it cost:

```rust
println!("{}", ui.outline());
// window 0,0 200x100
//   button#add "+ 1" 0,0 64x32

let (clicked, work) = ui.measure(|ui| ui.click_on("add"))?;
clicked?;
work.at_most(&[("layouts", 0), ("paints", 1)])?;

let (_, why) = ui.explain(|ui| ui.click_on("add"));
println!("{why}");
```

`ui.render_of("add")?` gives the pixels of one element and `ui.shot("after")?` keeps a PNG.

### Drive an app without a test

Give an app a script and it builds its first window without opening it, runs one step on each line, prints what each step changed and exits. A failed step makes the app return an error.

```sh
printf 'click add\nexpect text count "Count: 1"\noutline --interactive\n' | ROUGE_SCRIPT=- cargo run
```

Each run starts from empty state, because `app_storage` saves nothing while a script runs. Set `ROUGE_SHOTS=dir` to keep the images that `shot` and `film` make, and `ROUGE_SCRIPT_FORMAT=json` to print JSON. [AGENTS.md](AGENTS.md) lists the steps.

### Watch and drive a running app

Build an app with the `devtools` feature and the `rouge` command can talk to it while you use it. What you do, what an agent does and what the app does on its own all land in one numbered journal, in the same steps a script uses.

```sh
cargo run -p rouge --features devtools --example todomvc &
cargo run -p rouge-cli -- ui do 'click new-todo; type "Buy milk"; press Enter'
cargo run -p rouge-cli -- ui history
```

`rouge ui wait` blocks until you have acted and paused, `rouge ui pick` asks you to click an element, and `rouge ui export` prints a session as a script. A press or key in the window takes over from an agent at once. This works on Linux and macOS desktops; [AGENTS.md](AGENTS.md) has the full list.

### Work on one component

Add [`rouge-stories`](crates/rouge-stories/README.md) as a development dependency and write a story for each state of a component. `Stories::run` opens a workbench window with the stories and controls for their inputs; `--shots dir` and `--check` work without a window. Run `mise run stories` to see the stories of some Rouge widgets.

## Run the examples

Clone this repository and install [Mise](https://mise.jdx.dev). From the checkout, run `mise trust` and `mise install`, then use `mise run run <example> [platform]`. Omit the platform to run on your macOS or Linux desktop.

```sh
mise run examples            # list examples and supported platforms
mise run run todomvc         # desktop
mise run run todomvc web     # browser
mise run run todomvc ios     # iOS simulator
mise run run smoke android   # connected arm64 Android device or emulator
```

| Example | What it shows | Platforms |
|---|---|---|
| `todomvc` | A full TodoMVC app with routes and saved data | Desktop, web, iOS |
| `gallery` | All of the widgets | Desktop, web, iOS |
| `counter` | The counter | Desktop |
| `glass` | Liquid glass | Desktop |
| `effects` | Blur, masks, blend modes and a custom WGSL effect | Desktop |
| `motion` | Springs, tweens and keyframes | Desktop |
| `diff` | A sample diff with syntax highlighting | Desktop |
| `settings` | A settings screen | Desktop |
| `surface` | GPU content from a different thread, shown with no copy | Desktop |
| `webview` | A thread of cards that embed live web pages | Desktop, web, iOS |
| `smoke` | A form with two text fields, a sheet and a list, packaged by `rouge-framer` | Android |

Use `mise tasks` to list workspace tasks, including the `platform:web:*`, `platform:ios:*`, and `platform:android:*` build and check tasks and the `perf:*` benchmark and profiling tasks. The web and iOS `build` tasks take Cargo example names (such as `component_gallery`); `mise run run` takes the IDs in the table above.

### In the browser

Install Python 3, the `wasm32-unknown-unknown` Rust target, and `wasm-bindgen-cli` at the same version as `wasm-bindgen` in `Cargo.lock`. After `mise run run todomvc web` starts the server, open <http://localhost:8000> in a browser that supports WebGPU or WebGL2. Add `?rouge_backend=gl` to the URL to use WebGL2 where WebGPU is available.

To ship a smaller Markdown app, disable default features on `rouge` and enable `markdown`. Add `rouge-syntax` with `default-features = false` and only the grammar features you need (for example `lang-rust`). Other dependencies can still enable `all-languages` through Cargo feature unification. Web builds use `wasm-opt` and Brotli when installed; to serve `.br` files, configure the host to return `Content-Encoding: br` with the original asset’s content type.

### In the iOS simulator

On an Apple Silicon Mac, select the full Xcode installation with `xcode-select`, install an iOS simulator runtime and the `aarch64-apple-ios-sim` Rust target, then run `mise run run todomvc ios`. This builds, installs, and launches the app and streams its console output. The default simulator is `iPhone 17 Pro`; set `ROUGE_IOS_DEVICE` to a name or UDID from `xcrun simctl list devices available` to use another one.

### On Android

Android support is experimental and needs API level 30 or later. Rouge runs inside a small generated `GameActivity`, so an Android app is packaged with Gradle through [`rouge-framer`](crates/rouge-framer). Install the Android SDK (`ANDROID_HOME`), a JDK (`java` and `keytool` on `PATH`), [`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk), and the `aarch64-linux-android` Rust target, then run `cargo rouge setup android` once in `crates/rouge-framer/tests/fixtures/mobile` to install the pinned NDK, platform and build tools. `mise run run smoke android` builds, installs and starts the smoke app on a connected arm64 device or emulator and streams its log.

An Android app is a `cdylib` that exports `android_main` and gives the activity to Rouge:

```rust
use rouge::platform::AndroidApp;
use rouge::prelude::*;

#[unsafe(no_mangle)]
extern "Rust" fn android_main(android: AndroidApp) {
    let run = App::new()
        .android(android)
        .window(WindowOptions::default(), counter)
        .run();
    if let Err(error) = run {
        eprintln!("{error}");
    }
}
```

## Publish an app

Add the [`rouge-framer`](crates/rouge-framer) preset to your app's `.framer/` project and run `cargo framer`. It generates a GitHub Actions publishing workflow and a `cargo rouge` packaging command for the destinations you enable: GitHub Pages, Linux and macOS downloads, TestFlight/App Store and Google Play. Start with the workflow's `check` channel to validate builds without publishing or providing store credentials. Mobile `preview` uploads to TestFlight or Play internal testing. Mobile jobs do not run for `production`; promote the tested preview build in App Store Connect or Play Console. Downstream preset users can also deploy debug builds with `cargo rouge run ios` or `cargo rouge run android`. Those commands are separate from this repository’s `mise run run` example launchers.

See the [`rouge-framer` setup examples](crates/rouge-framer/README.md) for configuring a downstream app.

## Crates

For most apps, use only the `rouge` crate. It exports all of the other crates.

| Crate | What it does |
|---|---|
| `rouge` | The app, windows and platform hosts. The prelude. |
| `rouge-core` | Elements, styles, layout, text, events, the compositor and `TestUi`. |
| `rouge-widgets` | The widgets, fonts, icons and design tokens. |
| `rouge-reactive` | Signals, memos, effects, tasks and keyed lists. |
| `rouge-render` | The wgpu renderer and effects. |
| `rouge-macros` | `view!` and `#[component]`. |
| `rouge-theme` | Colors and palettes. |
| `rouge-markdown` | Markdown documents that you can parse in parts. |
| `rouge-syntax` | Tree-sitter syntax highlighting. |
| `rouge-webview` | System web views placed by layout, behind the `webview` feature. |
| `rouge-framer` | An opt-in Framer preset for packaging and publishing Rouge apps. |
| `rouge-stories` | An opt-in workbench for components: stories in a window, and pictures and checks without one. |

`rouge-reactive`, `rouge-theme`, `rouge-markdown` and `rouge-syntax` do not need a GPU or a window. You can use them in other apps, for example in a terminal UI.

## Limits

- Rouge does not support Windows.
- On Android, the soft keyboard edits a field through GameTextInput, which holds at most 64 KiB of text; a longer field takes committed text and key events only, without composition or autocorrect. Soft-keyboard composition on iOS has not been verified on hardware yet.
- Rouge draws all widgets itself. The widgets do not look like the native widgets of the platform.
- The macOS and Linux hosts expose widget roles, names and states through AccessKit. Plain-text fields expose their text, caret and selection, and accept selection and replacement requests. Native macOS range read/write has been verified; VoiceOver listening checks and Linux screen-reader verification are still pending. Android attaches `accesskit_android` to the activity's surface; TalkBack editing has not been verified on hardware. The browser has no accessibility bridge.
- Web views (the `webview` feature) use the system web view: WKWebView on macOS and iOS, WebKitGTK on Linux, the system WebView on Android and an iframe in the browser. A page sits above everything Rouge draws, so menus, tooltips and glass cannot cover it. On Linux this needs X11 (run through XWayland on a Wayland session) and `libwebkit2gtk-4.1` 2.40 or later; on Android, WebView 82 or later. The Android backend compiles but has not been run on a device.

For an overview of the framework's architecture, read [design.md](design.md).

## License

Rouge is available under the [MIT license](LICENSE).

Bundled fonts and icons retain their own licenses, included alongside the assets.
