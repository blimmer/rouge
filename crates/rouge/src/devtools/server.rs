use rouge_inspect::{Reply, Request, socket_path};
use serde_json::{from_str, to_string};
use std::env::current_exe;
use std::fs::remove_file;
use std::io::{BufRead, BufReader, Error as IoError, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::id as process_id;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::Builder;

pub(crate) struct Asked {
    pub(crate) request: Result<Request, String>,
    pub(crate) reply: Sender<Reply>,
}

pub(crate) struct Server {
    pub(crate) asked: Receiver<Asked>,
    path: PathBuf,
}

impl Server {
    pub(crate) fn start(wake: impl Fn() + Clone + Send + 'static) -> Result<Server, IoError> {
        let exe = current_exe().ok();
        let stem = exe.as_ref().and_then(|exe| exe.file_stem()?.to_str());
        let path = socket_path(stem.unwrap_or("app"), process_id())?;
        let _ = remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        let (ask, asked) = channel();
        Builder::new()
            .name("rouge-devtools".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let (ask, wake) = (ask.clone(), wake.clone());
                    let serving = Builder::new().name("rouge-devtools-client".into());
                    let _ = serving.spawn(move || serve(stream, &ask, wake));
                }
            })?;
        Ok(Server { asked, path })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = remove_file(&self.path);
    }
}

fn serve(stream: UnixStream, ask: &Sender<Asked>, wake: impl Fn()) -> Option<()> {
    let mut writer = stream.try_clone().ok()?;
    let (reply, replies) = channel();
    for line in BufReader::new(stream).lines() {
        let line = line.ok()?;
        if line.trim().is_empty() {
            continue;
        }
        let request = from_str(&line).map_err(|error| error.to_string());
        let reply = reply.clone();
        ask.send(Asked { request, reply }).ok()?;
        wake();
        writeln!(writer, "{}", to_string(&replies.recv().ok()?).ok()?).ok()?;
    }
    None
}
