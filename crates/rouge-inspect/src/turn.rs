use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt::{Display, Formatter, Result as FmtResult};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub step: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
    #[serde(skip)]
    pub stable: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub changes: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub work: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "write_shots",
        deserialize_with = "read_shots"
    )]
    pub shots: Vec<(String, u64)>,
}

impl Entry {
    pub fn details(&self, work: bool) -> impl Iterator<Item = String> + '_ {
        let work = Some(&self.work).filter(|spent| work && !spent.is_empty());
        let work = work.map(|spent| format!("work: {spent}"));
        let error = self.error.as_ref().map(|error| format!("FAILED: {error}"));
        let parts = [
            Some(self.output.clone()),
            Some(self.changes.clone()),
            work,
            error,
        ];
        let filled = parts.into_iter().flatten().filter(|part| !part.is_empty());
        filled.flat_map(|part| part.lines().map(str::to_owned).collect::<Vec<_>>())
    }
}

#[derive(Serialize, Deserialize)]
struct Shot {
    name: String,
    digest: String,
}

pub fn hex(digest: u64) -> String {
    format!("{digest:016x}")
}

fn write_shots<T: Serializer>(shots: &[(String, u64)], to: T) -> Result<T::Ok, T::Error> {
    to.collect_seq(shots.iter().map(|(name, digest)| Shot {
        name: name.clone(),
        digest: hex(*digest),
    }))
}

fn read_shots<'de, T: Deserializer<'de>>(from: T) -> Result<Vec<(String, u64)>, T::Error> {
    let shots = Vec::<Shot>::deserialize(from)?;
    let read = |shot: Shot| {
        let digest = u64::from_str_radix(&shot.digest, 16).map_err(T::Error::custom)?;
        Ok((shot.name, digest))
    };
    shots.into_iter().map(read).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Actor {
    User,
    Agent,
    App,
}

impl Display for Actor {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        f.write_str(match self {
            Actor::User => "user",
            Actor::Agent => "agent",
            Actor::App => "app",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub seq: u64,
    pub actor: Actor,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(flatten)]
    pub entry: Entry,
}

impl Display for Turn {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write!(f, "#{} [{}] {}", self.seq, self.actor, self.entry.step)?;
        let notes = self.notes.iter().map(|note| format!("! {note}"));
        for line in notes.chain(self.entry.details(f.alternate())) {
            write!(f, "\n  {line}")?;
        }
        Ok(())
    }
}
