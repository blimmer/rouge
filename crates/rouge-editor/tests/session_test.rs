use crate::support::{Kinds, TestResult, converged, source};
use rouge_editor::testing::{Cluster, Peer};
use rouge_editor::{
    Attrs, Bias, Document, EditError, Mark, Message, PeerPresence, ReplicaId, Selection, Version,
};

#[test]
fn local_edits_reach_a_peer_once_and_are_never_echoed_back() -> TestResult {
    let (mut ada, mut grace) = pair("hello")?;

    ada.insert(5, " world")?;
    let messages = ada.outgoing();
    assert!(matches!(messages.as_slice(), [Message::Ops { .. }]));
    grace.receive_all(messages);
    assert_eq!(grace.text(), "hello world");

    assert!(grace.outgoing().is_empty(), "remote ops are not re-sent");
    assert!(ada.outgoing().is_empty(), "sent ops are not re-sent");
    Ok(())
}

#[test]
fn concurrent_edits_converge_whichever_peer_hears_first() -> TestResult {
    let (mut ada, mut grace) = pair("ab")?;

    ada.insert(1, "X")?;
    grace.insert(1, "Y")?;
    let from_ada = ada.outgoing();
    let from_grace = grace.outgoing();
    grace.receive_all(from_ada);
    ada.receive_all(from_grace);

    assert_eq!(ada.text(), grace.text());
    assert_eq!(ada.text().len(), 4);
    Ok(())
}

#[test]
fn presence_is_sent_only_when_it_changes_and_resolves_on_the_peer() -> TestResult {
    let (mut ada, mut grace) = pair("hello")?;

    let caret = ada.doc().anchor_at(2, Bias::Right)?;
    let metadata = Attrs::new().with("name", "Ada");
    ada.presence = Some(PeerPresence::new(Selection::caret(caret)).with_metadata(metadata));
    let messages = ada.outgoing();
    assert!(matches!(messages.as_slice(), [Message::Presence { .. }]));
    assert_eq!(ada.outgoing(), Vec::<Message>::new());
    grace.receive_all(messages);

    let (peer, seen) = grace.editor.peers().next().ok_or("no peer")?;
    assert_eq!(peer, ada.editor.replica());
    assert_eq!(grace.doc().resolve(seen.selection.primary().head), 2);

    ada.presence = None;
    grace.receive_all(ada.outgoing());
    assert_eq!(grace.editor.peers().count(), 0);
    Ok(())
}

#[test]
fn messages_round_trip_through_bytes_and_a_peer_ignores_its_own() -> TestResult {
    let kinds = Kinds::new()?;
    let (mut ada, mut grace) = fork(&kinds.document([kinds.paragraph("bold me")])?)?;

    ada.edit(|tx| tx.add_mark(0..4, Mark::new(kinds.bold)))?;
    ada.session.resync();
    let decoded = ada
        .outgoing()
        .iter()
        .map(|message| Message::decode(&message.encode()))
        .collect::<Result<Vec<_>, _>>()?;
    assert!(matches!(
        decoded.as_slice(),
        [Message::Sync { version, .. }, Message::Ops { .. }] if version == ada.editor.version()
    ));

    ada.receive_all(decoded.clone());
    grace.receive_all(decoded);
    assert_eq!(grace.doc().marks(0..7).len(), 1);
    assert_eq!(ada.doc().marks(0..7).len(), 1);
    Ok(())
}

#[test]
fn a_replica_that_joins_from_an_empty_document_gets_the_whole_document() -> TestResult {
    let mut cluster = Cluster::builder(&source("hello")).joiners(2).build()?;
    let ada = cluster.peers[0].replica();
    let announced = cluster.peers[0].outgoing();
    let version = cluster.peers[0].editor.version().clone();
    assert_eq!(announced, [Message::Sync { from: ada, version }]);
    assert_eq!(cluster.peers[0].outgoing(), Vec::<Message>::new());

    let own = Message::Sync {
        from: ada,
        version: Version::new(),
    };
    let joined = cluster.peers[1].outgoing();
    cluster.peers[0].receive_all([own].into_iter().chain(joined));
    let replies = cluster.peers[0].outgoing();

    assert!(
        matches!(
            replies.as_slice(),
            [Message::Ops { batch, .. }] if batch.len() == 1
        ),
        "one reply, and none to its own Sync"
    );
    cluster.peers[1].receive_all(replies);
    assert_eq!(cluster.peers[1].text(), "hello");
    cluster.peers[0].insert(5, "!")?;
    cluster.settle();
    assert_eq!(cluster.texts(), ["hello!"; 3]);
    assert!(converged(&cluster).is_some());
    Ok(())
}

#[test]
fn a_late_joiner_catches_up_with_edits_made_before_it_arrived() -> TestResult {
    let kinds = Kinds::new()?;
    let doc = kinds.document([kinds.paragraph("one"), kinds.item("two")])?;
    let mut cluster = Cluster::builder(&doc).forks(1).joiners(1).build()?;
    let late = cluster.peers[2].replica();
    cluster.network.set_online(late, false);
    cluster.peers[0].insert(3, " 1")?;
    cluster.peers[1].edit(|tx| tx.add_mark(0..3, Mark::new(kinds.bold)))?;
    cluster.settle();
    assert_eq!(cluster.peers[2].text(), "");

    cluster.network.set_online(late, true);
    cluster.settle();

    assert_eq!(cluster.texts(), ["one 1\ntwo"; 3]);
    assert!(converged(&cluster).is_some());
    Ok(())
}

#[test]
fn a_resync_from_either_side_repairs_lost_messages_and_connections() -> TestResult {
    let mut cluster = Cluster::builder(&source("x")).forks(1).build()?;
    cluster.settle();
    let (ada, grace) = (cluster.peers[0].replica(), cluster.peers[1].replica());
    cluster.peers[0].insert(1, "1")?;
    cluster.flush();
    cluster.network.drop_in_flight(grace);
    cluster.peers[0].insert(2, "2")?;
    cluster.peers[1].insert(0, "g")?;
    cluster.flush();
    cluster.network.drop_in_flight(ada);
    cluster.settle();
    assert_eq!(
        cluster.texts(),
        ["x12", "gx"],
        "the second op waits for the first"
    );

    cluster.peers[1].session.resync();
    cluster.settle();
    assert_eq!(cluster.texts(), ["gx12"; 2]);

    cluster.network.set_online(grace, false);
    cluster.peers[0].insert(0, "A")?;
    cluster.peers[1].insert(4, "G")?;
    cluster.settle();
    cluster.network.drop_in_flight(grace);
    cluster.network.set_online(grace, true);
    cluster.peers[0].insert(0, ">")?;
    cluster.settle();
    assert_ne!(cluster.texts()[0], cluster.texts()[1]);

    cluster.peers[0].session.resync();
    cluster.settle();

    assert_eq!(cluster.texts(), [">Agx12G"; 2]);
    Ok(())
}

#[test]
fn a_sync_makes_a_peer_with_nothing_new_send_only_its_cursor_again() -> TestResult {
    let (mut ada, mut grace) = pair("hello")?;
    let caret = ada.doc().anchor_at(1, Bias::Right)?;
    ada.presence = Some(PeerPresence::new(Selection::caret(caret)));
    grace.receive_all(ada.outgoing());
    grace.session.resync();

    ada.receive_all(grace.outgoing());

    let expected = Message::Presence {
        from: ada.replica(),
        presence: ada.presence.clone(),
    };
    assert_eq!(ada.outgoing(), [expected]);
    Ok(())
}

fn fork(doc: &Document) -> Result<(Peer, Peer), EditError> {
    let mut ada = Peer::builder(doc.fork(ReplicaId::new(1))).build()?;
    let mut grace = Peer::builder(doc.fork(ReplicaId::new(2))).build()?;
    let (from_ada, from_grace) = (ada.outgoing(), grace.outgoing());
    grace.receive_all(from_ada);
    ada.receive_all(from_grace);
    Ok((ada, grace))
}

fn pair(text: &str) -> Result<(Peer, Peer), EditError> {
    fork(&source(text))
}
