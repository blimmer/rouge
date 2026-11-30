mod support;

use rouge_editor::{
    Attrs, Bias, Document, EditError, Mark, Message, PeerPresence, ReplicaId, Selection, Session,
};
use support::{Kinds, Scene, TestResult};

#[test]
fn local_edits_reach_a_peer_once_and_are_never_echoed_back() -> TestResult {
    let (mut ada, mut grace) = pair("hello")?;

    ada.scene.insert(5, " world")?;
    let messages = ada.outgoing(None);
    assert!(matches!(messages.as_slice(), [Message::Ops { .. }]));
    grace.receive_all(messages);
    assert_eq!(grace.scene.text(), "hello world");

    assert!(
        grace.outgoing(None).is_empty(),
        "remote ops are not re-sent"
    );
    assert!(ada.outgoing(None).is_empty(), "sent ops are not re-sent");
    Ok(())
}

#[test]
fn concurrent_edits_converge_whichever_peer_hears_first() -> TestResult {
    let (mut ada, mut grace) = pair("ab")?;

    ada.scene.insert(1, "X")?;
    grace.scene.insert(1, "Y")?;
    let from_ada = ada.outgoing(None);
    let from_grace = grace.outgoing(None);
    grace.receive_all(from_ada);
    ada.receive_all(from_grace);

    assert_eq!(ada.scene.text(), grace.scene.text());
    assert_eq!(ada.scene.text().len(), 4);
    Ok(())
}

#[test]
fn presence_is_sent_only_when_it_changes_and_resolves_on_the_peer() -> TestResult {
    let (mut ada, mut grace) = pair("hello")?;

    let caret = ada.scene.doc().anchor_at(2, Bias::Right)?;
    let presence =
        PeerPresence::new(Selection::caret(caret)).with_metadata(Attrs::new().with("name", "Ada"));
    let messages = ada.outgoing(Some(presence.clone()));
    assert!(matches!(messages.as_slice(), [Message::Presence { .. }]));
    assert_eq!(ada.outgoing(Some(presence)), Vec::<Message>::new());
    grace.receive_all(messages);

    let (peer, seen) = grace.scene.editor.peers().next().ok_or("no peer")?;
    assert_eq!(peer, ada.scene.editor.replica());
    assert_eq!(grace.scene.doc().resolve(seen.selection.primary().head), 2);

    grace.receive_all(ada.outgoing(None));
    assert_eq!(grace.scene.editor.peers().count(), 0);
    Ok(())
}

#[test]
fn messages_round_trip_through_bytes_and_a_peer_ignores_its_own() -> TestResult {
    let kinds = Kinds::new()?;
    let (mut ada, mut grace) = Peer::fork(&kinds.document([kinds.paragraph("bold me")])?)?;

    ada.scene
        .edit(|tx| tx.add_mark(0..4, Mark::new(kinds.bold)))?;
    let decoded = ada
        .outgoing(None)
        .iter()
        .map(|message| Message::decode(&message.encode()))
        .collect::<Result<Vec<_>, _>>()?;

    ada.receive_all(decoded.clone());
    grace.receive_all(decoded);
    assert_eq!(grace.scene.doc().marks(0..7).len(), 1);
    assert_eq!(ada.scene.doc().marks(0..7).len(), 1);
    Ok(())
}

struct Peer {
    scene: Scene,
    session: Session,
}

impl Peer {
    fn fork(doc: &Document) -> Result<(Self, Self), EditError> {
        let peer = |replica| {
            let scene = Scene::document(doc.fork(ReplicaId::new(replica))).build()?;
            let session = Session::new(&scene.editor);
            Ok(Self { scene, session })
        };
        Ok((peer(1)?, peer(2)?))
    }

    fn outgoing(&mut self, presence: Option<PeerPresence>) -> Vec<Message> {
        self.session.outgoing(&self.scene.editor, presence)
    }

    fn receive_all(&mut self, messages: Vec<Message>) {
        for message in messages {
            self.session.receive(&mut self.scene.editor, message);
        }
    }
}

fn pair(text: &str) -> Result<(Peer, Peer), EditError> {
    Peer::fork(&Document::source(ReplicaId::new(1), text))
}
