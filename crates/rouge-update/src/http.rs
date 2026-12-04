use crate::error::UpdateError;
use crate::feed::{Download, Feed, Offer};
use crate::manifest::lowercase_hex;
use sha2::{Digest, Sha256};
use std::fs::{File, create_dir_all, read_to_string, write};
use std::io::{Error as IoError, Read, Write};
use std::path::Path;
use std::time::Duration;
use ureq::Body;
use ureq::http::Response;
use url::Url;

const MANIFEST_LIMIT: u64 = 1 << 20;
const CHUNK: usize = 64 * 1024;

impl Feed {
    pub fn check(&self, bucket: Option<&Path>) -> Result<Option<Offer>, UpdateError> {
        let bucket = bucket.map(stored_bucket).transpose()?;
        self.offer(fetch_text(&self.url)?.as_bytes(), bucket)
    }
}

impl Download {
    pub fn fetch(
        &self,
        file: &Path,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(), UpdateError> {
        let mut reader = get(&self.url)?
            .into_body()
            .into_with_config()
            .limit(self.size.saturating_add(1))
            .reader();
        let mut output = File::create(file)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; CHUNK];
        let mut received = 0_u64;
        progress(0, self.size);
        while received <= self.size {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| http_error(&self.url, &error))?;
            if read == 0 {
                break;
            }
            received += read as u64;
            hasher.update(&buffer[..read]);
            output.write_all(&buffer[..read])?;
            progress(received.min(self.size), self.size);
        }
        output.sync_all()?;
        let digest = lowercase_hex(&hasher.finalize());
        if received != self.size || digest != self.sha256 {
            return Err(UpdateError::Mismatch(format!(
                "expected {} bytes with sha256 {} but received {received} with sha256 {digest}",
                self.size, self.sha256
            )));
        }
        Ok(())
    }
}

pub fn fetch_text(url: &Url) -> Result<String, UpdateError> {
    get(url)?
        .into_body()
        .into_with_config()
        .limit(MANIFEST_LIMIT)
        .read_to_string()
        .map_err(|error| http_error(url, &error))
}

fn stored_bucket(file: &Path) -> Result<f64, UpdateError> {
    let stored = read_to_string(file)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .filter(|bucket| (0.0..1.0).contains(bucket));
    if let Some(bucket) = stored {
        return Ok(bucket);
    }
    let mut bytes = [0_u8; 8];
    getrandom::fill(&mut bytes).map_err(IoError::from)?;
    let bucket = (u64::from_le_bytes(bytes) >> 11) as f64 / (1_u64 << 53) as f64;
    if let Some(dir) = file.parent() {
        create_dir_all(dir)?;
    }
    write(file, bucket.to_string())?;
    Ok(bucket)
}

fn get(url: &Url) -> Result<Response<Body>, UpdateError> {
    ureq::get(url.as_str())
        .config()
        .timeout_global(Some(Duration::from_mins(30)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .build()
        .header("Cache-Control", "no-cache")
        .call()
        .map_err(|error| http_error(url, &error))
}

fn http_error(url: &Url, error: &impl ToString) -> UpdateError {
    UpdateError::Http {
        url: url.to_string(),
        message: error.to_string(),
    }
}
