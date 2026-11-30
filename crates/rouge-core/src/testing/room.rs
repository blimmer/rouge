use rouge_editor::testing::LocalNetwork;
use rouge_editor::{
    Attrs, Document, EditError, Editor, PeerPresence, ReplicaId, Selection, Session, ViewId,
};
use rouge_reactive::{Signal, Stored, effect, signal, stored, untrack};
use rouge_render::Color;
use std::rc::Rc;
use std::time::Duration;

const MAX_ROUNDS: usize = 1024;

pub struct RoomBuilder {
    document: Document,
    members: Vec<(String, u32)>,
    latencies: Vec<(usize, Duration)>,
}

impl RoomBuilder {
    pub fn member(mut self, name: impl Into<String>, rgb: u32) -> Self {
        self.members.push((name.into(), rgb));
        self
    }

    pub fn latency(mut self, member: usize, latency: Duration) -> Self {
        self.latencies.push((member, latency));
        self
    }

    pub fn build(self) -> Result<Room, EditError> {
        let mut network = LocalNetwork::new();
        let mut members = Vec::with_capacity(self.members.len());
        for (index, (name, rgb)) in self.members.into_iter().enumerate() {
            let replica = ReplicaId::new(index as u64 + 1);
            let mut editor = Editor::new(self.document.fork(replica));
            let view = editor.attach(Selection::caret(0))?;
            network.join(replica);
            members.push(Member {
                name: Rc::from(name),
                rgb,
                replica,
                view,
                session: stored(Session::new(&editor)),
                editor: signal(editor),
            });
        }
        for (index, latency) in self.latencies {
            if let Some(member) = members.get(index) {
                network.set_latency(member.replica, latency);
            }
        }
        let room = Room {
            network: stored(network),
            changes: signal(0),
            members: stored(members),
        };
        for member in room.members() {
            room.publish(member);
        }
        Ok(room)
    }
}

#[derive(Clone, Debug)]
pub struct Member {
    name: Rc<str>,
    rgb: u32,
    replica: ReplicaId,
    view: ViewId,
    editor: Signal<Editor>,
    session: Stored<Session>,
}

impl Member {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn color(&self) -> Color {
        Color::rgb(self.rgb)
    }

    pub fn replica(&self) -> ReplicaId {
        self.replica
    }

    pub fn view(&self) -> ViewId {
        self.view
    }

    pub fn editor(&self) -> Signal<Editor> {
        self.editor
    }

    fn presence(&self, model: &Editor) -> Option<PeerPresence> {
        let metadata = Attrs::new()
            .with("name", &*self.name)
            .with("color", i64::from(self.rgb));
        let selection = model.anchor_selection(self.view).ok()?.clone();
        Some(PeerPresence::new(selection).with_metadata(metadata))
    }
}

#[derive(Clone, Copy)]
pub struct Room {
    network: Stored<LocalNetwork>,
    changes: Signal<u64>,
    members: Stored<Vec<Member>>,
}

impl Room {
    pub fn builder(document: Document) -> RoomBuilder {
        RoomBuilder {
            document,
            members: Vec::new(),
            latencies: Vec::new(),
        }
    }

    pub fn members(&self) -> Vec<Member> {
        self.members.get()
    }

    pub fn member(&self, index: usize) -> Option<Member> {
        self.members.with(|members| members.get(index).cloned())
    }

    pub fn network<T>(&self, f: impl FnOnce(&LocalNetwork) -> T) -> T {
        self.changes.with(|_| ());
        self.network.with(f)
    }

    pub fn set_online(&self, member: &Member, online: bool) {
        self.change(|network| network.set_online(member.replica, online));
    }

    pub fn set_latency(&self, member: &Member, latency: Duration) {
        self.change(|network| network.set_latency(member.replica, latency));
    }

    pub fn advance(&self, elapsed: Duration) {
        untrack(|| {
            self.network.update(|network| network.advance(elapsed));
            self.deliver();
        });
    }

    pub fn settle(&self) {
        for _ in 0..MAX_ROUNDS {
            let advanced = untrack(|| {
                let advanced = self.network.update(LocalNetwork::advance_to_next_delivery);
                if advanced {
                    self.deliver();
                }
                advanced
            });
            if !advanced {
                return;
            }
        }
    }

    fn deliver(&self) {
        for member in self.members() {
            let due = self.network.with(|network| {
                network
                    .next_delivery()
                    .is_some_and(|at| at <= network.now())
            });
            if !due {
                return;
            }
            let inbox = self.change(|network| network.receive(member.replica));
            if inbox.is_empty() {
                continue;
            }
            let session = member.session;
            member.editor.try_update(|model| {
                session.update(|session| {
                    for message in inbox {
                        session.receive(model, message);
                    }
                });
            });
        }
    }

    fn publish(self, member: Member) {
        effect(move || {
            let messages = member.editor.with(|model| {
                let presence = member.presence(model);
                member
                    .session
                    .update(|session| session.outgoing(model, presence))
            });
            if !messages.is_empty() {
                self.change(|network| {
                    for message in messages {
                        network.send(message);
                    }
                });
            }
        });
    }

    fn change<T>(&self, f: impl FnOnce(&mut LocalNetwork) -> T) -> T {
        let result = self.network.update(f);
        untrack(|| self.changes.update(|changes| *changes += 1));
        result
    }
}
