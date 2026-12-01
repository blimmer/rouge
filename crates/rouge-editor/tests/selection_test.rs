use crate::support::{TestResult, source};
use rouge_editor::testing::Peer;
use rouge_editor::{EditError, Selection, SelectionGoal, SelectionRange};

#[test]
fn overlapping_ranges_merge_and_keep_the_primary_direction_and_goal() -> TestResult {
    let mut scene = Peer::builder(source("0123456789")).build()?;
    let reversed = SelectionRange::new(6, 3).with_goal(SelectionGoal::HorizontalPosition(4.0));
    let ranges = [
        SelectionRange::new(8, 9),
        SelectionRange::new(0, 4),
        reversed,
        SelectionRange::caret(6),
    ];
    scene.edit(|tx| {
        tx.select(Selection::new(ranges, 2)?);
        Ok(())
    })?;
    let selection = scene.editor.selection(scene.view)?;
    let merged = SelectionRange::new(6, 0).with_goal(SelectionGoal::HorizontalPosition(4.0));
    assert_eq!(selection.ranges(), [merged, SelectionRange::new(8, 9)]);
    assert_eq!(selection.primary(), merged);
    assert!(merged.is_reversed());
    assert_eq!(merged.range(), 0..6);
    Ok(())
}

#[test]
fn selections_must_have_a_primary_range_on_character_boundaries() -> TestResult {
    let mut scene = Peer::builder(source("a🦀")).build()?;
    let empty = Selection::<usize>::new([], 0);
    assert_eq!(empty.err(), Some(EditError::InvalidSelection));
    let missing = Selection::new([SelectionRange::caret(0)], 1);
    assert_eq!(missing.err(), Some(EditError::InvalidSelection));
    let split = scene.editor.attach(Selection::caret(2));
    assert_eq!(split.err(), Some(EditError::InvalidRange));
    let beyond = scene.edit(|tx| {
        tx.select(Selection::caret(9));
        Ok(())
    });
    assert_eq!(beyond.err(), Some(EditError::InvalidRange));
    Ok(())
}

#[test]
fn detached_views_are_unknown() -> TestResult {
    let mut scene = Peer::builder(source("text")).build()?;
    scene.editor.detach(scene.view);
    assert_eq!(scene.caret().err(), Some(EditError::UnknownView));
    assert_eq!(scene.insert(0, "x").err(), Some(EditError::UnknownView));
    assert!(scene.undo().is_none());
    Ok(())
}

#[test]
fn ranges_map_their_ends_and_expose_an_ordered_range() {
    let range = SelectionRange::new(5, 2).with_goal(SelectionGoal::HorizontalPosition(1.5));
    assert_eq!(range.range(), 2..5);
    let doubled = range.map(|at| at * 2);
    assert_eq!(doubled, SelectionRange::new(10, 4).with_goal(range.goal));
}
