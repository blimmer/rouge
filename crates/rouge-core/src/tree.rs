use crate::access::Semantics;
use crate::anchor::Anchor;
use crate::animation::{LayoutTransition, Pose, PoseProp, Timing};
use crate::canvas::{CanvasData, HitListener};
use crate::clipboard::{Clipboard, MemoryClipboard};
use crate::compositor::{Layers, MotionId, SurfaceOp};
use crate::container::InputKind;
use crate::event::{Chord, Cursor, DragAxis, KeyConvention};
use crate::focus::FocusHandle;
use crate::image::ImageSpec;
use crate::keymap::Keymap;
use crate::motion::{Clock, Motion, MotionProp};
use crate::scroll::ScrollHandle;
use crate::style::{Declaration, Dirty, Style, base_layout};
use crate::surface::{StatusSink, SurfaceSpec};
use crate::text::TextStats;
use crate::theme::{Palette, Theme};
use crate::view::Queue;
use access::Access;
use edit::Copied;
use events::Listener;
use focus::ReplacedFocus;
use fragment::Fragment;
use layers::{LayerState, Slot};
use layout::{LayoutNode, root_layout};
use rouge_reactive::{Memo, ReactiveStats, ReadSignal};
use rouge_render::{Color, Edges, Rect, Size, SurfaceId, write_counters};
use rouge_theme::UiPalette;
use rustc_hash::FxHashMap;
use slotmap::{SecondaryMap, SlotMap, new_key_type};
use std::any::{Any, TypeId};
use std::cell::Cell;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::iter::from_fn;
use std::mem::replace;
use std::ops::Sub;
use std::rc::Rc;
use taffy::{Position, Rect as Sides, Style as Layout};

mod access;
mod cascade;
mod content;
pub(crate) mod edit;
mod editor;
mod events;
mod focus;
mod fragment;
mod geometry;
mod layers;
mod layout;
mod outline;
mod paint;
mod scroll;
mod selection;
mod surfaces;

pub(crate) use content::TextData;
pub(crate) use edit::EditScope;
pub use editor::{ContentType, EditTransaction, Editor, EditorId, EnterKey, InputHints};
pub(crate) use events::{ActionHandler, Event, Listeners, On, emit};
pub(crate) use focus::FocusSpec;
pub(crate) use fragment::{FragmentId, Node};
pub use geometry::PaintRegion;
pub(crate) use layers::{LayerSpec, Presence};
pub(crate) use layout::MeasuredRows;
pub(crate) use paint::PaintCache;
use paint::Segment;
pub(crate) use scroll::ScrollSpec;
use selection::SelectionDrag;
pub(crate) use selection::{RowSink, RowSource, SelectionScope};

new_key_type! {
    pub(crate) struct ElementId;
}

pub(crate) const STATES: usize = 7;
const GAUGES: [&str; 2] = ["layers", "elements"];

fn theme_at(elements: &SlotMap<ElementId, Element>, id: ElementId) -> Option<Theme> {
    let mut current = Some(id);
    while let Some(element) = current.and_then(|id| elements.get(id)) {
        if let Some(theme) = element.extras().and_then(|extras| extras.theme) {
            return Some(theme);
        }
        current = element.parent;
    }
    None
}

pub(crate) type Exit = Option<(Pose, Timing)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interaction {
    Hover,
    Active,
    Selected,
    Checked,
    Focus,
    FocusVisible,
    Disabled,
}

impl Interaction {
    pub(crate) const ALL: [Interaction; STATES] = [
        Interaction::Hover,
        Interaction::Active,
        Interaction::Selected,
        Interaction::Checked,
        Interaction::Focus,
        Interaction::FocusVisible,
        Interaction::Disabled,
    ];

    pub(crate) fn pointer(self) -> bool {
        matches!(
            self,
            Interaction::Hover
                | Interaction::Active
                | Interaction::Focus
                | Interaction::FocusVisible
        )
    }
}

pub(crate) enum Trigger {
    GroupHover(String),
    When(bool),
    Input(ReadSignal<InputKind>, InputKind),
}

#[derive(Default)]
pub(crate) enum Kind {
    #[default]
    Div,
    Text(Box<TextData>),
    Image(Box<ImageSpec>),
    Canvas(Box<CanvasData>),
    Surface(Box<SurfaceSpec>),
}

impl Kind {
    pub(crate) fn text(&self) -> Option<&TextData> {
        match self {
            Kind::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn text_mut(&mut self) -> Option<&mut TextData> {
        match self {
            Kind::Text(text) => Some(text),
            _ => None,
        }
    }

    fn canvas(&self) -> Option<&CanvasData> {
        match self {
            Kind::Canvas(canvas) => Some(canvas),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Extras {
    pub variants: [Vec<Declaration>; STATES],
    pub triggers: Vec<(Trigger, Vec<Declaration>)>,
    pub layout: Option<Box<Layout>>,
    pub listeners: Vec<(On, Listener)>,
    pub actions: Vec<(TypeId, ActionHandler)>,
    pub bindings: Vec<(Chord, Rc<dyn Any>)>,
    pub focus: Option<FocusSpec>,
    pub scroll: Option<ScrollSpec>,
    pub group: Option<String>,
    pub test_id: Option<String>,
    pub test_scope: bool,
    pub text_hover: Option<HitListener>,
    pub text_click: Option<HitListener>,
    pub theme: Option<Theme>,
    pub anchors: Vec<Anchor>,
    pub drag_scroll_region: Option<Memo<Option<Rect>>>,
    pub focus_extension: Option<Anchor>,
    pub selection: Option<Box<SelectionScope>>,
    pub edit_scope: Option<Box<EditScope>>,
    pub virtual_row: Option<Memo<usize>>,
    pub row_source: Option<RowSource>,
    pub row_sink: Option<RowSink>,
    pub access: Option<Box<Semantics>>,
    pub transition: Option<Timing>,
    pub layout_transition: Option<LayoutTransition>,
    pub motions: Vec<(PoseProp, MotionProp)>,
}

#[derive(Clone, Copy, Default)]
#[expect(clippy::struct_excessive_bools)]
pub(crate) struct Flags {
    pub pass_through: bool,
    pub preserve_focus: bool,
    pub root_host: bool,
    pub focus_scope: bool,
    pub unselectable: bool,
    pub drag_axis: Option<DragAxis>,
}

pub(crate) struct ElementSpec {
    pub layout: Layout,
    pub kind: Kind,
    pub extras: Option<Box<Extras>>,
    pub layer: Option<LayerSpec>,
    pub flags: Flags,
}

impl Default for ElementSpec {
    fn default() -> Self {
        ElementSpec {
            layout: base_layout(),
            kind: Kind::default(),
            extras: None,
            layer: None,
            flags: Flags::default(),
        }
    }
}

impl ElementSpec {
    pub(crate) fn extras(&mut self) -> &mut Extras {
        self.extras.get_or_insert_default()
    }
}

struct PendingStyle {
    old: Style,
    relayout: bool,
}

impl Extras {
    fn variant(&self, slot: usize) -> Option<&Vec<Declaration>> {
        match slot.checked_sub(STATES) {
            None => self.variants.get(slot),
            Some(trigger) => self.triggers.get(trigger).map(|(_, variant)| variant),
        }
    }

    pub(crate) fn variant_mut(&mut self, slot: usize) -> Option<&mut Vec<Declaration>> {
        match slot.checked_sub(STATES) {
            None => self.variants.get_mut(slot),
            Some(trigger) => self.triggers.get_mut(trigger).map(|(_, variant)| variant),
        }
    }
}

struct Element {
    style: Style,
    resolved: Option<Box<Style>>,
    pending: Option<Box<PendingStyle>>,
    kind: Kind,
    extras: Option<Box<Extras>>,
    layers: [Option<Box<LayerState>>; 2],
    parent: Option<ElementId>,
    fragment: Option<FragmentId>,
    children: Vec<ElementId>,
    bounds: Rect,
    painted: Rect,
    border: Edges,
    order: u32,
    stamp: u64,
    states: [bool; STATES],
    cursor: Option<Cursor>,
    flags: Flags,
}

impl Element {
    fn anchors(&self) -> impl Iterator<Item = (Anchor, Option<Rect>)> {
        let attached = self.extras().into_iter().flat_map(|extras| &extras.anchors);
        let ranges = self
            .kind
            .canvas()
            .into_iter()
            .flat_map(|canvas| &canvas.tracked);
        attached
            .map(|&anchor| (anchor, None))
            .chain(ranges.map(|(&anchor, &rect)| (anchor, Some(rect))))
    }

    fn extras(&self) -> Option<&Extras> {
        self.extras.as_deref()
    }

    pub(super) fn edit_scope(&self) -> Option<&EditScope> {
        self.extras()?.edit_scope.as_deref()
    }

    pub(super) fn edit_scope_mut(&mut self) -> Option<&mut EditScope> {
        self.extras.as_deref_mut()?.edit_scope.as_deref_mut()
    }

    fn layer(&self, slot: Slot) -> Option<&LayerState> {
        self.layers[slot as usize].as_deref()
    }

    fn disabled(&self) -> bool {
        self.states[Interaction::Disabled as usize]
    }

    fn effective_style(&self) -> &Style {
        self.resolved.as_deref().unwrap_or(&self.style)
    }

    fn hidden(&self) -> bool {
        self.effective_style().hidden
    }

    fn unseen(&self) -> bool {
        self.hidden() || self.effective_style().invisible
    }

    fn faded(&self) -> bool {
        self.layer(Slot::Own).is_none() && self.effective_style().transparent()
    }

    fn clips_children(&self) -> bool {
        self.effective_style().clips
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub layouts: u64,
    pub paints: u64,
    pub layer_paints: u64,
    pub atlas_repacks: u64,
    pub relayouts: u64,
    pub layout_computations: u64,
    pub bounds_visited: u64,
    pub elements_painted: u64,
    pub patches: u64,
    pub style_resolutions: u64,
    pub elements_created: u64,
    pub elements_removed: u64,
    pub access_nodes: u64,
    pub layers: usize,
    pub elements: usize,
    pub text: TextStats,
    pub reactive: ReactiveStats,
}

impl FrameStats {
    pub fn counters(&self) -> [(&'static str, u64); 23] {
        [
            ("layouts", self.layouts),
            ("paints", self.paints),
            ("layer_paints", self.layer_paints),
            ("atlas_repacks", self.atlas_repacks),
            ("relayouts", self.relayouts),
            ("layout_computations", self.layout_computations),
            ("bounds_visited", self.bounds_visited),
            ("elements_painted", self.elements_painted),
            ("patches", self.patches),
            ("style_resolutions", self.style_resolutions),
            ("elements_created", self.elements_created),
            ("elements_removed", self.elements_removed),
            ("access_nodes", self.access_nodes),
            ("layers", self.layers as u64),
            ("elements", self.elements as u64),
            ("text.shapes", self.text.shapes),
            ("text.breaks", self.text.breaks),
            ("text.cache_hits", self.text.cache_hits),
            ("text.glyphs_rasterized", self.text.glyphs_rasterized),
            ("reactive.nodes_created", self.reactive.nodes_created),
            ("reactive.nodes_disposed", self.reactive.nodes_disposed),
            ("reactive.effects_run", self.reactive.effects_run),
            ("reactive.memos_run", self.reactive.memos_run),
        ]
    }
}

impl Display for FrameStats {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let moved = |(name, _): &(&str, u64)| !GAUGES.contains(name);
        write_counters(f, self.counters().into_iter().filter(moved))
    }
}

impl Sub for FrameStats {
    type Output = FrameStats;

    fn sub(self, earlier: FrameStats) -> FrameStats {
        FrameStats {
            layouts: self.layouts - earlier.layouts,
            paints: self.paints - earlier.paints,
            layer_paints: self.layer_paints - earlier.layer_paints,
            atlas_repacks: self.atlas_repacks - earlier.atlas_repacks,
            relayouts: self.relayouts - earlier.relayouts,
            layout_computations: self.layout_computations - earlier.layout_computations,
            bounds_visited: self.bounds_visited - earlier.bounds_visited,
            elements_painted: self.elements_painted - earlier.elements_painted,
            patches: self.patches - earlier.patches,
            style_resolutions: self.style_resolutions - earlier.style_resolutions,
            elements_created: self.elements_created - earlier.elements_created,
            elements_removed: self.elements_removed - earlier.elements_removed,
            access_nodes: self.access_nodes - earlier.access_nodes,
            text: self.text - earlier.text,
            reactive: self.reactive - earlier.reactive,
            ..self
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Walk {
    Yield,
    Descend,
    Both,
    Prune,
}

pub(crate) struct Tree {
    elements: SlotMap<ElementId, Element>,
    fragments: SlotMap<FragmentId, Fragment>,
    layouts: SecondaryMap<ElementId, LayoutNode>,
    root: ElementId,
    content: FragmentId,
    size: Size,
    time: f64,
    clock: Rc<Cell<Clock>>,
    revision: u64,
    dirty: Dirty,
    hover_path: Vec<ElementId>,
    press_path: Vec<ElementId>,
    capture: Option<Vec<ElementId>>,
    pub(crate) stats: FrameStats,
    pub(crate) layers: Layers,
    observers: Vec<ElementId>,
    dirty_styles: Vec<ElementId>,
    themes: Vec<(Theme, Palette)>,
    inputs: Vec<(ReadSignal<InputKind>, InputKind)>,
    scrolled: Vec<ElementId>,
    acked: Vec<(ScrollHandle, u64)>,
    motions: FxHashMap<MotionId, Motion>,
    focused: Option<ElementId>,
    replaced_focus: Option<ReplacedFocus>,
    focus_visible: bool,
    restore: Vec<(ElementId, Option<ElementId>)>,
    focus_fallback: Option<ElementId>,
    handles: FxHashMap<u64, (ElementId, FocusHandle)>,
    scroll_handles: FxHashMap<u64, ElementId>,
    overlay: Option<ElementId>,
    clipboard: Box<dyn Clipboard>,
    clipboard_target: Rc<()>,
    copied: Option<Copied>,
    queue: Queue,
    keymap: Option<Keymap>,
    linked: Vec<ElementId>,
    relink: bool,
    settling: Vec<ElementId>,
    epoch: u64,
    convention: KeyConvention,
    surfaces: Vec<ElementId>,
    surface_ops: Vec<SurfaceOp>,
    surface_sinks: FxHashMap<SurfaceId, StatusSink>,
    segments: SecondaryMap<ElementId, Vec<Segment>>,
    window_visible: bool,
    selection_scopes: Vec<ElementId>,
    revealing_edits: Vec<ElementId>,
    measured_lists: Vec<ElementId>,
    selection_drag: Option<SelectionDrag>,
    access: Option<Box<Access>>,
    probe: Option<Dirty>,
}

impl Tree {
    pub(crate) fn new(
        size: Size,
        queue: Queue,
        clock: Rc<Cell<Clock>>,
        convention: KeyConvention,
    ) -> Tree {
        let mut tree = Tree {
            elements: SlotMap::with_key(),
            fragments: SlotMap::with_key(),
            layouts: SecondaryMap::new(),
            root: ElementId::default(),
            content: FragmentId::default(),
            size,
            time: 0.0,
            clock,
            revision: 0,
            dirty: Dirty::Layout,
            hover_path: Vec::new(),
            press_path: Vec::new(),
            capture: None,
            stats: FrameStats::default(),
            layers: Layers::new(),
            observers: Vec::new(),
            dirty_styles: Vec::new(),
            themes: Vec::new(),
            inputs: Vec::new(),
            scrolled: Vec::new(),
            acked: Vec::new(),
            motions: FxHashMap::default(),
            focused: None,
            replaced_focus: None,
            focus_visible: false,
            restore: Vec::new(),
            focus_fallback: None,
            handles: FxHashMap::default(),
            scroll_handles: FxHashMap::default(),
            overlay: None,
            clipboard: Box::new(MemoryClipboard::new()),
            clipboard_target: Rc::new(()),
            copied: None,
            queue,
            keymap: None,
            linked: Vec::new(),
            relink: false,
            settling: Vec::new(),
            epoch: 0,
            convention,
            surfaces: Vec::new(),
            surface_ops: Vec::new(),
            surface_sinks: FxHashMap::default(),
            segments: SecondaryMap::new(),
            window_visible: true,
            selection_scopes: Vec::new(),
            revealing_edits: Vec::new(),
            measured_lists: Vec::new(),
            selection_drag: None,
            access: None,
            probe: None,
        };
        tree.root = tree.create_element(ElementSpec {
            layout: root_layout(size),
            layer: Some(LayerSpec::default()),
            ..Default::default()
        });
        if let Some(layer) = tree.elements[tree.root].layer(Slot::Own) {
            tree.layers.write().set_root(layer.id);
        }
        tree.content = tree.fragment(Node::Element(tree.root));
        tree
    }

    pub(crate) fn content(&self) -> Node {
        Node::Fragment(self.content)
    }

    pub(crate) fn root_background(&self) -> Option<Color> {
        let mut id = self.root;
        loop {
            let element = &self.elements[id];
            if let Some(background) = element.effective_style().background {
                return Some(background.resolve(&self.palette_at(id)));
            }
            id = *element.children.first()?;
        }
    }

    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.themes.clear();
        self.watch_theme(theme);
    }

    pub(crate) fn theme(&self) -> Option<Theme> {
        self.themes.first().map(|(theme, _)| *theme)
    }

    pub(crate) fn watch_theme(&mut self, theme: Theme) {
        if self.themes.iter().all(|(seen, _)| *seen != theme) {
            self.themes.push((theme, theme.get_untracked()));
        }
    }

    pub(crate) fn palette_at(&self, id: ElementId) -> Palette {
        theme_at(&self.elements, id)
            .or_else(|| self.theme())
            .map_or_else(
                || UiPalette::light().map(Color::from),
                |theme| theme.get_untracked(),
            )
    }

    fn sync_themes(&mut self) {
        let mut changed = false;
        self.themes.retain_mut(|(theme, palette)| {
            if !theme.is_alive() {
                return false;
            }
            let current = theme.get_untracked();
            changed |= replace(palette, current) != current;
            true
        });
        if changed {
            let ids: Vec<_> = self.elements.keys().collect();
            for id in ids {
                self.sync_backing(id);
            }
            self.invalidate_paint();
        }
    }

    fn watch_inputs(&mut self, extras: &Extras) {
        for (trigger, _) in &extras.triggers {
            if let Trigger::Input(input, _) = trigger
                && self.inputs.iter().all(|(seen, _)| seen != input)
            {
                self.inputs.push((*input, input.get_untracked()));
            }
        }
    }

    pub(crate) fn sync_inputs(&mut self) {
        let mut changed = false;
        self.inputs.retain_mut(|(input, kind)| {
            if !input.is_alive() {
                return false;
            }
            let current = input.get_untracked();
            changed |= replace(kind, current) != current;
            true
        });
        if !changed {
            return;
        }
        let follows = |element: &Element| {
            let triggers = element
                .extras()
                .map_or_default(|extras| &extras.triggers[..]);
            (triggers.iter()).any(|(trigger, _)| matches!(trigger, Trigger::Input(..)))
        };
        let elements = self.elements.iter();
        let ids: Vec<_> = (elements.filter(|(_, element)| follows(element)))
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            self.refresh_variant(id);
        }
        self.mark(Dirty::Paint);
    }

    pub(crate) fn stats(&self) -> FrameStats {
        let layers = self
            .elements
            .values()
            .flat_map(|e| e.layers.iter().flatten());
        FrameStats {
            layers: layers.count(),
            elements: self.elements.len(),
            ..self.stats
        }
    }

    pub(crate) fn dirty(&self) -> Dirty {
        self.dirty
    }

    fn mark(&mut self, dirty: Dirty) {
        self.dirty = self.dirty.max(dirty);
        if let Some(probe) = &mut self.probe {
            *probe = (*probe).max(dirty);
        }
    }

    pub(crate) fn probe(&mut self) {
        self.probe = Some(Dirty::None);
    }

    pub(crate) fn take_probe(&mut self) -> Dirty {
        self.probe.take().unwrap_or_default()
    }

    pub(crate) fn animating(&self) -> Vec<String> {
        let moving = |id: &ElementId| {
            let layers = self.elements[*id].layers.iter().flatten();
            layers
                .into_iter()
                .any(|layer| self.layers.read().is_layer_moving(layer.id))
        };
        let ids: Vec<ElementId> = self.elements.keys().filter(moving).collect();
        ids.into_iter().map(|id| self.describe(id)).collect()
    }

    fn mark_layer(&mut self, id: ElementId, mut inside: bool) {
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(element) = self.elements.get_mut(id) else {
                break;
            };
            let slots = element.layers.iter_mut().rev().skip(usize::from(!inside));
            if let Some(layer) = slots.flatten().next() {
                layer.dirty = true;
                return;
            }
            element.stamp = self.epoch;
            (current, inside) = (element.parent, true);
        }
    }

    fn mark_element(&mut self, id: ElementId, dirty: Dirty) {
        if dirty.needs_paint() {
            self.mark_layer(id, false);
        }
        self.mark(dirty);
    }

    pub(crate) fn set_size(&mut self, size: Size) {
        if self.size != size {
            self.size = size;
            self.layouts[self.root].style = root_layout(size);
            self.invalidate_layout(self.root);
            self.mark_element(self.root, Dirty::Layout);
        }
    }

    pub(crate) fn invalidate_paint(&mut self) {
        self.dirty_layers();
        self.mark(Dirty::Paint);
    }

    fn dirty_layers(&mut self) {
        for element in self.elements.values_mut() {
            for layer in element.layers.iter_mut().flatten() {
                layer.dirty = true;
            }
        }
        self.segments.clear();
    }

    pub(crate) fn create_element(&mut self, mut spec: ElementSpec) -> ElementId {
        self.stats.elements_created += 1;
        if let Some(extras) = spec.extras.as_deref() {
            self.watch_inputs(extras);
        }
        let own =
            (spec.layer.take()).map(|layer| self.new_layer(layer, true, spec.extras.as_deref()));
        let extras = spec.extras.as_deref();
        let scroll_handles: Vec<_> = extras
            .and_then(|extras| extras.scroll.as_ref())
            .map_or_default(|scroll| scroll.handles.clone());
        let mut restored = None;
        let content = extras
            .is_some_and(|extras| extras.scroll.is_some())
            .then(|| {
                let layer = self.new_layer(LayerSpec::default(), true, None);
                for handle in &scroll_handles {
                    restored = restored.or_else(|| handle.bind(layer.id));
                }
                if let Some(offset) = restored {
                    self.layers.write().scroll_to(layer.id, offset);
                }
                layer
            });
        if let Some(offset) = restored
            && let Some(scroll) = spec
                .extras
                .as_deref_mut()
                .and_then(|extras| extras.scroll.as_mut())
        {
            scroll.pending = Some(offset);
        }
        let extras = spec.extras.as_deref();
        let anchors: Vec<_> = extras.map_or_default(|extras| extras.anchors.clone());
        let watched = !scroll_handles.is_empty()
            || !anchors.is_empty()
            || extras.is_some_and(|extras| {
                extras.selection.is_some()
                    || extras
                        .edit_scope
                        .as_ref()
                        .is_some_and(|scope| scope.selection_signal.is_some())
            });
        let handle = extras
            .and_then(|extras| extras.focus)
            .and_then(|focus| focus.handle);
        let attach = match &mut spec.kind {
            Kind::Surface(surface) => Some(surface.attach.take()),
            _ => None,
        };
        let id = self.elements.insert(Element {
            style: Style::default(),
            resolved: None,
            pending: None,
            kind: spec.kind,
            extras: spec.extras,
            layers: [own.map(Box::new), content.map(Box::new)],
            parent: None,
            fragment: None,
            children: Vec::new(),
            bounds: Rect::ZERO,
            painted: Rect::ZERO,
            border: Edges::ZERO,
            order: 0,
            stamp: 0,
            states: [false; STATES],
            cursor: None,
            flags: spec.flags,
        });
        self.layouts.insert(id, LayoutNode::new(spec.layout));
        for anchor in &anchors {
            anchor.bind(id);
        }
        if watched {
            self.observers.push(id);
        }
        if self.elements[id]
            .extras()
            .is_some_and(|extras| extras.selection.is_some())
        {
            self.selection_scopes.push(id);
        }
        if (self.elements[id].extras()).is_some_and(|extras| extras.row_sink.is_some()) {
            self.measured_lists.push(id);
        }
        if let Some(attach) = attach {
            if let Some((source, status)) = attach {
                self.surface_sinks.insert(source.id(), status);
                self.surface_ops.push(SurfaceOp::Attach(source));
            }
            self.surfaces.push(id);
        }
        if let Some(handle) = handle {
            self.handles.insert(handle.id(), (id, handle));
        }
        if restored.is_some() {
            self.scrolled.push(id);
        }
        if !scroll_handles.is_empty() {
            for handle in scroll_handles {
                self.scroll_handles.insert(handle.id(), id);
            }
            self.relink();
        }
        id
    }

    pub(crate) fn overlay_root(&mut self) -> ElementId {
        if let Some(overlay) = self
            .overlay
            .filter(|overlay| self.elements.contains_key(*overlay))
        {
            return overlay;
        }
        let overlay = self.create_overlay();
        self.append(Node::Element(self.root), overlay);
        self.overlay = Some(overlay);
        overlay
    }

    pub(crate) fn create_overlay(&mut self) -> ElementId {
        self.create_element(ElementSpec {
            layout: Layout {
                position: Position::Absolute,
                inset: Sides::length(0.0),
                ..base_layout()
            },
            layer: Some(LayerSpec::default()),
            flags: Flags {
                pass_through: true,
                ..Flags::default()
            },
            ..Default::default()
        })
    }

    pub(crate) fn set_test_id(&mut self, id: ElementId, name: String) {
        if let Some(element) = self.elements.get_mut(id) {
            element.extras.get_or_insert_default().test_id = Some(name);
        }
    }

    pub(crate) fn set_cursor(&mut self, id: ElementId, cursor: Option<Cursor>) {
        if let Some(element) = self.elements.get_mut(id) {
            element.cursor = cursor;
        }
    }

    fn attach(&mut self, parent: ElementId, index: usize, child: ElementId) {
        let p = &mut self.elements[parent];
        let index = index.min(p.children.len());
        p.children.insert(index, child);
        self.elements[child].parent = Some(parent);
        if self.is_connected(parent) {
            self.connect(child);
        }
        self.restructured(parent);
    }

    fn connect(&mut self, child: ElementId) {
        let subtree = self.subtree(child);
        for id in &subtree {
            self.refresh_variant(*id);
        }
        self.refresh_text_subtree(child);
        for id in &subtree {
            self.sync_backing(*id);
        }
        self.mark_access_subtree(child);
    }

    fn walk(
        &self,
        roots: impl IntoIterator<Item = ElementId>,
        visit: impl Fn(ElementId, &Element) -> Walk,
    ) -> impl Iterator<Item = ElementId> {
        let mut pending: Vec<ElementId> = roots.into_iter().collect();
        pending.reverse();
        from_fn(move || {
            while let Some(id) = pending.pop() {
                let Some(element) = self.elements.get(id) else {
                    continue;
                };
                let walk = visit(id, element);
                if matches!(walk, Walk::Descend | Walk::Both) {
                    pending.extend(element.children.iter().rev());
                }
                if matches!(walk, Walk::Yield | Walk::Both) {
                    return Some(id);
                }
            }
            None
        })
    }

    fn subtree(&self, id: ElementId) -> Vec<ElementId> {
        self.walk([id], |_, _| Walk::Both).collect()
    }

    fn restructured(&mut self, parent: ElementId) {
        self.mark_layer(parent, true);
        self.mark_access(parent);
        self.invalidate_layout(parent);
        self.mark(Dirty::Layout);
    }

    fn detach(&mut self, child: ElementId) {
        let Some(parent) = self.elements.get_mut(child).and_then(|c| c.parent.take()) else {
            return;
        };
        self.elements[parent].children.retain(|c| *c != child);
        self.restructured(parent);
    }

    fn is_connected(&self, mut id: ElementId) -> bool {
        loop {
            if id == self.root {
                return true;
            }
            match self.elements.get(id).and_then(|element| element.parent) {
                Some(parent) => id = parent,
                None => return false,
            }
        }
    }

    fn chain(&self, id: ElementId) -> Vec<ElementId> {
        let mut chain = Vec::new();
        let mut current = Some(id).filter(|id| self.elements.contains_key(*id));
        while let Some(id) = current {
            chain.push(id);
            current = self.elements[id].parent;
        }
        chain.reverse();
        chain
    }
}
