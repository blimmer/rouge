mod support;

use rouge_editor::{Allowed, AtomSpec, KindSpec, MarkSpec, Schema, SchemaError, TextModel};
use support::{Kinds, TestResult};

#[test]
fn registered_kinds_marks_and_atoms_resolve_by_name_and_identity() -> TestResult {
    let kinds = Kinds::new()?;
    let schema = &kinds.schema;
    assert_eq!(schema.kind_id("heading"), Some(kinds.heading));
    assert_eq!(schema.kind_id("missing"), None);
    assert_eq!(schema.mark_id("link"), Some(kinds.link));
    assert_eq!(schema.atom_id("mention"), Some(kinds.mention));
    let code = schema.kind(kinds.code).ok_or("code kind")?;
    assert_eq!(code.name(), "code");
    assert_eq!(code.text_model(), TextModel::Text);
    assert_eq!(schema.split_target(kinds.heading), kinds.paragraph);
    assert_eq!(schema.split_target(kinds.paragraph), kinds.paragraph);
    assert!(schema.mark(kinds.bold).ok_or("bold mark")?.is_inclusive());
    assert!(!schema.mark(kinds.link).ok_or("link mark")?.is_inclusive());
    assert_eq!(schema.default_kind(), kinds.paragraph);
    let source = Schema::source();
    assert_eq!(
        source
            .kind_id("code")
            .and_then(|id| source.kind(id))
            .map(KindSpec::text_model),
        Some(TextModel::Text)
    );
    Ok(())
}

#[test]
fn builders_reject_duplicate_and_unknown_names() {
    let mut duplicate = Schema::builder();
    duplicate.kind(KindSpec::new("paragraph", TextModel::Text));
    duplicate.kind(KindSpec::new("paragraph", TextModel::Text));
    assert_eq!(
        duplicate.build().err(),
        Some(SchemaError::Duplicate("paragraph".into()))
    );

    let mut marks = Schema::builder();
    marks.mark(MarkSpec::new("bold"));
    marks.mark(MarkSpec::new("bold"));
    assert_eq!(
        marks.build().err(),
        Some(SchemaError::Duplicate("bold".into()))
    );

    let mut atoms = Schema::builder();
    atoms.atom(AtomSpec::new("mention"));
    atoms.atom(AtomSpec::new("mention"));
    assert_eq!(
        atoms.build().err(),
        Some(SchemaError::Duplicate("mention".into()))
    );

    let mut mark = Schema::builder();
    mark.kind(KindSpec::new("paragraph", TextModel::Text).marks(Allowed::only(["bold"])));
    assert_eq!(
        mark.build().err(),
        Some(SchemaError::Unknown("bold".into()))
    );

    let mut excludes = Schema::builder();
    excludes.mark(MarkSpec::new("code").excludes(Allowed::only(["ghost"])));
    assert_eq!(
        excludes.build().err(),
        Some(SchemaError::Unknown("ghost".into()))
    );

    let mut split_target = Schema::builder();
    split_target.kind(KindSpec::new("heading", TextModel::Text).split_into("missing"));
    assert_eq!(
        split_target.build().err(),
        Some(SchemaError::Unknown("missing".into()))
    );

    let mut empty = Schema::builder();
    empty.mark(MarkSpec::new("bold"));
    assert_eq!(empty.build().err(), Some(SchemaError::NoKinds));
}
