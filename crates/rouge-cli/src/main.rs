#[cfg(unix)]
mod ui;

use clap::{Parser, Subcommand};
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "rouge", version, about = "Tools for Rouge apps")]
struct Cli {
    #[command(subcommand)]
    tool: Tool,
}

#[derive(Subcommand)]
enum Tool {
    #[cfg(unix)]
    #[command(about = "Watch and drive a running app built with the `devtools` feature")]
    Ui(ui::Ui),
}

fn main() -> ExitCode {
    match Cli::parse().tool {
        #[cfg(unix)]
        Tool::Ui(ui) => ui.run(),
    }
}
