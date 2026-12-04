use crate::support::{Kinds, Rng, TestResult, block, outline, source};
use rouge_editor::testing::Peer;
use rouge_editor::{
    Atom, Attrs, BlockId, Document, EditError, HistoryMode, Mark, Node, Place, Point, Selection,
    Utf16Point,
};

#[test]
fn toggling_a_partly_marked_selection_marks_all_of_it_then_clears_it() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds.paragraph("one two"), kinds.paragraph("three")])?;
    let mut scene = Peer::builder(doc).build()?;
    scene.edit(|tx| tx.add_mark(0..3, Mark::new(kinds.bold)))?;
    scene.edit(|tx| {
        tx.select(Selection::range(0, 13));
        Ok(())
    })?;
    assert_eq!(scene.editor.active_marks(scene.view)?, []);

    scene.edit(|tx| tx.toggle_mark(Mark::new(kinds.bold)))?;
    assert_eq!(
        scene.editor.active_marks(scene.view)?,
        [Mark::new(kinds.bold)]
    );
    assert_eq!(scene.mark_spans(kinds.bold), [(0, 7), (8, 13)]);

    scene.edit(|tx| tx.toggle_mark(Mark::new(kinds.bold)))?;
    assert_eq!(scene.doc().marks(0..13), []);
    Ok(())
}

#[test]
fn toggling_a_mark_at_the_caret_changes_the_stored_marks_only() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("ab")])?)
        .caret(1)
        .build()?;
    let update = scene.edit(|tx| tx.toggle_mark(Mark::new(kinds.italic)))?;
    assert!(update.patch().is_empty());
    assert_eq!(
        scene.editor.stored_marks(scene.view)?,
        Some([Mark::new(kinds.italic)].as_slice())
    );
    assert_eq!(
        scene.editor.active_marks(scene.view)?,
        [Mark::new(kinds.italic)]
    );
    Ok(())
}

#[test]
fn toggling_a_kind_retypes_every_selected_block_and_back() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds.paragraph("a"), kinds.paragraph("b")])?;
    let mut scene = Peer::builder(doc).build()?;
    scene.edit(|tx| {
        tx.select(Selection::range(0, 3));
        tx.toggle_kind(kinds.item)
    })?;
    assert_eq!(scene.doc().common_kind(0..3), Some(kinds.item));

    scene.edit(|tx| tx.toggle_kind(kinds.item))?;
    assert_eq!(scene.doc().common_kind(0..3), Some(kinds.paragraph));
    Ok(())
}

#[test]
fn replacements_accept_offsets_points_and_utf16_points() -> TestResult {
    let mut scene = Peer::builder(source("a🦀\nsecond")).build()?;
    scene.edit(|tx| tx.replace(Utf16Point::new(0, 1)..Utf16Point::new(0, 3), "b"))?;
    scene.edit(|tx| tx.replace(Point::new(1, 0)..Point::new(1, 6), "2nd"))?;
    scene.edit(|tx| tx.replace(0..0, ">"))?;
    assert_eq!(scene.text(), ">ab\n2nd");
    let (start, end) = (3, 1);
    assert_eq!(
        scene.edit(|tx| tx.replace(start..end, "")).err(),
        Some(EditError::InvalidRange)
    );
    assert_eq!(
        scene.edit(|tx| tx.replace(0..99, "")).err(),
        Some(EditError::InvalidRange)
    );
    Ok(())
}

#[test]
fn batched_edits_address_the_text_before_the_batch() -> TestResult {
    let mut scene = Peer::builder(source("one two three")).build()?;
    scene.edit(|tx| tx.edit([(8..13, "3"), (0..3, "1"), (4..4, "+")]))?;
    assert_eq!(scene.text(), "1 +two 3");
    assert_eq!(
        scene.edit(|tx| tx.edit([(0..3, "x"), (2..5, "y")])).err(),
        Some(EditError::InvalidRange)
    );
    assert_eq!(scene.text(), "1 +two 3");
    Ok(())
}

#[test]
fn anchors_address_text_that_earlier_steps_moved() -> TestResult {
    let mut scene = Peer::builder(source("one two")).build()?;
    let two = scene.doc().anchor_after(4);
    scene.edit(|tx| {
        tx.replace(0..0, ">> ")?;
        tx.replace(two..two, "*")
    })?;
    assert_eq!(scene.text(), ">> one *two");
    Ok(())
}

#[test]
fn a_typed_line_break_splits_the_block_like_split_does() -> TestResult {
    let kinds = Kinds::new()?;
    let heading = Node::new(kinds.heading).text("Title");
    let doc = kinds.document([heading, kinds.item("one")])?;
    let mut scene = Peer::builder(doc).build()?;
    scene.edit(|tx| tx.replace(5..5, "\nsub"))?;
    scene.edit(|tx| tx.replace(13..13, "\ntwo\nthree"))?;
    assert_eq!(
        outline(scene.doc()),
        [
            "heading:Title",
            "paragraph:sub",
            "item:one",
            "item:two",
            "item:three"
        ]
    );
    Ok(())
}

#[test]
fn line_breaks_in_plain_text_need_no_block_metadata() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    let version = scene.doc().version().clone();
    scene.edit(|tx| tx.replace(0..0, "a\r\nb\rc"))?;
    assert_eq!(scene.text(), "a\nb\nc");
    assert_eq!(scene.doc().ops_since(&version).len(), 1);
    Ok(())
}

#[test]
fn a_failing_step_or_selection_rolls_back_the_whole_edit() -> TestResult {
    let mut scene = Peer::builder(source("hello")).build()?;
    let before = scene.doc().clone();
    let late = scene.edit(|tx| {
        tx.replace(0..0, "typed ")?;
        tx.replace(40..41, "")
    });
    assert_eq!(late.err(), Some(EditError::InvalidRange));
    let selection = scene.edit(|tx| {
        tx.replace(0..5, "")?;
        tx.select(Selection::caret(3));
        Ok(())
    });
    assert_eq!(selection.err(), Some(EditError::InvalidRange));
    assert!(scene.doc().same_snapshot(&before));
    assert!(scene.undo().is_none());
    Ok(())
}

#[test]
fn split_uses_the_schema_target_and_join_restores_on_undo() -> TestResult {
    let kinds = Kinds::new()?;
    let heading = Node::new(kinds.heading).text("Title body").attr("level", 3);
    let mut scene = Peer::builder(kinds.document([heading, kinds.item("item")])?).build()?;
    scene.edit(|tx| tx.split(5).map(|_| ()))?;
    assert_eq!(
        outline(scene.doc()),
        ["heading:Title", "paragraph: body", "item:item"]
    );
    assert_eq!(
        scene
            .doc()
            .block_at(0)
            .ok_or("heading")?
            .attrs()
            .get("level"),
        Some(&3.into())
    );

    scene.edit(|tx| tx.split(scene_end(tx.doc())).map(|_| ()))?;
    assert_eq!(outline(scene.doc())[2..], ["item:item", "item:"]);

    let body = block(scene.doc(), 1)?;
    scene.edit(|tx| tx.join(body))?;
    assert_eq!(outline(scene.doc())[0], "heading:Title body");
    assert_eq!(
        scene.edit(|tx| tx.join(BlockId::FIRST)).err(),
        Some(EditError::InvalidStructure)
    );

    scene.undo();
    scene.undo();
    scene.undo();
    assert_eq!(outline(scene.doc()), ["heading:Title body", "item:item"]);
    Ok(())
}

#[test]
fn inserted_removed_and_moved_blocks_keep_their_subtrees_together() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds.item("a").child(kinds.item("a1")), kinds.item("b")])?;
    let mut scene = Peer::builder(doc).build()?;
    let (a, b) = (block(scene.doc(), 0)?, block(scene.doc(), 2)?);

    scene.edit(|tx| tx.insert_block(kinds.item("a2"), Place::In(a)).map(|_| ()))?;
    scene.edit(|tx| {
        tx.insert_block(kinds.paragraph("top"), Place::Before(a))
            .map(|_| ())
    })?;
    scene.edit(|tx| {
        tx.insert_block(kinds.paragraph("end"), Place::End)
            .map(|_| ())
    })?;
    assert_eq!(
        outline(scene.doc()),
        [
            "paragraph:top",
            "item:a",
            "  item:a1",
            "  item:a2",
            "item:b",
            "paragraph:end"
        ]
    );

    let a = block(scene.doc(), 1)?;
    scene.edit(|tx| tx.move_block(a, Place::After(b)).map(|_| ()))?;
    assert_eq!(
        outline(scene.doc()),
        [
            "paragraph:top",
            "item:b",
            "item:a",
            "  item:a1",
            "  item:a2",
            "paragraph:end"
        ]
    );
    let inside = block(scene.doc(), 3)?;
    let a = block(scene.doc(), 2)?;
    assert_eq!(
        scene
            .edit(|tx| tx.move_block(a, Place::In(inside)).map(|_| ()))
            .err(),
        Some(EditError::InvalidStructure)
    );

    scene.edit(|tx| tx.remove_block(a))?;
    assert_eq!(
        outline(scene.doc()),
        ["paragraph:top", "item:b", "paragraph:end"]
    );
    scene.edit(|tx| tx.remove_block(BlockId::FIRST))?;
    assert_eq!(outline(scene.doc()), ["item:b", "paragraph:end"]);

    for _ in 0..6 {
        scene.undo();
    }
    assert_eq!(outline(scene.doc()), ["item:a", "  item:a1", "item:b"]);
    Ok(())
}

#[test]
fn the_only_block_cannot_be_removed() -> TestResult {
    let mut scene = Peer::builder(source("alone")).build()?;
    let removed = scene.edit(|tx| tx.remove_block(BlockId::FIRST));
    assert_eq!(removed.err(), Some(EditError::InvalidStructure));
    Ok(())
}

#[test]
fn retyping_and_attrs_enforce_the_schema_and_undo_cleanly() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("text")])?).build()?;
    let block = BlockId::FIRST;
    let level = |scene: &Peer| {
        scene
            .doc()
            .block_at(0)
            .and_then(|b| b.attrs().get("level").cloned())
    };

    scene.edit(|tx| tx.retype(block, kinds.heading, Attrs::new().with("level", 2)))?;
    assert_eq!(outline(scene.doc()), ["heading:text"]);
    scene.edit(|tx| tx.set_attr(block, "level", Some(4.into())))?;
    assert_eq!(level(&scene), Some(4.into()));
    let bad = scene.edit(|tx| tx.set_attr(block, "level", Some("big".into())));
    assert_eq!(bad.err(), Some(EditError::InvalidStructure));
    scene.edit(|tx| tx.set_depth(block, 3))?;
    assert_eq!(
        outline(scene.doc()),
        ["heading:text"],
        "the first block has nothing to nest under"
    );

    scene.edit(|tx| tx.retype(block, kinds.paragraph, Attrs::new()))?;
    assert_eq!(level(&scene), None);
    scene.undo();
    scene.undo();
    scene.undo();
    assert_eq!(level(&scene), Some(2.into()));
    scene.undo();
    assert_eq!(outline(scene.doc()), ["paragraph:text"]);
    Ok(())
}

#[test]
fn atoms_are_one_character_with_typed_attrs() -> TestResult {
    let kinds = Kinds::new()?;
    let mut scene = Peer::builder(kinds.document([kinds.paragraph("hi ")])?).build()?;
    let user = Attrs::new().with("user", "grace");
    scene.edit(|tx| {
        tx.insert_atom(3, Atom::new(kinds.mention).with_attrs(user.clone()))
            .map(|_| ())
    })?;
    let bad = Atom::new(kinds.mention).with_attrs(Attrs::new().with("user", 7));
    assert_eq!(
        scene.edit(|tx| tx.insert_atom(0, bad).map(|_| ())).err(),
        Some(EditError::InvalidStructure)
    );

    scene.insert(0, ">")?;
    let atoms = scene.doc().atoms(0..scene.text().len());
    assert_eq!(atoms.len(), 1);
    assert_eq!((atoms[0].0, &atoms[0].1.attrs), (4, &user));
    scene.undo();
    scene.undo();
    assert_eq!(scene.text(), "hi ");
    assert_eq!(scene.doc().atoms(0..3).len(), 0);
    Ok(())
}

#[test]
fn history_modes_group_and_skip_changes() -> TestResult {
    let mut scene = Peer::builder(source("")).build()?;
    for (at, text) in [(0, "a"), (1, "b"), (2, "c")] {
        scene.edit(|tx| {
            tx.history(HistoryMode::Merge);
            tx.replace(at..at, text)
        })?;
    }
    scene.edit(|tx| {
        tx.history(HistoryMode::Skip);
        tx.replace(0..0, "#")
    })?;
    scene.undo();
    assert_eq!(scene.text(), "#");
    assert!(scene.undo().is_none());
    Ok(())
}

#[test]
fn replacing_across_a_textless_block_into_a_paragraph_reshapes_the_result() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([Node::new(kinds.divider), kinds.paragraph("hello")])?;
    let mut scene = Peer::builder(doc).build()?;
    scene.edit(|tx| tx.replace(0..4, "yo"))?;
    assert_eq!(outline(scene.doc()), ["paragraph:yolo"]);
    Ok(())
}

#[test]
fn setting_the_same_text_changes_nothing() -> TestResult {
    let mut scene = Peer::builder(source("one\ntwo")).build()?;
    let version = scene.editor.version().clone();

    let update = scene.edit(|tx| {
        tx.set_text("one\ntwo")?;
        assert!(!tx.has_changes());
        Ok(())
    })?;

    assert!(update.patch().is_empty());
    assert_eq!(scene.editor.version(), &version);
    assert!(scene.undo().is_none());
    Ok(())
}

#[test]
fn setting_text_keeps_blocks_anchors_and_the_selection_on_untouched_lines() -> TestResult {
    let kinds = Kinds::new()?;
    let heading = Node::new(kinds.heading).text("Title").attr("level", 2);
    let doc = kinds.document([heading, kinds.paragraph("body"), kinds.item("last")])?;
    let mut scene = Peer::builder(doc).caret(13).build()?;
    let blocks = block_ids(scene.doc());
    let anchor = scene.doc().anchor_after(2);

    scene.edit(|tx| tx.set_text("Title\nnew body\nx\nlast\nz"))?;
    let added = block_ids(scene.doc());
    assert_eq!([added[0], added[1], added[3]], blocks[..]);
    assert_eq!(
        outline(scene.doc()),
        [
            "heading:Title",
            "paragraph:new body",
            "paragraph:x",
            "item:last",
            "item:z"
        ]
    );

    scene.edit(|tx| tx.set_text("Title\nlast\nz"))?;

    assert_eq!(block_ids(scene.doc()), [blocks[0], blocks[2], added[4]]);
    let level = scene.doc().block_at(0).ok_or("heading")?.attrs();
    assert_eq!(level.get("level"), Some(&2.into()));
    let text = scene.text();
    assert_eq!(&text[scene.doc().resolve(anchor)..], "tle\nlast\nz");
    assert_eq!(&text[scene.caret()?..], "st\nz");
    Ok(())
}

#[test]
fn undo_of_set_text_restores_the_text_and_its_blocks() -> TestResult {
    let mut scene = Peer::builder(source("keep\nold\nlines")).build()?;
    let blocks = block_ids(scene.doc());

    scene.edit(|tx| tx.set_text("keep\nnew\n\nmore lines"))?;
    scene.undo();

    assert_eq!(scene.text(), "keep\nold\nlines");
    assert_eq!(block_ids(scene.doc()), blocks);
    Ok(())
}

#[test]
fn random_rewrites_always_give_exactly_the_new_text() -> TestResult {
    let mut rng = Rng(0x5eed);
    let mut scene = Peer::builder(source("")).build()?;
    for _ in 0..300 {
        let target = random_text(&mut rng, &scene.text());
        scene.edit(|tx| tx.set_text(&target))?;
        assert_eq!(scene.text(), target);
    }
    Ok(())
}

fn scene_end(doc: &Document) -> usize {
    doc.text().len_bytes()
}

fn block_ids(doc: &Document) -> Vec<BlockId> {
    doc.blocks().map(|block| block.id()).collect()
}

fn random_text(rng: &mut Rng, current: &str) -> String {
    const PIECES: [&str; 10] = ["a", "\n", "\n\n", "é", "è", "©", "🦀", "🦁", "  ", "line"];
    let mut lines: Vec<String> = current.split('\n').map(str::to_owned).collect();
    for _ in 0..=rng.below(3) {
        let at = rng.below(lines.len() + 1);
        let piece: String = (0..rng.below(4))
            .map(|_| PIECES[rng.below(PIECES.len())])
            .collect();
        match rng.below(40) {
            0 => lines.resize(lines.len().max(80), piece),
            1 => {
                let piece = piece.replace('\n', "");
                lines
                    .iter_mut()
                    .step_by(2)
                    .for_each(|line| line.push_str(&piece));
            }
            2..=14 => lines.insert(at, piece),
            15..=27 if at < lines.len() => {
                lines.remove(at);
            }
            _ => {
                let line = at.min(lines.len().saturating_sub(1));
                if let Some(line) = lines.get_mut(line) {
                    line.insert_str(line.len() / 2 * usize::from(line.is_ascii()), &piece);
                }
            }
        }
    }
    lines.join("\n")
}
