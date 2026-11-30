use crate::{HighlightId, HighlightSpan};
use crate::{
    SyntaxError,
    incremental::{EditContext, IncrementalDocument, SyntaxWorkStats, TextEdit, grammar},
    language::{LanguageId, resolve_hint, shebang_id},
    spans::Flattener,
    symbols::SymbolTags,
};
use std::{
    fmt, iter, mem,
    ops::Range,
    sync::{Arc, OnceLock},
};
use tree_sitter::Tree;

pub const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
const MAX_INJECTION_DEPTH: usize = 3;
const MAX_CHUNK_LINES: usize = 256;
const MIN_CHUNK_LINES: usize = MAX_CHUNK_LINES / 4;
const MAX_SEPARATE_EDITS: usize = 16;

#[derive(Debug, Clone, Default)]
pub struct SourceSyntax {
    pub highlights: Arc<DocumentHighlights>,
    symbols: Arc<Symbols>,
    work: SyntaxWorkStats,
}

impl SourceSyntax {
    #[must_use]
    pub fn new(highlights: Arc<DocumentHighlights>) -> Self {
        Self {
            highlights,
            symbols: Arc::default(),
            work: SyntaxWorkStats::default(),
        }
    }

    #[must_use]
    pub const fn work_stats(&self) -> SyntaxWorkStats {
        self.work
    }

    #[must_use]
    pub fn symbols(&self) -> &Arc<SymbolTags> {
        self.symbols.tags.get_or_init(|| {
            Arc::new(
                self.symbols
                    .source
                    .as_ref()
                    .and_then(|source| {
                        let grammar = grammar(source.language)?;
                        Some(grammar.tags()?.extract(&source.tree, &source.text))
                    })
                    .unwrap_or_default(),
            )
        })
    }
}

#[derive(Default)]
struct Symbols {
    tags: OnceLock<Arc<SymbolTags>>,
    source: Option<TaggedSource>,
}

struct TaggedSource {
    tree: Tree,
    language: LanguageId,
    text: Arc<str>,
}

impl fmt::Debug for Symbols {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Symbols")
            .field("tags", &self.tags.get())
            .finish_non_exhaustive()
    }
}

#[must_use]
pub fn analyze(language: &str, source: &str) -> SourceSyntax {
    let mut stream = SyntaxStream::new(language);
    let _rejected = stream.append(source);
    stream.syntax()
}

#[derive(Debug, Clone, Default)]
pub struct SyntaxStream {
    hint: Option<LanguageId>,
    source: String,
    revision: u64,
    highlights: Arc<DocumentHighlights>,
    symbols: OnceLock<Arc<Symbols>>,
    document: Option<IncrementalDocument>,
    language: Option<LanguageId>,
    line_starts: Vec<usize>,
    work: SyntaxWorkStats,
    flattener: Flattener,
}

#[derive(Debug, Clone)]
pub struct SyntaxStreamUpdate {
    pub base_revision: u64,
    pub revision: u64,
    pub changed_lines: Range<usize>,
    pub highlights: Arc<DocumentHighlights>,
}

impl SyntaxStream {
    #[must_use]
    pub fn new(language: &str) -> Self {
        let hint = resolve_hint(language);
        Self {
            hint,
            language: hint,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn highlights(&self) -> &Arc<DocumentHighlights> {
        &self.highlights
    }

    #[must_use]
    pub const fn work_stats(&self) -> SyntaxWorkStats {
        self.work
    }

    #[must_use]
    pub fn syntax(&self) -> SourceSyntax {
        let symbols = self.symbols.get_or_init(|| {
            let source = self.document.as_ref().and_then(|document| {
                document.grammar().tags()?;
                Some(TaggedSource {
                    tree: document.tree()?.clone(),
                    language: self.language?,
                    text: Arc::from(self.source.as_str()),
                })
            });
            Arc::new(Symbols {
                tags: OnceLock::new(),
                source,
            })
        });
        SourceSyntax {
            highlights: Arc::clone(&self.highlights),
            symbols: Arc::clone(symbols),
            work: self.work,
        }
    }

    pub fn append(&mut self, text: &str) -> Result<SyntaxStreamUpdate, SyntaxError> {
        let end = self.source.len();
        self.edit([(end..end, text)])
    }

    pub fn edit<T: AsRef<str>>(
        &mut self,
        edits: impl IntoIterator<Item = (Range<usize>, T)>,
    ) -> Result<SyntaxStreamUpdate, SyntaxError> {
        let base_revision = self.revision;
        let owned: Vec<(Range<usize>, T)> = edits.into_iter().collect();
        let mut edits: Vec<(Range<usize>, &str)> = owned
            .iter()
            .map(|(range, text)| (range.clone(), text.as_ref()))
            .collect();
        self.validate(&edits)?;
        edits.retain(|(range, text)| self.source[range.clone()] != **text);
        if edits.is_empty() {
            let end = self.highlights.line_count();
            return Ok(SyntaxStreamUpdate {
                base_revision,
                revision: self.revision,
                changed_lines: end..end,
                highlights: Arc::clone(&self.highlights),
            });
        }
        let merged;
        if edits.len() > MAX_SEPARATE_EDITS {
            merged = self.merge(&edits);
            edits = vec![(merged.0.clone(), merged.1.as_str())];
        }
        self.symbols = OnceLock::new();
        if self.line_starts.is_empty() {
            self.line_starts.push(0);
        }
        let saved = (Arc::clone(&self.highlights), self.language);
        let mut applied = Vec::with_capacity(edits.len());
        let mut work = SyntaxWorkStats::default();
        let mut changed: Option<Range<usize>> = None;
        let outcome = edits.iter().rev().try_for_each(|(range, text)| {
            let lines = self.line_starts.len();
            let edited =
                line_of(&self.line_starts, range.start)..line_of(&self.line_starts, range.end);
            let removed = self.source[range.clone()].to_owned();
            let replaced = self.replace(range.start, &removed, text, &mut work);
            applied.push((range.start..range.start + text.len(), removed));
            let step = replaced?;
            let shift = LineShift {
                edited,
                before: lines,
                after: self.line_starts.len(),
            };
            changed = Some(
                changed
                    .take()
                    .map_or(step.clone(), |later| shift.union(step, later)),
            );
            Ok(())
        });
        self.work = self.work + work;
        if let Err(error) = outcome {
            self.restore(applied, saved);
            return Err(error);
        }
        self.revision = self.revision.wrapping_add(1);
        let end = self.highlights.line_count();
        Ok(SyntaxStreamUpdate {
            base_revision,
            revision: self.revision,
            changed_lines: changed.unwrap_or(end..end),
            highlights: Arc::clone(&self.highlights),
        })
    }

    fn validate(&self, edits: &[(Range<usize>, &str)]) -> Result<(), SyntaxError> {
        let length = self.source.len();
        let mut previous_end = 0;
        let mut attempted = length;
        for (range, text) in edits {
            if range.start < previous_end
                || range.start > range.end
                || range.end > length
                || !self.source.is_char_boundary(range.start)
                || !self.source.is_char_boundary(range.end)
            {
                return Err(SyntaxError::InvalidEdit {
                    range: range.clone(),
                    length,
                });
            }
            previous_end = range.end;
            attempted = (attempted - range.len()).saturating_add(text.len());
        }
        if attempted > MAX_SOURCE_BYTES {
            return Err(SyntaxError::InputLimit {
                limit: MAX_SOURCE_BYTES,
                attempted,
            });
        }
        Ok(())
    }

    fn merge(&self, edits: &[(Range<usize>, &str)]) -> (Range<usize>, String) {
        let (first, last) = (edits[0].0.start, edits[edits.len() - 1].0.end);
        let mut cursor = first;
        let mut text = String::new();
        for (range, inserted) in edits {
            text.push_str(&self.source[cursor..range.start]);
            text.push_str(inserted);
            cursor = range.end;
        }
        (first..last, text)
    }

    fn restore(
        &mut self,
        applied: Vec<(Range<usize>, String)>,
        (highlights, language): (Arc<DocumentHighlights>, Option<LanguageId>),
    ) {
        for (range, removed) in applied.into_iter().rev() {
            self.source.replace_range(range, &removed);
        }
        let breaks = self.source.match_indices('\n').map(|(at, _)| at + 1);
        self.line_starts = iter::once(0).chain(breaks).collect();
        (self.highlights, self.language) = (highlights, language);
        self.document = None;
    }

    fn replace(
        &mut self,
        start: usize,
        removed: &str,
        text: &str,
        work: &mut SyntaxWorkStats,
    ) -> Result<Range<usize>, SyntaxError> {
        let first_line_end = self
            .line_starts
            .get(1)
            .map_or(self.source.len(), |&next| next - 1);
        let reresolve = self.hint.is_none() && start <= first_line_end;
        let edit = TextEdit::new(start, removed, text.len());
        self.source.replace_range(start..edit.old_end(), text);
        let kept = self.line_starts.partition_point(|&line| line <= start);
        let resumed = self
            .line_starts
            .partition_point(|&line| line <= edit.old_end());
        let after = self.line_starts.len() - resumed;
        let breaks = text.match_indices('\n').map(|(at, _)| start + at + 1);
        self.line_starts.splice(kept..resumed, breaks);
        let moved = self.line_starts.len() - after;
        for line in &mut self.line_starts[moved..] {
            *line = *line + edit.new_len - edit.old_len;
        }
        let window = self.parse(&edit, reresolve, work)?;
        Ok(self.project(window, kept - 1..moved, resumed - kept, work))
    }

    fn parse(
        &mut self,
        edit: &TextEdit,
        reresolve: bool,
        work: &mut SyntaxWorkStats,
    ) -> Result<Range<usize>, SyntaxError> {
        let mut window = edit.start..edit.new_end();
        if reresolve {
            let resolved = shebang_id(&self.source);
            if resolved != self.language {
                self.document = None;
                self.language = resolved;
                window = 0..self.source.len();
            }
        }
        let Some(language) = self.language else {
            return Ok(window);
        };
        let document = match &mut self.document {
            Some(document) => document,
            slot => slot.insert(IncrementalDocument::new(language).ok_or_else(|| {
                SyntaxError::MissingGrammar {
                    language: language.name().to_owned(),
                }
            })?),
        };
        document.edit(
            &self.source,
            Some(edit),
            0,
            MAX_INJECTION_DEPTH,
            &mut EditContext {
                stats: work,
                line_starts: &self.line_starts,
            },
        )
    }

    fn project(
        &mut self,
        window: Range<usize>,
        band: Range<usize>,
        removed: usize,
        work: &mut SyntaxWorkStats,
    ) -> Range<usize> {
        let source = self.source.as_str();
        let line_starts = self.line_starts.as_slice();
        let count = line_starts.partition_point(|&start| start < source.len());
        let (first, last) = (band.start, band.end - 1);
        let old_line = |line: usize| line + first + removed - last;
        let dirty = line_of(line_starts, window.start).min(first)
            ..line_of(line_starts, window.end).max(last) + 1;
        let previous = Arc::clone(&self.highlights);
        let old_count = previous.line_count();
        let kept = dirty.start.min(old_count);
        let resumed = old_line(dirty.end).min(old_count).max(kept);
        let mut lines_out = HighlightsBuilder::default();
        lines_out.reuse(&previous, 0..kept);
        let split = (last + usize::from(last == first)).min(count);
        let mut changed = (last - first != removed).then_some(split..split);
        let lines = dirty.start.min(count)..dirty.end.min(count);
        if !lines.is_empty() {
            let from = line_starts[lines.start];
            let to = line_starts.get(lines.end).copied().unwrap_or(source.len());
            if let Some(document) = &self.document {
                document.spans_in(from..to, 0, &mut self.flattener.raw);
            }
            let spans = self.flattener.flatten(source);
            work.projected_bytes += to - from;
            let mut first_span = 0;
            for line in lines {
                let from = line_starts[line];
                let mut to = line_starts.get(line + 1).copied().unwrap_or(source.len());
                if to > from && source.as_bytes()[to - 1] == b'\n' {
                    to -= 1;
                }
                if to > from && source.as_bytes()[to - 1] == b'\r' {
                    to -= 1;
                }
                while spans
                    .get(first_span)
                    .is_some_and(|span| span.range.end <= from)
                {
                    first_span += 1;
                }
                let projected = spans[first_span..]
                    .iter()
                    .take_while(|span| span.range.start < to)
                    .filter_map(|span| {
                        let start = span.range.start.max(from);
                        let end = span.range.end.min(to);
                        (start < end)
                            .then(|| (relative(start - from), relative(end - from), span.highlight))
                    });
                let old = match line {
                    line if line <= first => Some(line),
                    line if line > last || (line == last && removed > 0) => Some(old_line(line)),
                    _ => None,
                };
                work.projected_lines += 1;
                if lines_out.push_line(projected, old.and_then(|old| previous.line(old))) {
                    work.reused_lines += 1;
                } else {
                    let changed = changed.get_or_insert(line..line);
                    *changed = changed.start.min(line)..changed.end.max(line + 1);
                }
            }
        }
        lines_out.reuse(&previous, resumed..old_count);
        work.reused_lines += kept + old_count - resumed;
        self.highlights = Arc::new(lines_out.finish());
        changed.unwrap_or(split..split)
    }
}

struct LineShift {
    edited: Range<usize>,
    before: usize,
    after: usize,
}

impl LineShift {
    fn union(&self, step: Range<usize>, later: Range<usize>) -> Range<usize> {
        let Range {
            start: top,
            end: pivot,
        } = self.edited;
        let shift = |line: usize| line + self.after - self.before;
        let start = if later.start > pivot {
            shift(later.start)
        } else {
            later.start.min(top)
        };
        let end = if later.end > top {
            shift(later.end.max(pivot + 1))
        } else {
            later.end
        };
        step.start.min(start)..step.end.max(end)
    }
}

fn line_of(line_starts: &[usize], offset: usize) -> usize {
    line_starts.partition_point(|&start| start <= offset) - 1
}

fn relative(offset: usize) -> u32 {
    u32::try_from(offset).expect("source limit fits u32")
}

#[derive(Debug, Clone, Default)]
pub struct DocumentHighlights {
    chunks: Vec<Arc<HighlightChunk>>,
    ends: Vec<usize>,
}

impl DocumentHighlights {
    #[must_use]
    pub fn line(&self, index: usize) -> Option<HighlightLine<'_>> {
        (index < self.line_count()).then(|| self.chunk_line(index))
    }

    #[must_use]
    pub const fn line_count(&self) -> usize {
        match self.ends.as_slice().last() {
            Some(&end) => end,
            None => 0,
        }
    }

    pub fn lines(&self) -> impl ExactSizeIterator<Item = HighlightLine<'_>> {
        (0..self.line_count()).map(|index| self.chunk_line(index))
    }

    fn push(&mut self, chunk: Arc<HighlightChunk>) {
        self.ends.push(self.line_count() + chunk.line_count());
        self.chunks.push(chunk);
    }

    fn chunk_start(&self, chunk: usize) -> usize {
        chunk
            .checked_sub(1)
            .map_or(0, |previous| self.ends[previous])
    }

    fn chunk_line(&self, index: usize) -> HighlightLine<'_> {
        let chunk = self.ends.partition_point(|&end| end <= index);
        self.chunks[chunk].line(index - self.chunk_start(chunk))
    }
}

#[derive(Debug, Clone, Default)]
struct HighlightChunk {
    line_ends: Vec<u32>,
    spans: Vec<(u32, u32, HighlightId)>,
}

impl HighlightChunk {
    fn line(&self, index: usize) -> HighlightLine<'_> {
        let from = index
            .checked_sub(1)
            .map_or(0, |previous| self.line_ends[previous] as usize);
        let to = self.line_ends[index] as usize;
        HighlightLine {
            spans: &self.spans[from..to],
        }
    }

    const fn line_count(&self) -> usize {
        self.line_ends.len()
    }
}

#[derive(Default)]
struct HighlightsBuilder {
    highlights: DocumentHighlights,
    tail: HighlightChunk,
}

impl HighlightsBuilder {
    fn push_line(
        &mut self,
        spans: impl Iterator<Item = (u32, u32, HighlightId)>,
        previous: Option<HighlightLine<'_>>,
    ) -> bool {
        let tail = &mut self.tail;
        tail.spans.extend(spans);
        tail.line_ends
            .push(u32::try_from(tail.spans.len()).expect("chunk spans fit u32"));
        let unchanged = previous == Some(tail.line(tail.line_count() - 1));
        if tail.line_count() == MAX_CHUNK_LINES {
            self.flush();
        }
        unchanged
    }

    fn reuse(&mut self, previous: &DocumentHighlights, lines: Range<usize>) {
        let mut line = lines.start;
        while line < lines.end {
            let index = previous.ends.partition_point(|&end| end <= line);
            let start = previous.chunk_start(index);
            let end = previous.ends[index].min(lines.end);
            let chunk = &previous.chunks[index];
            let tail = self.tail.line_count();
            if line == start
                && end == previous.ends[index]
                && chunk.line_count() >= MIN_CHUNK_LINES
                && (tail == 0 || tail >= MIN_CHUNK_LINES)
            {
                self.flush();
                self.highlights.push(Arc::clone(chunk));
            } else {
                for local in line - start..end - start {
                    self.push_line(chunk.line(local).spans.iter().copied(), None);
                }
            }
            line = end;
        }
    }

    fn flush(&mut self) {
        if self.tail.line_count() == 0 {
            return;
        }
        self.highlights.push(Arc::new(mem::take(&mut self.tail)));
    }

    fn finish(mut self) -> DocumentHighlights {
        self.flush();
        self.highlights
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct HighlightLine<'a> {
    spans: &'a [(u32, u32, HighlightId)],
}

impl<'a> HighlightLine<'a> {
    #[must_use]
    pub const fn len(&self) -> usize {
        self.spans.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    #[must_use]
    pub fn clipped(self, len: usize) -> Self {
        let kept = self
            .spans
            .partition_point(|&(_, end, _)| end as usize <= len);
        Self {
            spans: &self.spans[..kept],
        }
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = HighlightSpan> + use<'a> {
        self.spans
            .iter()
            .map(|&(start, end, highlight)| HighlightSpan {
                range: start as usize..end as usize,
                highlight,
            })
    }
}

impl fmt::Debug for HighlightLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
