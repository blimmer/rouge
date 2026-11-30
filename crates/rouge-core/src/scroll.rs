use crate::compositor::ScrollState;
use crate::control::each;
use crate::prop::{IntoProp, Prop, PropFrom};
use crate::style::{DelegateStyle, Styled};
use crate::tree::RowSource;
use crate::view::{AnyView, BuildCx, Div, View, div};
use rouge_macros::component;
use rouge_reactive::{
    KeyOrder, KeyedList, Memo, ReadSignal, Signal, effect, expect_context, memo, on_cleanup,
    provide_context, signal, untrack,
};
use rouge_render::{Point, Rect, Size};
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

mod geometry;
mod heights;
use geometry::{
    Keys, LayoutKey, Measurements, MountKey, Rows, configure_rows, observe_measurements,
};
use heights::Heights;

pub struct VirtualRows<T> {
    count: Box<dyn Fn() -> usize>,
    keys: Option<Keys<T>>,
}

impl<T: Fn() -> usize + 'static> From<T> for VirtualRows<usize> {
    fn from(count: T) -> Self {
        Self {
            count: Box::new(count),
            keys: None,
        }
    }
}

impl<T: Eq + Hash + Clone + 'static, U: 'static> From<KeyedList<T, U>> for VirtualRows<T> {
    fn from(list: KeyedList<T, U>) -> Self {
        Self {
            count: Box::new(move || list.len()),
            keys: Some(list.order()),
        }
    }
}

const OVERSCAN: usize = 8;
const FOLLOW_SLOP: f32 = 2.0;

#[component]
pub fn scroll() -> Div {
    div().scrollable()
}

pub(crate) fn scroll_key(state: Signal<ScrollState>) -> u64 {
    state.id()
}

pub trait Scrollable: View {
    fn scroll_state(self, state: Signal<ScrollState>) -> Self;
}

#[derive(Clone)]
pub enum RowHeight {
    Uniform(f32),
    Each(Rc<dyn Fn(usize) -> f32>),
}

impl PropFrom<f32> for RowHeight {
    fn prop_from(value: f32) -> Self {
        RowHeight::Uniform(value)
    }
}

impl<T: Fn(usize) -> f32 + 'static> PropFrom<T> for RowHeight {
    fn prop_from(height: T) -> Self {
        RowHeight::Each(Rc::new(height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Top,
    Center,
    Bottom,
    Visible,
}

#[derive(Clone, Copy)]
pub struct VirtualListHandle {
    state: Signal<ScrollState>,
    rows: Signal<Option<Rows>>,
    geometry: Signal<(Rect, (usize, usize))>,
    request: Signal<Option<RowRequest>>,
    top: Memo<usize>,
}

#[derive(Clone, Copy)]
struct RowRequest {
    index: usize,
    align: Align,
    top_offset: f32,
    top_inset: f32,
}

pub fn virtual_list_handle() -> VirtualListHandle {
    let state = signal(ScrollState::default());
    let rows: Signal<Option<Rows>> = signal(None);
    let top = memo(move || {
        let offset = state.get().offset.y;
        rows.with(|rows| {
            rows.as_ref()
                .filter(|rows| rows.version.is_alive())
                .map_or(0, |rows| {
                    rows.with(|rows| {
                        rows.starting_before(offset, false)
                            .min(rows.count().saturating_sub(1))
                    })
                })
        })
    });
    VirtualListHandle {
        state,
        rows,
        geometry: signal((Rect::ZERO, (0, 0))),
        request: signal(None),
        top,
    }
}

impl VirtualListHandle {
    pub fn scroll_to_row(self, index: usize, align: Align) {
        self.request.set(Some(RowRequest {
            index,
            align,
            top_offset: 0.0,
            top_inset: 0.0,
        }));
    }

    pub fn scroll_to_row_offset(self, index: usize, offset: f32) {
        self.request.set(Some(RowRequest {
            index,
            align: Align::Top,
            top_offset: offset,
            top_inset: 0.0,
        }));
    }

    pub fn reveal_row(self, index: usize, top_inset: f32) {
        self.request.set(Some(RowRequest {
            index,
            align: Align::Visible,
            top_offset: 0.0,
            top_inset,
        }));
    }

    pub fn scroll_to(self, offset: Point) {
        self.request.set(None);
        self.state.update(|state| state.scroll_to(offset));
    }

    pub fn scroll_state(self) -> Signal<ScrollState> {
        self.state
    }

    pub fn top_row(self) -> Memo<usize> {
        self.top
    }

    pub fn row_top(self, index: usize) -> f32 {
        self.rows.with(|rows| {
            rows.as_ref()
                .filter(|rows| rows.version.is_alive())
                .map_or(0.0, |rows| rows.with(|rows| rows.top(index)))
        })
    }

    pub fn row_bounds(self, index: usize) -> Option<Rect> {
        let (frame, window) = self.geometry.get();
        if !(window.0..window.1).contains(&index) {
            return None;
        }
        let offset = self.state.get().offset;
        self.rows.with(|rows| {
            let rows = rows.as_ref().filter(|rows| rows.version.is_alive())?;
            rows.with(|heights| {
                let height = heights.height(index);
                (index < heights.count() && height > 0.0).then(|| {
                    Rect::new(
                        frame.origin.x - offset.x,
                        frame.origin.y + heights.top(index) - offset.y,
                        frame.size.width,
                        height,
                    )
                })
            })
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowKey<T> {
    pub id: T,
    pub revision: u64,
}

impl<T> RowKey<T> {
    pub fn new(id: T, revision: u64) -> Self {
        Self { id, revision }
    }
}

#[derive(Clone, Copy)]
struct RowIndex(Memo<usize>);

pub fn virtual_row_index() -> Memo<usize> {
    expect_context::<RowIndex>().0
}

pub struct VirtualList<T, U = usize> {
    container: Div,
    count: Box<dyn Fn() -> usize>,
    row_height: Prop<RowHeight>,
    row: Rc<dyn Fn(usize) -> T>,
    keys: Option<Keys<U>>,
    measure: Option<Box<dyn Fn() -> u64>>,
    overscan: usize,
    state: Option<Signal<ScrollState>>,
    visible: Option<Signal<Range<usize>>>,
    handle: Option<VirtualListHandle>,
    follow: Option<Signal<bool>>,
    row_text: Option<Rc<dyn Fn(usize) -> String>>,
    underlay: Option<AnyView>,
    pinned: Option<Box<dyn Fn() -> Vec<usize>>>,
}

#[component]
pub fn virtual_list<T: View, U, V>(
    count: impl Into<VirtualRows<V>>,
    row_height: impl IntoProp<RowHeight, U>,
    children: impl Fn(usize) -> T + 'static,
) -> VirtualList<T, V> {
    let VirtualRows { count, keys } = count.into();
    VirtualList {
        container: scroll(),
        count,
        row_height: row_height.into_prop(),
        row: Rc::new(children),
        keys,
        measure: None,
        overscan: OVERSCAN,
        state: None,
        visible: None,
        handle: None,
        follow: None,
        row_text: None,
        underlay: None,
        pinned: None,
    }
}

impl<T, U> VirtualList<T, U> {
    pub fn row_identity<V: Clone + Eq + Hash + 'static>(
        self,
        identity: impl Fn(usize) -> RowKey<V> + 'static,
    ) -> VirtualList<T, V> {
        let count: Rc<dyn Fn() -> usize> = self.count.into();
        let len = count.clone();
        let entry = move |index| {
            let RowKey { id, revision } = identity(index);
            (id, revision)
        };
        VirtualList {
            container: self.container,
            count: Box::new(move || count()),
            row_height: self.row_height,
            row: self.row,
            keys: Some(memo(move || Rc::new((0..len()).map(&entry).collect()))),
            measure: self.measure,
            overscan: self.overscan,
            state: self.state,
            visible: self.visible,
            handle: self.handle,
            follow: self.follow,
            row_text: self.row_text,
            underlay: self.underlay,
            pinned: self.pinned,
        }
    }

    pub fn measure_rows(mut self, layout_revision: impl Fn() -> u64 + 'static) -> Self {
        self.measure = Some(Box::new(layout_revision));
        self
    }

    pub fn handle(mut self, handle: VirtualListHandle) -> Self {
        self.handle = Some(handle);
        self
    }

    pub fn overscan(mut self, rows: usize) -> Self {
        self.overscan = rows.max(1);
        self
    }

    pub fn track_rows(mut self, visible: Signal<Range<usize>>) -> Self {
        self.visible = Some(visible);
        self
    }

    pub fn follow_end(mut self, following: Signal<bool>) -> Self {
        self.follow = Some(following);
        self
    }

    pub fn row_text(mut self, text: impl Fn(usize) -> String + 'static) -> Self {
        self.row_text = Some(Rc::new(text));
        self
    }

    pub fn underlay(mut self, underlay: impl View) -> Self {
        self.underlay = Some(underlay.into_any());
        self
    }

    pub fn pinned(mut self, rows: impl Fn() -> Vec<usize> + 'static) -> Self {
        self.pinned = Some(Box::new(rows));
        self
    }
}

impl<T: View, U: Clone + Eq + Hash + 'static> Scrollable for VirtualList<T, U> {
    fn scroll_state(mut self, state: Signal<ScrollState>) -> Self {
        self.state = Some(state);
        self
    }
}

impl<T, U> DelegateStyle for VirtualList<T, U> {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.container
    }
}

impl<T: View, U: Clone + Eq + Hash + 'static> View for VirtualList<T, U> {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (row, overscan) = (self.row, self.overscan);
        let count = memo(self.count);
        let keys = self.keys;
        let follow = self.follow;
        let handle = self
            .handle
            .or_else(|| follow.map(|_| virtual_list_handle()));
        let state = self
            .state
            .or_else(|| handle.map(|handle| handle.state))
            .unwrap_or_else(|| signal(ScrollState::default()));
        let rows = Rows::new();
        let mounted: Option<Measurements<U>> =
            self.measure.as_ref().map(|_| signal(FxHashMap::default()));
        let width = signal(Size::ZERO);
        let configured = signal(0_u64);
        configure_rows(
            &rows,
            state,
            count,
            keys,
            self.row_height,
            mounted.is_some(),
            configured,
        );
        let layout = self
            .measure
            .map(|revision| memo(move || (width.get().width, revision())));
        if let (Some(mounted), Some(layout)) = (mounted, layout) {
            observe_measurements(&rows, state, keys, configured, mounted, layout);
        }
        if let Some(handle) = handle {
            attach_handle(handle, &rows, state, mounted, layout, keys);
        }
        if let (Some(following), Some(handle)) = (follow, handle) {
            follow_end(handle, state, count, following);
        }
        let visible = {
            let rows = rows.clone();
            memo(move || {
                let current = state.get();
                if current.viewport.height <= 0.0 || current.viewport.width <= 0.0 {
                    return 0..0;
                }
                rows.with(|heights| {
                    let first = heights.item_at(current.offset.y);
                    let last =
                        heights.starting_before(current.offset.y + current.viewport.height, false);
                    first.min(last)..last
                })
            })
        };
        if let Some(tracked) = self.visible {
            effect(move || {
                tracked.set_if_changed(visible.get());
            });
        }
        let range = {
            let rows = rows.clone();
            let mounted = Cell::new((0, 0));
            memo(move || {
                let visible = visible.get();
                if visible.is_empty() {
                    mounted.set((0, 0));
                    return (0, 0);
                }
                let count = rows.with(Heights::count);
                let start = (visible.start / overscan * overscan).saturating_sub(overscan);
                let end = visible
                    .end
                    .div_ceil(overscan)
                    .saturating_add(1)
                    .saturating_mul(overscan)
                    .min(count);
                let (kept_start, kept_end) = mounted.get();
                let next = if kept_start <= start && end <= kept_end && kept_end <= count {
                    (kept_start, kept_end)
                } else {
                    (start, end)
                };
                mounted.set(next);
                next
            })
        };
        let top = {
            let rows = rows.clone();
            move || rows.with(|heights| heights.top(range.get().0))
        };
        let pinned = self.pinned.map(|pinned| {
            memo(move || {
                let mut rows = pinned();
                rows.sort_unstable();
                rows.dedup();
                rows
            })
        });
        let items = {
            let rows = rows.clone();
            memo(move || {
                let (start, end) = range.get();
                let keys = keys.map(|keys| keys.get());
                let pins = pinned.map_or_default(|pinned| pinned.get());
                rows.with(|heights| {
                    let mut items = Vec::new();
                    let mut push = |index: usize| {
                        let key = mount_key(keys.as_deref(), index)?;
                        items.push((index, key));
                        Some(())
                    };
                    let pinned = |index: &usize| {
                        *index < heights.count() && heights.next_visible(*index) == *index
                    };
                    let mut pins = pins.into_iter().filter(pinned).peekable();
                    while let Some(pin) = pins.next_if(|pin| *pin < start) {
                        push(pin);
                    }
                    let mut index = heights.next_visible(start);
                    while index < end {
                        if push(index).is_none() {
                            break;
                        }
                        index = heights.next_visible(index + 1);
                    }
                    for pin in pins.filter(|pin| *pin >= end) {
                        push(pin);
                    }
                    items
                })
            })
        };
        let row_heights = rows.clone();
        let window = div()
            .absolute()
            .left(0.0)
            .right(0.0)
            .top(top)
            .layer()
            .flex()
            .col()
            .child(each(
                move || items.get(),
                |(_, key)| key.clone(),
                move |item| {
                    let index = item.select(|(index, _)| *index);
                    provide_context(RowIndex(index));
                    let mut container = div().flex_none().selection_row(index);
                    if pinned.is_some() {
                        let rows = row_heights.clone();
                        let outside = memo(move || {
                            let ((start, end), index) = (range.get(), index.get());
                            index < start || index >= end
                        });
                        let top = move || {
                            let (start, _) = range.get();
                            rows.with(|heights| heights.top(index.get()) - heights.top(start))
                        };
                        container = container.when(outside, |style| {
                            style.absolute().left(0.0).right(0.0).top(top)
                        });
                    }
                    if let Some(mounted) = mounted {
                        let size = signal(Size::ZERO);
                        let key = item.get_untracked().1;
                        mounted.update(|rows| {
                            rows.insert(key.clone(), size);
                        });
                        on_cleanup(move || {
                            if mounted.is_alive() {
                                mounted.update(|rows| {
                                    if rows.get(&key) == Some(&size) {
                                        rows.remove(&key);
                                    }
                                });
                            }
                        });
                        container = container.min_h(1.0);
                        container = container.track_size(size);
                    } else {
                        let rows = row_heights.clone();
                        let height = memo(move || {
                            let index = index.get();
                            rows.with(|heights| {
                                if index < heights.count() {
                                    heights.height(index)
                                } else {
                                    0.0
                                }
                            })
                        });
                        container = container.h(move || height.get());
                    }
                    container.child(row(index.get_untracked()))
                },
            ));
        let mut content = div()
            .relative()
            .h(move || rows.with(|heights| heights.top(heights.count())))
            .child(self.underlay)
            .child(window);
        if mounted.is_some() {
            content = content.track_size(width);
        }
        let mut container = self.container.row_source(RowSource {
            count: Rc::new(move || {
                if count.is_alive() {
                    count.get_untracked()
                } else {
                    0
                }
            }),
            identity: Rc::new(move |row| {
                keys.filter(ReadSignal::is_alive).map_or(0, |keys| {
                    keys.with_untracked(|keys| keys.entry(row).map_or(0, identity))
                })
            }),
            text: self.row_text,
        });
        if let Some(handle) = handle {
            let frame = signal(Rect::ZERO);
            effect(move || {
                handle.geometry.set_if_changed((frame.get(), range.get()));
            });
            container = container.track_bounds(frame);
        }
        container.scroll_state(state).child(content).build(cx);
    }
}

fn mount_key<T: Clone + Eq + Hash>(
    keys: Option<&KeyOrder<T>>,
    index: usize,
) -> Option<MountKey<T>> {
    match keys {
        Some(keys) => keys.entry(index).cloned().map(Ok),
        None => Some(Err(index)),
    }
}

fn identity<T: Hash>(key: &(T, u64)) -> u64 {
    let mut hasher = FxHasher::default();
    key.hash(&mut hasher);
    hasher.finish()
}

fn follow_end(
    handle: VirtualListHandle,
    state: Signal<ScrollState>,
    count: Memo<usize>,
    following: Signal<bool>,
) {
    let scroll_to_end = move || handle.scroll_to_row(usize::MAX, Align::Bottom);
    let last = Cell::new(state.get_untracked());
    effect(move || {
        let current = state.get();
        let previous = last.replace(current);
        untrack(|| {
            if current.content.height != previous.content.height
                || current.viewport.height != previous.viewport.height
            {
                if following.get() {
                    scroll_to_end();
                }
            } else if current.offset.y >= current.max_offset().y - FOLLOW_SLOP {
                following.set_if_changed(true);
            } else if current.offset.y < previous.offset.y - FOLLOW_SLOP {
                following.set_if_changed(false);
            }
        });
    });
    effect(move || {
        count.get();
        if following.get() {
            untrack(scroll_to_end);
        }
    });
}

fn attach_handle<T: Clone + Eq + Hash + 'static>(
    handle: VirtualListHandle,
    rows: &Rows,
    state: Signal<ScrollState>,
    mounted: Option<Measurements<T>>,
    layout: Option<Memo<LayoutKey>>,
    keys: Option<Keys<T>>,
) {
    handle.rows.set(Some(rows.clone()));
    let version = rows.version;
    on_cleanup(move || {
        if handle.rows.is_alive()
            && handle
                .rows
                .with_untracked(|rows| rows.as_ref().is_some_and(|rows| rows.version == version))
        {
            handle.rows.set(None);
        }
    });
    if state != handle.state {
        effect(move || {
            handle.state.set_if_changed(state.get());
        });
        effect(move || {
            let offset = handle.state.get().offset;
            let mut current = state.get_untracked();
            current.offset = offset;
            state.set_if_changed(current);
        });
    }
    let viewport = memo(move || state.get().viewport);
    let rows = rows.clone();
    effect(move || {
        let Some(RowRequest {
            index,
            align,
            top_offset,
            top_inset,
        }) = handle.request.get()
        else {
            return;
        };
        let viewport = viewport.get();
        if viewport.height <= 0.0 || viewport.width <= 0.0 {
            return;
        }
        let current = state.get_untracked();
        let target = rows.with(|rows| {
            if rows.count() == 0 {
                return None;
            }
            let index = index.min(rows.count() - 1);
            let (top, bottom) = (rows.top(index), rows.top(index + 1));
            let visible_top =
                current.offset.y + top_inset.clamp(0.0, (viewport.height - 1.0).max(0.0));
            let y = match align {
                Align::Top => top + top_offset.clamp(0.0, (bottom - top).max(0.0)),
                Align::Center => (top + bottom - viewport.height) / 2.0,
                Align::Bottom => bottom - viewport.height,
                Align::Visible
                    if top < visible_top && bottom >= current.offset.y + viewport.height =>
                {
                    current.offset.y
                }
                Align::Visible if top < visible_top => top - (visible_top - current.offset.y),
                Align::Visible if bottom > current.offset.y + viewport.height => {
                    bottom - viewport.height
                }
                Align::Visible => current.offset.y,
            };
            let max = (rows.top(rows.count()) - viewport.height).max(0.0);
            Some((
                index,
                y.clamp(0.0, max),
                rows.measurements().get(&index).copied(),
            ))
        });
        let Some((index, y, height)) = target else {
            handle.request.set(None);
            return;
        };
        let measured = mounted.zip(layout).is_none_or(|(mounted, layout)| {
            let width = layout.get().0;
            let keys = keys.map(|keys| keys.get());
            let Some(expected) = mount_key(keys.as_deref(), index) else {
                return false;
            };
            mounted.with(|mounted| {
                mounted.get(&expected).is_some_and(|size| {
                    let size = size.get();
                    width > 0.0 && size.width == width && height == Some(size.height)
                })
            })
        });
        if measured {
            handle.request.set(None);
        }
        if current.offset.y != y {
            state.update(|state| state.scroll_to(Point::new(state.offset.x, y)));
        }
    });
}
