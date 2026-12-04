use super::{ElementId, Tree};
use crate::access::{Action, Role};
use crate::canvas::PaintOp;
use crate::inspect::{Target, round};
use crate::outline::{Outline, OutlineNode};
use rouge_render::{Point, Rect};
use slotmap::Key;
use std::borrow::Cow;
use std::iter::successors;
use std::rc::Rc;

const TEXT_TARGET: usize = 40;

const ACTIONS: [Action; 7] = [
    Action::Click,
    Action::Focus,
    Action::Increment,
    Action::Decrement,
    Action::SetValue,
    Action::ReplaceSelectedText,
    Action::ScrollIntoView,
];

impl Tree {
    pub(crate) fn outline(&self) -> Outline {
        self.outline_from(self.root)
    }

    fn outline_from(&self, from: ElementId) -> Outline {
        let mut nodes = Vec::new();
        let mut pending = vec![(from, 0, Rc::<str>::from(""))];
        while let Some((id, depth, named)) = pending.pop() {
            let element = &self.elements[id];
            if element.inaccessible() {
                continue;
            }
            let node = self.outline_node(id, depth);
            let label = node.label.as_deref().unwrap_or("");
            let quiet = match node.role {
                Role::GenericContainer => true,
                Role::Label => label.is_empty() || named.contains(label),
                _ => false,
            };
            let shown = id == from || node.test_id.is_some() || !quiet;
            let named = if shown && !label.is_empty() {
                Rc::from(label)
            } else {
                named
            };
            let below = depth + usize::from(shown);
            let children = element.children.iter().rev();
            pending.extend(children.map(|id| (*id, below, named.clone())));
            if shown {
                nodes.push(node);
            }
        }
        Outline { nodes }
    }

    pub(crate) fn inspect_named(&self, name: &str, index: usize) -> Option<String> {
        let (id, _) = self.named_rects(name).nth(index)?;
        Some(self.inspect(id))
    }

    pub(crate) fn inspect_at(&self, point: Point) -> Option<String> {
        Some(self.inspect(*self.hit_test(point).last()?))
    }

    fn inspect(&self, id: ElementId) -> String {
        let parents = successors(self.elements[id].parent, |id| self.elements[*id].parent);
        let named = parents.filter_map(|id| {
            let node = self.outline_node(id, 0);
            let plain = node.role == Role::GenericContainer && node.test_id.is_none();
            (!plain || id == self.root).then(|| node.head())
        });
        let inside: Vec<String> = named.collect();
        let mut lines = self.outline_from(id).to_string();
        if !inside.is_empty() {
            let rest = lines.find('\n').unwrap_or(lines.len());
            lines.insert_str(rest, &format!("\n  in {}", inside.join(" < ")));
        }
        lines
    }

    pub(crate) fn target_at(&self, point: Point) -> Target {
        let path = self.hit_test(point);
        let receiver = |path: &[ElementId]| {
            let receives = |id: &&ElementId| {
                let node = self.access_node(**id);
                node.supports_action(Action::Click) || node.supports_action(Action::Focus)
            };
            path.iter().rev().find(receives).or(path.last()).copied()
        };
        let wanted = receiver(&path);
        let same = |at: Point| wanted.is_some() && receiver(&self.hit_test(at)) == wanted;
        let deepest = path.last().copied();
        let region = deepest.and_then(|id| {
            let canvas = self.elements[id].kind.canvas();
            let names = canvas.into_iter().flat_map(|canvas| &canvas.ops);
            let names = names.filter_map(|op| match op {
                PaintOp::Region { name, .. } => Some(name.as_str()),
                PaintOp::Text(run) => run.run.name.as_deref(),
                _ => None,
            });
            names.rev().find_map(|name| {
                let (index, _) = self
                    .indexed(name, id)
                    .find(|(_, rect)| rect.contains(point))?;
                Some(Target::Id(name.to_owned(), index))
            })
        });
        let ancestors = || {
            path.iter().rev().filter_map(|id| {
                let name = self.test_id(*id)?.into_owned();
                let (index, rect) = self.indexed(&name, *id).next()?;
                Some((name, index, rect))
            })
        };
        let named = || {
            ancestors().find_map(|(name, index, rect)| {
                same(rect.center()).then_some(Target::Id(name, index))
            })
        };
        let text = || {
            let content = &self.elements[deepest?].kind.text()?.content;
            let short = !content.is_empty() && content.len() <= TEXT_TARGET;
            let center = self.text_bounds(content).filter(|_| short)?.center();
            (!content.contains('\n') && same(center)).then(|| Target::Text(content.clone()))
        };
        let within = || {
            let (name, index, rect) = ancestors().next()?;
            Some(Target::Within(name, index, round(point - rect.origin)))
        };
        region
            .or_else(named)
            .or_else(text)
            .or_else(within)
            .unwrap_or(Target::Point(round(point)))
    }

    fn indexed<'a>(
        &'a self,
        name: &'a str,
        owner: ElementId,
    ) -> impl Iterator<Item = (usize, Rect)> + 'a {
        let rects = self.named_rects(name).enumerate();
        let mine = rects.filter(move |(_, (id, _))| *id == owner);
        mine.map(move |(index, (_, rect))| (index, self.to_window(owner, rect)))
    }

    pub(crate) fn describe(&self, id: ElementId) -> String {
        let mut current = Some(id).filter(|id| self.elements.contains_key(*id));
        let mut inside = false;
        while let Some(at) = current {
            let node = self.outline_node(at, 0);
            let plain = node.role == Role::GenericContainer && node.test_id.is_none();
            if !plain || at == self.root {
                let head = node.head();
                return if inside {
                    format!("div in {head}")
                } else {
                    head
                };
            }
            inside = true;
            current = self.elements[at].parent;
        }
        "removed element".into()
    }

    fn outline_node(&self, id: ElementId, depth: usize) -> OutlineNode {
        let node = self.access_node(id);
        let role = node.role();
        let text = |text: Option<&str>| text.filter(|text| !text.is_empty()).map(str::to_owned);
        let (label, value) = if role == Role::Label {
            (text(node.value()).or_else(|| text(node.label())), None)
        } else {
            (text(node.label()), text(node.value()))
        };
        let bounds = self.window_bounds(id);
        let scroll = node.scroll_x().zip(node.scroll_y());
        OutlineNode {
            depth,
            role,
            test_id: self.test_id(id).map(Cow::into_owned),
            label,
            value,
            placeholder: text(node.placeholder()),
            bounds,
            visible: id == self.root || !self.paint_region(id).bounds.is_empty(),
            focused: self.focused == Some(id),
            disabled: node.is_disabled(),
            toggled: node.toggled(),
            selected: node.is_selected(),
            expanded: node.is_expanded(),
            scroll: scroll.map(|(x, y)| Point::new(x as f32, y as f32)),
            actions: ACTIONS
                .into_iter()
                .filter(|action| node.supports_action(*action))
                .collect(),
            key: id.data().as_ffi(),
        }
    }
}
