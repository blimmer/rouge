use crate::id::ReplicaId;
use crate::session::Message;
use crate::sync::PeerPresence;
use std::collections::BTreeMap;
use std::mem::take;
use std::time::Duration;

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
