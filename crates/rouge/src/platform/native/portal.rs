use super::UserEvent;
use rouge_core::Appearance;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::Builder as ThreadBuilder;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;
use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedValue;

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const INTERFACE: &str = "org.gnome.desktop.interface";
const TEXT_SCALE: &str = "text-scaling-factor";
const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME: &str = "color-scheme";
const PREFER_DARK: u32 = 1;
const PREFER_LIGHT: u32 = 2;
const TIMEOUT: Duration = Duration::from_millis(250);
const MIN_TEXT_SCALE: f64 = 0.5;
const MAX_TEXT_SCALE: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SystemSettings {
    pub(crate) text_scale: f64,
    pub(crate) appearance: Option<Appearance>,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            text_scale: 1.0,
            appearance: None,
        }
    }
}

pub(crate) struct Portal {
    settings: SystemSettings,
    changes: Option<Receiver<SystemSettings>>,
}

impl Portal {
    pub(crate) fn open(waker: &EventLoopProxy<UserEvent>) -> Self {
        let Ok(connection) =
            Builder::session().and_then(|session| session.method_timeout(TIMEOUT).build())
        else {
            return Self {
                settings: SystemSettings::default(),
                changes: None,
            };
        };
        let settings = SystemSettings {
            text_scale: read(&connection, INTERFACE, TEXT_SCALE)
                .and_then(text_scale)
                .unwrap_or(1.0),
            appearance: read(&connection, APPEARANCE, COLOR_SCHEME).and_then(color_scheme),
        };
        let (sender, changes) = channel();
        let waker = waker.clone();
        let watching = ThreadBuilder::new()
            .name("rouge-portal".to_owned())
            .spawn(move || {
                let _ = watch(&connection, settings, &sender, &waker);
            });
        Self {
            settings,
            changes: watching.ok().map(|_| changes),
        }
    }

    pub(crate) fn settings(&self) -> SystemSettings {
        self.settings
    }

    pub(crate) fn poll(&mut self) -> bool {
        let latest = self
            .changes
            .as_ref()
            .and_then(|changes| changes.try_iter().last());
        match latest {
            Some(settings) if settings != self.settings => {
                self.settings = settings;
                true
            }
            _ => false,
        }
    }
}

fn read(connection: &Connection, namespace: &str, key: &str) -> Option<OwnedValue> {
    let reply = connection
        .call_method(
            Some(DESTINATION),
            PATH,
            Some(SETTINGS),
            "ReadOne",
            &(namespace, key),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

fn watch(
    connection: &Connection,
    mut settings: SystemSettings,
    sender: &Sender<SystemSettings>,
    waker: &EventLoopProxy<UserEvent>,
) -> zbus::Result<()> {
    let proxy = Proxy::new(connection, DESTINATION, PATH, SETTINGS)?;
    for message in proxy.receive_signal("SettingChanged")? {
        let (namespace, key, value): (String, String, OwnedValue) = message.body().deserialize()?;
        match (namespace.as_str(), key.as_str()) {
            (INTERFACE, TEXT_SCALE) => settings.text_scale = text_scale(value).unwrap_or(1.0),
            (APPEARANCE, COLOR_SCHEME) => settings.appearance = color_scheme(value),
            _ => continue,
        }
        if sender.send(settings).is_err() {
            break;
        }
        let _ = waker.send_event(None);
    }
    Ok(())
}

fn text_scale(value: OwnedValue) -> Option<f64> {
    f64::try_from(value)
        .ok()
        .filter(|scale| scale.is_finite())
        .map(|scale| scale.clamp(MIN_TEXT_SCALE, MAX_TEXT_SCALE))
}

fn color_scheme(value: OwnedValue) -> Option<Appearance> {
    match u32::try_from(value).ok()? {
        PREFER_DARK => Some(Appearance::Dark),
        PREFER_LIGHT => Some(Appearance::Light),
        _ => None,
    }
}
