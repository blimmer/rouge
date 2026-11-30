use crate::editor::{Editor, Update};
use crate::id::{OpId, ReplicaId, Version};
use crate::sync::{PeerPresence, SyncBatch, SyncError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Message {
    Ops {
        from: ReplicaId,
        batch: SyncBatch,
    },
    Presence {
        from: ReplicaId,
        presence: Option<PeerPresence>,
    },
}

impl Message {
    pub fn from(&self) -> ReplicaId {
        match self {
            Self::Ops { from, .. } | Self::Presence { from, .. } => *from,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SyncError> {
        serde_json::from_slice(bytes).map_err(|err| SyncError::Decode(err.to_string()))
    }
}

#[derive(Clone, Debug)]
pub struct Session {
    replica: ReplicaId,
    sent: u64,
    presence: Option<PeerPresence>,
}

impl Session {
    pub fn new(editor: &Editor) -> Self {
        let replica = editor.replica();
        Self {
            replica,
            sent: editor.version().get(replica),
            presence: None,
        }
    }

    pub fn replica(&self) -> ReplicaId {
        self.replica
    }

    pub fn outgoing(&mut self, editor: &Editor, presence: Option<PeerPresence>) -> Vec<Message> {
        let mut messages = Vec::new();
        let local = editor.version().get(self.replica);
        if local > self.sent {
            let mut since = Version::new();
            for (replica, lamport) in editor.version().entries() {
                let seen = if replica == self.replica {
                    self.sent
                } else {
                    lamport
                };
                since.observe(OpId::new(replica, seen));
            }
            self.sent = local;
            messages.push(Message::Ops {
                from: self.replica,
                batch: editor.document().ops_since(&since),
            });
        }
        if presence != self.presence {
            self.presence.clone_from(&presence);
            messages.push(Message::Presence {
                from: self.replica,
                presence,
            });
        }
        messages
    }

    pub fn receive(&self, editor: &mut Editor, message: Message) -> Option<Update> {
        match message {
            Message::Ops { from, batch } if from != self.replica => {
                Some(editor.apply_remote(batch))
            }
            Message::Presence { from, presence } if from != self.replica => {
                editor.set_peer_presence(from, presence);
                None
            }
            Message::Ops { .. } | Message::Presence { .. } => None,
        }
    }
}
