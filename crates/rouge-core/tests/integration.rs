mod common;
#[path = "tree/common/mod.rs"]
mod tree_common;

mod access_test;
mod anchor_test;
mod animation_test;
mod back_test;
mod canvas_test;
mod clipboard_test;
#[path = "compositor/actor_test.rs"]
mod compositor_actor_test;
#[path = "compositor/commit_test.rs"]
mod compositor_commit_test;
#[path = "compositor/link_test.rs"]
mod compositor_link_test;
mod compositor_test;
#[path = "compositor/thread_test.rs"]
mod compositor_thread_test;
mod container_test;
mod control_test;
mod design_test;
mod editable_test;
mod event_test;
mod explain_test;
mod focus_test;
mod image_test;
#[path = "inspect/journal_test.rs"]
mod inspect_journal_test;
#[path = "inspect/lift_test.rs"]
mod inspect_lift_test;
mod inspect_test;
mod keymap_test;
mod length_test;
#[path = "macros/component_test.rs"]
mod macros_component_test;
#[path = "macros/view_test.rs"]
mod macros_view_test;
mod motion_test;
mod outline_test;
mod overlay_test;
mod path_test;
mod prop_test;
#[path = "scroll/source_test.rs"]
mod scroll_source_test;
mod scroll_test;
mod selection_test;
mod style_test;
mod surface_test;
mod testing_test;
mod text_test;
mod theme_test;
mod timing_test;
#[path = "tree/edit_test.rs"]
mod tree_edit_test;
#[path = "tree/editor_test.rs"]
mod tree_editor_test;
#[path = "tree/fragment_test.rs"]
mod tree_fragment_test;
#[path = "tree/layers_test.rs"]
mod tree_layers_test;
#[path = "tree/paint_test.rs"]
mod tree_paint_test;
mod tree_test;
mod ui_test;
mod view_test;
mod window_test;
