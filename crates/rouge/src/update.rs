cfg_select! {
    any(target_os = "macos", target_os = "linux") => {
        #[path = "update/feed.rs"]
        mod backend;
    }
    target_os = "ios" => {
        #[path = "update/app_store.rs"]
        mod backend;
    }
    target_os = "android" => {
        #[path = "update/play.rs"]
        mod backend;
    }
    _ => {
        #[path = "update/unsupported.rs"]
        mod backend;
    }
}

use crate::platform::warn;
use backend::{Backend, Source};
use rouge_core::window_handle;
use rouge_reactive::{
    ReadSignal, Scope, Signal, Stored, on_cleanup, provide_context, signal, sleep, spawn, stored,
    use_context,
};
pub use rouge_update::UpdateError;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const CHECK_INTERVAL: Duration = Duration::from_hours(6);

#[macro_export]
macro_rules! updates {
    () => {{
        let updates = $crate::update::Updates::new(
            option_env!("ROUGE_UPDATE_APP").unwrap_or(env!("CARGO_PKG_NAME")),
            env!("CARGO_PKG_VERSION"),
        );
        match (
            option_env!("ROUGE_UPDATE_FEED"),
            option_env!("ROUGE_UPDATE_KEYS"),
        ) {
            (Some(feed), Some(keys)) => updates.feed(
                feed,
                option_env!("ROUGE_UPDATE_CHANNEL").unwrap_or("production"),
                keys.split(','),
            ),
            _ => updates,
        }
    }};
}

#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
#[derive(Clone, Debug)]
pub struct Updates {
    name: String,
    version: String,
    feed: Option<String>,
    channel: String,
    keys: Vec<String>,
    interval: Option<Duration>,
    automatic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub notes: Option<String>,
    pub required: bool,
    pub installable: bool,
}

#[derive(Clone, Debug)]
pub enum UpdateStatus {
    Unavailable(Arc<UpdateError>),
    Idle,
    Checking,
    UpToDate,
    Available(Update),
    Downloading {
        update: Update,
        received: u64,
        total: u64,
    },
    OpeningStore(Update),
    Ready(Update),
    Failed(Arc<UpdateError>),
}

#[derive(Clone, Copy)]
pub struct Updater {
    owner: Scope,
    status: Signal<UpdateStatus>,
    state: Stored<State>,
}

pub(crate) type Finish = Box<dyn FnOnce(bool) -> Result<(), UpdateError> + Send>;

pub(crate) struct Found {
    update: Update,
    source: Result<Source, String>,
}

#[derive(Default)]
struct Pending {
    finish: Cell<Option<Finish>>,
    relaunch: Cell<bool>,
}

struct State {
    backend: Option<Rc<Backend>>,
    source: Option<Result<Source, String>>,
    pending: Rc<Pending>,
    automatic: bool,
}

impl Updates {
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            feed: None,
            channel: String::new(),
            keys: Vec::new(),
            interval: Some(CHECK_INTERVAL),
            automatic: false,
        }
    }

    pub fn feed<T: Into<String>>(
        mut self,
        url: impl Into<String>,
        channel: impl Into<String>,
        keys: impl IntoIterator<Item = T>,
    ) -> Self {
        self.channel = channel.into();
        self.feed = Some(url.into());
        self.keys = keys
            .into_iter()
            .map(Into::into)
            .filter(|key: &String| !key.trim().is_empty())
            .collect();
        self
    }

    pub fn check_every(mut self, interval: Duration) -> Self {
        self.interval = Some(interval);
        self
    }

    pub fn manual_checks(mut self) -> Self {
        self.interval = None;
        self
    }

    pub fn download_automatically(mut self) -> Self {
        self.automatic = true;
        self
    }
}

impl UpdateStatus {
    pub fn update(&self) -> Option<&Update> {
        match self {
            Self::Available(update)
            | Self::OpeningStore(update)
            | Self::Ready(update)
            | Self::Downloading { update, .. } => Some(update),
            _ => None,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::OpeningStore(_) | Self::Downloading { .. }
        )
    }
}

impl Found {
    #[cfg_attr(
        not(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "ios",
            target_os = "android"
        )),
        allow(dead_code)
    )]
    pub(crate) fn new(
        version: impl ToString,
        notes: Option<String>,
        required: bool,
        source: Result<Source, String>,
    ) -> Self {
        let update = Update {
            version: version.to_string(),
            notes,
            required,
            installable: source.is_ok(),
        };
        Self { update, source }
    }
}

pub fn provide_updater(updates: Updates) -> Updater {
    let owner = Scope::root();
    let started = owner.run(|| Updater::start(owner, updates));
    provide_context(started);
    started
}

pub fn use_updater() -> Option<Updater> {
    use_context::<Updater>()
}

impl Updater {
    fn start(owner: Scope, updates: Updates) -> Self {
        let backend = Backend::new(&updates).map(Rc::new).map_err(Arc::new);
        let status = signal(match &backend {
            Ok(_) => UpdateStatus::Idle,
            Err(error) => UpdateStatus::Unavailable(error.clone()),
        });
        let (backend, pending) = (backend.ok(), Rc::new(Pending::default()));
        let started = Self {
            owner,
            status,
            state: stored(State {
                backend: backend.clone(),
                source: None,
                pending: pending.clone(),
                automatic: updates.automatic,
            }),
        };
        on_cleanup(move || {
            if let Some(finish) = pending.finish.take()
                && let Err(error) = finish(pending.relaunch.get())
            {
                warn(&format!("could not install the update: {error}"));
            }
        });
        if let (Some(_), Some(interval)) = (backend, updates.interval) {
            spawn(async move {
                loop {
                    started.check_now().await;
                    sleep(interval).await;
                }
            });
        }
        started
    }

    pub fn status(&self) -> ReadSignal<UpdateStatus> {
        self.status.read_only()
    }

    pub fn check(&self) {
        let updater = *self;
        self.owner
            .run(|| spawn(async move { updater.check_now().await }));
    }

    pub fn install(&self) {
        let updater = *self;
        self.owner
            .run(|| spawn(async move { updater.install_now().await }));
    }

    pub fn relaunch(&self) {
        if matches!(self.status.get_untracked(), UpdateStatus::Ready(_)) {
            self.state.with(|state| state.pending.relaunch.set(true));
            window_handle().quit();
        }
    }

    async fn check_now(self) {
        let status = self.status.get_untracked();
        if status.is_busy() || matches!(status, UpdateStatus::Ready(_)) {
            return;
        }
        let Some(backend) = self.state.with(|state| state.backend.clone()) else {
            return;
        };
        self.status.set(UpdateStatus::Checking);
        match backend.check().await {
            Ok(Some(Found { update, source })) => {
                let download = Backend::DOWNLOADS && update.installable;
                let automatic = self.state.update(|state| {
                    state.source = Some(source);
                    state.automatic
                });
                self.status.set(UpdateStatus::Available(update));
                if automatic && download {
                    self.install_now().await;
                }
            }
            Ok(None) => self.status.set(UpdateStatus::UpToDate),
            Err(error) => self.status.set(UpdateStatus::Failed(Arc::new(error))),
        }
    }

    async fn install_now(self) {
        let UpdateStatus::Available(update) = self.status.get_untracked() else {
            return;
        };
        let (source, pending) = self
            .state
            .with(|state| (state.source.clone(), state.pending.clone()));
        let downloading = |received, total| UpdateStatus::Downloading {
            update: update.clone(),
            received,
            total,
        };
        let installed = match source {
            Some(Ok(source)) => {
                self.status.set(if Backend::DOWNLOADS {
                    downloading(0, 0)
                } else {
                    UpdateStatus::OpeningStore(update.clone())
                });
                Backend::install(source, |received, total| {
                    self.status.set(downloading(received, total));
                })
                .await
            }
            Some(Err(reason)) => Err(UpdateError::Unsupported(reason)),
            None => return,
        };
        self.status.set(match installed {
            Ok(Some(finish)) => {
                pending.finish.set(Some(finish));
                UpdateStatus::Ready(update)
            }
            Ok(None) => UpdateStatus::Available(update),
            Err(error) => UpdateStatus::Failed(Arc::new(error)),
        });
    }
}
