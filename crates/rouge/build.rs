use std::env::{var, var_os};

fn main() {
    println!("cargo::rustc-check-cfg=cfg(devtools)");
    let wanted = var_os("CARGO_FEATURE_DEVTOOLS").is_some();
    let unix = var_os("CARGO_CFG_UNIX").is_some();
    let os = var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if wanted && unix && os != "android" && os != "ios" {
        println!("cargo::rustc-cfg=devtools");
    }
}
