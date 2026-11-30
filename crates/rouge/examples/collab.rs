use rouge::AppError;
use rouge::core::editor::{
    BlockId, Document, EditError, KindId, KindSpec, Mark, MarkId, MarkSpec, Node, ReplicaId,
    Schema, SchemaError, TextModel,
};
use rouge::core::testing::{Member, Room};
use rouge::prelude::*;
use rouge::widgets::ButtonVariant;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

const TICK: Duration = Duration::from_millis(16);
const LATENCIES: [u64; 3] = [0, 150, 600];
const BASE: u32 = 0x1e1e2e;
const SURFACE: u32 = 0x313244;
const TEXT: u32 = 0xcdd6f4;
const MUTED: u32 = 0xa6adc8;

#[derive(Debug, Error)]
enum CollabError {
    #[error(transparent)]
    App(#[from] AppError),
    #[error(transparent)]
    Schema(#[from] SchemaError),
    #[error(transparent)]
    Edit(#[from] EditError),
}

#[derive(Clone, Copy)]
struct Kinds {
    heading: KindId,
    bold: MarkId,
    italic: MarkId,
    strike: MarkId,
}

fn main() -> Result<(), CollabError> {
    let (schema, kinds, paragraph) = schema()?;
    let document = Document::new(
        ReplicaId::new(100),
        schema,
        [
            Node::new(kinds.heading).text("Launch plan"),
            Node::new(paragraph).text("Each pane is a separate person with their own replica of this document."),
            Node::new(paragraph).text("Type in any pane and watch the edit travel to the others over a simulated network."),
            Node::new(paragraph).text("Take someone offline, type in two panes at once, then reconnect them."),
            Node::new(paragraph).text("Select some text and press the B, I or S buttons, or use cmd-B and cmd-I."),
        ],
    )?;
    let options = WindowOptions::default()
        .title("Rouge • Multiplayer")
        .size(1320.0, 760.0);
    App::new()
        .window(options, move || {
            let room = Room::builder(document.clone())
                .member("Ada", 0xf3_8b_a8)
                .member("Grace", 0xa6_e3_a1)
                .member("Linus", 0x89_b4_fa)
                .latency(2, Duration::from_millis(LATENCIES[1]))
                .build();
            match room {
                Ok(room) => collab(room, kinds).into_any(),
                Err(error) => text(format!("could not open the room: {error}")).into_any(),
            }
        })
        .run()?;
    Ok(())
}

fn schema() -> Result<(Arc<Schema>, Kinds, KindId), SchemaError> {
    let mut schema = Schema::builder();
    let bold = schema.mark(MarkSpec::new("bold"));
    let italic = schema.mark(MarkSpec::new("italic"));
    let strike = schema.mark(MarkSpec::new("strike"));
    let paragraph = schema.kind(KindSpec::new("paragraph", TextModel::Text));
    let heading = schema.kind(KindSpec::new("heading", TextModel::Text).split_into("paragraph"));
    let kinds = Kinds {
        heading,
        bold,
        italic,
        strike,
    };
    Ok((schema.build()?, kinds, paragraph))
}

fn collab(room: Room, kinds: Kinds) -> impl View {
    Theme::provide(UiPalette::dark());
    let ticks = interval(TICK);
    effect(move || {
        ticks.get();
        room.advance(TICK);
    });
    let mut panes = div().flex().flex_1().min_h(0.0).gap(16.0);
    for member in room.members() {
        panes = panes.child(pane(room, member, kinds));
    }
    div()
        .size_full()
        .flex()
        .col()
        .gap(16.0)
        .p(20.0)
        .bg(BASE)
        .child(
            div()
                .flex()
                .col()
                .gap(4.0)
                .child(text("Three people, one document").text_size(22.0).bold().color(TEXT))
                .child(
                    text("Every pane owns an Editor replica. Ops and cursors travel through an in-memory network with per-person latency.")
                        .text_size(13.0)
                        .color(MUTED),
                ),
        )
        .child(panes)
}

fn pane(room: Room, member: Member, kinds: Kinds) -> impl View {
    let editor = member.editor();
    let rows = member.clone();
    let shortcuts = member.clone();
    let document = editable_document((editor, member.view()))
        .flex()
        .col()
        .gap(10.0)
        .flex_1()
        .min_h(0.0)
        .caret_color(member.color())
        .selection_color(member.color().with_alpha(0.35))
        .on_key_down(move |event| {
            let mark = match &event.key {
                Key::Character(key) if event.modifiers.command() && key == "b" => kinds.bold,
                Key::Character(key) if event.modifiers.command() && key == "i" => kinds.italic,
                _ => return,
            };
            toggle_mark(&shortcuts, mark);
            event.stop_propagation();
        })
        .blocks(move |id| block(rows.clone(), id, kinds));
    div()
        .flex()
        .col()
        .flex_1()
        .min_w(0.0)
        .gap(12.0)
        .p(16.0)
        .rounded(Corners::all(14.0))
        .bg(SURFACE)
        .border(2.0)
        .border_color(member.color().with_alpha(0.6))
        .child(header(room, &member))
        .child(network_controls(room, &member))
        .child(toolbar(&member, kinds))
        .child(document)
}

fn header(room: Room, member: &Member) -> impl View {
    let replica = member.replica();
    let status = move || {
        room.network(|network| {
            let state = if network.is_online(replica) {
                "online"
            } else {
                "offline"
            };
            format!("{state} · {} in flight", network.in_flight(replica))
        })
    };
    div()
        .flex()
        .items_center()
        .gap(8.0)
        .child(
            div()
                .size(12.0)
                .rounded(Corners::all(6.0))
                .bg(member.color()),
        )
        .child(
            text(member.name().to_owned())
                .text_size(16.0)
                .bold()
                .color(TEXT),
        )
        .child(div().flex_1())
        .child(text(status).text_size(12.0).color(MUTED))
}

fn network_controls(room: Room, member: &Member) -> impl View {
    let replica = member.replica();
    let online = move || room.network(|network| network.is_online(replica));
    let toggle = {
        let member = member.clone();
        button(move || {
            if online() {
                "Go offline".to_owned()
            } else {
                "Reconnect".to_owned()
            }
        })
        .variant(ButtonVariant::Secondary)
        .on_click(move || room.set_online(&member, !room.network(|n| n.is_online(replica))))
    };
    let mut row = div()
        .flex()
        .items_center()
        .gap(6.0)
        .child(toggle)
        .child(div().flex_1())
        .child(text("latency").text_size(12.0).color(MUTED));
    for millis in LATENCIES {
        let member = member.clone();
        let latency = Duration::from_millis(millis);
        let chosen = memo(move || room.network(|network| network.latency(replica)) == latency);
        row = row.child(dynamic(move || {
            let member = member.clone();
            button(format!("{millis} ms"))
                .variant(if chosen.get() {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .on_click(move || room.set_latency(&member, latency))
        }));
    }
    row
}

fn toolbar(member: &Member, kinds: Kinds) -> impl View {
    let mark_button = |label: &str, mark: MarkId| {
        let member = member.clone();
        button(label.to_owned())
            .variant(ButtonVariant::Secondary)
            .focus_policy(FocusPolicy::None)
            .on_click(move || toggle_mark(&member, mark))
    };
    div()
        .flex()
        .gap(6.0)
        .child(mark_button("B", kinds.bold))
        .child(mark_button("I", kinds.italic))
        .child(mark_button("S", kinds.strike))
}

fn block(member: Member, id: BlockId, kinds: Kinds) -> impl View {
    let editor = member.editor();
    let heading = editor.with_untracked(|model| {
        model
            .document()
            .block(id)
            .is_ok_and(|block| block.kind() == kinds.heading)
    });
    editable(id)
        .w_full()
        .text_size(if heading { 22.0 } else { 15.0 })
        .font_weight(if heading { 700.0 } else { 400.0 })
        .color(TEXT)
        .line_height(1.5)
}

fn toggle_mark(member: &Member, mark: MarkId) {
    let view = member.view();
    member.editor().update(|model| {
        let Ok(selection) = model.selection(view) else {
            return;
        };
        let range = selection.primary();
        let span = range.start()..range.end();
        if span.is_empty() {
            return;
        }
        let marks = model.document().marks(span.clone());
        let covered = marks
            .iter()
            .any(|ranged| ranged.value.kind == mark && ranged.range == (0..span.len()));
        let _ = model.edit(view, |tx| {
            if covered {
                tx.remove_mark(span, mark)
            } else {
                tx.add_mark(span, Mark::new(mark))
            }
        });
    });
}
