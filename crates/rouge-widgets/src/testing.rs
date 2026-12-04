use crate::fonts::standalone_fonts;
use rouge_core::testing::TestUiBuilder;
use rouge_theme::UiPalette;

pub fn component_test() -> TestUiBuilder {
    TestUiBuilder::default()
        .system_fonts(false)
        .fonts(standalone_fonts())
        .palette(UiPalette::default())
}
