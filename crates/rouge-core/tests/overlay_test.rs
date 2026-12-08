use crate::common::below;
use rouge_core::testing::TestResult;
use rouge_core::{Placed, Placement, Point, Rect, RectFence, Size};

#[test]
fn placement_keeps_its_side_flips_when_short_of_room_and_clamps_into_the_window() -> TestResult {
    let place = |target: Rect| below(target).origin(target);
    assert_eq!(
        place(Rect::new(20.0, 100.0, 60.0, 20.0)),
        Point::new(20.0, 124.0)
    );
    assert_eq!(
        place(Rect::new(20.0, 250.0, 60.0, 20.0)),
        Point::new(20.0, 186.0),
        "flips above a trigger near the bottom edge"
    );
    assert_eq!(
        place(Rect::new(20.0, -60.0, 60.0, 20.0)),
        Point::new(20.0, 0.0),
        "clamps to the top edge once the trigger has scrolled past it"
    );
    assert_eq!(
        place(Rect::new(180.0, 100.0, 20.0, 20.0)),
        Point::new(120.0, 124.0),
        "shifts along the cross axis to stay inside"
    );
    assert_eq!(
        below(Rect::new(20.0, 100.0, 60.0, 20.0)).max_size,
        Size::new(200.0, 176.0)
    );
    Ok(())
}

#[test]
fn placement_steps_around_an_occluded_side() -> TestResult {
    let target = Rect::new(20.0, 100.0, 60.0, 20.0);
    let covered = [Rect::new(0.0, 120.0, 200.0, 180.0)];
    let placed = Placement::Below.solve(target, PANEL, WINDOW, GAP, &covered);
    assert_eq!(placed.origin(target), Point::new(20.0, 36.0));
    Ok(())
}

#[test]
fn every_target_inside_the_safe_fence_keeps_the_side_the_size_and_the_clearance() -> TestResult {
    let panels = [
        PANEL,
        Size::new(40.5, 140.25),
        Size::new(150.0, 30.75),
        Size::new(80.0, 200.0),
        Size::new(220.0, 50.0),
    ];
    let targets = [Size::new(60.0, 20.0), Size::ZERO];
    let covers: [&[Rect]; 3] = [
        &[],
        &[Rect::new(0.0, 200.0, 200.0, 100.0)],
        &[
            Rect::new(120.0, 0.0, 80.0, 120.0),
            Rect::new(0.0, 260.0, 60.0, 40.0),
        ],
    ];
    let mut checked = 0;
    for side in SIDES {
        for panel in panels {
            for size in targets {
                for avoid in covers {
                    for origin in grid(Rect::new(-60.0, -60.0, 300.0, 400.0), 30.0, 31.0) {
                        let from = Rect { origin, size };
                        let placed = side.solve(from, panel, WINDOW, GAP, avoid);
                        assert!(
                            placed.safe.contains(origin),
                            "{side:?} {panel:?} at {from:?}"
                        );
                        let reach = Rect::new(origin.x - 90.0, origin.y - 120.0, 180.0, 240.0);
                        let inside = grid(reach, 12.0, 10.0).filter(|to| placed.safe.contains(*to));
                        for to in inside {
                            let target = Rect { origin: to, size };
                            let fresh = side.solve(target, panel, WINDOW, GAP, avoid);
                            let case = format!("{side:?} {panel:?} {from:?} -> {to:?} {avoid:?}");
                            assert_eq!(
                                (fresh.side, fresh.offset, fresh.within),
                                (placed.side, placed.offset, placed.within),
                                "the same placement: {case}"
                            );
                            assert_eq!(
                                fitted(panel, fresh.max_size),
                                fitted(panel, placed.max_size),
                                "the same size: {case}"
                            );
                            assert!(
                                !clear(&placed, from, panel, avoid)
                                    || clear(&placed, target, panel, avoid),
                                "still clear: {case}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 100_000, "{checked} targets checked");
    Ok(())
}

#[test]
fn a_scrolling_trigger_crosses_the_safe_fence_only_where_its_panel_flips() -> TestResult {
    for side in SIDES {
        let mut fence: Option<RectFence> = None;
        let mut flips = Vec::new();
        for step in 0..=1200 {
            let at = -100.0 + step as f32 * 0.5;
            let origin = if matches!(side, Placement::Below | Placement::Above) {
                Point::new(20.0, at)
            } else {
                Point::new(at - 100.0, 100.0)
            };
            if fence.is_some_and(|fence| fence.contains(origin)) {
                continue;
            }
            let target = Rect {
                origin,
                size: Size::new(20.0, 20.0),
            };
            let placed = side.solve(target, PANEL, WINDOW, GAP, &[]);
            flips.push(placed.side);
            fence = Some(placed.safe);
        }
        assert_eq!(flips.len(), 2, "{side:?} wakes once to flip: {flips:?}");
        assert_ne!(flips[0], flips[1], "{side:?} wakes only to flip: {flips:?}");
    }
    Ok(())
}

const WINDOW: Size = Size::new(200.0, 300.0);
const PANEL: Size = Size::new(80.0, 60.0);
const GAP: f32 = 4.0;
const SIDES: [Placement; 4] = [
    Placement::Below,
    Placement::Above,
    Placement::Right,
    Placement::Left,
];

fn grid(area: Rect, dx: f32, dy: f32) -> impl Iterator<Item = Point> {
    let columns = (area.size.width / dx) as usize;
    let rows = (area.size.height / dy) as usize;
    (0..=columns).flat_map(move |column| {
        (0..=rows).map(move |row| area.origin + Point::new(column as f32 * dx, row as f32 * dy))
    })
}

fn fitted(panel: Size, max: Size) -> Size {
    Size::new(panel.width.min(max.width), panel.height.min(max.height))
}

fn clear(placed: &Placed, target: Rect, panel: Size, avoid: &[Rect]) -> bool {
    let shown = Rect {
        origin: placed.origin(target),
        size: panel,
    };
    avoid.iter().all(|page| shown.intersect(page).is_empty())
}
