use crate::outline::digest;
use rouge_inspect::{Entry, hex};
use serde::{Serialize, Serializer};
use serde_json::to_string;
use std::fmt::{Display, Formatter, Result as FmtResult};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transcript {
    pub environment: Vec<(&'static str, String)>,
    pub entries: Vec<Entry>,
    pub outline: String,
    pub skipped: usize,
}

#[derive(Serialize)]
struct Json<'a> {
    #[serde(serialize_with = "pairs")]
    environment: &'a [(&'static str, String)],
    steps: &'a [Entry],
    outline: &'a str,
    skipped: usize,
    passed: bool,
    structure: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pixels: Option<String>,
}

fn pairs<T: Serializer>(pairs: &[(&str, String)], to: T) -> Result<T::Ok, T::Error> {
    to.collect_map(pairs.iter().map(|(key, value)| (key, value)))
}

impl Transcript {
    pub fn passed(&self) -> bool {
        self.entries.iter().all(|entry| entry.error.is_none())
    }

    pub fn digest(&self) -> u64 {
        let stable = self.entries.iter().map(|entry| {
            let output = entry.stable.then_some(&entry.output);
            (&entry.step, output, &entry.error, &entry.changes)
        });
        digest(&(stable.collect::<Vec<_>>(), &self.outline))
    }

    pub fn pixel_digest(&self) -> Option<u64> {
        let shots: Vec<_> = self.entries.iter().flat_map(|entry| &entry.shots).collect();
        (!shots.is_empty()).then(|| digest(&shots))
    }

    pub fn to_json(&self) -> String {
        let json = Json {
            environment: &self.environment,
            steps: &self.entries,
            outline: &self.outline,
            skipped: self.skipped,
            passed: self.passed(),
            structure: hex(self.digest()),
            pixels: self.pixel_digest().map(hex),
        };
        to_string(&json).expect("a transcript is made of strings and numbers")
    }
}

impl Display for Transcript {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let environment: Vec<String> = self
            .environment
            .iter()
            .map(|(key, value)| format!("{key} {value}"))
            .collect();
        writeln!(f, "# {}", environment.join(", "))?;
        for (index, entry) in self.entries.iter().enumerate() {
            writeln!(f, "{}. {}", index + 1, entry.step)?;
            for line in entry.details(f.alternate()) {
                writeln!(f, "   {line}")?;
            }
        }
        if self.skipped > 0 {
            writeln!(f, "{} later steps were skipped", self.skipped)?;
        }
        let verdict = if self.passed() { "passed" } else { "FAILED" };
        write!(f, "{verdict}; structure {}", hex(self.digest()))?;
        if let Some(pixels) = self.pixel_digest() {
            write!(f, "; pixels {}", hex(pixels))?;
        }
        Ok(())
    }
}
