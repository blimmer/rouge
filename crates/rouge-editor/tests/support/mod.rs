#![allow(dead_code)]

use rouge_editor::{
    Allowed, AtomKindId, AtomSpec, AttrKind, AttrSpec, BlockId, Document, EditError, Editor,
    Filter, KindId, KindSpec, MarkId, MarkSpec, Node, ReplicaId, Schema, SchemaError, Selection,
    TextModel, Transaction, Update, ViewId,
};
use std::error::Error;
use std::sync::Arc;

pub(crate) type TestResult = Result<(), Box<dyn Error>>;

pub(crate) struct Kinds {
    pub(crate) schema: Arc<Schema>,
    pub(crate) paragraph: KindId,
    pub(crate) heading: KindId,
    pub(crate) item: KindId,
    pub(crate) code: KindId,
    pub(crate) divider: KindId,
    pub(crate) bold: MarkId,
    pub(crate) italic: MarkId,
    pub(crate) link: MarkId,
    pub(crate) inline_code: MarkId,
    pub(crate) mention: AtomKindId,
}

impl Kinds {
    pub(crate) fn new() -> Result<Self, SchemaError> {
        let mut schema = Schema::builder();
        let bold = schema.mark(MarkSpec::new("bold"));
        let italic = schema.mark(MarkSpec::new("italic"));
        let link = schema.mark(MarkSpec::new("link").inclusive(false));
        let inline_code = schema.mark(
            MarkSpec::new("inline_code")
                .inclusive(false)
                .excludes(Allowed::only(["bold", "italic", "link"])),
        );
        let mention =
            schema.atom(AtomSpec::new("mention").attr(AttrSpec::new("user", AttrKind::Text)));
        let paragraph = schema.kind(KindSpec::new("paragraph", TextModel::Text));
        let heading = schema.kind(
            KindSpec::new("heading", TextModel::Text)
                .marks(Allowed::only(["link"]))
                .split_into("paragraph")
                .attr(AttrSpec::new("level", AttrKind::Int).default_value(1)),
        );
        let item = schema.kind(KindSpec::new("item", TextModel::Text));
        let code = schema.kind(KindSpec::new("code", TextModel::Text).marks(Allowed::None));
        let divider = schema.kind(KindSpec::new("divider", TextModel::None));
        Ok(Self {
            schema: schema.build()?,
            paragraph,
            heading,
            item,
            code,
            divider,
            bold,
            italic,
            link,
            inline_code,
            mention,
        })
    }

    pub(crate) fn paragraph(&self, text: &str) -> Node {
        Node::new(self.paragraph).text(text)
    }

    pub(crate) fn item(&self, text: &str) -> Node {
        Node::new(self.item).text(text)
    }

    pub(crate) fn document(
        &self,
        nodes: impl IntoIterator<Item = Node>,
    ) -> Result<Document, EditError> {
        Document::new(ReplicaId::new(1), self.schema.clone(), nodes)
    }
}

pub(crate) struct SceneBuilder {
    editor: Editor,
    caret: usize,
}

impl SceneBuilder {
    pub(crate) fn caret(mut self, at: usize) -> Self {
        self.caret = at;
        self
    }

    pub(crate) fn filter<T: Filter>(mut self, filter: T) -> Self {
        self.editor = self.editor.with_filter(filter);
        self
    }

    pub(crate) fn build(mut self) -> Result<Scene, EditError> {
        let view = self.editor.attach(Selection::caret(self.caret))?;
        Ok(Scene {
            editor: self.editor,
            view,
        })
    }
}

pub(crate) struct Scene {
    pub(crate) editor: Editor,
    pub(crate) view: ViewId,
}

impl Scene {
    pub(crate) fn source(text: &str) -> SceneBuilder {
        Self::document(Document::source(ReplicaId::new(1), text))
    }

    pub(crate) fn document(doc: Document) -> SceneBuilder {
        SceneBuilder {
            editor: Editor::new(doc),
            caret: 0,
        }
    }

    pub(crate) fn doc(&self) -> &Document {
        self.editor.document()
    }

    pub(crate) fn edit(
        &mut self,
        f: impl FnOnce(&mut Transaction) -> Result<(), EditError>,
    ) -> Result<Update, EditError> {
        self.editor.edit(self.view, f)
    }

    pub(crate) fn insert(&mut self, at: usize, text: &str) -> Result<Update, EditError> {
        self.edit(|tx| tx.replace(at..at, text))
    }

    pub(crate) fn undo(&mut self) -> Option<Update> {
        self.editor.undo(self.view)
    }

    pub(crate) fn redo(&mut self) -> Option<Update> {
        self.editor.redo(self.view)
    }

    pub(crate) fn text(&self) -> String {
        self.doc().text().to_string()
    }

    pub(crate) fn outline(&self) -> Vec<String> {
        outline(self.doc())
    }

    pub(crate) fn block(&self, index: usize) -> Result<BlockId, EditError> {
        let block = self.doc().block_at(index).ok_or(EditError::InvalidRange)?;
        Ok(block.id())
    }

    pub(crate) fn start(&self, index: usize) -> Result<usize, EditError> {
        let block = self.doc().block_at(index).ok_or(EditError::InvalidRange)?;
        Ok(block.range().start)
    }

    pub(crate) fn caret(&self) -> Result<usize, EditError> {
        Ok(self.editor.selection(self.view)?.primary().head)
    }
}

pub(crate) struct Cluster {
    pub(crate) peers: Vec<Scene>,
}

impl Cluster {
    pub(crate) fn new(doc: &Document, peers: u64) -> Result<Self, EditError> {
        let peers = (1..=peers)
            .map(|replica| Scene::document(doc.fork(ReplicaId::new(replica))).build())
            .collect::<Result<_, _>>()?;
        Ok(Self { peers })
    }

    pub(crate) fn deliver(&mut self, from: usize, to: usize) {
        let since = self.peers[to].editor.version().clone();
        let batch = self.peers[from].doc().ops_since(&since);
        self.peers[to].editor.apply_remote(batch);
    }

    pub(crate) fn settle(&mut self) {
        for _ in 0..2 {
            for from in 0..self.peers.len() {
                for to in 0..self.peers.len() {
                    if from != to {
                        self.deliver(from, to);
                    }
                }
            }
        }
    }

    pub(crate) fn converged(&self) -> Option<Vec<String>> {
        let first = self.peers.first().map(|peer| describe(peer.doc()))?;
        self.peers
            .iter()
            .all(|peer| describe(peer.doc()) == first)
            .then_some(first)
    }
}

pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        if bound == 0 {
            0
        } else {
            (self.0 as usize) % bound
        }
    }
}

pub(crate) fn outline(doc: &Document) -> Vec<String> {
    doc.blocks()
        .map(|block| {
            let kind = doc.schema().kind(block.kind()).map_or("?", KindSpec::name);
            format!("{}{kind}:{}", "  ".repeat(block.depth()), block.text())
        })
        .collect()
}

pub(crate) fn describe(doc: &Document) -> Vec<String> {
    doc.blocks()
        .map(|block| {
            let kind = doc.schema().kind(block.kind()).map_or("?", KindSpec::name);
            let marks: Vec<_> = block
                .marks()
                .into_iter()
                .map(|mark| (mark.range, mark.value.kind, mark.value.attrs))
                .collect();
            format!(
                "{}{kind}:{} {:?} {marks:?} {:?}",
                "  ".repeat(block.depth()),
                block.text(),
                block.attrs(),
                block.atoms()
            )
        })
        .collect()
}
