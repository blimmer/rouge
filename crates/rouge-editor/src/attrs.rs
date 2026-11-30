use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttrKind {
    Bool,
    Int,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttrValue {
    Bool(bool),
    Int(i64),
    Text(Arc<str>),
}

impl AttrValue {
    pub fn kind(&self) -> AttrKind {
        match self {
            Self::Bool(_) => AttrKind::Bool,
            Self::Int(_) => AttrKind::Int,
            Self::Text(_) => AttrKind::Text,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value),
            _ => None,
        }
    }
}

impl From<bool> for AttrValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for AttrValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<&str> for AttrValue {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}

impl From<String> for AttrValue {
    fn from(value: String) -> Self {
        Self::Text(value.into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrSpec {
    name: Arc<str>,
    kind: AttrKind,
    default: Option<AttrValue>,
}

impl AttrSpec {
    pub fn new(name: impl Into<Arc<str>>, kind: AttrKind) -> Self {
        Self {
            name: name.into(),
            kind,
            default: None,
        }
    }

    pub fn default_value(mut self, value: impl Into<AttrValue>) -> Self {
        let value = value.into();
        self.kind = value.kind();
        self.default = Some(value);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn kind(&self) -> AttrKind {
        self.kind
    }

    pub fn default(&self) -> Option<&AttrValue> {
        self.default.as_ref()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Attrs(Arc<[(Arc<str>, AttrValue)]>);

impl Attrs {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn from_sorted(entries: Vec<(Arc<str>, AttrValue)>) -> Self {
        Self(entries.into())
    }

    pub fn with(self, name: impl Into<Arc<str>>, value: impl Into<AttrValue>) -> Self {
        let name = name.into();
        let mut entries = self.0.to_vec();
        let entry = (name.clone(), value.into());
        match entries.binary_search_by(|(existing, _)| existing.cmp(&name)) {
            Ok(index) => entries[index] = entry,
            Err(index) => entries.insert(index, entry),
        }
        Self(entries.into())
    }

    pub fn without(self, name: &str) -> Self {
        if self.get(name).is_none() {
            return self;
        }
        Self(
            self.0
                .iter()
                .filter(|(existing, _)| &**existing != name)
                .cloned()
                .collect(),
        )
    }

    pub fn get(&self, name: &str) -> Option<&AttrValue> {
        self.0
            .binary_search_by(|(existing, _)| (**existing).cmp(name))
            .ok()
            .map(|index| &self.0[index].1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &AttrValue)> {
        self.0.iter().map(|(name, value)| (&**name, value))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
