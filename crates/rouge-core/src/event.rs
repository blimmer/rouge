use rouge_reactive::expect_context;
use rouge_render::{Point, Size};
use std::cell::Cell;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::path::PathBuf;
use std::str::FromStr;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyConvention {
    Apple,
    Standard,
}

impl Default for KeyConvention {
    fn default() -> Self {
        if cfg!(any(target_os = "macos", target_os = "ios")) {
            KeyConvention::Apple
        } else {
            KeyConvention::Standard
        }
    }
}

impl KeyConvention {
    pub fn resolve(self, modifiers: Modifiers) -> Modifiers {
        let physical = Modifiers {
            command: false,
            ..modifiers
        };
        match (modifiers.command, self) {
            (false, _) => physical,
            (true, KeyConvention::Apple) => physical.with(Modifiers::META),
            (true, KeyConvention::Standard) => physical.with(Modifiers::CTRL),
        }
    }

    pub fn command(self, modifiers: Modifiers) -> bool {
        let modifiers = self.resolve(modifiers);
        match self {
            KeyConvention::Apple => modifiers.meta,
            KeyConvention::Standard => modifiers.ctrl,
        }
    }

    pub fn word(self, modifiers: Modifiers) -> bool {
        let modifiers = self.resolve(modifiers);
        match self {
            KeyConvention::Apple => modifiers.alt,
            KeyConvention::Standard => modifiers.ctrl,
        }
    }
}

pub fn key_convention() -> KeyConvention {
    expect_context::<KeyConvention>()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
    Other(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[expect(clippy::struct_excessive_bools)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
    pub command: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers::new(false, false, false, false, false);
    pub const SHIFT: Modifiers = Modifiers::new(true, false, false, false, false);
    pub const CTRL: Modifiers = Modifiers::new(false, true, false, false, false);
    pub const ALT: Modifiers = Modifiers::new(false, false, true, false, false);
    pub const META: Modifiers = Modifiers::new(false, false, false, true, false);
    pub const COMMAND: Modifiers = Modifiers::new(false, false, false, false, true);

    #[expect(clippy::fn_params_excessive_bools)]
    const fn new(shift: bool, ctrl: bool, alt: bool, meta: bool, command: bool) -> Modifiers {
        Modifiers {
            shift,
            ctrl,
            alt,
            meta,
            command,
        }
    }

    pub const fn with(self, other: Modifiers) -> Modifiers {
        Modifiers::new(
            self.shift || other.shift,
            self.ctrl || other.ctrl,
            self.alt || other.alt,
            self.meta || other.meta,
            self.command || other.command,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Character(String),
    Enter,
    Tab,
    Space,
    Backspace,
    Delete,
    Escape,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    Other,
}

impl Key {
    pub fn character(text: &str) -> Key {
        match text {
            " " => Key::Space,
            "\n" | "\r" => Key::Enter,
            "\t" => Key::Tab,
            text => Key::Character(text.to_lowercase()),
        }
    }
}

#[derive(Debug)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
    pub text: Option<String>,
    pub repeat: bool,
    pub(crate) convention: KeyConvention,
    pub(crate) stopped: Cell<bool>,
}

impl KeyEvent {
    pub fn new(key: Key) -> Self {
        KeyEvent {
            key,
            modifiers: Modifiers::NONE,
            text: None,
            repeat: false,
            convention: KeyConvention::default(),
            stopped: Cell::new(false),
        }
    }

    pub fn convention(&self) -> KeyConvention {
        self.convention
    }

    pub fn command(&self) -> bool {
        self.convention.command(self.modifiers)
    }

    pub fn word(&self) -> bool {
        self.convention.word(self.modifiers)
    }

    pub(crate) fn with_convention(mut self, convention: KeyConvention) -> Self {
        self.convention = convention;
        self.modifiers = convention.resolve(self.modifiers);
        self
    }

    pub fn typed(text: &str) -> Self {
        KeyEvent::new(Key::character(text)).with_text(text)
    }

    pub fn with_modifiers(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn repeated(mut self) -> Self {
        self.repeat = true;
        self
    }

    pub fn stop_propagation(&self) {
        self.stopped.set(true);
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ChordError {
    #[error("key chord is empty")]
    Empty,
    #[error("unknown key `{0}` in key chord")]
    UnknownKey(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl Chord {
    pub fn parse(value: &str) -> Result<Self, ChordError> {
        value.parse()
    }

    pub fn display(&self, convention: KeyConvention) -> String {
        let mac = convention == KeyConvention::Apple;
        let modifiers = convention.resolve(self.modifiers);
        let mut parts = Vec::new();
        for (enabled, label) in [
            (modifiers.ctrl, if mac { "⌃" } else { "Ctrl" }),
            (modifiers.alt, if mac { "⌥" } else { "Alt" }),
            (modifiers.shift, if mac { "⇧" } else { "Shift" }),
            (modifiers.meta, if mac { "⌘" } else { "Super" }),
        ] {
            if enabled {
                parts.push(label.to_owned());
            }
        }
        parts.push(match &self.key {
            Key::Character(text) => text.to_uppercase(),
            Key::Enter => if mac { "↩" } else { "Enter" }.into(),
            Key::Tab => if mac { "⇥" } else { "Tab" }.into(),
            Key::Space => "Space".into(),
            Key::Backspace => if mac { "⌫" } else { "Backspace" }.into(),
            Key::Delete => if mac { "⌦" } else { "Delete" }.into(),
            Key::Escape => if mac { "⎋" } else { "Esc" }.into(),
            Key::ArrowLeft => "←".into(),
            Key::ArrowRight => "→".into(),
            Key::ArrowUp => "↑".into(),
            Key::ArrowDown => "↓".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "Page Up".into(),
            Key::PageDown => "Page Down".into(),
            Key::F(number) => format!("F{number}"),
            Key::Other => "?".into(),
        });
        parts.join(if mac { "" } else { "+" })
    }

    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        Chord { key, modifiers }
    }

    pub fn matches(&self, event: &KeyEvent) -> bool {
        let (wanted, held) = (
            event.convention.resolve(self.modifiers),
            event.convention.resolve(event.modifiers),
        );
        let typed = matches!(self.key, Key::Character(_));
        let shift = typed || wanted.shift == held.shift;
        let rest = |m: Modifiers| (m.ctrl, m.alt, m.meta);
        self.key == event.key && shift && rest(wanted) == rest(held)
    }
}

impl Display for Chord {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let Modifiers {
            ctrl,
            alt,
            shift,
            meta,
            command,
        } = self.modifiers;
        let held = [
            (command, "Cmd"),
            (ctrl, "Ctrl"),
            (alt, "Alt"),
            (shift, "Shift"),
            (meta, "Meta"),
        ];
        for (_, name) in held.into_iter().filter(|(held, _)| *held) {
            write!(f, "{name}-")?;
        }
        match &self.key {
            Key::Character(text) if text == "-" => Ok(()),
            Key::Character(text) => f.write_str(&text.to_uppercase()),
            Key::ArrowLeft => f.write_str("Left"),
            Key::ArrowRight => f.write_str("Right"),
            Key::ArrowUp => f.write_str("Up"),
            Key::ArrowDown => f.write_str("Down"),
            Key::F(number) => write!(f, "F{number}"),
            key => write!(f, "{key:?}"),
        }
    }
}

pub trait IntoChord {
    fn into_chord(self) -> Chord;
}

impl IntoChord for Chord {
    fn into_chord(self) -> Chord {
        self
    }
}

impl IntoChord for &str {
    #[track_caller]
    fn into_chord(self) -> Chord {
        Chord::parse(self).unwrap_or_else(|error| panic!("rouge: `{self}` is not a chord: {error}"))
    }
}

impl FromStr for Chord {
    type Err = ChordError;

    fn from_str(chord: &str) -> Result<Self, ChordError> {
        let mut modifiers = Modifiers::NONE;
        let mut key = None;
        for part in chord.split('-').map(str::trim) {
            let lower = part.to_lowercase();
            let named = match lower.as_str() {
                "cmd" | "command" | "secondary" => Err(Modifiers::COMMAND),
                "shift" => Err(Modifiers::SHIFT),
                "ctrl" | "control" => Err(Modifiers::CTRL),
                "alt" | "option" => Err(Modifiers::ALT),
                "meta" | "super" => Err(Modifiers::META),
                "enter" | "return" => Ok(Key::Enter),
                "tab" => Ok(Key::Tab),
                "space" => Ok(Key::Space),
                "backspace" => Ok(Key::Backspace),
                "delete" => Ok(Key::Delete),
                "escape" | "esc" => Ok(Key::Escape),
                "left" => Ok(Key::ArrowLeft),
                "right" => Ok(Key::ArrowRight),
                "up" => Ok(Key::ArrowUp),
                "down" => Ok(Key::ArrowDown),
                "home" => Ok(Key::Home),
                "end" => Ok(Key::End),
                "pageup" => Ok(Key::PageUp),
                "pagedown" => Ok(Key::PageDown),
                "" => Ok(Key::Character("-".into())),
                name => {
                    let function = name.strip_prefix('f').and_then(|n| n.parse().ok());
                    match function.filter(|n| (1..=24).contains(n)) {
                        Some(n) => Ok(Key::F(n)),
                        None if name.chars().count() == 1 => Ok(Key::Character(lower.clone())),
                        None => return Err(ChordError::UnknownKey(part.to_owned())),
                    }
                }
            };
            match named {
                Err(modifier) => modifiers = modifiers.with(modifier),
                Ok(named) => key = Some(named),
            }
        }
        key.map(|key| Chord { key, modifiers })
            .ok_or(ChordError::Empty)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusEvent {
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    Commit(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cursor {
    #[default]
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    NotAllowed,
    Crosshair,
    ResizeHorizontal,
    ResizeVertical,
}

#[derive(Debug)]
pub struct PointerEvent {
    pub position: Point,
    pub button: PointerButton,
    pub modifiers: Modifiers,
    pub click_count: u32,
    pub(crate) local: Cell<Point>,
    pub(crate) size: Cell<Size>,
    pub(crate) stopped: Cell<bool>,
    pub(crate) captured: Cell<bool>,
}

impl PointerEvent {
    pub(crate) fn new(position: Point, button: PointerButton) -> Self {
        PointerEvent {
            position,
            button,
            modifiers: Modifiers::NONE,
            click_count: 1,
            local: Cell::new(position),
            size: Cell::new(Size::ZERO),
            stopped: Cell::new(false),
            captured: Cell::new(false),
        }
    }

    pub fn local(&self) -> Point {
        self.local.get()
    }

    pub fn size(&self) -> Size {
        self.size.get()
    }

    pub fn capture(&self) {
        self.captured.set(true);
    }

    pub fn stop_propagation(&self) {
        self.stopped.set(true);
    }
}

#[derive(Debug)]
pub struct ScrollEvent {
    pub position: Point,
    pub delta: Point,
    pub(crate) stopped: Cell<bool>,
}

impl ScrollEvent {
    pub(crate) fn new(position: Point, delta: Point) -> Self {
        ScrollEvent {
            position,
            delta,
            stopped: Cell::new(false),
        }
    }

    pub fn stop_propagation(&self) {
        self.stopped.set(true);
    }
}

#[derive(Debug)]
pub struct PinchEvent {
    pub position: Point,
    pub scale: f32,
    pub(crate) stopped: Cell<bool>,
}

impl PinchEvent {
    pub(crate) fn new(position: Point, scale: f32) -> Self {
        PinchEvent {
            position,
            scale,
            stopped: Cell::new(false),
        }
    }

    pub fn stop_propagation(&self) {
        self.stopped.set(true);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TouchPhase {
    Start,
    Move,
    End,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileDropPhase {
    Hover,
    Leave,
    Drop,
}

#[derive(Debug)]
pub struct FileDropEvent {
    pub phase: FileDropPhase,
    pub position: Option<Point>,
    pub paths: Vec<PathBuf>,
    pub(crate) stopped: Cell<bool>,
}

impl FileDropEvent {
    pub(crate) fn new(phase: FileDropPhase, position: Option<Point>, paths: Vec<PathBuf>) -> Self {
        FileDropEvent {
            phase,
            position,
            paths,
            stopped: Cell::new(false),
        }
    }

    pub fn stop_propagation(&self) {
        self.stopped.set(true);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DragAxis {
    Horizontal,
    Vertical,
}

impl DragAxis {
    pub(crate) fn follows(self, travel: Point) -> bool {
        match self {
            DragAxis::Horizontal => travel.x.abs() >= travel.y.abs(),
            DragAxis::Vertical => travel.y.abs() >= travel.x.abs(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DragPhase {
    Start,
    Move,
    End,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragEvent {
    pub phase: DragPhase,
    pub position: Point,
    pub start: Point,
    pub local_start: Point,
    pub size: Size,
    pub delta: Point,
    pub translation: Point,
    pub velocity: Point,
}
