use rouge_core::testing::{TestResult, counter};
use rouge_core::view;
use rouge_core::{ImageData, Styled, div};
use rouge_reactive::Runtime;
use rouge_widgets::link_preview;
use rouge_widgets::testing::component_test;

#[test]
fn a_link_preview_names_the_site_and_title_beside_an_image() -> TestResult {
    let _entered = Runtime::new().enter();
    let (opened, open) = counter();
    let picture = ImageData::rgba8(1, 1, vec![0, 0, 255, 255])?;
    let mut ui = component_test().size(560.0, 140.0).build(move || {
        view! {
            <div p=10.0 flex>
                <link_preview site="github.com" title="feat(rouge-widgets): message row and reactions"
                     summary="Adds the chat widgets." picture on_click=open test_id="preview"/>
            </div>
        }
    });
    ui.run(0.3);
    let (card, image) = (ui.rect_of("preview")?, ui.rect_of("preview-image")?);
    assert!(card.size.width <= 480.0);
    assert_eq!(image.size.width, 64.0);
    assert!(
        image.origin.x > ui.text_bounds("github.com").ok_or("site")?.max().x,
        "the image trails"
    );
    assert!(ui.text_bounds("Adds the chat widgets.").is_some());
    ui.click_on("preview")?;
    assert_eq!(opened.get(), 1);
    Ok(())
}
