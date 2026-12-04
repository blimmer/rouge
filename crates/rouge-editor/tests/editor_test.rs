use crate::support::{Kinds, TestResult, block, converged, source};
use rouge_editor::testing::{Cluster, Peer};
use rouge_editor::{
    BlockChange, BlockId, Edit, EditError, Filter, HistoryMode, Mark, Origin, Selection,
    SelectionRange, Transaction, TransactionId,
};

#[test]
fn merged_typing_undoes_as_one_group_until_the_group_is_sealed() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    scene.type_text("ab")?;
    scene.editor.seal_history();
    scene.type_text("cd")?;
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
fn transactions_keep_their_id_through_merges_undo_and_redo() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    let first = typed_once(&mut scene, "a", HistoryMode::Separate)?;
    let merged = typed_once(&mut scene, "b", HistoryMode::Merge)?;
    let second = typed_once(&mut scene, "c", HistoryMode::Separate)?;
    assert!(first.is_some());
    assert_eq!(merged, first);
    assert_ne!(second, first);
    assert_eq!(typed_once(&mut scene, "d", HistoryMode::Skip)?, None);
    assert_eq!(scene.undo().and_then(|update| update.transaction()), second);
    assert_eq!(scene.redo().and_then(|update| update.transaction()), second);
    Ok(())
}

#[test]
fn rollback_only_undoes_the_named_transaction_while_it_is_the_latest() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    let first = typed_once(&mut scene, "a", HistoryMode::Separate)?.ok_or("recorded")?;
    typed_once(&mut scene, "b", HistoryMode::Separate)?;
    assert!(scene.editor.rollback(first).is_none());
    assert_eq!(scene.text(), "ab");
    scene.undo();
    assert!(scene.editor.rollback(first).is_some());
    assert_eq!(scene.text(), "");
    Ok(())
}

#[test]
fn merging_never_joins_another_views_entry_and_rollback_discards_redo() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    let other = scene.editor.attach(Selection::caret(0))?;
    let first = typed_once(&mut scene, "a", HistoryMode::Merge)?.ok_or("recorded")?;
    scene.editor.edit(other, |tx| {
        tx.history(HistoryMode::Merge);
        tx.replace(1..1, "b")
    })?;
    scene.undo();
    assert_eq!(scene.text(), "a");

    scene.editor.rollback(first);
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
    assert_eq!(
        scene.editor.stored_marks(scene.view)?.map(<[Mark]>::len),
        Some(1)
    );

    scene.edit(|tx| {
        tx.select(Selection::caret(0));
        Ok(())
    })?;
    assert_eq!(scene.editor.stored_marks(scene.view)?, None);
    Ok(())
}

#[test]
fn turning_a_mark_off_at_the_end_of_its_run_keeps_the_next_text_plain() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("")])?).build()?;
    scene.edit(|tx| tx.toggle_mark(Mark::new(kinds.bold)))?;
    scene.type_text("ab")?;
    scene.edit(|tx| tx.toggle_mark(Mark::new(kinds.bold)))?;
    scene.type_text("cd")?;
    assert_eq!(scene.mark_spans(kinds.bold), [(0, 2)]);

    scene.edit(|tx| {
        tx.select(Selection::caret(0));
        Ok(())
    })?;
    scene.edit(|tx| {
        tx.select(Selection::caret(4));
        Ok(())
    })?;
    scene.type_text("e")?;
    assert_eq!(scene.text(), "abcde");
    assert_eq!(scene.mark_spans(kinds.bold), [(0, 2)]);
    Ok(())
}

#[test]
fn typing_inside_or_after_an_inclusive_mark_inherits_it() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("ab cd")])?)
        .caret(2)
        .build()?;
    scene.edit(|tx| tx.add_mark(0..2, Mark::new(kinds.bold)))?;
    scene.type_text("X")?;
    assert_eq!(scene.mark_spans(kinds.bold), [(0, 3)]);
    assert_eq!(
        scene.editor.active_marks(scene.view)?,
        [Mark::new(kinds.bold)]
    );
    Ok(())
}

#[test]
fn marks_added_by_the_same_transaction_survive_on_inserted_text() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("")])?).build()?;
    scene.edit(|tx| {
        tx.replace(0..0, "hey")?;
        tx.add_mark(0..3, Mark::new(kinds.italic))?;
        tx.select(Selection::caret(3));
        Ok(())
    })?;
    assert_eq!(scene.mark_spans(kinds.italic), [(0, 3)]);
    Ok(())
}

#[test]
fn splitting_a_block_carries_the_inherited_marks_to_the_new_line() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("a")])?)
        .caret(1)
        .build()?;
    scene.edit(|tx| tx.add_mark(0..1, Mark::new(kinds.bold)))?;
    assert_eq!(scene.editor.stored_marks(scene.view)?, None);
    scene.type_text("\nb")?;
    assert_eq!(scene.text(), "a\nb");
    assert_eq!(scene.mark_spans(kinds.bold), [(0, 3)]);
    Ok(())
}

#[test]
fn a_checkpoint_splits_one_edit_into_two_undo_steps() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("*a")])?)
        .caret(2)
        .build()?;
    scene.edit(|tx| {
        tx.history(HistoryMode::Merge);
        tx.replace(2..2, "*")?;
        tx.select(Selection::caret(3));
        tx.checkpoint();
        tx.replace(2..3, "")?;
        tx.replace(0..1, "")?;
        tx.add_mark(0..1, Mark::new(kinds.italic))
    })?;
    assert_eq!(scene.text(), "a");
    assert_eq!(scene.caret()?, 1);

    scene.undo();
    assert_eq!((scene.text().as_str(), scene.caret()?), ("*a*", 3));
    assert_eq!(scene.doc().marks(0..3), []);

    scene.undo();
    assert_eq!((scene.text().as_str(), scene.caret()?), ("*a", 2));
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
    let left = cluster.peers[0].doc().anchor_before(5);
    let right = cluster.peers[0].doc().anchor_after(5);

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

fn typed_once(
    scene: &mut Peer,
    text: &str,
    mode: HistoryMode,
) -> Result<Option<TransactionId>, EditError> {
    let at = scene.caret()?;
    let update = scene.edit(|tx| {
        tx.history(mode);
        tx.replace(at..at, text)?;
        tx.select(Selection::caret(at + text.len()));
        Ok(())
    })?;
    Ok(update.transaction())
}
