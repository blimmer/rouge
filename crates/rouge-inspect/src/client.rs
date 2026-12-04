use crate::protocol::{Command, Reply, Request};
use serde_json::{Error as JsonError, from_str, to_string};
use std::env::{temp_dir, var, var_os};
use std::fs::{DirBuilder, read_dir, remove_file};
use std::io::{BufRead, BufReader, Error as IoError, ErrorKind, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use thiserror::Error;

const EXTENSION: &str = "sock";

#[derive(Debug, Error)]
pub enum ClientError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("the app sent a line that is not a reply: {0}")]
    Json(#[from] JsonError),
    #[error("no Rouge app is listening; run one built with the `devtools` feature")]
    NoApp,
    #[error("no listening app matches {0:?}; running: {1}")]
    NoMatch(String, String),
    #[error("{0} apps are listening; pick one with --app: {1}")]
    Ambiguous(usize, String),
    #[error("the app closed the connection")]
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub app: String,
    pub pid: u32,
    pub path: PathBuf,
}

impl Endpoint {
    pub fn name(&self) -> String {
        format!("{}-{}", self.app, self.pid)
    }

    pub fn pick(app: Option<&str>) -> Result<Endpoint, ClientError> {
        let all = endpoints()?;
        let wanted =
            |found: &&Endpoint| app.is_none_or(|app| found.app == app || found.name() == app);
        let matching: Vec<&Endpoint> = all.iter().filter(wanted).collect();
        match (matching.as_slice(), app) {
            ([only], _) => Ok((*only).clone()),
            ([], _) if all.is_empty() => Err(ClientError::NoApp),
            ([], app) => Err(ClientError::NoMatch(
                app.unwrap_or_default().to_owned(),
                names(&all),
            )),
            (many, _) => Err(ClientError::Ambiguous(
                many.len(),
                names(many.iter().copied()),
            )),
        }
    }
}

fn names<'a>(found: impl IntoIterator<Item = &'a Endpoint>) -> String {
    let names: Vec<String> = found.into_iter().map(Endpoint::name).collect();
    names.join(", ")
}

pub fn socket_dir() -> PathBuf {
    let runtime = var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    match runtime.filter(|dir| dir.is_absolute()) {
        Some(dir) => dir.join("rouge"),
        None => temp_dir().join(format!(
            "rouge-{}",
            var("USER").as_deref().unwrap_or("user")
        )),
    }
}

pub fn socket_path(app: &str, pid: u32) -> Result<PathBuf, IoError> {
    let dir = socket_dir();
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    Ok(dir.join(format!("{app}-{pid}.{EXTENSION}")))
}

pub fn endpoints() -> Result<Vec<Endpoint>, IoError> {
    let entries = match read_dir(socket_dir()) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let socket = path
            .extension()
            .is_some_and(|extension| extension == EXTENSION);
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|_| socket);
        let named = stem.and_then(|stem| stem.rsplit_once('-'));
        let Some((app, pid)) = named.and_then(|(app, pid)| Some((app, pid.parse().ok()?))) else {
            continue;
        };
        if UnixStream::connect(&path).is_err() {
            let _ = remove_file(&path);
            continue;
        }
        let app = app.to_owned();
        found.push(Endpoint { app, pid, path });
    }
    found.sort_by(|a, b| (&a.app, a.pid).cmp(&(&b.app, b.pid)));
    Ok(found)
}

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next: u64,
}

impl Client {
    pub fn connect(endpoint: &Endpoint) -> Result<Client, ClientError> {
        let writer = UnixStream::connect(&endpoint.path)?;
        let reader = BufReader::new(writer.try_clone()?);
        Ok(Client {
            reader,
            writer,
            next: 1,
        })
    }

    pub fn call(&mut self, window: Option<u64>, command: Command) -> Result<Reply, ClientError> {
        let id = self.next;
        self.next += 1;
        let request = Request {
            id,
            window,
            command,
        };
        writeln!(self.writer, "{}", to_string(&request)?)?;
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(ClientError::Closed);
        }
        Ok(from_str(&line)?)
    }
}
