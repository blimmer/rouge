use crate::{AttrSpec, Attrs, EditError};
use std::sync::Arc;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KindId(u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkId(u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AtomKindId(u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextModel {
    None,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Allowed {
    None,
    Any,
    Only(Vec<Arc<str>>),
}

impl Allowed {
    pub fn only<T: Into<Arc<str>>>(names: impl IntoIterator<Item = T>) -> Self {
        Self::Only(names.into_iter().map(Into::into).collect())
    }
}

#[derive(Clone, Debug)]
pub struct KindSpec {
    name: Arc<str>,
    text: TextModel,
    marks: Allowed,
    split_into: Option<Arc<str>>,
    attrs: Vec<AttrSpec>,
}

impl KindSpec {
    pub fn new(name: impl Into<Arc<str>>, text: TextModel) -> Self {
        Self {
            name: name.into(),
            text,
            marks: Allowed::Any,
            split_into: None,
            attrs: Vec::new(),
        }
    }

    pub fn marks(mut self, marks: Allowed) -> Self {
        self.marks = marks;
        self
    }

    pub fn split_into(mut self, kind: impl Into<Arc<str>>) -> Self {
        self.split_into = Some(kind.into());
        self
    }

    pub fn attr(mut self, spec: AttrSpec) -> Self {
        self.attrs.push(spec);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text_model(&self) -> TextModel {
        self.text
    }

    pub fn attrs(&self) -> &[AttrSpec] {
        &self.attrs
    }
}

#[derive(Clone, Debug)]
pub struct MarkSpec {
    name: Arc<str>,
    inclusive: bool,
    excludes: Allowed,
    attrs: Vec<AttrSpec>,
}

impl MarkSpec {
    pub fn new(name: impl Into<Arc<str>>) -> Self {
        Self {
            name: name.into(),
            inclusive: true,
            excludes: Allowed::None,
            attrs: Vec::new(),
        }
    }

    pub fn inclusive(mut self, inclusive: bool) -> Self {
        self.inclusive = inclusive;
        self
    }

    pub fn excludes(mut self, marks: Allowed) -> Self {
        self.excludes = marks;
        self
    }

    pub fn attr(mut self, spec: AttrSpec) -> Self {
        self.attrs.push(spec);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_inclusive(&self) -> bool {
        self.inclusive
    }

    pub fn attrs(&self) -> &[AttrSpec] {
        &self.attrs
    }
}

#[derive(Clone, Debug)]
pub struct AtomSpec {
    name: Arc<str>,
    attrs: Vec<AttrSpec>,
}

impl AtomSpec {
    pub fn new(name: impl Into<Arc<str>>) -> Self {
        Self {
            name: name.into(),
            attrs: Vec::new(),
        }
    }

    pub fn attr(mut self, spec: AttrSpec) -> Self {
        self.attrs.push(spec);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn attrs(&self) -> &[AttrSpec] {
        &self.attrs
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SchemaError {
    #[error("`{0}` is registered more than once")]
    Duplicate(Arc<str>),
    #[error("`{0}` is not registered")]
    Unknown(Arc<str>),
    #[error("a schema holds at most 65536 kinds, marks and atom kinds")]
    TooMany,
    #[error("a schema needs at least one block kind")]
    NoKinds,
}

#[derive(Debug)]
enum Members<T> {
    None,
    Any,
    Only(Vec<T>),
}

impl<T: PartialEq> Members<T> {
    fn contains(&self, member: &T) -> bool {
        match self {
            Self::None => false,
            Self::Any => true,
            Self::Only(members) => members.contains(member),
        }
    }
}

#[derive(Debug)]
struct Kind {
    spec: KindSpec,
    marks: Members<MarkId>,
    split_into: Option<KindId>,
}

#[derive(Debug)]
struct CompiledMark {
    spec: MarkSpec,
    excludes: Members<MarkId>,
}

#[derive(Debug)]
pub struct Schema {
    kinds: Vec<Kind>,
    marks: Vec<CompiledMark>,
    atoms: Vec<AtomSpec>,
}

impl Schema {
    pub fn builder() -> SchemaBuilder {
        SchemaBuilder {
            kinds: Vec::new(),
            marks: Vec::new(),
            atoms: Vec::new(),
        }
    }

    pub fn source() -> Arc<Self> {
        Arc::new(Self {
            kinds: vec![Kind {
                spec: KindSpec::new("code", TextModel::Text).marks(Allowed::None),
                marks: Members::None,
                split_into: None,
            }],
            marks: Vec::new(),
            atoms: Vec::new(),
        })
    }

    pub fn default_kind(&self) -> KindId {
        KindId(0)
    }

    pub fn kind(&self, id: KindId) -> Option<&KindSpec> {
        self.kinds.get(usize::from(id.0)).map(|kind| &kind.spec)
    }

    pub fn mark(&self, id: MarkId) -> Option<&MarkSpec> {
        self.marks.get(usize::from(id.0)).map(|mark| &mark.spec)
    }

    pub fn atom(&self, id: AtomKindId) -> Option<&AtomSpec> {
        self.atoms.get(usize::from(id.0))
    }

    pub fn kind_id(&self, name: &str) -> Option<KindId> {
        self.kinds
            .iter()
            .position(|kind| kind.spec.name() == name)
            .map(|index| KindId(index as u16))
    }

    pub fn mark_id(&self, name: &str) -> Option<MarkId> {
        self.marks
            .iter()
            .position(|mark| mark.spec.name() == name)
            .map(|index| MarkId(index as u16))
    }

    pub fn atom_id(&self, name: &str) -> Option<AtomKindId> {
        self.atoms
            .iter()
            .position(|atom| atom.name() == name)
            .map(|index| AtomKindId(index as u16))
    }

    pub fn split_target(&self, kind: KindId) -> KindId {
        self.kinds
            .get(usize::from(kind.0))
            .and_then(|k| k.split_into)
            .unwrap_or(kind)
    }

    pub fn default_attrs(&self, kind: KindId) -> Attrs {
        let mut attrs = Attrs::new();
        if let Some(spec) = self.kind(kind) {
            for attr in &spec.attrs {
                if let Some(default) = attr.default() {
                    attrs = attrs.with(attr.name(), default.clone());
                }
            }
        }
        attrs
    }

    pub(crate) fn text_model(&self, id: KindId) -> Result<TextModel, EditError> {
        self.kind(id)
            .map(KindSpec::text_model)
            .ok_or(EditError::InvalidStructure)
    }

    pub(crate) fn allows_mark(&self, kind: KindId, mark: MarkId) -> bool {
        self.mark(mark).is_some()
            && self
                .kinds
                .get(usize::from(kind.0))
                .is_some_and(|kind| kind.spec.text == TextModel::Text && kind.marks.contains(&mark))
    }

    pub(crate) fn mark_excludes(&self, mark: MarkId, other: MarkId) -> bool {
        if mark == other {
            return true;
        }
        self.marks
            .get(usize::from(mark.0))
            .is_some_and(|compiled| compiled.excludes.contains(&other))
    }

    pub(crate) fn check_kind_attrs(&self, kind: KindId, attrs: &Attrs) -> Result<(), EditError> {
        let spec = self.kind(kind).ok_or(EditError::InvalidStructure)?;
        check_attrs(&spec.attrs, attrs)
    }

    pub(crate) fn check_mark_attrs(&self, mark: MarkId, attrs: &Attrs) -> Result<(), EditError> {
        let spec = self.mark(mark).ok_or(EditError::InvalidStructure)?;
        check_attrs(&spec.attrs, attrs)
    }

    pub(crate) fn check_atom_attrs(
        &self,
        atom: AtomKindId,
        attrs: &Attrs,
    ) -> Result<(), EditError> {
        let spec = self.atom(atom).ok_or(EditError::InvalidStructure)?;
        check_attrs(&spec.attrs, attrs)
    }
}

fn check_attrs(specs: &[AttrSpec], attrs: &Attrs) -> Result<(), EditError> {
    if specs.is_empty() {
        return Ok(());
    }
    for (name, value) in attrs.iter() {
        if let Some(spec) = specs.iter().find(|s| s.name() == name)
            && spec.kind() != value.kind()
        {
            return Err(EditError::InvalidStructure);
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct SchemaBuilder {
    kinds: Vec<KindSpec>,
    marks: Vec<MarkSpec>,
    atoms: Vec<AtomSpec>,
}

impl SchemaBuilder {
    pub fn kind(&mut self, spec: KindSpec) -> KindId {
        self.kinds.push(spec);
        KindId((self.kinds.len() - 1) as u16)
    }

    pub fn mark(&mut self, spec: MarkSpec) -> MarkId {
        self.marks.push(spec);
        MarkId((self.marks.len() - 1) as u16)
    }

    pub fn atom(&mut self, spec: AtomSpec) -> AtomKindId {
        self.atoms.push(spec);
        AtomKindId((self.atoms.len() - 1) as u16)
    }

    pub fn build(self) -> Result<Arc<Schema>, SchemaError> {
        let limit = usize::from(u16::MAX) + 1;
        if self.kinds.len() > limit || self.marks.len() > limit || self.atoms.len() > limit {
            return Err(SchemaError::TooMany);
        }
        let kind_names: Vec<_> = self.kinds.iter().map(|kind| kind.name.clone()).collect();
        let mark_names: Vec<_> = self.marks.iter().map(|mark| mark.name.clone()).collect();
        let atom_names: Vec<_> = self.atoms.iter().map(|atom| atom.name.clone()).collect();
        unique(&kind_names)?;
        unique(&mark_names)?;
        unique(&atom_names)?;
        let kinds = self
            .kinds
            .into_iter()
            .map(|spec| {
                let split_into = spec
                    .split_into
                    .as_ref()
                    .map(|name| {
                        kind_names
                            .iter()
                            .position(|known| known == name)
                            .map(|index| KindId(index as u16))
                            .ok_or_else(|| SchemaError::Unknown(name.clone()))
                    })
                    .transpose()?;
                Ok(Kind {
                    marks: resolve(&spec.marks, &mark_names, MarkId)?,
                    split_into,
                    spec,
                })
            })
            .collect::<Result<_, SchemaError>>()?;
        let marks = self
            .marks
            .into_iter()
            .map(|spec| {
                let excludes = resolve(&spec.excludes, &mark_names, MarkId)?;
                Ok(CompiledMark { spec, excludes })
            })
            .collect::<Result<_, SchemaError>>()?;
        let kinds: Vec<Kind> = kinds;
        if kinds.is_empty() {
            return Err(SchemaError::NoKinds);
        }
        Ok(Arc::new(Schema {
            kinds,
            marks,
            atoms: self.atoms,
        }))
    }
}

fn unique(names: &[Arc<str>]) -> Result<(), SchemaError> {
    for (index, name) in names.iter().enumerate() {
        if names[..index].contains(name) {
            return Err(SchemaError::Duplicate(name.clone()));
        }
    }
    Ok(())
}

fn resolve<T>(
    allowed: &Allowed,
    names: &[Arc<str>],
    id: impl Fn(u16) -> T,
) -> Result<Members<T>, SchemaError> {
    Ok(match allowed {
        Allowed::None => Members::None,
        Allowed::Any => Members::Any,
        Allowed::Only(only) => Members::Only(
            only.iter()
                .map(|name| {
                    names
                        .iter()
                        .position(|known| known == name)
                        .map(|index| id(index as u16))
                        .ok_or_else(|| SchemaError::Unknown(name.clone()))
                })
                .collect::<Result<_, _>>()?,
        ),
    })
}
