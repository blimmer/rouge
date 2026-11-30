use rouge_core::editor::{BlockId, Document, EditError, ReplicaId};
use rouge_core::testing::{Member, RED, Room, TestResult, TestUi, TestUiBuilder};
use rouge_core::{Color, Styled, View, div, editable};
use rouge_reactive::Runtime;
use std::error::Error;
use std::time::Duration;

#[test]
fn typing_in_one_members_field_reaches_the_other_and_shows_its_caret() -> TestResult {
    let _rt = Runtime::new().enter();
    let room = room("hello")?;
    let mut ui = panes(room)?;

    ui.click_on("ada")?;
    ui.press("end");
    ui.type_text(" world");
    room.settle();
    ui.advance(0.0);

    assert_eq!(ui.text_of("grace").as_deref(), Some("hello world"));
    let grace = ui.rect_of("grace")?;
    assert!(ui.render()?.any(grace, |pixel| pixel == RED));
    Ok(())
}

#[test]
fn latency_holds_edits_until_enough_time_has_passed() -> TestResult {
    let _rt = Runtime::new().enter();
    let room = Room::builder(Document::source(ReplicaId::new(1), "hi"))
        .member("Ada", 0xff_00_00)
        .member("Grace", 0x00_00_ff)
        .latency(0, Duration::from_millis(200))
        .build()?;
    let mut ui = panes(room)?;

    ui.click_on("ada")?;
    ui.press("end");
    ui.type_text("!");
    room.advance(Duration::from_millis(199));
    ui.advance(0.0);
    assert_eq!(ui.text_of("grace").as_deref(), Some("hi"));

    room.advance(Duration::from_millis(1));
    ui.advance(0.0);
    assert_eq!(ui.text_of("grace").as_deref(), Some("hi!"));
    Ok(())
}

#[test]
fn an_offline_member_keeps_editing_and_both_converge_when_it_reconnects() -> TestResult {
    let _rt = Runtime::new().enter();
    let room = room("ab")?;
    let ada = member(room, 0)?;
    let mut ui = panes(room)?;

    room.set_online(&ada, false);
    assert!(!room.network(|network| network.is_online(ada.replica())));
    ui.click_on("ada")?;
    ui.press("end");
    ui.type_text("A");
    ui.click_on("grace")?;
    ui.press("home");
    ui.type_text("G");
    room.settle();
    ui.advance(0.0);
    assert_eq!(ui.text_of("ada").as_deref(), Some("abA"));
    assert_eq!(ui.text_of("grace").as_deref(), Some("Gab"));

    room.set_online(&ada, true);
    room.settle();
    ui.advance(0.0);
    assert_eq!(ui.text_of("ada").as_deref(), Some("GabA"));
    assert_eq!(ui.text_of("grace").as_deref(), Some("GabA"));
    Ok(())
}

fn room(text: &str) -> Result<Room, EditError> {
    Room::builder(Document::source(ReplicaId::new(1), text))
        .member("Ada", 0xff_00_00)
        .member("Grace", 0x00_00_ff)
        .build()
}

fn member(room: Room, index: usize) -> Result<Member, &'static str> {
    room.member(index).ok_or("no such member")
}

fn panes(room: Room) -> Result<TestUi, Box<dyn Error>> {
    let ada = member(room, 0)?;
    let grace = member(room, 1)?;
    Ok(TestUiBuilder::default()
        .size(240.0, 120.0)
        .clear(Color::WHITE)
        .build(move || {
            div()
                .size_full()
                .p(10.0)
                .child(pane(&ada, "ada"))
                .child(pane(&grace, "grace"))
        }))
}

fn pane(member: &Member, id: &str) -> impl View {
    editable((member.editor(), BlockId::FIRST, member.view()))
        .w(200.0)
        .text_size(20.0)
        .color(Color::BLACK)
        .test_id(id)
}
