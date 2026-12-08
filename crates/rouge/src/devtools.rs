mod overlay;
mod server;
mod stage;

pub(crate) use overlay::Overlay;

use crate::driver::Driver;
use crate::platform::warn;
use rouge_core::inspect::{Actor, InspectError, Journal, Step, Turn, perform};
use rouge_core::{KeyConvention, Modifiers, Ui, WindowId};
use rouge_inspect::{Command, Reply, Request, socket_dir};
use rouge_render::{Point, Rect};
use server::{Asked, Server};
use stage::{LiveStage, Notify};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::env::{var, var_os};
use std::mem::take;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::id as process_id;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};
use winit::event::{ElementState, MouseButton, Touch, TouchPhase, WindowEvent};
use winit::keyboard::{Key, NamedKey};
use winit::window::Window;

const JOURNAL: usize = 256;
const SLACK: f32 = 0.5;
const SETTLE: Duration = Duration::from_millis(250);
const TYPING: Duration = Duration::from_millis(200);
const LONGEST: f64 = 86_400.0;
const NOBODY: &str = "nobody picked an element in time";
const TOOK_OVER: &str = "interrupted: the user took over";

#[derive(Clone, Copy, PartialEq)]
enum Pointer {
    Physical,
    Strayed,
    Driven,
}

#[derive(Clone, Copy, PartialEq)]
enum Picking {
    Off,
    Choosing(Option<Instant>),
    Releasing,
}

struct Held {
    id: u64,
    since: u64,
    reply: Sender<Reply>,
}

struct Waiting {
    held: Held,
    quiet: Duration,
    until: Option<Instant>,
    actor: Option<Actor>,
    calm: (Instant, u64),
}

struct Pane {
    id: WindowId,
    driver: Rc<RefCell<Driver>>,
    window: Arc<Window>,
    physical: Option<Point>,
    pointer: Pointer,
    picking: Picking,
    picker: Option<Held>,
    seen: Option<u64>,
    waits: Vec<Waiting>,
}

impl Pane {
    fn journal<T>(&self, act: impl FnOnce(&mut Journal, &Ui) -> T) -> Option<T> {
        self.driver.borrow_mut().ui().journaled(act)
    }

    fn head(&self) -> u64 {
        self.journal(|journal, _| journal.head())
            .unwrap_or_default()
    }

    fn reply(&mut self, id: u64, since: u64, error: Option<String>) -> Reply {
        let turns = self.journal(|journal, _| journal.since(since).cloned().collect());
        let seq = self.head();
        self.seen = Some(seq);
        Reply {
            id,
            seq,
            turns: turns.unwrap_or_default(),
            output: String::new(),
            error,
        }
    }

    fn release(&mut self, held: Held, error: Option<String>) {
        let _ = held.reply.send(self.reply(held.id, held.since, error));
    }

    fn owe(&mut self, held: Held) {
        self.waits.push(Waiting {
            held,
            quiet: Duration::ZERO,
            until: None,
            actor: None,
            calm: (Instant::now(), self.head()),
        });
    }

    fn mark(&self, pill: Option<&'static str>, ring: Option<Rect>) {
        if let Some(overlay) = self.driver.borrow().overlay() {
            overlay.mark(pill, ring);
        }
    }

    fn pick(&mut self, picking: Picking) {
        self.picking = picking;
        let choosing = matches!(picking, Picking::Choosing(_));
        let ring = self.physical.filter(|_| choosing);
        let ring = ring.and_then(|at| self.driver.borrow_mut().ui().bounds_at(at));
        self.mark(choosing.then_some("pick an element"), ring);
        if let Some(held) = self.picker.take_if(|_| !choosing) {
            self.release(held, Some(NOBODY.to_owned()));
        }
    }

    fn picked(&mut self) {
        let Some(at) = self.physical else {
            return self.pick(Picking::Releasing);
        };
        let held = self.picker.take();
        self.pick(Picking::Releasing);
        let seq = self.journal(|journal, ui| {
            journal.settle(ui, true);
            let seq = journal.open(ui, Actor::User, format!("pick {}", ui.target_at(at)));
            if let Some(turn) = journal.last_mut() {
                turn.entry.output = ui.inspect_at(at).unwrap_or_default();
            }
            journal.close(ui);
            seq
        });
        if let Some((held, seq)) = held.zip(seq) {
            let since = seq - 1;
            self.release(Held { since, ..held }, None);
        }
    }

    fn restore(&mut self) {
        if self.pointer != Pointer::Strayed {
            return;
        }
        self.pointer = Pointer::Physical;
        self.mark(None, None);
        let mut driver = self.driver.borrow_mut();
        match self.physical {
            Some(at) => driver.ui().pointer_moved(at),
            None => driver.ui().pointer_left(),
        }
    }
}

type Run = Pin<Box<dyn Future<Output = ()>>>;

pub(crate) struct Devtools {
    server: Server,
    panes: Vec<Pane>,
    jobs: VecDeque<(WindowId, Vec<String>, Held, bool)>,
    active: Option<(WindowId, Run, Held, bool)>,
    wake: Rc<Cell<Option<Instant>>>,
    notify: Notify,
    shots: PathBuf,
}

impl Devtools {
    pub(crate) fn start(notify: impl Fn() + Clone + Send + Sync + 'static) -> Option<Devtools> {
        let wanted = match var("ROUGE_DEVTOOLS").as_deref() {
            Ok("0" | "off" | "false") => false,
            Ok(_) => true,
            Err(_) => cfg!(debug_assertions),
        };
        if !wanted {
            return None;
        }
        let server = Server::start(notify.clone());
        let server = server.map_err(|error| warn(&format!("devtools are off: {error}")));
        let shots = var_os("ROUGE_SHOTS").map_or_else(
            || socket_dir().join(format!("shots-{}", process_id())),
            PathBuf::from,
        );
        Some(Devtools {
            server: server.ok()?,
            panes: Vec::new(),
            jobs: VecDeque::new(),
            active: None,
            wake: Rc::default(),
            notify: Arc::new(notify),
            shots,
        })
    }

    pub(crate) fn opened(&mut self, window: &Arc<Window>, driver: &Rc<RefCell<Driver>>) {
        let id = {
            let mut driver = driver.borrow_mut();
            driver.ui().record(Journal::new(JOURNAL).slack(SLACK));
            driver.ui().lift_input(true);
            driver.window()
        };
        self.panes.push(Pane {
            id,
            driver: driver.clone(),
            window: window.clone(),
            physical: None,
            pointer: Pointer::Physical,
            picking: Picking::Off,
            picker: None,
            seen: None,
            waits: Vec::new(),
        });
    }

    pub(crate) fn closed(&mut self, window: WindowId) {
        self.active.take_if(|(active, ..)| *active == window);
        self.jobs.retain(|(job, ..)| *job != window);
        self.panes.retain(|pane| pane.id != window);
    }

    pub(crate) fn turn(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let mut deadline = None;
        let mut sooner =
            |at: Instant| deadline = Some(deadline.map_or(at, |due: Instant| due.min(at)));
        let finished = |pane: &&Pane| pane.driver.borrow().finished();
        while let Some(gone) = self.panes.iter().find(finished) {
            self.closed(gone.id);
        }
        let (driven, lifting) = (self.driven(), self.lifting());
        for pane in &mut self.panes {
            if let Picking::Choosing(Some(at)) = pane.picking {
                if now >= at {
                    pane.pick(Picking::Off);
                } else {
                    sooner(at);
                }
            }
            if driven != Some(pane.id) || lifting {
                pane.journal(|journal, ui| journal.settle(ui, false));
            }
        }
        while let Ok(asked) = self.server.asked.try_recv() {
            self.answer(asked, now);
        }
        self.wake.set(None);
        loop {
            if self.active.is_none() {
                let Some((window, steps, held, user)) = self.jobs.pop_front() else {
                    break;
                };
                self.begin(window, steps, held, user);
                continue;
            }
            let mut context = Context::from_waker(Waker::noop());
            let polled = (self.active.as_mut()).map(|(_, run, ..)| run.as_mut().poll(&mut context));
            let Some(Poll::Ready(())) = polled else {
                break;
            };
            self.finish();
        }
        self.wake.get().into_iter().for_each(&mut sooner);
        let driven = self.driven();
        for pane in &mut self.panes {
            let unsettled = |journal: &mut Journal| journal.is_open() || journal.lifting();
            let busy = driven == Some(pane.id)
                || self.jobs.iter().any(|(job, ..)| *job == pane.id)
                || pane.journal(|journal, _| unsettled(journal)) == Some(true);
            if busy && driven != Some(pane.id) {
                sooner(now + TYPING);
            }
            let head = pane.head();
            for mut wait in take(&mut pane.waits) {
                if busy || wait.calm.1 != head {
                    wait.calm = (now, head);
                }
                let (since, actor) = (wait.held.since, wait.actor);
                let by = |turn: &Turn| actor.is_none_or(|actor| turn.actor == actor);
                let acted = pane.journal(|journal, _| journal.since(since).any(by)) == Some(true);
                let calm = (acted && !busy).then_some(wait.calm.0 + wait.quiet);
                let late = wait.until.is_some_and(|until| now >= until);
                if late || calm.is_some_and(|calm| now >= calm) {
                    pane.release(wait.held, None);
                } else {
                    wait.until.into_iter().chain(calm).for_each(&mut sooner);
                    pane.waits.push(wait);
                }
            }
        }
        deadline
    }

    pub(crate) fn input(
        &mut self,
        window: WindowId,
        event: &WindowEvent,
        modifiers: Modifiers,
    ) -> bool {
        let driving = self.driven() == Some(window);
        let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == window) else {
            return false;
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let scale = pane.driver.borrow_mut().ui().scale();
                let at = Point::new(position.x as f32 / scale, position.y as f32 / scale);
                pane.physical = Some(at);
                if driving {
                    return true;
                }
                if pane.pointer == Pointer::Strayed {
                    pane.pointer = Pointer::Physical;
                    pane.mark(None, None);
                }
                if let Picking::Choosing(_) = pane.picking {
                    pane.pick(pane.picking);
                }
                false
            }
            WindowEvent::CursorLeft { .. } => {
                pane.physical = None;
                driving
            }
            WindowEvent::MouseInput { state, button, .. } => match (state, pane.picking) {
                (ElementState::Pressed, Picking::Choosing(_)) => {
                    if *button == MouseButton::Left {
                        pane.picked();
                    } else {
                        pane.pick(Picking::Releasing);
                    }
                    true
                }
                (ElementState::Released, Picking::Releasing) => {
                    pane.picking = Picking::Off;
                    true
                }
                (ElementState::Pressed, _) => self.take_over(window),
                (ElementState::Released, _) => false,
            },
            WindowEvent::MouseWheel { .. }
            | WindowEvent::Touch(Touch {
                phase: TouchPhase::Started,
                ..
            }) => self.take_over(window),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed => {
                let escape = event.logical_key == Key::Named(NamedKey::Escape);
                let chord = KeyConvention::default().command(modifiers) && modifiers.shift;
                let picks = matches!(&event.logical_key, Key::Character(key) if chord && key.eq_ignore_ascii_case("c"));
                let choosing = matches!(pane.picking, Picking::Choosing(_));
                if picks || (escape && choosing) {
                    pane.pick(if picks {
                        Picking::Choosing(None)
                    } else {
                        Picking::Off
                    });
                    return true;
                }
                self.take_over(window)
            }
            _ => false,
        }
    }

    fn driven(&self) -> Option<WindowId> {
        self.active.as_ref().map(|(window, ..)| *window)
    }

    fn lifting(&self) -> bool {
        self.active.as_ref().is_some_and(|(.., user)| *user)
    }

    fn answer(&mut self, asked: Asked, now: Instant) {
        let refused = |id: u64, error: String| Reply {
            id,
            error: Some(error),
            ..Reply::default()
        };
        let Request {
            id,
            window,
            command,
        } = match asked.request {
            Ok(request) => request,
            Err(error) => {
                let error = format!("that line is not a request: {error}");
                let _ = asked.reply.send(refused(0, error));
                return;
            }
        };
        let focused = self.panes.iter().position(|pane| pane.window.has_focus());
        let index = match window {
            Some(index) => usize::try_from(index).ok(),
            None => Some(focused.unwrap_or(0)),
        };
        let pane = index.and_then(|index| self.panes.get_mut(index));
        let Some(pane) = pane.filter(|_| command != Command::Windows) else {
            let _ = asked.reply.send(match (&command, window) {
                (Command::Windows, _) => Reply {
                    id,
                    output: self.windows(),
                    ..Reply::default()
                },
                (_, Some(window)) => refused(id, format!("there is no window {window}")),
                (_, None) => refused(id, "the app has no window".to_owned()),
            });
            return;
        };
        let seq = pane.head();
        let since = pane.seen.unwrap_or(seq);
        let reply = asked.reply;
        let held = Held { id, since, reply };
        let after = |seconds: f64| {
            Duration::try_from_secs_f64(seconds.clamp(0.0, LONGEST)).unwrap_or_default()
        };
        match command {
            Command::Do { at: Some(at), .. } if at != seq => {
                let stale = format!("stale: the journal is at #{seq}, not #{at}");
                pane.release(Held { since: at, ..held }, Some(stale));
            }
            Command::Do { steps, .. } if steps.is_empty() => pane.release(held, None),
            Command::Do { steps, user, .. } => self.jobs.push_back((pane.id, steps, held, user)),
            Command::Turns { since, last } => {
                let mut reply = pane.reply(id, since, None);
                let last = last.unwrap_or(usize::MAX);
                reply.turns.drain(..reply.turns.len().saturating_sub(last));
                let _ = held.reply.send(reply);
            }
            Command::Wait {
                quiet,
                timeout,
                actor,
            } => pane.waits.push(Waiting {
                held,
                quiet: after(quiet),
                until: timeout.map(|timeout| now + after(timeout)),
                actor,
                calm: (now, seq),
            }),
            Command::Pick { timeout } => {
                pane.pick(Picking::Choosing(Some(now + after(timeout))));
                let since = u64::MAX;
                pane.picker = Some(Held { since, ..held });
                pane.window.request_redraw();
            }
            Command::Windows => {}
        }
    }

    fn begin(&mut self, window: WindowId, steps: Vec<String>, held: Held, user: bool) {
        let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == window) else {
            return;
        };
        pane.journal(|journal, ui| journal.settle(ui, true));
        pane.driver.borrow_mut().ui().lift_input(user);
        pane.pointer = Pointer::Driven;
        let stage = LiveStage {
            driver: pane.driver.clone(),
            window: pane.window.clone(),
            wake: self.wake.clone(),
            notify: self.notify.clone(),
            shots: self.shots.clone(),
            frames: 0,
        };
        self.active = Some((window, Box::pin(batch(stage, steps, user)), held, user));
    }

    fn finish(&mut self) {
        let Some((window, _, held, _)) = self.active.take() else {
            return;
        };
        if let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == window) {
            pane.driver.borrow_mut().ui().lift_input(true);
            pane.pointer = Pointer::Strayed;
            pane.owe(held);
        }
    }

    fn take_over(&mut self, window: WindowId) -> bool {
        let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == window) else {
            return false;
        };
        if let Some((_, _, held, _)) = self.active.take_if(|(active, ..)| *active == window) {
            pane.pointer = Pointer::Strayed;
            let mut driver = pane.driver.borrow_mut();
            let ui = driver.ui();
            ui.pointer_cancel();
            ui.lift_input(true);
            ui.journaled(|journal, ui| {
                let agent = journal.last_mut().filter(|turn| turn.actor == Actor::Agent);
                if let Some(turn) = agent {
                    turn.entry.error = Some(TOOK_OVER.to_owned());
                }
                journal.close(ui);
            });
            drop(driver);
            pane.owe(held);
        }
        pane.restore();
        false
    }

    fn windows(&self) -> String {
        let lines = self.panes.iter().enumerate().map(|(index, pane)| {
            let size = pane.driver.borrow_mut().ui().size();
            let focused = if pane.window.has_focus() {
                " focused"
            } else {
                ""
            };
            let (head, title) = (pane.head(), pane.window.title());
            format!(
                "{index} {title:?} {}x{} #{head}{focused}",
                size.width, size.height
            )
        });
        lines.collect::<Vec<_>>().join("\n")
    }
}

async fn batch(mut stage: LiveStage, steps: Vec<String>, user: bool) {
    if user {
        return lifted(stage, steps).await;
    }
    for (index, line) in steps.iter().enumerate() {
        stage.journal(|journal, ui| journal.open(ui, Actor::Agent, line.trim().to_owned()));
        let done = match line.parse::<Step>() {
            Ok(step) => perform(&mut stage, &step).await,
            Err(error) => Err(InspectError::from(error)),
        };
        let quiet = stage.quiet(SETTLE).await;
        let failed = done.is_err();
        let skipped = steps.len() - index - 1;
        stage.journal(|journal, ui| {
            journal.close(ui);
            let changed = (journal.last_mut()).is_some_and(|turn| !turn.entry.changes.is_empty());
            if !quiet && changed {
                journal.note(format!("busy: {}", ui.busy().join("; ")));
            }
            if let Some(turn) = journal.last_mut() {
                match done {
                    Ok(output) => turn.entry.output = collapse(&output),
                    Err(error) => turn.entry.error = Some(error.to_string()),
                }
            }
            match skipped {
                _ if !failed => {}
                0 => {}
                1 => journal.note("1 later step was skipped"),
                skipped => journal.note(format!("{skipped} later steps were skipped")),
            }
        });
        if failed {
            break;
        }
    }
}

async fn lifted(mut stage: LiveStage, steps: Vec<String>) {
    for line in steps {
        let done = match line.parse::<Step>() {
            Ok(step) => perform(&mut stage, &step).await,
            Err(error) => Err(InspectError::from(error)),
        };
        if let Err(error) = done {
            stage.journal(|journal, ui| {
                journal.open(ui, Actor::Agent, line.trim().to_owned());
                if let Some(turn) = journal.last_mut() {
                    turn.entry.error = Some(error.to_string());
                }
                journal.close(ui);
            });
            break;
        }
    }
}

fn collapse(output: &str) -> String {
    let mut lines: Vec<(&str, usize)> = Vec::new();
    for line in output.lines() {
        match lines.last_mut() {
            Some((last, count)) if *last == line => *count += 1,
            _ => lines.push((line, 1)),
        }
    }
    let shown = lines.iter().map(|(line, count)| match count {
        1 => (*line).to_owned(),
        count => format!("{line} (x{count})"),
    });
    shown.collect::<Vec<_>>().join("\n")
}
