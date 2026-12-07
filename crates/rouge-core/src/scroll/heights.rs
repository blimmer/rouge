use crate::animation::SpanFence;
use rouge_render::Size;
use std::mem::replace;
use std::ops::Range;

const PAGE: usize = 64;
const EDGE_SLACK: f32 = 0.5;

#[derive(Clone, Copy, Default)]
pub(super) struct Insets {
    pub(super) top: f32,
    pub(super) bottom: f32,
}

pub(super) struct Heights {
    count: usize,
    base: f32,
    pages: Vec<Option<Box<Page>>>,
    sums: Vec<f64>,
    insets: Insets,
}

struct Page([f32; PAGE]);

impl Page {
    fn excess(&self, rows: usize, base: f32) -> f64 {
        let rows = self.0[..rows].iter();
        rows.map(|height| f64::from(*height) - f64::from(base))
            .sum()
    }
}

impl Heights {
    pub(super) fn new(count: usize, base: f32, insets: Insets) -> Self {
        Self {
            count,
            base,
            pages: Vec::new(),
            sums: Vec::new(),
            insets,
        }
    }

    pub(super) fn count(&self) -> usize {
        self.count
    }

    pub(super) fn height(&self, index: usize) -> f32 {
        let page = self.pages.get(index / PAGE).and_then(Option::as_deref);
        page.map_or(self.base, |page| page.0[index % PAGE])
    }

    pub(super) fn set(&mut self, index: usize, height: f32) -> bool {
        if index >= self.count || self.height(index) == height {
            return false;
        }
        if self.pages.is_empty() {
            self.pages.resize_with(self.count.div_ceil(PAGE), || None);
            self.sums = vec![0.0; self.pages.len() + 1];
        }
        let base = self.base;
        let page = self.pages[index / PAGE].get_or_insert_with(|| Box::new(Page([base; PAGE])));
        let delta = f64::from(height) - f64::from(replace(&mut page.0[index % PAGE], height));
        let mut node = index / PAGE + 1;
        while node < self.sums.len() {
            self.sums[node] += delta;
            node += node.isolate_lowest_one();
        }
        true
    }

    pub(super) fn top(&self, index: usize) -> f32 {
        let index = index.min(self.count);
        let mut top = f64::from(self.base) * index as f64;
        if !self.sums.is_empty() {
            let mut node = index / PAGE;
            while node > 0 {
                top += self.sums[node];
                node -= node.isolate_lowest_one();
            }
            if let Some(page) = self.page_of(index) {
                top += page.excess(index % PAGE, self.base);
            }
        }
        self.insets.top + top as f32
    }

    pub(super) fn end(&self) -> f32 {
        self.top(self.count) + self.insets.bottom
    }

    pub(super) fn starting_before(&self, y: f32, inclusive: bool) -> usize {
        let y = y - self.insets.top;
        if y < 0.0 || (!inclusive && y == 0.0) {
            return 0;
        }
        let base = f64::from(self.base);
        let before = |row: usize, excess: f64| {
            let top = (base * row as f64 + excess) as f32;
            top < y || (inclusive && top == y)
        };
        let (mut row, mut excess) = if !self.sums.is_empty() {
            let (mut page, mut excess) = (0, 0.0);
            let mut step = self.pages.len().next_power_of_two();
            while step > 0 {
                let next = page + step;
                if next <= self.pages.len()
                    && before((next * PAGE).min(self.count), excess + self.sums[next])
                {
                    page = next;
                    excess += self.sums[next];
                }
                step /= 2;
            }
            ((page * PAGE).min(self.count), excess)
        } else if self.base > 0.0 {
            (
                ((f64::from(y) / base) as usize)
                    .saturating_sub(1)
                    .min(self.count),
                0.0,
            )
        } else {
            return self.count;
        };
        while row < self.count && before(row, excess) {
            excess += f64::from(self.height(row)) - base;
            row += 1;
        }
        row
    }

    pub(super) fn item_at(&self, y: f32) -> usize {
        self.starting_before(y, true).saturating_sub(1)
    }

    pub(super) fn next_visible(&self, index: usize) -> usize {
        if index >= self.count || self.height(index) > 0.0 {
            return index.min(self.count);
        }
        let next = self.item_at(self.top(index));
        if self.height(next) > 0.0 {
            next
        } else {
            self.count
        }
    }

    pub(super) fn top_row(&self, y: f32) -> (usize, SpanFence) {
        let last = self.count.saturating_sub(1);
        let index = self.starting_before(y, false).min(last);
        let lo = match index {
            0 => f32::NEG_INFINITY,
            _ => self.top(index - 1).next_up(),
        };
        let hi = if index >= last {
            f32::INFINITY
        } else {
            self.top(index)
        };
        (index, SpanFence::between(lo, hi))
    }

    pub(super) fn visible(&self, y: f32, viewport: Size) -> (Range<usize>, SpanFence) {
        if viewport.height <= 0.0 || viewport.width <= 0.0 {
            return (0..0, SpanFence::OPEN);
        }
        let first = self.item_at(y);
        let last = self.starting_before(y + viewport.height, false);
        let leading = SpanFence::between(
            if first == 0 {
                f32::NEG_INFINITY
            } else {
                self.top(first)
            },
            if first + 1 >= self.count {
                f32::INFINITY
            } else {
                self.top(first + 1).next_down()
            },
        );
        let trailing = SpanFence::between(
            if last == 0 {
                f32::NEG_INFINITY
            } else {
                self.top(last - 1) - viewport.height + EDGE_SLACK
            },
            if last >= self.count {
                f32::INFINITY
            } else {
                self.top(last) - viewport.height - EDGE_SLACK
            },
        );
        (first.min(last)..last, leading.intersect(trailing))
    }

    pub(super) fn window(
        &self,
        y: f32,
        viewport: Size,
        overscan: usize,
        kept: (usize, usize),
    ) -> ((usize, usize), SpanFence) {
        let (visible, _) = self.visible(y, viewport);
        let count = self.count;
        if visible.is_empty() {
            let fence = if count == 0 || viewport.height <= 0.0 || viewport.width <= 0.0 {
                SpanFence::OPEN
            } else {
                SpanFence::below(-viewport.height)
            };
            return ((0, 0), fence);
        }
        let start = (visible.start / overscan * overscan).saturating_sub(overscan);
        let end = visible
            .end
            .div_ceil(overscan)
            .saturating_add(1)
            .saturating_mul(overscan)
            .min(count);
        let (start, end) = if kept.0 <= start && end <= kept.1 && kept.1 <= count {
            kept
        } else {
            (start, end)
        };
        let lo = if start == 0 {
            f32::NEG_INFINITY
        } else {
            self.top(start + overscan)
        };
        let hi = if end >= count {
            f32::INFINITY
        } else {
            self.top((end / overscan * overscan).saturating_sub(overscan)) - viewport.height
        };
        ((start, end), SpanFence::between(lo, hi))
    }

    fn page_of(&self, index: usize) -> Option<&Page> {
        self.pages.get(index / PAGE)?.as_deref()
    }
}
