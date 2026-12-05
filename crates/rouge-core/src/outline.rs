use crate::access::{Action, Role, Toggled};
use rouge_render::{Point, Rect};
use std::fmt::{Display, Formatter, Result as FmtResult, Write};
use std::hash::{DefaultHasher, Hash, Hasher};

const LABEL_LIMIT: usize = 60;
const MOVED_GROUP: usize = 3;
const FIT_SLACK: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub struct OutlineNode {
    pub depth: usize,
    pub role: Role,
    pub test_id: Option<String>,
    pub label: Option<String>,
    pub value: Option<String>,
    pub placeholder: Option<String>,
    pub bounds: Rect,
    pub visible: bool,
    pub focused: bool,
    pub disabled: bool,
    pub toggled: Option<Toggled>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub scroll: Option<Point>,
    pub actions: Vec<Action>,
    pub(crate) key: u64,
}

impl OutlineNode {
    fn travel(&self, later: &OutlineNode) -> Option<f32> {
        let placed = OutlineNode {
            depth: later.depth,
            bounds: later.bounds,
            scroll: later.scroll,
            ..self.clone()
        };
        let scrolled = self.scroll.zip(later.scroll);
        let scrolled = scrolled.map_or([0.0; 2], |(from, to)| (to - from).to_array());
        let (from, to) = (self.bounds.to_array(), later.bounds.to_array());
        let moved = from.iter().zip(to).map(|(from, to)| to - from);
        let furthest = moved
            .chain(scrolled)
            .fold(0.0, |most: f32, by| most.max(by.abs()));
        (placed == *later).then_some(furthest)
    }

    pub fn is_interactive(&self) -> bool {
        self.actions
            .iter()
            .any(|action| !matches!(action, Action::ScrollIntoView))
    }

    pub fn head(&self) -> String {
        let mut head = String::new();
        let _ = self.write_head(&mut head, LABEL_LIMIT);
        head
    }

    fn write_head(&self, f: &mut impl Write, limit: usize) -> FmtResult {
        match self.role {
            Role::Label => write!(f, "text"),
            Role::GenericContainer => write!(f, "div"),
            Role::Unknown if self.actions.contains(&Action::Click) => write!(f, "clickable"),
            Role::Unknown => write!(f, "focusable"),
            role => write!(f, "{}", kebab(&format!("{role:?}"))),
        }?;
        if let Some(id) = &self.test_id {
            write!(f, "#{id}")?;
        }
        if let Some(label) = &self.label {
            write!(f, " {:?}", clip(label, limit))?;
        }
        Ok(())
    }

    fn states(&self) -> Vec<&'static str> {
        let toggled = self.toggled.map(|toggled| match toggled {
            Toggled::True => "checked",
            Toggled::False => "unchecked",
            Toggled::Mixed => "mixed",
        });
        let expanded = self
            .expanded
            .map(|expanded| if expanded { "expanded" } else { "collapsed" });
        [
            self.focused.then_some("focused"),
            self.disabled.then_some("disabled"),
            toggled,
            (self.selected == Some(true)).then_some("selected"),
            expanded,
            (!self.visible).then_some("offscreen"),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn write(&self, f: &mut Formatter<'_>) -> FmtResult {
        let limit = if f.alternate() {
            usize::MAX
        } else {
            LABEL_LIMIT
        };
        self.write_head(f, limit)?;
        if let Some(value) = &self.value {
            write!(f, " ={:?}", clip(value, limit))?;
        }
        if let Some(placeholder) = self.placeholder.as_ref().filter(|_| self.value.is_none()) {
            write!(f, " placeholder={:?}", clip(placeholder, limit))?;
        }
        write!(f, " {}", self.bounds)?;
        if let Some(offset) = self.scroll {
            write!(f, " scroll={offset}")?;
        }
        let states = self.states();
        if !states.is_empty() {
            write!(f, " [{}]", states.join(" "))?;
        }
        Ok(())
    }

    fn changes(&self, later: &OutlineNode) -> Vec<String> {
        let text = |value: &Option<String>| {
            value.as_ref().map_or_else(
                || "none".into(),
                |value| format!("{:?}", clip(value, LABEL_LIMIT)),
            )
        };
        let point = |point: Option<Point>| point.map_or_else(|| "none".into(), |at| at.to_string());
        let (bounds, moved) = (self.bounds.to_string(), later.bounds.to_string());
        let fields = [
            (
                self.label != later.label,
                "label ",
                text(&self.label),
                text(&later.label),
            ),
            (
                self.value != later.value,
                "value ",
                text(&self.value),
                text(&later.value),
            ),
            (self.bounds != later.bounds, "", bounds, moved),
            (
                self.scroll != later.scroll,
                "scroll ",
                point(self.scroll),
                point(later.scroll),
            ),
        ];
        let (before, after) = (self.states(), later.states());
        let gone = before.iter().filter(|state| !after.contains(state));
        let new = after.iter().filter(|state| !before.contains(state));
        let renamed = self.role != later.role || self.test_id != later.test_id;
        fields
            .into_iter()
            .filter(|(changed, ..)| *changed)
            .map(|(_, name, before, after)| format!("{name}{before} -> {after}"))
            .chain(gone.map(|state| format!("-{state}")))
            .chain(new.map(|state| format!("+{state}")))
            .chain(renamed.then(|| format!("now {}", later.head())))
            .collect()
    }

    fn moved(&self, later: &OutlineNode) -> Option<[f32; 4]> {
        let same = OutlineNode {
            bounds: self.bounds,
            depth: self.depth,
            ..later.clone()
        };
        (same == *self && self.bounds != later.bounds).then_some([
            later.bounds.origin.x - self.bounds.origin.x,
            later.bounds.origin.y - self.bounds.origin.y,
            later.bounds.size.width - self.bounds.size.width,
            later.bounds.size.height - self.bounds.size.height,
        ])
    }
}

impl Display for OutlineNode {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        self.write(f)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub nodes: Vec<OutlineNode>,
}

impl Outline {
    pub fn find(&self, test_id: &str) -> Option<&OutlineNode> {
        self.nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(test_id))
    }

    pub fn test_ids(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|node| node.test_id.as_deref())
    }

    pub fn within(&self, test_id: &str) -> Outline {
        let Some(start) = self
            .nodes
            .iter()
            .position(|node| node.test_id.as_deref() == Some(test_id))
        else {
            return Outline::default();
        };
        let base = self.nodes[start].depth;
        let inside = self.nodes[start + 1..]
            .iter()
            .take_while(|node| node.depth > base);
        let nodes = self.nodes[start..=start].iter().chain(inside);
        Outline {
            nodes: nodes
                .map(|node| OutlineNode {
                    depth: node.depth - base,
                    ..node.clone()
                })
                .collect(),
        }
    }

    pub fn depth(&self, limit: usize) -> Outline {
        self.keep(|node| node.depth <= limit)
    }

    pub fn cut_off(&self) -> Vec<String> {
        let Some(window) = self.nodes.first().map(|node| node.bounds) else {
            return Vec::new();
        };
        let (mut cut, mut scrolled) = (Vec::new(), None::<usize>);
        for node in &self.nodes[1..] {
            if scrolled.is_some_and(|depth| node.depth <= depth) {
                scrolled = None;
            }
            let read = node.is_interactive() || node.role == Role::Label;
            let outside = node.bounds.origin.x < window.origin.x - FIT_SLACK
                || node.bounds.max().x > window.max().x + FIT_SLACK;
            if node.visible && read && outside && scrolled.is_none() {
                cut.push(format!("{} at {}", node.head(), node.bounds));
            }
            if node.scroll.is_some() && scrolled.is_none() {
                scrolled = Some(node.depth);
            }
        }
        cut
    }

    pub fn visible(&self) -> Outline {
        self.keep(|node| node.visible)
    }

    pub fn interactive(&self) -> Outline {
        let mut outline = self.keep(OutlineNode::is_interactive);
        for node in &mut outline.nodes {
            node.depth = 0;
        }
        outline
    }

    fn keep(&self, keep: impl Fn(&OutlineNode) -> bool) -> Outline {
        Outline {
            nodes: self
                .nodes
                .iter()
                .filter(|node| keep(node))
                .cloned()
                .collect(),
        }
    }

    pub fn digest(&self) -> u64 {
        digest(&format!("{self:#}"))
    }

    fn keyed(&self, key: u64) -> Option<&OutlineNode> {
        self.nodes.iter().find(|node| node.key == key)
    }

    pub fn diff(&self, later: &Outline) -> OutlineDiff {
        let only = |from: &Outline, other: &Outline| {
            let alone = |node: &&OutlineNode| other.keyed(node.key).is_none();
            from.nodes.iter().filter(alone).cloned().collect()
        };
        let changed = self.nodes.iter().filter_map(|node| {
            let after = later.keyed(node.key)?;
            let same = OutlineNode {
                depth: node.depth,
                ..after.clone()
            };
            (same != *node).then(|| (node.clone(), after.clone()))
        });
        OutlineDiff {
            added: only(later, self),
            removed: only(self, later),
            changed: changed.collect(),
        }
    }
}

impl Display for Outline {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        for (index, node) in self.nodes.iter().enumerate() {
            if index > 0 {
                writeln!(f)?;
            }
            write!(f, "{:width$}", "", width = node.depth * 2)?;
            node.write(f)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutlineDiff {
    pub added: Vec<OutlineNode>,
    pub removed: Vec<OutlineNode>,
    pub changed: Vec<(OutlineNode, OutlineNode)>,
}

impl OutlineDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    pub fn beyond(mut self, slack: f32) -> OutlineDiff {
        if slack > 0.0 {
            self.changed
                .retain(|(before, after)| before.travel(after).is_none_or(|by| by > slack));
        }
        self
    }

    pub fn is_motion(&self) -> bool {
        let moved = |(before, after): &(OutlineNode, OutlineNode)| before.travel(after).is_some();
        self.added.is_empty() && self.removed.is_empty() && self.changed.iter().all(moved)
    }
}

impl Display for OutlineDiff {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        if self.is_empty() {
            return write!(f, "no change");
        }
        let mut lines = Vec::new();
        lines.extend(self.removed.iter().map(|node| format!("- {node}")));
        lines.extend(self.added.iter().map(|node| format!("+ {node}")));
        let mut moves: Vec<([f32; 4], usize)> = Vec::new();
        for (before, after) in &self.changed {
            if let Some(by) = before.moved(after) {
                match moves.iter_mut().find(|(seen, _)| *seen == by) {
                    Some((_, count)) => *count += 1,
                    None => moves.push((by, 1)),
                }
            }
        }
        let grouped = |by: [f32; 4]| {
            moves
                .iter()
                .any(|(seen, count)| *seen == by && *count >= MOVED_GROUP)
        };
        for (before, after) in &self.changed {
            if before.moved(after).is_some_and(grouped) {
                continue;
            }
            let changes = before.changes(after).join(", ");
            lines.push(format!("~ {}: {changes}", after.head()));
        }
        for ([x, y, width, height], count) in moves {
            if count >= MOVED_GROUP {
                let mut line = format!("~ {count} nodes moved by {},{}", signed(x), signed(y));
                if width != 0.0 || height != 0.0 {
                    let _ = write!(line, " and resized by {},{}", signed(width), signed(height));
                }
                lines.push(line);
            }
        }
        write!(f, "{}", lines.join("\n"))
    }
}

pub(crate) fn digest<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn signed(value: f32) -> String {
    format!("{:+}", (value * 10.0).round() / 10.0)
}

fn clip(text: &str, limit: usize) -> String {
    let flat = text.replace('\n', " ");
    if flat.chars().count() <= limit {
        return flat;
    }
    let kept: String = flat.chars().take(limit).collect();
    format!("{kept}…")
}

fn kebab(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    for (index, character) in name.chars().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            out.push('-');
        }
        out.push(character.to_ascii_lowercase());
    }
    out
}
