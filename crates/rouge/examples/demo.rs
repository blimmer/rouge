#[path = "shared/mod.rs"]
mod shared;

use rouge::AppError;
use rouge::core::testing::{TestError, TestUi, TestUiBuilder};
use rouge::prelude::*;
use rouge::render::GpuError;
use shared::counter_view::counter;
use shared::diff::{Patch, SAMPLE, diff_view};
use shared::effects_view::{Ripple, effects_demo};
use shared::glass_view::glass;
use shared::motion_view::motion_demo;
use shared::settings_view::settings;
use std::env::args;
use std::fs::read_to_string;
use std::io::{Error as IoError, read_to_string as read_all, stdin};
use thiserror::Error;

const SCALE: f32 = 2.0;
const DARK: Color = Color::rgb(0x1e1e2e);

#[derive(Debug, Error)]
enum DemoError {
    #[error("failed to read or write a file: {0}")]
    Io(#[from] IoError),
    #[error(transparent)]
    App(#[from] AppError),
    #[error(transparent)]
    Gpu(#[from] GpuError),
    #[error(transparent)]
    Test(#[from] TestError),
}

struct Demo {
    name: &'static str,
    size: (f32, f32),
    root: fn(Option<&str>) -> AnyView,
    shots: fn(&mut TestUi) -> Result<(), DemoError>,
}

const DEMOS: [Demo; 6] = [
    Demo {
        name: "counter",
        size: (560.0, 360.0),
        root: |_| counter().into_any(),
        shots: counter_shots,
    },
    Demo {
        name: "glass",
        size: (600.0, 380.0),
        root: |_| glass(signal(false)).into_any(),
        shots: glass_shots,
    },
    Demo {
        name: "effects",
        size: (860.0, 300.0),
        root: |_| effects_demo(signal(false)).into_any(),
        shots: effects_shots,
    },
    Demo {
        name: "motion",
        size: (760.0, 480.0),
        root: |_| motion_demo().into_any(),
        shots: motion_shots,
    },
    Demo {
        name: "diff",
        size: (1280.0, 800.0),
        root: |patch| diff_view(Patch::parse(patch.unwrap_or(SAMPLE))),
        shots: diff_shots,
    },
    Demo {
        name: "settings",
        size: (560.0, 520.0),
        root: |_| settings().into_any(),
        shots: settings_shots,
    },
];

fn main() -> Result<(), DemoError> {
    let name = args().nth(1).unwrap_or_default();
    if name == "--snapshot" {
        return snapshot(&args().nth(2).unwrap_or_else(|| ".".into()));
    }
    let Some(demo) = DEMOS.iter().find(|demo| demo.name == name) else {
        let names = DEMOS.map(|demo| demo.name).join(" | ");
        println!("usage: demo <{names}> [patch | -]  or  demo --snapshot [dir]");
        return Ok(());
    };
    let input = match args().nth(2).as_deref() {
        None => None,
        Some("-") => Some(read_all(stdin())?),
        Some(path) => Some(read_to_string(path)?),
    };
    let options = WindowOptions::default()
        .title(format!("Rouge {name}"))
        .size(demo.size.0, demo.size.1);
    Ok(App::new()
        .effect::<Ripple>()
        .window(options, move || (demo.root)(input.as_deref()))
        .run()?)
}

fn snapshot(dir: &str) -> Result<(), DemoError> {
    let _entered = Runtime::new().enter();
    for demo in &DEMOS {
        let mut ui = TestUiBuilder::default()
            .size(demo.size.0, demo.size.1)
            .scale(SCALE)
            .clear(DARK)
            .build(|| (demo.root)(None));
        ui.shots_into(dir);
        (demo.shots)(&mut ui)?;
    }
    Ok(())
}

fn save(ui: &mut TestUi, name: &str) -> Result<(), DemoError> {
    println!("wrote {}", ui.shot(name)?);
    Ok(())
}

fn counter_shots(ui: &mut TestUi) -> Result<(), DemoError> {
    save(ui, "counter-0")?;
    for _ in 0..6 {
        ui.click(Point::new(346.0, 266.0));
    }
    ui.run(0.1);
    save(ui, "counter-6")
}

fn glass_shots(ui: &mut TestUi) -> Result<(), DemoError> {
    save(ui, "glass-rest")?;
    ui.click(Point::new(300.0, 120.0));
    ui.run(0.1);
    save(ui, "glass-springing")
}

fn effects_shots(ui: &mut TestUi) -> Result<(), DemoError> {
    save(ui, "effects-off")?;
    ui.click(Point::new(80.0, 200.0));
    ui.pointer_moved(Point::new(300.0, 170.0));
    ui.pointer_down(PointerButton::Primary);
    for step in 1..=10u8 {
        let travel = f32::from(step) * 6.0;
        ui.pointer_moved(Point::new(300.0 + travel * 2.0, 170.0 - travel));
        ui.advance(0.05);
    }
    ui.pointer_up(PointerButton::Primary);
    save(ui, "effects-on")
}

fn motion_shots(ui: &mut TestUi) -> Result<(), DemoError> {
    ui.run(1.0);
    save(ui, "motion-rest")?;
    ui.pointer_moved(Point::new(200.0, 300.0));
    ui.scroll(Point::new(0.0, -1_400_000.0));
    ui.click(Point::new(500.0, 64.0));
    ui.click(Point::new(600.0, 280.0));
    ui.click(Point::new(600.0, 180.0));
    ui.run(0.1);
    save(ui, "motion-moving")
}

fn diff_shots(ui: &mut TestUi) -> Result<(), DemoError> {
    save(ui, "diff-unified")?;
    ui.pointer_moved(Point::new(700.0, 400.0));
    ui.scroll(Point::new(0.0, -2610.0));
    ui.run(0.1);
    save(ui, "diff-scrolled")?;
    ui.click_on("diff-split")?;
    ui.run(0.5);
    save(ui, "diff-split")?;
    ui.click_on("diff-file-0")?;
    ui.click_on("diff-line-Split(0, 1)-New")?;
    ui.run(0.15);
    save(ui, "diff-selected")?;
    ui.click_on("diff-line-Split(0, 1)-New-comment")?;
    ui.type_text("Keep the shared key bindings in the public prelude.");
    ui.run(0.1);
    save(ui, "diff-comment")
}

fn settings_shots(ui: &mut TestUi) -> Result<(), DemoError> {
    ui.run(0.5);
    ui.click(Point::new(400.0, 100.0));
    ui.key_down(KeyEvent::typed("!"));
    ui.run(0.5);
    save(ui, "settings-general")?;
    for (name, tab, target) in [
        ("settings-dark", 120.0, (509.0, 107.0)),
        ("settings-modal", 200.0, (493.0, 150.0)),
    ] {
        ui.click(Point::new(tab, 18.0));
        ui.run(0.5);
        ui.click(Point::new(target.0, target.1));
        ui.run(0.5);
        save(ui, name)?;
    }
    Ok(())
}
