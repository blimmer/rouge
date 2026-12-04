use crate::error::UpdateError;
use crate::feed::Feed;
use crate::keys::SecretKey;
use crate::manifest::{Artifact, Manifest, lowercase_hex};
use semver::Version;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::error::Error;
use std::io::{BufRead, BufReader, Result as IoResult, Write};
use std::net::{TcpListener, TcpStream};
use std::slice::from_ref;
use std::thread;

pub struct FeedServer {
    url: String,
}

impl FeedServer {
    pub fn start(files: impl IntoIterator<Item = (String, Vec<u8>)>) -> IoResult<Self> {
        let files: HashMap<String, Vec<u8>> = files.into_iter().collect();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = respond(stream, &files);
            }
        });
        Ok(Self { url })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.url)
    }

    pub fn feed(&self, key: &SecretKey, current: &str) -> Result<Feed, UpdateError> {
        feed(&self.url("stable.json"), key, current)
    }
}

pub struct Release {
    manifest: Manifest,
    files: Vec<(String, Vec<u8>)>,
}

impl Release {
    pub fn new(version: Version) -> Self {
        Self {
            manifest: Manifest::new("app", "production", version),
            files: Vec::new(),
        }
    }

    pub fn download(self, target: &str, path: &str, bytes: &[u8]) -> Self {
        self.advertised(target, path, bytes.len() as u64, &sha256(bytes))
            .file(path, bytes)
    }

    pub fn advertised(mut self, target: &str, path: &str, size: u64, sha256: &str) -> Self {
        let artifact = Artifact {
            url: path.into(),
            size,
            sha256: sha256.into(),
        };
        self.manifest.artifacts.insert(target.into(), artifact);
        self
    }

    pub fn file(mut self, path: &str, bytes: &[u8]) -> Self {
        self.files.push((path.into(), bytes.to_vec()));
        self
    }

    pub fn minimum_version(mut self, version: Version) -> Self {
        self.manifest.minimum_version = Some(version);
        self
    }

    pub fn rollout(mut self, fraction: f64) -> Self {
        self.manifest.rollout = Some(fraction);
        self
    }

    pub fn notes(mut self, notes: &str) -> Self {
        self.manifest.notes = Some(notes.into());
        self
    }

    pub fn signed(&self, key: &SecretKey) -> Result<Vec<u8>, UpdateError> {
        Ok(self.manifest.sign(from_ref(key))?.into_bytes())
    }

    pub fn serve(self, key: &SecretKey) -> Result<FeedServer, Box<dyn Error>> {
        let manifest = ("stable.json".to_owned(), self.signed(key)?);
        Ok(FeedServer::start(self.files.into_iter().chain([manifest]))?)
    }
}

pub fn feed(url: &str, key: &SecretKey, current: &str) -> Result<Feed, UpdateError> {
    Feed::new(
        "app",
        "production",
        url,
        [key.public_key()],
        current.parse()?,
    )
}

pub fn sha256(bytes: &[u8]) -> String {
    lowercase_hex(&Sha256::digest(bytes))
}

fn respond(stream: TcpStream, files: &HashMap<String, Vec<u8>>) -> IoResult<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut header = String::new();
    while reader.read_line(&mut header)? > 2 {
        header.clear();
    }
    let path = request
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .trim_start_matches('/');
    let mut stream = stream;
    match files.get(path) {
        Some(body) => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )?;
            stream.write_all(body)
        }
        None => write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
    }
}
