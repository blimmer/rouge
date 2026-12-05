use crate::common::counter;
use rouge_core::inspect::{Expectation, Gesture, Missing, OutlineQuery, Step, StepError, Target};
use rouge_core::testing::{TestError, TestResult, TestUi, TestUiBuilder};
use rouge_core::{
    Color, Point, Size, Styled, View, div, dynamic, input, keyboard_inset, safe_area, text,
};
use rouge_reactive::signal;
use std::assert_matches;

#[test]
fn every_step_parses_from_one_line_and_prints_as_that_line() -> Result<(), StepError> {
    let lines = [
        "click add",
        "click row#2",
        "click \"Sign in\"",
        "click @10,20.5",
        "click row@4,6",
        "click row#2@-3,6.5",
        "double-click add",
        "right-click add",
        "hover add",
        "tap add",
        "type \"a \\\"b\\\"\"",
        "press Cmd+A Enter",
        "scroll list 0 -40",
        "drag thumb 80 10",
        "size 390 844",
        "input touch",
        "input pointer",
        "safe-area 47 0 34 0",
        "keyboard 336",
        "back",
        "advance 0.3",
        "run 1",
        "idle",
        "outline",
        "outline page --depth 2 --interactive --visible",
        "diff",
        "text count",
        "rect count",
        "inspect add",
        "inspect \"Sign in\"",
        "work",
        "shot after add",
        "film fade 4 0.3",
        "expect text count \"Count: 1\"",
        "expect exists add",
        "expect missing lots",
        "expect fit",
        "explain click add",
    ];
    for line in lines {
        assert_eq!(line.parse::<Step>()?.to_string(), line);
    }
    let click = |target: Target| Step::Pointer(Gesture::Click, target);
    assert_eq!(
        "click row#2".parse::<Step>()?,
        click(Target::Id("row".to_owned(), 2))
    );
    assert_eq!(
        "click \"a b\"".parse::<Step>()?,
        click(Target::Text("a b".to_owned()))
    );
    assert_eq!(
        "click @1,2.5".parse::<Step>()?,
        click(Target::Point(Point::new(1.0, 2.5)))
    );
    assert_eq!(
        "click row#2@4,6".parse::<Step>()?,
        click(Target::Within("row".to_owned(), 2, Point::new(4.0, 6.0)))
    );
    assert_eq!(
        "type \"a \\\"b\\\"\"".parse::<Step>()?,
        Step::Type("a \"b\"".to_owned())
    );
    assert_eq!(
        "explain expect missing lots".parse::<Step>()?,
        Step::Explain(Box::new(Step::Expect(Expectation::Missing(
            "lots".to_owned()
        ))))
    );
    assert_eq!(
        "outline page --visible --depth 2".parse::<Step>()?,
        Step::Outline(OutlineQuery {
            within: Some("page".to_owned()),
            depth: Some(2),
            visible: true,
            interactive: false,
        })
    );
    Ok(())
}

#[test]
fn a_step_that_does_not_parse_says_what_it_needs() {
    let error = |line: &str| line.parse::<Step>().map_err(|error| error.to_string());
    let unknown = error("clik add").unwrap_err();
    assert!(unknown.starts_with("unknown step \"clik\"; steps are: click, double-click"));
    assert_eq!(
        error("scroll list 0"),
        Err("`scroll list 0` needs a horizontal and a vertical distance".to_owned())
    );
    assert_eq!(
        error("advance soon"),
        Err("`soon` is not a number".to_owned())
    );
    assert_matches!("type \"open".parse::<Step>(), Err(StepError::Quote(_)));
    assert_matches!("".parse::<Step>(), Err(StepError::Incomplete { .. }));
}

#[rouge_core::test]
fn a_test_id_or_text_that_is_not_there_suggests_the_closest_on_screen() {
    let known = ["add", "added", "count", "page"].map(str::to_owned);
    assert_eq!(
        Missing::new("ad", &known).to_string(),
        "\"ad\"; closest of 4: \"add\", \"added\""
    );
    assert_eq!(
        Missing::new("zzzzzz", &known).to_string(),
        "\"zzzzzz\"; none of the 4 on screen is close"
    );
    assert_eq!(
        Missing::new("add", &[]).to_string(),
        "\"add\"; there are none on screen"
    );
    let mut ui = counter();
    let error = ui.click_on("cuont").map_err(|error| error.to_string());
    assert_eq!(
        error,
        Err("no element with test id \"cuont\"; closest of 3: \"count\"".to_owned())
    );
    let error = ui.click_text("Count 0").map_err(|error| error.to_string());
    assert_eq!(
        error,
        Err("no text containing \"Count 0\"; closest of 2: \"Count: 0\"".to_owned())
    );
}

#[rouge_core::test]
fn a_click_that_would_land_on_another_element_names_it() {
    let mut ui = TestUiBuilder::default().size(100.0, 100.0).build(|| {
        let under = div().size(40.0).test_id("under").on_click(|_| {});
        let cover = div()
            .absolute()
            .left(0.0)
            .top(0.0)
            .size(60.0)
            .bg(Color::RED)
            .test_id("cover");
        let outside = div()
            .absolute()
            .left(200.0)
            .top(0.0)
            .size(10.0)
            .test_id("outside");
        div()
            .size_full()
            .overflow_hidden()
            .child(under)
            .child(cover)
            .child(outside)
    });
    let blocked = ui.click_on("under").map_err(|error| error.to_string());
    assert_eq!(
        blocked,
        Err(
            "\"under\" would not receive the pointer at (20, 20); it would go to div#cover"
                .to_owned()
        )
    );
    assert_matches!(ui.tap_on("outside"), Err(TestError::Blocked { .. }));
    assert_matches!(ui.hover_on("under"), Ok(()));
}

#[rouge_core::test]
fn a_ui_that_never_settles_says_what_keeps_it_busy() {
    let mut ui = TestUi::new(|| {
        let size = signal(Size::ZERO);
        div()
            .w(move || size.get().width + 1.0)
            .h(10.0)
            .track_size(size)
    });
    let error = ui.wait_for_idle().map_err(|error| error.to_string());
    let error = error.unwrap_err();
    assert!(
        error.starts_with("the ui was still busy after 2000 frames: ") && error.contains("pending"),
        "{error}"
    );
}

#[rouge_core::test]
fn played_steps_drive_the_ui_and_answer_in_plain_text() -> TestResult {
    let mut ui = counter();
    assert_eq!(ui.play("text count")?, "Count: 0");
    assert_eq!(ui.play("rect add")?, "0,20 200x30");
    assert_eq!(ui.play("outline add")?, "button#add \"+ 1\" 0,20 200x30");
    assert_eq!(
        ui.play("outline --interactive")?,
        "button#add \"+ 1\" 0,20 200x30"
    );
    assert_eq!(ui.play("click add")?, "");
    assert_eq!(
        ui.play("diff")?,
        "~ text#count \"Count: 1\": label \"Count: 0\" -> \"Count: 1\""
    );
    assert_eq!(ui.play("diff")?, "no change");
    assert_eq!(ui.play("click \"+ 1\"")?, "");
    assert_eq!(ui.play("expect text count \"Count: 2\"")?, "");
    assert_eq!(ui.play("expect exists lots")?, "");
    assert_eq!(ui.play("press F9")?, "unhandled: nothing was bound to it");
    assert_ne!(ui.play("work")?, "none");
    assert_eq!(ui.play("work")?, "none");
    let why = ui.play("explain click add")?;
    assert!(
        why.contains("text#count \"Count: 3\": content -> layout"),
        "{why}"
    );
    assert!(why.contains("work: layouts 1, paints 1"), "{why}");
    Ok(())
}

#[rouge_core::test]
fn a_failed_expectation_says_what_was_there_instead() {
    let mut ui = counter();
    let error = |ui: &mut TestUi, line: &str| ui.play(line).map_err(|error| error.to_string());
    assert_eq!(
        error(&mut ui, "expect text count \"Count: 9\""),
        Err("expected count to read \"Count: 9\", but it reads \"Count: 0\"".to_owned())
    );
    assert_eq!(
        error(&mut ui, "expect missing add"),
        Err("expected no \"add\", but it is at 0,20 200x30".to_owned())
    );
    assert_matches!(ui.play("expect exists lots"), Err(TestError::NoTestId(_)));
    assert_matches!(ui.play("jump"), Err(TestError::Step(StepError::Unknown(_))));
}

#[rouge_core::test]
fn steps_switch_the_input_and_set_the_insets_a_phone_would_report() -> TestResult {
    let mut ui = TestUi::new(device);
    assert_eq!(ui.play("text device")?, "Pointer 0 0 0");
    ui.play("input touch")?;
    ui.play("safe-area 47 0 34 0")?;
    ui.play("keyboard 336")?;
    assert_eq!(ui.play("text device")?, "Touch 47 34 336");
    Ok(())
}

#[rouge_core::test]
fn expect_fit_names_what_the_window_cuts_off() -> TestResult {
    let mut ui = TestUiBuilder::default().size(300.0, 100.0).build(|| {
        div()
            .flex()
            .child(div().flex_none().w(260.0).h(20.0))
            .child(
                text("Reply in thread")
                    .test_id("reply")
                    .flex_none()
                    .w(120.0),
            )
    });
    let error = ui.play("expect fit").map_err(|error| error.to_string());
    assert_eq!(
        error,
        Err(
            "expected everything to fit, but cut off: text#reply \"Reply in thread\" at 260,0 120x20"
                .to_owned()
        )
    );
    ui.play("size 400 100")?;
    assert_eq!(ui.play("expect fit")?, "");
    Ok(())
}

fn device() -> impl View {
    dynamic(|| {
        let (input, safe, keyboard) = (input(), safe_area(), keyboard_inset());
        text(move || {
            let safe = safe.get();
            format!(
                "{:?} {} {} {}",
                input.get(),
                safe.top,
                safe.bottom,
                keyboard.get()
            )
        })
        .test_id("device")
    })
}
