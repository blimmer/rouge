use rouge_core::testing::TestUi;
use rouge_core::{
    InputKind, Presentation, Styled, View, WidthClass, div, dynamic, presentation, text,
};
use rouge_reactive::{Runtime, signal};

#[test]
fn a_subtree_given_its_own_presentation_reads_it_and_follows_its_changes() {
    let _entered = Runtime::new().enter();
    let framed = signal(Presentation {
        input: InputKind::Touch,
        width: WidthClass::Compact,
    });
    let mut ui = TestUi::new(move || {
        div()
            .flex()
            .col()
            .child(described("window"))
            .child(dynamic(move || {
                Presentation::provide(framed.read_only());
                described("frame")
            }))
    });
    assert_eq!(texts(&mut ui), ["Pointer Compact", "Touch Compact"]);
    framed.set(Presentation::default());
    assert_eq!(texts(&mut ui), ["Pointer Compact", "Pointer Regular"]);
}

fn described(id: &'static str) -> impl View {
    let presentation = presentation();
    text(move || {
        let now = presentation.get();
        format!("{:?} {:?}", now.input, now.width)
    })
    .test_id(id)
}

fn texts(ui: &mut TestUi) -> [String; 2] {
    ui.advance(0.0);
    ["window", "frame"].map(|id| ui.text_of(id).unwrap_or_default())
}
