use crate::EditError;
use crate::document::Document;
use crate::editor::{Editor, Filter, Update, ViewId};
use crate::id::ReplicaId;
use crate::schema::MarkId;
use crate::selection::Selection;
use crate::session::{Message, Session};
use crate::sync::PeerPresence;
use crate::transaction::{HistoryMode, Transaction};
use std::collections::BTreeMap;
use std::iter::once;
use std::mem::take;
use std::time::Duration;

const MAX_ROUNDS: usize = 64;

#[derive(Clone, Debug, Default)]
pub struct LocalNetwork {
    now: Duration,
    sequence: u64,
    endpoints: BTreeMap<ReplicaId, Endpoint>,
}

#[derive(Clone, Debug)]
struct Endpoint {
    online: bool,
    latency: Duration,
    outbox: Vec<Message>,
    inbox: Vec<Pending>,
    presence: Option<PeerPresence>,
}

#[derive(Clone, Debug)]
struct Pending {
    ready: Duration,
    sequence: u64,
    message: Message,
}

impl Default for Endpoint {
    fn default() -> Self {
        Self {
            online: true,
            latency: Duration::ZERO,
            outbox: Vec::new(),
            inbox: Vec::new(),
            presence: None,
        }
    }
}

impl LocalNetwork {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn join(&mut self, replica: ReplicaId) {
        self.endpoints.entry(replica).or_default();
    }

    pub fn leave(&mut self, replica: ReplicaId) {
        if self.endpoints.remove(&replica).is_some() {
            self.relay(
                replica,
                Duration::ZERO,
                &Message::Presence {
                    from: replica,
                    presence: None,
                },
            );
        }
    }

    pub fn now(&self) -> Duration {
        self.now
    }

    pub fn advance(&mut self, elapsed: Duration) {
        self.now += elapsed;
    }

    pub fn latency(&self, replica: ReplicaId) -> Duration {
        self.endpoints
            .get(&replica)
            .map_or(Duration::ZERO, |endpoint| endpoint.latency)
    }

    pub fn set_latency(&mut self, replica: ReplicaId, latency: Duration) {
        if let Some(endpoint) = self.endpoints.get_mut(&replica) {
            endpoint.latency = latency;
        }
    }

    pub fn is_online(&self, replica: ReplicaId) -> bool {
        self.endpoints
            .get(&replica)
            .is_some_and(|endpoint| endpoint.online)
    }

    pub fn set_online(&mut self, replica: ReplicaId, online: bool) {
        let Some(endpoint) = self.endpoints.get_mut(&replica) else {
            return;
        };
        if endpoint.online == online {
            return;
        }
        endpoint.online = online;
        if online {
            let held = take(&mut endpoint.outbox);
            let presence = endpoint.presence.clone();
            let latency = endpoint.latency;
            for message in held {
                self.send(message);
            }
            if presence.is_some() {
                self.relay(
                    replica,
                    latency,
                    &Message::Presence {
                        from: replica,
                        presence,
                    },
                );
            }
        } else {
            self.relay(
                replica,
                Duration::ZERO,
                &Message::Presence {
                    from: replica,
                    presence: None,
                },
            );
        }
    }

    pub fn send(&mut self, message: Message) {
        let from = message.from();
        let Some(endpoint) = self.endpoints.get_mut(&from) else {
            return;
        };
        if !endpoint.online {
            endpoint.outbox.push(message);
            return;
        }
        if let Message::Presence { presence, .. } = &message {
            endpoint.presence.clone_from(presence);
        }
        let latency = endpoint.latency;
        self.relay(from, latency, &message);
    }

    pub fn receive(&mut self, replica: ReplicaId) -> Vec<Message> {
        let now = self.now;
        let Some(endpoint) = self
            .endpoints
            .get_mut(&replica)
            .filter(|endpoint| endpoint.online)
        else {
            return Vec::new();
        };
        let (mut due, waiting): (Vec<Pending>, Vec<Pending>) = take(&mut endpoint.inbox)
            .into_iter()
            .partition(|pending| pending.ready <= now);
        endpoint.inbox = waiting;
        due.sort_by_key(|pending| (pending.ready, pending.sequence));
        due.into_iter().map(|pending| pending.message).collect()
    }

    pub fn advance_to_next_delivery(&mut self) -> bool {
        let Some(at) = self.next_delivery() else {
            return false;
        };
        self.advance(at.saturating_sub(self.now));
        true
    }

    pub fn next_delivery(&self) -> Option<Duration> {
        self.endpoints
            .values()
            .filter(|endpoint| endpoint.online)
            .flat_map(|endpoint| endpoint.inbox.iter().map(|pending| pending.ready))
            .min()
    }

    pub fn in_flight(&self, replica: ReplicaId) -> usize {
        self.endpoints
            .get(&replica)
            .map_or(0, |endpoint| endpoint.outbox.len() + endpoint.inbox.len())
    }

    pub fn drop_in_flight(&mut self, replica: ReplicaId) {
        if let Some(endpoint) = self.endpoints.get_mut(&replica) {
            endpoint.outbox.clear();
            endpoint.inbox.clear();
        }
    }

    fn relay(&mut self, from: ReplicaId, latency: Duration, message: &Message) {
        let now = self.now;
        for (&to, endpoint) in &mut self.endpoints {
            if to == from {
                continue;
            }
            self.sequence += 1;
            endpoint.inbox.push(Pending {
                ready: now + latency + endpoint.latency,
                sequence: self.sequence,
                message: message.clone(),
            });
        }
    }
}

pub struct PeerBuilder {
    editor: Editor,
    caret: usize,
}

impl PeerBuilder {
    pub fn caret(mut self, at: usize) -> Self {
        self.caret = at;
        self
    }

    pub fn filter<T: Filter>(mut self, filter: T) -> Self {
        self.editor = self.editor.with_filter(filter);
        self
    }

    pub fn build(mut self) -> Result<Peer, EditError> {
        let view = self.editor.attach(Selection::caret(self.caret))?;
        let session = Session::new(&self.editor);
        Ok(Peer {
            editor: self.editor,
            view,
            session,
            presence: None,
        })
    }
}

pub struct Peer {
    pub editor: Editor,
    pub view: ViewId,
    pub session: Session,
    pub presence: Option<PeerPresence>,
}

impl Peer {
    pub fn builder(doc: Document) -> PeerBuilder {
        PeerBuilder {
            editor: Editor::new(doc),
            caret: 0,
        }
    }

    pub fn replica(&self) -> ReplicaId {
        self.editor.replica()
    }

    pub fn doc(&self) -> &Document {
        self.editor.document()
    }

    pub fn text(&self) -> String {
        self.doc().text().to_string()
    }

    pub fn caret(&self) -> Result<usize, EditError> {
        Ok(self.editor.selection(self.view)?.primary().head)
    }

    pub fn edit(
        &mut self,
        f: impl FnOnce(&mut Transaction) -> Result<(), EditError>,
    ) -> Result<Update, EditError> {
        self.editor.edit(self.view, f)
    }

    pub fn insert(&mut self, at: usize, text: &str) -> Result<Update, EditError> {
        self.edit(|tx| tx.replace(at..at, text))
    }

    pub fn type_text(&mut self, text: &str) -> Result<(), EditError> {
        for c in text.chars() {
            let at = self.caret()?;
            self.edit(|tx| {
                tx.history(HistoryMode::Merge);
                tx.replace(at..at, c.encode_utf8(&mut [0; 4]))?;
                tx.select(Selection::caret(at + c.len_utf8()));
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn mark_spans(&self, mark: MarkId) -> Vec<(usize, usize)> {
        let doc = self.doc();
        let marks = doc.marks(0..doc.text().len_bytes()).into_iter();
        marks
            .filter(|ranged| ranged.value.kind == mark)
            .map(|ranged| (ranged.range.start, ranged.range.end))
            .collect()
    }

    pub fn undo(&mut self) -> Option<Update> {
        self.editor.undo(self.view)
    }

    pub fn redo(&mut self) -> Option<Update> {
        self.editor.redo(self.view)
    }

    pub fn outgoing(&mut self) -> Vec<Message> {
        self.session.outgoing(&self.editor, self.presence.clone())
    }

    pub fn receive_all(&mut self, messages: impl IntoIterator<Item = Message>) {
        for message in messages {
            self.session.receive(&mut self.editor, message);
        }
    }
}

pub struct ClusterBuilder {
    origin: Document,
    forks: u64,
    joiners: u64,
}

impl ClusterBuilder {
    pub fn forks(mut self, count: u64) -> Self {
        self.forks = count;
        self
    }

    pub fn joiners(mut self, count: u64) -> Self {
        self.joiners = count;
        self
    }

    pub fn build(self) -> Result<Cluster, EditError> {
        let first = self.origin.replica().raw() + 1;
        let joined = first + self.forks;
        let forks = (first..joined).map(|replica| self.origin.fork(ReplicaId::new(replica)));
        let joiners = (joined..joined + self.joiners)
            .map(|replica| Document::empty(ReplicaId::new(replica), self.origin.schema().clone()));
        let peers = once(self.origin.clone())
            .chain(forks)
            .chain(joiners)
            .map(|doc| Peer::builder(doc).build())
            .collect::<Result<Vec<_>, _>>()?;
        let mut network = LocalNetwork::new();
        for peer in &peers {
            network.join(peer.replica());
        }
        Ok(Cluster { network, peers })
    }
}

pub struct Cluster {
    pub network: LocalNetwork,
    pub peers: Vec<Peer>,
}

impl Cluster {
    pub fn builder(origin: &Document) -> ClusterBuilder {
        ClusterBuilder {
            origin: origin.clone(),
            forks: 0,
            joiners: 0,
        }
    }

    pub fn flush(&mut self) -> usize {
        let mut sent = 0;
        for peer in &mut self.peers {
            for message in peer.outgoing() {
                self.network.send(message);
                sent += 1;
            }
        }
        sent
    }

    pub fn deliver(&mut self) {
        for peer in &mut self.peers {
            peer.receive_all(self.network.receive(peer.replica()));
        }
    }

    pub fn settle(&mut self) {
        for _ in 0..MAX_ROUNDS {
            let sent = self.flush();
            if self.network.advance_to_next_delivery() {
                self.deliver();
            } else if sent == 0 {
                return;
            }
        }
    }

    pub fn texts(&self) -> Vec<String> {
        self.peers.iter().map(Peer::text).collect()
    }
}

pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        if bound == 0 {
            0
        } else {
            (self.0 as usize) % bound
        }
    }
}
