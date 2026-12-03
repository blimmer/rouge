#![cfg(all(target_os = "linux", not(target_arch = "wasm32")))]

use rouge::core::testing::{TestResult, TestUi, TestUiBuilder};
use rouge::core::{WindowCommand, div};
use rouge::prelude::*;
use rouge::update::UpdateError;
use rouge_update::testing::{FeedServer, Release};
use rouge_update::{SecretKey, current_target};

#[test]
fn an_app_without_a_feed_cannot_check_for_updates() {
    let _entered = Runtime::new().enter();
    let (_ui, updater) = app(Updates::new("feedless", "1.0.0"));
    assert!(matches!(
        updater.status().get_untracked(),
        UpdateStatus::Unavailable(error) if matches!(*error, UpdateError::Unsupported(_))
    ));
}

#[test]
fn checks_for_updates_when_the_app_starts() -> TestResult {
    let _entered = Runtime::new().enter();
    let key = SecretKey::generate()?;
    let server = Release::new("1.1.0".parse()?).notes("Faster").serve(&key)?;
    let (mut ui, updater) = app(updates(&server, &key));
    assert!(ui.wait_until(|_| updater.status().get_untracked().update().is_some()));
    let update = updater.status().get_untracked().update().cloned();
    assert_eq!(
        update,
        Some(Update {
            version: "1.1.0".into(),
            notes: Some("Faster".into()),
            required: false,
            installable: false,
        })
    );
    Ok(())
}

#[test]
fn reports_the_outcome_of_a_manual_check() -> TestResult {
    let _entered = Runtime::new().enter();
    let (key, stranger) = (SecretKey::generate()?, SecretKey::generate()?);
    for (signer, up_to_date) in [(&key, true), (&stranger, false)] {
        let server = Release::new("1.0.0".parse()?).serve(signer)?;
        let (mut ui, updater) = app(updates(&server, &key).manual_checks());
        let status = updater.status();
        assert!(matches!(status.get_untracked(), UpdateStatus::Idle));
        updater.check();
        assert!(ui.wait_until(|_| !status.get_untracked().is_busy()));
        assert_eq!(
            matches!(status.get_untracked(), UpdateStatus::UpToDate),
            up_to_date
        );
    }
    Ok(())
}

#[test]
fn will_not_install_or_relaunch_without_a_download_for_its_target() -> TestResult {
    let _entered = Runtime::new().enter();
    let key = SecretKey::generate()?;
    let server = Release::new("2.0.0".parse()?)
        .download("other-target", "app.tar.gz", b"new app")
        .serve(&key)?;
    let (mut ui, updater) = app(updates(&server, &key).manual_checks());
    updater.check();
    assert!(
        ui.wait_until(|_| matches!(updater.status().get_untracked(), UpdateStatus::Available(_)))
    );
    updater.relaunch();
    ui.advance(0.0);
    assert!(
        !ui.take_window_commands()
            .iter()
            .any(|command| matches!(command, WindowCommand::Quit))
    );
    updater.install();
    assert!(ui.wait_until(|_| matches!(
        updater.status().get_untracked(),
        UpdateStatus::Failed(error) if matches!(*error, UpdateError::Unsupported(_))
    )));
    Ok(())
}

#[test]
fn fails_an_install_whose_download_does_not_match_the_manifest() -> TestResult {
    let _entered = Runtime::new().enter();
    let key = SecretKey::generate()?;
    let server = Release::new("2.0.0".parse()?)
        .advertised(&current_target(), "app.tar.gz", 3, &"0".repeat(64))
        .file("app.tar.gz", b"new")
        .serve(&key)?;
    let config = updates(&server, &key).manual_checks();
    let (mut ui, updater) = TestUiBuilder::default().build_with(move || {
        let updater = provide_updater(config);
        let visible = move || matches!(updater.status().get(), UpdateStatus::Available(_));
        let install = show(visible, move || {
            button("Install")
                .on_click(move || updater.install())
                .test_id("install")
        });
        (install, updater)
    });
    let status = updater.status();
    updater.check();
    assert!(ui.wait_until(
        |_| matches!(status.get_untracked(), UpdateStatus::Available(update) if update.installable)
    ));
    ui.click_on("install")?;
    assert!(ui.wait_until(|_| matches!(
        status.get_untracked(),
        UpdateStatus::Failed(error) if matches!(*error, UpdateError::Mismatch(_))
    )));
    Ok(())
}

fn app(config: Updates) -> (TestUi, Updater) {
    let (mut ui, updater) =
        TestUiBuilder::default().build_with(move || (div(), provide_updater(config)));
    ui.advance(0.0);
    (ui, updater)
}

fn updates(server: &FeedServer, key: &SecretKey) -> Updates {
    Updates::new("app", "1.0.0").feed(
        server.url("stable.json"),
        "production",
        [key.public_key().to_string()],
    )
}
