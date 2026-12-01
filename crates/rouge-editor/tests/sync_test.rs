use crate::support::{Kinds, Rng, TestResult, converged, describe, outline};
use rouge_editor::testing::{Cluster, Peer};
use rouge_editor::{
    Attrs, BlockId, Document, Editor, Mark, OpId, Patch, Place, Point, ReplicaId, SyncBatch,
    Update, Version,
};

#[test]
fn concurrent_edits_converge_under_any_delivery_order_and_duplicates() -> TestResult {
    let kinds = Kinds::new()?;
    let base = kinds.document([kinds.paragraph("shared text")])?;
    let mut cluster = Cluster::builder(&base).forks(2).build()?;
    cluster.peers[0].insert(6, " rich")?;
    cluster.peers[0].edit(|tx| tx.add_mark(0..6, Mark::new(kinds.bold)))?;
    cluster.peers[1].edit(|tx| tx.replace(0..6, "common"))?;
    cluster.peers[1].edit(|tx| tx.split(6).map(|_| ()))?;
    cluster.peers[2].insert(11, "!")?;
    cluster.peers[2].edit(|tx| tx.retype(BlockId::FIRST, kinds.heading, Attrs::new()))?;
    let batches: Vec<SyncBatch> = cluster
        .peers
        .iter()
        .map(|peer| peer.doc().ops_since(base.version()))
        .collect();

    let mut results = Vec::new();
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut editor = Editor::new(base.fork(ReplicaId::new(9)));
        for index in order.into_iter().chain(order) {
            editor.apply_remote(SyncBatch::decode(&batches[index].encode())?);
        }
        results.push(describe(editor.document()));
    }
    assert!(
        results.windows(2).all(|pair| pair[0] == pair[1]),
        "{results:#?}"
    );
    assert_eq!(results[0].len(), 2);
    Ok(())
}

#[test]
fn splitting_a_marked_block_keeps_a_peers_typing_anchor_and_marks_in_the_tail() -> TestResult {
    let kinds = Kinds::new()?;
    let paragraph = kinds
        .paragraph("Hello world")
        .mark(6..11, Mark::new(kinds.bold));
    let mut cluster = Cluster::builder(&kinds.document([paragraph])?)
        .forks(1)
        .build()?;
    let inside = cluster.peers[1].doc().anchor_before(8);

    cluster.peers[0].edit(|tx| tx.split(5).map(|_| ()))?;
    cluster.peers[1].insert(11, "!")?;
    cluster.settle();

    for peer in &cluster.peers {
        assert_eq!(
            outline(peer.doc()),
            ["paragraph:Hello", "paragraph: world!"]
        );
        let tail = peer.doc().block_at(1).ok_or("tail")?;
        assert_eq!(peer.doc().resolve(inside), tail.range().start + 3);
        let marks = tail.marks();
        assert_eq!((marks.len(), marks[0].range.clone()), (1, 1..7));
    }

    cluster.peers[0].undo();
    cluster.settle();
    assert_eq!(outline(cluster.peers[1].doc()), ["paragraph:Hello world!"]);
    assert_eq!(cluster.peers[1].doc().resolve(inside), 8);

    let snapshot = cluster.peers[1].doc().ops_since(&Version::new()).encode();
    let mut late = Editor::new(Document::new(ReplicaId::new(7), kinds.schema.clone(), [])?);
    late.apply_remote(SyncBatch::decode(&snapshot)?);
    assert_eq!(describe(late.document()), describe(cluster.peers[1].doc()));
    assert_eq!(late.document().resolve(inside), 8);
    Ok(())
}

#[test]
fn operations_from_one_replica_wait_for_their_predecessors() -> TestResult {
    let mut cluster = Cluster::builder(&Document::source(ReplicaId::new(1), "a"))
        .forks(1)
        .build()?;
    let start = cluster.peers[0].editor.version().clone();
    cluster.peers[0].insert(1, "b")?;
    cluster.peers[0].insert(2, "c")?;
    let mut middle = start.clone();
    middle.observe(OpId::new(
        ReplicaId::new(1),
        start.get(ReplicaId::new(1)) + 1,
    ));
    let last = cluster.peers[0].doc().ops_since(&middle);
    let both = cluster.peers[0].doc().ops_since(&start);
    assert_eq!((last.len(), both.len()), (1, 2));

    let held = cluster.peers[1].editor.apply_remote(last);
    assert!(held.patch().is_empty());
    assert_eq!(cluster.peers[1].text(), "a");
    cluster.peers[1].editor.apply_remote(both);
    assert_eq!(cluster.peers[1].text(), "abc");
    assert_eq!(
        cluster.peers[1].editor.version(),
        cluster.peers[0].editor.version()
    );
    Ok(())
}

#[test]
fn edits_since_is_exact_across_deletes_undos_and_remote_edits() -> TestResult {
    let mut cluster = Cluster::builder(&Document::source(ReplicaId::new(1), "0123456789"))
        .forks(1)
        .build()?;
    let before = cluster.peers[0].doc().clone();

    cluster.peers[0].edit(|tx| tx.replace(2..4, ""))?;
    cluster.peers[0].undo();
    cluster.peers[0].edit(|tx| tx.replace(6..8, "six"))?;
    cluster.peers[1].insert(0, "> ")?;
    cluster.peers[1].edit(|tx| tx.replace(11..12, ""))?;
    cluster.settle();

    let after = cluster.peers[0].doc();
    assert_eq!(after.text().to_string(), "> 012345six8");
    let patch: Patch = after.edits_since(&before);
    let ranges: Vec<_> = patch
        .edits()
        .iter()
        .map(|edit| (edit.old.clone(), edit.new.clone()))
        .collect();
    assert_eq!(ranges, [(0..0, 0..2), (6..8, 8..11), (9..10, 12..12)]);
    let points: Patch<Point> = after.edits_since(&before);
    assert_eq!(points.edits()[1].new, Point::new(0, 8)..Point::new(0, 11));
    assert!(after.edits_since::<usize>(after).is_empty());
    Ok(())
}

#[test]
fn randomized_three_peer_editing_always_converges() -> TestResult {
    for seed in 1..=40 {
        converge(seed)?;
    }
    Ok(())
}

fn converge(seed: u64) -> TestResult {
    let kinds = Kinds::new()?;
    let base = kinds.document([kinds.paragraph("alpha beta"), kinds.item("gamma")])?;
    let mut cluster = Cluster::builder(&base).forks(2).build()?;
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..120 {
        let peer = rng.below(3);
        act(&mut cluster.peers[peer], &kinds, &mut rng)?;
        if rng.below(3) == 0 {
            let (from, to) = (rng.below(3), rng.below(3));
            if from != to {
                let since = cluster.peers[to].editor.version().clone();
                let batch = cluster.peers[from].doc().ops_since(&since);
                check(&cluster.peers[to].editor.apply_remote(batch))?;
            }
        }
    }
    cluster.settle();
    let state = converged(&cluster);
    assert!(state.is_some(), "seed {seed} diverged");
    Ok(())
}

fn act(scene: &mut Peer, kinds: &Kinds, rng: &mut Rng) -> TestResult {
    let text = scene.text();
    let mut cuts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    cuts.push(text.len());
    let (a, b) = (cuts[rng.below(cuts.len())], cuts[rng.below(cuts.len())]);
    let (start, end) = (a.min(b), a.max(b).min(a.min(b) + 6));
    let end = cuts
        .iter()
        .copied()
        .rfind(|cut| *cut <= end)
        .unwrap_or(start);
    let count = scene.doc().block_count();
    let block = scene.doc().block_at(rng.below(count)).ok_or("block")?.id();
    let other = scene.doc().block_at(rng.below(count)).ok_or("block")?.id();
    let mark = [kinds.bold, kinds.italic, kinds.link, kinds.inline_code][rng.below(4)];
    let kind = [kinds.paragraph, kinds.heading, kinds.item, kinds.code][rng.below(4)];
    let words = ["x", "yz", "é", "🦀", "\n", " w ", "a\nb"];
    let word = words[rng.below(words.len())];
    let update = match rng.below(16) {
        0..=4 => scene.edit(|tx| tx.replace(start..start, word)).ok(),
        5 | 6 => scene.edit(|tx| tx.replace(start..end, "")).ok(),
        7 => scene.edit(|tx| tx.replace(start..end, word)).ok(),
        8 => scene
            .edit(|tx| tx.add_mark(start..end, Mark::new(mark)))
            .ok(),
        9 => scene.edit(|tx| tx.remove_mark(start..end, mark)).ok(),
        10 => scene.edit(|tx| tx.split(start).map(|_| ())).ok(),
        11 => scene.edit(|tx| tx.join(block)).ok(),
        12 => scene.edit(|tx| tx.retype(block, kind, Attrs::new())).ok(),
        13 => scene.edit(|tx| tx.set_depth(block, rng.below(3))).ok(),
        14 => scene
            .edit(|tx| tx.move_block(block, Place::After(other)).map(|_| ()))
            .ok(),
        _ if rng.below(2) == 0 => scene.undo(),
        _ => scene.redo(),
    };
    update.as_ref().map_or(Ok(()), check)
}

fn check(update: &Update) -> TestResult {
    let (before, after) = (update.before().text(), update.document().text());
    let mut rebuilt = String::new();
    let mut at = 0;
    for edit in update.patch().edits() {
        rebuilt.push_str(&before.slice(at..edit.old.start)?.to_string());
        rebuilt.push_str(&after.slice(edit.new.clone())?.to_string());
        at = edit.old.end;
    }
    rebuilt.push_str(&before.slice(at..)?.to_string());
    assert_eq!(rebuilt, after.to_string());
    Ok(())
}
