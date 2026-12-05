# rouge-stories

`rouge-stories` is a component workbench for Rouge apps. You write a story for each state of a component that you want to see. Then you browse the stories in a window, change their inputs with controls, and take pictures of them and check them without a window.

## Quick start

Add the crate as a development dependency:

```toml
[dev-dependencies]
rouge-stories = "0.1"
```

Put the stories in an example, such as `examples/stories.rs`:

```rust,no_run
use rouge::prelude::*;
use rouge_stories::{Controls, Stories, StoriesError};

fn main() -> Result<(), StoriesError> {
    Stories::new()
        .title("My app")
        .story("Buttons/Save", save)
        .play("click save\nexpect text save \"Save\"")
        .story("Buttons/Plain", |_| button("Plain"))
        .run()
}

fn save(controls: Controls) -> impl View {
    let label = controls.text("label", "Save");
    let disabled = controls.bool("disabled", false);
    button(label)
        .disabled(disabled)
        .test_id("save")
        .on_click(controls.action("click"))
}
```

Run it with `cargo run --example stories`. To try the workbench in this repository, run `mise run stories`.

| Part | Contents |
|---|---|
| Sidebar | The stories. A `/` in a name puts the story in a group. The search field finds a story by a part of its name. The button beside the title hides the sidebar. |
| Toolbar | The frame (Fit, Phone, Tablet or Desktop), the input (Pointer or Touch) and the appearance (Light or Dark). In a narrow window these settings are behind the Display button. The button at the left shows the sidebar again, and the button at the right hides and shows the panel. |
| Stage | The story. The stage is a frame: it is the story's container and hosts its overlays. In a Phone frame with Touch input, `is_compact()` is true and `input()` is `Touch` inside the story, so the widgets adapt as they do on a phone. |
| Panel | The controls of the story, and the events that the story reports. |

Drag the edge of the sidebar or the top of the panel to resize it, and double-click the edge to return it to its first size. When the stage and the sidebar do not fit side by side, the sidebar opens over the stage and closes when you choose a story. On a phone the stories are the first page, and Back returns to them.

The workbench saves the chosen story, the toolbar settings, the size and visibility of the sidebar and the panel, and the control values, and restores them on the next run, in a browser too. In a browser the address also contains the story, so you can link to it.

## Controls

A control is a value that the workbench owns. Ask for one by name and use it as you use any other signal.

| Method | Editor | Value |
|---|---|---|
| `controls.bool(name, default)` | A toggle | `Signal<bool>` |
| `controls.text(name, default)` | A text input | `Signal<String>` |
| `controls.number(name, default, min..=max)` | A slider | `Signal<f32>` |
| `controls.choice(name, options, default)` | Segments, or a menu for more than four options | `Memo<T>` |
| `controls.action(name)` | None. Each call adds a line to the Events tab. | `Callback` |

A story is built one time, like any Rouge view. Pass a control to a reactive property or read it in a closure, and a change updates only that property. For a property that is not reactive, read the control in `dynamic`, and a change builds that view again:

```rust,ignore
let variant = controls.choice("variant", [ButtonVariant::Primary, ButtonVariant::Ghost], ButtonVariant::Primary);
dynamic(move || button("Save").variant(variant.get()))
```

## Without a window

The same program takes these arguments:

| Arguments | Result |
|---|---|
| `--list` | Prints the id and the name of each story. |
| `--story <name>` | Opens only that story. The story fills the window, so overlays such as sheets and menus appear as they do in an app. |
| `--shots <dir>` | Writes a PNG of each story into `<dir>`, one light and one dark. |
| `--check` | Builds each story and runs the checks below. |

`--story` also limits `--shots` and `--check` to one story. A name can be the full name (`Buttons/Save`) or the id (`buttons-save`). `Stories::frame`, `Stories::touch` and `Stories::dark` set the size, the input and the appearance of the pictures and of a story that is opened alone.

`ROUGE_SCRIPT` works as it does for an app. With `--story`, the script drives that story alone:

```sh
printf 'click save\noutline --interactive\n' | ROUGE_SCRIPT=- cargo run --example stories -- --story buttons-save
```

## Check the stories in a test

`Stories::check` makes each story a test. Call it from one integration test:

```rust,ignore
#[test]
fn the_stories_pass_their_checks() -> Result<(), StoriesError> {
    stories().check()
}
```

For each story, the check reports these problems, all in one error:

- A signal is read while a view is built, so that view will not update.
- A control that you can click or focus has no role or no name for assistive technology.
- A step of the `play` script fails. The steps are those of `ROUGE_SCRIPT`.

## Share one look

- `Stories::palettes(light, dark)` sets the two palettes of your app.
- `Stories::wrap(|story| ...)` puts a view around each story. Use it to install the providers that your components expect, such as `UiStyle`.
- `Stories::fonts(...)` adds the fonts of your app to the bundled fonts.

## Limits

- An overlay attaches to the window, not to the frame. In a Phone frame, a sheet covers the workbench window. Use `--story` with `Stories::frame(Frame::Phone)` to see the overlay at the size of a phone.
- The stage does not show the element outline or the work counters. Use `ROUGE_SCRIPT` with the `outline` and `work` steps.
- There is no hot reload. After a change, run the program again; it opens the same story with the same control values.
