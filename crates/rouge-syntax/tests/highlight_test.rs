#![cfg(feature = "all-languages")]

use crate::support::{SyntaxBuilder, TestResult, line};
use ast_grep_core::{
    AstGrep, Language, Pattern, PatternError,
    matcher::PatternBuilder,
    tree_sitter::{LanguageExt, StrDoc, TSLanguage},
};
use rouge_syntax::{
    DocumentHighlights, FontStyle, MAX_SOURCE_BYTES, SymbolTags, SyntaxError, SyntaxStyle,
    SyntaxTheme, SyntaxWorkStats, analyze,
};
use rouge_theme::Rgba;
use std::{assert_matches, fmt::Write, num::NonZeroU16, ops::Range, ptr, sync::Arc};

#[test]
fn shares_upstream_runtime_with_ast_grep() -> TestResult {
    let source = "fn main() {}";
    let highlights = analyze("rust", source).highlights;
    assert!(!line(&highlights, 0)?.is_empty());
    let document = StrDoc::try_new(source, Rust)?;
    let ast = AstGrep::doc(document);
    let pattern = Pattern::try_new(source, Rust)?;
    let root = ast.root();
    let found = root
        .find(&pattern)
        .ok_or("ast-grep did not match Rust function")?;
    assert_eq!(found.text(), source);
    Ok(())
}

#[test]
fn complete_input_and_first_append_produce_identical_highlights() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let source = "/* open\nclosed */\nlet café = 1;\n";
    let document = fixture.highlight(source);
    let update = fixture.append(source)?;
    assert_eq!(fixture.stream.work_stats().full_parses, 1);
    assert_eq!(document.line_count(), 3);
    for index in 0..document.line_count() {
        assert_eq!(document.line(index), update.highlights.line(index));
    }
    fixture.assert_equivalent();
    Ok(())
}

#[test]
fn a_large_document_is_analyzed_in_one_parse() -> TestResult {
    let mut text = String::new();
    for index in 0..10_000 {
        writeln!(text, "fn value_{index}() -> usize {{ {index} }}")?;
    }
    let analysis = analyze("rust", &text);
    let work = analysis.work_stats();
    assert_eq!(work.full_parses, 1);
    assert_eq!(work.incremental_parses, 0);
    assert!(work.parser_input_bytes >= text.len());
    assert!(!line(&analysis.highlights, 9_000)?.is_empty());
    assert_eq!(analysis.symbols().definitions.len(), 10_000);
    Ok(())
}

#[test]
fn highlights_are_theme_independent_and_resolve_per_theme() -> TestResult {
    let source = "<script>const café = 1;</script>";
    let fixture = SyntaxBuilder::default().language("html").build();
    let highlights = fixture.highlight(source);
    let red = resolved(&highlights, &theme(Rgba::new(255, 0, 0, 255)));
    let blue = resolved(&highlights, &theme(Rgba::new(0, 0, 255, 255)));
    assert_ne!(red[0], blue[0]);
    assert!(red[0].as_ref().is_some_and(|spans| !spans.is_empty()));
    Ok(())
}

#[test]
fn aliases_resolve_to_identical_utf8_highlights() -> TestResult {
    let source = "let café = 1;\n";
    let alias = SyntaxBuilder::default()
        .language("rs")
        .build()
        .highlight(source);
    let canonical = SyntaxBuilder::default()
        .language("RUST")
        .build()
        .highlight(source);
    assert!(!line(&alias, 0)?.is_empty());
    assert!(
        line(&alias, 0)?
            .iter()
            .all(|span| source.is_char_boundary(span.range.start)
                && source.is_char_boundary(span.range.end))
    );
    assert_eq!(alias.line(0), canonical.line(0));
    Ok(())
}

#[test]
fn paths_and_shebangs_resolve_before_the_first_parse() -> TestResult {
    for (hint, source) in [
        ("src/lib.rs", "/* alpha\r\nbeta */\nlet café = 1;\n"),
        ("", "#!/usr/bin/env python3\nprint('hi')\n"),
        ("python", "print('hi')\n"),
    ] {
        let highlights = analyze(hint, source).highlights;
        assert_eq!(highlights.line_count(), source.lines().count());
        for (index, text) in source.lines().enumerate() {
            assert!(!line(&highlights, index)?.is_empty());
            assert!(
                line(&highlights, index)?
                    .iter()
                    .all(|span| span.range.end <= text.len())
            );
        }
    }
    Ok(())
}

#[test]
fn a_streamed_shebang_settles_the_language_once_its_line_completes() -> TestResult {
    let source = "#!/usr/bin/env python3\nprint('hi')\n#!/bin/zsh\n";
    let mut fixture = SyntaxBuilder::default().language("").build();
    for chunk in [
        "#!/usr/bin/env py",
        "thon3",
        "\nprint('hi')\n",
        "#!/bin/zsh\n",
    ] {
        fixture.append(chunk)?;
    }
    fixture.assert_equivalent();
    let expected = analyze("python", source).highlights;
    assert_eq!(line(fixture.stream.highlights(), 1)?, line(&expected, 1)?);
    assert_eq!(fixture.stream.work_stats().full_parses, 1);
    Ok(())
}

#[test]
fn stream_symbols_are_extracted_once_per_revision() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    fixture.append("fn first() {}\n")?;
    let before = fixture.stream.syntax();
    let again = fixture.stream.syntax();
    assert!(ptr::eq(before.symbols(), again.symbols()));
    assert_eq!(
        *before.symbols(),
        *analyze("rust", "fn first() {}\n").symbols()
    );
    fixture.append("fn second() {}\n")?;
    let after = fixture.stream.syntax();
    assert!(!ptr::eq(before.symbols(), after.symbols()));
    assert_eq!(
        *after.symbols(),
        *analyze("rust", fixture.stream.source()).symbols()
    );
    Ok(())
}

#[test]
fn unknown_language_is_plain_text_without_parsing() -> TestResult {
    let analysis = analyze("binary.zzz", "abc\n\n");
    assert_eq!(analysis.highlights.line_count(), 2);
    assert!(line(&analysis.highlights, 0)?.is_empty());
    assert!(line(&analysis.highlights, 1)?.is_empty());
    assert_eq!(analysis.work_stats().parses(), 0);
    assert_eq!(**analysis.symbols(), SymbolTags::default());
    Ok(())
}

#[test]
fn input_limits_reject_oversized_sources() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let accepted = fixture.append("let café=1;")?;
    assert_matches!(
        fixture.append(&"x".repeat(MAX_SOURCE_BYTES)),
        Err(SyntaxError::InputLimit { limit: MAX_SOURCE_BYTES, attempted }) if attempted == MAX_SOURCE_BYTES + 12
    );
    assert_eq!(fixture.stream.revision(), accepted.revision);
    let rejected = analyze("rust", &"x".repeat(MAX_SOURCE_BYTES + 1));
    assert_eq!(rejected.work_stats(), SyntaxWorkStats::default());
    assert_eq!(rejected.highlights.line_count(), 0);
    Ok(())
}

#[test]
fn invalid_edits_are_rejected_before_any_change() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let accepted = fixture.append("let café = 1;\nlet b = 2;\n")?;
    let work = fixture.stream.work_stats();
    for batch in [
        vec![(0..40, "x")],
        vec![(Range { start: 5, end: 3 }, "x")],
        vec![(8..9, "x")],
        vec![(2..6, "x"), (5..9, "y")],
        vec![(10..12, "x"), (0..2, "y")],
        vec![(0..1, "x"), (40..40, "y")],
    ] {
        let rejected = batch.last().ok_or("empty batch")?.0.clone();
        assert_matches!(
            fixture.edit(batch),
            Err(SyntaxError::InvalidEdit { range, length: 26 }) if range == rejected
        );
        assert_eq!(fixture.stream.source(), "let café = 1;\nlet b = 2;\n");
        assert_eq!(fixture.stream.revision(), accepted.revision);
        assert!(Arc::ptr_eq(
            fixture.stream.highlights(),
            &accepted.highlights
        ));
        assert_eq!(fixture.stream.work_stats(), work);
    }
    Ok(())
}

#[test]
fn edit_input_limits_count_removed_bytes() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let accepted = fixture.append("let café=1;")?;
    let work = fixture.stream.work_stats();
    assert_matches!(
        fixture.edit([(0..4, "x".repeat(MAX_SOURCE_BYTES).as_str())]),
        Err(SyntaxError::InputLimit { limit: MAX_SOURCE_BYTES, attempted }) if attempted == MAX_SOURCE_BYTES + 8
    );
    assert_eq!(fixture.stream.source(), "let café=1;");
    assert_eq!(fixture.stream.revision(), accepted.revision);
    assert_eq!(fixture.stream.work_stats(), work);
    Ok(())
}

#[test]
fn empty_and_no_op_batches_do_no_work() -> TestResult {
    let mut fixture = SyntaxBuilder::default().build();
    let accepted = fixture.append("let café = 1;\n")?;
    let work = fixture.stream.work_stats();
    for batch in [
        vec![],
        vec![(3..3, "")],
        vec![(0..3, "let"), (4..9, "café")],
    ] {
        let update = fixture.edit(batch)?;
        assert_eq!(update.base_revision, update.revision);
        assert_eq!(update.changed_lines, 1..1);
        assert!(Arc::ptr_eq(&update.highlights, &accepted.highlights));
        assert_eq!(fixture.stream.work_stats(), work);
    }
    Ok(())
}

#[test]
fn supported_languages_use_the_same_document_engine() -> TestResult {
    for (language, source) in [
        ("rust", "fn main() {}"),
        ("js", "const x = true;"),
        ("jsx", "const view = <Panel title=\"Hi\" />;"),
        ("typescript", "const x: number = 1;"),
        ("tsx", "const view = <Panel />;"),
        ("py", "def f(): return 1"),
        ("sh", "echo hi"),
        ("c", "int main(void) {}"),
        ("cpp", "class C {};"),
        ("go", "package main"),
        ("json", "{\"x\": true}"),
        ("jsonc", "{\"x\": true /* comment */}"),
        ("toml", "x = 1"),
        ("just", "greet name:\n\techo {{ name }}\n"),
        ("yml", "x: true"),
        ("html", "<b>x</b>"),
        ("css", "b { color: red; }"),
        ("md", "# Heading"),
    ] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        fixture.append(source)?;
        assert!(
            !line(fixture.stream.highlights(), 0)?.is_empty(),
            "{language}"
        );
        fixture.assert_equivalent();
    }
    Ok(())
}

#[test]
fn injections_highlight_embedded_languages() -> TestResult {
    for (language, source, index) in [
        (
            "html",
            "<p>café</p><script>const π = 3.14;</script><style>b{color:red}</style>",
            0,
        ),
        ("markdown", "# Title\n\n```rust\nfn main() {}\n```\n", 3),
    ] {
        let mut fixture = SyntaxBuilder::default().language(language).build();
        fixture.append(source)?;
        assert!(!line(fixture.stream.highlights(), index)?.is_empty());
        fixture.assert_equivalent();
    }
    Ok(())
}

#[test]
fn clipped_lines_keep_only_spans_that_end_within_the_length() -> TestResult {
    let highlights = analyze("rust", "fn main() { let value = 1; }").highlights;
    let full = line(&highlights, 0)?;
    let ends: Vec<usize> = full.iter().map(|span| span.range.end).collect();
    let cut = *ends.get(1).ok_or("two spans")?;
    let clipped = full.clipped(cut + 1);
    assert_eq!(
        clipped.len(),
        ends.iter().filter(|&&end| end <= cut + 1).count()
    );
    assert!(clipped.iter().all(|span| span.range.end <= cut + 1));
    assert_eq!(full.clipped(usize::MAX), full);
    assert!(full.clipped(0).is_empty());
    Ok(())
}

#[derive(Clone)]
struct Rust;

impl Language for Rust {
    fn kind_to_id(&self, kind: &str) -> u16 {
        self.get_ts_language().id_for_node_kind(kind, true)
    }

    fn field_to_id(&self, field: &str) -> Option<u16> {
        self.get_ts_language()
            .field_id_for_name(field)
            .map(NonZeroU16::get)
    }

    fn build_pattern(&self, builder: &PatternBuilder) -> Result<Pattern, PatternError> {
        builder.build(|source| StrDoc::try_new(source, self.clone()))
    }
}

impl LanguageExt for Rust {
    fn get_ts_language(&self) -> TSLanguage {
        lang_rust::language().into()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct HighlightSpan {
    range: Range<usize>,
    foreground: Rgba,
    font_style: FontStyle,
}

fn resolved(
    highlights: &DocumentHighlights,
    theme: &SyntaxTheme,
) -> Vec<Option<Vec<HighlightSpan>>> {
    (0..highlights.line_count())
        .map(|index| {
            highlights.line(index).map(|spans| {
                let mut styled: Vec<HighlightSpan> = Vec::new();
                for span in spans.iter() {
                    let Some(style) = theme.highlight(span.highlight) else {
                        continue;
                    };
                    match styled.last_mut() {
                        Some(last)
                            if last.range.end == span.range.start
                                && last.foreground == style.foreground
                                && last.font_style == style.font_style =>
                        {
                            last.range.end = span.range.end;
                        }
                        _ => styled.push(HighlightSpan {
                            range: span.range.clone(),
                            foreground: style.foreground,
                            font_style: style.font_style,
                        }),
                    }
                }
                styled
            })
        })
        .collect()
}

fn theme(foreground: Rgba) -> SyntaxTheme {
    let style = SyntaxStyle {
        foreground,
        font_style: FontStyle::default(),
    };
    SyntaxTheme::new(
        &["keyword", "variable", "number", "tag"]
            .into_iter()
            .map(|name| (name.to_owned(), style))
            .collect(),
    )
}
