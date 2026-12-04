use rouge_inspect::{Actor, Entry, Turn};
use serde_json::{Error, from_str, to_string};

#[test]
fn a_turn_prints_its_number_its_actor_its_step_and_then_what_happened() {
    let turn = Turn {
        seq: 42,
        actor: Actor::User,
        notes: vec!["stale read (src/todo.rs:88)".to_owned()],
        entry: Entry {
            step: "click clear".to_owned(),
            output: "ok".to_owned(),
            changes: "~ text#left \"0 left\"\n- row#2".to_owned(),
            work: "layouts 1".to_owned(),
            error: Some("it broke".to_owned()),
            ..Entry::default()
        },
    };
    assert_eq!(
        turn.to_string(),
        "#42 [user] click clear\n  ! stale read (src/todo.rs:88)\n  ok\n  ~ text#left \"0 left\"\n  \
         - row#2\n  FAILED: it broke"
    );
    assert!(format!("{turn:#}").contains("\n  work: layouts 1\n"));
}

#[test]
fn a_turn_is_one_small_object_that_survives_the_wire_with_its_shots() -> Result<(), Error> {
    let mut turn = Turn {
        seq: 7,
        actor: Actor::App,
        notes: Vec::new(),
        entry: Entry {
            step: "async".to_owned(),
            ..Entry::default()
        },
    };
    assert_eq!(
        to_string(&turn)?,
        r#"{"seq":7,"actor":"app","step":"async"}"#
    );
    turn.entry.shots.push(("after".to_owned(), 0xfeed));
    let line = to_string(&turn)?;
    assert!(line.contains(r#""shots":[{"name":"after","digest":"000000000000feed"}]"#));
    assert_eq!(from_str::<Turn>(&line)?, turn);
    Ok(())
}
