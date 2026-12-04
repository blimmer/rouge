use crate::error::StoriesError;
use crate::stories::{Stories, slug};
use std::collections::HashMap;

const USAGE: &str = "\
usage: [--story <name>] [--list | --shots <dir> | --check]

With no action the workbench window opens, or with --story that one story fills the window.
  --list         print the id and the name of each story
  --shots <dir>  write a PNG of each story into <dir>, light and dark
  --check        build each story and run its checks";

impl Stories {
    pub fn run_with<T: Into<String>>(
        self,
        args: impl IntoIterator<Item = T>,
    ) -> Result<(), StoriesError> {
        let usage = |problem: String| StoriesError::Usage(format!("{problem}\n{USAGE}"));
        let mut args = args.into_iter().map(Into::into);
        let mut given = HashMap::new();
        while let Some(arg) = args.next() {
            let value = match arg.as_str() {
                "--list" | "--check" => String::new(),
                "--shots" | "--story" => args
                    .next()
                    .ok_or_else(|| usage(format!("{arg} needs a value")))?,
                "--help" | "-h" => return Err(StoriesError::Usage(USAGE.into())),
                _ => return Err(usage(format!("unknown argument {arg}"))),
            };
            given.insert(arg, value);
        }
        let story = given.get("--story");
        let stories = match story {
            Some(name) => self.only(name)?,
            None => self,
        };
        if let Some(dir) = given.get("--shots") {
            for shot in stories.shots(dir)? {
                println!("{shot}");
            }
        } else if given.contains_key("--check") {
            stories.check()?;
            println!("ok: {} stories", stories.names().count());
        } else if given.contains_key("--list") {
            for name in stories.names() {
                println!("{}\t{name}", slug(name));
            }
        } else {
            return stories.open(story.is_some());
        }
        Ok(())
    }
}
