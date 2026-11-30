use rouge_editor::testing::LocalNetwork;
use rouge_editor::{Anchor, Message, PeerPresence, ReplicaId, Selection, SyncBatch};
use std::time::Duration;

const ADA: ReplicaId = ReplicaId::new(1);
const GRACE: ReplicaId = ReplicaId::new(2);
const LINUS: ReplicaId = ReplicaId::new(3);

#[test]
fn a_message_reaches_every_other_member_but_not_its_sender() {
    let mut network = Network::builder().members([ADA, GRACE, LINUS]).build();

    network.send(ops(ADA));

    assert_eq!(network.receive(ADA), Vec::new());
    assert_eq!(network.receive(GRACE), vec![ops(ADA)]);
    assert_eq!(network.receive(LINUS), vec![ops(ADA)]);
    assert_eq!(network.receive(GRACE), Vec::new(), "delivered once");
}

#[test]
fn latency_of_both_ends_delays_delivery_and_order_is_kept() {
    let mut network = Network::builder()
        .members([ADA, GRACE])
        .latency(ADA, 100)
        .latency(GRACE, 50)
        .build();

    network.send(ops(ADA));
    network.send(presence(ADA, Some(caret())));
    assert_eq!(network.next_delivery(), Some(Duration::from_millis(150)));

    network.advance(Duration::from_millis(149));
    assert_eq!(network.receive(GRACE), Vec::new());
    network.advance(Duration::from_millis(1));
    assert_eq!(
        network.receive(GRACE),
        vec![ops(ADA), presence(ADA, Some(caret()))]
    );
    assert_eq!(network.next_delivery(), None);
}

#[test]
fn an_offline_member_holds_its_mail_and_its_presence_until_it_reconnects() {
    let mut network = Network::builder().members([ADA, GRACE]).build();
    network.send(presence(ADA, Some(caret())));
    assert_eq!(network.receive(GRACE).len(), 1);

    network.set_online(ADA, false);
    assert!(!network.is_online(ADA));
    assert_eq!(network.receive(GRACE), vec![presence(ADA, None)]);

    network.send(ops(ADA));
    network.send(ops(GRACE));
    assert_eq!(network.receive(GRACE), Vec::new());
    assert_eq!(network.receive(ADA), Vec::new());
    assert_eq!(network.in_flight(ADA), 2);

    network.set_online(ADA, true);
    assert_eq!(network.receive(ADA), vec![ops(GRACE)]);
    assert_eq!(
        network.receive(GRACE),
        vec![ops(ADA), presence(ADA, Some(caret()))]
    );
}

#[test]
fn leaving_clears_a_members_presence_for_everyone_else() {
    let mut network = Network::builder().members([ADA, GRACE]).build();

    network.leave(ADA);
    network.send(ops(ADA));

    assert_eq!(network.receive(GRACE), vec![presence(ADA, None)]);
}

#[test]
fn dropping_a_members_mail_loses_what_it_had_queued_in_both_directions() {
    let mut network = Network::builder().members([ADA, GRACE, LINUS]).build();
    network.send(ops(GRACE));
    network.set_online(ADA, false);
    network.send(ops(ADA));
    assert_eq!(network.in_flight(ADA), 2);

    network.drop_in_flight(ADA);
    network.set_online(ADA, true);

    assert_eq!(network.in_flight(ADA), 0);
    assert_eq!(network.receive(ADA), Vec::new());
    assert_eq!(network.receive(GRACE), vec![presence(ADA, None)]);
    assert_eq!(
        network.receive(LINUS),
        vec![ops(GRACE), presence(ADA, None)]
    );
}

struct Network;

impl Network {
    fn builder() -> NetworkBuilder {
        NetworkBuilder {
            members: Vec::new(),
            latencies: Vec::new(),
        }
    }
}

struct NetworkBuilder {
    members: Vec<ReplicaId>,
    latencies: Vec<(ReplicaId, u64)>,
}

impl NetworkBuilder {
    fn members(mut self, members: impl IntoIterator<Item = ReplicaId>) -> Self {
        self.members.extend(members);
        self
    }

    fn latency(mut self, member: ReplicaId, millis: u64) -> Self {
        self.latencies.push((member, millis));
        self
    }

    fn build(self) -> LocalNetwork {
        let mut network = LocalNetwork::new();
        for member in self.members {
            network.join(member);
        }
        for (member, millis) in self.latencies {
            network.set_latency(member, Duration::from_millis(millis));
        }
        network
    }
}

fn ops(from: ReplicaId) -> Message {
    Message::Ops {
        from,
        batch: SyncBatch::default(),
    }
}

fn presence(from: ReplicaId, presence: Option<PeerPresence>) -> Message {
    Message::Presence { from, presence }
}

fn caret() -> PeerPresence {
    PeerPresence::new(Selection::caret(Anchor::START))
}
