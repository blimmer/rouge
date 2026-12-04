use crate::emoji::code;
use crate::picker::PickerItem;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone)]
pub struct Trigger {
    character: char,
    at_start: bool,
    pub(crate) empty: String,
    pub(crate) items: Rc<dyn Fn() -> Vec<PickerItem>>,
}

impl Trigger {
    pub fn new(character: char, items: impl Fn() -> Vec<PickerItem> + 'static) -> Self {
        Self {
            character,
            at_start: false,
            empty: "No matches".to_owned(),
            items: Rc::new(items),
        }
    }

    pub fn emoji() -> Self {
        Trigger::new(':', || {
            emojis::iter()
                .map(|emoji| {
                    let codes: Vec<_> = emoji.shortcodes().collect();
                    PickerItem::new(emoji.as_str(), format!(":{}:", code(emoji)))
                        .prefix(emoji.as_str())
                        .keywords(codes.join(" "))
                })
                .collect()
        })
        .empty("No emoji found")
    }

    pub fn at_start(mut self) -> Self {
        self.at_start = true;
        self
    }

    pub fn empty(mut self, empty: impl Into<String>) -> Self {
        self.empty = empty.into();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) trigger: usize,
    pub(crate) range: Range<usize>,
}

impl Token {
    pub(crate) fn at(text: &str, cursor: usize, triggers: &[Trigger]) -> Option<Self> {
        let before = text.get(..cursor)?;
        let start = before
            .char_indices()
            .rev()
            .find(|(_, character)| character.is_whitespace())
            .map_or(0, |(space, character)| space + character.len_utf8());
        let first = before[start..].chars().next()?;
        let trigger = triggers
            .iter()
            .position(|trigger| trigger.character == first && (!trigger.at_start || start == 0))?;
        Some(Self {
            trigger,
            range: start..cursor,
        })
    }

    pub(crate) fn query<'a>(&self, text: &'a str) -> &'a str {
        let word = text.get(self.range.clone()).unwrap_or_default();
        word.char_indices()
            .nth(1)
            .map_or("", |(after, _)| &word[after..])
    }
}
