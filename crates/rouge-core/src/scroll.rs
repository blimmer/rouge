use crate::anchor::{Anchor, anchor};
use crate::animation::{RectFence, SpanFence};
use crate::compositor::{LayerId, ScrollExtent, ScrollState};
use crate::control::each;
use crate::handle::{Demand, Handle, Optimistic, Watch, Watches, wake};
use crate::motion::UiContext;
use crate::prop::{IntoProp, Prop};
use crate::style::{DelegateStyle, Styled};
use crate::tree::RowSource;
use crate::view::{AnyView, BuildCx, Div, Patch, View, div};
use rouge_macros::component;
use rouge_reactive::{
    Memo, Signal, Stored, effect, expect_context, memo, on_cleanup, provide_context, signal,
    stored, untrack, use_context,
};
use rouge_render::{Point, Rect, Size};
use rustc_hash::FxHasher;
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::iter::successors;
use std::ops::Range;
use std::rc::Rc;

mod heights;
mod rows;
mod source;
use heights::{Heights, Insets};
use rows::{Rows, Source, follow_rows};
pub use source::{
    Keyed, KeyedBy, Revised, RowHeight, VirtualFn, VirtualItems, VirtualSource, virtual_items,
};

const OVERSCAN: usize = 8;
const FOLLOW_SLOP: f32 = 2.0;

#[derive(Default)]
struct ScrollShared {
    layer: Cell<Option<LayerId>>,
    offset: Demand<Point>,
    extent: Demand<ScrollExtent>,
    pending: Optimistic<Point>,
    watches: Watches,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollHandle {
    shared: Handle<ScrollShared>,
}

#[track_caller]
pub fn scroll_handle() -> ScrollHandle {
    ScrollHandle {
        shared: Handle::new(use_context::<UiContext>(), ScrollShared::default()),
    }
}

impl ScrollHandle {
    #[track_caller]
    pub fn extent(&self) -> ScrollExtent {
        let state = || self.state().map_or_default(|state| state.extent);
        self.shared.demand(|shared| &shared.extent, |_| state())
    }

    #[track_caller]
    pub fn offset(&self) -> Point {
        self.shared.demand(|shared| &shared.offset, |_| self.live())
    }

    #[track_caller]
    pub fn fenced_memo<T: PartialEq + 'static>(
        &self,
        compute: impl Fn(Point) -> (T, RectFence) + 'static,
    ) -> Memo<T> {
        let (watch, scroll) = (self.watch(), *self);
        memo(move || scroll.read(watch, &compute))
    }

    #[track_caller]
    pub fn y_below<T>(&self, threshold: impl IntoProp<f32, T>) -> Memo<bool> {
        self.y_past(threshold.into_prop(), false)
    }

    #[track_caller]
    pub fn y_above<T>(&self, threshold: impl IntoProp<f32, T>) -> Memo<bool> {
        self.y_past(threshold.into_prop(), true)
    }

    #[track_caller]
    fn y_past(&self, threshold: Prop<f32>, above: bool) -> Memo<bool> {
        self.fenced_memo(move |offset| {
            let threshold = threshold.get();
            let past = if above {
                offset.y > threshold
            } else {
                offset.y < threshold
            };
            let span = match (past == above, past) {
                (true, true) => SpanFence::above(threshold.next_up()),
                (true, false) => SpanFence::above(threshold),
                (false, true) => SpanFence::below(threshold.next_down()),
                (false, false) => SpanFence::below(threshold),
            };
            (past, RectFence::vertical(span))
        })
    }

    #[track_caller]
    fn watch(&self) -> Stored<Watch> {
        let watch = Watch::new();
        self.shared.with(|shared| shared.watches.push(watch));
        watch
    }

    fn read<T>(&self, watch: Stored<Watch>, compute: impl FnOnce(Point) -> (T, RectFence)) -> T {
        let offset = self.live();
        Watch::read(watch, offset, Size::ZERO, || compute(offset))
    }

    fn state(&self) -> Option<ScrollState> {
        (self.shared).sample(|shared, layers, now| layers.scroll(shared.layer.get()?, now))?
    }

    fn live(&self) -> Point {
        let pending = self.shared.with(|shared| shared.pending.pending());
        pending
            .flatten()
            .or_else(|| Some(self.state()?.offset))
            .unwrap_or_default()
    }

    pub(crate) fn fence(&self) -> Option<RectFence> {
        let fence = self.shared.with(|shared| shared.watches.fence());
        fence.flatten().map(|(fence, _)| fence)
    }

    pub fn scroll_to(&self, offset: Point) {
        self.command(offset, false);
    }

    pub fn anchor_to(&self, offset: Point) {
        self.command(offset, true);
    }

    fn command(&self, offset: Point, anchored: bool) {
        let seq = self.shared.with(|shared| shared.pending.propose(offset));
        if let Some(seq) = seq {
            (self.shared).push(Patch::Scroll(self.id(), seq, offset, anchored));
        }
    }

    pub(crate) fn ack(&self, seq: u64) {
        self.shared.with(|shared| shared.pending.ack(seq));
    }

    pub(crate) fn attach(&self, context: &UiContext) {
        self.shared.attach(context);
    }

    pub(crate) fn id(&self) -> u64 {
        self.shared.id()
    }

    pub(crate) fn follows(&self) -> bool {
        let observed = (self.shared).with(|shared| shared.offset.observed().is_some());
        observed.unwrap_or(false)
    }

    pub(crate) fn bind(&self, layer: LayerId) -> Option<Point> {
        self.shared.with(|shared| {
            shared.layer.set(Some(layer));
            shared.pending.take()
        })?
    }

    pub(crate) fn unbind(&self, layer: LayerId, offset: Option<Point>) {
        self.shared.with(|shared| {
            if shared.layer.get() == Some(layer) {
                shared.layer.set(None);
                if let Some(offset) = offset {
                    shared.pending.hold(offset);
                }
            }
        });
    }

    pub(crate) fn publish(&self, state: ScrollState) {
        let crossed = self.shared.with(|shared| {
            shared.offset.publish(|| state.offset);
            shared.extent.publish(|| state.extent);
            shared.watches.cross(|| (state.offset, Size::ZERO))
        });
        wake(crossed);
    }
}

#[component]
pub fn scroll() -> Div {
    div().scrollable()
}

pub trait Scrollable: View {
    fn scroll_handle(self, handle: ScrollHandle) -> Self;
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
    scroll: ScrollHandle,
    list: Signal<Option<Attached>>,
    request: Signal<Option<RowRequest>>,
    top: Stored<Cell<Option<Memo<usize>>>>,
}

#[derive(Clone)]
struct Attached {
    rows: Rows,
    frame: Anchor,
    range: Memo<(usize, usize)>,
}

#[derive(Clone, Copy)]
struct RowRequest {
    index: usize,
    align: Align,
    top_inset: f32,
}

#[track_caller]
pub fn virtual_list_handle() -> VirtualListHandle {
    VirtualListHandle {
        scroll: scroll_handle(),
        list: signal(None),
        request: signal(None),
        top: stored(Cell::new(None)),
    }
}

impl VirtualListHandle {
    pub fn scroll_to_row(self, index: usize, align: Align) {
        self.request.set(Some(RowRequest {
            index,
            align,
            top_inset: 0.0,
        }));
    }

    pub fn reveal_row(self, index: usize, top_inset: f32) {
        self.request.set(Some(RowRequest {
            index,
            align: Align::Visible,
            top_inset,
        }));
    }

    pub fn scroll_to(self, offset: Point) {
        self.request.set(None);
        self.scroll.scroll_to(offset);
    }

    pub fn scroll_handle(self) -> ScrollHandle {
        self.scroll
    }

    #[track_caller]
    pub fn top_row(self) -> Memo<usize> {
        let cached = self.top.try_with(Cell::get).flatten();
        let top = cached.or_else(|| {
            let top = self.top.try_run(|| {
                self.scroll.fenced_memo(move |offset| {
                    let row = self.rows(|heights| heights.top_row(offset.y));
                    let (index, fence) = row.unwrap_or((0, SpanFence::OPEN));
                    (index, RectFence::vertical(fence))
                })
            })?;
            self.top.try_with(|cached| cached.set(Some(top)));
            Some(top)
        });
        top.unwrap_or_else(|| memo(|| 0))
    }

    pub fn row_top(self, index: usize) -> f32 {
        self.rows(|rows| rows.top(index)).unwrap_or_default()
    }

    pub fn row_bounds(self, index: usize) -> Option<Rect> {
        let Attached { frame, range, .. } = self.attached()?;
        let (start, end) = range.get();
        if !(start..end).contains(&index) {
            return None;
        }
        let (frame, offset) = (frame.bounds(), self.scroll.offset());
        self.rows(|heights| {
            let height = heights.height(index);
            (index < heights.count() && height > 0.0).then(|| {
                Rect::new(
                    frame.origin.x - offset.x,
                    frame.origin.y + heights.top(index) - offset.y,
                    frame.size.width,
                    height,
                )
            })
        })?
    }

    fn attached(self) -> Option<Attached> {
        let attached = self.list.get()?;
        (attached.rows.version.is_alive() && attached.range.is_alive()).then_some(attached)
    }

    fn rows<T>(self, read: impl FnOnce(&Heights) -> T) -> Option<T> {
        Some(self.attached()?.rows.with(read))
    }
}

#[derive(Clone, Copy)]
struct RowIndex(Memo<usize>);

pub fn virtual_row_index() -> Memo<usize> {
    expect_context::<RowIndex>().0
}

pub struct VirtualList<T, U> {
    container: Div,
    rows: U,
    row_height: Prop<RowHeight>,
    row: Rc<dyn Fn(usize) -> T>,
    measure: bool,
    overscan: usize,
    scroll: Option<ScrollHandle>,
    visible: Option<Signal<Range<usize>>>,
    handle: Option<VirtualListHandle>,
    follow: Option<Signal<bool>>,
    row_text: Option<Rc<dyn Fn(usize) -> String>>,
    underlay: Option<AnyView>,
    pinned: Option<Box<dyn Fn() -> Vec<usize>>>,
    insets: Insets,
}

#[component]
pub fn virtual_list<T: View, U: VirtualSource, V>(
    rows: U,
    row_height: impl IntoProp<RowHeight, V>,
    children: impl Fn(usize) -> T + 'static,
) -> VirtualList<T, U> {
    VirtualList {
        container: scroll(),
        rows,
        row_height: row_height.into_prop(),
        row: Rc::new(children),
        measure: false,
        overscan: OVERSCAN,
        scroll: None,
        visible: None,
        handle: None,
        follow: None,
        row_text: None,
        underlay: None,
        pinned: None,
        insets: Insets::default(),
    }
}

impl<T, U> VirtualList<T, U> {
    pub fn measure_rows(mut self) -> Self {
        self.measure = true;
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

    pub fn content_insets(mut self, top: f32, bottom: f32) -> Self {
        self.insets = Insets { top, bottom };
        self
    }
}

impl<T: View, U: VirtualSource> Scrollable for VirtualList<T, U> {
    fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.scroll = Some(handle);
        self
    }
}

impl<T, U> DelegateStyle for VirtualList<T, U> {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.container
    }
}

impl<T: View, U: VirtualSource> View for VirtualList<T, U> {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (row, overscan, follow) = (self.row, self.overscan, self.follow);
        let source = Rc::new(self.rows);
        let count = {
            let source = source.clone();
            memo(move || source.len())
        };
        let handle = self
            .handle
            .or_else(|| follow.map(|_| virtual_list_handle()));
        let scroll = handle
            .map(|handle| handle.scroll)
            .or(self.scroll)
            .unwrap_or_else(scroll_handle);
        let rows = Rows::new(self.insets);
        let range = {
            let (rows, kept) = (rows.clone(), Cell::new((0, 0)));
            scroll.fenced_memo(move |offset| {
                let viewport = scroll.extent().viewport;
                let (range, fence) =
                    rows.with(|heights| heights.window(offset.y, viewport, overscan, kept.get()));
                kept.set(range);
                (range, RectFence::vertical(fence))
            })
        };
        let pinned = self.pinned.map(memo);
        let items = {
            let (rows, source) = (rows.clone(), source.clone());
            memo(move || {
                let (start, end) = range.get();
                let pins = pinned.map_or_default(|pinned| pinned.get());
                rows.with(|heights| {
                    let len = heights.count().min(count.get_untracked());
                    let shown =
                        |index: &usize| *index < len && heights.next_visible(*index) == *index;
                    let window = successors(Some(heights.next_visible(start)), |index| {
                        Some(heights.next_visible(index + 1))
                    });
                    let mut mounted: Vec<usize> = window.take_while(|index| *index < end).collect();
                    mounted.extend(pins.into_iter().filter(shown));
                    mounted.sort_unstable();
                    mounted.dedup();
                    let keyed = mounted.into_iter().filter(|index| *index < len);
                    let keyed = keyed.filter_map(|index| Some((index, source.entry(index)?)));
                    untrack(|| keyed.collect())
                })
            })
        };
        let measuring = self.measure;
        let shared = Source::new(source, count, items, rows.clone(), scroll, measuring);
        let shared = Rc::new(shared);
        follow_rows(shared.clone(), self.row_height);
        let frame = handle.map(|handle| attach(handle, &rows, range, measuring, shared.clone()));
        if let (Some(following), Some(handle)) = (follow, handle) {
            follow_end(handle, count, following);
        }
        if let Some(tracked) = self.visible {
            let (rows, watch) = (rows.clone(), scroll.watch());
            effect(move || {
                scroll.read(watch, |offset| {
                    let viewport = scroll.extent().viewport;
                    let (range, fence) = rows.with(|heights| heights.visible(offset.y, viewport));
                    tracked.set_if_changed(range);
                    ((), RectFence::vertical(fence))
                });
            });
        }
        let top = {
            let rows = rows.clone();
            move || rows.with(|heights| heights.top(range.get().0))
        };
        let row_heights = rows.clone();
        let mut window = div()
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
                    let mut container = div().flex_none().virtual_row(index);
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
                    if measuring {
                        container = container.min_h(1.0);
                    } else {
                        let rows = row_heights.clone();
                        let height = memo(move || {
                            let index = index.get();
                            rows.with(|heights| {
                                (index < heights.count()).then(|| heights.height(index))
                            })
                        });
                        container = container.h(move || height.get().unwrap_or_default());
                    }
                    container.child(row(index.get_untracked()))
                },
            ));
        if measuring {
            let source = shared.clone();
            window = window.row_sink(move |width, rows| source.laid_out(width, rows));
        }
        let content = div()
            .relative()
            .h(move || rows.with(Heights::end))
            .child(self.underlay)
            .child(window);
        let identity = shared.clone();
        let mut container = self.container.row_source(RowSource {
            count: Rc::new(move || {
                if count.is_alive() {
                    count.get_untracked()
                } else {
                    0
                }
            }),
            identity: Rc::new(move |row| {
                let key = (identity.count.is_alive())
                    .then(|| untrack(|| identity.key(row)))
                    .flatten();
                key.map_or(0, |key| {
                    let mut hasher = FxHasher::default();
                    key.hash(&mut hasher);
                    hasher.finish()
                })
            }),
            text: self.row_text,
        });
        if let Some(frame) = frame {
            container = container.anchor(frame);
        }
        container = container.scroll_handle(scroll);
        if let Some(extra) = self.scroll.filter(|extra| *extra != scroll) {
            container = container.scroll_handle(extra);
        }
        container.child(content).build(cx);
    }
}

fn follow_end(handle: VirtualListHandle, count: Memo<usize>, following: Signal<bool>) {
    let scroll = handle.scroll;
    let watch = scroll.watch();
    let last = Cell::new(untrack(|| {
        (count.get(), false, scroll.offset(), scroll.extent())
    }));
    effect(move || {
        let (rows, follow) = (count.get(), following.get());
        scroll.read(watch, |offset| {
            let extent = scroll.extent();
            let (before, followed, previous, was) = last.get();
            let bottom = extent.max_offset().y - FOLLOW_SLOP;
            let grew = rows != before
                || extent.content.height != was.content.height
                || extent.viewport.height != was.viewport.height;
            let follow = if follow && (grew || !followed) {
                untrack(|| handle.scroll_to_row(usize::MAX, Align::Bottom));
                true
            } else if grew || follow != followed {
                follow
            } else if offset.y >= bottom {
                true
            } else {
                follow && offset.y >= previous.y - FOLLOW_SLOP
            };
            untrack(|| following.set_if_changed(follow));
            last.set((rows, follow, offset, extent));
            let fence = if follow {
                SpanFence::between(offset.y - FOLLOW_SLOP, offset.y + FOLLOW_SLOP)
            } else {
                SpanFence::below(bottom)
            };
            ((), RectFence::vertical(fence))
        });
    });
}

fn attach<T: VirtualSource>(
    handle: VirtualListHandle,
    rows: &Rows,
    range: Memo<(usize, usize)>,
    measuring: bool,
    source: Rc<Source<T>>,
) -> Anchor {
    let (frame, scroll, version) = (anchor(), handle.scroll, rows.version);
    handle.list.set(Some(Attached {
        rows: rows.clone(),
        frame,
        range,
    }));
    on_cleanup(move || {
        let current = |list: &Option<Attached>| {
            list.as_ref()
                .is_some_and(|list| list.rows.version == version)
        };
        if handle.list.is_alive() && handle.list.with_untracked(current) {
            handle.list.set(None);
        }
    });
    let rows = rows.clone();
    effect(move || {
        let Some(RowRequest {
            index,
            align,
            top_inset,
        }) = handle.request.get()
        else {
            return;
        };
        let viewport = scroll.extent().viewport;
        if viewport.height <= 0.0 || viewport.width <= 0.0 {
            return;
        }
        let current = untrack(|| scroll.offset());
        let target = rows.with(|rows| {
            if rows.count() == 0 {
                return None;
            }
            let last = rows.count() - 1;
            let index = index.min(last);
            let top = if index == 0 { 0.0 } else { rows.top(index) };
            let bottom = if index == last {
                rows.end()
            } else {
                rows.top(index + 1)
            };
            let visible_top = current.y + top_inset.clamp(0.0, (viewport.height - 1.0).max(0.0));
            let y = match align {
                Align::Top => top,
                Align::Center => (top + bottom - viewport.height) / 2.0,
                Align::Bottom => bottom - viewport.height,
                Align::Visible if top < visible_top && bottom >= current.y + viewport.height => {
                    current.y
                }
                Align::Visible if top < visible_top => top - (visible_top - current.y),
                Align::Visible if bottom > current.y + viewport.height => bottom - viewport.height,
                Align::Visible => current.y,
            };
            let max = (rows.end() - viewport.height).max(0.0);
            let to_end = matches!(align, Align::Bottom) && index + 1 == rows.count();
            let y = y.clamp(0.0, max);
            Some((index, if to_end { y.max(current.y) } else { y }))
        });
        let Some((index, y)) = target else {
            handle.request.set(None);
            return;
        };
        let settled = !measuring || source.is_laid_out(index);
        if settled {
            handle.request.set(None);
        }
        if current.y != y {
            scroll.scroll_to(Point::new(current.x, y));
        }
    });
    frame
}
