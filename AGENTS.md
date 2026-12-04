
# Agent Instructions

## Coding conventions

### General

1. Prefer using `Foo` over `std::biz::baz::boo::Foo` in code by importing types at the top of the file, e.g. `use std::biz::baz::boo::Foo`.
2. Prefer using `T`, `U`, `V` etc for generic type param names, always start with `T`.
3. Use `thiserror` crate for errors.
4. Avoid `Mutex`, `Arc<Mutex>`, `Semaphore` and other forms of locking where possible. Instead give each task (or thread) ownership of its own resources, or if you must share resources use either structured concurrency or tokio channels via an actor pattern.
5. Crates in this workspace should have "one way to do something" and export a cohesive api -- e.g. if we need to support incremental syntax highlighting _and_ full file syntax highlighting, the incremental API should be designed to cover both use-cases and we should not create parallel implementations.

### Rust docs

1. Never add comments unless explicitly instructed to. 

### Testing

1. Use real objects where possible. When it's not possible, prefer crate-provided test utilities and/or in-memory fakes over mocks.
2. Use the test builder pattern described in this [post](https://jmmv.dev/2020/12/builder-pattern-for-tests.html).
3. Prefer extending an existing fake or test builder to support a use case over creating a new bespoke builder/fake. Good builders and fakes are general purpose, reusable across test suites, and mimic the behavior and APIs of the "real thing".
4. Tests may only test _public_ APIs; never private. Thus, prefer integration tests in `tests/` over unit tests.
5. Put non-shared test helpers at the _bottom_ of files, below the tests.
6. Prefer using `?` in tests by making the test return a `Result` vs using `unwrap`, which is an anti-pattern. 
7. Prefer integration tests in the crate's `tests/`dir over unit tests. Integration test files should match the name and directory structure of the file they test, e.g `src/foo/boo.rs` and `test/foo/boo_test.rs`.

## Verifying a change

Run `mise run verify` before you report a change as done. It runs `fmt-check`, `lint`, `test`, `doc-check` and `framer-check`, prints one line for each, and shows output only for a gate that fails. Name gates to run fewer: `mise run verify lint test`.

| To prove | Use |
|---|---|
| What is on screen | `ui.outline()`: one line per node with role, test id, text, bounds and state. Narrow it with `.within(id)`, `.depth(n)`, `.interactive()` and `.visible()`. |
| What an action changed | `before.diff(&ui.outline())`, or `ui.play("diff")`. |
| Why something changed | `ui.explain(\|ui\| ...)`: the signal written, the effects that ran, each element patched and whether that needed layout or paint. |
| What an action cost | `ui.measure(\|ui\| ...)?` then `work.at_most(&[("layouts", 0), ("paints", 1)])?`. Every counter over its limit is reported at once. |
| How it looks | `ui.render_of(id)?` for one element, `ui.shot(name)?` to keep a PNG, `ui.film(frames, seconds)?` for an animation and `before.diff(&after, 2)` for changed regions. |
| The whole run | `ui.record()` then `ui.transcript()`: steps, what each changed, and a digest that is the same on every run. |

To drive an app without writing a test, give it a script. `ROUGE_SCRIPT=steps.txt cargo run` (or `ROUGE_SCRIPT=-` for stdin) builds the first window headless, runs one step on each line, prints the transcript and exits with an error if a step fails. `ROUGE_SHOTS=dir` keeps the images and `ROUGE_SCRIPT_FORMAT=json` prints JSON.

```
click add
expect text count "Count: 1"
explain click add
outline --interactive
shot after count
```

The steps are `click`, `double-click`, `right-click`, `hover`, `tap`, `type`, `press`, `scroll`, `drag`, `size`, `advance`, `run`, `idle`, `outline`, `diff`, `text`, `rect`, `work`, `shot`, `film`, `expect` and `explain`. A target is a test id (`row#2` for the third match), a quoted text, or `@x,y`. `TestUi::play` runs one step in a test.

A failed lookup names the closest test ids on screen, a click that another element would receive names that element, and a UI that never settles names what keeps it busy. Read the error before you add a probe.

In a debug build, Rouge warns when a signal is read while a view is built, because that view will not update. Read the signal in a closure, or use `get_untracked` or `untrack` when one read is what you want.
