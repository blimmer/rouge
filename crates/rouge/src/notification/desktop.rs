use super::{Clicked, Notification, Notifier};
use crate::platform::warn;
use notify_rust::Notification as Native;
use notify_rust::error::Error;
use rouge_reactive::spawn_blocking;

const OPEN: &str = "default";

pub(super) struct System;

impl Notifier for System {
    fn show(&self, notification: &Notification) -> Clicked {
        let mut native = Native::new();
        native
            .summary(notification.title())
            .body(notification.body());
        let clickable = notification.clickable();
        #[cfg(target_os = "linux")]
        if clickable {
            native.action(OPEN, "Open");
        }
        let shown = spawn_blocking(move || show(&native, clickable));
        Box::pin(async move {
            match shown.await {
                Ok(Ok(clicked)) => clicked,
                Ok(Err(error)) => {
                    warn(&format!("failed to show a notification: {error}"));
                    false
                }
                Err(_) => false,
            }
        })
    }
}

fn show(native: &Native, clickable: bool) -> Result<bool, Error> {
    #[cfg(target_os = "macos")]
    if !notify_rust::request_auth_blocking()? {
        return Err("notifications are not allowed for this app".into());
    }
    let shown = native.show()?;
    let mut clicked = false;
    if clickable {
        shown.wait_for_action(|action| clicked = action == OPEN);
    }
    Ok(clicked)
}
