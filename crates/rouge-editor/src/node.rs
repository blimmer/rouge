use crate::attrs::{AttrValue, Attrs};
use crate::id::BlockId;
use crate::line_ending::LineEnding;
use crate::marks::{ATOM_STR, Atom, Mark, Ranged};
use crate::schema::KindId;
use std::borrow::Cow;
use std::mem::take;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Node {
    pub(crate) kind: KindId,
    pub(crate) attrs: Attrs,
    pub(crate) text: String,
    pub(crate) marks: Vec<Ranged<Mark>>,
    pub(crate) atoms: Vec<(usize, Atom)>,
    pub(crate) depth: usize,
    pub(crate) children: Vec<Node>,
}

impl Node {
    pub fn new(kind: KindId) -> Self {
        Self {
            kind,
            attrs: Attrs::new(),
            text: String::new(),
            marks: Vec::new(),
            atoms: Vec::new(),
            depth: 0,
            children: Vec::new(),
        }
    }

    pub fn kind(&self) -> KindId {
        self.kind
    }

    pub fn content(&self) -> &str {
        &self.text
    }

    pub fn attrs(&self) -> &Attrs {
        &self.attrs
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.text = match LineEnding::normalize(&text) {
            Cow::Borrowed(_) => text,
            Cow::Owned(normalized) => normalized,
        };
        self
    }

    pub fn attr(mut self, name: impl Into<Arc<str>>, value: impl Into<AttrValue>) -> Self {
        self.attrs = self.attrs.with(name, value);
        self
    }

    pub fn mark(mut self, range: Range<usize>, mark: Mark) -> Self {
        self.marks.push(Ranged::new(range, mark));
        self
    }

    pub fn atom(mut self, byte: usize, atom: Atom) -> Self {
        if self.text.is_char_boundary(byte) {
            self.text.insert_str(byte, ATOM_STR);
            self.atoms.push((byte, atom));
        }
        self
    }

    pub fn at_depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    pub fn child(mut self, node: Node) -> Self {
        self.children.push(node);
        self
    }

    pub(crate) fn flatten(mut self, depth: usize, out: &mut Vec<Node>) {
        self.depth += depth;
        let (depth, children) = (self.depth + 1, take(&mut self.children));
        out.push(self);
        for child in children {
            child.flatten(depth, out);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Fragment {
    pub(crate) nodes: Vec<Node>,
}

impl Fragment {
    pub fn from_nodes(nodes: impl IntoIterator<Item = Node>) -> Self {
        let mut flat = Vec::new();
        for node in nodes {
            node.flatten(0, &mut flat);
        }
        Self { nodes: flat }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Before(BlockId),
    After(BlockId),
    In(BlockId),
    End,
}
