use rouge_core::testing::{
    BLUE, GREEN, LINEAR, RED, TestResult, TestUiBuilder, WHITE, assert_near,
};
use rouge_core::{
    Canvas, Color, Path, Point, Rect, RectFence, Styled, TextHit, TextRun, TextStyle, Wake, anchor,
    canvas, div, icon, motion, show,
};
use rouge_reactive::{Signal, effect, signal};
use std::cell::RefCell;
use std::rc::Rc;

#[rouge_core::test]
fn canvas_draws_rects_and_filled_and_stroked_paths_in_local_space() -> TestResult {
    let mut ui = TestUiBuilder::default().clear(Color::WHITE).build(|| {
        let drawing = canvas(|painter| {
            let size = painter.size();
            painter.fill_rect(Rect::new(0.0, 0.0, 20.0, size.height), Color::RED);
            let circle = Path::builder().circle(Point::new(50.0, 30.0), 20.0).build();
            painter.fill(&circle, Color::BLUE);
            let line = Path::builder()
                .move_to(80.0, 30.0)
                .line_to(120.0, 30.0)
                .build();
            painter.stroke(&line, 6.0, Color::GREEN);
        });
        div().size_full().p(10.0).child(drawing.w(150.0).h(60.0))
    });
    ui.advance(0.0);
    let img = ui.render()?;
    assert_near(img.pixel(15, 60), RED, "rect spans the canvas height");
    assert_near(img.pixel(60, 40), BLUE, "circle center");
    assert_near(
        img.pixel(42, 22),
        WHITE,
        "outside the circle but inside its box",
    );
    assert_near(img.pixel(110, 40), GREEN, "stroke centered on the line");
    assert_near(img.pixel(110, 45), WHITE, "stroke is 6 wide");
    let partial = (60..82)
        .filter(|x| (20..235).contains(&img.pixel(*x, 26)[0]))
        .count();
    assert!(
        (1..=3).contains(&partial),
        "the circle edge is antialiased over a pixel or two, got {partial}"
    );
    Ok(())
}

#[rouge_core::test]
fn canvas_redraws_when_a_signal_it_reads_changes_without_layout() -> TestResult {
    let color = signal(Color::RED);
    let mut ui = TestUiBuilder::default().build(move || {
        canvas(move |painter| {
            let bounds = Rect {
                origin: Point::ZERO,
                size: painter.size(),
            };
            painter.fill(&Path::builder().rect(bounds).build(), color.get());
        })
        .size(40.0)
    });
    ui.advance(0.0);
    assert_near(ui.pixel(20, 20)?, RED, "initial");
    let (layouts, _) = ui.passes();
    color.set(Color::BLUE);
    ui.advance(0.0);
    assert_near(ui.pixel(20, 20)?, BLUE, "repainted");
    assert_eq!(ui.passes().0, layouts, "a canvas redraw needs no layout");
    Ok(())
}

#[rouge_core::test]
fn canvas_text_and_icons_scale_into_their_box() -> TestResult {
    let mut ui = TestUiBuilder::default().clear(Color::WHITE).build(|| {
        let label = canvas(|painter| {
            let style = TextStyle {
                size: 40.0,
                ..TextStyle::default()
            };
            painter.text("MM", Point::new(0.0, 0.0), &style, Color::RED);
        });
        let square = icon(Path::svg("M0 0 H12 V24 H0 Z"))
            .color(Color::BLUE)
            .size(48.0);
        div()
            .flex()
            .size_full()
            .child(label.w(100.0).h(60.0))
            .child(square)
    });
    ui.advance(0.0);
    let img = ui.render()?;
    let reds = (0..100).filter(|x| img.pixel(*x, 30)[1] < 100).count();
    assert!(
        reds > 10,
        "glyphs were drawn by the canvas, got {reds} red pixels"
    );
    assert_near(
        img.pixel(110, 24),
        BLUE,
        "the left half of the view box is filled",
    );
    assert_near(img.pixel(140, 24), WHITE, "the right half is empty");
    Ok(())
}

#[rouge_core::test]
fn named_regions_and_runs_are_found_by_name_and_follow_the_canvas() -> TestResult {
    let mut ui = TestUiBuilder::default().size(300.0, 100.0).build(|| {
        let drawing = canvas(|painter| {
            painter.region("left-half", Rect::new(0.0, 0.0, 75.0, 40.0));
            let style = TextStyle::default();
            painter.run(
                TextRun::new(
                    "wide text that overflows",
                    Point::new(80.0, 0.0),
                    &style,
                    Color::BLACK,
                )
                .clip(Rect::new(80.0, 0.0, 20.0, 40.0))
                .name("label"),
            );
        });
        div().p(10.0).child(drawing.w(150.0).h(40.0))
    });
    ui.advance(0.0);
    let region = ui.rect_of("left-half")?;
    assert_eq!(region, Rect::new(10.0, 10.0, 75.0, 40.0));
    let label = ui.rect_of("label")?;
    assert_eq!(label.origin, Point::new(90.0, 10.0));
    assert!(
        label.size.width > 20.0,
        "named runs report their full text extent"
    );
    Ok(())
}

#[rouge_core::test]
fn tagged_runs_report_the_hovered_and_clicked_byte_and_clipped_runs_report_overflow() -> TestResult
{
    let hovered = Rc::new(RefCell::new(Vec::new()));
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let overflow = signal(0.0_f32);
    let (seen, pressed) = (hovered.clone(), clicked.clone());
    let mut ui = TestUiBuilder::default().size(300.0, 100.0).build(move || {
        canvas(|painter| {
            let style = TextStyle::default();
            painter.run(
                TextRun::new("hello world", Point::new(0.0, 0.0), &style, Color::BLACK)
                    .clip(Rect::new(0.0, 0.0, 30.0, 40.0))
                    .tag(7),
            );
        })
        .track_overflow(overflow)
        .on_text_hover(move |hit| seen.borrow_mut().push(hit))
        .on_text_click(move |hit| pressed.borrow_mut().push(hit))
        .w(300.0)
        .h(40.0)
    });
    ui.advance(0.0);
    assert!(
        overflow.get() > 10.0,
        "clipped text overflows by {}",
        overflow.get()
    );
    ui.pointer_moved(Point::new(2.0, 8.0));
    ui.click(Point::new(2.0, 8.0));
    assert_eq!(
        hovered.borrow().last(),
        Some(&Some(TextHit { tag: 7, index: 0 }))
    );
    assert_eq!(
        clicked.borrow().last(),
        Some(&Some(TextHit { tag: 7, index: 0 }))
    );
    ui.pointer_moved(Point::new(200.0, 8.0));
    assert_eq!(
        hovered.borrow().last(),
        Some(&None),
        "text outside its clip is not hit"
    );
    Ok(())
}

#[rouge_core::test]
fn right_aligned_runs_end_at_their_origin() -> TestResult {
    let mut ui = TestUiBuilder::default().size(300.0, 100.0).build(|| {
        canvas(|painter| {
            let style = TextStyle::default();
            painter.run(
                TextRun::new("42", Point::new(100.0, 0.0), &style, Color::BLACK)
                    .right_aligned()
                    .name("number"),
            );
        })
        .w(300.0)
        .h(40.0)
    });
    ui.advance(0.0);
    let number = ui.rect_of("number")?;
    assert!((number.max().x - 100.0).abs() < 0.01, "{number:?}");
    assert!(number.origin.x < 100.0);
    Ok(())
}

#[rouge_core::test]
fn measured_canvas_sizes_to_its_wrapped_text_and_rewraps_on_resize() -> TestResult {
    let width = signal(400.0_f32);
    let content = signal(PARAGRAPH.to_owned());
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let pressed = clicked.clone();
    let mut ui = TestUiBuilder::default().size(500.0, 600.0).build(move || {
        div().flex().col().w(move || width.get()).child(
            wrapped(content, signal(Color::BLACK))
                .on_text_click(move |hit| pressed.borrow_mut().push(hit))
                .element(|canvas| canvas.test_id("wrapped"))
                .w_full(),
        )
    });
    ui.advance(0.0);
    let wide = ui.rect_of("wrapped")?;
    let body = ui.rect_of("body")?;
    assert!(body.size.height > LINE * 1.5, "the text wraps: {body:?}");
    assert!(
        (wide.size.height - body.size.height - PADDING).abs() <= 1.0,
        "{wide:?} {body:?}"
    );

    width.set(200.0);
    ui.advance(0.0);
    let narrow = ui.rect_of("wrapped")?;
    let body = ui.rect_of("body")?;
    assert!(
        narrow.size.height > wide.size.height,
        "{wide:?} -> {narrow:?}"
    );
    assert!(
        (narrow.size.height - body.size.height - PADDING).abs() <= 1.0,
        "{narrow:?} {body:?}"
    );
    assert!(body.size.width <= 200.0);

    ui.click(Point::new(2.0, body.max().y - LINE / 2.0));
    let hit = clicked
        .borrow()
        .last()
        .copied()
        .flatten()
        .ok_or("no hit on the last line")?;
    assert!(hit.index > PARAGRAPH.len() / 2, "{hit:?}");
    Ok(())
}

#[rouge_core::test]
fn measured_canvas_relayouts_only_when_its_height_changes() -> TestResult {
    let content = signal("short".to_owned());
    let color = signal(Color::BLACK);
    let mut ui = TestUiBuilder::default().size(300.0, 600.0).build(move || {
        div().w(300.0).child(
            wrapped(content, color)
                .element(|canvas| canvas.test_id("wrapped"))
                .w_full(),
        )
    });
    ui.advance(0.0);
    let single = ui.rect_of("wrapped")?;

    let (layouts, _) = ui.passes();
    color.set(Color::RED);
    ui.advance(0.0);
    content.set("tiny".to_owned());
    ui.advance(0.0);
    assert_eq!(ui.passes().0, layouts, "same-height redraws need no layout");

    content.set(PARAGRAPH.to_owned());
    ui.advance(0.0);
    let grown = ui.rect_of("wrapped")?;
    assert!(ui.passes().0 > layouts);
    assert!(
        grown.size.height > single.size.height * 2.0,
        "{single:?} -> {grown:?}"
    );
    Ok(())
}

#[rouge_core::test]
fn wrapped_runs_mark_each_continuation_line_at_the_given_edge() -> TestResult {
    let mut ui = TestUiBuilder::default().size(300.0, 400.0).build(|| {
        canvas(|painter| {
            let width = painter.size().width;
            painter.run(
                TextRun::new(
                    PARAGRAPH,
                    Point::new(40.0, 0.0),
                    &TextStyle::default(),
                    Color::BLACK,
                )
                .wrap(width - 40.0)
                .continuation("+", 30.0, Color::RED)
                .name("body"),
            );
        })
        .w(240.0)
        .h(300.0)
    });
    ui.advance(0.0);
    let body = ui.rect_of("body")?;
    let lines = (body.size.height / LINE).round() as usize;
    let marks = ui.bounds_of_all("body:continuation");
    assert!(lines > 2, "{body:?}");
    assert_eq!(marks.len(), lines - 1);
    for (index, mark) in marks.iter().enumerate() {
        assert!((mark.max().x - 30.0).abs() < 0.5, "{mark:?}");
        assert!(
            (mark.origin.y - LINE * (index + 1) as f32).abs() < 1.0,
            "{mark:?}"
        );
    }
    Ok(())
}

#[rouge_core::test]
fn tracked_ranges_report_their_window_bounds() -> TestResult {
    let (word, whole) = (anchor(), anchor());
    let mut ui = TestUiBuilder::default().size(300.0, 100.0).build(move || {
        let drawing = canvas(move |painter| {
            let style = TextStyle::default();
            painter.run(
                TextRun::new("hello world", Point::new(10.0, 5.0), &style, Color::BLACK)
                    .track_range(6..11, word),
            );
            painter.run(
                TextRun::new("hello world", Point::new(10.0, 40.0), &style, Color::BLACK)
                    .track_range(0..11, whole),
            );
        });
        div().size_full().p(20.0).child(drawing.w(200.0).h(80.0))
    });
    ui.advance(0.0);
    let (word, whole) = (word.bounds(), whole.bounds());
    assert!(word.size.width > 0.0 && word.size.height > 0.0, "{word:?}");
    assert!(
        word.origin.x > whole.origin.x,
        "the second word starts right of the line start"
    );
    assert_near_f32(
        whole.origin.x,
        30.0,
        "window x includes padding and run origin",
    );
    assert_near_f32(
        whole.origin.y,
        60.0,
        "window y includes padding and run origin",
    );
    assert_near_f32(
        word.max().x,
        whole.max().x,
        "the last word ends where the line ends",
    );
    Ok(())
}

#[rouge_core::test]
fn a_text_anchor_releases_its_bounds_when_the_run_or_canvas_disappears() -> TestResult {
    let (word, track, mounted) = (anchor(), signal(true), signal(true));
    let mut ui = TestUiBuilder::default().build(move || {
        let drawing = move || {
            canvas(move |painter| {
                if track.get() {
                    painter.run(
                        TextRun::new("hello", Point::ZERO, &TextStyle::default(), Color::BLACK)
                            .track_range(0..5, word),
                    );
                }
            })
            .size(80.0)
        };
        div().p(16.0).child(show(move || mounted.get(), drawing))
    });
    let measured = word.fenced_memo(|rect| (rect, RectFence::OPEN));
    let seen = signal(Rect::ZERO);
    effect(move || seen.set(measured.get()));
    ui.advance(0.0);
    let placed = word.bounds();
    assert!(!placed.is_empty());
    for (toggle, value, expected) in [
        (track, false, Rect::ZERO),
        (track, true, placed),
        (mounted, false, Rect::ZERO),
    ] {
        toggle.set(value);
        ui.advance(0.0);
        assert_eq!(word.bounds(), expected);
        assert_eq!(seen.get_untracked(), placed);
    }
    Ok(())
}

#[rouge_core::test]
fn a_tracked_range_follows_a_moving_parent_only_while_observed() -> TestResult {
    let (word, watching, seen) = (anchor(), signal(false), signal(Rect::ZERO));
    let (mut ui, x) = TestUiBuilder::default()
        .size(300.0, 100.0)
        .build_with(move || {
            let x = motion(0.0);
            effect(move || {
                if watching.get() {
                    seen.set(word.bounds());
                }
            });
            let drawing = canvas(move |painter| {
                let style = TextStyle::default();
                painter.run(
                    TextRun::new("hello world", Point::new(10.0, 5.0), &style, Color::BLACK)
                        .track_range(6..11, word),
                );
            });
            let row = div().size_full().translate_x(x);
            (row.child(drawing.w(200.0).h(80.0)), x)
        });
    ui.advance(0.0);
    let resting = word.bounds().origin.x;
    drop(x.animate_to(100.0, LINEAR));
    ui.run(0.5);
    assert_eq!(
        ui.next_frame(),
        Wake::At(1.0),
        "an unobserved range wakes the UI only when the move ends"
    );
    assert_near_f32(
        word.bounds().origin.x,
        resting + 50.0,
        "but reads its live bounds on demand",
    );

    watching.set(true);
    ui.advance(0.0);
    assert_eq!(ui.next_frame(), Wake::Now, "an observed range follows");
    ui.run(0.25);
    assert_near_f32(
        seen.get_untracked().origin.x,
        resting + 75.0,
        "and is published as it moves",
    );
    Ok(())
}

fn assert_near_f32(actual: f32, expected: f32, message: &str) {
    assert!(
        (actual - expected).abs() < 0.5,
        "{message}: {actual} vs {expected}"
    );
}

const PARAGRAPH: &str = "Measured canvases wrap their text runs to the width they are given \
    and report the wrapped height to layout, so rows can grow to fit long lines.";
const LINE: f32 = 14.0 * 1.4;
const PADDING: f32 = 4.0;

fn wrapped(content: Signal<String>, color: Signal<Color>) -> Canvas {
    let run = move |width: f32| {
        TextRun::new(
            content.get(),
            Point::new(0.0, PADDING / 2.0),
            &TextStyle::default(),
            color.get(),
        )
        .wrap(width)
        .tag(1)
        .name("body")
    };
    canvas(move |painter| painter.run(run(painter.size().width)))
        .measure(move |measure, width| measure.text(&run(width)).max().y + PADDING / 2.0)
}
