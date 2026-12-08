use crate::tokens::{Pace, Radius};
use crate::util::focus_ring;
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    Anchor, BuildCx, Color, Cursor, DelegateStyle, Div, DragEvent, DragPhase, IntoProp, Key,
    Motion, MotionProp, Point, Rect, Role, StyleDelta, Styled, View, anchor, component, div, each,
    motion, view,
};
use rouge_reactive::{
    Callback, KeyedList, Memo, ReadSignal, Signal, batch, effect, memo, on_cleanup, signal, spawn,
    stored, untrack,
};
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::RangeInclusive;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reorder<T> {
    pub item: T,
    pub before: Option<T>,
}

impl<T: PartialEq> Reorder<T> {
    fn indices(&self, keys: &[T]) -> Option<(usize, usize)> {
        let from = keys.iter().position(|key| *key == self.item)?;
        let before = match &self.before {
            Some(anchor) => keys.iter().position(|key| key == anchor)?,
            None => keys.len(),
        };
        let to = before - usize::from(from < before);
        (to != from).then_some((from, to))
    }

    fn to_index(keys: &[T], from: usize, to: usize) -> Option<Self>
    where
        T: Clone,
    {
        (from != to && to < keys.len()).then(|| Self {
            item: keys[from].clone(),
            before: keys.get(to + usize::from(from < to)).cloned(),
        })
    }

    pub fn apply(&self, keys: &mut [T]) -> bool {
        let Some((from, to)) = self.indices(keys) else {
            return false;
        };
        if from < to {
            keys[from..=to].rotate_left(1);
        } else {
            keys[to..=from].rotate_right(1);
        }
        true
    }
}

#[derive(Clone, Copy)]
pub struct SortHandle {
    input: Callback<(SortInput,)>,
    scroll_region: Memo<Option<Rect>>,
}

enum SortInput {
    Drag(DragEvent),
    Step(isize),
    Unbind,
}

impl SortHandle {
    pub fn bind(self, grip: Div) -> Div {
        on_cleanup(move || self.input.call(SortInput::Unbind));
        focus_ring(
            grip.focusable()
                .role(AccessRole::ListItem)
                .cursor(Cursor::Grab)
                .drag_scroll_within(self.scroll_region)
                .access_description("Alt and an arrow key moves this item")
                .on_drag(move |event| self.input.call(SortInput::Drag(*event)))
                .on_key_down(move |event| {
                    let by = match (event.modifiers.alt, &event.key) {
                        (true, Key::ArrowUp) => -1,
                        (true, Key::ArrowDown) => 1,
                        _ => return,
                    };
                    self.input.call(SortInput::Step(by));
                    event.stop_propagation();
                }),
        )
    }
}

pub struct Sortable {
    build: Box<dyn FnOnce(Div) -> Div>,
    style: StyleDelta,
}

impl DelegateStyle for Sortable {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl View for Sortable {
    fn build(self, cx: &mut BuildCx<'_>) {
        let root = view! { <div relative flex col/> };
        (self.build)(self.style.apply(root)).build(cx);
    }
}

#[component]
pub fn sortable<T, U, V>(list: KeyedList<T, U>, row: impl Fn(&T, &U) -> V + 'static) -> Sortable
where
    T: Eq + Hash + Clone + 'static,
    U: 'static,
    V: View,
{
    sortable_by(
        list.keys(),
        Clone::clone,
        move |change| {
            if let Some((_, to)) = list.keys().with_untracked(|keys| change.indices(keys)) {
                list.move_to(&change.item, to);
            }
        },
        move |key, handle| {
            let content =
                untrack(|| key.with_untracked(|key| list.with(key, |value| row(key, value))));
            handle.bind(view! {
                <div border=1.0 border_color=Color::TRANSPARENT rounded=Radius::Inner>{content}</div>
            })
        },
    )
}

#[component]
pub fn sortable_by<T, U, V, W>(
    items: impl IntoProp<Vec<T>, W>,
    key: impl Fn(&T) -> U + 'static,
    on_reorder: impl Fn(Reorder<U>) + 'static,
    row: impl Fn(ReadSignal<T>, SortHandle) -> V + 'static,
) -> Sortable
where
    T: Clone + PartialEq + 'static,
    U: Eq + Hash + Clone + 'static,
    V: View,
{
    let items = items.into_prop();
    let build = move |root: Div| {
        let items = memo(move || items.get());
        let get_key = stored(key);
        let key = move |item: &T| get_key.with(|get| get(item));
        let keys = items.select(move |items| items.iter().map(key).collect());
        let group = Group::new(keys, Callback::from(on_reorder));
        let rows = each(items, key, move |item| {
            group.slot(item.with_untracked(key), |handle| row(item, handle))
        });
        let line = view! {
            <div absolute left=0.0 right=0.0 top=0.0 h=2.0 bg=Role::Accent pass_through
                 translate_y={move || group.preview.with(|p| p.as_ref().map_or(0.0, |p| p.line))}
                 when=(move || group.preview.with(Option::is_none), Styled::invisible)/>
        };
        root.anchor(group.region).child(rows).child(line)
    };
    Sortable {
        build: Box::new(build),
        style: StyleDelta::default(),
    }
}

#[derive(Clone)]
struct Session<T> {
    key: T,
    anchor: Anchor,
    position: Point,
    grabbed: f32,
}

#[derive(PartialEq)]
struct Preview<T> {
    change: Reorder<T>,
    crossed: RangeInclusive<f32>,
    shift: f32,
    line: f32,
}

type Slots<T> = Signal<HashMap<T, Anchor>>;

struct Group<T: 'static> {
    keys: Memo<Vec<T>>,
    slots: Slots<T>,
    region: Anchor,
    offset: Motion,
    carried: Signal<Option<T>>,
    active_frame: Signal<Option<Rect>>,
    session: Signal<Option<Session<T>>>,
    preview: Signal<Option<Preview<T>>>,
    reorder: Callback<(Reorder<T>,)>,
}

impl<T> Copy for Group<T> {}
impl<T> Clone for Group<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Clone + Eq + Hash + 'static> Group<T> {
    fn new(keys: Memo<Vec<T>>, reorder: Callback<(Reorder<T>,)>) -> Self {
        let group = Self {
            keys,
            slots: signal(HashMap::new()),
            region: anchor(),
            offset: motion(0.0),
            carried: signal(None),
            session: signal(None),
            preview: signal(None),
            active_frame: signal(None),
            reorder,
        };
        effect(move || {
            group.preview.set_if_changed(group.follow_drag());
        });
        group
    }

    fn follow_drag(self) -> Option<Preview<T>> {
        let Some(drag) = self.session.get() else {
            self.active_frame.set_if_changed(None);
            return None;
        };
        self.keys.with(|keys| {
            let lost_anchor = self.preview.with_untracked(|p| {
                p.as_ref()
                    .and_then(|p| p.change.before.as_ref())
                    .is_some_and(|k| !keys.contains(k))
            });
            let from = keys.iter().position(|key| key == &drag.key);
            let slot = drag.anchor.layout();
            let (Some(from), false) = (from, lost_anchor || slot.is_empty()) else {
                self.active_frame.set_if_changed(None);
                self.finish(&drag.key, false);
                return None;
            };
            let region = self.region.paint_region();
            let lift = region.frame.origin - self.region.layout().origin;
            let pointer = drag.position.y - lift.y;
            self.offset.set(pointer - drag.grabbed - slot.origin.y);
            let frame = region
                .bounds
                .contains(drag.position)
                .then_some(region.frame);
            self.active_frame.set_if_changed(frame);
            let origin = frame?.origin.y - lift.y;
            self.slots.with(|slots| {
                insertion(keys, from, pointer, origin, |i| {
                    let rect = slots.get(&keys[i])?.layout();
                    (!rect.is_empty()).then_some(rect)
                })
            })
        })
    }

    fn slot<U: View>(self, key: T, row: impl FnOnce(SortHandle) -> U) -> Div {
        let spot = anchor();
        self.slots.update(|slots| {
            slots.insert(key.clone(), spot);
        });
        let remove = key.clone();
        on_cleanup(move || {
            self.slots.try_update(|slots| slots.remove(&remove));
        });
        let handle = SortHandle {
            input: Callback::from({
                let key = key.clone();
                move |input| self.input(&key, spot, input)
            }),
            scroll_region: self.active_frame.read_only(),
        };
        let shift = move || {
            if self.carried.with(|carried| carried.as_ref() == Some(&key)) {
                return MotionProp::Motion(self.offset);
            }
            MotionProp::Value(self.preview.with(|p| {
                p.as_ref()
                    .filter(|p| p.crossed.contains(&spot.layout().center().y))
                    .map_or(0.0, |p| p.shift)
            }))
        };
        let content = row(handle);
        view! {
            <div anchor=spot flex_none translate_y=shift transition=Pace::Layout
                 layout_transition=Pace::Layout>
                {content}
            </div>
        }
    }

    fn input(self, key: &T, spot: Anchor, input: SortInput) {
        match input {
            SortInput::Drag(event) => match event.phase {
                DragPhase::Start => batch(|| {
                    self.offset.set(0.0);
                    self.carried.set(Some(key.clone()));
                    self.session.set(Some(Session {
                        key: key.clone(),
                        anchor: spot,
                        position: event.position,
                        grabbed: event.position.y - spot.bounds().origin.y,
                    }));
                }),
                DragPhase::Move => self.session.update(|drag| {
                    if let Some(drag) = drag.as_mut().filter(|drag| &drag.key == key) {
                        drag.position = event.position;
                    }
                }),
                DragPhase::End => self.finish(key, true),
                DragPhase::Cancel => self.finish(key, false),
            },
            SortInput::Unbind => self.finish(key, false),
            SortInput::Step(by) => {
                let change = self.keys.with_untracked(|keys| {
                    let from = keys.iter().position(|other| other == key)?;
                    Reorder::to_index(keys, from, from.checked_add_signed(by)?)
                });
                if let Some(change) = change {
                    self.reorder.call(change);
                }
            }
        }
    }

    fn finish(self, key: &T, commit: bool) {
        if !self
            .session
            .with_untracked(|s| s.as_ref().is_some_and(|s| &s.key == key))
        {
            return;
        }
        batch(|| {
            let preview = self.preview.try_update(Option::take).flatten();
            self.session.set(None);
            if untrack(|| self.offset.get()) == 0.0 {
                self.carried.set(None);
            } else {
                let settled = self.offset.animate_to(0.0, Pace::Layout);
                let (carried, key) = (self.carried, key.clone());
                spawn(async move {
                    if settled.await {
                        carried.try_update(|carried| carried.take_if(|held| *held == key));
                    }
                });
            }
            if commit && let Some(preview) = preview {
                self.reorder.call(preview.change);
            }
        });
    }
}

fn insertion<T: Clone + PartialEq>(
    keys: &[T],
    from: usize,
    y: f32,
    origin: f32,
    frame: impl Fn(usize) -> Option<Rect>,
) -> Option<Preview<T>> {
    let mut to = 0;
    for i in (0..keys.len()).filter(|&i| i != from) {
        if y < frame(i)?.center().y {
            break;
        }
        to += 1;
    }
    let change = Reorder::to_index(keys, from, to)?;
    let target = frame(to)?;
    let source = frame(from)?;
    let (crossed, shift, line) = if to > from {
        let next = frame(from + 1)?;
        (
            next.center().y..=target.center().y,
            source.origin.y - next.origin.y,
            target.max().y - 2.0,
        )
    } else {
        let prev = frame(from - 1)?;
        (
            target.center().y..=prev.center().y,
            source.max().y - prev.max().y,
            target.origin.y,
        )
    };
    Some(Preview {
        change,
        crossed,
        shift,
        line: line - origin,
    })
}
