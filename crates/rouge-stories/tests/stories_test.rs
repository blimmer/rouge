use crate::common::sample;
use rouge::widgets::button;
use rouge_stories::{Stories, StoriesError};

#[test]
fn one_story_is_kept_by_its_name_or_by_its_id() -> Result<(), StoriesError> {
    let names: Vec<String> = sample().names().map(str::to_owned).collect();
    assert_eq!(
        names,
        [
            "Buttons/Counter",
            "Buttons/Plain",
            "Layout/Presentation",
            "Canvas"
        ]
    );
    for name in ["Buttons/Plain", "buttons-plain"] {
        let only = sample().only(name)?;
        assert_eq!(only.names().collect::<Vec<_>>(), ["Buttons/Plain"]);
    }
    Ok(())
}

#[test]
fn asking_for_a_story_that_does_not_exist_names_the_ones_that_do() {
    let Err(error) = sample().only("Buttons/Missing") else {
        panic!("found a story that was never added");
    };
    let message = error.to_string();
    assert!(
        message.contains("no story named \"Buttons/Missing\"")
            && message.contains("Buttons/Counter, Buttons/Plain"),
        "{message}"
    );
}

#[test]
fn two_stories_with_one_name_are_refused() {
    let stories = Stories::new()
        .story("Buttons/Plain", |_| button("One"))
        .story("buttons plain", |_| button("Two"));
    let Err(StoriesError::DuplicateStory(name)) = stories.check() else {
        panic!("two stories shared an id");
    };
    assert_eq!(name, "buttons plain");
}
