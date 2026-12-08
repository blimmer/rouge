use super::{Clicked, Notification, Notifier};
use crate::platform::warn;
use std::cell::Cell;
use std::rc::Rc;
use tokio::sync::oneshot::channel;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Notification as Native, NotificationOptions, NotificationPermission};

pub(super) struct System;

impl Notifier for System {
    fn show(&self, notification: &Notification) -> Clicked {
        let title = notification.title().to_owned();
        let body = notification.body().to_owned();
        let clickable = notification.clickable();
        Box::pin(async move {
            match show(&title, &body, clickable).await {
                Ok(clicked) => clicked,
                Err(error) => {
                    warn(&format!("failed to show a notification: {error:?}"));
                    false
                }
            }
        })
    }
}

async fn show(title: &str, body: &str, clickable: bool) -> Result<bool, JsValue> {
    if Native::permission() == NotificationPermission::Default {
        JsFuture::from(Native::request_permission()?).await?;
    }
    if Native::permission() != NotificationPermission::Granted {
        return Err("notifications are not allowed for this page".into());
    }
    let options = NotificationOptions::new();
    options.set_body(body);
    let native = Native::new_with_options(title, &options)?;
    if !clickable {
        return Ok(false);
    }
    let (click, clicked) = channel();
    let click = Rc::new(Cell::new(Some(click)));
    let closed = click.clone();
    let on_click = Closure::once_into_js(move || {
        if let Some(window) = web_sys::window() {
            let _ = window.focus();
        }
        if let Some(click) = click.take() {
            let _ = click.send(());
        }
    });
    let on_close = Closure::once_into_js(move || drop(closed.take()));
    native.set_onclick(Some(on_click.unchecked_ref()));
    native.set_onclose(Some(on_close.unchecked_ref()));
    let clicked = clicked.await.is_ok();
    native.close();
    Ok(clicked)
}
