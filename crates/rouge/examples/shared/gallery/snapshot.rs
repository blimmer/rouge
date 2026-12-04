use super::gallery;
use super::touch::{inbox, library};
use rouge::core::testing::{TestError, TestUi};
use rouge::core::view;
use rouge::core::{InputKind, Point, Role, Styled, UiPalette, div};
use rouge::reactive::{Runtime, signal};
use rouge::widgets::testing::component_test;

const SIZE: (f32, f32) = (1296.0, 4000.0);
const SCALE: f32 = 2.0;
const MIDDLE: f32 = 3000.0;

pub(crate) fn snapshot(dir: &str) -> Result<(), TestError> {
    let _entered = Runtime::new().enter();
    let mut ui = component_test()
        .size(SIZE.0, SIZE.1)
        .scale(SCALE)
        .build(gallery);
    ui.shots_into(dir);
    shot(&mut ui, "gallery-light")?;
    ui.pointer_moved(Point::new(SIZE.0 / 2.0, SIZE.1 / 2.0));
    ui.scroll(Point::new(0.0, -MIDDLE));
    shot(&mut ui, "gallery-light-middle")?;
    ui.click_on("menu")?;
    shot(&mut ui, "gallery-light-menu")?;
    ui.press("escape");
    ui.hover_on("volume")?;
    shot(&mut ui, "gallery-light-slider")?;
    ui.click_on("open-modal")?;
    shot(&mut ui, "gallery-light-modal")?;
    ui.press("escape");
    ui.run(1.0);
    ui.click_on("toast-saved")?;
    ui.click_on("toast-undo")?;
    ui.hover_on("toast-1")?;
    shot(&mut ui, "gallery-light-toasts")?;
    ui.click_on("toast-1-action")?;
    ui.hover_on("light")?;
    ui.wait_until(|ui| ui.bounds_of("toast-0").is_none());
    ui.run(1.0);
    ui.pointer_moved(Point::new(SIZE.0 / 2.0, SIZE.1 / 2.0));
    ui.scroll(Point::new(0.0, -SIZE.1));
    shot(&mut ui, "gallery-light-end")?;
    ui.scroll(Point::new(0.0, SIZE.1 + MIDDLE));
    ui.run(1.0);
    ui.click_on("dark")?;
    shot(&mut ui, "gallery-dark")?;
    ui.pointer_moved(Point::new(SIZE.0 / 2.0, SIZE.1 / 2.0));
    ui.scroll(Point::new(0.0, -SIZE.1));
    shot(&mut ui, "gallery-dark-end")?;
    ui.scroll(Point::new(0.0, SIZE.1));
    ui.run(1.0);
    ui.click_on("accent-rose")?;
    shot(&mut ui, "gallery-dark-rose")?;
    let mut ui = component_test()
        .size(PHONE.0, 8000.0)
        .input(InputKind::Touch)
        .build(gallery);
    ui.shots_into(dir);
    shot(&mut ui, "phone-gallery")?;
    phone(dir, "light", UiPalette::light())?;
    phone(dir, "dark", UiPalette::dark())
}

fn phone(dir: &str, name: &str, palette: UiPalette) -> Result<(), TestError> {
    let mut ui = component_test()
        .size(PHONE.0, PHONE.1)
        .scale(SCALE)
        .input(InputKind::Touch)
        .palette(palette)
        .build(|| {
            view! { <div size_full bg=Role::Canvas>{library(signal(String::new()))}</div> }
        });
    ui.shots_into(dir);
    shot(&mut ui, &format!("phone-{name}"))?;
    let row = ui.rect_of("track-Brine")?;
    let (from, to) = (row.max().x - 24.0, row.max().x - 240.0);
    ui.swipe_over(
        Point::new(from, row.center().y),
        Point::new(to, row.center().y),
        0.4,
    );
    shot(&mut ui, &format!("phone-{name}-swipe"))?;
    ui.tap_on("open-sheet")?;
    shot(&mut ui, &format!("phone-{name}-sheet"))?;
    let mut ui = component_test()
        .size(PHONE.0, PHONE.1)
        .scale(SCALE)
        .input(InputKind::Touch)
        .palette(palette)
        .build(|| {
            view! { <div size_full bg=Role::Canvas>{inbox(signal(String::new()))}</div> }
        });
    ui.shots_into(dir);
    shot(&mut ui, &format!("phone-{name}-inbox"))?;
    ui.tap_on("open-settings")?;
    shot(&mut ui, &format!("phone-{name}-settings"))
}

const PHONE: (f32, f32) = (390.0, 760.0);

fn shot(ui: &mut TestUi, name: &str) -> Result<(), TestError> {
    ui.run(1.0);
    println!("wrote {}", ui.shot(name)?);
    Ok(())
}
