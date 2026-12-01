#![cfg(not(target_arch = "wasm32"))]

use crate::common::TestResult;
use rouge_bench::bench::play;
use rouge_bench::scenarios::Case;

#[test]
fn setup_frames_count_towards_nothing() -> TestResult {
    let case = Case::exact("rows_select@100")?;
    let metrics = play(&case)?;
    assert_eq!(metrics["frames"], 25.0);
    assert_eq!(metrics["frame.elements_created"], 0.0);
    assert_eq!(metrics["frame.text.shapes"], 0.0);
    assert_eq!(metrics["frame.layouts"], 0.0);
    assert_eq!(metrics["frame.patches"], 2.0);
    Ok(())
}

#[test]
fn glass_scenarios_build_no_pipelines_once_the_bundled_effects_are_warmed() -> TestResult {
    for name in ["glass_panels", "glass_scroll"] {
        let metrics = play(&Case::exact(name)?)?;
        assert!(metrics["frames"] > 0.0, "{name}");
    }
    Ok(())
}

#[test]
fn streamed_glyphs_keep_drawing_in_a_bounded_atlas() -> TestResult {
    let metrics = play(&Case::exact("glyph_stream@240")?)?;
    assert_eq!(metrics["frames"], 240.0);
    assert!(
        metrics["frame.atlas_repacks"] > 0.0,
        "the stream fills the atlas"
    );
    Ok(())
}

#[test]
fn measured_frames_count_their_own_work() -> TestResult {
    let case = Case::exact("rows_create@1")?;
    let metrics = play(&case)?;
    assert_eq!(metrics["frame.elements_created"], 10.0);
    assert!(metrics["heap.allocations"] > 0.0);
    Ok(())
}

#[test]
fn partial_rows_and_odd_mount_sizes_keep_the_remaining_elements() -> TestResult {
    let elements = |name| -> TestResult<f64> {
        let metrics = play(&Case::exact(name)?)?;
        Ok(metrics["frame.elements"])
    };
    assert_eq!(elements("mount@3")? - elements("mount@2")?, 1.0);
    assert_eq!(
        elements("layout_nested@7")? - elements("layout_nested@6")?,
        3.0
    );
    Ok(())
}

#[test]
fn layout_free_frames_compute_no_layout_and_visit_no_bounds() -> TestResult {
    let metrics = play(&Case::exact("rows_select@100")?)?;
    assert_eq!(metrics["frame.layout_computations"], 0.0);
    assert_eq!(metrics["frame.bounds_visited"], 0.0);
    assert!(metrics["frame.elements_painted"] > 0.0);
    Ok(())
}

#[test]
fn relayout_frames_report_their_layout_work_and_phase_timings() -> TestResult {
    let metrics = play(&Case::exact("layout_nested@100")?)?;
    assert!(metrics["frame.layout_computations"] > 0.0);
    assert!(metrics["frame.bounds_visited"] >= metrics["frame.elements"]);
    assert!(metrics["ms.phase.layout"] > 0.0);
    assert!(metrics["ms.cpu.p90"] >= metrics["ms.cpu"]);
    assert!((0.0..=1.0).contains(&metrics["budget.missed"]));
    Ok(())
}

#[test]
fn typing_into_a_code_editor_costs_the_same_at_any_file_size() -> TestResult {
    let small = play(&Case::exact("code_editor_typing@1000")?)?;
    let large = play(&Case::exact("code_editor_typing@100000")?)?;
    for key in [
        "frame.elements_created",
        "frame.elements_removed",
        "frame.layouts",
        "frame.layer_paints",
        "frame.patches",
        "frame.text.shapes",
        "frame.elements",
    ] {
        assert_eq!(small[key], large[key], "{key}");
    }
    for key in ["heap.allocations", "heap.bytes"] {
        assert!(
            large[key] <= small[key] * 1.25 + 64.0,
            "{key}: {} at 1k lines, {} at 100k",
            small[key],
            large[key]
        );
    }
    assert!(large["frame.elements"] < 1_000.0);
    Ok(())
}
