use rouge_core::testing::{TestResult, TestUi};
use rouge_core::view;
use rouge_core::{
    Point, PointerButton, ScrollHandle, Scrollable, Styled, Wake, div, scroll, scroll_handle, text,
};
use rouge_reactive::{KeyedList, Signal, keyed_list, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::{Reorder, sortable, sortable_by};

#[rouge_core::test]
fn dragging_a_row_past_its_neighbours_reorders_the_list_on_release() -> TestResult {
    let (mut ui, queue) = queue();
    let order = move || queue.keys().get();
    let (first, third) = (ui.center_of("one")?, ui.rect_of("three")?);
    let layers = ui.stats().layers;
    queue.extend(["four", "five"]);
    ui.wait_for_idle()?;
    assert_eq!(ui.stats().layers, layers, "a resting row takes no layer");
    queue.remove(&"four");
    queue.remove(&"five");
    ui.wait_for_idle()?;
    ui.pointer_moved(first);
    ui.pointer_down(PointerButton::Primary);
    ui.pointer_moved(first + Point::new(0.0, 30.0));
    ui.pointer_moved(first + Point::new(0.0, 62.0));
    ui.run(0.5);
    assert_eq!(
        order(),
        ["one", "two", "three"],
        "nothing is written mid-drag"
    );
    assert_eq!(
        ui.rect_of("one")?.center().y,
        first.y + 62.0,
        "the dragged row follows the pointer"
    );
    assert!(
        (ui.rect_of("three")?.origin.y - (third.origin.y - 30.0)).abs() < 0.5,
        "the rows it passed make room"
    );
    assert_eq!(
        ui.stats().layers,
        layers + 4,
        "the dragged row, the two it displaced and the drop line"
    );
    ui.pointer_up(PointerButton::Primary);
    assert_eq!(order(), ["two", "three", "one"]);
    ui.advance(0.0);
    assert!(ui.is_animating(), "the row settles into its slot");
    ui.run(1.5);
    assert!((ui.rect_of("one")?.origin.y - third.origin.y).abs() < 0.5);
    assert!((ui.rect_of("two")?.center().y - first.y).abs() < 0.5);
    assert_eq!(ui.compositor_frames(1.0)?, 0, "nothing animates at rest");
    assert_eq!(ui.stats().layers, layers, "every row is flat again");
    Ok(())
}

#[rouge_core::test]
fn a_focused_row_moves_with_alt_and_the_arrow_keys() -> TestResult {
    let (mut ui, queue) = queue();
    let order = move || queue.keys().get();
    ui.press("tab");
    ui.press("down");
    assert_eq!(order(), ["one", "two", "three"], "plain arrows do nothing");
    ui.press("alt-down");
    assert_eq!(order(), ["two", "one", "three"]);
    ui.press("alt-down");
    ui.press("alt-down");
    assert_eq!(order(), ["two", "three", "one"], "it stops at the end");
    ui.press("alt-up");
    assert_eq!(order(), ["two", "one", "three"]);
    ui.run(1.0);
    assert_eq!(ui.compositor_frames(1.0)?, 0);
    Ok(())
}

#[rouge_core::test]
fn a_drop_uses_measured_siblings_and_only_emits_an_intent() -> TestResult {
    let (mut ui, model) = controlled();
    let tall = ui.rect_of("grip-b")?;
    ui.drag_on("grip-a", tall.origin + Point::new(8.0, 40.0))?;
    assert!(
        model.moves.get().is_empty(),
        "still above the tall row's midpoint"
    );
    ui.drag_on("grip-a", tall.center() + Point::new(0.0, 1.0))?;
    assert_eq!(
        model.moves.get(),
        [Reorder {
            item: 'a',
            before: Some('c')
        }]
    );
    assert_eq!(model.keys.get(), ['a', 'b', 'c']);
    model.keys.update(|keys| {
        model.moves.get()[0].apply(keys);
    });
    ui.wait_for_idle()?;
    assert!(ui.center_of("grip-a")?.y > ui.center_of("grip-b")?.y);
    Ok(())
}

#[rouge_core::test]
fn leaving_the_group_cancelling_or_losing_a_target_never_commits() -> TestResult {
    let (mut ui, model) = controlled();
    let below = ui.rect_of("grip-c")?.max() + Point::new(-5.0, 10.0);
    ui.drag_on("grip-a", below)?;
    for removed in [None, Some('c'), Some('a')] {
        model.keys.set(vec!['a', 'b', 'c']);
        ui.wait_for_idle()?;
        let to = ui.center_of("grip-b")? + Point::new(0.0, 5.0);
        begin_drag(&mut ui, "grip-a", to)?;
        if let Some(removed) = removed {
            model.keys.update(|keys| keys.retain(|&k| k != removed));
        } else {
            ui.press("escape");
        }
        ui.advance(0.0);
        ui.pointer_up(PointerButton::Primary);
        assert!(model.moves.get().is_empty(), "removed: {removed:?}");
    }
    Ok(())
}

#[rouge_core::test]
fn holding_at_a_viewport_edge_retargets_under_a_stationary_pointer() -> TestResult {
    let (mut ui, model) = controlled();
    model.keys.set(('a'..='z').collect());
    ui.wait_for_idle()?;
    let edge = Point::new(
        ui.center_of("grip-a")?.x,
        model.scroll.extent().viewport.height - 2.0,
    );
    begin_drag(&mut ui, "grip-a", edge)?;
    ui.advance(0.0);
    assert_ne!(ui.next_frame(), Wake::Idle);
    ui.run(1.5);
    let extent = model.scroll.extent();
    let offset = model.scroll.offset();
    assert!(offset.y > 0.0);
    assert_eq!(offset, extent.max_offset());
    assert_eq!(
        ui.next_frame(),
        Wake::Idle,
        "the scroller reached its limit"
    );
    assert_eq!(ui.center_of("grip-a")?.y, edge.y);
    assert_eq!(model.moves.get(), []);
    ui.pointer_up(PointerButton::Primary);
    assert_eq!(
        model.moves.get(),
        [Reorder {
            item: 'a',
            before: None
        }]
    );
    ui.wait_for_idle()?;
    assert_eq!(ui.next_frame(), Wake::Idle);
    Ok(())
}

#[test]
fn reorder_validates_keys_before_mutating() {
    for (item, before, expected) in [
        (b'b', Some(b'b'), b"abc"),
        (b'a', Some(b'b'), b"abc"),
        (b'c', None, b"abc"),
        (b'a', Some(b'd'), b"abc"),
        (b'd', None, b"abc"),
        (b'a', None, b"bca"),
        (b'c', Some(b'a'), b"cab"),
    ] {
        let mut keys = *b"abc";
        assert_eq!(
            Reorder { item, before }.apply(&mut keys),
            expected != b"abc"
        );
        assert_eq!(&keys, expected);
    }
}

#[derive(Clone, Copy)]
struct Model {
    keys: Signal<Vec<char>>,
    moves: Signal<Vec<Reorder<char>>>,
    scroll: ScrollHandle,
}

fn begin_drag(ui: &mut TestUi, grip: &str, to: Point) -> TestResult {
    let from = ui.center_of(grip)?;
    ui.pointer_moved(from);
    ui.pointer_down(PointerButton::Primary);
    ui.pointer_moved(to);
    Ok(())
}

fn controlled() -> (TestUi, Model) {
    component_test().size(240.0, 240.0).build_with(|| {
        let model = Model {
            keys: signal(vec!['a', 'b', 'c']),
            moves: signal(Vec::new()),
            scroll: scroll_handle(),
        };
        let rows = sortable_by(
            model.keys,
            Clone::clone,
            move |change| model.moves.update(|moves| moves.push(change)),
            |item, handle| {
                let key = item.get_untracked();
                handle.bind(div().test_id(format!("grip-{key}")).h(if key == 'b' {
                    100.0
                } else {
                    20.0
                }))
            },
        )
        .gap(4.0);
        (
            scroll().size_full().scroll_handle(model.scroll).child(rows),
            model,
        )
    })
}

fn queue() -> (TestUi, KeyedList<&'static str, &'static str>) {
    let queue = keyed_list(|name: &&'static str| *name);
    queue.extend(["one", "two", "three"]);
    let ui = component_test().size(240.0, 200.0).build(move || {
        let rows = view! {
            <sortable list=queue
                 row={|name, _| {
                     view! {
                         <div test_id={*name} h=28.0 w=200.0>
                             <text>{*name}</text>
                         </div>
                     }
                 }}/>
        };
        view! { <div p=10.0>{rows}</div> }
    });
    (ui, queue)
}
