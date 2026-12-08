pub mod access;
mod anchor;
mod animation;
mod back;
mod canvas;
mod clipboard;
mod compositor;
mod container;
mod control;
mod editable;
mod event;
mod explain;
mod focus;
mod handle;
mod image;
pub mod inspect;
mod keymap;
mod length;
mod motion;
mod occlusion;
mod outline;
mod overlay;
mod path;
mod prop;
mod scroll;
mod selection;
mod style;
mod surface;
#[cfg(not(target_arch = "wasm32"))]
pub mod testing;
pub mod text;
mod theme;
mod timing;
mod tree;
mod ui;
mod view;
mod window;

pub use anchor::{Anchor, anchor};
pub use animation::{
    Decay, Ease, Keyframes, LayerProp, LayoutTransition, Pose, PoseProp, RectFence, SpanFence,
    Spring, Timing, Tween,
};
pub use back::on_back;
pub use canvas::{Canvas, Continuation, Icon, Measure, Painter, TextHit, TextRun, canvas, icon};
pub use clipboard::{Clipboard, ClipboardMedia, MemoryClipboard, PasteRequest};
#[cfg(not(target_arch = "wasm32"))]
pub use compositor::{Captured, ThreadError, spawn};
pub use compositor::{
    Commit, CompositorActor, CompositorEvent, Credit, Events, Frame, Leader, Link, Mailbox,
    Message, Pacing, ScrollExtent, WindowConfig, WindowId, mailbox,
};
pub use container::{
    COMPACT_WIDTH, Container, InputKind, container_size, input, is_compact, keyboard_inset,
    safe_area,
};
pub use control::{Each, IntoItems, Show, Switch, dynamic, each, overlay, show, switch};
pub use editable::{EditBinding, Editable, EditableDocument, editable, editable_document};
pub use event::{
    Chord, ChordError, Cursor, DragAxis, DragEvent, DragPhase, FileDropEvent, FileDropPhase,
    FocusEvent, ImeEvent, IntoChord, Key, KeyConvention, KeyEvent, Modifiers, PinchEvent,
    PointerButton, PointerEvent, ScrollEvent, TouchPhase, key_convention,
};
pub use explain::{Explanation, PatchEvent};
pub use focus::{FocusHandle, focus_handle};
pub use image::{Fit, Image, ImageLoadError, ImageSource, decode_image, image};
pub use keymap::use_binding;
pub use length::{Length, auto, pct, px};
pub use motion::{Animation, Completion, MappedMotion, Motion, MotionProp, motion};
pub use occlusion::{occlude, occlusions};
pub use outline::{Outline, OutlineDiff, OutlineNode};
pub use overlay::{Placed, Placement};
pub use path::{Path, PathBuilder};
pub use prop::{AnyEffect, IntoProp, Prop, PropFrom};
pub use rouge_editor as editor;
pub use rouge_theme::{Rgba, Role, UiPalette};
pub use scroll::{
    Align, Keyed, KeyedBy, Revised, RowHeight, ScrollHandle, Scrollable, VirtualFn, VirtualItems,
    VirtualList, VirtualListHandle, VirtualSource, scroll, scroll_handle, virtual_items,
    virtual_list, virtual_list_handle, virtual_row_index,
};
pub use selection::TextBreak;
pub use style::{
    BoxShadow, Declaration, DelegateStyle, Dirty as Invalidated, Slot, StyleDelta, StyleState,
    Styled, Typography,
};
pub use surface::{Surface, surface};
pub use theme::{Fill, Palette, Theme};
pub use timing::{CompositeTiming, FrameTiming, on_frame_timing};
pub use tree::{
    ContentType, EditTransaction, Editor, EditorId, EnterKey, FrameStats, InputHints, Interaction,
    PaintRegion,
};
pub use ui::{Ui, Wake};
pub use view::{AnyView, Apply, BuildCx, Div, FocusPolicy, Text, View, div, rich_text, text};

#[doc(hidden)]
pub use rouge_macros::__element;
pub use rouge_macros::{component, test, view};
#[doc(hidden)]
pub use rouge_reactive as __reactive;

pub use rouge_render::{
    Affine, BackdropBlur, BlendMode, Blur, Color, ColorMatrix, Corners, Edges, Glass, ImageData,
    ImageError, ImageFormat, Inputs, Mask, Point, Quad, Rect, ShaderEffect, Size, SurfaceError,
    SurfaceProducer, SurfaceSource, SurfaceStatus, Warmup,
};
pub use text::{
    BackgroundShape, Font, Script, SpanStyle, TextAlign, TextStats, TextStyle, TextWrap, Underline,
    WrapIndent,
};

pub use window::{
    Appearance, AppearanceMode, Decorations, EditAction, Menu, MenuAction, MenuItem, ResizeEdge,
    WindowCommand, WindowHandle, appearance, appearance_mode, device_scale, modifiers, route,
    window_focused, window_handle, window_scope, window_size, zoom,
};
