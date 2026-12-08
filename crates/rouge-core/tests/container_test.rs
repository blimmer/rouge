use rouge_core::testing::{RED, TestResult, TestUi, TestUiBuilder};
use rouge_core::view;
use rouge_core::{
    COMPACT_WIDTH, Color, Container, Edges, InputKind, Point, Rect, ScrollHandle, Scrollable, Size,
    Spring, Styled, View, Wake, anchor, container_size, div, dynamic, input, is_compact,
    keyboard_inset, motion, overlay, safe_area, scroll, scroll_handle, show, text,
};
use rouge_reactive::{effect, signal};
use std::cell::Cell;
use std::rc::Rc;

#[rouge_core::test]
fn the_window_is_the_outermost_container_and_input_is_reported_apart_from_it() {
    let mut ui = TestUiBuilder::default()
        .input(InputKind::Touch)
        .build(|| described("window"));
    assert_eq!(
        described_as(&mut ui, "window"),
        "Touch compact 200",
        "the builder's input is set before the root is built, and a 200 point window is compact"
    );
    ui.set_size(Size::new(COMPACT_WIDTH, 300.0));
    assert_eq!(described_as(&mut ui, "window"), "Touch regular 600");
    ui.set_input(InputKind::Pointer);
    assert_eq!(described_as(&mut ui, "window"), "Pointer regular 600");
}

#[rouge_core::test]
fn a_container_reports_its_own_width_to_what_is_inside_it() {
    let wide = signal(150.0);
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(move || {
        view! {
            <div flex size_full>
                <div w=wide h_full contain>{described("side")}</div>
                <div flex_1 h_full compact_below=800.0>{described("main")}</div>
            </div>
        }
    });
    assert_eq!(described_as(&mut ui, "main"), "Pointer regular 850");
    wide.set(300.0);
    assert_eq!(described_as(&mut ui, "side"), "Pointer compact 300");
    assert_eq!(described_as(&mut ui, "main"), "Pointer compact 700");
    wide.set(650.0);
    assert_eq!(described_as(&mut ui, "side"), "Pointer regular 650");
    assert_eq!(described_as(&mut ui, "main"), "Pointer compact 350");
}

#[rouge_core::test]
fn compact_touch_and_pointer_styles_follow_the_container_and_the_input() -> TestResult {
    let wide = signal(700.0);
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(move || {
        view! {
            <div w=wide h_full contain>
                <div test_id="box" w=100.0 h=20.0 compact:w=40.0 touch:h=44.0 pointer:h=28.0/>
            </div>
        }
    });
    assert_eq!(ui.rect_of("box")?.size, Size::new(100.0, 28.0));
    wide.set(400.0);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("box")?.size, Size::new(40.0, 28.0));
    ui.set_input(InputKind::Touch);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("box")?.size, Size::new(40.0, 44.0));
    Ok(())
}

#[rouge_core::test]
fn a_container_that_turns_compact_settles_before_the_frame_is_painted() -> TestResult {
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(|| {
        view! {
            <div flex size_full contain>
                <div w=700.0 compact:w=300.0 h_full/>
                <div flex_1 h_full contain>
                    <div test_id="inner" w=100.0 compact:w=50.0 h=20.0/>
                </div>
            </div>
        }
    });
    assert_eq!(ui.rect_of("inner")?.size.width, 50.0);
    let before = ui.stats();
    ui.set_size(Size::new(500.0, 400.0));
    ui.advance(0.0);
    assert_eq!(
        ui.rect_of("inner")?,
        Rect::new(300.0, 0.0, 50.0, 20.0),
        "the outer container turned compact, which resized the inner one, in one frame"
    );
    assert!((ui.stats() - before).relayouts <= 2);
    Ok(())
}

#[rouge_core::test]
fn a_hidden_element_keeps_its_state_and_reports_no_bounds() -> TestResult {
    let (hide, built, target) = (signal(false), signal(0), anchor());
    let mut ui = TestUi::new(move || {
        view! {
            <div flex size_full>
                <div test_id="pane" w=80.0 h=40.0 when=(move || hide.get(), Styled::hidden)>
                    {dynamic(move || {
                        built.update(|built| *built += 1);
                        div().size(10.0).anchor(target)
                    })}
                </div>
                <div test_id="next" w=20.0 h=40.0/>
            </div>
        }
    });
    assert_eq!(ui.rect_of("next")?.origin.x, 80.0);
    assert_eq!(target.bounds(), Rect::new(0.0, 0.0, 10.0, 10.0));
    hide.set(true);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("next")?.origin.x, 0.0, "it takes no space");
    assert_eq!(target.bounds(), Rect::ZERO);
    hide.set(false);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("next")?.origin.x, 80.0);
    assert_eq!(target.bounds(), Rect::new(0.0, 0.0, 10.0, 10.0));
    assert_eq!(
        built.get_untracked(),
        1,
        "and its content was never rebuilt"
    );
    Ok(())
}

#[rouge_core::test]
fn an_element_on_its_own_layer_that_starts_hidden_is_painted_once_shown() -> TestResult {
    let hide = signal(true);
    let mut ui = TestUi::new(move || {
        div().size_full().bg(Color::WHITE).child(
            div()
                .size(40.0)
                .bg(Color::RED)
                .layer()
                .when(move || hide.get(), Styled::hidden),
        )
    });
    assert_ne!(ui.pixel(10, 10)?, RED);
    hide.set(false);
    ui.advance(0.0);
    assert_eq!(ui.pixel(10, 10)?, RED);
    Ok(())
}

#[rouge_core::test]
fn a_hidden_container_keeps_the_size_it_last_had() {
    let (hide, seen) = (signal(false), signal(Vec::new()));
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(move || {
        let watch = dynamic(move || {
            let size = container_size();
            effect(move || seen.update(|seen| seen.push(size.get().width)));
        });
        view! {
            <div w=700.0 h_full contain when=(move || hide.get(), Styled::hidden)>{watch}</div>
        }
    });
    ui.advance(0.0);
    hide.set(true);
    ui.advance(0.0);
    assert_eq!(
        seen.get_untracked(),
        [1000.0, 700.0],
        "the window's until it is measured, then its own"
    );
}

#[rouge_core::test]
fn a_container_that_slides_keeps_its_laid_out_size() {
    let seen = signal(Vec::new());
    let (mut ui, x) = TestUiBuilder::default()
        .size(1200.0, 400.0)
        .build_with(move || {
            let x = motion(360.0);
            let watch = dynamic(move || {
                let size = container_size();
                effect(move || seen.update(|seen| seen.push(size.get().width)));
            });
            let view = view! {
                <div absolute top=0.0 bottom=0.0 right=0.0 w=360.0 translate_x=x contain>{watch}</div>
            };
            (view, x)
        });
    ui.advance(0.0);
    x.animate_to(0.0, Spring::new(320.0, 30.0));
    for _ in 0..20 {
        ui.run(0.05);
    }
    assert_eq!(
        seen.get_untracked(),
        [1200.0, 360.0],
        "moving it does not resize it"
    );
}

#[rouge_core::test]
fn a_container_sees_only_the_insets_that_reach_it() {
    let mut ui = TestUiBuilder::default().size(400.0, 400.0).build(|| {
        view! {
            <div flex col size_full>
                <div w_full h=100.0 contain>{insets("top")}</div>
                <div w_full flex_1 pb=10.0>
                    <div size_full contain>{insets("bottom")}</div>
                </div>
            </div>
        }
    });
    ui.set_safe_area(Edges {
        top: 40.0,
        right: 0.0,
        bottom: 30.0,
        left: 0.0,
    });
    ui.set_keyboard_inset(250.0);
    assert_eq!(described_as(&mut ui, "top"), "40 0 0");
    assert_eq!(
        described_as(&mut ui, "bottom"),
        "0 20 240",
        "less the 10 points between the container and the window's edge"
    );
}

#[rouge_core::test]
fn an_overlay_leaves_its_container_for_the_window_unless_a_frame_hosts_it() -> TestResult {
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(|| {
        view! {
            <div flex size_full>
                <div w=300.0 h_full contain>
                    {dynamic(|| {
                        let (near, host) = (Container::current().size(), Container::overlay_host().size());
                        text(move || format!("{} in {}", near.get().width, host.get().width)).test_id("sizes")
                    })}
                    {overlay(|| floating("loose"))}
                </div>
                <div w=400.0 h_full frame>
                    <div w=200.0 h_full contain>
                        {overlay(|| floating("framed"))}
                    </div>
                </div>
            </div>
        }
    });
    assert_eq!(
        ui.rect_of("loose")?,
        Rect::new(0.0, 0.0, 1000.0, 400.0),
        "a plain container does not hold the overlays opened inside it"
    );
    assert_eq!(described_as(&mut ui, "loose-size"), "Pointer regular 1000");
    assert_eq!(ui.rect_of("framed")?, Rect::new(300.0, 0.0, 400.0, 400.0));
    assert_eq!(described_as(&mut ui, "framed-size"), "Pointer compact 400");
    assert_eq!(described_as(&mut ui, "sizes"), "300 in 1000");
    Ok(())
}

#[rouge_core::test]
fn reading_insets_once_or_watching_size_leaves_a_containers_fling_to_the_compositor() -> TestResult
{
    let (inside, seen) = (signal(None), signal(Vec::new()));
    let (mut ui, handle) = flung(0.0, move || {
        dynamic(move || {
            let container = Container::current();
            inside.set(Some(container));
            let (size, compact) = (container.size(), container.is_compact());
            effect(move || seen.update(|seen| seen.push((size.get(), compact.get()))));
        })
    });
    ui.run(0.5);
    let container: Container = inside.get_untracked().ok_or("the container was built")?;
    assert_eq!(container.safe_area().get_untracked(), Edges::default());
    ui.swipe_over(Point::new(100.0, 150.0), Point::new(100.0, 50.0), 0.04);
    let released = handle.offset().y;
    assert_eq!(ui.next_frame(), Wake::Idle, "{:?}", ui.busy());
    ui.advance(0.5);
    assert!(
        handle.offset().y > released + 20.0,
        "the fling coasted in the compositor: {released} -> {}",
        handle.offset().y
    );
    assert_eq!(
        seen.get_untracked(),
        [
            (Size::new(200.0, 200.0), true),
            (Size::new(200.0, 100.0), true)
        ],
        "the window's size until it is measured, then its own, and nothing as it scrolls"
    );
    Ok(())
}

#[rouge_core::test]
fn an_effect_on_a_containers_insets_follows_its_moves_and_the_windows_insets() {
    let top = signal(0.0);
    let mut ui = TestUiBuilder::default().size(400.0, 400.0).build(move || {
        view! {
            <div size_full pt=top>
                <div w_full h=100.0 contain>{insets("box")}</div>
            </div>
        }
    });
    ui.set_safe_area(Edges {
        top: 40.0,
        ..Edges::ZERO
    });
    assert_eq!(described_as(&mut ui, "box"), "40 0 0");
    top.set(30.0);
    assert_eq!(described_as(&mut ui, "box"), "10 0 0");
    ui.set_keyboard_inset(350.0);
    assert_eq!(
        described_as(&mut ui, "box"),
        "10 0 80",
        "the keyboard reaches 80 points past the 270 below the container"
    );
}

#[rouge_core::test]
fn an_effect_on_a_containers_insets_follows_its_fling_only_while_it_lives() -> TestResult {
    let live = signal(true);
    let (mut ui, _) = flung(60.0, move || {
        dynamic(move || live.get().then(|| insets("box")))
    });
    ui.set_safe_area(Edges {
        top: 40.0,
        ..Edges::ZERO
    });
    ui.run(0.5);
    ui.swipe_over(Point::new(100.0, 150.0), Point::new(100.0, 130.0), 0.04);
    ui.run(0.5);
    let top: f32 = described_as(&mut ui, "box")
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .parse()?;
    assert!(top > 0.0, "the container scrolled under the inset: {top}");
    live.set(false);
    ui.run(0.5);
    ui.swipe_over(Point::new(100.0, 150.0), Point::new(100.0, 50.0), 0.04);
    assert_eq!(ui.next_frame(), Wake::Idle, "{:?}", ui.busy());
    Ok(())
}

#[rouge_core::test]
fn a_containers_compactness_is_one_memo_whose_readers_run_only_when_it_flips() -> TestResult {
    let (wide, seen, same) = (signal(700.0), signal(Vec::new()), Rc::new(Cell::new(false)));
    let shared = same.clone();
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(move || {
        let cells = (0..40).map(|_| div().w(100.0).h(4.0).compact(|s| s.w(40.0)));
        let probe = dynamic(move || {
            let container = Container::current();
            shared.set(container.is_compact() == container.is_compact());
            let compact = is_compact();
            effect(move || seen.update(|seen| seen.push(compact.get())));
        });
        div()
            .w(wide)
            .h_full()
            .contain()
            .child(probe)
            .children(cells)
    });
    assert!(same.get(), "two reads return the same memo");
    let ((), resized) = ui.measure(|_| wide.set(650.0))?;
    resized.at_most(&[("reactive.memos_run", 1), ("reactive.nodes_created", 0)])?;
    for width in [400.0, 350.0, 700.0, 680.0] {
        wide.set(width);
        ui.advance(0.0);
    }
    assert_eq!(
        seen.get_untracked(),
        [false, true, false],
        "an effect on compactness runs again only when it flips"
    );
    Ok(())
}

#[rouge_core::test]
fn a_container_nobody_reads_creates_no_memo() -> TestResult {
    let (plain, contained) = (signal(false), signal(false));
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(move || {
        let rows = |contain: bool| {
            let row = move |_| {
                let row = div().w(100.0).h(4.0);
                if contain { row.contain() } else { row }
            };
            move || div().children((0..40).map(row))
        };
        div()
            .child(show(move || plain.get(), rows(false)))
            .child(show(move || contained.get(), rows(true)))
    });
    let ((), plain) = ui.measure(|_| plain.set(true))?;
    let ((), contained) = ui.measure(|_| contained.set(true))?;
    assert_eq!(
        contained.get("reactive.nodes_created"),
        Some(
            plain
                .get("reactive.nodes_created")
                .ok_or("missing node count")?
                + 40 * 2
        ),
        "only the anchor and child scope for each contained row"
    );
    Ok(())
}

#[rouge_core::test]
fn reading_a_disposed_nested_container_falls_back_to_zero_bounds() -> TestResult {
    let (mounted, captured) = (signal(true), signal(None));
    let mut ui = TestUiBuilder::default().size(1000.0, 400.0).build(move || {
        let inner = move || {
            let probe = dynamic(move || captured.set(Some(Container::current())));
            div()
                .ml(20.0)
                .mt(10.0)
                .w(300.0)
                .h(100.0)
                .contain()
                .child(probe)
        };
        div().size_full().child(show(move || mounted.get(), inner))
    });
    ui.advance(0.0);
    let container = captured.get_untracked().ok_or("missing container")?;
    assert_eq!(container.size().get_untracked(), Size::new(300.0, 100.0));
    mounted.set(false);
    ui.advance(0.0);
    let target = Rect::new(50.0, 60.0, 10.0, 10.0);
    assert_eq!(container.size().get_untracked(), Size::ZERO);
    assert!(container.is_compact().get_untracked());
    assert_eq!(container.safe_area().get_untracked(), Edges::ZERO);
    assert_eq!(container.keyboard_inset().get_untracked(), 0.0);
    assert_eq!(container.localize(target), target);
    Ok(())
}

fn described(id: &'static str) -> impl View {
    dynamic(move || {
        let (input, compact, size) = (input(), is_compact(), container_size());
        text(move || {
            let width = if compact.get() { "compact" } else { "regular" };
            format!("{:?} {width} {}", input.get(), size.get().width)
        })
        .test_id(id)
    })
}

fn insets(id: &'static str) -> impl View {
    dynamic(move || {
        let (safe, keyboard) = (safe_area(), keyboard_inset());
        text(move || {
            let safe = safe.get();
            format!("{} {} {}", safe.top, safe.bottom, keyboard.get())
        })
        .test_id(id)
    })
}

fn floating(id: &'static str) -> impl View {
    div()
        .absolute()
        .inset(0.0)
        .test_id(id)
        .child(described(match id {
            "loose" => "loose-size",
            _ => "framed-size",
        }))
}

fn described_as(ui: &mut TestUi, id: &str) -> String {
    ui.advance(0.0);
    ui.text_of(id).unwrap_or_default()
}

fn flung<T: View>(top: f32, child: impl FnOnce() -> T + 'static) -> (TestUi, ScrollHandle) {
    let handle = scroll_handle();
    let ui = TestUiBuilder::default()
        .size(200.0, 200.0)
        .input(InputKind::Touch)
        .build(move || {
            let content = view! {
                <div w_full h=2000.0>
                    <div w_full h=100.0 mt=top contain>{child()}</div>
                </div>
            };
            scroll().scroll_handle(handle).size_full().child(content)
        });
    (ui, handle)
}
