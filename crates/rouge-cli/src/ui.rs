use clap::{Args, Subcommand};
use rouge_inspect::{Actor, Client, ClientError, Command, Endpoint, endpoints};
use serde_json::to_string;
use std::io::{BufRead, Error as IoError, IsTerminal, Write, stdin, stdout};
use std::mem::take;
use std::process::ExitCode;
use thiserror::Error;

const QUIET: f64 = 1.5;
const WAIT: f64 = 120.0;
const HISTORY: usize = 20;
const PICKED: &str = "pick ";

#[derive(Args)]
pub(crate) struct Ui {
    #[arg(
        long,
        global = true,
        env = "ROUGE_APP",
        help = "The app to talk to, by name or name-pid, when more than one is running"
    )]
    app: Option<String>,
    #[arg(long, global = true, help = "The window to use, as numbered by `ls`")]
    window: Option<u64>,
    #[arg(long, global = true, help = "Print each reply as one line of JSON")]
    json: bool,
    #[arg(long, global = true, help = "Show the work each turn cost")]
    work: bool,
    #[command(subcommand)]
    verb: Verb,
}

#[derive(Subcommand)]
enum Verb {
    #[command(about = "List the running apps and their windows")]
    Ls,
    #[command(about = "Run steps and print what each one changed")]
    Do {
        #[arg(
            required = true,
            help = "Steps, separated by `;` or new lines; `-` reads them from stdin"
        )]
        steps: Vec<String>,
        #[arg(
            long,
            help = "Run only if the journal is still at this turn, so nothing happened unseen"
        )]
        at: Option<u64>,
        #[arg(
            long,
            help = "Act as the user: input is lifted into user turns and steps do not wait for calm"
        )]
        as_user: bool,
    },
    #[command(about = "Print past turns: the last 20, the last N, or all after --since")]
    History {
        #[arg(help = "How many turns to print")]
        last: Option<usize>,
        #[arg(long, help = "Print the turns after this one")]
        since: Option<u64>,
    },
    #[command(about = "Block until the user has acted and then paused, then print the turns")]
    Wait {
        #[arg(long, default_value_t = QUIET, help = "Seconds of calm that end the wait")]
        quiet: f64,
        #[arg(long, default_value_t = WAIT, help = "Seconds to wait at most")]
        timeout: f64,
    },
    #[command(about = "Print turns as they happen, until interrupted")]
    Watch,
    #[command(about = "Ask the user to click an element, and print what it is")]
    Pick {
        #[arg(long, default_value_t = WAIT, help = "Seconds to wait at most")]
        timeout: f64,
    },
    #[command(about = "Read steps from stdin and run each as it arrives")]
    Repl,
    #[command(about = "Print the steps of past turns as a script for ROUGE_SCRIPT or a test")]
    Export {
        #[arg(long, default_value_t = 0, help = "Start after this turn")]
        since: u64,
    },
}

#[derive(Debug, Error)]
enum UiError {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("{0}")]
    Refused(String),
    #[error("a step failed")]
    Failed,
}

struct Link {
    client: Client,
    window: Option<u64>,
    json: bool,
    work: bool,
}

impl Link {
    fn call(&mut self, command: Command) -> Result<(), UiError> {
        let reply = self.client.call(self.window, command)?;
        if self.json {
            println!("{}", to_string(&reply).map_err(ClientError::from)?);
        } else {
            for turn in &reply.turns {
                if self.work {
                    println!("{turn:#}");
                } else {
                    println!("{turn}");
                }
            }
            if !reply.output.is_empty() {
                println!("{}", reply.output);
            }
        }
        stdout().flush()?;
        let failed = (reply.turns.iter())
            .any(|turn| turn.actor == Actor::Agent && turn.entry.error.is_some());
        match reply.error {
            Some(error) => Err(UiError::Refused(error)),
            None if failed => Err(UiError::Failed),
            None => Ok(()),
        }
    }
}

impl Ui {
    pub(crate) fn run(self) -> ExitCode {
        match self.act() {
            Ok(()) => ExitCode::SUCCESS,
            Err(UiError::Failed) => ExitCode::FAILURE,
            Err(error) => {
                eprintln!("rouge: {error}");
                ExitCode::FAILURE
            }
        }
    }

    fn act(self) -> Result<(), UiError> {
        if let Verb::Ls = self.verb {
            for endpoint in endpoints()? {
                let reply = Client::connect(&endpoint)?.call(None, Command::Windows)?;
                println!("{}", endpoint.name());
                for line in reply.output.lines() {
                    println!("  {line}");
                }
            }
            return Ok(());
        }
        let mut link = Link {
            client: Client::connect(&Endpoint::pick(self.app.as_deref())?)?,
            window: self.window,
            json: self.json,
            work: self.work,
        };
        let at = None;
        match self.verb {
            Verb::Ls => Ok(()),
            Verb::Do { steps, at, as_user } => {
                let steps = if steps == ["-"] {
                    stdin().lock().lines().collect::<Result<Vec<_>, _>>()?
                } else {
                    steps
                };
                let steps = steps.iter().flat_map(|step| split(step)).collect();
                link.call(Command::Do {
                    steps,
                    at,
                    user: as_user,
                })
            }
            Verb::History { last, since } => {
                let last = last.or(since.is_none().then_some(HISTORY));
                let since = since.unwrap_or(0);
                link.call(Command::Turns { since, last })
            }
            Verb::Wait { quiet, timeout } => link.call(Command::Wait {
                quiet,
                timeout: Some(timeout),
                actor: Some(Actor::User),
            }),
            Verb::Watch => loop {
                link.call(Command::Wait {
                    quiet: 0.0,
                    timeout: None,
                    actor: None,
                })?;
            },
            Verb::Pick { timeout } => link.call(Command::Pick { timeout }),
            Verb::Repl => {
                let prompts = stdin().is_terminal();
                let prompt = || {
                    if prompts {
                        print!("> ");
                    }
                    stdout().flush()
                };
                prompt()?;
                for line in stdin().lock().lines() {
                    let steps = split(&line?);
                    if !steps.is_empty() {
                        let user = false;
                        match link.call(Command::Do { steps, at, user }) {
                            Ok(()) | Err(UiError::Failed) => {}
                            Err(UiError::Refused(error)) => eprintln!("rouge: {error}"),
                            Err(error) => return Err(error),
                        }
                    }
                    prompt()?;
                }
                Ok(())
            }
            Verb::Export { since } => {
                let ask = Command::Turns { since, last: None };
                let reply = link.client.call(link.window, ask)?;
                let acted = reply.turns.iter().filter(|turn| {
                    turn.actor != Actor::App
                        && turn.entry.error.is_none()
                        && !turn.entry.step.starts_with(PICKED)
                });
                for turn in acted {
                    println!("{}", turn.entry.step);
                }
                Ok(())
            }
        }
    }
}

fn split(steps: &str) -> Vec<String> {
    let (mut found, mut step) = (Vec::new(), String::new());
    let (mut quoted, mut escaped) = (false, false);
    for character in steps.chars() {
        if !quoted && matches!(character, ';' | '\n') {
            found.push(take(&mut step));
            continue;
        }
        quoted ^= character == '"' && !escaped;
        escaped = quoted && character == '\\' && !escaped;
        step.push(character);
    }
    found.push(step);
    let kept = found.iter().map(|step| step.trim());
    kept.filter(|step| !step.is_empty() && !step.starts_with('#'))
        .map(str::to_owned)
        .collect()
}
