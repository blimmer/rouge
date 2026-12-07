#![cfg(feature = "markdown")]

use rouge_core::testing::{TestResult, TestUi, assert_near, counter};
use rouge_core::view;
use rouge_core::{Color, InputKind, Point, Styled, UiPalette, Wake, div, text};
use rouge_markdown::MarkdownStream;
use rouge_reactive::{Signal, keyed_list, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::{Earlier, Message, transcript};

#[rouge_core::test]
fn a_transcript_draws_bubbles_and_follows_a_growing_reply_to_the_end() -> TestResult {
    let reply = signal(MarkdownStream::new());
    let thread = keyed_list(|(id, _): &(u32, Message)| *id);
    thread.push((0, Message::user("Play something quiet")));
    thread.push((1, Message::assistant(reply)));
    let following = signal(true);
    let mut ui = component_test()
        .size(400.0, 200.0)
        .clear(Color::WHITE)
        .build(move || {
            let list = view! {
                <transcript messages=thread message={|(_, message)| message.clone()} test_id="thread"
                     following=following flex_1/>
            };
            view! { <div size_full p=10.0 flex col>{list}</div> }
        });
    ui.run(0.3);
    let asked = ui
        .text_bounds("Play something quiet")
        .ok_or("the user bubble is drawn")?;
    assert!(
        asked.center().x > 200.0,
        "what the user said sits on the right"
    );
    let accent = UiPalette::light().map(Color::from).accent.to_rgba8();
    assert_near(
        ui.pixel(asked.origin.x as u32 - 6, asked.center().y as u32)?,
        accent,
        "in a flat accent bubble",
    );
    reply.update(|reply| {
        reply.push("Here is **Soft Machinery**.\n\n");
    });
    ui.run(0.3);
    let answer = ui
        .text_bounds("Soft Machinery")
        .ok_or("the reply is drawn")?;
    assert!(answer.origin.x < 200.0 && answer.origin.y > asked.max().y);
    for line in 0..40 {
        reply.update(|reply| {
            reply.push(&format!("Track {line} is next.\n\n"));
        });
        ui.advance(1.0 / 60.0);
    }
    ui.run(0.5);
    assert!(following.get());
    let last = ui
        .text_bounds("Track 39")
        .ok_or("the end of the reply is in view")?;
    assert!(last.max().y <= 200.0);
    assert!(
        ui.text_bounds("Play something quiet")
            .is_none_or(|asked| asked.max().y < 10.0),
        "the top scrolled away"
    );
    assert_eq!(ui.compositor_frames(1.0)?, 0, "nothing animates at rest");
    Ok(())
}

#[rouge_core::test]
fn prepending_history_keeps_the_visible_message_in_place() -> TestResult {
    let thread = keyed_list(|(id, _): &(usize, Message)| *id);
    thread.extend((0..500).map(|id| (id, Message::user(format!("message {id}")))));
    let following = signal(true);
    let mut ui = component_test().size(400.0, 200.0).build(move || {
        view! {
            <div size_full flex col>
                <transcript messages=thread message={|(_, message)| message.clone()}
                    following=following test_id="thread" flex_1/>
            </div>
        }
    });
    ui.run(0.3);
    ui.pointer_moved(Point::new(200.0, 100.0));
    ui.scroll(Point::new(0.0, 300.0));
    ui.run(0.3);
    assert!(!following.get());
    let (id, anchor) = (0..500)
        .rev()
        .find_map(|id| {
            let bounds = ui.bounds_of(&format!("thread-message-{id}"))?;
            (bounds.origin.y >= 0.0 && bounds.max().y <= 200.0).then_some((id, bounds))
        })
        .ok_or("a message is fully visible")?;
    thread.prepend((500, Message::user("older history")));
    ui.run(0.3);
    assert!(!following.get());
    assert_eq!(ui.rect_of(&format!("thread-message-{}", id + 1))?, anchor);
    assert!(ui.text_bounds(&format!("message {id}")).is_some());
    Ok(())
}

#[rouge_core::test]
fn scrolling_away_offers_a_jump_back_that_names_what_arrived() -> TestResult {
    let thread = keyed_list(|(id, _): &(usize, String)| *id);
    thread.extend((0..200).map(|id| (id, format!("message {id}"))));
    let (following, unread) = (signal(true), signal(0usize));
    let mut ui = component_test().size(400.0, 300.0).build(move || {
        view! {
            <div size_full flex col>
                <transcript messages=thread message={|(_, said): &(usize, String)| {
                    view! { <div p=8.0>{text(said.clone())}</div> }
                }}
                    following=following unread=unread test_id="feed" flex_1/>
            </div>
        }
    });
    ui.run(0.3);
    assert!(
        ui.bounds_of("feed-jump").is_none(),
        "at the end there is nothing to jump to"
    );
    ui.pointer_moved(Point::new(200.0, 150.0));
    ui.scroll(Point::new(0.0, 600.0));
    ui.run(0.5);
    assert!(!following.get());
    assert!(ui.bounds_of("feed-jump").is_some());
    unread.set(3);
    ui.run(0.3);
    assert!(ui.text_bounds("3 new").is_some());
    ui.click_on("feed-jump")?;
    ui.run(0.5);
    assert!(following.get(), "jumping follows the end again");
    assert!(ui.text_bounds("message 199").is_some());
    Ok(())
}

#[rouge_core::test]
fn flinging_back_through_a_long_transcript_leaves_the_ui_thread_asleep() -> TestResult {
    let (mut ui, following) = long_feed(Earlier::None);
    ui.swipe_over(Point::new(200.0, 60.0), Point::new(200.0, 260.0), 0.04);
    assert!(!following.get(), "flinging back stops following");
    assert_ne!(ui.next_frame(), Wake::Now, "{:?}", ui.busy());
    let before = ui.rect_of("feed-message-499")?.origin.y;
    ui.advance(0.3);
    let after = (ui.rect_of("feed-message-499")).map_or(f32::INFINITY, |after| after.origin.y);
    assert!(after > before + 20.0, "the fling still coasted");
    Ok(())
}

#[rouge_core::test]
fn a_transcript_with_earlier_history_wakes_for_its_top_edge_and_not_for_each_frame() -> TestResult {
    let (mut ui, _) = long_feed(Earlier::More);
    assert!(ui.bounds_of("feed-earlier").is_none(), "far from the top");
    ui.swipe_over(Point::new(200.0, 60.0), Point::new(200.0, 260.0), 0.04);
    ui.advance(0.0);
    let Wake::At(wake) = ui.next_frame() else {
        return Err(format!("the feed asked for every frame: {:?}", ui.busy()).into());
    };
    assert!(wake > ui.time() + 1.0 / 60.0, "{wake} at {}", ui.time());
    let coast = ui.coast(30)?;
    assert!(coast.quiet >= 20, "{} of 30 frames slept", coast.quiet);
    Ok(())
}

#[rouge_core::test]
fn the_top_of_the_feed_offers_earlier_history_and_an_empty_feed_says_so() -> TestResult {
    let thread = keyed_list(|(id, _): &(usize, String)| *id);
    let (earlier, (loads, load)) = (signal(Earlier::None), counter());
    let mut ui = component_test().size(400.0, 300.0).build(move || {
        view! {
            <div size_full flex col>
                <transcript messages=thread message={|(_, said): &(usize, String)| text(said.clone())}
                    earlier=earlier on_load_earlier=load test_id="feed" flex_1
                    empty={|| text("This is the start of #design-system")}/>
            </div>
        }
    });
    ui.run(0.3);
    assert!(
        ui.text_bounds("This is the start of #design-system")
            .is_some()
    );
    thread.extend((0..3).map(|id| (id, format!("message {id}"))));
    earlier.set(Earlier::More);
    ui.run(0.5);
    assert!(
        ui.text_bounds("This is the start of #design-system")
            .is_none()
    );
    ui.click_on("feed-earlier")?;
    assert_eq!(loads.get(), 1);
    earlier.set(Earlier::None);
    ui.run(0.5);
    assert!(
        ui.bounds_of("feed-earlier").is_none(),
        "nothing more to load"
    );
    Ok(())
}

#[rouge_core::test]
fn revealing_a_key_scrolls_its_row_into_the_middle_and_reading_follows_the_end() -> TestResult {
    let thread = keyed_list(|(id, _): &(usize, String)| *id);
    thread.extend((0..200).map(|id| (id, format!("message {id}"))));
    let (reveal, (reads, read)) = (signal(None::<usize>), counter());
    let mut ui = component_test().size(400.0, 300.0).build(move || {
        view! {
            <div size_full flex col>
                <transcript messages=thread message={|(_, said): &(usize, String)| text(said.clone())}
                    reveal=reveal on_read=read test_id="feed" flex_1/>
            </div>
        }
    });
    ui.run(0.3);
    let read_at_start = reads.get();
    assert!(read_at_start > 0, "the end is read while in view");
    reveal.set(Some(40));
    ui.run(0.5);
    let row = ui
        .text_bounds("message 40")
        .ok_or("the revealed row is drawn")?;
    assert!(
        (row.center().y - 150.0).abs() < 40.0,
        "near the middle: {row:?}"
    );
    thread.push((200, "message 200".to_owned()));
    ui.run(0.3);
    assert_eq!(
        reads.get(),
        read_at_start,
        "nothing is read while scrolled away"
    );
    Ok(())
}

#[rouge_core::test]
fn content_insets_keep_the_last_message_above_the_bottom_inset() -> TestResult {
    let thread = keyed_list(|(id, _): &(usize, Message)| *id);
    thread.extend((0..50).map(|id| (id, Message::user(format!("message {id}")))));
    let mut ui = component_test().size(400.0, 200.0).build(move || {
        view! {
            <div size_full flex col>
                <transcript messages=thread message={|(_, message)| message.clone()}
                    content_insets=(16.0, 24.0) test_id="thread" flex_1/>
            </div>
        }
    });
    ui.run(0.3);
    assert_eq!(ui.rect_of("thread-message-49")?.max().y, 176.0);
    Ok(())
}

fn long_feed(earlier: Earlier) -> (TestUi, Signal<bool>) {
    let thread = keyed_list(|(id, _): &(usize, String)| *id);
    thread.extend((0..500).map(|id| (id, format!("message {id}"))));
    let following = signal(true);
    let mut ui = component_test()
        .size(400.0, 300.0)
        .input(InputKind::Touch)
        .build(move || {
            view! {
                <div size_full flex col>
                    <transcript messages=thread message={|(_, said): &(usize, String)| {
                        view! { <div p=8.0>{text(said.clone())}</div> }
                    }}
                        following=following earlier=earlier test_id="feed" flex_1/>
                </div>
            }
        });
    ui.run(0.5);
    (ui, following)
}
