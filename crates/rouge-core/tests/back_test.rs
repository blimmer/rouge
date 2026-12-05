use rouge_core::testing::{TestResult, TestUi};
use rouge_core::{div, on_back, show};
use rouge_reactive::{Signal, signal};

#[rouge_core::test]
fn back_goes_to_the_innermost_handler_that_takes_it_and_escape_falls_through_to_it() -> TestResult {
    let (sheet, page, mounted) = (signal(true), signal(true), signal(true));
    let closes = |open: Signal<bool>| {
        move || {
            let was = open.get_untracked();
            open.set(false);
            was
        }
    };
    let mut ui = TestUi::new(move || {
        on_back(closes(page));
        div().child(show(
            move || mounted.get(),
            move || {
                on_back(closes(sheet));
                div()
            },
        ))
    });
    assert_eq!(ui.play("back")?, "");
    assert!(
        !sheet.get_untracked() && page.get_untracked(),
        "the last one first"
    );
    assert!(
        ui.press("Escape"),
        "an escape nothing else handles goes back"
    );
    assert!(!page.get_untracked());
    assert_eq!(ui.play("back")?, "unhandled: nothing to go back from");
    sheet.set(true);
    page.set(true);
    mounted.set(false);
    ui.advance(0.0);
    ui.play("back")?;
    assert!(
        sheet.get_untracked() && !page.get_untracked(),
        "a handler leaves with the view that added it"
    );
    Ok(())
}
