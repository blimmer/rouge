use std::ops::Range;
use std::rc::Rc;

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];
const CONFIG_KEYWORDS: &[&str] = &["true", "false", "null"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Plain,
    Keyword,
    Type,
    Function,
    String,
    Number,
    Comment,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Span {
    pub range: Range<usize>,
    pub token: Token,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Language {
    Rust,
    Config,
    Plain,
}

impl Language {
    pub(super) fn from_path(path: &str) -> Language {
        match path.rsplit_once('.').map(|(_, extension)| extension) {
            Some("rs") => Language::Rust,
            Some("toml" | "yaml" | "yml" | "sh" | "py") => Language::Config,
            _ => Language::Plain,
        }
    }

    fn token(self, rest: &str, first: char) -> (usize, Token) {
        let (comment, keywords) = match self {
            Language::Rust => ("//", RUST_KEYWORDS),
            Language::Config => ("#", CONFIG_KEYWORDS),
            Language::Plain => return (rest.len(), Token::Plain),
        };
        if rest.starts_with(comment) {
            (rest.len(), Token::Comment)
        } else if first == '"' {
            (string_len(rest), Token::String)
        } else if self == Language::Rust
            && let Some(len) = char_len(rest)
        {
            (len, Token::String)
        } else if first.is_ascii_digit() {
            (number_len(rest), Token::Number)
        } else if is_word(first) {
            let len = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
            let (word, after) = rest.split_at(len);
            let token = if keywords.contains(&word) {
                Token::Keyword
            } else if after.starts_with('(') || after.starts_with("!(") || after.starts_with("![") {
                Token::Function
            } else if first.is_uppercase() {
                Token::Type
            } else {
                Token::Plain
            };
            (len, token)
        } else {
            (first.len_utf8(), Token::Plain)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct HighlightedLine {
    pub text: String,
    pub spans: Vec<Span>,
}

pub(super) fn highlight(line: &str, language: Language) -> Rc<HighlightedLine> {
    let text = line.replace('\t', "    ");
    let mut spans = Vec::<Span>::new();
    if language == Language::Plain {
        spans.push(Span {
            range: 0..text.len(),
            token: Token::Plain,
        });
    } else {
        let mut end = 0;
        loop {
            let rest = text[end..].trim_start();
            let Some(first) = rest.chars().next() else {
                break;
            };
            let (len, token) = language.token(rest, first);
            let start = end;
            end = text.len() - rest.len() + len;
            match spans.last_mut() {
                Some(last) if last.token == token => last.range.end = end,
                _ => spans.push(Span {
                    range: start..end,
                    token,
                }),
            }
        }
    }
    Rc::new(HighlightedLine { text, spans })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn string_len(text: &str) -> usize {
    let mut escaped = false;
    for (index, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return index + 1,
            _ => {}
        }
    }
    text.len()
}

fn char_len(text: &str) -> Option<usize> {
    let mut chars = text.strip_prefix('\'')?.char_indices();
    let end = match chars.next()? {
        (_, '\\') => chars.skip(1).find(|(_, c)| *c == '\'')?.0,
        _ => chars.next().filter(|(_, c)| *c == '\'')?.0,
    };
    Some(end + 2)
}

fn number_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let part_of_number = |index: usize| {
        let fraction = bytes[index] == b'.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit);
        bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_' || fraction
    };
    (0..bytes.len())
        .find(|index| !part_of_number(*index))
        .unwrap_or(bytes.len())
}
