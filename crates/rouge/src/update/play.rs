use super::{Finish, Found, Updates};
use crate::platform::call_activity;
use jni::jni_str;
use jni::strings::JNIStr;
use rouge_reactive::sleep;
use rouge_update::UpdateError;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(250);
const CHECK_POLLS: u32 = 240;
const PENDING: i32 = -1;
const CURRENT: i32 = 0;

pub(super) type Source = ();

pub(super) struct Backend;

impl Backend {
    pub(super) const DOWNLOADS: bool = false;

    pub(super) fn new(_updates: &Updates) -> Result<Self, UpdateError> {
        Ok(Self)
    }

    pub(super) async fn check(&self) -> Result<Option<Found>, UpdateError> {
        call(jni_str!("rougeCheckForUpdate"))?;
        match settled(jni_str!("rougeUpdateState"), CHECK_POLLS).await? {
            Some(CURRENT) => Ok(None),
            Some(code) if code > 0 => Ok(Some(Found::new(code, None, false, Ok(())))),
            Some(_) => Err(failed("Google Play could not check for updates")),
            None => Err(failed("Google Play did not answer the update check")),
        }
    }

    pub(super) async fn install(
        (): Source,
        _progress: impl Fn(u64, u64),
    ) -> Result<Option<Finish>, UpdateError> {
        call(jni_str!("rougeStartUpdate"))?;
        match settled(jni_str!("rougeUpdateResult"), u32::MAX).await? {
            Some(0) => Ok(None),
            _ => Err(failed("Google Play could not complete the update flow")),
        }
    }
}

async fn settled(method: &'static JNIStr, polls: u32) -> Result<Option<i32>, UpdateError> {
    for _ in 0..polls {
        sleep(POLL).await;
        match call(method)? {
            PENDING => {}
            code => return Ok(Some(code)),
        }
    }
    Ok(None)
}

fn call(method: &'static JNIStr) -> Result<i32, UpdateError> {
    call_activity(method).map_err(|error| failed(&error.to_string()))
}

fn failed(message: &str) -> UpdateError {
    UpdateError::Install(message.into())
}
