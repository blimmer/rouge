use crate::support::{Kinds, TestResult, converged};
use rouge_editor::testing::{Cluster, Peer};
use rouge_editor::{Attrs, Document, EditError, Mark, MarkId, Node};

#[test]
fn inclusive_marks_grow_at_their_end_and_exclusive_marks_do_not() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("bold link")])?).build()?;
    let href = Attrs::new().with("href", "https://example.com");
    scene.edit(|tx| {
        tx.add_mark(0..4, Mark::new(kinds.bold))?;
        tx.add_mark(5..9, Mark::new(kinds.link).with_attrs(href.clone()))
    })?;
    scene.insert(9, "!")?;
    scene.insert(4, "er")?;
    scene.insert(0, ">")?;
    assert_eq!(scene.text(), ">bolder link!");
    assert_eq!(spans(scene.doc(), kinds.bold), [(1, 7)]);
    assert_eq!(spans(scene.doc(), kinds.link), [(8, 12)]);
    Ok(())
}

#[test]
fn excluding_marks_displace_what_they_cover_and_undo_restores_it() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("0123456789")])?).build()?;
    scene.edit(|tx| tx.add_mark(0..10, Mark::new(kinds.bold)))?;
    scene.edit(|tx| tx.add_mark(3..6, Mark::new(kinds.inline_code)))?;
    assert_eq!(spans(scene.doc(), kinds.bold), [(0, 3), (6, 10)]);
    assert_eq!(spans(scene.doc(), kinds.inline_code), [(3, 6)]);

    scene.undo();
    assert_eq!(spans(scene.doc(), kinds.bold), [(0, 10)]);
    assert_eq!(spans(scene.doc(), kinds.inline_code), []);

    scene.edit(|tx| tx.remove_mark(2..4, kinds.bold))?;
    assert_eq!(spans(scene.doc(), kinds.bold), [(0, 2), (4, 10)]);
    scene.undo();
    assert_eq!(spans(scene.doc(), kinds.bold), [(0, 10)]);
    Ok(())
}

#[test]
fn marks_survive_deleting_and_restoring_their_text() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("keep mark")])?).build()?;
    scene.edit(|tx| tx.add_mark(5..9, Mark::new(kinds.italic)))?;
    scene.edit(|tx| tx.replace(4..9, ""))?;
    assert_eq!(spans(scene.doc(), kinds.italic), []);
    scene.undo();
    assert_eq!(spans(scene.doc(), kinds.italic), [(5, 9)]);
    Ok(())
}

#[test]
fn marks_validate_their_kind_and_range() -> TestResult {
    let kinds = Kinds::new()?;
    let heading = Node::new(kinds.heading).text("Title");
    let mut scene = Peer::builder(kinds.document([heading])?).build()?;
    let bold = scene.edit(|tx| tx.add_mark(0..5, Mark::new(kinds.bold)));
    assert_eq!(bold.err(), Some(EditError::InvalidStructure));
    let range = scene.edit(|tx| tx.add_mark(0..9, Mark::new(kinds.link)));
    assert_eq!(range.err(), Some(EditError::InvalidRange));
    scene.edit(|tx| tx.add_mark(2..2, Mark::new(kinds.link)))?;
    assert_eq!(scene.doc().marks(0..5).len(), 0);
    Ok(())
}

#[test]
fn a_mark_and_concurrent_typing_inside_it_converge() -> TestResult {
    let kinds = Kinds::new()?;
    let mut cluster = Cluster::builder(&kinds.document([kinds.paragraph("abcdef")])?)
        .forks(1)
        .build()?;
    cluster.peers[0].edit(|tx| tx.add_mark(1..5, Mark::new(kinds.bold)))?;
    cluster.peers[1].insert(3, "XY")?;
    cluster.peers[1].edit(|tx| tx.add_mark(0..2, Mark::new(kinds.italic)))?;
    cluster.settle();

    assert!(converged(&cluster).is_some());
    assert_eq!(cluster.peers[0].text(), "abcXYdef");
    assert_eq!(spans(cluster.peers[1].doc(), kinds.bold), [(1, 7)]);
    assert_eq!(spans(cluster.peers[0].doc(), kinds.italic), [(0, 2)]);
    Ok(())
}

#[test]
fn marking_across_blocks_applies_to_the_ones_that_allow_the_mark() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([
        Node::new(kinds.heading).text("Title"),
        kinds.paragraph("body"),
    ])?;
    let mut scene = Peer::builder(doc).build()?;
    let end = scene.text().len();
    scene.edit(|tx| tx.add_mark(0..end, Mark::new(kinds.bold)))?;
    assert_eq!(spans(scene.doc(), kinds.bold), [("Title\n".len(), end)]);
    Ok(())
}

fn spans(doc: &Document, kind: MarkId) -> Vec<(usize, usize)> {
    let marks = doc.marks(0..doc.text().len_bytes());
    marks
        .into_iter()
        .filter(|mark| mark.value.kind == kind)
        .map(|mark| (mark.range.start, mark.range.end))
        .collect()
}
