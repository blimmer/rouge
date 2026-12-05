use rouge_core::access::{Action, Role as AccessRole};
use rouge_core::testing::TestResult;
use rouge_core::view;
use rouge_core::{Styled, div};
use rouge_reactive::{Runtime, signal};
use rouge_widgets::emoji_picker;
use rouge_widgets::testing::component_test;

#[test]
fn the_picker_leads_with_frequent_emoji_in_an_eight_column_grid_and_picks_on_click() -> TestResult {
    let _entered = Runtime::new().enter();
    let picked = signal(Vec::<String>::new());
    let mut ui = component_test().size(400.0, 500.0).build(move || {
        view! {
            <div p=10.0 flex>
                <emoji_picker on_pick={move |emoji: String| picked.update(|all| all.push(emoji))}
                     frequent={vec!["fire", "tada", "eyes"]} test_id="emoji"/>
            </div>
        }
    });
    ui.run(0.3);
    assert_eq!(
        ui.rect_of("emoji")?.size.width,
        280.0,
        "eight 32 px cells inside a 12 px inset"
    );
    assert!(ui.text_bounds("Frequently used").is_some());
    let (first, second) = (ui.rect_of("emoji-fire")?, ui.rect_of("emoji-tada")?);
    assert_eq!(first.size.width, 32.0);
    assert_eq!(
        second.origin.x - first.origin.x,
        32.0,
        "cells sit edge to edge"
    );
    ui.click_on("emoji-tada")?;
    assert_eq!(picked.get(), ["🎉"]);
    ui.perform(AccessRole::Button, "Smileys & emotion", Action::Click)?;
    ui.run(0.3);
    assert!(
        ui.text_bounds("Smileys & emotion").is_some(),
        "a tab switches category"
    );
    let smileys = [
        "grinning",
        "smiley",
        "smile",
        "grin",
        "laughing",
        "sweat_smile",
        "rofl",
        "joy",
    ];
    let row = smileys.map(|code| ui.rect_of(&format!("emoji-{code}")));
    let row: Vec<_> = row.into_iter().collect::<Result<_, _>>()?;
    assert!(
        row.iter().all(|cell| cell.origin.y == row[0].origin.y),
        "eight to a row"
    );
    let ninth = ui.rect_of("emoji-slightly_smiling_face")?;
    assert!(ninth.origin.y > row[0].origin.y);
    Ok(())
}

#[test]
fn searching_filters_by_name_and_enter_picks_the_highlighted_emoji() -> TestResult {
    let _entered = Runtime::new().enter();
    let picked = signal(Vec::<String>::new());
    let mut ui = component_test().size(400.0, 500.0).build(move || {
        view! {
            <div p=10.0 flex>
                <emoji_picker on_pick={move |emoji: String| picked.update(|all| all.push(emoji))}
                     test_id="emoji" w=280.0/>
            </div>
        }
    });
    ui.click_on("emoji-search-input")?;
    ui.type_text("tada");
    ui.run(0.3);
    assert!(ui.bounds_of("emoji-tada").is_some());
    assert!(
        ui.bounds_of("emoji-dog").is_none(),
        "unmatched emoji are filtered out"
    );
    assert!(
        ui.text_bounds(":tada:").is_some(),
        "the highlighted emoji is previewed by name"
    );
    ui.press("enter");
    assert_eq!(picked.get(), ["🎉"]);
    ui.press("cmd-a backspace");
    ui.type_text("heart");
    ui.run(0.3);
    ui.press("down");
    ui.press("enter");
    assert_eq!(picked.get().len(), 2, "down moves a row and enter picks it");
    ui.press("cmd-a backspace");
    ui.type_text("zzzzqqq");
    ui.run(0.3);
    assert!(ui.text_bounds("No emoji found").is_some());
    Ok(())
}

#[test]
fn arrow_keys_walk_the_grid_by_cell_and_by_row() -> TestResult {
    let _entered = Runtime::new().enter();
    let picked = signal(Vec::<String>::new());
    let mut ui = component_test().size(400.0, 500.0).build(move || {
        view! {
            <div p=10.0 flex>
                <emoji_picker on_pick={move |emoji: String| picked.update(|all| all.push(emoji))}
                     frequent={vec!["fire", "tada", "eyes"]} test_id="emoji"/>
            </div>
        }
    });
    ui.run(0.3);
    ui.click_on("emoji-search")?;
    ui.press("right right left enter");
    assert_eq!(picked.get(), ["🎉"]);
    Ok(())
}

#[test]
fn switching_category_builds_only_the_rows_in_view() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = component_test().size(400.0, 500.0).build(move || {
        view! { <emoji_picker on_pick={|_: String| ()} test_id="emoji"/> }
    });
    let (switched, work) =
        ui.measure(|ui| ui.perform(AccessRole::Button, "People & body", Action::Click))?;
    assert!(switched?);
    work.at_most(&[
        ("elements_created", 200),
        ("elements_painted", 260),
        ("layout_computations", 700),
    ])?;
    Ok(())
}
