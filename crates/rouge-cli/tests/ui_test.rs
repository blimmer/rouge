use rouge_inspect::{Actor, Command as Asked, Entry, Reply, Request, Turn};
use serde_json::{from_str, to_string};
use std::error::Error;
use std::fs::create_dir;
use std::io::Error as IoError;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Command, Output};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::spawn;
use tempfile::{TempDir, tempdir};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn do_sends_the_steps_and_prints_every_turn_of_the_reply() -> TestResult {
    let reply = Reply {
        seq: 6,
        turns: vec![
            turn(5, Actor::User, "click cancel", "- dialog#confirm", None),
            turn(
                6,
                Actor::Agent,
                "click add",
                "~ text#count \"Count: 1\"",
                None,
            ),
        ],
        ..Reply::default()
    };
    let app = FakeAppBuilder::default().reply(reply).build()?;
    let output = app.rouge(&["ui", "do", "click add; type \"a;b\"", "idle"])?;
    assert_eq!(
        String::from_utf8(output.stdout)?,
        "#5 [user] click cancel\n  - dialog#confirm\n#6 [agent] click add\n  ~ text#count \"Count: \
         1\"\n"
    );
    assert!(output.status.success());
    let steps = ["click add", "type \"a;b\"", "idle"]
        .map(str::to_owned)
        .to_vec();
    let (at, user) = (None, false);
    assert_eq!(app.asked()?, Asked::Do { steps, at, user });
    Ok(())
}

#[test]
fn do_as_user_asks_the_app_to_lift_the_steps_into_user_turns() -> TestResult {
    let reply = Reply {
        seq: 1,
        turns: vec![turn(1, Actor::User, "scroll list 0 -80", "~ list", None)],
        ..Reply::default()
    };
    let app = FakeAppBuilder::default().reply(reply).build()?;
    let output = app.rouge(&[
        "ui",
        "do",
        "--as-user",
        "scroll list 0 -40; scroll list 0 -40",
    ])?;
    assert_eq!(
        String::from_utf8(output.stdout)?,
        "#1 [user] scroll list 0 -80\n  ~ list\n"
    );
    assert!(output.status.success());
    let steps = ["scroll list 0 -40", "scroll list 0 -40"]
        .map(str::to_owned)
        .to_vec();
    let (at, user) = (None, true);
    assert_eq!(app.asked()?, Asked::Do { steps, at, user });
    Ok(())
}

#[test]
fn a_failed_step_and_a_refused_request_both_exit_with_an_error() -> TestResult {
    let mut failed = turn(2, Actor::Agent, "click nope", "", Some("no element"));
    failed.notes.push("1 later step was skipped".to_owned());
    let failed = Reply {
        seq: 2,
        turns: vec![failed],
        ..Reply::default()
    };
    let stale = Reply {
        seq: 3,
        error: Some("stale: the journal is at #3, not #1".to_owned()),
        ..Reply::default()
    };
    let app = (FakeAppBuilder::default().reply(failed).reply(stale)).build()?;
    let output = app.rouge(&["ui", "do", "click nope; click add"])?;
    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout)?,
        "#2 [agent] click nope\n  ! 1 later step was skipped\n  FAILED: no element\n"
    );
    let output = app.rouge(&["ui", "do", "--at", "1", "click add"])?;
    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8(output.stderr)?,
        "rouge: stale: the journal is at #3, not #1\n"
    );
    app.asked()?;
    let guarded = Asked::Do {
        steps: vec!["click add".to_owned()],
        at: Some(1),
        user: false,
    };
    assert_eq!(app.asked()?, guarded);
    Ok(())
}

#[test]
fn wait_and_pick_each_ask_once_and_let_the_app_answer_when_it_is_time() -> TestResult {
    let app = FakeAppBuilder::default().build()?;
    app.rouge(&["ui", "wait", "--quiet", "2", "--timeout", "9"])?;
    let waited = Asked::Wait {
        quiet: 2.0,
        timeout: Some(9.0),
        actor: Some(Actor::User),
    };
    assert_eq!(app.asked()?, waited);
    app.rouge(&["ui", "pick", "--timeout", "5"])?;
    assert_eq!(app.asked()?, Asked::Pick { timeout: 5.0 });
    Ok(())
}

#[test]
fn export_prints_the_steps_that_can_be_played_again() -> TestResult {
    let reply = Reply {
        seq: 5,
        turns: vec![
            turn(1, Actor::User, "click add", "", None),
            turn(2, Actor::App, "async", "+ toast", None),
            turn(3, Actor::User, "pick add", "", None),
            turn(4, Actor::Agent, "click nope", "", Some("no element")),
            turn(5, Actor::User, "type \"milk\"", "", None),
        ],
        ..Reply::default()
    };
    let app = FakeAppBuilder::default().reply(reply).build()?;
    let output = app.rouge(&["ui", "export", "--since", "0"])?;
    assert_eq!(
        String::from_utf8(output.stdout)?,
        "click add\ntype \"milk\"\n"
    );
    Ok(())
}

#[test]
fn json_prints_the_reply_as_one_line() -> TestResult {
    let reply = Reply {
        seq: 4,
        turns: vec![turn(4, Actor::Agent, "idle", "", None)],
        ..Reply::default()
    };
    let app = FakeAppBuilder::default().reply(reply.clone()).build()?;
    let output = app.rouge(&["ui", "--json", "do", "idle"])?;
    let printed: Reply = from_str(&String::from_utf8(output.stdout)?)?;
    assert_eq!(printed.turns, reply.turns);
    Ok(())
}

#[test]
fn with_no_app_running_it_says_how_to_get_one() -> TestResult {
    let dir = tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_rouge"))
        .args(["ui", "history"])
        .env("XDG_RUNTIME_DIR", dir.path())
        .output()?;
    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8(output.stderr)?,
        "rouge: no Rouge app is listening; run one built with the `devtools` feature\n"
    );
    Ok(())
}

fn turn(seq: u64, actor: Actor, step: &str, changes: &str, error: Option<&str>) -> Turn {
    Turn {
        seq,
        actor,
        notes: Vec::new(),
        entry: Entry {
            step: step.to_owned(),
            changes: changes.to_owned(),
            error: error.map(str::to_owned),
            ..Entry::default()
        },
    }
}

#[derive(Default)]
struct FakeAppBuilder {
    replies: Vec<Reply>,
}

impl FakeAppBuilder {
    fn reply(mut self, reply: Reply) -> Self {
        self.replies.push(reply);
        self
    }

    fn build(self) -> Result<FakeApp, IoError> {
        let dir = tempdir()?;
        create_dir(dir.path().join("rouge"))?;
        let listener = UnixListener::bind(dir.path().join("rouge/counter-7.sock"))?;
        let (asked, requests) = channel();
        spawn(move || serve(&listener, self.replies, &asked));
        Ok(FakeApp { dir, requests })
    }
}

fn serve(listener: &UnixListener, replies: Vec<Reply>, asked: &Sender<Asked>) {
    let mut replies = replies.into_iter();
    for stream in listener.incoming().flatten() {
        let Ok(mut writer) = stream.try_clone() else {
            return;
        };
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let Ok(request) = from_str::<Request>(&line) else {
                return;
            };
            let reply = Reply {
                id: request.id,
                ..replies.next().unwrap_or_default()
            };
            let sent = to_string(&reply).map(|line| writeln!(writer, "{line}"));
            if sent.is_err() || asked.send(request.command).is_err() {
                return;
            }
        }
    }
}

struct FakeApp {
    dir: TempDir,
    requests: Receiver<Asked>,
}

impl FakeApp {
    fn rouge(&self, args: &[&str]) -> Result<Output, IoError> {
        Command::new(env!("CARGO_BIN_EXE_rouge"))
            .args(args)
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .output()
    }

    fn asked(&self) -> Result<Asked, Box<dyn Error>> {
        Ok(self.requests.recv()?)
    }
}
