use super::{Gesture, Step, Target};
use crate::compositor::LayerId;
use crate::event::{Chord, Key, KeyEvent, PointerButton};
use crate::outline::Outline;
use crate::tree::FrameStats;
use crate::ui::Ui;
use rouge_render::{Point, Size};
use std::mem::take;

const DRAG_TRAVEL: f32 = 3.0;
const PAUSE: f64 = 0.4;

pub(crate) type Snapshot = (Outline, FrameStats);

pub(crate) enum Input<'a> {
    Down(PointerButton, u32, bool),
    Up,
    Cancel,
    Key(&'a KeyEvent),
    Text(&'a str),
    Scroll(Point),
    Size(Size),
}

struct Press {
    button: PointerButton,
    target: Target,
    from: Point,
    clicks: u32,
    touch: bool,
    before: Snapshot,
}

#[derive(Default)]
pub(crate) struct Lifter {
    press: Option<Press>,
    pending: Option<(Step, Snapshot, f64)>,
    done: Vec<(Step, Snapshot)>,
    wheel: Option<LayerId>,
}

impl Lifter {
    pub(crate) fn pending(&self) -> bool {
        self.press.is_some() || self.pending.is_some()
    }

    pub(crate) fn rebase(&mut self, before: &Snapshot) {
        if let Some(press) = &mut self.press {
            press.before.clone_from(before);
        }
    }

    pub(crate) fn input(&mut self, ui: &Ui, input: Input<'_>) {
        let now = ui.time();
        let step = match input {
            Input::Down(button, clicks, touch) => {
                self.press = ui.pointer().map(|from| Press {
                    button,
                    target: ui.target_at(from),
                    from,
                    clicks,
                    touch,
                    before: ui.snapshot(),
                });
                return;
            }
            Input::Up => {
                let Some((press, to)) = self.press.take().zip(ui.pointer()) else {
                    return;
                };
                if let Some(step) = self.released(&press, to) {
                    self.push(step, now, || press.before);
                }
                return;
            }
            Input::Cancel => {
                self.press = None;
                return;
            }
            Input::Key(event) => match self.keyed(event, ui.accepts_text(), now) {
                Some(step) => step,
                None => return,
            },
            Input::Text(text) => Step::Type(text.to_owned()),
            Input::Scroll(delta) => {
                let Some(at) = ui.pointer() else {
                    return;
                };
                let layer = ui.scroll_target(Point::ZERO - delta, false);
                if self.wheel == layer && self.wheeled(delta, now) {
                    return;
                }
                self.wheel = layer;
                Step::Scroll {
                    target: ui.target_at(at),
                    delta,
                }
            }
            Input::Size(size) => Step::Size(size),
        };
        self.push(step, now, || ui.snapshot());
    }

    pub(crate) fn take(&mut self, now: f64, flush: bool) -> Vec<(Step, Snapshot)> {
        let due = (self.pending.as_ref()).is_some_and(|(_, _, last)| flush || now - last >= PAUSE);
        if due {
            self.done
                .extend(self.pending.take().map(|(step, before, _)| (step, before)));
        }
        for (step, _) in &mut self.done {
            if let Step::Scroll { delta, .. } = step {
                *delta = round(*delta);
            }
        }
        take(&mut self.done)
    }

    fn wheeled(&mut self, by: Point, now: f64) -> bool {
        let Some((Step::Scroll { delta, .. }, _, at)) = &mut self.pending else {
            return false;
        };
        if now - *at >= PAUSE {
            return false;
        }
        *delta = *delta + by;
        *at = now;
        true
    }

    fn released(&self, press: &Press, to: Point) -> Option<Step> {
        let target = press.target.clone();
        let travel = to - press.from;
        if travel.x.hypot(travel.y) > DRAG_TRAVEL {
            let to = round(to);
            return Some(Step::Drag { target, to });
        }
        let again = matches!(&self.pending, Some((Step::Pointer(Gesture::Click, last), ..)) if *last == target);
        let gesture = match press.button {
            _ if press.touch => Gesture::Tap,
            PointerButton::Primary if press.clicks >= 2 && again => Gesture::DoubleClick,
            PointerButton::Primary => Gesture::Click,
            PointerButton::Secondary => Gesture::RightClick,
            PointerButton::Middle | PointerButton::Other(_) => return None,
        };
        Some(Step::Pointer(gesture, target))
    }

    fn keyed(&mut self, event: &KeyEvent, editing: bool, now: f64) -> Option<Step> {
        let held = event.modifiers;
        let plain = !(held.ctrl || held.alt || held.meta);
        let special = matches!(
            event.key,
            Key::Enter | Key::Tab | Key::Escape | Key::Backspace | Key::Delete
        );
        let typed = event.text.as_deref().filter(|text| {
            editing && plain && !special && !text.is_empty() && !text.chars().any(char::is_control)
        });
        if let Some(text) = typed {
            return Some(Step::Type(text.to_owned()));
        }
        if plain
            && event.key == Key::Backspace
            && let Some((Step::Type(text), _, last)) = &mut self.pending
            && text.pop().is_some()
        {
            *last = now;
            return None;
        }
        let named = match &event.key {
            Key::Character(text) => text.chars().count() == 1,
            key => *key != Key::Other,
        };
        let chord = Chord::new(event.key.clone(), event.modifiers);
        named.then(|| Step::Press(chord.to_string()))
    }

    fn push(&mut self, step: Step, now: f64, before: impl FnOnce() -> Snapshot) {
        if let Some((last, _, at)) = &mut self.pending
            && now - *at < PAUSE
            && join(last, &step)
        {
            *at = now;
            return;
        }
        self.done
            .extend(self.pending.take().map(|(step, before, _)| (step, before)));
        self.pending = Some((step, before(), now));
    }
}

fn join(last: &mut Step, next: &Step) -> bool {
    if let (Step::Pointer(Gesture::Click, _), Step::Pointer(Gesture::DoubleClick, _)) =
        (&*last, next)
    {
        *last = next.clone();
        return true;
    }
    match (last, next) {
        (Step::Type(text), Step::Type(more)) => text.push_str(more),
        (Step::Press(chords), Step::Press(more)) => *chords = format!("{chords} {more}"),
        (Step::Size(size), Step::Size(next)) => *size = *next,
        (
            Step::Scroll { target, delta },
            Step::Scroll {
                target: on,
                delta: by,
            },
        ) if target == on => {
            *delta = *delta + *by;
        }
        _ => return false,
    }
    true
}

pub(crate) fn round(point: Point) -> Point {
    Point::new(point.x.round(), point.y.round())
}
