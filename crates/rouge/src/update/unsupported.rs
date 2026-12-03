use super::{Finish, Found, Updates};
use rouge_update::UpdateError;
use std::future::{Pending, pending};

pub(super) type Source = ();

pub(super) enum Backend {}

impl Backend {
    pub(super) const DOWNLOADS: bool = false;

    pub(super) fn new(_updates: &Updates) -> Result<Self, UpdateError> {
        Err(UpdateError::Unsupported(
            "this platform does not check for app updates".into(),
        ))
    }

    pub(super) fn check(&self) -> Pending<Result<Option<Found>, UpdateError>> {
        match *self {}
    }

    pub(super) fn install(
        (): Source,
        _progress: impl Fn(u64, u64),
    ) -> Pending<Result<Option<Finish>, UpdateError>> {
        pending()
    }
}
