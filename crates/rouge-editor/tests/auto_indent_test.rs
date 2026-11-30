use crate::support::{TestResult, source};
use rouge_editor::testing::Peer;
use rouge_editor::{AutoIndent, EditError, Selection, SelectionRange, Update};

#[test]
fn enter_copies_the_whitespace_before_the_caret_and_undoes_in_one_step() -> TestResult {
    let mut tabs = indented("\t\tcall();", 4)?;
    enter(&mut tabs)?;
    assert_eq!(tabs.text(), "\t\tca\n\t\tll();");
    assert_eq!(tabs.caret()?, 7);

    let mut inside = indented("    x", 2)?;
    enter(&mut inside)?;
    assert_eq!(inside.text(), "  \n    x");
    inside.undo();
    assert_eq!(
        inside.text(),
        "    x",
        "one undo removes the break and its indentation"
    );
    Ok(())
}

#[test]
fn a_line_without_indentation_and_other_inserts_are_left_alone() -> TestResult {
    let mut plain = indented("plain", 5)?;
    enter(&mut plain)?;
    assert_eq!(plain.text(), "plain\n");

    let mut pasted = indented("    x", 5)?;
    pasted.edit(|tx| tx.replace(5..5, "\ny"))?;
    pasted.insert(0, "a")?;
    assert_eq!(pasted.text(), "a    x\ny");
    Ok(())
}

#[test]
fn every_caret_gets_the_indentation_of_its_own_line() -> TestResult {
    let mut scene = indented("  a\n    b", 3)?;

    scene.edit(|tx| {
        tx.replace(9..9, "\n")?;
        tx.replace(3..3, "\n")?;
        let carets = [SelectionRange::caret(4), SelectionRange::caret(11)];
        tx.select(Selection::new(carets, 1)?);
        Ok(())
    })?;

    assert_eq!(scene.text(), "  a\n  \n    b\n    ");
    let selection = scene.editor.selection(scene.view)?;
    let heads: Vec<_> = selection.ranges().iter().map(|range| range.head).collect();
    assert_eq!(heads, [6, 17]);
    Ok(())
}

fn indented(text: &str, caret: usize) -> Result<Peer, EditError> {
    Peer::builder(source(text))
        .caret(caret)
        .filter(AutoIndent)
        .build()
}

fn enter(scene: &mut Peer) -> Result<Update, EditError> {
    let at = scene.caret()?;
    scene.edit(|tx| {
        tx.replace(at..at, "\n")?;
        tx.select(Selection::caret(at + 1));
        Ok(())
    })
}
