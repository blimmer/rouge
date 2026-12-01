use crate::support::{TestResult, converged};
use rouge_editor::testing::Cluster;
use rouge_editor::{
    Document, EditError, LineEnding, Message, Mirror, Origin, PeerPresence, ReplicaId, Selection,
    SyncBatch, Update,
};

const MIRROR: ReplicaId = ReplicaId::new(100);

#[test]
fn windows_line_endings_on_disk_match_the_normalized_document() -> TestResult {
    let mut disk = Disk::open("one\r\ntwo")?;
    assert_eq!(disk.live().line_ending(), LineEnding::Windows);
    assert!(disk.read("one\r\ntwo")?.is_empty());
    disk.reload("one\r\nTWO")?;
    disk.cluster.settle();
    assert_eq!(disk.cluster.texts(), ["one\nTWO"; 3]);
    Ok(())
}

#[test]
fn reading_back_the_last_save_or_the_live_text_sends_nothing() -> TestResult {
    let mut disk = Disk::open("a")?;
    disk.cluster.peers[1].insert(1, "b")?;
    disk.cluster.settle();
    assert!(disk.is_dirty());
    let saved = disk.save();
    assert!(!disk.is_dirty());
    disk.cluster.peers[2].insert(0, ">")?;
    disk.cluster.settle();

    assert!(disk.read(&saved)?.is_empty(), "the last save");
    assert!(disk.is_dirty());
    assert!(disk.read(">ab")?.is_empty(), "the live text");
    assert!(!disk.is_dirty());

    disk.reload(">abc")?;
    disk.cluster.settle();
    assert_eq!(disk.cluster.texts(), [">abc"; 3]);
    Ok(())
}

#[test]
fn a_reload_and_a_concurrent_edit_on_another_line_both_survive() -> TestResult {
    let mut disk = Disk::open("one\ntwo\nthree")?;
    disk.cluster.peers[1].edit(|tx| tx.replace(0..3, "ONE"))?;

    disk.reload("one\ntwo\nTHREE")?;
    disk.cluster.settle();

    assert_eq!(disk.cluster.texts(), ["ONE\ntwo\nTHREE"; 3]);
    assert!(converged(&disk.cluster).is_some());
    Ok(())
}

#[test]
fn a_remote_cursor_on_an_unchanged_line_stays_on_its_text_after_a_reload() -> TestResult {
    let mut disk = Disk::open("alpha\nbeta\ngamma")?;
    let caret = disk.cluster.peers[2].doc().anchor_after(13);
    disk.cluster.peers[2].presence = Some(PeerPresence::new(Selection::caret(caret)));
    disk.cluster.settle();

    disk.reload("header\nalpha\nBETA\ngamma")?;
    disk.cluster.settle();

    let cursor = disk.cluster.peers[2].replica();
    for peer in &disk.cluster.peers[..2] {
        let mut peers = peer.editor.peers();
        let (_, presence) = peers.find(|(id, _)| *id == cursor).ok_or("no cursor")?;
        let at = peer.doc().resolve(presence.selection.primary().head);
        assert_eq!(&peer.text()[at..], "mma");
    }
    Ok(())
}

#[test]
fn repeated_reloads_keep_every_replica_in_step_even_out_of_order() -> TestResult {
    let mut disk = Disk::open("start")?;
    for round in 0..4 {
        let saved = disk.save();
        disk.reload(&format!("{saved}\nround {round}"))?;
        disk.cluster.peers[1 + round % 2].insert(0, "*")?;
        disk.cluster.settle();
    }
    assert_eq!(
        disk.cluster.texts()[1],
        "****start\nround 0\nround 1\nround 2\nround 3"
    );
    assert!(converged(&disk.cluster).is_some());

    disk.save();
    let batches = ["a", "a\nb", "a\nb\nc"]
        .into_iter()
        .map(|text| disk.read(text))
        .collect::<Result<Vec<_>, _>>()?;
    for batch in batches.into_iter().rev() {
        disk.broadcast(batch);
    }
    disk.cluster.settle();

    assert_eq!(disk.cluster.texts(), ["a\nb\nc"; 3]);
    Ok(())
}

#[test]
fn a_checkpoint_that_lacks_the_mirrors_own_ops_keeps_the_baseline() -> TestResult {
    let mut disk = Disk::open("one")?;
    let batch = disk.observe("two")?;

    let stale = disk.live().clone();
    disk.mirror.checkpoint(&stale);

    assert!(disk.is_dirty());
    disk.apply(batch.clone());
    disk.broadcast(batch);
    disk.reload("three")?;
    disk.cluster.settle();
    assert_eq!(disk.cluster.texts(), ["three"; 3]);
    Ok(())
}

#[test]
fn a_reload_is_a_remote_change_that_local_undo_leaves_alone() -> TestResult {
    let mut disk = Disk::open("one\ntwo")?;
    disk.cluster.peers[0].insert(3, "!")?;

    let update = disk.reload("one\ntwo?")?;
    assert_eq!(update.origin(), Origin::Remote);
    assert_eq!(disk.cluster.peers[0].text(), "one!\ntwo?");

    disk.cluster.peers[0].undo();
    disk.cluster.settle();
    assert_eq!(disk.cluster.texts(), ["one\ntwo?"; 3]);
    Ok(())
}

struct Disk {
    cluster: Cluster,
    mirror: Mirror,
}

impl Disk {
    fn open(text: &str) -> Result<Self, EditError> {
        let mut cluster = Cluster::builder(&Document::source(ReplicaId::new(1), text))
            .joiners(2)
            .build()?;
        cluster.settle();
        let mirror = Mirror::new(cluster.peers[0].doc(), MIRROR);
        Ok(Self { cluster, mirror })
    }

    fn live(&self) -> &Document {
        self.cluster.peers[0].doc()
    }

    fn is_dirty(&self) -> bool {
        self.mirror.is_dirty(self.live())
    }

    fn observe(&mut self, text: &str) -> Result<SyncBatch, EditError> {
        self.mirror.observe(self.cluster.peers[0].doc(), text)
    }

    fn read(&mut self, text: &str) -> Result<SyncBatch, EditError> {
        let batch = self.observe(text)?;
        self.apply(batch.clone());
        Ok(batch)
    }

    fn reload(&mut self, text: &str) -> Result<Update, EditError> {
        let batch = self.observe(text)?;
        self.broadcast(batch.clone());
        Ok(self.apply(batch))
    }

    fn apply(&mut self, batch: SyncBatch) -> Update {
        self.cluster.peers[0].editor.apply_remote(batch)
    }

    fn broadcast(&mut self, batch: SyncBatch) {
        let from = self.cluster.peers[0].replica();
        self.cluster.network.send(Message::Ops { from, batch });
    }

    fn save(&mut self) -> String {
        let snapshot = self.live().clone();
        self.mirror.checkpoint(&snapshot);
        snapshot.text().to_string()
    }
}
