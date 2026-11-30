use crate::support::{Kinds, TestResult, block, converged, source};
use rouge_editor::testing::{Cluster, Peer};
use rouge_editor::{
    Bias, BlockChange, BlockId, Edit, EditError, Filter, HistoryMode, Mark, Origin, Selection,
    SelectionRange, Transaction,
};

#[test]
fn merged_typing_undoes_as_one_group_until_the_group_is_sealed() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    typed(&mut scene, "ab", HistoryMode::Merge)?;
    scene.editor.seal_history();
    typed(&mut scene, "cd", HistoryMode::Merge)?;
    assert_eq!(scene.text(), "abcd");

    assert_eq!(
        scene.undo().map(|update| update.origin()),
        Some(Origin::Undo)
    );
    assert_eq!((scene.text().as_str(), scene.caret()?), ("ab", 2));
    scene.undo();
    assert_eq!(scene.text(), "");
    scene.redo();
    scene.redo();
    assert_eq!((scene.text().as_str(), scene.caret()?), ("abcd", 4));
    assert!(scene.redo().is_none());
    Ok(())
}

#[test]
fn merging_never_joins_another_views_entry_and_rollback_discards_redo() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    let other = scene.editor.attach(Selection::caret(0))?;
    typed(&mut scene, "a", HistoryMode::Merge)?;
    scene.editor.edit(other, |tx| {
        tx.history(HistoryMode::Merge);
        tx.replace(1..1, "b")
    })?;
    scene.undo();
    assert_eq!(scene.text(), "a");

    scene.editor.rollback(scene.view);
    assert_eq!(scene.text(), "");
    assert!(scene.redo().is_some(), "the first undo is still redoable");
    scene.editor.clear_history();
    assert!(scene.undo().is_none());
    assert!(scene.redo().is_none());
    Ok(())
}

#[test]
fn undo_only_reverts_this_replicas_changes() -> TestResult {
    let kinds = Kinds::new()?;
    let mut cluster = Cluster::builder(&kinds.document([kinds.paragraph("base")])?)
        .forks(1)
        .build()?;
    cluster.peers[0].insert(4, " mine")?;
    cluster.peers[1].insert(0, "theirs ")?;
    cluster.peers[1].edit(|tx| tx.add_mark(0..6, Mark::new(kinds.bold)))?;
    cluster.settle();

    cluster.peers[0].undo();
    cluster.settle();
    assert_eq!(cluster.peers[1].text(), "theirs base");
    assert_eq!(cluster.peers[0].doc().marks(0..11).len(), 1);
    cluster.peers[0].redo();
    cluster.settle();
    assert_eq!(converged(&cluster).ok_or("diverged")?.len(), 1);
    assert_eq!(cluster.peers[1].text(), "theirs base mine");
    Ok(())
}

#[test]
fn filters_can_reject_extend_or_replace_a_transaction() -> TestResult {
    let mut scene = Peer::builder(source("ab"))
        .filter(Upper)
        .filter(NoDigits)
        .build()?;
    scene.insert(2, "c")?;
    assert_eq!(scene.text(), "abC");
    assert_eq!(scene.insert(0, "1").err(), Some(EditError::Rejected));
    assert_eq!(scene.text(), "abC");
    scene.undo();
    assert_eq!(scene.text(), "ab");
    Ok(())
}

#[test]
fn updates_report_an_exact_patch_and_which_blocks_changed() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds.paragraph("one two"), kinds.paragraph("three")])?;
    let mut scene = Peer::builder(doc).build()?;
    let (first, second) = (block(scene.doc(), 0)?, block(scene.doc(), 1)?);

    let split = scene.edit(|tx| tx.split(3).map(|_| ()))?;
    let new = block(scene.doc(), 1)?;
    let edit = Edit {
        old: 3..3,
        new: 3..4,
    };
    assert_eq!(split.patch().edits(), [edit]);
    assert!(
        split
            .changes()
            .contains(&BlockChange::Split { block: first, new })
    );
    assert_eq!(split.before().text().to_string(), "one two\nthree");

    let join = scene.edit(|tx| {
        tx.join(new)?;
        tx.replace(0..1, "O")
    })?;
    let edits = [
        Edit {
            old: 0..1,
            new: 0..1,
        },
        Edit {
            old: 3..4,
            new: 3..3,
        },
    ];
    assert_eq!(join.patch().edits(), edits);
    assert!(join.changes().contains(&BlockChange::Joined {
        into: first,
        from: new
    }));
    assert!(join.changes().contains(&BlockChange::Text { block: first }));

    let styled = scene.edit(|tx| {
        tx.add_mark(8..13, Mark::new(kinds.bold))?;
        tx.set_attr(BlockId::FIRST, "note", Some(true.into()))
    })?;
    assert!(styled.patch().is_empty());
    let expected = [
        BlockChange::Marks { block: second },
        BlockChange::Attrs { block: first },
    ];
    assert_eq!(styled.changes(), expected);
    Ok(())
}

#[test]
fn stored_marks_style_the_next_typed_text_until_the_caret_moves() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("ab")])?).build()?;
    scene.edit(|tx| {
        tx.set_stored_marks(vec![Mark::new(kinds.italic)]);
        Ok(())
    })?;
    scene.edit(|tx| {
        tx.replace(1..1, "X")?;
        tx.select(Selection::caret(2));
        Ok(())
    })?;
    assert_eq!(scene.doc().marks(0..3)[0].range, 1..2);
    assert_eq!(scene.editor.stored_marks(scene.view)?.len(), 1);

    scene.edit(|tx| {
        tx.select(Selection::caret(0));
        Ok(())
    })?;
    assert_eq!(scene.editor.stored_marks(scene.view)?, []);
    Ok(())
}

#[test]
fn selections_and_anchors_follow_remote_edits() -> TestResult {
    let kinds = Kinds::new()?;
    let mut cluster = Cluster::builder(&kinds.document([kinds.paragraph("hello world")])?)
        .forks(1)
        .build()?;
    let ranges = [SelectionRange::new(11, 6), SelectionRange::caret(0)];
    cluster.peers[0].edit(|tx| {
        tx.select(Selection::new(ranges, 0)?);
        Ok(())
    })?;
    let left = cluster.peers[0].doc().anchor_at(5, Bias::Left)?;
    let right = cluster.peers[0].doc().anchor_at(5, Bias::Right)?;

    cluster.peers[1].insert(5, ",")?;
    cluster.peers[1].insert(0, ">> ")?;
    cluster.peers[1].edit(|tx| tx.replace(10..12, ""))?;
    cluster.settle();

    let peer = &cluster.peers[0];
    assert_eq!(peer.text(), ">> hello, rld");
    assert_eq!(
        (peer.doc().resolve(left), peer.doc().resolve(right)),
        (8, 9)
    );
    let selection = peer.editor.selection(peer.view)?;
    assert_eq!(selection.primary(), SelectionRange::new(13, 10));
    assert_eq!(selection.ranges()[0], SelectionRange::caret(3));
    assert_eq!(selection.primary_index(), 1);
    Ok(())
}

struct Upper;

impl Filter for Upper {
    fn filter(&self, transaction: &mut Transaction) -> Result<(), EditError> {
        let text = transaction.doc().text().to_string();
        match text.char_indices().find(|(_, c)| *c == 'c') {
            Some((at, _)) => transaction.replace(at..at + 1, "C"),
            None => Ok(()),
        }
    }
}

struct NoDigits;

impl Filter for NoDigits {
    fn filter(&self, transaction: &mut Transaction) -> Result<(), EditError> {
        let rejected = transaction
            .doc()
            .text()
            .chunks()
            .any(|chunk| chunk.contains('1'));
        if rejected {
            Err(EditError::Rejected)
        } else {
            Ok(())
        }
    }
}

fn typed(scene: &mut Peer, text: &str, mode: HistoryMode) -> TestResult {
    for c in text.chars() {
        let at = scene.caret()?;
        scene.edit(|tx| {
            tx.history(mode);
            tx.replace(at..at, c.encode_utf8(&mut [0; 4]))?;
            tx.select(Selection::caret(at + c.len_utf8()));
            Ok(())
        })?;
    }
    Ok(())
}
