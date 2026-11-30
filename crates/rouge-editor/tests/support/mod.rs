#![allow(dead_code)]

use rouge_editor::testing::Cluster;
use rouge_editor::{
    Allowed, AtomKindId, AtomSpec, AttrKind, AttrSpec, BlockId, Document, EditError, KindId,
    KindSpec, MarkId, MarkSpec, Node, ReplicaId, Schema, SchemaError, TextModel,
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

pub(crate) fn source(text: &str) -> Document {
    Document::source(ReplicaId::new(1), text)
}

pub(crate) fn block(doc: &Document, index: usize) -> Result<BlockId, EditError> {
    let block = doc.block_at(index).ok_or(EditError::InvalidRange)?;
    Ok(block.id())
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

pub(crate) fn converged(cluster: &Cluster) -> Option<Vec<String>> {
    let first = describe(cluster.peers.first()?.doc());
    cluster
        .peers
        .iter()
        .all(|peer| describe(peer.doc()) == first)
        .then_some(first)
}
