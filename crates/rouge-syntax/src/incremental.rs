use crate::HighlightId;
use crate::{
    SyntaxError,
    language::{LANGUAGES, Language, LanguageId, resolve_hint, shebang_id},
    spans::{Injection, Span},
    symbols::TagsGrammar,
};
use arborium_theme::tag_for_capture;
cfg_select! {
    target_arch = "wasm32" => {
        use std::rc::Rc as SharedGrammar;
    }
    _ => {
        use std::sync::Arc as SharedGrammar;
    }
}
use std::{
    borrow::Cow,
    collections::HashSet,
    convert::Infallible,
    fmt, mem,
    ops::{Add, Range},
    sync::OnceLock,
};
use tree_sitter::{
    InputEdit, Language as TreeLanguage, Node, Parser, Point, Query, QueryCursor,
    StreamingIterator, Tree,
};

const PARSER_CHUNK_BYTES: usize = 16 << 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyntaxWorkStats {
    pub parser_input_bytes: usize,
    pub queried_bytes: usize,
    pub full_parses: usize,
    pub incremental_parses: usize,
    pub projected_bytes: usize,
    pub projected_lines: usize,
    pub reused_lines: usize,
    pub compared_nodes: usize,
}

impl SyntaxWorkStats {
    #[must_use]
    pub const fn parses(&self) -> usize {
        self.full_parses + self.incremental_parses
    }
}

impl Add for SyntaxWorkStats {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            parser_input_bytes: self.parser_input_bytes + other.parser_input_bytes,
            queried_bytes: self.queried_bytes + other.queried_bytes,
            full_parses: self.full_parses + other.full_parses,
            incremental_parses: self.incremental_parses + other.incremental_parses,
            projected_bytes: self.projected_bytes + other.projected_bytes,
            projected_lines: self.projected_lines + other.projected_lines,
            reused_lines: self.reused_lines + other.reused_lines,
            compared_nodes: self.compared_nodes + other.compared_nodes,
        }
    }
}

type Compiled = OnceLock<Option<SharedGrammar<Grammar>>>;

cfg_select! {
    target_arch = "wasm32" => {
        fn with_registry<T>(read: impl FnOnce(&[Compiled]) -> T) -> T {
            thread_local! {
                static REGISTRY: [Compiled; LANGUAGES.len()] = const { [const { OnceLock::new() }; LANGUAGES.len()] };
            }
            REGISTRY.with(|registry| read(registry))
        }
    }
    _ => {
        fn with_registry<T>(read: impl FnOnce(&[Compiled]) -> T) -> T {
            static REGISTRY: [Compiled; LANGUAGES.len()] = [const { OnceLock::new() }; LANGUAGES.len()];
            read(&REGISTRY)
        }
    }
}

pub(crate) fn grammar(language: LanguageId) -> Option<SharedGrammar<Grammar>> {
    with_registry(|registry| {
        registry[language.index()]
            .get_or_init(|| compile(language.language()))
            .clone()
    })
}

fn compile(&Language { name, spec, .. }: &Language) -> Option<SharedGrammar<Grammar>> {
    let (language, highlights, injections) = spec();
    let highlights = if name == "solidity" {
        Cow::Owned(highlights.replace(
            "(struct_expression type: ((expression (identifier)) @type .))",
            "(struct_expression type: (expression (identifier)) @type .)",
        ))
    } else {
        Cow::Borrowed(highlights)
    };
    let query_words: HashSet<Box<str>> = [highlights.as_ref(), injections]
        .into_iter()
        .flat_map(query_words)
        .map(String::into_boxed_str)
        .collect();
    let queried_kinds = (0..language.node_kind_count())
        .map(|_| OnceLock::new())
        .collect();
    let highlights = Query::new(&language, &highlights).ok()?;
    let injections = Query::new(&language, injections).ok()?;
    let tags = TagsGrammar::new(name, &language).ok()?;
    let non_local = [&highlights, &injections]
        .into_iter()
        .any(|query| (0..query.pattern_count()).any(|index| query.is_pattern_non_local(index)));
    let captures = highlights
        .capture_names()
        .iter()
        .map(|name| CaptureRole::of(name))
        .collect();
    let error_window = !non_local && !query_words.contains("ERROR") && !query_words.contains("_");
    Some(SharedGrammar::new(Grammar {
        language,
        highlights,
        captures,
        injections,
        non_local,
        error_window,
        query_words,
        queried_kinds,
        tags,
    }))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TextEdit {
    pub start: usize,
    pub old_len: usize,
    pub new_len: usize,
    pub removed: Point,
}

impl TextEdit {
    pub(crate) fn new(start: usize, removed: &str, new_len: usize) -> Self {
        let rows = removed.bytes().filter(|&byte| byte == b'\n').count();
        let column = removed
            .rfind('\n')
            .map_or(removed.len(), |last| removed.len() - last - 1);
        Self {
            start,
            old_len: removed.len(),
            new_len,
            removed: Point::new(rows, column),
        }
    }

    pub(crate) const fn old_end(&self) -> usize {
        self.start + self.old_len
    }

    pub(crate) const fn new_end(&self) -> usize {
        self.start + self.new_len
    }

    const fn old_range(&self, new: &Range<usize>) -> Range<usize> {
        new.start..new.end + self.old_len - self.new_len
    }

    const fn new_range(&self, old: &Range<usize>) -> Range<usize> {
        old.start..old.end + self.new_len - self.old_len
    }
}

pub(crate) struct EditContext<'a> {
    pub stats: &'a mut SyntaxWorkStats,
    pub line_starts: &'a [usize],
}

pub(crate) struct IncrementalDocument {
    parser: Option<Parser>,
    tree: Option<Tree>,
    grammar: SharedGrammar<Grammar>,
    length: usize,
    captures: Located<Span>,
    injections: Located<InjectedDocument>,
}

struct Region {
    old: Range<usize>,
    new: Range<usize>,
    captures: Vec<Span>,
    injections: Vec<Injection>,
}

impl IncrementalDocument {
    /// Creates an empty document, or `None` when no grammar is bundled.
    pub(crate) fn new(language: LanguageId) -> Option<Self> {
        grammar(language).map(|grammar| Self {
            parser: None,
            tree: None,
            grammar,
            length: 0,
            captures: Located::default(),
            injections: Located::default(),
        })
    }

    pub(crate) const fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    pub(crate) fn grammar(&self) -> &Grammar {
        &self.grammar
    }

    pub(crate) fn edit(
        &mut self,
        source: &str,
        edit: Option<&TextEdit>,
        base: usize,
        depth: usize,
        cx: &mut EditContext<'_>,
    ) -> Result<Range<usize>, SyntaxError> {
        if self.tree.is_some() && edit.is_none_or(|edit| edit.old_len + edit.new_len == 0) {
            return Ok(0..0);
        }
        let edit = edit.filter(|_| self.tree.is_some());
        let tree = self.parse_tree(source, edit, base, cx)?;
        let mut region = self.region(&tree, source, edit, cx.stats);
        self.replace_captures(&mut region);
        self.replace_injections(source, edit, &mut region, base, depth, cx)?;
        self.tree = Some(tree);
        self.length = source.len();
        Ok(region.new)
    }

    fn region(
        &self,
        tree: &Tree,
        source: &str,
        edit: Option<&TextEdit>,
        stats: &mut SyntaxWorkStats,
    ) -> Region {
        let (Some(previous), Some(edit), false) = (&self.tree, edit, self.grammar.non_local) else {
            let new = 0..source.len();
            let (captures, injections) = query(&self.grammar, tree, source, new.clone(), stats);
            return Region {
                old: 0..self.length,
                new,
                captures,
                injections,
            };
        };
        let mut new = self.changed_range(previous, tree, source.len(), edit, stats);
        loop {
            new = self.widen(new, edit);
            let (captures, injections) = query(&self.grammar, tree, source, new.clone(), stats);
            let covered = captures.iter().fold(new.clone(), |range, span| {
                cover(range, span.start as usize..span.end as usize)
            });
            if covered == new {
                return Region {
                    old: edit.old_range(&new),
                    new,
                    captures,
                    injections,
                };
            }
            new = covered;
        }
    }

    fn changed_range(
        &self,
        previous: &Tree,
        tree: &Tree,
        length: usize,
        edit: &TextEdit,
        stats: &mut SyntaxWorkStats,
    ) -> Range<usize> {
        let mut changed = [previous, tree]
            .into_iter()
            .flat_map(|tree| {
                let root = tree.root_node();
                [edit.start, edit.new_end()]
                    .into_iter()
                    .flat_map(|at| [at.saturating_sub(1)..at, at..at + 1])
                    .filter_map(move |bytes| {
                        root.descendant_for_byte_range(bytes.start, bytes.end)
                            .filter(|node| node.child_count() == 0)
                    })
            })
            .fold(edit.start..edit.new_end(), |range, leaf| {
                cover(range, leaf.byte_range())
            });
        let mut unchanged = None;
        for change in previous.changed_ranges(tree) {
            let mut range = change.start_byte..change.end_byte;
            if range.start == 0 || range.end == length {
                let window = unchanged.get_or_insert_with(|| {
                    self.grammar
                        .error_window(previous.root_node(), tree.root_node(), stats)
                });
                if let Some(window) = window {
                    if range.start == 0 {
                        range.start = window.start;
                    }
                    if range.end == length {
                        range.end = window.end;
                    }
                }
            }
            if range.start <= range.end {
                changed = cover(changed, range);
            }
        }
        changed
    }

    fn widen(&self, new: Range<usize>, edit: &TextEdit) -> Range<usize> {
        let mut old = edit.old_range(&new);
        loop {
            let touched = self.captures.touching(&old);
            let widened = touched.iter().fold(old.clone(), |range, capture| {
                cover(range, capture.start()..capture.end())
            });
            if widened == old {
                return edit.new_range(&old);
            }
            old = widened;
        }
    }

    fn replace_captures(&mut self, region: &mut Region) {
        let Region {
            old, new, captures, ..
        } = region;
        captures.sort_by_key(|capture| capture.start);
        let Ok(()) = self
            .captures
            .splice(old, new, |_| Ok::<_, Infallible>(mem::take(captures)));
    }

    fn replace_injections(
        &mut self,
        source: &str,
        edit: Option<&TextEdit>,
        region: &mut Region,
        base: usize,
        depth: usize,
        cx: &mut EditContext<'_>,
    ) -> Result<(), SyntaxError> {
        let Region {
            old,
            new,
            injections,
            ..
        } = region;
        self.injections.splice(old, new, |replaced| {
            let mut added = Vec::new();
            let mut candidates: Vec<_> = replaced.into_iter().map(Some).collect();
            let mapped = |entry: &InjectedDocument| match edit {
                Some(edit) if edit.start < entry.offset => {
                    (entry.offset + edit.new_len).saturating_sub(edit.old_len)
                }
                _ => entry.offset,
            };
            let mut cursor = 0;
            injections.sort_by_key(|injection| injection.start);
            for injection in injections.drain(..).filter(|_| depth > 0) {
                let from = injection.start as usize;
                let to = injection.end as usize;
                let Some(text) = source.get(from..to).filter(|text| !text.is_empty()) else {
                    continue;
                };
                let Some(language) = injection.language.or_else(|| shebang_id(text)) else {
                    continue;
                };
                let precedes = |slot: &Option<InjectedDocument>,
                                order: fn(&usize, &usize) -> bool| {
                    slot.as_ref()
                        .is_none_or(|entry| order(&mapped(entry), &from))
                };
                while candidates
                    .get(cursor)
                    .is_some_and(|slot| precedes(slot, usize::lt))
                {
                    cursor += 1;
                }
                let reused = candidates[cursor..]
                    .iter_mut()
                    .take_while(|slot| precedes(slot, usize::eq))
                    .find_map(|slot| {
                        let entry = slot.as_ref().filter(|entry| entry.language == language)?;
                        let old = entry.offset..entry.offset + entry.document.length;
                        let relative = relative_edit(edit?, &old, &(from..to), source)?;
                        Some((slot.take()?, Some(relative)))
                    });
                let (mut entry, relative) = match reused {
                    Some(reused) => reused,
                    None => match Self::new(language) {
                        Some(document) => (
                            InjectedDocument {
                                offset: from,
                                language,
                                document,
                            },
                            None,
                        ),
                        None => continue,
                    },
                };
                entry
                    .document
                    .edit(text, relative.as_ref(), base + from, depth - 1, cx)?;
                entry.offset = from;
                added.push(entry);
            }
            Ok(added)
        })
    }

    fn parse_tree(
        &mut self,
        source: &str,
        edit: Option<&TextEdit>,
        base: usize,
        cx: &mut EditContext<'_>,
    ) -> Result<Tree, SyntaxError> {
        if self.parser.is_none() {
            let mut parser = Parser::new();
            parser.set_language(&self.grammar.language)?;
            self.parser = Some(parser);
        }
        if let (Some(tree), Some(edit)) = (&mut self.tree, edit) {
            let start_position = point(cx.line_starts, base, edit.start);
            let old_end_position = if edit.removed.row == 0 {
                Point::new(
                    start_position.row,
                    start_position.column + edit.removed.column,
                )
            } else {
                Point::new(start_position.row + edit.removed.row, edit.removed.column)
            };
            tree.edit(&InputEdit {
                start_byte: edit.start,
                old_end_byte: edit.old_end(),
                new_end_byte: edit.new_end(),
                start_position,
                old_end_position,
                new_end_position: point(cx.line_starts, base, edit.new_end()),
            });
            cx.stats.incremental_parses += 1;
        } else {
            cx.stats.full_parses += 1;
        }
        let bytes = source.as_bytes();
        let stats = &mut *cx.stats;
        self.parser
            .as_mut()
            .expect("initialized parser")
            .parse_with_options(
                &mut |offset, _| {
                    let end = offset.saturating_add(PARSER_CHUNK_BYTES).min(bytes.len());
                    let input = &bytes[offset.min(bytes.len())..end];
                    stats.parser_input_bytes += input.len();
                    input
                },
                self.tree.as_ref(),
                None,
            )
            .ok_or(SyntaxError::NoTree)
    }

    pub(crate) fn spans_in(&self, range: Range<usize>, offset: usize, output: &mut Vec<Span>) {
        let shift = byte(offset);
        output.extend(
            self.captures
                .overlapping(range.clone())
                .filter(|capture| capture.highlight.is_some())
                .map(|capture| Span {
                    start: capture.start + shift,
                    end: capture.end + shift,
                    ..*capture
                }),
        );
        for entry in self.injections.overlapping(range.clone()) {
            entry.document.spans_in(
                range.start.saturating_sub(entry.offset)..range.end - entry.offset,
                offset + entry.offset,
                output,
            );
        }
    }
}

impl Clone for IncrementalDocument {
    fn clone(&self) -> Self {
        Self {
            parser: None,
            tree: self.tree.clone(),
            grammar: SharedGrammar::clone(&self.grammar),
            length: self.length,
            captures: self.captures.clone(),
            injections: self.injections.clone(),
        }
    }
}

impl fmt::Debug for IncrementalDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IncrementalDocument")
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct InjectedDocument {
    offset: usize,
    language: LanguageId,
    document: IncrementalDocument,
}

trait Spanned {
    fn start(&self) -> usize;
    fn end(&self) -> usize;
    fn shift(&mut self, old_end: usize, new_end: usize);
}

impl Spanned for Span {
    fn start(&self) -> usize {
        self.start as usize
    }

    fn end(&self) -> usize {
        self.end as usize
    }

    fn shift(&mut self, old_end: usize, new_end: usize) {
        self.start = byte(self.start() + new_end - old_end);
        self.end = byte(self.end() + new_end - old_end);
    }
}

impl Spanned for InjectedDocument {
    fn start(&self) -> usize {
        self.offset
    }

    fn end(&self) -> usize {
        self.offset + self.document.length
    }

    fn shift(&mut self, old_end: usize, new_end: usize) {
        self.offset = self.offset + new_end - old_end;
    }
}

#[derive(Clone)]
struct Located<T> {
    items: Vec<T>,
    reach: Vec<u32>,
}

impl<T> Default for Located<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            reach: Vec::new(),
        }
    }
}

impl<T: Spanned> Located<T> {
    fn touching(&self, range: &Range<usize>) -> &[T] {
        let first = self
            .reach
            .partition_point(|&reach| (reach as usize) < range.start);
        let last = self.items.partition_point(|item| item.start() <= range.end);
        self.items.get(first..last).unwrap_or_default()
    }

    fn overlapping(&self, range: Range<usize>) -> impl Iterator<Item = &T> {
        let first = self
            .reach
            .partition_point(|&reach| reach as usize <= range.start);
        self.items[first..]
            .iter()
            .take_while(move |item| item.start() < range.end)
            .filter(move |item| item.end() > range.start)
    }

    fn splice<E>(
        &mut self,
        old: &Range<usize>,
        new: &Range<usize>,
        replace: impl FnOnce(Vec<T>) -> Result<Vec<T>, E>,
    ) -> Result<(), E> {
        let split = self.items.partition_point(|item| item.start() < old.start);
        let resume = self.items.partition_point(|item| item.start() <= old.end);
        let after = self.items.split_off(resume);
        let removed = self.items.split_off(split);
        self.reach.truncate(split);
        self.items.extend(replace(removed)?);
        self.items.extend(after.into_iter().map(|mut item| {
            item.shift(old.end, new.end);
            item
        }));
        let mut reach = self.reach.last().copied().unwrap_or(0);
        for item in &self.items[split..] {
            reach = reach.max(byte(item.end()));
            self.reach.push(reach);
        }
        Ok(())
    }
}

fn cover(range: Range<usize>, other: Range<usize>) -> Range<usize> {
    range.start.min(other.start)..range.end.max(other.end)
}

fn relative_edit(
    edit: &TextEdit,
    old: &Range<usize>,
    new: &Range<usize>,
    source: &str,
) -> Option<TextEdit> {
    let within = edit.start >= old.start && edit.old_end() <= old.end && edit.new_end() <= new.end;
    if within && old.len() + edit.new_len == new.len() + edit.old_len {
        let start = edit.start - old.start;
        return Some(TextEdit { start, ..*edit });
    }
    let before = edit.start < old.start && edit.old_end() <= old.start;
    if !before && edit.start < old.end {
        return None;
    }
    if new.len() >= old.len() {
        return Some(TextEdit::new(old.len(), "", new.len() - old.len()));
    }
    let cut = source.get(new.end..new.end + old.len() - new.len())?;
    Some(TextEdit::new(new.len(), cut, 0))
}

#[derive(Clone, Copy)]
enum CaptureRole {
    Skip,
    Highlight(Option<HighlightId>),
}

impl CaptureRole {
    fn of(name: &str) -> Self {
        if name.starts_with('_') || name.starts_with("injection.") {
            Self::Skip
        } else {
            Self::Highlight(tag_for_capture(name).and_then(HighlightId::from_tag))
        }
    }
}

pub(crate) struct Grammar {
    language: TreeLanguage,
    highlights: Query,
    captures: Box<[CaptureRole]>,
    injections: Query,
    non_local: bool,
    error_window: bool,
    query_words: HashSet<Box<str>>,
    queried_kinds: Box<[OnceLock<bool>]>,
    tags: Option<TagsGrammar>,
}

impl Grammar {
    pub(crate) const fn tags(&self) -> Option<&TagsGrammar> {
        self.tags.as_ref()
    }

    fn error_window(
        &self,
        before: Node<'_>,
        after: Node<'_>,
        stats: &mut SyntaxWorkStats,
    ) -> Option<Range<usize>> {
        if !self.error_window {
            return None;
        }
        let before = self.error_root(before)?;
        let after = self.error_root(after)?;
        let mut start = before.start_byte().min(after.start_byte());
        let mut prefix = 0u32;
        let mut left = before.walk();
        let mut right = after.walk();
        for (before, after) in before.children(&mut left).zip(after.children(&mut right)) {
            if !same_subtree(before, after, stats) {
                break;
            }
            start = before.end_byte().min(after.end_byte());
            prefix += 1;
        }
        let mut end = before.end_byte().max(after.end_byte());
        let (left, right) = (before.child_count(), after.child_count());
        for offset in 1..=left.min(right) - prefix {
            let (Some(before), Some(after)) =
                (before.child(left - offset), after.child(right - offset))
            else {
                break;
            };
            if !same_subtree(before, after, stats) {
                break;
            }
            end = before.start_byte().max(after.start_byte());
        }
        Some(start..end.max(start))
    }

    fn error_root<'a>(&self, node: Node<'a>) -> Option<Node<'a>> {
        if node.is_error() {
            Some(node)
        } else if !self.queries_kind(node) && node.child_count() == 1 {
            node.child(0).filter(Node::is_error)
        } else {
            None
        }
    }

    fn queries_kind(&self, node: Node<'_>) -> bool {
        let queried = || self.query_words.contains(node.kind());
        self.queried_kinds
            .get(usize::from(node.kind_id()))
            .map_or_else(queried, |cell| *cell.get_or_init(queried))
    }
}

fn same_subtree(before: Node<'_>, after: Node<'_>, stats: &mut SyntaxWorkStats) -> bool {
    stats.compared_nodes += 1;
    if before.byte_range() != after.byte_range() || before.has_changes() || after.has_changes() {
        return false;
    }
    if before.id() == after.id() {
        return true;
    }
    if before.kind_id() != after.kind_id() || before.child_count() != after.child_count() {
        return false;
    }
    let mut left = before.walk();
    let mut right = after.walk();
    before
        .children(&mut left)
        .zip(after.children(&mut right))
        .enumerate()
        .all(|(index, (left, right))| {
            let Ok(index) = u32::try_from(index) else {
                return false;
            };
            before.field_name_for_child(index) == after.field_name_for_child(index)
                && same_subtree(left, right, stats)
        })
}

fn point(line_starts: &[usize], base: usize, len: usize) -> Point {
    let first = line_starts.partition_point(|&start| start <= base);
    let last = line_starts.partition_point(|&start| start <= base + len);
    let column = line_starts[first..last]
        .last()
        .map_or(len, |&start| base + len - start);
    Point::new(last - first, column)
}

fn byte(offset: usize) -> u32 {
    u32::try_from(offset).expect("source limit fits u32")
}

fn query(
    grammar: &Grammar,
    tree: &Tree,
    source: &str,
    range: Range<usize>,
    stats: &mut SyntaxWorkStats,
) -> (Vec<Span>, Vec<Injection>) {
    let mut spans = Vec::new();
    let mut injections = Vec::new();
    if range.end == 0 {
        return (spans, injections);
    }
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range.clone());
    stats.queried_bytes += range.len();
    let mut matches = cursor.matches(&grammar.highlights, tree.root_node(), source.as_bytes());
    while let Some(found) = matches.next() {
        for capture in found.captures() {
            let CaptureRole::Highlight(highlight) = grammar.captures[capture.index as usize] else {
                continue;
            };
            spans.push(Span {
                start: byte(capture.node.start_byte()),
                end: byte(capture.node.end_byte()),
                highlight,
                pattern_index: u32::try_from(found.pattern_index).expect("query pattern fits u32"),
            });
        }
    }
    stats.queried_bytes += range.len();
    let mut matches = cursor.matches(&grammar.injections, tree.root_node(), source.as_bytes());
    while let Some(found) = matches.next() {
        let mut content = None;
        let mut language = None;
        for property in grammar.injections.property_settings(found.pattern_index) {
            if property.key.as_ref() == "injection.language" {
                language = property.value.as_deref();
            }
        }
        for capture in found.captures() {
            match grammar.injections.capture_names()[capture.index as usize] {
                "injection.content" => content = Some(capture.node),
                "injection.language" if language.is_none() => {
                    language = capture.node.utf8_text(source.as_bytes()).ok();
                }
                _ => {}
            }
        }
        if let (Some(node), Some(language)) = (content, language) {
            let start = byte(node.start_byte());
            let end = byte(node.end_byte());
            spans.push(Span {
                start,
                end,
                highlight: None,
                pattern_index: u32::try_from(found.pattern_index).expect("query pattern fits u32"),
            });
            injections.push(Injection {
                start,
                end,
                language: resolve_hint(language),
            });
        }
    }
    (spans, injections)
}

fn query_words(query: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = query.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ';' => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut word = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => word.extend(chars.next()),
                        '"' => break,
                        c => word.push(c),
                    }
                }
                words.push(word);
            }
            c if is_word(c) => {
                let mut word = String::from(c);
                while let Some(&c) = chars.peek().filter(|c| is_word(**c)) {
                    word.push(c);
                    chars.next();
                }
                words.push(word);
            }
            _ => {}
        }
    }
    words
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
