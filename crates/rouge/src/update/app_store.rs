use super::{Finish, Found, Updates};
use crate::platform::open_url_with_result;
use isocountry::CountryCode;
use objc2_foundation::NSBundle;
use rouge_reactive::spawn_blocking;
use rouge_update::{UpdateError, Url, Version, fetch_text};
use serde_json::Value;
use tokio::sync::mpsc::channel;

const LOOKUP: &str = "https://itunes.apple.com/lookup";

pub(super) type Source = String;

pub(super) struct Backend {
    bundle: String,
    current: Version,
}

impl Backend {
    pub(super) const DOWNLOADS: bool = false;

    pub(super) fn new(updates: &Updates) -> Result<Self, UpdateError> {
        let bundle = NSBundle::mainBundle()
            .bundleIdentifier()
            .map(|id| id.to_string())
            .ok_or_else(|| UpdateError::Unsupported("the app has no bundle identifier".into()))?;
        Ok(Self {
            bundle,
            current: updates.version.parse()?,
        })
    }

    pub(super) async fn check(&self) -> Result<Option<Found>, UpdateError> {
        let country = storefront()?;
        let lookup = Url::parse_with_params(
            LOOKUP,
            [
                ("bundleId", self.bundle.as_str()),
                ("country", country.alpha2()),
            ],
        )?;
        let body = spawn_blocking(move || fetch_text(&lookup))
            .await
            .map_err(|error| UpdateError::Install(error.to_string()))??;
        let found: Value = serde_json::from_str(&body)
            .map_err(|error| UpdateError::Manifest(error.to_string()))?;
        let Some(listing) = found["results"].get(0) else {
            return Err(UpdateError::Unsupported(format!(
                "no App Store listing for {} in {}",
                self.bundle,
                country.alpha2()
            )));
        };
        let text = |field: &str| listing[field].as_str().map(str::to_owned);
        let version = text("version")
            .ok_or_else(|| UpdateError::Manifest("the App Store listing has no version".into()))?
            .parse::<Version>()?;
        let store =
            text("trackViewUrl").ok_or_else(|| "the App Store has no page for this app".to_owned());
        Ok((version > self.current)
            .then(|| Found::new(version, text("releaseNotes"), false, store)))
    }

    pub(super) async fn install(
        store: Source,
        _progress: impl Fn(u64, u64),
    ) -> Result<Option<Finish>, UpdateError> {
        let (sender, mut opened) = channel(1);
        open_url_with_result(&store, move |done| {
            let _ = sender.try_send(done);
        })?;
        match opened.recv().await {
            Some(false) => Err(UpdateError::Install(
                "iOS could not open the App Store".into(),
            )),
            _ => Ok(None),
        }
    }
}

#[allow(unsafe_code, deprecated)]
fn storefront() -> Result<CountryCode, UpdateError> {
    use objc2_store_kit::SKPaymentQueue;
    let code = unsafe {
        SKPaymentQueue::defaultQueue()
            .storefront()
            .map(|store| store.countryCode().to_string())
    }
    .ok_or_else(|| UpdateError::Unsupported("no active App Store storefront".into()))?;
    CountryCode::for_alpha3(&code)
        .map_err(|_| UpdateError::Unsupported(format!("unknown App Store country {code}")))
}
