# rouge-syntax

Reusable syntax highlighting via Tree-sitter and Arborium. Native and browser WASM builds use the same parser runtime.

`SyntaxStream::edit` is the one way to change a stream: it applies a batch of
`(range, text)` replacements, the shape of an editor document's edit list. Ranges are
byte ranges of the source before the batch, sorted, non-overlapping and on UTF-8
character boundaries. `SyntaxStream::append` is a single insertion at the end: it
accepts exact UTF-8 text, including partial lines, without adding
newlines. Complete input is simply the first append: `analyze` parses a
complete source in one append and keeps the tree, so `SourceSyntax::symbols`
extracts symbol tags from it on first access: highlights and symbols never cost two
parses, and a source whose symbols are never read never runs the tags query. It exposes `DocumentHighlights`, whose
`line` returns a borrowed `HighlightLine` of byte spans; there are no separate
source-span or line-sequence highlighting engines. Nothing is cached here: the owner of an
immutable source holds a `SyntaxCell` beside it that analyzes it on first use and
is shared by every clone of its owner, so syntax lives exactly as long as the source.

Highlight spans carry a theme-independent `HighlightId`. Renderers resolve it with
`SyntaxTheme::highlight`, an indexed lookup, so a theme change restyles retained
highlights without reparsing. Grammars and queries are compiled once per process
and shared by every stream.

`SyntaxStream` retains its complete source and Tree-sitter context. Each replacement
edits the previous tree, reparses incrementally, and re-queries one window: the edited
range, Tree-sitter's changed ranges, and the tokens and captures touching them,
widened until no capture crosses its edge. Captures and injections outside the window
are kept, shifted by the edit's byte delta, and only the window's lines are projected
again. A batch of more than 16 replacements is applied as one replacement covering
them all, so it costs one reparse. Highlights are stored as line-relative span arrays
in chunks of 64 to 256 lines, so every chunk an edit does not touch is shared with the
previous update. `SyntaxStreamUpdate::changed_lines` is the range of lines, in the new
numbering, that were inserted or whose highlights changed: lines before it keep their
highlights, and lines after it keep theirs shifted by the change in line count.
Injected languages retain separate trees, with a three-level injection limit: an
injection outside the window is reused at its shifted offset, an edit inside one
becomes an incremental edit of its tree, and one whose bounds moved in other ways is
rebuilt. Non-local queries re-query the whole document, and retroactive syntax changes
can restyle distant lines. Tree-sitter's incremental reparse can recover from invalid
text differently from a fresh parse, so for such text a stream's highlights follow its
own tree rather than `analyze` of the same source.

Empty updates, and batches whose replacements all equal the text they replace, do
no parsing or highlighting. Cloned streams can be edited independently.
Unknown-language streams reuse unchanged line projections without parsing. A stream
without a language hint detects a shebang from its first line whenever an edit
touches that line; when the detected language changes, the stream rebuilds.

`MAX_SOURCE_BYTES` bounds each source.

`SyntaxStream::work_stats()` reports cumulative parser callback bytes, query range
bytes, full/incremental parse counts, projected bytes/lines, reused lines, and
structural nodes compared while refining error-wrapper invalidation.
Each `SourceSyntax` carries the counters of the stream that produced it
(`SourceSyntax::work_stats`), including injected languages, so a host measures its
renderer work by summing the analyses it owns.
Query range bytes count each range submitted to each highlight/injection query,
not a claim about Tree-sitter's internal node visits. Query and projection work
stays proportional to the edit and the constructs it touches, even inside long open
constructs; `projected_lines` and `reused_lines` show how many lines were projected
again and how many kept their highlights. When a parser only changes an unqueried root
error wrapper, unchanged leading and trailing child subtrees narrow the changed
range; their comparison work is reported in `compared_nodes`.
Non-local queries re-query the whole document. Tree-sitter itself may still
re-lex large regions for invalid text or indentation-sensitive grammars, which
`parser_input_bytes` reports. Tree-sitter is handed the source in chunks of up
to 16 KiB, so the counter is an upper bound on what it actually read.

Edit ranges and input limits (against the length after the batch) are checked
before changing source, highlights, revisions, or work counters.
`SyntaxStream::edit` reports invalid edits, input limits, missing grammars (including
bundled queries that fail to compile), language setup, and missing parse results;
`analyze` leaves rejected or unknown sources plain. On parser failure, source and
published highlights remain unchanged, and the next attempt rebuilds the discarded
parser state.

## Example

```rust
use rouge_syntax::{SyntaxError, SyntaxStream, SyntaxTheme, analyze};

fn example() -> Result<(), SyntaxError> {
    let mut stream = SyntaxStream::new("rust");
    let update = stream.append("/* open\nclosed */")?;
    assert_eq!(update.highlights.line_count(), 2);
    assert_eq!(update.changed_lines, 0..2);
    let update = stream.edit([(0..2, ""), (17..17, " */\nfn main() {}")])?;
    assert_eq!(stream.source(), " open\nclosed */ */\nfn main() {}");
    assert_eq!(update.highlights.line_count(), 3);

    let source = analyze("rust", "fn main() {}\n");
    assert_eq!(source.highlights.line_count(), 1);
    assert_eq!(source.symbols().definitions[0].name, "main");
    let theme = SyntaxTheme::default();
    let styled = source.highlights.line(0).unwrap_or_default().iter().filter_map(|span| theme.highlight(span.highlight));
    assert!(styled.count() > 0);
    Ok(())
}
```
