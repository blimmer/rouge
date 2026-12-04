use crate::outline::digest;
use serde::{Serialize, Serializer};
use serde_json::to_string;
use std::fmt::{Display, Formatter, Result as FmtResult};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub step: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub output: String,
    #[serde(skip)]
    pub stable: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub changes: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub work: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "shots")]
    pub shots: Vec<(String, u64)>,
}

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

#[derive(Serialize)]
struct Shot<'a> {
    name: &'a str,
    digest: String,
}

fn hex(digest: u64) -> String {
    format!("{digest:016x}")
}

fn pairs<T: Serializer>(pairs: &[(&str, String)], to: T) -> Result<T::Ok, T::Error> {
    to.collect_map(pairs.iter().map(|(key, value)| (key, value)))
}

fn shots<T: Serializer>(shots: &[(String, u64)], to: T) -> Result<T::Ok, T::Error> {
    to.collect_seq(shots.iter().map(|(name, digest)| Shot {
        name,
        digest: hex(*digest),
    }))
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
            let work = Some(&entry.work).filter(|work| f.alternate() && !work.is_empty());
            let work = work.map(|work| format!("work: {work}"));
            let error = entry.error.as_ref().map(|error| format!("FAILED: {error}"));
            let parts = [
                Some(entry.output.clone()),
                Some(entry.changes.clone()),
                work,
                error,
            ];
            for part in parts.into_iter().flatten().filter(|part| !part.is_empty()) {
                for line in part.lines() {
                    writeln!(f, "   {line}")?;
                }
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
