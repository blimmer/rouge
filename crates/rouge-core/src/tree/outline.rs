use super::{ElementId, Tree};
use crate::access::{Action, Role};
use crate::outline::{Outline, OutlineNode};
use rouge_render::Point;
use slotmap::Key;
use std::borrow::Cow;
use std::rc::Rc;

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
        let mut nodes = Vec::new();
        let mut pending = vec![(self.root, 0, Rc::<str>::from(""))];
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
            let shown = id == self.root || node.test_id.is_some() || !quiet;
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
