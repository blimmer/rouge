mod app;
#[cfg(not(target_os = "android"))]
mod changes;
#[cfg(devtools)]
mod devtools;
mod driver;
#[cfg(feature = "notifications")]
pub mod notification;
#[cfg(feature = "persist")]
pub mod persist;
pub mod platform;
mod profile;
mod proof;
#[cfg(feature = "updater")]
pub mod update;

pub use app::{App, AppError, WindowOptions};
pub use rouge_core as core;
pub use rouge_core::test;
#[cfg(feature = "markdown")]
pub use rouge_markdown as markdown;
pub use rouge_reactive as reactive;
pub use rouge_render as render;
#[cfg(feature = "syntax")]
pub use rouge_syntax as syntax;
#[cfg(feature = "webview")]
pub use rouge_webview as webview;
pub use rouge_widgets as widgets;

pub mod prelude {
    pub use crate::app::{App, WindowOptions};
    #[cfg(feature = "notifications")]
    pub use crate::notification::{Notification, notify};
    #[cfg(feature = "persist")]
    pub use crate::persist::{app_storage, persisted, provide_storage};
    #[cfg(feature = "updater")]
    pub use crate::update::{Update, UpdateStatus, Updater, Updates, provide_updater, use_updater};
    #[cfg(feature = "updater")]
    pub use crate::updates;
    pub use rouge_core::{
        Align, Anchor, AnyView, Appearance, Apply, BackdropBlur, BlendMode, Blur, BoxShadow, Chord,
        ClipboardMedia, Color, ColorMatrix, ContentType, Corners, Cursor, Decay, Decorations, Div,
        DragEvent, DragPhase, Ease, Edges, EditAction, EnterKey, Fill, Fit, FocusEvent,
        FocusHandle, FocusPolicy, Font, Glass, ImageData, ImageSource, ImeEvent, InputHints,
        Inputs, IntoProp, Key, KeyEvent, Keyframes, LayoutTransition, Length, Mask, Menu, MenuItem,
        Modifiers, Motion, Painter, Palette, Path, Placement, Point, PointerButton, PointerEvent,
        Pose, Rect, RectFence, ResizeEdge, Rgba, Role, Script, ScrollEvent, ScrollExtent,
        ScrollHandle, Scrollable, ShaderEffect, Size, SpanFence, SpanStyle, Spring, StyleDelta,
        Styled, Surface, SurfaceError, SurfaceSource, SurfaceStatus, Text, TextAlign, TextStyle,
        Theme, Tween, Typography, UiPalette, Underline, View, VirtualItems, VirtualListHandle,
        VirtualSource, WindowHandle, anchor, appearance, auto, canvas, component, div, dynamic,
        each, editable, editable_document, focus_handle, icon, image, keyboard_inset, motion,
        overlay, pct, px, rich_text, route, safe_area, scroll, scroll_handle, show, surface,
        switch, text, use_binding, view, virtual_items, virtual_list, virtual_list_handle,
        virtual_row_index, window_focused, window_handle, window_size, zoom,
    };
    #[cfg(not(target_arch = "wasm32"))]
    pub use rouge_reactive::spawn_blocking;
    pub use rouge_reactive::{
        Action, Callback, Effect, KeyOrder, KeyedList, Memo, ReadSignal, Resource, Runtime, Scope,
        Selector, Signal, Stored, Task, TaskError, action, batch, effect, expect_context, interval,
        keyed_list, memo, on_cleanup, provide_context, resource, selector, signal, sleep, spawn,
        stored, untrack, use_context, watch,
    };
    #[cfg(feature = "tokio-rt")]
    pub use rouge_reactive::{set_tokio, spawn_tokio};
    pub use rouge_widgets::{
        ButtonVariant, CheckState, FontRole, Fonts, Hint, Material, MaterialExt, Materials,
        MenuFocus, ModalSize, Radii, RovingFocus, Side, Slotted, UiStyle, button, checkbox,
        context_menu, menu_bar, modal, popover, progress, radio, resizable_panel, scroll_view,
        select, separator, slider, spinner, tabs, text_input, toggle, tooltip, window_chrome,
    };
}
