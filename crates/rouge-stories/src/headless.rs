use crate::error::StoriesError;
use crate::stories::{Stories, Story};
use crate::workbench::Workbench;
use rouge::core::InputKind;
use rouge::core::access::{Action, Role};
use rouge::core::testing::{Shot, TestUi};
use rouge::reactive::Runtime;
use rouge::widgets::testing::component_test;
use std::path::PathBuf;

const SETTLE: f64 = 1.0;

impl Stories {
    pub fn shots(&self, dir: impl Into<PathBuf>) -> Result<Vec<Shot>, StoriesError> {
        self.validate()?;
        let dir = dir.into();
        let mut shots = Vec::new();
        for story in &self.list {
            for dark in self.dark.map_or(vec![false, true], |dark| vec![dark]) {
                let _entered = Runtime::new().enter();
                let mut ui = self.ui(story, dark);
                ui.shots_into(dir.clone());
                let appearance = if dark { "dark" } else { "light" };
                shots.push(ui.shot(&format!("{}-{appearance}", story.slug))?);
            }
        }
        Ok(shots)
    }

    pub fn check(&self) -> Result<(), StoriesError> {
        self.validate()?;
        let mut failures = Vec::new();
        for story in &self.list {
            let _entered = Runtime::new().enter();
            let mut ui = self.ui(story, self.dark.unwrap_or(false));
            let mut problems = unnamed(&mut ui);
            let stale: Vec<String> = ui.stale_reads().iter().map(ToString::to_string).collect();
            if !stale.is_empty() {
                problems.push(format!(
                    "a signal read while a view was built will not update that view: {}",
                    stale.join(", ")
                ));
            }
            let transcript = ui.run_script(story.play.as_deref().unwrap_or_default());
            problems.extend(transcript.entries.iter().filter_map(|entry| {
                let error = entry.error.as_ref()?;
                Some(format!("the step `{}` failed: {error}", entry.step))
            }));
            let named = |problem| format!("{}: {problem}", story.name);
            failures.extend(problems.into_iter().map(named));
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(StoriesError::Failed(failures))
        }
    }

    fn ui(&self, story: &Story, dark: bool) -> TestUi {
        let size = self.window();
        let only = Stories {
            list: vec![story.clone()],
            ..self.clone()
        };
        let solo = Workbench::new(only.dark(dark), false);
        let input = if self.touch {
            InputKind::Touch
        } else {
            InputKind::Pointer
        };
        let mut ui = component_test()
            .size(size.width, size.height)
            .input(input)
            .fonts(self.fonts.iter().cloned())
            .build(move || solo);
        ui.run(SETTLE);
        ui
    }
}

fn unnamed(ui: &mut TestUi) -> Vec<String> {
    let nodes = ui.access_nodes().into_iter().filter(|node| {
        let acts = node.actions.contains(&Action::Click) || node.actions.contains(&Action::Focus);
        acts && (node.role == Role::Unknown || node.name.is_empty())
    });
    nodes
        .map(|node| {
            format!(
                "a control has no role or no name for assistive technology: {:?} {:?} at {}",
                node.role, node.name, node.bounds
            )
        })
        .collect()
}
