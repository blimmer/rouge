use crate::text::{MENTION_SCHEME, openable};
use crate::{MarkdownBlock, MarkdownBlockKind, MarkdownDocument, MarkdownMarks, MarkdownOptions};
use crate::{MarkdownLinkRange, MarkdownText};
use rouge_editor::{
    ATOM_CHAR, Allowed, Atom, AtomKindId, AtomSpec, AttrKind, AttrSpec, Attrs, BlockRef, Document,
    EditError, Filter, Fragment, KindId, KindSpec, Mark, MarkId, MarkSpec, Node, Ranged, ReplicaId,
    Schema, Selection, TextModel, Transaction,
};
use std::fmt::Debug;
use std::ops::Range;
use std::sync::Arc;

const HREF: &str = "href";
const ID: &str = "id";
const LABEL: &str = "label";
const LANGUAGE: &str = "language";

pub trait MentionSyntax: Debug + Send + Sync {
    fn write(&self, id: &str, label: &str) -> String;

    fn find(&self, _text: &str) -> Option<(Range<usize>, String)> {
        None
    }

    fn label(&self, id: &str) -> String {
        format!("@{id}")
    }
}

#[derive(Debug)]
struct MentionLinks;

impl MentionSyntax for MentionLinks {
    fn write(&self, id: &str, label: &str) -> String {
        format!("[{}]({MENTION_SCHEME}{id})", escape(label, false))
    }
}

#[derive(Clone, Debug)]
pub struct RichText {
    schema: Arc<Schema>,
    mentions: Arc<dyn MentionSyntax>,
    pub bold: MarkId,
    pub italic: MarkId,
    pub strike: MarkId,
    pub code: MarkId,
    pub link: MarkId,
    pub mention: AtomKindId,
    pub paragraph: KindId,
    pub bullet: KindId,
    pub ordered: KindId,
    pub quote: KindId,
    pub code_block: KindId,
}

impl Default for RichText {
    fn default() -> Self {
        Self::new()
    }
}

impl RichText {
    pub fn new() -> Self {
        let mut builder = Schema::builder();
        let bold = builder.mark(MarkSpec::new("bold"));
        let italic = builder.mark(MarkSpec::new("italic"));
        let strike = builder.mark(MarkSpec::new("strike"));
        let code = builder.mark(
            MarkSpec::new("code")
                .inclusive(false)
                .excludes(Allowed::only(["bold", "italic", "strike"])),
        );
        let link = builder.mark(
            MarkSpec::new("link")
                .inclusive(false)
                .attr(AttrSpec::new(HREF, AttrKind::Text)),
        );
        let mention = builder.atom(
            AtomSpec::new("mention")
                .attr(AttrSpec::new(ID, AttrKind::Text))
                .attr(AttrSpec::new(LABEL, AttrKind::Text)),
        );
        let paragraph = builder.kind(KindSpec::new("paragraph", TextModel::Text));
        let bullet = builder.kind(KindSpec::new("bullet", TextModel::Text));
        let ordered = builder.kind(KindSpec::new("ordered", TextModel::Text));
        let quote = builder.kind(KindSpec::new("quote", TextModel::Text));
        let code_block = builder.kind(
            KindSpec::new("code_block", TextModel::Text)
                .marks(Allowed::None)
                .attr(AttrSpec::new(LANGUAGE, AttrKind::Text)),
        );
        Self {
            schema: builder.build().expect("the rich text schema is valid"),
            mentions: Arc::new(MentionLinks),
            bold,
            italic,
            strike,
            code,
            link,
            mention,
            paragraph,
            bullet,
            ordered,
            quote,
            code_block,
        }
    }

    pub fn mentions(mut self, mentions: impl MentionSyntax + 'static) -> Self {
        self.mentions = Arc::new(mentions);
        self
    }

    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    pub fn link_mark(&self, href: &str) -> Mark {
        Mark::new(self.link).with_attrs(Attrs::new().with(HREF, href))
    }

    pub fn mention_atom(&self, id: &str, label: &str) -> Atom {
        Atom::new(self.mention).with_attrs(Attrs::new().with(ID, id).with(LABEL, label))
    }

    pub fn label<'a>(&self, mention: &'a Attrs) -> &'a str {
        text_attr(mention, LABEL)
    }

    pub fn rules(&self) -> MarkdownRules {
        MarkdownRules { rich: self.clone() }
    }

    pub fn document(&self, replica: ReplicaId, markdown: &str) -> Result<Document, EditError> {
        let mut nodes = self.fragment(markdown).nodes().to_vec();
        if nodes.is_empty() {
            nodes.push(Node::new(self.paragraph));
        }
        Document::new(replica, self.schema.clone(), nodes)
    }

    pub fn fragment(&self, markdown: &str) -> Fragment {
        let options = MarkdownOptions {
            hard_breaks: true,
            ..MarkdownOptions::default()
        };
        let mut nodes = Vec::new();
        let mut prose = false;
        for block in MarkdownDocument::parse_with(markdown, options).blocks() {
            let next = matches!(
                block.kind,
                MarkdownBlockKind::Paragraph { .. }
                    | MarkdownBlockKind::Heading { .. }
                    | MarkdownBlockKind::Rule
            );
            if prose && next {
                nodes.push(Node::new(self.paragraph));
            }
            prose = next;
            self.read(block, self.paragraph, 0, &mut nodes);
        }
        Fragment::from_nodes(nodes)
    }

    pub fn markdown(&self, doc: &Document) -> String {
        let blocks: Vec<BlockRef<'_>> = doc.blocks().collect();
        let groups = blocks.chunk_by(|a, b| self.group(a) == self.group(b));
        let written: Vec<String> = groups.map(|group| self.write_group(doc, group)).collect();
        written.join("\n\n")
    }

    pub fn ordinal(&self, doc: &Document, block: &BlockRef<'_>) -> usize {
        let mut number = 1;
        for index in (0..block.index()).rev() {
            let Some(before) = doc.block_at(index) else {
                break;
            };
            if before.depth() > block.depth() {
                continue;
            }
            if before.depth() < block.depth() || before.kind() != block.kind() {
                break;
            }
            number += 1;
        }
        number
    }

    fn read(&self, block: &MarkdownBlock, kind: KindId, depth: usize, nodes: &mut Vec<Node>) {
        match &block.kind {
            MarkdownBlockKind::Paragraph { content }
            | MarkdownBlockKind::Heading { content, .. }
            | MarkdownBlockKind::HtmlFallback { content } => {
                self.lines(content, kind, depth, nodes);
            }
            MarkdownBlockKind::Rule => nodes.push(Node::new(kind).text("---").at_depth(depth)),
            MarkdownBlockKind::BlockQuote { blocks } => {
                for block in blocks {
                    self.read(block, self.quote, 0, nodes);
                }
            }
            MarkdownBlockKind::List { ordered, items, .. } => {
                let kind = if *ordered { self.ordered } else { self.bullet };
                for item in items {
                    self.lines(&item.content, kind, item.depth, nodes);
                    for block in &item.blocks {
                        self.read(block, kind, item.depth, nodes);
                    }
                }
            }
            MarkdownBlockKind::CodeBlock(code) => {
                let mut lines: Vec<&str> = code.lines().iter().map(|l| code.line_text(l)).collect();
                if lines.is_empty() {
                    lines.push("");
                }
                for line in lines {
                    let node = Node::new(self.code_block).text(line);
                    nodes.push(match code.language() {
                        Some(language) => node.attr(LANGUAGE, language),
                        None => node,
                    });
                }
            }
            MarkdownBlockKind::Table(table) => {
                for row in &table.rows {
                    let cells: Vec<&str> =
                        row.cells.iter().map(|cell| cell.content.text()).collect();
                    nodes.push(Node::new(kind).text(cells.join(" | ")).at_depth(depth));
                }
            }
        }
    }

    fn lines(&self, content: &MarkdownText, kind: KindId, depth: usize, nodes: &mut Vec<Node>) {
        let mut start = 0;
        for line in content.text().split('\n') {
            let end = start + line.len();
            nodes.push(self.line(content, start..end, Node::new(kind).at_depth(depth)));
            start = end + 1;
        }
    }

    fn line(&self, content: &MarkdownText, bounds: Range<usize>, node: Node) -> Node {
        let source = content.text();
        let mut cuts: Vec<usize> = content
            .marks()
            .iter()
            .map(|run| &run.range)
            .chain(content.links().iter().map(|link| &link.range))
            .flat_map(|range| [range.start, range.end])
            .filter(|at| bounds.contains(at))
            .chain([bounds.start, bounds.end])
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let (mut text, mut atoms, mut marks) = (String::new(), Vec::new(), Vec::new());
        for piece in cuts.windows(2).map(|pair| pair[0]..pair[1]) {
            let link = content.link_at(piece.start);
            if let Some((link, id)) = link.and_then(|link| Some((link, link.mention()?))) {
                if piece.start == link.range.start.max(bounds.start) {
                    let label = &source[piece.start..link.range.end.min(bounds.end)];
                    atoms.push((text.len(), self.mention_atom(id, label)));
                    text.push(ATOM_CHAR);
                }
                continue;
            }
            let flags = content
                .marks()
                .iter()
                .find(|run| run.range.start <= piece.start && piece.end <= run.range.end)
                .map_or(MarkdownMarks::NONE, |run| run.marks);
            let start = text.len();
            let piece = source[piece].replace(ATOM_CHAR, "");
            if flags.contains(MarkdownMarks::CODE) {
                text.push_str(&piece);
            } else {
                self.find_mentions(&piece, &mut text, &mut atoms);
            }
            let range = start..text.len();
            for mark in self.marks_of(flags, link).filter(|_| !range.is_empty()) {
                marks.push(Ranged::new(range.clone(), mark));
            }
        }
        let mut node = node.text(text.replace(ATOM_CHAR, ""));
        for (at, atom) in atoms {
            node = node.atom(at, atom);
        }
        for ranged in marks {
            node = node.mark(ranged.range, ranged.value);
        }
        node
    }

    fn marks_of(
        &self,
        flags: MarkdownMarks,
        link: Option<&MarkdownLinkRange>,
    ) -> impl Iterator<Item = Mark> {
        let styles = [
            (MarkdownMarks::STRONG, self.bold),
            (MarkdownMarks::EMPHASIS, self.italic),
            (MarkdownMarks::STRIKETHROUGH, self.strike),
            (MarkdownMarks::CODE, self.code),
        ];
        let link = link.filter(|_| flags.contains(MarkdownMarks::LINK));
        styles
            .into_iter()
            .filter(move |(flag, _)| flags.contains(*flag))
            .map(|(_, kind)| Mark::new(kind))
            .chain(link.map(|link| self.link_mark(&link.destination)))
    }

    fn find_mentions(&self, mut rest: &str, text: &mut String, atoms: &mut Vec<(usize, Atom)>) {
        while let Some((range, id)) = self
            .mentions
            .find(rest)
            .filter(|(range, _)| !range.is_empty() && rest.get(range.clone()).is_some())
        {
            text.push_str(&rest[..range.start]);
            atoms.push((
                text.len(),
                self.mention_atom(&id, &self.mentions.label(&id)),
            ));
            text.push(ATOM_CHAR);
            rest = &rest[range.end..];
        }
        text.push_str(rest);
    }

    fn group(&self, block: &BlockRef<'_>) -> Group {
        match block.kind() {
            kind if kind == self.bullet || kind == self.ordered => Group::List,
            kind if kind == self.quote => Group::Quote,
            kind if kind == self.code_block => {
                Group::Code(text_attr(&block.attrs(), LANGUAGE).to_owned())
            }
            _ => Group::Paragraph,
        }
    }

    fn write_group(&self, doc: &Document, blocks: &[BlockRef<'_>]) -> String {
        if let Group::Code(language) = self.group(&blocks[0]) {
            let lines: Vec<String> = blocks
                .iter()
                .map(|block| block.text().to_string())
                .collect();
            let longest = lines.iter().map(|line| longest_run(line, '`')).max();
            let fence = "`".repeat(longest.unwrap_or(0).max(2) + 1);
            return format!("{fence}{language}\n{}\n{fence}", lines.join("\n"));
        }
        let mut indents: Vec<usize> = Vec::new();
        let lines: Vec<String> = blocks
            .iter()
            .map(|block| {
                let line = self.inline(block);
                match self.group(block) {
                    Group::Quote if line.is_empty() => ">".to_owned(),
                    Group::Quote => format!("> {line}"),
                    Group::List => {
                        let depth = block.depth().min(indents.len());
                        indents.truncate(depth);
                        let indent = indents.last().copied().unwrap_or(0);
                        let marker = if block.kind() == self.ordered {
                            format!("{}. ", self.ordinal(doc, block))
                        } else {
                            "- ".to_owned()
                        };
                        indents.push(indent + marker.len());
                        format!("{}{marker}{line}", " ".repeat(indent))
                    }
                    _ => line,
                }
            })
            .collect();
        lines.join("\n")
    }

    fn inline(&self, block: &BlockRef<'_>) -> String {
        let text = block.text().to_string();
        let atoms = block.atoms();
        let spans = self.spans(&text, block.marks());
        let mut cuts: Vec<usize> = spans
            .iter()
            .flat_map(|(range, _)| [range.start, range.end])
            .chain(
                atoms
                    .iter()
                    .flat_map(|(at, _)| [*at, at + ATOM_CHAR.len_utf8()]),
            )
            .chain([0, text.len()])
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let order = [self.link, self.bold, self.italic, self.strike, self.code];
        let segments: Vec<(Range<usize>, Vec<Mark>)> = cuts
            .windows(2)
            .map(|pair| pair[0]..pair[1])
            .map(|range| {
                let mut marks: Vec<Mark> = spans
                    .iter()
                    .filter(|(span, _)| span.start <= range.start && span.end >= range.end)
                    .map(|(_, mark)| mark.clone())
                    .collect();
                marks.sort_by_key(|mark| order.iter().position(|kind| *kind == mark.kind));
                (range, marks)
            })
            .collect();
        let mut out = String::new();
        let mut stack: Vec<Open> = Vec::new();
        for (index, (range, wanted)) in segments.iter().enumerate() {
            let mut keep = stack
                .iter()
                .take_while(|open| wanted.contains(&open.mark))
                .count();
            let opening = wanted
                .iter()
                .filter(|mark| !stack[..keep].iter().any(|open| open.mark == **mark))
                .count();
            if opening > 0
                && let Some(code) = stack[..keep]
                    .iter()
                    .position(|open| open.mark.kind == self.code)
            {
                keep = code;
            }
            while stack.len() > keep {
                if let Some(open) = stack.pop() {
                    out.push_str(&open.after);
                }
            }
            for mark in wanted {
                if stack.iter().any(|open| open.mark == *mark) {
                    continue;
                }
                let run = run_of(&segments, index, mark);
                let open = self.open(mark, &text, run, &segments[index..]);
                out.push_str(&open.before);
                stack.push(open);
            }
            if stack.iter().any(|open| open.whole) {
                continue;
            }
            let code = stack.iter().any(|open| open.mark.kind == self.code);
            match atoms.iter().find(|(at, _)| *at == range.start) {
                Some((_, atom)) if code => out.push_str(text_attr(&atom.attrs, LABEL)),
                Some((_, atom)) => out.push_str(
                    &self
                        .mentions
                        .write(text_attr(&atom.attrs, ID), text_attr(&atom.attrs, LABEL)),
                ),
                None if code => out.push_str(&text[range.clone()]),
                None => out.push_str(&escape(&text[range.clone()], range.start == 0)),
            }
        }
        while let Some(open) = stack.pop() {
            out.push_str(&open.after);
        }
        out
    }

    fn spans(&self, text: &str, marks: Vec<Ranged<Mark>>) -> Vec<(Range<usize>, Mark)> {
        marks
            .into_iter()
            .filter_map(|ranged| {
                let range = ranged.range.start..ranged.range.end.min(text.len());
                let piece = text.get(range.clone())?;
                let range = if ranged.value.kind == self.code {
                    range
                } else {
                    let start = range.start + piece.len() - piece.trim_start().len();
                    start..(range.end - (piece.len() - piece.trim_end().len())).max(start)
                };
                (!range.is_empty()).then_some((range, ranged.value))
            })
            .collect()
    }

    fn open(
        &self,
        mark: &Mark,
        text: &str,
        run: Range<usize>,
        ahead: &[(Range<usize>, Vec<Mark>)],
    ) -> Open {
        let delimited = |before: &str, after: &str| Open {
            mark: mark.clone(),
            before: before.to_owned(),
            after: after.to_owned(),
            whole: false,
        };
        match mark.kind {
            kind if kind == self.link => {
                let href = text_attr(&mark.attrs, HREF);
                let alone = ahead
                    .iter()
                    .take_while(|(range, _)| range.start < run.end)
                    .all(|(_, marks)| marks.len() == 1);
                if alone && text[run.clone()] == *href && is_url(href) {
                    return Open {
                        before: format!("<{href}>"),
                        whole: true,
                        ..delimited("", "")
                    };
                }
                delimited("[", &format!("]({})", destination(href)))
            }
            kind if kind == self.bold => delimited("**", "**"),
            kind if kind == self.strike => delimited("~~", "~~"),
            kind if kind == self.italic => {
                let before = text[..run.start].chars().next_back();
                let after = text[run.end..].chars().next();
                let inside = [before, after]
                    .into_iter()
                    .flatten()
                    .any(char::is_alphanumeric);
                let star = if inside { "*" } else { "_" };
                delimited(star, star)
            }
            _ => {
                let content = &text[run];
                let fence = "`".repeat(longest_run(content, '`') + 1);
                let trimmed = content.trim_matches(' ');
                let pad = content.starts_with('`')
                    || content.ends_with('`')
                    || (!trimmed.is_empty() && content.starts_with(' ') && content.ends_with(' '));
                let pad = if pad { " " } else { "" };
                delimited(&format!("{fence}{pad}"), &format!("{pad}{fence}"))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Group {
    Paragraph,
    List,
    Quote,
    Code(String),
}

struct Open {
    mark: Mark,
    before: String,
    after: String,
    whole: bool,
}

fn text_attr<'a>(attrs: &'a Attrs, name: &str) -> &'a str {
    attrs
        .get(name)
        .and_then(|value| value.as_text())
        .unwrap_or_default()
}

fn run_of(segments: &[(Range<usize>, Vec<Mark>)], index: usize, mark: &Mark) -> Range<usize> {
    let start = segments[index].0.start;
    let end = segments[index..]
        .iter()
        .take_while(|(_, marks)| marks.contains(mark))
        .last()
        .map_or(start, |(range, _)| range.end);
    start..end
}

fn longest_run(text: &str, needle: char) -> usize {
    let (mut longest, mut current) = (0, 0);
    for c in text.chars() {
        current = if c == needle { current + 1 } else { 0 };
        longest = longest.max(current);
    }
    longest
}

fn is_url(href: &str) -> bool {
    openable(href) && !href.contains(|c: char| c.is_whitespace() || c == '<' || c == '>')
}

fn destination(href: &str) -> String {
    let mut out = String::with_capacity(href.len());
    for c in href.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            _ => out.push(c),
        }
    }
    out
}

fn escape(text: &str, line_start: bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut index = 0;
    if line_start {
        while let Some((_, c)) = chars.get(index).filter(|(_, c)| matches!(c, ' ' | '\t')) {
            out.push_str(if *c == ' ' { "&#32;" } else { "&#9;" });
            index += 1;
        }
        if let Some((_, c)) = chars.get(index)
            && matches!(c, '#' | '>' | '-' | '+' | '=' | '|')
        {
            out.push('\\');
            out.push(*c);
            index += 1;
        } else {
            let digits = chars[index..]
                .iter()
                .take_while(|(_, c)| c.is_ascii_digit())
                .count();
            if digits > 0
                && let Some((_, c)) = chars.get(index + digits)
                && matches!(c, '.' | ')')
            {
                for (_, digit) in &chars[index..index + digits] {
                    out.push(*digit);
                }
                out.push('\\');
                out.push(*c);
                index += digits + 1;
            }
        }
    }
    for position in index..chars.len() {
        let (_, c) = chars[position];
        let before = position.checked_sub(1).map(|at| chars[at].1);
        let after = chars.get(position + 1).map(|(_, c)| *c);
        match c {
            ATOM_CHAR => {}
            '_' if before.is_some_and(char::is_alphanumeric)
                && after.is_some_and(char::is_alphanumeric) =>
            {
                out.push('_');
            }
            '\\' | '*' | '_' | '~' | '`' | '[' | ']' | '<' => {
                out.push('\\');
                out.push(c);
            }
            '&' if after.is_some_and(|next| next.is_alphanumeric() || next == '#') => {
                out.push_str("\\&");
            }
            _ => out.push(c),
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct MarkdownRules {
    rich: RichText,
}

impl Filter for MarkdownRules {
    fn filter(&self, tx: &mut Transaction) -> Result<(), EditError> {
        let [typed] = tx.inserted_ranges() else {
            return Ok(());
        };
        let typed = typed.clone();
        let selection = tx.selection()?;
        let caret = selection.primary();
        if selection.ranges().len() != 1 || !caret.is_caret() || caret.head != typed.end {
            return Ok(());
        }
        let text: String = tx.doc().text_for_range(typed.clone()).collect();
        let mut chars = text.chars();
        let (Some(typed_char), None) = (chars.next(), chars.next()) else {
            return Ok(());
        };
        match typed_char {
            '\n' => self.leave_block(tx, typed.start),
            ' ' | '`' if self.start_block(tx, &typed)? => Ok(()),
            '*' | '_' | '~' | '`' => self.close_inline(tx, &typed, typed_char),
            _ => Ok(()),
        }
    }
}

impl MarkdownRules {
    fn start_block(&self, tx: &mut Transaction, typed: &Range<usize>) -> Result<bool, EditError> {
        let block = tx.doc().block_containing(typed.start)?;
        let (id, kind, start) = (block.id(), block.kind(), block.range().start);
        let prefix: String = tx.doc().text_for_range(start..typed.end).collect();
        let numbered = prefix
            .strip_suffix(". ")
            .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()));
        let kind = match prefix.as_str() {
            _ if kind != self.rich.paragraph => return Ok(false),
            "- " | "* " => self.rich.bullet,
            "> " => self.rich.quote,
            "```" => self.rich.code_block,
            _ if numbered => self.rich.ordered,
            _ => return Ok(false),
        };
        tx.checkpoint();
        tx.replace(start..typed.end, "")?;
        tx.retype(id, kind, Attrs::new())?;
        tx.select(Selection::caret(start));
        Ok(true)
    }

    fn leave_block(&self, tx: &mut Transaction, newline: usize) -> Result<(), EditError> {
        let doc = tx.doc();
        let upper = doc.block_containing(newline)?;
        if !upper.range().is_empty() {
            return Ok(());
        }
        let (kind, depth) = (upper.kind(), upper.depth());
        let listed = kind == self.rich.bullet || kind == self.rich.ordered;
        let previous = upper
            .index()
            .checked_sub(1)
            .and_then(|index| doc.block_at(index))
            .filter(|previous| previous.kind() == kind && previous.range().is_empty());
        let (cut, keep, at) = match previous {
            _ if listed || kind == self.rich.quote => {
                (newline..newline + 1, upper.id(), upper.range().start)
            }
            Some(previous) if kind == self.rich.code_block => (
                previous.range().end..newline + 1,
                previous.id(),
                previous.range().start,
            ),
            _ => return Ok(()),
        };
        tx.replace(cut, "")?;
        if listed && depth > 0 {
            tx.set_depth(keep, depth - 1)?;
        } else {
            tx.retype(keep, self.rich.paragraph, Attrs::new())?;
        }
        tx.select(Selection::caret(at));
        Ok(())
    }

    fn close_inline(
        &self,
        tx: &mut Transaction,
        typed: &Range<usize>,
        typed_char: char,
    ) -> Result<(), EditError> {
        let doc = tx.doc();
        let block = doc.block_containing(typed.start)?;
        if block.kind() == self.rich.code_block {
            return Ok(());
        }
        let start = block.range().start;
        if start < typed.start
            && doc
                .marks(typed.start - 1..typed.start)
                .iter()
                .any(|ranged| ranged.value.kind == self.rich.code)
        {
            return Ok(());
        }
        let line: String = doc.text_for_range(start..typed.end).collect();
        let before = &line[..line.len() - typed_char.len_utf8()];
        let (delimiter, kind) = match typed_char {
            '~' if before.ends_with('~') => ("~~", self.rich.strike),
            '*' if before.ends_with('*') => ("**", self.rich.bold),
            '*' => ("*", self.rich.italic),
            '_' => ("_", self.rich.italic),
            '`' => ("`", self.rich.code),
            _ => return Ok(()),
        };
        let close = line.len() - delimiter.len();
        let Some(open) = line[..close].rfind(delimiter) else {
            return Ok(());
        };
        let content = &line[open + delimiter.len()..close];
        let code = typed_char == '`';
        let opener_before = line[..open].chars().next_back();
        if content.is_empty()
            || (!code
                && (content.starts_with(char::is_whitespace)
                    || content.ends_with(char::is_whitespace)))
            || content.ends_with(typed_char)
            || content.starts_with(typed_char)
            || (delimiter.starts_with('*') && opener_before == Some('*'))
            || opener_before.is_some_and(char::is_alphanumeric)
        {
            return Ok(());
        }
        let (open_at, close_at, length) = (start + open, start + close, content.len());
        tx.checkpoint();
        tx.replace(close_at..typed.end, "")?;
        tx.replace(open_at..open_at + delimiter.len(), "")?;
        tx.add_mark(open_at..open_at + length, Mark::new(kind))?;
        let caret = open_at + length;
        tx.select(Selection::caret(caret));
        let stored = tx
            .doc()
            .marks_at(caret)
            .into_iter()
            .filter(|mark| mark.kind != kind);
        tx.set_stored_marks(stored.collect());
        Ok(())
    }
}
