use rouge::prelude::*;
use rouge::webview::{WebContent, web_page};
use rouge::widgets::tokens::Space;
use rouge::widgets::{Artboard, UiStyles, board};
use rouge::{App, AppError, WindowOptions};

fn main() -> Result<(), AppError> {
    let options = WindowOptions::default()
        .title("Rouge • Artboards")
        .size(1280.0, 820.0);
    App::new().window(options, review).run()
}

fn review() -> impl View {
    let pricing = || web_page(WebContent::html(include_str!("shared/artifact.html")));
    let artboards = vec![
        Artboard::new("monthly", "Monthly", pricing()),
        Artboard::new("yearly", "Yearly", pricing()),
    ];
    view! {
        <div size_full flex col bg=Role::Canvas>
            <div flex_none p=Space::X3 bg=Role::Chrome>
                <text title primary>"Pricing review"</text>
                <text small muted>"Click a page and switch to yearly pricing. Click away, pan or zoom, then return to the same page."</text>
            </div>
            <board artboards flex_1 min_h=0.0/>
        </div>
    }
}
