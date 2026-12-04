use crate::support::{Kinds, TestResult, block, outline};
use rouge_editor::testing::Peer;
use rouge_editor::{
    Atom, Attrs, Bias, BlockId, Document, EditError, LineEnding, Mark, Node, Point, ReplicaId,
    Utf16Point,
};

#[test]
fn blocks_are_the_lines_of_one_text_with_kinds_attrs_and_depth() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([
        Node::new(kinds.heading).text("Title").attr("level", 2),
        kinds
            .item("one")
            .child(kinds.item("nested").child(kinds.item("deep"))),
        kinds.paragraph("tail"),
    ])?;

    assert_eq!(doc.text().to_string(), "Title\none\nnested\ndeep\ntail");
    assert_eq!(
        outline(&doc),
        [
            "heading:Title",
            "item:one",
            "  item:nested",
            "    item:deep",
            "paragraph:tail"
        ]
    );
    assert_eq!(doc.block_count(), 5);
    let heading = doc.block_at(0).ok_or("heading")?;
    assert_eq!(heading.id(), BlockId::FIRST);
    assert_eq!(heading.attrs(), Attrs::new().with("level", 2));
    let nested = doc.block_at(2).ok_or("nested")?;
    assert_eq!(doc.block(nested.id())?.index(), 2);
    assert_eq!(nested.range(), 10..16);
    assert_eq!(doc.block_containing(12)?.id(), nested.id());
    assert_eq!(doc.clip_offset(Point::new(2, 3), Bias::Left), 13);
    Ok(())
}

#[test]
fn a_source_document_is_plain_lines_with_no_block_metadata() -> TestResult {
    let doc = Document::source(ReplicaId::new(1), "fn main() {\r\n    🦀\r\n}");
    assert_eq!(outline(&doc), ["code:fn main() {", "code:    🦀", "code:}"]);
    assert_eq!(doc.text().to_string(), "fn main() {\n    🦀\n}");
    assert_eq!(doc.line_ending(), LineEnding::Windows);
    assert_eq!(doc.offset_to_utf16_point(20), Utf16Point::new(1, 6));
    assert_eq!(
        doc.ops_since(&Document::source(ReplicaId::new(2), "").version().clone())
            .len(),
        1
    );
    Ok(())
}

#[test]
fn snapshot_conversions_clip_and_accept_offsets_points_and_anchors() -> TestResult {
    let mut scene = Peer::builder(Document::source(ReplicaId::new(1), "a🦀\nsecond")).build()?;
    let doc = scene.doc();
    assert_eq!(doc.offset_to_point(2), Point::new(0, 1));
    assert_eq!(doc.offset_to_point(99), Point::new(1, 6));
    assert_eq!(doc.offset_to_utf16_point(5), Utf16Point::new(0, 3));
    assert_eq!(doc.clip_offset(Point::new(0, 99), Bias::Left), 5);
    assert_eq!((doc.line_range(1), doc.line_range(9)), (6..12, 6..12));
    assert_eq!(doc.line_len(0), 5);
    assert!(doc.contains_str_at(Point::new(1, 0), "sec"));
    assert!(!doc.contains_str_at(10, "ndx"));

    let second = doc.anchor_after(6);
    scene.insert(0, ">")?;
    let doc = scene.doc();
    assert_eq!(doc.offset_to_point(second), Point::new(1, 0));
    let text: String = doc
        .text_for_range(second..doc.anchor_before(Point::new(1, 3)))
        .collect();
    assert_eq!(text, "sec");
    Ok(())
}

#[test]
fn document_marks_and_atoms_are_absolute_and_block_ones_are_local() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds.paragraph("one"), kinds.paragraph("some bold")])?;
    let mut scene = Peer::builder(doc).build()?;
    scene.edit(|tx| tx.add_mark(9..13, Mark::new(kinds.bold)))?;
    assert_eq!(scene.doc().marks(4..13)[0].range, 9..13);
    let block = scene.doc().block_at(1).ok_or("block")?;
    assert_eq!(block.marks()[0].range, 5..9);
    Ok(())
}

#[test]
fn schemas_reject_text_in_textless_kinds_bad_attrs_and_disallowed_marks() -> TestResult {
    let kinds = Kinds::new()?;
    let invalid = EditError::InvalidStructure;
    let divider = Node::new(kinds.divider);
    assert_eq!(
        kinds.document([divider.clone().text("x")]).err(),
        Some(invalid)
    );
    let heading = Node::new(kinds.heading).attr("level", "big");
    assert_eq!(kinds.document([heading]).err(), Some(invalid));
    let marked = Node::new(kinds.code)
        .text("let")
        .mark(0..3, Mark::new(kinds.bold));
    assert_eq!(kinds.document([marked]).err(), Some(invalid));
    let overflow = kinds.paragraph("ab").mark(0..9, Mark::new(kinds.bold));
    assert_eq!(
        kinds.document([overflow]).err(),
        Some(EditError::InvalidRange)
    );

    let mut scene = Peer::builder(kinds.document([divider, kinds.paragraph("p")])?).build()?;
    assert_eq!(scene.insert(0, "x").err(), Some(invalid));
    assert_eq!(outline(scene.doc()), ["divider:", "paragraph:p"]);
    Ok(())
}

#[test]
fn marks_a_kind_disallows_are_hidden_when_read_but_kept_in_the_document() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds.paragraph("bold text"), kinds.paragraph("plain")])?;
    let mut scene = Peer::builder(doc).build()?;
    let (first, second) = (block(scene.doc(), 0)?, block(scene.doc(), 1)?);
    scene.edit(|tx| tx.add_mark(0..12, Mark::new(kinds.bold)))?;
    assert_eq!(ranges(&scene, first)?, [(0, 9)]);
    assert_eq!(ranges(&scene, second)?, [(0, 2)]);

    scene.edit(|tx| tx.retype(first, kinds.code, Attrs::new()))?;
    assert_eq!(ranges(&scene, first)?, []);
    assert_eq!(ranges(&scene, second)?, [(0, 2)]);
    assert_eq!(scene.doc().marks(0..15).len(), 1);

    scene.undo();
    assert_eq!(ranges(&scene, first)?, [(0, 9)]);
    Ok(())
}

#[test]
fn depth_never_jumps_more_than_one_level_below_the_block_above() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds
        .item("a")
        .child(kinds.item("b").child(kinds.item("c")))])?;
    let mut scene = Peer::builder(doc).build()?;
    let middle = block(scene.doc(), 1)?;
    scene.edit(|tx| tx.join(middle))?;
    assert_eq!(outline(scene.doc()), ["item:ab", "  item:c"]);
    Ok(())
}

#[test]
fn slices_copy_kinds_marks_and_atoms_between_documents() -> TestResult {
    let kinds = Kinds::new()?;
    let user = Attrs::new().with("user", "ada");
    let doc = kinds.document([
        kinds
            .paragraph("hello world")
            .mark(6..11, Mark::new(kinds.bold)),
        Node::new(kinds.heading)
            .text("Title")
            .atom(5, Atom::new(kinds.mention).with_attrs(user.clone())),
    ])?;
    let slice = doc.slice(6..20)?;
    assert_eq!(slice.nodes().len(), 2);
    assert_eq!(slice.nodes()[0].content(), "world");

    let target = kinds.document([kinds.paragraph("[]")])?;
    let mut scene = Peer::builder(target).build()?;
    scene.edit(|tx| tx.paste(1..1, &slice).map(|_| ()))?;
    assert_eq!(
        outline(scene.doc()),
        ["paragraph:[world", "heading:Title\u{fffc}]"]
    );
    assert_eq!(ranges(&scene, block(scene.doc(), 0)?)?, [(1, 6)]);
    let atoms = scene.doc().block_at(1).ok_or("heading")?.atoms();
    assert_eq!(atoms.len(), 1);
    assert_eq!(
        (atoms[0].0, atoms[0].1.kind, &atoms[0].1.attrs),
        (5, kinds.mention, &user)
    );
    Ok(())
}

fn ranges(scene: &Peer, block: BlockId) -> Result<Vec<(usize, usize)>, EditError> {
    let marks = scene.doc().block(block)?.marks();
    Ok(marks
        .into_iter()
        .map(|mark| (mark.range.start, mark.range.end))
        .collect())
}
