use super::content::TextData;
use super::edit::{CARET_WIDTH, Shown};
use super::layers::{LayerRef, LayerState, Slot};
use super::{Element, ElementId, Kind, Tree, theme_at};
use crate::canvas::{PaintOp, ShapedRun};
use crate::compositor::{Content, Layers, Nested};
use crate::image::{Fit, ImageSpec};
use crate::path::Path;
use crate::style::Dirty;
use crate::text::{
    GlyphImage, GlyphKey, TextLayout, TextRect, TextSelection, TextStyle, TextSystem, TextWrap,
    boundary,
};
use crate::theme::Palette;
use rouge_render::{
    Atlas, AtlasError, Color, Corners, DrawList, Edges, ImageData, ImageQuad, Pixels, Point, Quad,
    Rect, Shadow, Size, Sprite,
};
use rustc_hash::FxHashMap;
use slotmap::SlotMap;
use std::mem::{replace, take};
use std::ops::Range;
use tracing::trace_span;
use zeno::{Cap, Fill, Join, Mask, Stroke, Transform};

const SPRITE_CACHE_LIMIT: usize = 1 << 16;
const IMAGE_CACHE_BYTES: u64 = 32 << 20;
const PATH_BUCKETS: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PathKey {
    path: u64,
    stroke: Option<(u32, bool)>,
    scale: u32,
    offset: (u8, u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SpriteKey {
    Glyph(GlyphKey),
    Path(PathKey),
}

#[derive(Clone)]
struct CachedSprite {
    pixels: Pixels,
    offset: (i32, i32),
}

pub(crate) struct PaintCache {
    pub atlas: Atlas,
    pub scale: f32,
    sprites: FxHashMap<SpriteKey, Option<CachedSprite>>,
    image_bytes: u64,
    overflowed: bool,
    repacking: bool,
}

impl PaintCache {
    pub(crate) fn new(scale: f32) -> Self {
        PaintCache {
            atlas: Atlas::new(),
            scale,
            sprites: FxHashMap::default(),
            image_bytes: 0,
            overflowed: false,
            repacking: false,
        }
    }

    fn repack(&mut self) {
        self.atlas.reset();
        self.sprites.clear();
        self.image_bytes = 0;
        self.overflowed = false;
        self.repacking = true;
    }

    fn sprite(
        &mut self,
        key: SpriteKey,
        render: impl FnOnce() -> Option<(ImageData, (i32, i32))>,
    ) -> Option<CachedSprite> {
        if let Some(cached) = self.sprites.get(&key) {
            return cached.clone();
        }
        self.overflowed |= !self.repacking && self.sprites.len() >= SPRITE_CACHE_LIMIT;
        if self.overflowed {
            return None;
        }
        let sprite = match render() {
            Some((image, offset)) => {
                let pixels = match self.atlas.insert(&image) {
                    Ok(rect) => Pixels::Atlas(rect),
                    Err(AtlasError::Full(_)) if !self.repacking => {
                        self.overflowed = true;
                        return None;
                    }
                    Err(_) => self.keep(image),
                };
                Some(CachedSprite { pixels, offset })
            }
            None => None,
        };
        self.sprites.insert(key, sprite.clone());
        sprite
    }

    fn keep(&mut self, image: ImageData) -> Pixels {
        if self.image_bytes >= IMAGE_CACHE_BYTES {
            let image = |sprite: &Option<CachedSprite>| {
                matches!(sprite.as_ref().map(|s| &s.pixels), Some(Pixels::Image(_)))
            };
            self.sprites.retain(|_, sprite| !image(sprite));
            self.image_bytes = 0;
        }
        self.image_bytes += image.byte_len();
        Pixels::Image(image)
    }
}

fn push_sprite(
    out: &mut DrawList,
    sprite: CachedSprite,
    at: (i32, i32),
    scale: f32,
    color: Color,
    clip: Rect,
) {
    out.push_sprite(Sprite {
        origin: Point::new(
            (at.0 + sprite.offset.0) as f32 / scale,
            (at.1 + sprite.offset.1) as f32 / scale,
        ),
        clip,
        color,
        pixels: sprite.pixels,
    });
}

pub(super) const RUN: usize = 32;
pub(super) const CACHED: usize = 2 * RUN;

#[derive(Default)]
struct Painted {
    lists: Vec<DrawList>,
    layers: Vec<(LayerRef, Option<Rect>, usize)>,
}

struct Piece {
    at: Point,
    clip: Rect,
    stamp: u64,
    painted: Painted,
}

#[derive(Default)]
struct Run {
    clip: Rect,
    rows: Vec<(ElementId, u64, Point)>,
    painted: Painted,
}

#[derive(Default)]
pub(super) struct Pieces {
    stamp: u64,
    cached: FxHashMap<ElementId, Piece>,
    runs: FxHashMap<ElementId, Vec<Run>>,
}

impl Pieces {
    pub(super) fn forget(&mut self, id: ElementId) {
        self.cached.remove(&id);
    }

    pub(super) fn release(&mut self, parent: ElementId, children: &[ElementId]) {
        if self.runs.remove(&parent).is_some() {
            for child in children {
                self.cached.remove(child);
            }
        }
    }

    pub(super) fn clear(&mut self) {
        self.cached.clear();
        self.runs.clear();
    }
}

struct PaintCx<'a> {
    cache: &'a mut PaintCache,
    pieces: &'a mut Pieces,
    text_system: &'a mut TextSystem,
    layer_paints: u64,
    elements_painted: u64,
    focused: Option<ElementId>,
    palette: Palette,
    fallback: Palette,
}

struct LayerTarget {
    root: LayerRef,
    origin: Point,
    painted: Painted,
    open: bool,
}

impl LayerTarget {
    fn new(root: LayerRef, origin: Point) -> Self {
        LayerTarget {
            root,
            origin,
            painted: Painted::default(),
            open: false,
        }
    }

    fn out(&mut self) -> &mut DrawList {
        let lists = &mut self.painted.lists;
        if !self.open {
            lists.push(DrawList::new());
            self.open = true;
        }
        let last = lists.len() - 1;
        &mut lists[last]
    }

    fn nest(&mut self, layer: LayerRef, clip: Option<Rect>) {
        let lists = &mut self.painted.lists;
        if lists.is_empty() {
            lists.push(DrawList::new());
        }
        self.painted.layers.push((layer, clip, lists.len() - 1));
        self.open = false;
    }

    fn copy(&mut self, from: &Painted, delta: Point) {
        let mut layers = from.layers.iter().peekable();
        for (segment, list) in from.lists.iter().enumerate() {
            if !list.is_empty() {
                self.out().append(list, delta);
            }
            while let Some((layer, clip, _)) = layers.next_if(|(_, _, after)| *after <= segment) {
                self.nest(*layer, clip.map(|clip| clip.translate(delta)));
            }
        }
    }

    fn share(&mut self, from: &Painted) {
        let base = self.painted.lists.len();
        self.painted.lists.extend(from.lists.iter().cloned());
        let layers = from.layers.iter();
        self.painted
            .layers
            .extend(layers.map(|(layer, clip, after)| (*layer, *clip, base + after)));
        self.open = false;
    }
}

impl Tree {
    pub(crate) fn paint(&mut self, cache: &mut PaintCache, text_system: &mut TextSystem) -> bool {
        self.sync_themes();
        self.resolve_styles();
        let dirty = replace(&mut self.dirty, Dirty::None);
        if dirty.needs_layout() {
            self.dirty = Dirty::Layout;
        }
        if dirty.needs_paint() {
            let _paint = trace_span!("paint").entered();
            self.paint_layers(cache, text_system);
            if cache.overflowed {
                cache.repack();
                self.dirty_layers();
                self.paint_layers(cache, text_system);
                cache.repacking = false;
                self.stats.atlas_repacks += 1;
            }
            self.stats.paints += 1;
        }
        dirty != Dirty::None
    }

    fn paint_layers(&mut self, cache: &mut PaintCache, text_system: &mut TextSystem) {
        let focused = self.focused;
        let palette = self.palette_at(self.root);
        let mut cx = PaintCx {
            cache,
            pieces: &mut self.pieces,
            text_system,
            layer_paints: 0,
            elements_painted: 0,
            focused,
            palette,
            fallback: palette,
        };
        paint_layers(
            &mut self.elements,
            (self.root, Slot::Own),
            &mut cx,
            &mut self.layers,
        );
        self.stats.layer_paints += cx.layer_paints;
        self.stats.elements_painted += cx.elements_painted;
    }
}

fn layer_ref(elements: &SlotMap<ElementId, Element>, (id, slot): LayerRef) -> Option<&LayerState> {
    elements.get(id)?.layer(slot)
}

pub(super) fn layer_mut(
    elements: &mut SlotMap<ElementId, Element>,
    (id, slot): LayerRef,
) -> Option<&mut LayerState> {
    elements.get_mut(id)?.layers[slot as usize].as_deref_mut()
}

fn paint_layers(
    elements: &mut SlotMap<ElementId, Element>,
    layer: LayerRef,
    cx: &mut PaintCx<'_>,
    layers: &mut Layers,
) {
    let Some(state) = layer_mut(elements, layer) else {
        return;
    };
    let layer_id = state.id;
    if take(&mut state.dirty) {
        let (id, slot) = layer;
        cx.palette = theme_at(elements, id).map_or(cx.fallback, |theme| theme.get_untracked());
        let mut target = LayerTarget::new(layer, elements[id].bounds.origin);
        match slot {
            Slot::Own => paint(elements, id, Rect::EVERYTHING, &mut target, cx),
            Slot::Content => paint_children(elements, id, Rect::EVERYTHING, &mut target, cx),
        }
        let Painted {
            mut lists,
            layers: inner,
        } = target.painted;
        if lists.is_empty() {
            lists.push(DrawList::new());
        }
        let nested = inner.iter().filter_map(|(nested, clip, segment)| {
            Some(Nested {
                layer: layer_ref(elements, *nested)?.id,
                clip: *clip,
                segment: *segment,
            })
        });
        let content = Content {
            nested: nested.collect(),
            lists,
        };
        layers.set_content(layer_id, content);
        cx.layer_paints += 1;
        if let Some(state) = layer_mut(elements, layer) {
            state.nested = inner.into_iter().map(|(nested, _, _)| nested).collect();
        }
    }
    let nested = |elements: &SlotMap<ElementId, Element>, i: usize| {
        layer_ref(elements, layer).and_then(|state| state.nested.get(i).copied())
    };
    let mut index = 0;
    while let Some(layer) = nested(elements, index) {
        paint_layers(elements, layer, cx, layers);
        index += 1;
    }
}

fn paint_runs(
    elements: &SlotMap<ElementId, Element>,
    id: ElementId,
    clip: Rect,
    target: &mut LayerTarget,
    cx: &mut PaintCx<'_>,
) {
    let children = &elements[id].children;
    let mut runs = cx.pieces.runs.remove(&id).unwrap_or_default();
    runs.resize_with(children.len().div_ceil(RUN), Run::default);
    let origin = target.origin;
    let at = |row: &ElementId| elements[*row].bounds.origin - origin;
    for (rows, run) in children.chunks(RUN).zip(&mut runs) {
        let pieces = &cx.pieces.cached;
        let kept = |(row, (id, stamp, was)): (&ElementId, &(ElementId, u64, Point))| {
            row == id
                && at(row) == *was
                && pieces.get(row).is_some_and(|piece| piece.stamp == *stamp)
        };
        if run.clip != clip || run.rows.len() != rows.len() || !rows.iter().zip(&run.rows).all(kept)
        {
            let mut out = LayerTarget::new(target.root, origin);
            run.rows.clear();
            for row in rows {
                let stamp = paint_piece(elements, *row, clip, &mut out, cx);
                run.rows.push((*row, stamp, at(row)));
            }
            run.clip = clip;
            run.painted = out.painted;
        }
        target.share(&run.painted);
    }
    cx.pieces.runs.insert(id, runs);
}

fn paint_piece(
    elements: &SlotMap<ElementId, Element>,
    id: ElementId,
    clip: Rect,
    target: &mut LayerTarget,
    cx: &mut PaintCx<'_>,
) -> u64 {
    let at = elements[id].bounds.origin - target.origin;
    let scale = cx.cache.scale;
    let whole = |distance: f32| (distance * scale).fract() == 0.0;
    if let Some(piece) = cx.pieces.cached.get(&id) {
        let delta = at - piece.at;
        let clipped = if piece.clip == Rect::EVERYTHING {
            piece.clip
        } else {
            piece.clip.translate(delta)
        };
        if clipped == clip && whole(delta.x) && whole(delta.y) {
            target.copy(&piece.painted, delta);
            return piece.stamp;
        }
    }
    let mut out = LayerTarget::new(target.root, target.origin);
    paint(elements, id, clip, &mut out, cx);
    target.copy(&out.painted, Point::ZERO);
    cx.pieces.stamp += 1;
    let stamp = cx.pieces.stamp;
    let piece = Piece {
        at,
        clip,
        stamp,
        painted: out.painted,
    };
    cx.pieces.cached.insert(id, piece);
    stamp
}

fn paint(
    elements: &SlotMap<ElementId, Element>,
    id: ElementId,
    clip: Rect,
    target: &mut LayerTarget,
    cx: &mut PaintCx<'_>,
) {
    let element = &elements[id];
    if element.unseen() {
        return;
    }
    let backing = target.root == (id, Slot::Own);
    if element.layer(Slot::Own).is_some() && !backing {
        target.nest((id, Slot::Own), bounded(clip));
        return;
    }
    let outer = element
        .extras()
        .and_then(|extras| extras.theme)
        .map(|theme| replace(&mut cx.palette, theme.get_untracked()));
    paint_element(elements, id, clip, target, backing, cx);
    if let Some(outer) = outer {
        cx.palette = outer;
    }
}

fn paint_element(
    elements: &SlotMap<ElementId, Element>,
    id: ElementId,
    clip: Rect,
    target: &mut LayerTarget,
    backing: bool,
    cx: &mut PaintCx<'_>,
) {
    cx.elements_painted += 1;
    let element = &elements[id];
    let style = element.effective_style();
    let radii = if backing {
        Corners::ZERO
    } else {
        style.corner_radii
    };
    let bounds = Rect {
        origin: element.bounds.origin - target.origin,
        size: element.bounds.size,
    };
    for shadow in style.shadows.iter() {
        target.out().push_shadow(Shadow {
            bounds: bounds.translate(shadow.offset).inflate(shadow.spread),
            clip,
            corner_radii: radii.map(|r| {
                if backing {
                    shadow.spread
                } else {
                    (r + shadow.spread).max(0.0)
                }
            }),
            color: shadow.color,
            blur_radius: shadow.blur,
            backing,
        });
    }

    let has_border = !element.border.is_zero() && style.border_color.is_visible();
    let background = style.background.filter(|fill| backing || fill.is_visible());
    if background.is_some() || has_border {
        target.out().push_quad(Quad {
            bounds,
            clip,
            background: background.map_or(Color::TRANSPARENT, |fill| fill.resolve(&cx.palette)),
            border_color: style.border_color.resolve(&cx.palette),
            corner_radii: radii,
            border_widths: if has_border {
                element.border
            } else {
                Edges::ZERO
            },
            backing,
        });
    }

    match &element.kind {
        Kind::Image(image) => {
            if let ImageSpec {
                data: Some(data),
                fit,
            } = &**image
            {
                let (fitted, source) = fit_image(*fit, bounds, data);
                target.out().push_image(ImageQuad {
                    clip: clip.intersect(&bounds),
                    corner_radii: radii,
                    source,
                    ..ImageQuad::new(fitted, data.clone())
                });
            }
        }
        Kind::Canvas(canvas) => paint_canvas(&canvas.ops, bounds.origin, clip, target.out(), cx),
        Kind::Text(text) => {
            let scope = text.edit.as_deref().and_then(|leaf| {
                let owner = leaf.scope.unwrap_or(id);
                let scope = elements.get(owner)?.edit_scope()?;
                Some(ScopePaint {
                    focused: cx.focused == Some(owner),
                    caret: scope.collapsed() && !scope.caret_hidden,
                    selection_color: scope.selection_color.unwrap_or(SELECTION_COLOR),
                    caret_color: scope.caret_color,
                })
            });
            let origin = bounds.origin + text.inset;
            paint_text(text, origin, clip, scope, target.out(), cx);
        }
        Kind::Div | Kind::Surface(_) => {}
    }

    let border = element.border;
    let padding_box = Rect::new(
        bounds.origin.x + border.left,
        bounds.origin.y + border.top,
        (bounds.size.width - border.left - border.right).max(0.0),
        (bounds.size.height - border.top - border.bottom).max(0.0),
    );
    let child_clip = if element.clips_children() {
        clip.intersect(&padding_box)
    } else {
        clip
    };
    if element.layer(Slot::Content).is_some() {
        target.nest((id, Slot::Content), bounded(child_clip));
        return;
    }
    paint_children(elements, id, child_clip, target, cx);
}

fn paint_children(
    elements: &SlotMap<ElementId, Element>,
    id: ElementId,
    clip: Rect,
    target: &mut LayerTarget,
    cx: &mut PaintCx<'_>,
) {
    if clip.is_empty() {
        return;
    }
    let children = &elements[id].children;
    if children.len() >= CACHED {
        return paint_runs(elements, id, clip, target, cx);
    }
    for child in children {
        paint(elements, *child, clip, target, cx);
    }
}

fn bounded(clip: Rect) -> Option<Rect> {
    (clip != Rect::EVERYTHING).then_some(clip)
}

fn fit_image(fit: Fit, bounds: Rect, data: &ImageData) -> (Rect, Rect) {
    let natural = Size::new(data.width() as f32, data.height() as f32);
    let full = Rect::new(0.0, 0.0, 1.0, 1.0);
    let ratio = (
        bounds.size.width / natural.width,
        bounds.size.height / natural.height,
    );
    let centered = |size: Size| {
        let origin = Point::new(
            bounds.origin.x + (bounds.size.width - size.width) / 2.0,
            bounds.origin.y + (bounds.size.height - size.height) / 2.0,
        );
        Rect { origin, size }
    };
    match fit {
        Fit::Fill => (bounds, full),
        Fit::None => (centered(natural), full),
        Fit::Contain => {
            let scale = ratio.0.min(ratio.1);
            (
                centered(Size::new(natural.width * scale, natural.height * scale)),
                full,
            )
        }
        Fit::Cover => {
            let scale = ratio.0.max(ratio.1).max(f32::MIN_POSITIVE);
            let (x, y) = (ratio.0 / scale, ratio.1 / scale);
            (bounds, Rect::new((1.0 - x) / 2.0, (1.0 - y) / 2.0, x, y))
        }
    }
}

fn paint_path(
    path: &Path,
    stroke: Option<(f32, bool)>,
    origin: Point,
    color: Color,
    clip: Rect,
    out: &mut DrawList,
    cache: &mut PaintCache,
) {
    let scale = cache.scale;
    let device = (origin.x * scale, origin.y * scale);
    let base = (device.0.floor(), device.1.floor());
    let bucket = |value: f32, base: f32| {
        ((value - base) * PATH_BUCKETS)
            .floor()
            .min(PATH_BUCKETS - 1.0)
    };
    let offset = (bucket(device.0, base.0), bucket(device.1, base.1));
    let key = PathKey {
        path: path.id(),
        stroke: stroke.map(|(width, round)| (width.to_bits(), round)),
        scale: scale.to_bits(),
        offset: (offset.0 as u8, offset.1 as u8),
    };
    let sprite = cache.sprite(SpriteKey::Path(key), || {
        let shift = (offset.0 / PATH_BUCKETS, offset.1 / PATH_BUCKETS);
        let transform = Transform::scale(scale, scale).then_translate(shift.0, shift.1);
        let mut mask = Mask::new(path.commands());
        mask.transform(Some(transform));
        match stroke {
            Some((width, round)) => {
                let mut stroke = Stroke::new(width);
                if round {
                    stroke.cap(Cap::Round).join(Join::Round);
                }
                mask.style(stroke)
            }
            None => mask.style(Fill::NonZero),
        };
        let (pixels, placement) = mask.render();
        let image = ImageData::alpha8(placement.width, placement.height, pixels).ok()?;
        Some((image, (placement.left, placement.top)))
    });
    if let Some(sprite) = sprite {
        let at = (base.0 as i32, base.1 as i32);
        push_sprite(out, sprite, at, scale, color, clip);
    }
}

fn paint_canvas(
    ops: &[PaintOp],
    origin: Point,
    clip: Rect,
    out: &mut DrawList,
    cx: &mut PaintCx<'_>,
) {
    for op in ops {
        match op {
            PaintOp::Quad(quad) => {
                let clip = clip.intersect(&quad.clip.translate(origin));
                out.push_quad(Quad {
                    bounds: quad.bounds.translate(origin),
                    clip,
                    ..*quad
                });
            }
            PaintOp::Image(image) => {
                let clip = clip.intersect(&image.clip.translate(origin));
                out.push_image(ImageQuad {
                    bounds: image.bounds.translate(origin),
                    clip,
                    ..image.clone()
                });
            }
            PaintOp::Path {
                path,
                stroke,
                color,
            } => {
                paint_path(path, *stroke, origin, *color, clip, out, cx.cache);
            }
            PaintOp::Text(ShapedRun {
                run,
                layout: Some(layout),
            }) => {
                let clip = run
                    .clip
                    .map_or(clip, |own| clip.intersect(&own.translate(origin)));
                paint_glyphs(layout, origin + run.origin, clip, run.color, out, cx);
            }
            PaintOp::Text(_) | PaintOp::Region { .. } => {}
        }
    }
}

const SELECTION_ALPHA: f32 = 0.3;
const SELECTION_COLOR: Color = Color::new(0.2, 0.45, 1.0, 0.35);
const PEER_SELECTION_ALPHA: f32 = 0.28;
const PEER_CARET_WIDTH: f32 = 2.0;
const PEER_FLAG: (f32, f32) = (6.0, 4.0);
const BREAK_WIDTH_RATIO: f32 = 0.45;
const MIN_BREAK_WIDTH: f32 = 6.0;

#[derive(Clone, Copy)]
struct ScopePaint {
    focused: bool,
    caret: bool,
    selection_color: Color,
    caret_color: Option<Color>,
}

fn paint_text(
    text: &TextData,
    mut origin: Point,
    mut clip: Rect,
    scope: Option<ScopePaint>,
    out: &mut DrawList,
    cx: &mut PaintCx<'_>,
) {
    let Some(layout) = text.layout.as_ref() else {
        return;
    };
    let color = text.color.resolve(&cx.palette);
    let Some((leaf, scope)) = text.edit.as_deref().zip(scope) else {
        if let Some(range) = &text.selected {
            let color = cx.palette.accent.with_alpha(SELECTION_ALPHA);
            let selection = layout.select(range.start, range.end);
            paint_selection(layout, selection, origin, clip, color, out);
        }
        return paint_glyphs(layout, origin, clip, color, out, cx);
    };
    if text.content.is_empty() && !text.placeholder.is_empty() {
        let shaped = placeholder(text, cx.text_system);
        let color = text.placeholder_color.resolve(&cx.palette);
        paint_glyphs(&shaped, origin, clip, color, out, cx);
    }
    clip = clip.intersect(
        &Rect {
            origin,
            size: text.content_size,
        }
        .inflate(CARET_WIDTH),
    );
    origin = origin - leaf.scroll;
    let select = |range: &Range<usize>| {
        let (start, end) = (
            boundary(&text.content, range.start),
            boundary(&text.content, range.end),
        );
        layout.select(start, end)
    };
    let line = |rect: TextRect, color: Color| Quad {
        clip,
        ..Quad::line(text_rect(origin, &rect), color)
    };
    let mut highlight = |shown: &Shown, color: Color| {
        if !shown.range.is_empty() {
            paint_selection(layout, select(&shown.range), origin, clip, color, out);
        }
        if shown.trailing_break {
            let end = text.content.len();
            let caret = text_rect(origin, &layout.caret(select(&(end..end)), CARET_WIDTH));
            let width = (text.style.size * BREAK_WIDTH_RATIO).max(MIN_BREAK_WIDTH);
            let bounds = Rect::new(caret.origin.x, caret.origin.y, width, caret.size.height);
            out.push_quad(Quad {
                clip,
                ..Quad::new(bounds, color)
            });
        }
    };
    for (peer, color) in &leaf.peers {
        highlight(peer, color.with_alpha(PEER_SELECTION_ALPHA));
    }
    let shown = leaf.shown.as_ref().filter(|_| scope.focused);
    if let Some(shown) = shown {
        highlight(shown, scope.selection_color);
    }
    paint_glyphs(layout, origin, clip, color, out, cx);
    for (peer, color) in &leaf.peers {
        let Some(head) = peer.head else { continue };
        let caret = layout.caret(select(&(head..head)), PEER_CARET_WIDTH);
        let at = text_rect(origin, &caret);
        let flag = Rect::new(at.origin.x, at.origin.y, PEER_FLAG.0, PEER_FLAG.1);
        out.push_quad(line(caret, *color));
        out.push_quad(Quad {
            clip,
            ..Quad::new(flag, *color)
        });
    }
    if shown.is_none() {
        return;
    }
    for composed in leaf
        .compose
        .iter()
        .flat_map(|range| layout.selection_rects(select(range)))
    {
        let bottom = composed.y + composed.height - 1.5;
        let underline = TextRect {
            y: bottom,
            height: 1.0,
            ..composed
        };
        out.push_quad(line(underline, color));
    }
    if let Some(caret) = text.caret(layout).filter(|_| scope.caret) {
        let caret = layout.caret(caret, CARET_WIDTH);
        out.push_quad(line(caret, scope.caret_color.unwrap_or(color)));
    }
}

fn placeholder(text: &TextData, system: &mut TextSystem) -> TextLayout {
    let shaped = system.layout(&text.placeholder, &text.style, text.wrap_width);
    if shaped.size().1.floor() <= text.content_size.height {
        return shaped;
    }
    let style = TextStyle {
        wrap: TextWrap::Truncate,
        ..text.style.clone()
    };
    system.layout(&text.placeholder, &style, text.wrap_width)
}

fn paint_selection(
    layout: &TextLayout,
    selection: TextSelection,
    origin: Point,
    clip: Rect,
    color: Color,
    out: &mut DrawList,
) {
    for rect in &layout.selection_rects(selection) {
        out.push_quad(Quad {
            clip,
            ..Quad::new(text_rect(origin, rect), color)
        });
    }
}

fn text_rect(origin: Point, rect: &TextRect) -> Rect {
    Rect::new(
        origin.x + rect.x,
        origin.y + rect.y,
        rect.width,
        rect.height,
    )
}

fn paint_glyphs(
    layout: &TextLayout,
    origin: Point,
    clip: Rect,
    color: Color,
    out: &mut DrawList,
    cx: &mut PaintCx<'_>,
) {
    layout.for_each_rect(false, |rect, fill, radius| {
        out.push_quad(Quad {
            clip,
            corner_radii: Corners::all(radius),
            ..Quad::new(text_rect(origin, &rect), fill.unwrap_or(color))
        });
    });
    let scale = cx.cache.scale;
    layout.for_each_glyph(|glyph| {
        let color = glyph.style.color.unwrap_or(color);
        if color.a <= 0.0 {
            return;
        }
        let (key, pen_x, pen_y) = glyph.snap((origin.x, origin.y), scale);
        let text_system = &mut *cx.text_system;
        let sprite = cx.cache.sprite(SpriteKey::Glyph(key), || {
            let GlyphImage { left, top, image } = text_system.rasterize(&glyph, &key)?;
            Some((image, (left, -top)))
        });
        if let Some(sprite) = sprite {
            push_sprite(out, sprite, (pen_x, pen_y), scale, color, clip);
        }
    });
    layout.for_each_rect(true, |rect, stroke, _| {
        out.push_quad(Quad {
            clip,
            ..Quad::line(text_rect(origin, &rect), stroke.unwrap_or(color))
        });
    });
}
