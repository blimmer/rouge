use rouge_inspect::{Actor, Command, Reply, Request};
use serde_json::{Error, from_str, to_string};

#[test]
fn a_request_is_one_flat_object_named_by_its_command_and_survives_the_wire() -> Result<(), Error> {
    let steps = vec!["click add".to_owned()];
    let at = Some(45);
    let commands = [
        Command::Do {
            steps: steps.clone(),
            at,
            user: false,
        },
        Command::Do {
            steps,
            at: None,
            user: true,
        },
        Command::Turns {
            since: 4,
            last: None,
        },
        Command::Wait {
            quiet: 1.5,
            timeout: None,
            actor: Some(Actor::User),
        },
        Command::Pick { timeout: 30.0 },
        Command::Windows,
    ];
    let requests = commands.map(|command| Request {
        id: 3,
        window: None,
        command,
    });
    assert_eq!(
        to_string(&requests[0])?,
        r#"{"id":3,"command":"do","steps":["click add"],"at":45}"#
    );
    for request in requests {
        assert_eq!(from_str::<Request>(&to_string(&request)?)?, request);
    }
    Ok(())
}

#[test]
fn a_reply_leaves_out_what_is_empty() -> Result<(), Error> {
    let reply = Reply {
        id: 2,
        seq: 9,
        ..Reply::default()
    };
    assert_eq!(to_string(&reply)?, r#"{"id":2,"seq":9}"#);
    assert_eq!(from_str::<Reply>(r#"{"id":2,"seq":9}"#)?, reply);
    Ok(())
}
