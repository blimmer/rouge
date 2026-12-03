use rouge_update::testing::{FeedServer, Release, feed, sha256};
use rouge_update::{Download, Feed, Offer, SecretKey, UpdateError, current_target};
use std::error::Error;
use std::fs;
use tempfile::tempdir;

type TestResult = Result<(), Box<dyn Error>>;

const FEED: &str = "https://updates.example.com/app/stable.json";

#[test]
fn offers_newer_versions_to_installs_inside_the_rollout() -> TestResult {
    let key = SecretKey::generate()?;
    for (current, rollout, minimum, bucket, required) in [
        ("1.9.0", None, None, None, Some(false)),
        ("2.0.0", None, None, None, None),
        ("2.1.0", None, None, None, None),
        ("1.0.0", Some(0.25), None, Some(0.1), Some(false)),
        ("1.0.0", Some(0.25), None, Some(0.25), None),
        ("1.0.0", Some(0.25), None, Some(0.9), None),
        ("1.0.0", Some(0.0), None, None, None),
        ("1.0.0", Some(0.0), Some("1.5.0"), None, Some(true)),
        ("1.5.0", Some(0.0), Some("1.5.0"), None, None),
    ] {
        let mut release = Release::new("2.0.0".parse()?).notes("Fixes");
        if let Some(rollout) = rollout {
            release = release.rollout(rollout);
        }
        if let Some(minimum) = minimum {
            release = release.minimum_version(minimum.parse()?);
        }
        let offer = feed(FEED, &key, current)?.offer(&release.signed(&key)?, bucket)?;
        let version = "2.0.0".parse()?;
        let expected = required.map(|required| Offer {
            version,
            notes: Some("Fixes".into()),
            required,
            download: None,
        });
        assert_eq!(
            offer, expected,
            "{current} {rollout:?} {minimum:?} {bucket:?}"
        );
    }
    Ok(())
}

#[test]
fn resolves_downloads_for_its_target_against_the_feed() -> TestResult {
    let key = SecretKey::generate()?;
    let target = current_target();
    for (target, path, expected) in [
        (
            target.as_str(),
            "2.0.0/app.tar.gz",
            Some("https://updates.example.com/app/2.0.0/app.tar.gz"),
        ),
        (
            target.as_str(),
            "https://cdn.example.com/app.dmg",
            Some("https://cdn.example.com/app.dmg"),
        ),
        ("other-target", "app.tar.gz", None),
    ] {
        let signed = Release::new("2.0.0".parse()?)
            .download(target, path, b"new app")
            .signed(&key)?;
        let download = feed(FEED, &key, "1.0.0")?
            .offer(&signed, None)?
            .and_then(|offer| offer.download);
        assert_eq!(
            download.map(|download| (download.url.to_string(), download.size, download.sha256)),
            expected.map(|url| (url.to_owned(), 7, sha256(b"new app")))
        );
    }
    Ok(())
}

#[test]
fn needs_a_trusted_key() -> TestResult {
    assert!(matches!(
        Feed::new("app", "production", FEED, [], "1.0.0".parse()?),
        Err(UpdateError::Key(_))
    ));
    Ok(())
}

#[test]
fn checks_a_feed_over_http() -> TestResult {
    let key = SecretKey::generate()?;
    let server = Release::new("3.0.0".parse()?)
        .download(&current_target(), "3.0.0/app", b"binary")
        .serve(&key)?;
    let offer = server.feed(&key, "2.0.0")?.check(None)?.ok_or("no offer")?;
    assert_eq!(offer.version, "3.0.0".parse()?);
    assert_eq!(
        offer.download.ok_or("no download")?.url.as_str(),
        server.url("3.0.0/app")
    );
    assert!(matches!(
        feed(&server.url("beta.json"), &key, "2.0.0")?.check(None),
        Err(UpdateError::Http { .. })
    ));
    Ok(())
}

#[test]
fn keeps_one_rollout_bucket_per_install() -> TestResult {
    let key = SecretKey::generate()?;
    let server = Release::new("2.0.0".parse()?).rollout(0.5).serve(&key)?;
    let feed = server.feed(&key, "1.0.0")?;
    let dir = tempdir()?;
    assert!(feed.check(None).is_err());
    assert!(feed.check(Some(dir.path())).is_err());
    let file = dir.path().join("nested/bucket");
    let first = feed.check(Some(&file))?;
    let bucket = fs::read_to_string(&file)?;
    assert_eq!(first.is_some(), bucket.parse::<f64>()? < 0.5);
    assert!((0.0..1.0).contains(&bucket.parse::<f64>()?));
    assert_eq!(feed.check(Some(&file))?, first);
    assert_eq!(fs::read_to_string(&file)?, bucket);
    fs::write(&file, "0.75")?;
    assert_eq!(feed.check(Some(&file))?, None);
    fs::write(&file, "0.25")?;
    assert!(feed.check(Some(&file))?.is_some());
    Ok(())
}

#[test]
fn refuses_other_signed_applications_or_channels() -> TestResult {
    let key = SecretKey::generate()?;
    let signed = Release::new("2.0.0".parse()?).signed(&key)?;
    for (app, channel) in [("app", "preview"), ("other", "production")] {
        let feed = Feed::new(app, channel, FEED, [key.public_key()], "1.0.0".parse()?)?;
        assert!(matches!(
            feed.offer(&signed, None),
            Err(UpdateError::Manifest(_))
        ));
    }
    Ok(())
}

#[test]
fn downloads_only_the_signed_bytes() -> TestResult {
    let server = FeedServer::start([
        ("app".to_owned(), b"binary".to_vec()),
        ("long".to_owned(), b"binary and more".to_vec()),
    ])?;
    let dir = tempdir()?;
    let file = dir.path().join("download");
    let download = |path: &str, sha: &str| -> Result<Download, Box<dyn Error>> {
        Ok(Download {
            url: server.url(path).parse()?,
            size: 6,
            sha256: sha.into(),
        })
    };
    let mut progress = Vec::new();
    download("app", &sha256(b"binary"))?.fetch(&file, |received, total| {
        progress.push((received, total));
    })?;
    assert_eq!(fs::read(&file)?, b"binary");
    assert_eq!(progress.first(), Some(&(0, 6)));
    assert_eq!(progress.last(), Some(&(6, 6)));
    for (path, sha) in [("app", sha256(b"other")), ("long", sha256(b"binary"))] {
        assert!(matches!(
            download(path, &sha)?.fetch(&file, |_, _| {}),
            Err(UpdateError::Mismatch(_))
        ));
    }
    Ok(())
}
