#![cfg(feature = "markdown")]

use rouge_core::testing::{TestResult, assert_near, counter};
use rouge_core::view;
use rouge_core::{Color, Point, Styled, UiPalette, div, text};
use rouge_markdown::MarkdownStream;
use rouge_reactive::{Runtime, keyed_list, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::{Earlier, Message, transcript};

#[test]
fn a_transcript_draws_bubbles_and_follows_a_growing_reply_to_the_end() -> TestResult {
    let _entered = Runtime::new().enter();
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

#[test]
fn prepending_history_keeps_the_visible_message_in_place() -> TestResult {
    let _entered = Runtime::new().enter();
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

#[test]
fn scrolling_away_offers_a_jump_back_that_names_what_arrived() -> TestResult {
    let _entered = Runtime::new().enter();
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

#[test]
fn the_top_of_the_feed_offers_earlier_history_and_an_empty_feed_says_so() -> TestResult {
    let _entered = Runtime::new().enter();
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

#[test]
fn revealing_a_key_scrolls_its_row_into_the_middle_and_reading_follows_the_end() -> TestResult {
    let _entered = Runtime::new().enter();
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
