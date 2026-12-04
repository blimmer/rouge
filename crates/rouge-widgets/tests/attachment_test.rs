use rouge_core::testing::{TestResult, counter};
use rouge_core::view;
use rouge_core::{ImageData, ImageSource, Styled, div};
use rouge_reactive::{Runtime, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::{IconName, file_card, file_chip, lightbox, thumbnail};

#[test]
fn a_file_chip_names_its_file_on_one_line_and_can_be_removed() -> TestResult {
    let _entered = Runtime::new().enter();
    let (removed, remove) = counter();
    let mut ui = component_test().size(300.0, 60.0).build(move || {
        view! {
            <div p=10.0 flex gap=4.0>
                <file_chip icon=IconName::FileText name="roadmap.md" test_id="plain"/>
                <file_chip icon=IconName::Image name="frame-01.png" on_remove=remove test_id="removable"/>
            </div>
        }
    });
    ui.run(0.3);
    assert_eq!(ui.rect_of("plain")?.size.height, 24.0);
    assert!(ui.bounds_of("plain-remove").is_none());
    ui.click_on("removable-remove")?;
    assert_eq!(removed.get(), 1);
    Ok(())
}

#[test]
fn a_file_card_shows_its_kind_and_size_and_offers_a_download() -> TestResult {
    let _entered = Runtime::new().enter();
    let (downloads, download) = counter();
    let mut ui = component_test().size(320.0, 80.0).build(move || {
        view! {
            <div p=10.0 flex>
                <file_card icon=IconName::FileDiff name="chat-tokens.patch" detail="Patch · 4.1 KB"
                     on_download=download test_id="card"/>
            </div>
        }
    });
    ui.run(0.3);
    let card = ui.rect_of("card")?;
    assert_eq!((card.size.width, card.size.height), (280.0, 44.0));
    assert!(ui.text_bounds("Patch · 4.1 KB").is_some());
    ui.click_on("card-download")?;
    assert_eq!(downloads.get(), 1);
    Ok(())
}

#[test]
fn a_thumbnail_counts_what_it_hides_and_opens_a_lightbox_that_escape_closes() -> TestResult {
    let _entered = Runtime::new().enter();
    let red = ImageSource::Data(ImageData::rgba8(1, 1, vec![255, 0, 0, 255])?);
    let shown = signal(None::<ImageSource>);
    let mut ui = component_test().size(480.0, 320.0).build(move || {
        let picked = red.clone();
        view! {
            <div p=10.0 flex size_full>
                <thumbnail source={red.clone()} more=3 on_click={move || shown.set(Some(picked.clone()))}
                     test_id="thumb"/>
                <lightbox shown test_id="lightbox"/>
            </div>
        }
    });
    ui.run(0.3);
    let thumb = ui.rect_of("thumb")?;
    assert_eq!(thumb.size.width, 96.0);
    assert!(ui.text_bounds("+3").is_some());
    ui.click_on("thumb")?;
    ui.run(0.5);
    assert!(shown.get().is_some());
    let image = ui.rect_of("lightbox-image")?;
    let [r, g, _, _] = ui.pixel(image.center().x as u32, image.center().y as u32)?;
    assert!(r > 200 && g < 60, "the image fills the lightbox");
    ui.press("escape");
    ui.run(0.5);
    assert!(shown.get().is_none(), "escape dismisses it");
    Ok(())
}
