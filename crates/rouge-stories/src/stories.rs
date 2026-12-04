use crate::controls::Controls;
use crate::error::StoriesError;
use crate::frame::Frame;
use crate::workbench::Workbench;
use rouge::core::{AnyView, Palette, Size, UiPalette, View};
use rouge::persist::Storage;
#[cfg(not(target_arch = "wasm32"))]
use rouge::persist::app_storage;
use rouge::{App, WindowOptions};
use std::borrow::Cow;
use std::collections::HashSet;
#[cfg(not(target_arch = "wasm32"))]
use std::env::{args, var_os};
use std::rc::Rc;

const WORKBENCH: Size = Size::new(1280.0, 832.0);
const HEADLESS: Size = Size::new(800.0, 600.0);

pub(crate) type Wrap = Rc<dyn Fn(AnyView) -> AnyView>;

#[derive(Clone)]
pub(crate) struct Story {
    pub(crate) name: String,
    pub(crate) slug: String,
    pub(crate) build: Rc<dyn Fn(Controls) -> AnyView>,
    pub(crate) play: Option<String>,
}

impl Story {
    pub(crate) fn path(&self) -> (&str, &str) {
        self.name.rsplit_once('/').unwrap_or(("", &self.name))
    }
}

#[derive(Clone)]
pub struct Stories {
    pub(crate) title: String,
    pub(crate) list: Vec<Story>,
    pub(crate) fonts: Vec<Cow<'static, [u8]>>,
    pub(crate) palettes: (Palette, Palette),
    pub(crate) wrap: Option<Wrap>,
    pub(crate) storage: Option<Rc<dyn Storage>>,
    pub(crate) frame: Frame,
    pub(crate) touch: bool,
    pub(crate) dark: Option<bool>,
}

impl Default for Stories {
    fn default() -> Self {
        Stories {
            title: "Stories".into(),
            list: Vec::new(),
            fonts: Vec::new(),
            palettes: (
                UiPalette::for_dark(false).map(Into::into),
                UiPalette::for_dark(true).map(Into::into),
            ),
            wrap: None,
            storage: None,
            frame: Frame::default(),
            touch: false,
            dark: None,
        }
    }
}

impl Stories {
    pub fn new() -> Stories {
        Stories::default()
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn story<T: View>(
        mut self,
        name: impl Into<String>,
        build: impl Fn(Controls) -> T + 'static,
    ) -> Self {
        let name = name.into();
        self.list.push(Story {
            slug: slug(&name),
            name,
            build: Rc::new(move |controls| build(controls).into_any()),
            play: None,
        });
        self
    }

    pub fn play(mut self, script: impl Into<String>) -> Self {
        if let Some(story) = self.list.last_mut() {
            story.play = Some(script.into());
        }
        self
    }

    pub fn fonts<T: Into<Cow<'static, [u8]>>>(
        mut self,
        fonts: impl IntoIterator<Item = T>,
    ) -> Self {
        self.fonts.extend(fonts.into_iter().map(Into::into));
        self
    }

    pub fn palettes(mut self, light: UiPalette, dark: UiPalette) -> Self {
        self.palettes = (light.map(Into::into), dark.map(Into::into));
        self
    }

    pub fn wrap<T: View>(mut self, wrap: impl Fn(AnyView) -> T + 'static) -> Self {
        self.wrap = Some(Rc::new(move |story| wrap(story).into_any()));
        self
    }

    pub fn storage(mut self, storage: Rc<dyn Storage>) -> Self {
        self.storage = Some(storage);
        self
    }

    pub fn frame(mut self, frame: Frame) -> Self {
        self.frame = frame;
        self
    }

    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }

    pub fn dark(mut self, dark: bool) -> Self {
        self.dark = Some(dark);
        self
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|story| story.name.as_str())
    }

    pub fn only(mut self, name: &str) -> Result<Self, StoriesError> {
        let wanted = slug(name);
        let found = self.list.iter().find(|story| story.slug == wanted);
        let story = found.cloned().ok_or_else(|| StoriesError::UnknownStory {
            name: name.to_owned(),
            known: self.names().map(str::to_owned).collect(),
        })?;
        self.list = vec![story];
        Ok(self)
    }

    pub fn workbench(self) -> Workbench {
        Workbench::new(self, true)
    }

    pub fn solo(self, name: &str) -> Result<Workbench, StoriesError> {
        Ok(Workbench::new(self.only(name)?, false))
    }

    pub fn run(self) -> Result<(), StoriesError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.run_with(args().skip(1))
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.open(false)
        }
    }

    pub(crate) fn open(mut self, solo: bool) -> Result<(), StoriesError> {
        self.validate()?;
        #[cfg(not(target_arch = "wasm32"))]
        if self.storage.is_none() && var_os("ROUGE_SCRIPT").is_none() {
            self.storage = Some(app_storage(&format!("rouge-stories-{}", slug(&self.title))));
        }
        let size = if solo { self.window() } else { WORKBENCH };
        let options = WindowOptions::default()
            .title(self.title.clone())
            .size(size.width, size.height);
        let app = App::new().fonts(self.fonts.clone());
        Ok(app
            .window(options, move || Workbench::new(self, !solo))
            .run()?)
    }

    pub(crate) fn window(&self) -> Size {
        self.frame.size().unwrap_or(HEADLESS)
    }

    pub(crate) fn validate(&self) -> Result<(), StoriesError> {
        let mut seen = HashSet::new();
        let repeated = self.list.iter().find(|story| !seen.insert(&story.slug));
        repeated.map_or(Ok(()), |story| {
            Err(StoriesError::DuplicateStory(story.name.clone()))
        })
    }
}

pub(crate) fn slug(name: &str) -> String {
    let words = name
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase);
    words.collect::<Vec<String>>().join("-")
}
