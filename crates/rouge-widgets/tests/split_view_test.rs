use rouge_core::testing::{TestResult, TestUi};
use rouge_core::{Point, Rect, Size, Styled, access, container_size, div, is_compact, text};
use rouge_reactive::{Signal, effect, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::{nav_bar, pane, pane_for, pane_nav, pane_place, split_view};

#[rouge_core::test]
fn a_trailing_pane_that_does_not_fit_opens_as_a_drawer_over_the_page() -> TestResult {
    let (mut ui, shell) = shell(900.0);
    ui.run(0.5);
    assert_eq!(
        ui.rect_of("shell-primary")?,
        Rect::new(272.0, 0.0, 628.0, 600.0)
    );
    shell.thread.set(true);
    ui.run(1.0);
    ui.click_at(400.0, 300.0);
    assert!(!shell.thread.get(), "a press on the scrim closes it");
    ui.run(1.0);
    assert_eq!(ui.bounds_of("thread"), None);
    assert_eq!(ui.bounds_of("shell-scrim"), None);
    Ok(())
}

#[rouge_core::test]
fn a_leading_pane_that_does_not_fit_is_a_drawer_opened_from_the_pages_nav_bar() -> TestResult {
    let (mut ui, shell) = shell(620.0);
    ui.run(0.5);
    assert_eq!(ui.bounds_of("sidebar"), None, "closed until asked for");
    assert_eq!(ui.rect_of("shell-primary")?.size.width, 620.0);
    ui.click_on("feed-nav-back")?;
    ui.run(1.0);
    assert!(shell.sidebar.get());
    assert_eq!(ui.rect_of("sidebar")?, Rect::new(0.0, 0.0, 272.0, 600.0));
    ui.press("Escape");
    ui.click_at(500.0, 300.0);
    ui.run(1.0);
    assert!(!shell.sidebar.get());
    assert_eq!(ui.bounds_of("sidebar"), None);
    assert_eq!(
        ui.access_node(access::Role::Button, "Show sidebar")?.bounds,
        ui.rect_of("feed-nav-back")?
    );
    ui.set_size(Size::new(390.0, 600.0));
    ui.run(0.5);
    assert_eq!(
        ui.access_node(access::Role::Button, "Back")?.bounds,
        ui.rect_of("feed-nav-back")?,
        "among pages the same button goes back to it"
    );
    ui.set_size(Size::new(700.0, 600.0));
    ui.run(0.5);
    assert_eq!(
        ui.rect_of("sidebar")?.origin.x,
        0.0,
        "it fits, so it is back"
    );
    assert_eq!(ui.rect_of("shell-primary")?.origin.x, 272.0);
    assert_eq!(ui.bounds_of("feed-nav-back"), None);
    Ok(())
}

#[rouge_core::test]
fn below_the_stack_width_each_pane_is_a_page_with_a_way_back() -> TestResult {
    let (mut ui, shell) = shell(390.0);
    ui.run(0.5);
    ui.click_on("feed-nav-back")?;
    ui.run(1.0);
    assert_eq!(ui.rect_of("sidebar")?, Rect::new(0.0, 0.0, 390.0, 600.0));
    assert_eq!(
        ui.bounds_of("shell-scrim"),
        None,
        "a page covers the whole view"
    );
    shell.sidebar.set(false);
    shell.thread.set(true);
    ui.run(1.0);
    ui.click_on("thread-nav-back")?;
    ui.run(1.0);
    assert!(!shell.thread.get());
    assert_eq!(ui.bounds_of("thread"), None);
    shell.thread.set(true);
    ui.run(1.0);
    ui.swipe_over(Point::new(5.0, 300.0), Point::new(300.0, 300.0), 0.3);
    assert!(!shell.thread.get(), "a swipe from its inner edge goes back");
    shell.sidebar.set(true);
    shell.thread.set(true);
    ui.run(1.0);
    assert_eq!(ui.play("back")?, "");
    assert!(
        !shell.thread.get() && shell.sidebar.get(),
        "back leaves the last page first"
    );
    ui.press("Escape");
    assert!(
        !shell.sidebar.get(),
        "and escape goes back when nothing else takes it"
    );
    assert_eq!(ui.play("back")?, "unhandled: nothing to go back from");
    Ok(())
}

#[rouge_core::test]
fn panes_reflow_without_remounting_and_report_their_own_size() -> TestResult {
    let (mut ui, shell) = shell(1200.0);
    shell.thread.set(true);
    let band = |x, width| Rect::new(x, 0.0, width, 600.0);
    for (width, leading, primary, thread, scrim) in [
        (1200.0, 272.0, 568.0, 360.0, false),
        (900.0, 272.0, 628.0, 360.0, true),
        (620.0, 0.0, 620.0, 360.0, true),
        (390.0, 0.0, 390.0, 390.0, false),
        (1400.0, 272.0, 768.0, 360.0, false),
    ] {
        ui.set_size(Size::new(width, 600.0));
        ui.run(1.0);
        let sidebar = (leading > 0.0).then(|| band(0.0, leading));
        assert_eq!(ui.bounds_of("sidebar"), sidebar, "sidebar at {width}");
        assert_eq!(ui.rect_of("shell-primary")?, band(leading, primary));
        assert_eq!(ui.rect_of("thread")?, band(width - thread, thread));
        assert_eq!(
            ui.bounds_of("shell-scrim").is_some(),
            scrim,
            "scrim at {width}"
        );
        let class = if primary < 600.0 {
            "compact"
        } else {
            "regular"
        };
        assert_eq!(ui.text_of("feed-size"), Some(format!("{class} {primary}")));
    }
    assert_eq!(ui.text_of("sidebar-size").as_deref(), Some("compact 272"));
    assert_eq!(
        shell.built.get(),
        3,
        "no pane was rebuilt by a change of layout"
    );
    Ok(())
}

#[rouge_core::test]
fn a_home_pane_is_the_first_page_and_back_returns_to_it() -> TestResult {
    let (list, detail) = (signal(false), signal(false));
    let mut ui = component_test().size(390.0, 600.0).build(move || {
        let header = |id: &'static str| {
            let place = pane_place();
            let placed = text(move || format!("{:?}", place.map(|place| place.get())));
            div()
                .size_full()
                .children(pane_nav(Some(format!("{id}-nav"))))
                .child(placed.test_id(id))
        };
        split_view(move || header("feed"))
            .leading(
                pane(signal(272.0), move || header("list"))
                    .presented(list)
                    .home()
                    .test_id("list-pane"),
            )
            .trailing(
                pane(signal(360.0), move || header("detail"))
                    .open(detail)
                    .test_id("detail-pane"),
            )
    });
    ui.run(1.0);
    assert!(list.get(), "stacked, it opens on the home pane");
    assert_eq!(ui.rect_of("list-pane")?, Rect::new(0.0, 0.0, 390.0, 600.0));
    assert_eq!(ui.text_of("list").as_deref(), Some("Some(Page)"));
    assert_eq!(ui.play("back")?, "unhandled: nothing to go back from");
    list.set(false);
    ui.run(1.0);
    assert_eq!(
        ui.text_of("feed").as_deref(),
        Some("None"),
        "the page has no place"
    );
    detail.set(true);
    ui.run(1.0);
    ui.click_on("detail-nav")?;
    assert!(!detail.get(), "a header of its own gets the same way back");
    ui.run(1.0);
    assert_eq!(ui.play("back")?, "");
    assert!(list.get(), "back from the page returns home");
    ui.set_size(Size::new(1200.0, 600.0));
    ui.run(1.0);
    assert_eq!(ui.text_of("list").as_deref(), Some("Some(Beside)"));
    assert_eq!(ui.bounds_of("detail-nav"), None);
    Ok(())
}

#[rouge_core::test]
fn a_home_pane_built_at_a_drawer_width_starts_closed_and_stays_put() -> TestResult {
    let (list, opened) = (signal(false), signal(0));
    let mut ui = component_test().size(640.0, 600.0).build(move || {
        effect(move || {
            if list.get() {
                opened.update(|opened| *opened += 1);
            }
        });
        split_view(|| div().size_full()).min_primary(420.0).leading(
            pane(signal(272.0), || div().size_full())
                .presented(list)
                .home()
                .test_id("list-pane"),
        )
    });
    for _ in 0..4 {
        ui.run(0.1);
        assert_eq!(ui.bounds_of("list-pane"), None);
    }
    assert_eq!(opened.get(), 0, "it was never presented on the way");
    Ok(())
}

#[rouge_core::test]
fn a_pane_beside_the_page_slides_in_and_out_while_the_page_reflows_once() -> TestResult {
    let (mut ui, shell) = shell(1200.0);
    ui.run(0.5);
    shell.thread.set(true);
    ui.run(0.05);
    assert_eq!(
        ui.rect_of("shell-primary")?.size.width,
        568.0,
        "the page makes room at once"
    );
    let mut at = ui.rect_of("thread")?.origin.x;
    assert!(840.0 < at && at < 1200.0, "it is on its way in: {at}");
    let ((), work) = ui.measure(|ui| {
        for _ in 0..20 {
            ui.run(0.05);
            let now = ui
                .bounds_of("thread")
                .map_or(f32::NAN, |bounds| bounds.origin.x);
            assert!(
                now <= at && now >= 840.0,
                "it never passes its place: {now}"
            );
            at = now;
        }
    })?;
    work.at_most(&[("layouts", 0)])?;
    assert_eq!(at, 840.0);
    shell.thread.set(false);
    ui.run(0.05);
    let leaving = ui.rect_of("thread")?.origin.x;
    assert!(
        840.0 < leaving && leaving < 1200.0,
        "it is on its way out: {leaving}"
    );
    assert_eq!(ui.rect_of("shell-primary")?.size.width, 928.0);
    ui.run(1.0);
    assert_eq!(ui.bounds_of("thread"), None);
    Ok(())
}

#[rouge_core::test]
fn a_pane_that_changes_place_moves_without_sliding() -> TestResult {
    let (mut ui, _shell) = shell(1200.0);
    ui.run(1.0);
    ui.set_size(Size::new(620.0, 600.0));
    ui.run(0.02);
    assert_eq!(ui.bounds_of("sidebar"), None, "too narrow, so it is gone");
    ui.set_size(Size::new(1200.0, 600.0));
    ui.run(0.02);
    assert_eq!(ui.rect_of("sidebar")?, Rect::new(0.0, 0.0, 272.0, 600.0));
    Ok(())
}

#[rouge_core::test]
fn a_leading_pane_that_can_close_hides_beside_the_page_and_the_page_follows_it() -> TestResult {
    let (mut ui, shell) = shell(1200.0);
    ui.run(0.5);
    assert_eq!(ui.bounds_of("feed-nav-back"), None);
    assert_eq!(
        ui.access_node(access::Role::Button, "Hide sidebar")?.bounds,
        ui.rect_of("sidebar-nav-back")?
    );
    ui.click_on("sidebar-nav-back")?;
    assert!(!shell.docked.get());
    ui.run(0.05);
    let (sidebar, page) = (ui.rect_of("sidebar")?, ui.rect_of("shell-primary")?);
    assert!(-272.0 < sidebar.origin.x && sidebar.origin.x < 0.0);
    assert!(
        (page.origin.x - sidebar.max().x).abs() < 0.5,
        "the page keeps to the sidebar's edge: {page:?} {sidebar:?}"
    );
    ui.run(1.0);
    assert_eq!(ui.bounds_of("sidebar"), None);
    assert_eq!(
        ui.rect_of("shell-primary")?,
        Rect::new(0.0, 0.0, 1200.0, 600.0)
    );
    assert_eq!(
        ui.access_node(access::Role::Button, "Show sidebar")?.bounds,
        ui.rect_of("feed-nav-back")?
    );
    ui.click_on("feed-nav-back")?;
    assert!(shell.docked.get());
    ui.run(0.05);
    let (sidebar, page) = (ui.rect_of("sidebar")?, ui.rect_of("shell-primary")?);
    assert!(-272.0 < sidebar.origin.x && sidebar.origin.x < 0.0);
    assert!((page.origin.x - sidebar.max().x).abs() < 0.5);
    ui.run(1.0);
    assert_eq!(ui.rect_of("shell-primary")?.origin.x, 272.0);
    shell.thread.set(true);
    ui.run(0.5);
    ui.drag(Point::new(271.0, 300.0), Point::new(301.0, 300.0));
    ui.advance(0.0);
    assert_eq!(shell.sidebar_width.get(), 302.0);
    assert_eq!(ui.rect_of("shell-primary")?.origin.x, 302.0);
    ui.drag(Point::new(301.0, 300.0), Point::new(0.0, 300.0));
    assert_eq!(
        shell.sidebar_width.get(),
        220.0,
        "no narrower than its minimum"
    );
    shell.thread.set(false);
    ui.run(1.0);
    assert_eq!(ui.bounds_of("thread"), None);
    assert_eq!(ui.rect_of("shell-primary")?.size.width, 980.0);
    Ok(())
}

#[rouge_core::test]
fn a_pane_for_a_selection_shows_the_latest_until_it_has_slid_away() -> TestResult {
    let shown = signal(None::<&'static str>);
    let mut ui = component_test().size(1200.0, 600.0).build(move || {
        split_view(|| div().size_full()).trailing(
            pane_for(signal(360.0), shown, |name| text(name).test_id("detail")).test_id("pane"),
        )
    });
    ui.run(0.5);
    assert_eq!(ui.bounds_of("pane"), None);
    shown.set(Some("ada"));
    ui.run(1.0);
    assert_eq!(ui.text_of("detail").as_deref(), Some("ada"));
    shown.set(Some("grace"));
    ui.run(1.0);
    assert_eq!(ui.text_of("detail").as_deref(), Some("grace"));
    shown.set(None);
    ui.run(0.05);
    assert_eq!(
        ui.text_of("detail").as_deref(),
        Some("grace"),
        "kept while it leaves"
    );
    ui.run(1.0);
    assert_eq!(ui.bounds_of("pane"), None);
    assert_eq!(ui.text_of("detail"), None, "and let go once it has left");
    ui.set_size(Size::new(390.0, 600.0));
    shown.set(Some("ada"));
    ui.run(1.0);
    assert_eq!(ui.play("back")?, "");
    assert_eq!(shown.get(), None, "closing the pane clears the selection");
    Ok(())
}

#[derive(Clone, Copy)]
struct Shell {
    sidebar: Signal<bool>,
    docked: Signal<bool>,
    thread: Signal<bool>,
    sidebar_width: Signal<f32>,
    built: Signal<u32>,
}

fn shell(width: f32) -> (TestUi, Shell) {
    component_test().size(width, 600.0).build_with(|| {
        let shell = Shell {
            sidebar: signal(false),
            docked: signal(true),
            thread: signal(false),
            sidebar_width: signal(272.0),
            built: signal(0),
        };
        let built = shell.built;
        let content = move |id: &'static str| {
            built.update(|built| *built += 1);
            let (compact, size) = (is_compact(), container_size());
            let described = text(move || {
                let width = if compact.get() { "compact" } else { "regular" };
                format!("{width} {}", size.get().width)
            });
            div()
                .size_full()
                .child(nav_bar(id).test_id(format!("{id}-nav")))
                .child(described.test_id(format!("{id}-size")))
        };
        let view = split_view(move || content("feed"))
            .leading(
                pane(shell.sidebar_width, move || content("sidebar"))
                    .min_size(220.0)
                    .max_size(380.0)
                    .presented(shell.sidebar)
                    .open(shell.docked)
                    .test_id("sidebar"),
            )
            .trailing(
                pane(signal(360.0), move || content("thread"))
                    .min_size(320.0)
                    .open(shell.thread)
                    .test_id("thread"),
            )
            .test_id("shell");
        (view, shell)
    })
}
