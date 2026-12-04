#[cfg(feature = "emoji-font")]
use rouge_core::rich_text;
use rouge_core::testing::{TestResult, TestUiBuilder};
#[cfg(feature = "emoji-font")]
use rouge_core::text::SpanStyle;
use rouge_core::text::{TextLayout, TextStyle, TextSystem};
use rouge_core::{div, text};
use rouge_reactive::Runtime;
use rouge_theme::UiPalette;
#[cfg(feature = "emoji-font")]
use rouge_widgets::CODE_FONT;
#[cfg(feature = "emoji-font")]
use rouge_widgets::testing::component_test;
use rouge_widgets::{UI_FONT, bundled_fonts};

#[test]
fn bundled_fonts_make_inter_the_default_family() {
    let mut system = TextSystem::with_system_fonts(false);
    for font in bundled_fonts() {
        system.add_font(font);
    }
    let fallback = system.layout("Rouge", &TextStyle::default(), None);
    let inter = system.layout("Rouge", &family(UI_FONT), None);
    assert_eq!(glyphs(&fallback), glyphs(&inter));
    assert!(glyphs(&inter).iter().all(|(id, _)| *id != 0));
}

#[cfg(feature = "emoji-font")]
#[test]
fn emoji_draw_in_colour_without_system_fonts() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui =
        component_test().build(|| div().child(text("🎉").text_size(32.0).test_id("party")));
    assert!(colourful(&ui.render_of("party")?.pixels));
    Ok(())
}

#[cfg(feature = "emoji-font")]
#[test]
fn emoji_draw_inside_a_span_with_its_own_family() -> TestResult {
    let _entered = Runtime::new().enter();
    let code = SpanStyle {
        family: Some(CODE_FONT.into()),
        ..SpanStyle::default()
    };
    let mut ui = component_test().build(move || {
        div().child(
            rich_text("let 🎉", vec![(0..8, code)])
                .text_size(32.0)
                .test_id("code"),
        )
    });
    assert!(colourful(&ui.render_of("code")?.pixels));
    Ok(())
}

#[test]
fn without_an_emoji_font_emoji_draw_no_colour() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = TestUiBuilder::default()
        .system_fonts(false)
        .fonts(bundled_fonts())
        .palette(UiPalette::default())
        .build(|| div().child(text("🎉").text_size(32.0).test_id("party")));
    assert!(!colourful(&ui.render_of("party")?.pixels));
    Ok(())
}

fn colourful(pixels: &[u8]) -> bool {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .any(|&[r, g, b, a]| a > 128 && r.max(g).max(b) - r.min(g).min(b) > 96)
}

fn family(name: &'static str) -> TextStyle {
    TextStyle {
        family: name.into(),
        ..TextStyle::default()
    }
}

fn glyphs(layout: &TextLayout) -> Vec<(u32, f32)> {
    let mut glyphs = Vec::new();
    layout.for_each_glyph(|glyph| glyphs.push((glyph.glyph_id, glyph.x)));
    glyphs
}
