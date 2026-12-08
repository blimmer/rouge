#[cfg(not(target_arch = "wasm32"))]
use crate::pool::Pool;
use crate::stats::ReactiveStats;
use crate::task::Executor;
use crate::trace::{TraceEvent, TraceKind};
use indexmap::IndexSet;
use slotmap::{Key, SecondaryMap, SlotMap, new_key_type};
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::mem::{DropGuard, take};
use std::panic::Location;
use std::ptr::eq;
use std::rc::Rc;
#[cfg(feature = "tokio-rt")]
use tokio::runtime::Handle;

new_key_type! {
    pub(crate) struct NodeId;
}

const MAX_FLUSH_ROUNDS: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum State {
    #[default]
    Clean,
    Check,
    Dirty,
}

pub(crate) type Value = Rc<RefCell<dyn Any>>;
pub(crate) type Compute = Rc<dyn Fn() -> bool>;

#[derive(Default)]
struct Node {
    state: State,
    value: Option<Value>,
    compute: Option<Compute>,
    sources: Vec<(NodeId, u64)>,
    previous: Vec<(NodeId, u64)>,
    version: u64,
    checked: u64,
    computing: bool,
    subscribers: IndexSet<NodeId>,
    owner: Option<NodeId>,
    children: IndexSet<NodeId>,
    cleanups: Vec<Box<dyn FnOnce()>>,
    contexts: HashMap<TypeId, Rc<dyn Any>>,
    #[cfg(debug_assertions)]
    created_at: Option<Site>,
}

impl Node {
    fn is_memo(&self) -> bool {
        self.compute.is_some() && self.value.is_some()
    }

    fn is_linked(&self) -> bool {
        !self.is_memo() || !self.subscribers.is_empty()
    }

    fn is_current(&self, epoch: u64) -> bool {
        self.state == State::Clean && (self.is_linked() || self.computing || self.checked == epoch)
    }

    fn reads(&self, source: NodeId) -> bool {
        self.sources.iter().rev().any(|(id, _)| *id == source)
    }
}

fn link(nodes: &mut SlotMap<NodeId, Node>, subscriber: NodeId, source: NodeId) {
    let Some(node) = nodes.get_mut(source) else {
        return;
    };
    let linked = node.is_linked();
    if node.subscribers.insert(subscriber) && !linked {
        let sources = take(&mut node.sources);
        for (next, _) in &sources {
            link(nodes, source, *next);
        }
        nodes[source].sources = sources;
    }
}

fn unlink(nodes: &mut SlotMap<NodeId, Node>, subscriber: NodeId, source: NodeId) {
    let Some(node) = nodes.get_mut(source) else {
        return;
    };
    if node.subscribers.swap_remove(&subscriber) && !node.is_linked() {
        let (sources, previous) = (take(&mut node.sources), take(&mut node.previous));
        for (next, _) in sources.iter().chain(&previous) {
            unlink(nodes, source, *next);
        }
        let node = &mut nodes[source];
        (node.sources, node.previous) = (sources, previous);
    }
}

pub(crate) type Site = &'static Location<'static>;

#[derive(Default)]
struct Trace {
    events: Vec<TraceEvent>,
    causes: SecondaryMap<NodeId, NodeId>,
}

#[derive(Default)]
pub(crate) struct Graph {
    nodes: RefCell<SlotMap<NodeId, Node>>,
    observer: Cell<Option<NodeId>>,
    owner: Cell<Option<NodeId>>,
    pending_effects: RefCell<Vec<NodeId>>,
    marks: RefCell<Vec<(NodeId, State, NodeId)>>,
    epoch: Cell<u64>,
    batch_depth: Cell<u32>,
    flushing: Cell<bool>,
    pub(crate) executor: Executor,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) pool: Pool,
    stats: Cell<ReactiveStats>,
    run_once: Cell<bool>,
    stale_reads: RefCell<Vec<Site>>,
    trace: RefCell<Option<Box<Trace>>>,
    #[cfg(feature = "tokio-rt")]
    pub(crate) tokio: RefCell<Option<Handle>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Graph>>> = const { RefCell::new(None) };
}

pub(crate) fn try_with_rt<T>(f: impl FnOnce(&Graph) -> T) -> Option<T> {
    let graph = CURRENT.with(|current| current.borrow().clone())?;
    Some(f(&graph))
}

#[track_caller]
pub(crate) fn with_rt<T>(f: impl FnOnce(&Graph) -> T) -> T {
    match try_with_rt(f) {
        Some(result) => result,
        None => panic!(
            "rouge-reactive: no runtime is entered on this thread; create a `Runtime` and \
             hold the guard returned by `Runtime::enter` while using signals, effects and scopes"
        ),
    }
}

struct Owned(Rc<Graph>);

impl Drop for Owned {
    fn drop(&mut self) {
        let _entered = Entered::new(&self.0, None);
        self.0.teardown();
    }
}

pub struct Runtime {
    owned: Rc<Owned>,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime::owning(Graph::default())
    }
}

impl Runtime {
    pub fn new() -> Runtime {
        Runtime::default()
    }

    pub fn with_waker(waker: impl Fn() + Send + Sync + 'static) -> Runtime {
        Runtime::owning(Graph {
            executor: Executor::new(Some(Box::new(waker))),
            ..Graph::default()
        })
    }

    fn owning(graph: Graph) -> Runtime {
        Runtime {
            owned: Rc::new(Owned(Rc::new(graph))),
        }
    }

    pub fn enter(&self) -> Entered {
        Entered::new(&self.owned.0, Some(self.owned.clone()))
    }
}

#[must_use = "the runtime is only current while this guard is alive"]
pub struct Entered {
    previous: Option<Rc<Graph>>,
    _runtime: Option<Rc<Owned>>,
}

impl Entered {
    fn new(graph: &Rc<Graph>, runtime: Option<Rc<Owned>>) -> Entered {
        Entered {
            previous: CURRENT.with(|current| current.replace(Some(graph.clone()))),
            _runtime: runtime,
        }
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        let exited = CURRENT.with(|current| current.replace(self.previous.take()));
        drop(exited);
    }
}

pub(crate) fn scoped<T: Copy>(cell: &Cell<T>, value: T) -> DropGuard<T, impl FnOnce(T) + '_> {
    DropGuard::new(cell.replace(value), move |previous| cell.set(previous))
}

impl Graph {
    pub(crate) fn create_node(
        &self,
        owner: Option<NodeId>,
        value: Option<Value>,
        compute: Option<Compute>,
        at: Site,
    ) -> NodeId {
        let mut nodes = self.nodes.borrow_mut();
        let owner = owner.filter(|o| nodes.contains_key(*o));
        let state = if compute.is_some() {
            State::Dirty
        } else {
            State::Clean
        };
        let id = nodes.insert(Node {
            state,
            value,
            compute,
            owner,
            #[cfg(debug_assertions)]
            created_at: Some(at),
            ..Default::default()
        });
        #[cfg(not(debug_assertions))]
        let _ = at;
        if let Some(owner) = owner {
            nodes[owner].children.insert(id);
        }
        self.count(|stats| stats.nodes_created += 1);
        id
    }

    fn site(&self, id: NodeId) -> Option<Site> {
        #[cfg(debug_assertions)]
        return self.nodes.borrow().get(id)?.created_at;
        #[cfg(not(debug_assertions))]
        {
            let _ = id;
            None
        }
    }

    fn record(&self, kind: TraceKind, id: NodeId) {
        if self.trace.borrow().is_none() {
            return;
        }
        let at = self.site(id);
        if let Some(trace) = self.trace.borrow_mut().as_mut() {
            let cause = trace.causes.remove(id).map(|cause| cause.data().as_ffi());
            trace.events.push(TraceEvent {
                kind,
                node: id.data().as_ffi(),
                at,
                cause,
            });
        }
    }

    pub(crate) fn start_trace(&self) {
        self.trace.replace(Some(Box::default()));
    }

    pub(crate) fn take_trace(&self) -> Vec<TraceEvent> {
        self.trace.take().map_or_default(|trace| trace.events)
    }

    pub(crate) fn observer(&self) -> Option<u64> {
        self.observer.get().map(|id| id.data().as_ffi())
    }

    pub(crate) fn run_once<T>(&self, f: impl FnOnce() -> T) -> T {
        let _run_once = scoped(&self.run_once, true);
        f()
    }

    pub(crate) fn untracked<T>(&self, f: impl FnOnce() -> T) -> T {
        let _run_once = scoped(&self.run_once, false);
        self.with_owner(self.current_owner(), f)
    }

    pub(crate) fn take_stale_reads(&self) -> Vec<Site> {
        take(&mut *self.stale_reads.borrow_mut())
    }

    fn note_read(&self, at: Site) {
        let mut stale = self.stale_reads.borrow_mut();
        if !stale.iter().any(|seen| eq(*seen, at)) {
            stale.push(at);
        }
    }

    fn count(&self, f: impl FnOnce(&mut ReactiveStats)) {
        let mut stats = self.stats.get();
        f(&mut stats);
        self.stats.set(stats);
    }

    pub(crate) fn stats(&self) -> ReactiveStats {
        self.stats.get()
    }

    pub(crate) fn is_alive(&self, id: NodeId) -> bool {
        self.nodes.borrow().contains_key(id)
    }

    pub(crate) fn is_observed(&self, id: NodeId) -> bool {
        self.nodes
            .borrow()
            .get(id)
            .is_some_and(|node| !node.subscribers.is_empty())
    }

    pub(crate) fn current_owner(&self) -> Option<NodeId> {
        self.owner.get()
    }

    pub(crate) fn read(&self, id: NodeId, tracked: bool, at: Site) -> Option<Value> {
        if tracked && self.run_once.get() && self.is_alive(id) {
            self.note_read(at);
        }
        {
            let mut nodes = self.nodes.borrow_mut();
            let node = nodes.get(id)?;
            if node.is_current(self.epoch.get()) {
                let value = node.value.clone();
                if tracked {
                    self.track_in(&mut nodes, id);
                }
                return value;
            }
        }
        self.update_if_necessary(id);
        let value = self.value(id)?;
        if tracked {
            self.track(id);
        }
        Some(value)
    }

    pub(crate) fn value(&self, id: NodeId) -> Option<Value> {
        self.nodes.borrow().get(id).and_then(|n| n.value.clone())
    }

    fn state(&self, id: NodeId) -> Option<State> {
        self.nodes.borrow().get(id).map(|n| n.state)
    }

    fn cleanup(&self, id: NodeId) {
        let (children, cleanups) = {
            let mut nodes = self.nodes.borrow_mut();
            let Some(node) = nodes.get_mut(id) else {
                return;
            };
            (take(&mut node.children), take(&mut node.cleanups))
        };
        for child in children.into_iter().rev() {
            self.dispose_inner(child, false);
        }
        for cleanup in cleanups.into_iter().rev() {
            cleanup();
        }
    }

    pub(crate) fn dispose(&self, id: NodeId) {
        self.dispose_inner(id, true);
    }

    fn dispose_inner(&self, id: NodeId, detach_from_owner: bool) {
        self.cleanup(id);
        let node = {
            let mut nodes = self.nodes.borrow_mut();
            let Some(node) = nodes.remove(id) else { return };
            for (source, _) in node.sources.iter().chain(&node.previous) {
                unlink(&mut nodes, id, *source);
            }
            for sub in &node.subscribers {
                if let Some(s) = nodes.get_mut(*sub) {
                    s.sources.retain(|(source, _)| *source != id);
                }
            }
            if detach_from_owner && let Some(owner) = node.owner.and_then(|o| nodes.get_mut(o)) {
                owner.children.swap_remove(&id);
            }
            self.count(|stats| stats.nodes_disposed += 1);
            node
        };
        drop(node);
    }

    fn teardown(&self) {
        let roots: Vec<_> = {
            let nodes = self.nodes.borrow();
            nodes
                .iter()
                .filter(|(_, node)| node.owner.is_none())
                .map(|(id, _)| id)
                .collect()
        };
        for root in roots.into_iter().rev() {
            self.dispose(root);
        }
        self.clear_tasks();
        let rest = take(&mut *self.nodes.borrow_mut());
        drop(rest);
    }

    pub(crate) fn add_cleanup(&self, f: Box<dyn FnOnce()>) {
        if let Some(owner) = self.owner.get()
            && let Some(node) = self.nodes.borrow_mut().get_mut(owner)
        {
            node.cleanups.push(f);
        }
    }

    pub(crate) fn track(&self, source: NodeId) {
        self.track_in(&mut self.nodes.borrow_mut(), source);
    }

    fn track_in(&self, nodes: &mut SlotMap<NodeId, Node>, source: NodeId) {
        let Some(observer) = self.observer.get() else {
            return;
        };
        if observer == source {
            return;
        }
        let Some(version) = nodes.get(source).map(|node| node.version) else {
            return;
        };
        let Some(obs) = nodes.get_mut(observer) else {
            return;
        };
        if obs.reads(source) {
            return;
        }
        obs.sources.push((source, version));
        if obs.is_linked() {
            link(nodes, observer, source);
        }
    }

    pub(crate) fn with_owner<T>(&self, owner: Option<NodeId>, f: impl FnOnce() -> T) -> T {
        let _observer = scoped(&self.observer, None);
        let _owner = scoped(&self.owner, owner);
        f()
    }

    pub(crate) fn notify(&self, source: NodeId) {
        self.record(TraceKind::Wrote, source);
        self.epoch.set(self.epoch.get() + 1);
        if let Some(node) = self.nodes.borrow_mut().get_mut(source) {
            node.version += 1;
        }
        self.mark_subscribers(source);
        self.flush();
    }

    fn mark_subscribers(&self, source: NodeId) {
        let mut nodes = self.nodes.borrow_mut();
        let Some(node) = nodes.get(source) else {
            return;
        };
        let mut pending = self.pending_effects.borrow_mut();
        let mut stack = self.marks.borrow_mut();
        let mut trace = self.trace.borrow_mut();
        stack.extend(node.subscribers.iter().map(|s| (*s, State::Dirty, source)));
        while let Some((id, state, from)) = stack.pop() {
            let Some(node) = nodes.get_mut(id) else {
                continue;
            };
            if node.state >= state || (node.computing && !node.reads(from)) {
                continue;
            }
            if let Some(trace) = trace.as_mut()
                && node.state == State::Clean
            {
                trace.causes.insert(id, from);
            }
            if node.state == State::Clean && node.value.is_none() {
                pending.push(id);
            }
            node.state = state;
            stack.extend(node.subscribers.iter().map(|s| (*s, State::Check, id)));
        }
    }

    pub(crate) fn update_if_necessary(&self, id: NodeId) {
        let epoch = self.epoch.get();
        {
            let mut nodes = self.nodes.borrow_mut();
            let Some(node) = nodes.get_mut(id) else {
                return;
            };
            if node.is_current(epoch) {
                return;
            }
            if node.state == State::Clean {
                node.state = State::Check;
            }
        }
        if self.state(id) == Some(State::Check) {
            let mut index = 0;
            loop {
                let source = match self.nodes.borrow().get(id) {
                    Some(node) => node.sources.get(index).copied(),
                    None => return,
                };
                let Some((source, seen)) = source else { break };
                self.update_if_necessary(source);
                let mut nodes = self.nodes.borrow_mut();
                let version = nodes.get(source).map(|source| source.version);
                let Some(node) = nodes.get_mut(id) else {
                    return;
                };
                if node.state != State::Check {
                    break;
                }
                if version != Some(seen) {
                    node.state = State::Dirty;
                    break;
                }
                index += 1;
            }
            if let Some(node) = self.nodes.borrow_mut().get_mut(id)
                && node.state == State::Check
            {
                node.state = State::Clean;
            }
        }
        if self.state(id) == Some(State::Dirty) {
            self.run_computation(id);
        }
        if let Some(node) = self.nodes.borrow_mut().get_mut(id) {
            node.checked = epoch;
        }
    }

    fn run_computation(&self, id: NodeId) {
        self.cleanup(id);
        let compute = {
            let mut nodes = self.nodes.borrow_mut();
            let Some(node) = nodes.get_mut(id) else {
                return;
            };
            node.state = State::Clean;
            let mut previous = take(&mut node.sources);
            previous.append(&mut node.previous);
            node.previous = previous;
            node.computing = true;
            node.compute
                .clone()
                .map(|compute| (compute, node.value.is_some()))
        };
        let Some((compute, memo)) = compute else {
            return;
        };
        self.record(
            if memo {
                TraceKind::Memo
            } else {
                TraceKind::Effect
            },
            id,
        );
        let changed = {
            let _run_once = scoped(&self.run_once, false);
            let _batch = scoped(&self.batch_depth, self.batch_depth.get() + 1);
            let _observer = scoped(&self.observer, Some(id));
            let _owner = scoped(&self.owner, Some(id));
            compute()
        };
        {
            let mut nodes = self.nodes.borrow_mut();
            let Some(node) = nodes.get_mut(id) else {
                return;
            };
            node.computing = false;
            if changed {
                node.version += 1;
            }
            let previous = take(&mut node.previous);
            let dropped: Vec<NodeId> = previous
                .into_iter()
                .map(|(source, _)| source)
                .filter(|source| !node.reads(*source))
                .collect();
            for source in dropped {
                unlink(&mut nodes, id, source);
            }
        }
        self.count(|stats| {
            if memo {
                stats.memos_run += 1;
            } else {
                stats.effects_run += 1;
            }
        });
        if changed {
            self.mark_subscribers(id);
        }
        self.flush();
    }

    pub(crate) fn batch<T>(&self, f: impl FnOnce() -> T) -> T {
        let result = {
            let _batch = scoped(&self.batch_depth, self.batch_depth.get() + 1);
            f()
        };
        self.flush();
        result
    }

    fn flush(&self) {
        if self.flushing.get() || self.batch_depth.get() > 0 {
            return;
        }
        let _flushing = scoped(&self.flushing, true);
        for round in 0.. {
            let queue = take(&mut *self.pending_effects.borrow_mut());
            if queue.is_empty() {
                break;
            }
            if round >= MAX_FLUSH_ROUNDS {
                debug_assert!(
                    false,
                    "rouge-reactive: effects did not settle after {MAX_FLUSH_ROUNDS} rounds; \
                     an effect is writing to a signal that (directly or indirectly) re-triggers it"
                );
                break;
            }
            for id in queue {
                self.update_if_necessary(id);
            }
        }
    }

    pub(crate) fn provide_context(&self, type_id: TypeId, value: Rc<dyn Any>) -> bool {
        let Some(owner) = self.owner.get() else {
            return false;
        };
        let mut nodes = self.nodes.borrow_mut();
        let Some(node) = nodes.get_mut(owner) else {
            return false;
        };
        node.contexts.insert(type_id, value);
        true
    }

    pub(crate) fn use_context(&self, type_id: TypeId) -> Option<Rc<dyn Any>> {
        let nodes = self.nodes.borrow();
        let mut current = self.owner.get();
        while let Some(id) = current {
            let node = nodes.get(id)?;
            if let Some(value) = node.contexts.get(&type_id) {
                return Some(value.clone());
            }
            current = node.owner;
        }
        None
    }
}
