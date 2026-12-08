use super::Platform;
use super::apple::TransactionPresenter;
use super::native::clipboard::DesktopClipboard;
use super::native::{Handed, UserEvent, WinitInput, WinitPlatform, run};
use crate::app::{App, AppError};
use muda::accelerator::{Key as NativeKey, KeyAccelerator, Modifiers, NamedKey};
use muda::{
    Menu as NativeMenu, MenuEvent, MenuId, MenuItem as NativeItem, PredefinedMenuItem, Submenu,
};
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSImage, NSView};
use objc2_foundation::NSData;
use rouge_core::{Chord, Clipboard, Key, KeyConvention, Menu, MenuItem, Ui};
use rouge_render::{Color, Presenter};
use std::collections::HashMap;
#[cfg(feature = "persist")]
use std::env::home_dir;
#[cfg(feature = "open-url")]
use std::io::Error as IoError;
#[cfg(feature = "persist")]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use thiserror::Error;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use wgpu::Surface;
use winit::event::KeyEvent;
use winit::event_loop::EventLoopProxy;
use winit::keyboard::Key as WinitKey;
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Window};

#[derive(Debug, Error)]
pub enum Error {
    #[error("failed to create application menu: {0}")]
    Menu(#[from] muda::Error),
}

#[derive(Default)]
pub(crate) struct Options;

pub(crate) struct MacOs {
    menus: NativeMenus,
}

impl Platform for MacOs {
    type Options = Options;

    const MENU_BAR: bool = false;
    const WINDOW_MENU: bool = true;

    fn run(app: App, _options: Self::Options) -> Result<(), AppError> {
        run(app)
    }

    #[cfg(feature = "open-url")]
    fn open_url(url: &str) -> Result<(), IoError> {
        open::that(url)
    }

    #[cfg(feature = "persist")]
    fn default_config_dir(name: &str) -> Option<PathBuf> {
        home_dir().map(|home| home.join("Library/Application Support").join(name))
    }
}

impl WinitPlatform for MacOs {
    type Input = WinitInput;

    fn presenter(
        surface: &Surface<'static>,
        frames: Sender<Handed>,
        sync: bool,
        gutter: Option<Color>,
    ) -> Option<Box<dyn Presenter>> {
        let presenter = TransactionPresenter::new(surface, frames, sync, gutter);
        Some(Box::new(presenter))
    }

    fn new(menus: &[Menu], waker: &EventLoopProxy<UserEvent>) -> Result<Self, AppError> {
        let menus = NativeMenus::new(menus.to_vec(), waker.clone()).map_err(Error::Menu)?;
        Ok(MacOs { menus })
    }

    fn clipboard() -> impl Clipboard + 'static {
        DesktopClipboard::new()
    }

    #[allow(unsafe_code)]
    fn app_icon(png: &[u8]) -> Option<Icon> {
        let mtm = MainThreadMarker::new()?;
        let Some(image) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png)) else {
            Self::warn("invalid app icon");
            return None;
        };
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: AppKit requires a non-null image and the main thread.
        unsafe { app.setApplicationIconImage(Some(&image)) };
        None
    }

    fn key(event: &KeyEvent) -> WinitKey {
        event.key_without_modifiers()
    }

    fn menu_events(&mut self, ui: Option<&mut Ui>) -> bool {
        self.menus.dispatch(ui)
    }

    #[allow(unsafe_code)]
    fn claim_keyboard(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let Some(native) = view.window() else {
            return;
        };
        let held = native.firstResponder().is_some_and(|responder| {
            responder
                .downcast_ref::<NSView>()
                .is_some_and(|held| held != view && held.isDescendantOf(view))
        });
        if held {
            native.makeFirstResponder(Some(view));
        }
    }
}

struct NativeMenus {
    _menu: NativeMenu,
    actions: HashMap<MenuId, MenuItem>,
    quit: MenuId,
    events: UnboundedReceiver<MenuId>,
}

impl NativeMenus {
    fn new(menus: Vec<Menu>, proxy: EventLoopProxy<UserEvent>) -> Result<Self, muda::Error> {
        let menu = NativeMenu::new();
        let app = Submenu::new("Application", true);
        app.append(&PredefinedMenuItem::about(None, None))?;
        app.append(&PredefinedMenuItem::separator())?;
        app.append(&PredefinedMenuItem::hide(None))?;
        app.append(&PredefinedMenuItem::hide_others(None))?;
        app.append(&PredefinedMenuItem::show_all(None))?;
        app.append(&PredefinedMenuItem::separator())?;
        let quit = NativeItem::new(
            "Quit",
            true,
            Some("Super+Q".parse().expect("valid shortcut")),
        );
        app.append(&quit)?;
        menu.append(&app)?;
        let mut actions = HashMap::new();
        for submenu in menus {
            menu.append(&build_menu(submenu, &mut actions)?)?;
        }
        menu.init_for_nsapp();
        let (sender, events) = unbounded_channel();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = sender.send(event.id);
            let _ = proxy.send_event(None);
        })));
        Ok(Self {
            _menu: menu,
            actions,
            quit: quit.id().clone(),
            events,
        })
    }

    fn dispatch(&mut self, mut ui: Option<&mut Ui>) -> bool {
        let mut quit = false;
        while let Ok(id) = self.events.try_recv() {
            if id == self.quit {
                quit = true;
            }
            if let (Some(item), Some(ui)) = (self.actions.get(&id), ui.as_deref_mut()) {
                item.dispatch(ui);
            }
        }
        quit
    }
}

fn build_menu(menu: Menu, actions: &mut HashMap<MenuId, MenuItem>) -> Result<Submenu, muda::Error> {
    let native = Submenu::new(menu.title, true);
    for item in menu.items {
        match &item {
            MenuItem::Separator => native.append(&PredefinedMenuItem::separator())?,
            MenuItem::Label(title) => native.append(&NativeItem::new(title, false, None))?,
            MenuItem::Submenu(menu) => native.append(&build_menu(menu.clone(), actions)?)?,
            MenuItem::Item {
                title, shortcut, ..
            } => {
                let action = NativeItem::new(title, true, None);
                action.set_key_accelerator(shortcut.as_ref().and_then(accelerator))?;
                native.append(&action)?;
                actions.insert(action.id().clone(), item);
            }
        }
    }
    Ok(native)
}

fn accelerator(chord: &Chord) -> Option<KeyAccelerator> {
    let held = KeyConvention::Apple.resolve(chord.modifiers);
    let mut modifiers = Modifiers::empty();
    if held.ctrl {
        modifiers |= Modifiers::CONTROL;
    }
    if held.meta {
        modifiers |= Modifiers::META;
    }
    if held.alt {
        modifiers |= Modifiers::ALT;
    }
    if held.shift {
        modifiers |= Modifiers::SHIFT;
    }
    let named = match &chord.key {
        Key::Character(text) => return Some(character(modifiers, text.clone())),
        Key::Space => return Some(character(modifiers, " ".into())),
        Key::Other => return None,
        Key::Enter => NamedKey::Enter,
        Key::Tab => NamedKey::Tab,
        Key::Backspace => NamedKey::Backspace,
        Key::Delete => NamedKey::Delete,
        Key::Escape => NamedKey::Escape,
        Key::ArrowLeft => NamedKey::ArrowLeft,
        Key::ArrowRight => NamedKey::ArrowRight,
        Key::ArrowUp => NamedKey::ArrowUp,
        Key::ArrowDown => NamedKey::ArrowDown,
        Key::Home => NamedKey::Home,
        Key::End => NamedKey::End,
        Key::PageUp => NamedKey::PageUp,
        Key::PageDown => NamedKey::PageDown,
        Key::F(n) => format!("F{n}").parse().ok()?,
    };
    Some(KeyAccelerator::new(modifiers, NativeKey::Named(named)))
}

fn character(modifiers: Modifiers, text: String) -> KeyAccelerator {
    KeyAccelerator::new(modifiers, NativeKey::Character(text))
}
