#![cfg(not(target_arch = "wasm32"))]

use crate::common::TestResult;
use serde_json::{Value, from_str, json, to_vec};
use std::fs::write;
use std::path::PathBuf;
use std::process::Command;
use tempfile::tempdir;

#[test]
fn reports_must_compare_the_same_work_before_scoring_it() -> TestResult {
    let dir = tempdir()?;
    let base = dir.path().join("base.json");
    let report = json!({"schema":1,"environment":"test", "passes":1,"cases":{"a":[{"frames":1,"ms.cpu":1.0,"ms.gpu_wait":0.3,"heap.allocations":2,"frame.layouts":1,"render.instance_bytes_uploaded":3,"memory.bytes":4}]}});
    write(&base, to_vec(&report)?)?;
    let check = |after: &Value, names: &[&str]| -> TestResult<(bool, String)> {
        let candidate = dir.path().join("after.json");
        write(&candidate, to_vec(after)?)?;
        let result = Command::new(env!("CARGO_BIN_EXE_rouge-bench"))
            .arg("compare")
            .arg(&base)
            .arg(candidate)
            .args(names)
            .output()?;
        Ok((result.status.success(), String::from_utf8(result.stderr)?))
    };
    assert!(check(&report, &[])?.0);
    assert!(!check(&report, &["missing"])?.0);
    for (path, value) in [
        ("/environment", json!("other")),
        ("/schema", json!(0)),
        ("/cases", json!({})),
        ("/cases/a", json!([])),
        ("/cases/a/0/frames", json!(2)),
    ] {
        let mut after = report.clone();
        *after.pointer_mut(path).ok_or("bad fixture path")? = value;
        assert!(!check(&after, &[])?.0);
    }
    for (key, value, same) in [
        ("ms.gpu_wait", json!(9.0), true),
        ("ms.cpu", json!(0.5), true),
        ("heap.allocations", json!(2.05), true),
        ("heap.allocations", json!(3), false),
        ("render.instance_bytes_uploaded", json!(2), false),
        ("frame.layouts", json!(2), false),
        ("memory.bytes", json!(5), false),
    ] {
        let mut after = report.clone();
        after["cases"]["a"][0][key] = value;
        assert_eq!(check(&after, &[])?.0, same, "{key}");
    }
    let mut worse = report.clone();
    worse["cases"]["a"][0]["ms.cpu"] = json!(1.5);
    assert!(!check(&worse, &[])?.0);
    worse["cases"]["a"][0]
        .as_object_mut()
        .ok_or("missing sample")?
        .remove("ms.cpu");
    assert!(check(&worse, &[])?.1.contains("ms.cpu"));
    Ok(())
}

#[test]
fn a_comparison_ends_in_one_verdict_line_and_can_be_read_as_json() -> TestResult {
    let dir = tempdir()?;
    let sample = json!({"frames":1,"ms.cpu":1.0,"ms.gpu_wait":0.3,"heap.allocations":2,"frame.layouts":1,"render.instance_bytes_uploaded":3,"memory.bytes":4});
    let report =
        |sample: &Value| json!({"schema":1,"environment":"test","passes":1,"cases":{"a":[sample]}});
    let mut slower = sample.clone();
    slower["ms.cpu"] = json!(1.5);
    slower["frame.layouts"] = json!(2);
    let (base, same, worse) = (
        dir.path().join("base.json"),
        dir.path().join("same.json"),
        dir.path().join("worse.json"),
    );
    write(&base, to_vec(&report(&sample))?)?;
    write(&same, to_vec(&report(&sample))?)?;
    write(&worse, to_vec(&report(&slower))?)?;
    let compare = |candidate: &PathBuf, flags: &[&str]| -> TestResult<String> {
        let result = Command::new(env!("CARGO_BIN_EXE_rouge-bench"))
            .arg("compare")
            .arg(&base)
            .arg(candidate)
            .args(flags)
            .output()?;
        Ok(String::from_utf8(result.stdout)?)
    };
    let last = |output: String| output.lines().last().map(str::to_owned);
    assert_eq!(
        last(compare(&same, &[])?),
        Some("verdict ok: 1 cases, 0 regressions, 0 changed".to_owned())
    );
    assert_eq!(
        last(compare(&worse, &[])?),
        Some("verdict WORSE: 1 cases, 1 regressions, 1 changed".to_owned())
    );
    let parsed: Value = from_str(&compare(&worse, &["--json"])?)?;
    assert_eq!(parsed["worse"], json!(true));
    assert_eq!(
        (&parsed["regressions"], &parsed["changed"]),
        (&json!(1), &json!(1))
    );
    let flagged: Vec<&Value> = parsed["findings"]
        .as_array()
        .ok_or("no findings")?
        .iter()
        .filter(|finding| !finding["verdict"].is_null())
        .collect();
    assert_eq!(flagged.len(), 2);
    assert_eq!(flagged[0]["key"], json!("frame.layouts"));
    Ok(())
}
