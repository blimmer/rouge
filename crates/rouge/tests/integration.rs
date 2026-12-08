#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
#[path = "../examples/shared/mod.rs"]
mod shared;

mod app_test;
mod diff_test;
mod examples_test;
mod gallery_test;
mod notification_test;
mod persist_test;
mod platform_test;
mod update_test;
