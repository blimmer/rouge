use super::{Finish, Found, Updates};
use crate::persist::config_dir;
use rouge_reactive::{TaskError, spawn_blocking};
use rouge_update::{Download, Feed, Installer, PublicKey, UpdateError, current_target};
use std::path::PathBuf;
use tokio::sync::mpsc::unbounded_channel;

const BUCKET: &str = "update-bucket";
const NO_FEED: &str = "this build has no update feed; package it with `cargo rouge build` or set one with Updates::feed";

pub(super) type Source = (Installer, Download);

pub(super) struct Backend {
    feed: Feed,
    installer: Result<Installer, String>,
    bucket: Option<PathBuf>,
}

impl Backend {
    pub(super) const DOWNLOADS: bool = true;

    pub(super) fn new(updates: &Updates) -> Result<Self, UpdateError> {
        let url = updates
            .feed
            .as_deref()
            .ok_or_else(|| UpdateError::Unsupported(NO_FEED.into()))?;
        let keys = updates
            .keys
            .iter()
            .map(|key| key.parse())
            .collect::<Result<Vec<PublicKey>, _>>()?;
        let installer = Installer::current().map_err(|error| error.to_string());
        if let Ok(installed) = installer.clone() {
            drop(spawn_blocking(move || installed.discard_abandoned()));
        }
        Ok(Self {
            feed: Feed::new(
                &updates.name,
                &updates.channel,
                url,
                keys,
                updates.version.parse()?,
            )?,
            installer,
            bucket: config_dir(&updates.name).map(|dir| dir.join(BUCKET)),
        })
    }

    pub(super) async fn check(&self) -> Result<Option<Found>, UpdateError> {
        let (feed, bucket) = (self.feed.clone(), self.bucket.clone());
        let offer = spawn_blocking(move || feed.check(bucket.as_deref()))
            .await
            .map_err(task_error)??;
        Ok(offer.map(|offer| {
            let source = self.installer.clone().and_then(|installer| {
                let missing = || format!("this release has no download for {}", current_target());
                Ok((installer, offer.download.ok_or_else(missing)?))
            });
            Found::new(offer.version, offer.notes, offer.required, source)
        }))
    }

    pub(super) async fn install(
        (installer, download): Source,
        progress: impl Fn(u64, u64),
    ) -> Result<Option<Finish>, UpdateError> {
        let (sender, mut receiver) = unbounded_channel();
        let staged = spawn_blocking(move || {
            let mut shown = None;
            installer.stage(|file| {
                download.fetch(file, |received, total| {
                    let percent = received.saturating_mul(100) / total.max(1);
                    if shown.replace(percent) != Some(percent) {
                        let _ = sender.send((received, total));
                    }
                })
            })
        });
        while let Some((received, total)) = receiver.recv().await {
            progress(received, total);
        }
        let staged = staged.await.map_err(task_error)??;
        Ok(Some(Box::new(move |relaunch| staged.install(relaunch))))
    }
}

fn task_error(error: TaskError) -> UpdateError {
    UpdateError::Install(error.to_string())
}
