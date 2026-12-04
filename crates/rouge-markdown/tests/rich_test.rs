use rouge_editor::testing::{Peer, Rng};
use rouge_editor::{Document, Mark, ReplicaId};
use rouge_markdown::{MentionSyntax, RichText};
use std::error::Error;
use std::ops::Range;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn canonical_markdown_round_trips_unchanged() -> TestResult {
    let rich = RichText::new();
    let cases = [
        "plain text",
        "**bold** and _italic_ and ~~strike~~ and `code`",
        "first line\nsecond line",
        "one paragraph\n\nanother",
        "- one\n- two\n  - nested\n1. first\n2. second",
        "> quoted\n> lines\n\nafter",
        "```rust\nfn main() {}\n\nlet x = 1;\n```",
        "[a link](https://example.com) and <https://example.com/a_b>",
        "hi [@Ann](mention:u1), how are you",
        "**bold _and italic_** then ``a`b``",
        "intra*word*s",
    ];
    for markdown in cases {
        let doc = rich.document(ReplicaId::new(1), markdown)?;
        assert_eq!(rich.markdown(&doc), markdown);
    }
    Ok(())
}

#[test]
fn reading_markdown_gives_marks_kinds_and_depths() -> TestResult {
    let rich = RichText::new();
    let doc = rich.document(ReplicaId::new(1), "**hi** _you_\n\n- a\n  - b\n> q")?;
    assert_eq!(
        outline(&rich, &doc),
        [
            line(
                "paragraph",
                0,
                "hi you",
                &[(0..2, "bold"), (3..6, "italic")]
            ),
            line("bullet", 0, "a", &[]),
            line("bullet", 1, "b", &[]),
            line("quote", 0, "q", &[]),
        ]
    );
    Ok(())
}

#[test]
fn whitespace_at_the_edges_of_a_mark_moves_outside_its_delimiters() -> TestResult {
    let rich = RichText::new();
    let mut scene = Peer::builder(rich.document(ReplicaId::new(1), "bold text")?).build()?;
    scene.edit(|tx| tx.add_mark(0..5, Mark::new(rich.bold)))?;
    assert_eq!(rich.markdown(scene.doc()), "**bold** text");
    Ok(())
}

#[test]
fn mention_tokens_read_as_labelled_mentions_and_write_back_as_tokens() -> TestResult {
    let rich = RichText::new().mentions(Tokens);
    let markdown = "hi <@U1>, **see <@U2>** and `<@U3>`";
    let doc = rich.document(ReplicaId::new(1), markdown)?;
    assert_eq!(
        outline(&rich, &doc),
        [line(
            "paragraph",
            0,
            "hi \u{FFFC}, see \u{FFFC} and <@U3>",
            &[(8..15, "bold"), (20..25, "code")],
        )]
    );
    let atoms = doc.atoms(0..doc.text().len_bytes());
    let labels: Vec<&str> = atoms
        .iter()
        .map(|(_, atom)| rich.label(&atom.attrs))
        .collect();
    assert_eq!(labels, ["@ann", "@bo"]);
    assert_eq!(rich.markdown(&doc), markdown);
    Ok(())
}

#[test]
fn random_documents_survive_writing_and_reading() -> TestResult {
    let rich = RichText::new();
    let mut rng = Rng(0x5eed);
    for _ in 0..300 {
        let lines = random_lines(&rich, &mut rng);
        let mut scene = Peer::builder(rich.document(ReplicaId::new(1), "")?).build()?;
        let text = lines
            .iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>();
        let text = text.join("\n");
        scene.edit(|tx| tx.replace(0..0, &text))?;
        let mut offset = 0;
        for (line, marks) in &lines {
            for (range, mark) in marks {
                let (start, end) = (offset + range.start, offset + range.end);
                scene.edit(|tx| tx.add_mark(start..end, mark.clone()))?;
            }
            offset += line.len() + 1;
        }
        let written = rich.markdown(scene.doc());
        let read = rich.document(ReplicaId::new(1), &written)?;
        assert_eq!(
            outline(&rich, &read),
            outline(&rich, scene.doc()),
            "{written:?}"
        );
        assert_eq!(rich.markdown(&read), written);
    }
    Ok(())
}

#[test]
fn closing_a_delimiter_outside_a_word_turns_the_markdown_into_a_mark() -> TestResult {
    let rich = RichText::new();
    let cases = [
        (
            "say **hi** now",
            line("paragraph", 0, "say hi now", &[(4..6, "bold")]),
        ),
        (
            "_a_ ~~b~~ `c*d*`",
            line(
                "paragraph",
                0,
                "a b c*d*",
                &[(0..1, "italic"), (2..3, "strike"), (4..8, "code")],
            ),
        ),
        (
            "2*3*4 snake_case_name",
            line("paragraph", 0, "2*3*4 snake_case_name", &[]),
        ),
    ];
    for (typed, expected) in cases {
        let mut scene = typing(&rich)?;
        scene.type_text(typed)?;
        assert_eq!(outline(&rich, scene.doc()), [expected]);
    }
    Ok(())
}

#[test]
fn line_prefixes_start_blocks_and_an_empty_line_leaves_them() -> TestResult {
    let rich = RichText::new();
    let cases = [
        ("- a\n\nafter", [("bullet", "a"), ("paragraph", "after")]),
        ("> q\n1. n", [("quote", "q"), ("quote", "1. n")]),
        (
            "```code\n\n\nout",
            [("code_block", "code"), ("paragraph", "out")],
        ),
    ];
    for (typed, lines) in cases {
        let mut scene = typing(&rich)?;
        scene.type_text(typed)?;
        let expected = lines.map(|(kind, text)| line(kind, 0, text, &[]));
        assert_eq!(outline(&rich, scene.doc()), expected);
    }
    Ok(())
}

type Outline = (String, usize, String, Vec<(Range<usize>, String)>);

fn line(kind: &str, depth: usize, text: &str, marks: &[(Range<usize>, &str)]) -> Outline {
    let marks = marks
        .iter()
        .map(|(range, name)| (range.clone(), (*name).to_owned()))
        .collect();
    (kind.to_owned(), depth, text.to_owned(), marks)
}

fn outline(rich: &RichText, doc: &Document) -> Vec<Outline> {
    let schema = rich.schema();
    doc.blocks()
        .map(|block| {
            let kind = schema.kind(block.kind()).map(|spec| spec.name().to_owned());
            let text = block.text().to_string();
            let mut marks: Vec<(Range<usize>, String)> = block
                .marks()
                .into_iter()
                .map(|ranged| {
                    let name = schema
                        .mark(ranged.value.kind)
                        .map(|spec| spec.name().to_owned());
                    (
                        ranged.range.start..ranged.range.end.min(text.len()),
                        name.unwrap_or_default(),
                    )
                })
                .filter(|(range, _)| !range.is_empty())
                .collect();
            marks.sort_by(|a, b| (a.0.start, a.0.end, &a.1).cmp(&(b.0.start, b.0.end, &b.1)));
            (kind.unwrap_or_default(), block.depth(), text, marks)
        })
        .collect()
}

fn typing(rich: &RichText) -> Result<Peer, Box<dyn Error>> {
    let doc = rich.document(ReplicaId::new(1), "")?;
    Ok(Peer::builder(doc).filter(rich.rules()).build()?)
}

type MarkedLine = (String, Vec<(Range<usize>, Mark)>);

fn random_lines(rich: &RichText, rng: &mut Rng) -> Vec<MarkedLine> {
    const WORDS: [&str; 24] = [
        "a", "word", "*", "_", "~", "`", "[x]", "<y>", "#", "-", "&b", "\\", "1.", "é", "x_y",
        "**", ">", "+", "2)", "|", "&amp;", "  y", "~~s~~", "(z)",
    ];
    let styles = [
        vec![],
        vec![Mark::new(rich.bold)],
        vec![Mark::new(rich.italic)],
        vec![Mark::new(rich.strike)],
        vec![Mark::new(rich.bold), Mark::new(rich.italic)],
        vec![Mark::new(rich.code)],
        vec![rich.link_mark("https://example.com/p")],
    ];
    (0..=rng.below(3))
        .map(|_| {
            let mut text = String::new();
            let mut marks = Vec::new();
            for index in 0..=rng.below(5) {
                if index > 0 {
                    text.push(' ');
                }
                let word = WORDS[rng.below(WORDS.len())];
                let start = text.len();
                text.push_str(word);
                let style = &styles[rng.below(styles.len())];
                for mark in style.iter().filter(|_| word == word.trim()) {
                    marks.push((start..text.len(), mark.clone()));
                }
            }
            (text, marks)
        })
        .collect()
}

#[derive(Debug)]
struct Tokens;

impl MentionSyntax for Tokens {
    fn write(&self, id: &str, _label: &str) -> String {
        format!("<@{id}>")
    }

    fn find(&self, text: &str) -> Option<(Range<usize>, String)> {
        let start = text.find("<@")?;
        let end = start + text[start..].find('>')? + 1;
        Some((start..end, text[start + 2..end - 1].to_owned()))
    }

    fn label(&self, id: &str) -> String {
        match id {
            "U1" => "@ann".to_owned(),
            "U2" => "@bo".to_owned(),
            _ => format!("@{id}"),
        }
    }
}
