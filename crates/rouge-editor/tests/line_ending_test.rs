use rouge_editor::LineEnding;
use std::borrow::Cow;

#[test]
fn the_first_line_break_decides_the_line_ending() {
    assert_eq!(LineEnding::detect("a\r\nb\nc"), LineEnding::Windows);
    assert_eq!(LineEnding::detect("a\nb\r\nc"), LineEnding::Unix);
    assert_eq!(LineEnding::detect("no breaks"), LineEnding::Unix);
}

#[test]
fn normalizing_turns_every_carriage_return_into_a_line_feed() {
    assert_eq!(LineEnding::normalize("a\r\nb\rc\n"), "a\nb\nc\n");
    assert!(matches!(
        LineEnding::normalize("a\nb"),
        Cow::Borrowed("a\nb")
    ));
}

#[test]
fn applying_a_line_ending_restores_it_for_writing() {
    assert_eq!(LineEnding::Windows.apply("a\nb\n"), "a\r\nb\r\n");
    assert_eq!(LineEnding::Unix.apply("a\nb"), "a\nb");
    assert_eq!(LineEnding::Windows.as_str(), "\r\n");
}
