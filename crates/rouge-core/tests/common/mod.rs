#![allow(dead_code)]

use rouge_core::access::Role;
use rouge_core::testing::{TestUi, TestUiBuilder, Work, WorkError};
use rouge_core::{
    FrameStats, ImeEvent, Keyframes, Placed, Placement, Point, Rect, Size, Styled, div, editable,
    show, text,
};
use rouge_reactive::{Signal, signal};

pub(crate) fn empty_field() -> TestUi {
    let value = signal(String::new());
    TestUi::new(move || {
        let field = editable(value).w_full().h(20.0).test_id("field");
        div().size_full().child(field)
    })
}

pub(crate) fn lifting(mut ui: TestUi) -> TestUi {
    ui.record();
    ui.lift_input(true);
    ui
}

pub(crate) fn settle(ui: &mut TestUi, flush: bool) -> bool {
    ui.journaled(|journal, ui| journal.settle(ui, flush)) == Some(true)
}

pub(crate) fn counter() -> TestUi {
    TestUi::new(|| {
        let count = signal(0);
        let add = div()
            .role(Role::Button)
            .h(30.0)
            .test_id("add")
            .on_click(move |_| count.update(|count| *count += 1))
            .child(text("+ 1").h(20.0));
        let lots = || text("That is a lot.").h(20.0).test_id("lots");
        div()
            .size_full()
            .flex()
            .col()
            .test_id("page")
            .child(
                text(move || format!("Count: {}", count.get()))
                    .h(20.0)
                    .test_id("count"),
            )
            .child(add)
            .child(show(move || count.get() >= 2, lots))
    })
}

pub(crate) fn row_widths(ui: &mut TestUi) -> Vec<f32> {
    let mut widths = Vec::new();
    let mut x = 0.5;
    while let Some(b) = ui
        .bounds_at(Point::new(x, 5.0))
        .filter(|b| b.size.height == 10.0)
    {
        widths.push(b.size.width);
        x = b.origin.x + b.size.width + 0.5;
    }
    widths
}

pub(crate) fn only_composited(frame: FrameStats) -> Result<(), WorkError> {
    let work = Work {
        frame,
        ..Work::default()
    };
    work.at_most(&[("layouts", 0), ("paints", 0), ("layer_paints", 0)])
}

pub(crate) fn preedit(text: &str, cursor: Option<(usize, usize)>) -> ImeEvent {
    ImeEvent::Preedit {
        text: text.to_owned(),
        cursor,
    }
}

pub(crate) fn focused(text: &str) -> (Signal<String>, TestUi) {
    focused_in(TestUiBuilder::default(), text)
}

pub(crate) fn focused_in(builder: TestUiBuilder, text: &str) -> (Signal<String>, TestUi) {
    let value = signal(text.to_owned());
    let mut ui = field_in(builder, value);
    ui.click(Point::new(20.0, 15.0));
    (value, ui)
}

pub(crate) fn field(value: Signal<String>) -> TestUi {
    field_in(TestUiBuilder::default(), value)
}

pub(crate) fn field_in(builder: TestUiBuilder, value: Signal<String>) -> TestUi {
    builder.build(move || div().size_full().p(10.0).child(editable(value).w_full()))
}

pub(crate) fn spin() -> Keyframes {
    Keyframes::new()
        .at(0.0, |pose| pose.rotate(0.0))
        .at(1.0, |pose| pose.rotate(360.0))
}

pub(crate) fn below(target: Rect) -> Placed {
    Placement::Below.solve(
        target,
        Size::new(80.0, 60.0),
        Size::new(200.0, 300.0),
        4.0,
        &[],
    )
}
