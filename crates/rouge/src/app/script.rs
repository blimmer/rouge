use super::{App, AppError};
#[cfg(feature = "notifications")]
use crate::notification::{MemoryNotifier, provide_notifier};
use crate::platform::{default_menus, window_root};
use rouge_core::testing::{TestUiBuilder, Transcript};
use rouge_reactive::Runtime;
#[cfg(feature = "tokio-rt")]
use rouge_reactive::set_tokio;
use rouge_widgets::standalone_fonts;
use std::env::var_os;
use std::ffi::OsStr;
use std::fs::read_to_string as read_file;
use std::io::{read_to_string, stdin};
use std::mem::take;
use std::path::PathBuf;
#[cfg(feature = "notifications")]
use std::rc::Rc;

pub(crate) const SCRIPT: &str = "ROUGE_SCRIPT";
const SHOTS: &str = "ROUGE_SHOTS";
const FORMAT: &str = "ROUGE_SCRIPT_FORMAT";

impl App {
    pub fn run_script(
        mut self,
        script: &str,
        shots: Option<PathBuf>,
    ) -> Result<Transcript, AppError> {
        let _entered = Runtime::new().enter();
        #[cfg(feature = "tokio-rt")]
        if let Some(handle) = self.tokio.take() {
            set_tokio(handle);
        }
        let none = || AppError::Script("the app has no window".into());
        let (options, root) = take(&mut self.windows)
            .into_iter()
            .next()
            .ok_or_else(none)?;
        let bar = if self.menus.is_empty() {
            Vec::new()
        } else {
            default_menus(self.menus.clone())
        };
        let title = options.title;
        let mut ui = TestUiBuilder::default()
            .size(options.size.width, options.size.height)
            .system_fonts(false)
            .fonts(standalone_fonts())
            .fonts(take(&mut self.fonts))
            .menus(default_menus(take(&mut self.menus)))
            .warm(take(&mut self.warmup))
            .build(move || window_root(title, bar, false, root, provide_script_services));
        if let Some(shots) = shots {
            ui.shots_into(shots);
        }
        Ok(ui.run_script(script))
    }

    pub(super) fn run_script_at(self, path: &OsStr) -> Result<(), AppError> {
        let script = if path == "-" {
            read_to_string(stdin())
        } else {
            read_file(path)
        };
        let unread = |error| AppError::Script(format!("cannot read {}: {error}", path.display()));
        let transcript =
            self.run_script(&script.map_err(unread)?, var_os(SHOTS).map(PathBuf::from))?;
        if var_os(FORMAT).is_some_and(|format| format == "json") {
            println!("{}", transcript.to_json());
        } else {
            println!("{transcript}");
        }
        let failed = transcript.entries.iter().find_map(|entry| {
            let error = entry.error.as_ref()?;
            Some(AppError::Script(format!("`{}`: {error}", entry.step)))
        });
        failed.map_or(Ok(()), Err)
    }
}

fn provide_script_services() {
    #[cfg(feature = "notifications")]
    provide_notifier(Rc::new(MemoryNotifier::default()));
}
