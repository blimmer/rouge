#![cfg(feature = "all-languages")]

use crate::support::{SyntaxBuilder, SyntaxFixture, TestResult, line};
use rouge_syntax::{
    DocumentHighlights, MAX_SOURCE_BYTES, SyntaxError, SyntaxStreamUpdate, analyze,
    resolve_language,
};
use std::{assert_matches, error::Error, fmt::Write, ops::Range, str, sync::Arc};
use tree_sitter::{InputEdit, Parser, Point, Tree};

#[test]
fn growing_code_and_plain_text_have_linear_work() -> TestResult {
    for language in ["rust", "binary.zzz", ""] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        let chunk = "let value = 123;\n".repeat(16);
        for _ in 0..96 {
            fixture.append(&chunk)?;
        }
        let budget = 4 * fixture.stream.source().len() + 64 * 1024;
        let work = fixture.stream.work_stats();
        assert!(work.parser_input_bytes <= budget, "{language}: {work:?}");
        assert!(work.queried_bytes <= budget, "{language}: {work:?}");
        assert!(work.projected_bytes <= budget, "{language}: {work:?}");
        assert_eq!(work.full_parses, usize::from(language == "rust"));
        assert_eq!(
            work.incremental_parses,
            if language == "rust" { 95 } else { 0 }
        );
        fixture.assert_equivalent();
    }
    Ok(())
}

#[test]
fn aether_code_fixture_meets_the_parser_and_query_budget() -> TestResult {
    let mut source = String::new();
    let mut line = 0;
    while source.len() < 24 * 1024 {
        writeln!(
            source,
            "let value_{line} = state.reconcile(incoming[{line}]).expect(\"delta accepted\");"
        )?;
        line += 1;
    }
    let mut fixture = SyntaxBuilder::default().build();
    for chunk in source.as_bytes().chunks(256) {
        fixture.append(str::from_utf8(chunk)?)?;
    }
    let work = fixture.stream.work_stats();
    let budget = 4 * source.len() + 64 * 1024;
    assert!(
        work.parser_input_bytes <= budget,
        "{work:?}, budget {budget}"
    );
    assert!(work.queried_bytes <= budget, "{work:?}, budget {budget}");
    assert!(work.projected_bytes <= budget, "{work:?}, budget {budget}");
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn aether_open_function_fixture_meets_the_parser_and_query_budget() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    fixture.append("fn main() {\n")?;
    let mut source = String::new();
    let mut line = 0;
    while source.len() < 24 * 1024 {
        writeln!(
            source,
            "let value_{line} = state.reconcile(incoming[{line}]).expect(\"delta accepted\");"
        )?;
        line += 1;
    }
    for chunk in source.as_bytes().chunks(256) {
        fixture.append(str::from_utf8(chunk)?)?;
    }
    let work = fixture.stream.work_stats();
    let budget = 4 * fixture.stream.source().len() + 64 * 1024;
    assert!(
        work.parser_input_bytes <= budget,
        "{work:?}, budget {budget}"
    );
    assert!(work.queried_bytes <= budget, "{work:?}, budget {budget}");
    assert!(work.projected_bytes <= budget, "{work:?}, budget {budget}");
    assert!(work.compared_nodes <= budget, "{work:?}, budget {budget}");
    fixture.assert_equivalent();
    fixture.append("}\n")?;
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn unchanged_line_projections_survive_an_append() -> TestResult {
    for language in ["rust", "binary.zzz"] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        let first = fixture.append("fn first() {}\n")?;
        let second = fixture.append("fn second() {}\n")?;
        assert_eq!(first.highlights.line(0), second.highlights.line(0));
        assert_eq!(second.changed_lines, 1..2);
    }
    Ok(())
}

#[test]
fn raw_chunks_and_injections_match_complete_documents() -> TestResult {
    for (language, source) in [
        (
            "rust",
            "fn main() {\nlet café = r###\"open\nline\"###;\n}\n",
        ),
        (
            "python",
            "def run():\n    text = \"\"\"first\nsecond\"\"\"\n    return text\n",
        ),
        (
            "html",
            "<p>café</p><script>const x = 1;</script><style>b{color:red}</style>",
        ),
        ("rust", "/* open\n\nclose */\n"),
        ("markdown", "# Hello\n\n```rust\nfn main() {}\n```\n"),
        (
            "javascript",
            "function run() {\n  return `hello ${name}`;\n}\n",
        ),
        ("typescript", "const x: number = 1;\nconst y = false;\n"),
        ("binary.zzz", "café\r\n\nplain text\r\n"),
    ] {
        for chunk_chars in [1, 7, 256] {
            let mut fixture = SyntaxBuilder::default().language(language).build();
            let mut characters = source.chars();
            loop {
                let chunk: String = characters.by_ref().take(chunk_chars).collect();
                if chunk.is_empty() {
                    break;
                }
                fixture.append(&chunk)?;
                fixture.assert_equivalent();
            }
            assert_eq!(fixture.stream.source(), source);
        }
    }
    Ok(())
}

#[test]
fn eof_predicates_and_container_edits_match_reference() -> TestResult {
    for (language, source) in [
        (
            "rust",
            "fn main() { let VALUE = Some(123); println!(\"{VALUE}\"); }",
        ),
        (
            "python",
            "class Example:\n    def method(self):\n        return self.VALUE\n",
        ),
        ("javascript", "const value = /foo/g;\nconsole.log(value);\n"),
        ("bash", "echo \"${VALUE:-$(printf '%s' hello)}\"\n"),
        ("html", "<script>const text = `hello ${name}`;</script>\n"),
        ("markdown", "[label][ref]\n\n[ref]: https://example.com\n"),
        ("yaml", "key: |\n  value\nnext: true\n"),
        ("json", "{\"key\": true, \"nested\": [1, 2]}"),
    ] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        for character in source.chars() {
            fixture.append(character.encode_utf8(&mut [0; 4]))?;
            fixture.assert_equivalent();
        }
    }
    Ok(())
}

#[test]
fn nested_injections_obey_the_reference_depth_limit() -> TestResult {
    let mut source = String::from("const café = 123;\n");
    for depth in 0..6 {
        let fence = "`".repeat(depth + 3);
        let language = if depth == 0 { "javascript" } else { "markdown" };
        source = format!("{fence}{language}\n{source}{fence}\n");
        let mut fixture = SyntaxBuilder::default().language("markdown").build();
        let mut characters = source.chars();
        loop {
            let chunk: String = characters.by_ref().take(13).collect();
            if chunk.is_empty() {
                break;
            }
            fixture.append(&chunk)?;
            fixture.assert_equivalent();
        }
    }
    Ok(())
}

#[test]
fn injection_boundaries_can_close_and_be_reinterpreted() -> TestResult {
    for (language, chunks) in [
        (
            "markdown",
            vec![
                "```html\n<script>const café = 1;</script>\n",
                "```",
                "x\n",
                "```\n",
            ],
        ),
        (
            "html",
            vec![
                "<script>const café = `hello ${",
                "value}",
                "`;</script",
                ">tail<style>b{color:red}",
                "</style>",
            ],
        ),
    ] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        for chunk in chunks {
            fixture.append(chunk)?;
            fixture.assert_equivalent();
        }
        let before = fixture.stream.work_stats();
        fixture.append("")?;
        assert_eq!(fixture.stream.work_stats(), before);
    }
    Ok(())
}

#[test]
fn empty_updates_do_not_parse() -> TestResult {
    let mut fixture = SyntaxBuilder::default().language("html").build();
    let first = fixture.append("<script>const café = 1;</script>")?;
    let work = fixture.stream.work_stats();
    let unchanged = fixture.append("")?;
    assert!(unchanged.changed_lines.is_empty());
    assert_eq!(unchanged.base_revision, unchanged.revision);
    assert!(Arc::ptr_eq(&first.highlights, &unchanged.highlights));
    assert_eq!(fixture.stream.work_stats(), work);
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn complete_analysis_parses_once_and_matches_streaming() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let source = "/* open\nclosed */\nfn café() {}\n";
    let analysis = analyze("rust", source);
    let work = analysis.work_stats();
    fixture.append(source)?;
    assert_eq!(work.full_parses, 1);
    assert_eq!(work.incremental_parses, 0);
    assert_eq!(
        work.parser_input_bytes,
        fixture.stream.work_stats().parser_input_bytes
    );
    assert_eq!(analysis.highlights.line_count(), 3);
    for index in 0..analysis.highlights.line_count() {
        assert_eq!(
            analysis.highlights.line(index),
            fixture.stream.highlights().line(index)
        );
    }
    assert_eq!(analysis.symbols(), fixture.stream.syntax().symbols());
    assert_eq!(analysis.symbols().definitions.len(), 1);
    Ok(())
}

#[test]
fn raw_input_limit_preserves_partial_line_and_work_state() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let accepted = fixture.append("let café")?;
    let work = fixture.stream.work_stats();
    for source in [
        " ".repeat(MAX_SOURCE_BYTES),
        format!("x\n{}", "y".repeat(MAX_SOURCE_BYTES)),
    ] {
        assert_matches!(
            fixture.append(&source),
            Err(SyntaxError::InputLimit {
                limit: MAX_SOURCE_BYTES,
                ..
            })
        );
        assert_eq!(fixture.stream.source(), "let café");
        assert_eq!(fixture.stream.revision(), accepted.revision);
        assert!(Arc::ptr_eq(
            fixture.stream.highlights(),
            &accepted.highlights
        ));
        assert_eq!(fixture.stream.work_stats(), work);
    }
    fixture.append("=1;")?;
    assert_eq!(fixture.stream.source(), "let café=1;");
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn long_multiline_context_matches_complete_highlighting() -> TestResult {
    for (opening, closing) in [("let value = r###\"", "\"###;"), ("/*", "*/")] {
        let mut fixture = SyntaxBuilder::default().build();
        fixture.append(&format!("{opening}\n{}", "still inside\n".repeat(4096)))?;
        for chunk in ["let café = false;", closing, "fn done() {}"] {
            fixture.append(&format!("{chunk}\n"))?;
            fixture.assert_equivalent();
        }
    }
    Ok(())
}

#[test]
fn cloned_streams_append_independently() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    fixture.append("/* stable\n")?;
    let mut speculative = fixture.stream.clone();
    speculative.append("closed */\n")?;
    fixture.append("still comment\n")?;
    assert!(!fixture.stream.source().contains("closed"));
    assert_eq!(speculative.source(), "/* stable\nclosed */\n");
    assert!(!line(fixture.stream.highlights(), 1)?.is_empty());
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn changed_lines_include_restyled_earlier_content() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let first = fixture.append("let value = r#\"open\n")?;
    let update = fixture.append("closed\"#;\n")?;
    for index in 0..update.highlights.line_count() {
        if first.highlights.line(index) != update.highlights.line(index) {
            assert!(update.changed_lines.contains(&index));
        }
    }
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn split_shebangs_can_enable_syntax_after_plain_text() -> TestResult {
    let mut fixture = SyntaxBuilder::default().language("").build();
    for chunk in ["#!", "/usr/bin/env py", "thon3\n", "print('café')\n"] {
        fixture.append(chunk)?;
        fixture.assert_equivalent();
    }
    assert_eq!(fixture.stream.work_stats().full_parses, 1);
    assert!(!line(fixture.stream.highlights(), 1)?.is_empty());
    Ok(())
}

#[test]
fn line_boundaries_preserve_exact_text_and_projection_counts() -> TestResult {
    for language in ["rust", "binary.zzz"] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        for chunk in [
            "",
            "\n",
            "\n",
            "/* café",
            "\r",
            "\n",
            "still comment",
            "\r\n",
            "*/",
            "\n",
        ] {
            fixture.append(chunk)?;
            fixture.assert_equivalent();
        }
        let document = fixture.highlight(fixture.stream.source().to_owned().as_str());
        assert_eq!(
            document.line_count(),
            fixture.stream.highlights().line_count()
        );
    }
    Ok(())
}

#[test]
fn random_edit_batches_match_complete_highlighting() -> TestResult {
    let mut steps = 0;
    let mut diverged = 0;
    let fragments: Vec<&str> = FRAGMENTS.split('§').collect();
    for (language, source, rounds) in [
        ("rust", RUST.to_owned(), 160),
        ("rust", RUST.repeat(40), 40),
        ("javascript", JAVASCRIPT.to_owned(), 120),
        ("typescript", TYPESCRIPT.to_owned(), 120),
        ("python", PYTHON.to_owned(), 120),
        ("markdown", MARKDOWN.to_owned(), 120),
        ("html", HTML.to_owned(), 120),
        ("", PYTHON_SCRIPT.to_owned(), 80),
        ("binary.zzz", PYTHON.to_owned(), 40),
    ] {
        for seed in 1..=3 {
            let mut random =
                Random(seed ^ ((language.len() as u64) << 8) ^ ((source.len() as u64) << 16));
            let mut fixture = SyntaxBuilder::default().language(language).build();
            fixture.append(&source)?;
            let mut oracle = ParseOracle::new(language, &source)?;
            for _ in 0..rounds {
                let before = fixture.stream.source().to_owned();
                let batch = random.batch(&before, &fragments);
                let after = applied(&before, &batch);
                steps += 1;
                if oracle.edit(&before, &batch, &after)? {
                    edit_and_check(&mut fixture, &batch)?;
                    assert_eq!(fixture.stream.source(), after);
                } else {
                    diverged += 1;
                    let previous = Arc::clone(fixture.stream.highlights());
                    let update = fixture.edit(batch.clone())?;
                    assert_unchanged_outside(&before, &previous, &after, &update)?;
                    fixture = SyntaxBuilder::default().language(language).build();
                    fixture.append(&after)?;
                    oracle = ParseOracle::new(language, &after)?;
                }
            }
        }
    }
    assert!(steps >= 1_800, "{steps} randomized steps");
    assert!(
        diverged * 10 < steps,
        "{diverged} of {steps} steps diverged"
    );
    Ok(())
}

#[test]
fn mid_document_edits_requery_only_the_affected_window() -> TestResult {
    let mut source = String::new();
    for index in 0..5_000 {
        writeln!(source, "fn value_{index}() -> usize {{ {index} }}")?;
    }
    let mut fixture = SyntaxBuilder::default().build();
    fixture.append(&source)?;
    let before = fixture.stream.work_stats();
    let target =
        source.find("fn value_2500()").ok_or("missing line")? + "fn value_2500() -> usize { ".len();
    let update = fixture.edit([(target..target + 4, "café + 1")])?;
    let work = fixture.stream.work_stats();
    let queried = work.queried_bytes - before.queried_bytes;
    let projected = work.projected_lines - before.projected_lines;
    assert_eq!(update.changed_lines, 2500..2501);
    assert_eq!(work.incremental_parses - before.incremental_parses, 1);
    assert!(
        queried < source.len() / 100,
        "queried {queried} of {}",
        source.len()
    );
    assert!(projected <= 3, "projected {projected} lines");
    assert!(work.reused_lines - before.reused_lines >= 4_998);
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn a_batch_reparses_each_edit_and_many_edits_reparse_once() -> TestResult {
    let mut source = String::new();
    for index in 0..1_000 {
        writeln!(source, "let value_{index} = {index};")?;
    }
    let mut fixture = SyntaxBuilder::default().build();
    fixture.append(&source)?;
    let before = fixture.stream.work_stats();
    let first = source.find("value_10 ").ok_or("missing line")?;
    let last = source.find("value_990 ").ok_or("missing line")?;
    let update = fixture.edit([(first..first + 5, "renamed"), (last..last, "/* note */ ")])?;
    let work = fixture.stream.work_stats();
    assert_eq!(work.incremental_parses - before.incremental_parses, 2);
    assert_eq!(work.full_parses, before.full_parses);
    assert!(work.queried_bytes - before.queried_bytes < source.len() / 20);
    assert!(work.projected_lines - before.projected_lines <= 6);
    assert_eq!(update.changed_lines, 10..991);
    fixture.assert_equivalent();

    let source = fixture.stream.source().to_owned();
    let starts: Vec<usize> = source.match_indices("let ").map(|(at, _)| at).collect();
    let many = starts.iter().step_by(40).map(|&at| (at..at + 3, "const"));
    let update = fixture.edit(many)?;
    let parses = fixture.stream.work_stats().incremental_parses - work.incremental_parses;
    assert_eq!(parses, 1, "25 edits");
    assert_eq!(update.changed_lines, 0..961);
    assert_eq!(fixture.stream.source().matches("const").count(), 25);
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn edits_inside_injections_reparse_them_incrementally() -> TestResult {
    for (language, source, anchor, inserted) in [
        (
            "markdown",
            format!(
                "# Notes\n\n```rust\n{}```\n\ntail\n",
                "let value = 1;\n".repeat(200)
            ),
            "let value",
            "café + ",
        ),
        (
            "html",
            format!(
                "<p>head</p><script>\n{}</script>\n",
                "const value = 1;\n".repeat(200)
            ),
            "const value",
            "`tpl ${x}` + ",
        ),
    ] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        fixture.append(&source)?;
        let before = fixture.stream.work_stats();
        let at = source.rfind(anchor).ok_or("missing anchor")?;
        fixture.edit([(at..at, inserted)])?;
        let work = fixture.stream.work_stats();
        assert_eq!(work.full_parses, before.full_parses, "{language}");
        fixture.assert_equivalent();
    }
    Ok(())
}

#[test]
fn edits_can_close_and_reopen_long_constructs() -> TestResult {
    let body = "let value = 1;\n".repeat(400);
    let mut fixture = SyntaxBuilder::default().build();
    fixture.append(&format!("fn main() {{\n{body}}}\n"))?;
    for (range, text) in [
        (0..0, "/*"),
        (3_002..3_002, "*/"),
        (0..2, ""),
        (3_000..3_002, "\""),
        (0..0, "\""),
        (5_000..5_000, "r#\"é"),
    ] {
        edit_and_check(&mut fixture, &[(range, text.to_owned())])?;
    }
    Ok(())
}

#[test]
fn first_line_edits_redetect_the_shebang_language() -> TestResult {
    let mut fixture = SyntaxBuilder::default().language("").build();
    fixture.append("#!/usr/bin/env python3\nconst value = 'café';\n")?;
    let parses = fixture.stream.work_stats().full_parses;
    edit_and_check(&mut fixture, &[(15..22, "node".to_owned())])?;
    assert_eq!(fixture.stream.work_stats().full_parses, parses + 1);
    edit_and_check(&mut fixture, &[(32..32, "renamed_".to_owned())])?;
    assert_eq!(fixture.stream.work_stats().full_parses, parses + 1);
    edit_and_check(&mut fixture, &[(0..2, String::new())])?;
    assert!(line(fixture.stream.highlights(), 1)?.is_empty());
    edit_and_check(&mut fixture, &[(0..0, "#!".to_owned())])?;
    assert!(!line(fixture.stream.highlights(), 1)?.is_empty());
    Ok(())
}

const RUST: &str = "/// Docs for café.\n#[derive(Debug)]\nstruct Point<T> { x: T, y: T }\n\nimpl<T: Copy> Point<T> {\n    fn new(x: T, y: T) -> Self {\n        let text = r#\"raw \"quoted\" π\"#;\n        /* block\n           comment */\n        println!(\"{text} {}\", 1.5e3);\n        Self { x, y }\n    }\n}\n\nfn main() {\n    let p = Point::new(1, 2);\n    match p.x { 0 => {}, _ => return },\n}\n";
const JAVASCRIPT: &str = "// café\nfunction greet(name) {\n  const re = /h(i)+/g;\n  return `hello ${name.toUpperCase()} π`;\n}\n/* block */\nclass View extends Base {\n  render() { return <div id=\"x\">{this.props.label}</div>; }\n}\nexport default greet;\n";
const TYPESCRIPT: &str = "interface Shape<T> {\n  area(): number;\n  label?: string;\n}\nconst total: number = [1, 2, 3].reduce((a, b) => a + b, 0);\nenum Kind { A = 'a', B = `b${1}` }\nfunction id<T>(value: T): T { return value; } // café\n";
const PYTHON: &str = "#!/usr/bin/env python3\n\"\"\"Module docs café.\"\"\"\nimport os\n\nclass Example(Base):\n    def method(self, value: int) -> str:\n        text = f\"{value!r} π\"\n        if value > 1:\n            return text  # comment\n        return '''multi\nline'''\n\n@decorator\ndef run():\n    pass\n";
const MARKDOWN: &str = "# Title café\n\nSome *emphasis* and **strong** text with `code`.\n\n```rust\nfn main() { let π = 3.14; }\n```\n\n- item one\n- item [link](https://example.com)\n\n> quote\n\n```js\nconst x = `a${1}`;\n```\n\n<div>html</div>\n";
const HTML: &str = "<!DOCTYPE html>\n<html>\n<head><style>\nbody { color: red; }\n.a > b::before { content: \"π\"; }\n</style></head>\n<body>\n<p class=\"intro\">café &amp; more</p>\n<!-- comment -->\n<script>\nconst value = `hello ${name}`;\nfunction run() { return 1; }\n</script>\n</body>\n</html>\n";
const FRAGMENTS: &str = "fn §let x = §const §def f(§):\n§class C {§}§{§()§;§<T>§=>§\"§'§`§${§/*§*/§// c\n§# c\n§\"\"\"§r#\"§\"#§```rust\n§```\n§<script>§</script>§<!--§-->§<p>§</p>§[a](b)§- §#!§#!/usr/bin/env node\n§python§\n§\n\n§    §é§π§1.0";
const PYTHON_SCRIPT: &str = "#!/usr/bin/env python3\nprint('café')\nvalue = 1\n";

fn edit_and_check(fixture: &mut SyntaxFixture, batch: &[(Range<usize>, String)]) -> TestResult {
    let before_source = fixture.stream.source().to_owned();
    let before = Arc::clone(fixture.stream.highlights());
    let update = fixture.edit(batch.to_vec())?;
    fixture.assert_equivalent();
    assert_unchanged_outside(&before_source, &before, fixture.stream.source(), &update)
}

fn assert_unchanged_outside(
    before_source: &str,
    before: &DocumentHighlights,
    after_source: &str,
    update: &SyntaxStreamUpdate,
) -> TestResult {
    let old: Vec<&str> = before_source.lines().collect();
    let new: Vec<&str> = after_source.lines().collect();
    let changed = &update.changed_lines;
    assert_eq!(new.len(), update.highlights.line_count());
    assert!(
        changed.start <= changed.end && changed.end <= new.len(),
        "{changed:?}"
    );
    for index in (0..changed.start).chain(changed.end..new.len()) {
        let previous = if index < changed.start {
            index
        } else {
            (index + old.len())
                .checked_sub(new.len())
                .ok_or("changed lines miss a shifted line")?
        };
        assert_eq!(
            update.highlights.line(index),
            before.line(previous),
            "line {index} outside {changed:?} in {after_source:?}"
        );
    }
    Ok(())
}

fn applied(source: &str, batch: &[(Range<usize>, String)]) -> String {
    let mut text = source.to_owned();
    for (range, inserted) in batch.iter().rev() {
        text.replace_range(range.clone(), inserted);
    }
    text
}

struct ParseOracle {
    hint: &'static str,
    parser: Parser,
    tree: Option<Tree>,
    language: Option<&'static str>,
}

impl ParseOracle {
    fn new(hint: &'static str, source: &str) -> Result<Self, Box<dyn Error>> {
        let mut oracle = Self {
            hint,
            parser: Parser::new(),
            tree: None,
            language: None,
        };
        oracle.reset(source)?;
        Ok(oracle)
    }

    fn reset(&mut self, source: &str) -> Result<(), Box<dyn Error>> {
        self.language = resolve_language(self.hint, source);
        self.tree = match self.language.and_then(grammar) {
            Some(language) => {
                self.parser.set_language(&language)?;
                self.parser.parse(source, None)
            }
            None => None,
        };
        Ok(())
    }

    fn edit(
        &mut self,
        before: &str,
        batch: &[(Range<usize>, String)],
        after: &str,
    ) -> Result<bool, Box<dyn Error>> {
        if resolve_language(self.hint, after) != self.language {
            self.reset(after)?;
            return Ok(true);
        }
        let Some(tree) = &mut self.tree else {
            return Ok(true);
        };
        let mut shift = 0isize;
        for (range, inserted) in batch
            .iter()
            .filter(|(range, inserted)| before[range.clone()] != **inserted)
        {
            let start = range.start.strict_add_signed(shift);
            let pending = format!("{}{}", &after[..start], &before[range.start..]);
            tree.edit(&InputEdit {
                start_byte: start,
                old_end_byte: start + range.len(),
                new_end_byte: start + inserted.len(),
                start_position: position(after, start),
                old_end_position: position(&pending, start + range.len()),
                new_end_position: position(after, start + inserted.len()),
            });
            shift += inserted.len().cast_signed() - range.len().cast_signed();
        }
        let incremental = self
            .parser
            .parse(after, Some(tree))
            .ok_or("no incremental tree")?;
        let fresh = self.parser.parse(after, None).ok_or("no fresh tree")?;
        let same = shape(&incremental) == shape(&fresh);
        self.tree = Some(incremental);
        Ok(same)
    }
}

fn grammar(name: &str) -> Option<tree_sitter::Language> {
    Some(match name {
        "rust" => lang_rust::language().into(),
        "javascript" => lang_javascript::language().into(),
        "typescript" => lang_typescript::language().into(),
        "python" => lang_python::language().into(),
        "markdown" => lang_markdown::language().into(),
        "html" => lang_html::language().into(),
        _ => return None,
    })
}

fn position(text: &str, offset: usize) -> Point {
    let line = text[..offset].rfind('\n').map_or(0, |index| index + 1);
    Point::new(text[..offset].matches('\n').count(), offset - line)
}

fn shape(tree: &Tree) -> Vec<(u16, Range<usize>, Option<&str>)> {
    let mut nodes = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        nodes.push((node.kind_id(), node.byte_range(), cursor.field_name()));
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return nodes;
            }
        }
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn batch(&mut self, source: &str, fragments: &[&str]) -> Vec<(Range<usize>, String)> {
        let boundaries: Vec<usize> = source
            .char_indices()
            .map(|(index, _)| index)
            .chain([source.len()])
            .collect();
        let count = 1 + self.below(3);
        let mut points: Vec<usize> = (0..count * 2)
            .map(|_| match self.below(10) {
                0 => 0,
                1 => source.len(),
                _ => boundaries[self.below(boundaries.len())],
            })
            .collect();
        points.sort_unstable();
        let shrink = source.len() > 4 * 1024;
        points
            .chunks(2)
            .map(|pair| {
                let start = pair[0];
                let reach = start + self.below(if shrink { 256 } else { 24 });
                let limit = boundaries[boundaries
                    .partition_point(|&boundary| boundary < reach)
                    .min(boundaries.len() - 1)];
                let end = pair[1].min(limit);
                let text: String = (0..=self.below(3))
                    .map(|_| fragments[self.below(fragments.len())])
                    .collect();
                match self.below(if shrink { 2 } else { 3 }) {
                    0 => (start..end, String::new()),
                    1 => (start..end, text),
                    _ => (start..start, text),
                }
            })
            .collect()
    }
}
