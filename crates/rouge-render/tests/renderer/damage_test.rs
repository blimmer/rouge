use crate::common::{
    BLUE, Canvas, Draw, GLASS_PIXELS, RED, TestResult, WHITE, backdrop, full, moved, quads,
    render_layers_on, split_scene, square, under_glass, wide_glass,
};
use Expect::{Below, Blurs, Damaged, Held, Released, Reused};
use rouge_render::headless::assert_near;
use rouge_render::{
    Color, DrawList, EffectDraw, Glass, Quad, Rect, RenderMemory, RenderStats, blur_reach,
};
use std::error::Error;
use std::mem::replace;

#[test]
fn sustained_large_damage_draws_straight_into_the_target() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let panel = canvas.add(quads([Quad::new(
        Rect::new(0.0, 0.0, 60.0, 60.0),
        Color::RED,
    )]));
    let mark = canvas.add(square(Color::BLUE));
    let mut shown = Color::RED;
    let mut frame = |canvas: &mut Canvas, color: Color, x: f32| -> Result<_, Box<dyn Error>> {
        let bounds = Rect::new(0.0, 0.0, 60.0, 60.0);
        if replace(&mut shown, color) != color {
            *canvas.list(panel)? = quads([Quad::new(bounds, color)]);
        }
        let layers = [Draw::new(panel), moved(mark, x, 0.0)];
        let stats = canvas.frame(&layers);
        let expected = render_layers_on(64, Color::WHITE, |fresh| {
            let panel = fresh.add(quads([Quad::new(bounds, color)]));
            let mark = fresh.add(square(Color::BLUE));
            vec![Draw::new(panel), moved(mark, x, 0.0)]
        })?;
        assert!(
            canvas.image()?.pixels == expected.pixels,
            "{color:?} at {x}"
        );
        Ok((stats.direct, stats.damaged, canvas.memory().scene))
    };
    let (full, held) = (64 * 64, 64 * 64 * 4);
    assert_eq!(
        frame(&mut canvas, Color::RED, 0.0)?,
        (0, full, held),
        "the first frame"
    );
    assert_eq!(
        frame(&mut canvas, Color::GREEN, 0.0)?,
        (1, full, 0),
        "a second one draws without a scene"
    );
    assert_eq!(frame(&mut canvas, Color::RED, 0.0)?, (1, full, 0));
    assert_eq!(
        frame(&mut canvas, Color::RED, 4.0)?,
        (0, full, held),
        "a small change redraws and rebuilds the scene in full"
    );
    let (direct, damaged, scene) = frame(&mut canvas, Color::RED, 8.0)?;
    assert!(
        direct == 0 && damaged < full && scene == held,
        "and then only what changed"
    );
    Ok(())
}

#[test]
fn a_resize_goes_straight_into_the_target_until_it_settles() -> TestResult {
    let cases = [
        (
            [
                (64, 0.0),
                (60, 0.0),
                (56, 0.0),
                (52, 0.0),
                (52, 4.0),
                (52, 8.0),
            ],
            [0, 1, 1, 1, 0, 0],
            52u64,
        ),
        (
            [
                (64, 0.0),
                (64, 4.0),
                (60, 4.0),
                (56, 4.0),
                (56, 8.0),
                (56, 12.0),
            ],
            [0, 0, 1, 1, 0, 0],
            56u64,
        ),
    ];
    for (case, (frames, direct, settled)) in cases.into_iter().enumerate() {
        let stats = Canvas::check_sized_frames(1.0, Color::WHITE, frames, |canvas| {
            let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
            move |x| [Draw::new(scene), moved(mark, x, 0.0)]
        })
        .map_err(|error| format!("case {case}: {error}"))?;
        let drawn: Vec<_> = stats.iter().map(|(stats, _)| stats.direct).collect();
        assert_eq!(drawn, direct, "case {case}");
        assert_eq!(
            stats[4].0.damaged,
            settled * settled,
            "case {case}: the first settled frame is whole"
        );
        assert!(
            stats[5].0.damaged < settled * settled / 4,
            "case {case}: {}",
            stats[5].0.damaged
        );
    }
    Ok(())
}

#[test]
fn a_backdrop_that_is_not_blurred_again_lets_frames_go_straight_into_the_target() -> TestResult {
    let glass = wide_glass(Rect::new(16.0, 16.0, 160.0, 160.0));
    let stats = Canvas::check_frames(
        256,
        1.0,
        Color::WHITE,
        [(0, 100.0), (1, 100.0), (2, 100.0), (2, 104.0), (2, 108.0)],
        |canvas| {
            let frame = under_glass(canvas, &[&glass]);
            let veils = [Color::RED, Color::GREEN, Color::BLUE].map(|color| {
                let color = Color { a: 0.5, ..color };
                let veil = Quad::new(Rect::new(0.0, 0.0, 256.0, 256.0), color);
                canvas.add(quads([veil]))
            });
            move |(veil, x): (usize, f32)| {
                let mut layers = frame((1.0, x, 100.0));
                layers.push(Draw::new(veils[veil]));
                layers
            }
        },
    )?;
    assert_eq!(stats.map(|stats| stats.direct), [0, 1, 1, 0, 0]);
    assert_eq!(stats.map(|stats| stats.backdrop_blurs), [1, 0, 0, 1, 1]);
    assert_eq!(stats[3].damaged, 256 * 256, "the scene is built again");
    assert!(
        stats[4].damaged < GLASS_PIXELS / 2,
        "and the glass keeps what is behind it: {}",
        stats[4].damaged
    );
    Ok(())
}

#[test]
fn a_frame_that_reads_the_scene_is_not_drawn_straight_into_the_target() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let panel = canvas.add(square(Color::RED));
    let glass = Draw {
        backdrop: Some(backdrop(Rect::new(0.0, 0.0, 32.0, 32.0), 4.0)),
        ..Draw::default()
    };
    for color in [Color::RED, Color::GREEN, Color::RED] {
        *canvas.list(panel)? = quads([Quad::new(Rect::new(0.0, 0.0, 60.0, 60.0), color)]);
        let stats = canvas.frame(&[Draw::new(panel), glass.clone()]);
        assert_eq!(stats.direct, 0, "glass samples the retained scene");
    }
    Ok(())
}

#[test]
fn an_opaque_quad_covering_the_window_becomes_the_clear_color() -> TestResult {
    let mut canvas = Canvas::new(100, 1.0, Color::WHITE)?;
    let background = canvas.add(quads([full(Color::RED)]));
    let mark = canvas.add(square(Color::BLUE));
    let stats = canvas.frame(&[Draw::new(background)]);
    assert_eq!(stats.draw_calls, 0, "nothing is drawn over the clear");
    assert_near(canvas.image()?.pixel(50, 50), RED, "the background");

    let stats = canvas.frame(&[Draw::new(background), moved(mark, 40.0, 40.0)]);
    assert!(stats.damaged < 100 * 100, "a partial redraw");
    let image = canvas.image()?;
    assert_near(image.pixel(55, 55), BLUE, "the mark");
    assert_near(image.pixel(10, 10), RED, "the background around it");

    let translucent = Color {
        a: 0.5,
        ..Color::RED
    };
    *canvas.list(background)? = quads([full(translucent)]);
    let stats = canvas.frame(&[Draw::new(background)]);
    assert_eq!(stats.draw_calls, 1, "a translucent quad is blended");
    *canvas.list(background)? = quads([Quad::new(Rect::new(0.0, 0.0, 90.0, 100.0), Color::RED)]);
    let stats = canvas.frame(&[Draw::new(background)]);
    assert_eq!(stats.draw_calls, 1, "and so is one that leaves a gap");
    assert_eq!(canvas.image()?.pixel(95, 50), WHITE);
    Ok(())
}

#[test]
fn a_frame_redraws_only_what_changed_and_matches_a_full_redraw() -> TestResult {
    let [first, moved_once, unchanged] =
        Canvas::check_frames(64, 1.0, Color::WHITE, [0.0, 4.0, 4.0], |canvas| {
            let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
            move |x| [Draw::new(scene), moved(mark, x, 0.0)]
        })?;

    assert_eq!(first.damaged, 64 * 64, "the first frame is drawn whole");
    assert!(
        moved_once.damaged > 0 && moved_once.damaged < 64 * 64 / 4,
        "only around the mark: {}",
        moved_once.damaged
    );
    assert_eq!(unchanged.damaged, 0, "an unchanged frame redraws nothing");
    Ok(())
}

#[test]
fn a_small_change_encodes_only_the_layers_it_touches() -> TestResult {
    let [first, nudged] = Canvas::check_frames(256, 1.0, Color::WHITE, [0.0, 4.0], |canvas| {
        let marks: Vec<_> = (0..8).map(|_| canvas.add(square(Color::BLUE))).collect();
        let moving = canvas.add(square(Color::RED));
        move |x| {
            let row = marks.iter().enumerate();
            let mut layers: Vec<_> = row
                .map(|(i, mark)| moved(*mark, i as f32 * 30.0, 0.0))
                .collect();
            layers.push(moved(moving, x, 200.0));
            layers
        }
    })?;
    assert_eq!(first.draw_calls, 9, "the first frame draws every layer");
    assert_eq!(nudged.draw_calls, 1, "only the moved layer is encoded");
    Ok(())
}

#[test]
fn a_layer_moved_among_many_damages_what_it_does_alone() -> TestResult {
    let alone = Canvas::check_frames(256, 1.0, Color::WHITE, [100.0, 104.0], |canvas| {
        let moving = canvas.add(square(Color::RED));
        move |x| [moved(moving, x, 100.0)]
    })?;
    let among = Canvas::check_frames(256, 1.0, Color::WHITE, [100.0, 104.0], |canvas| {
        let dots: Vec<_> = (0..400)
            .map(|_| {
                canvas.add(quads([Quad::new(
                    Rect::new(0.0, 0.0, 4.0, 4.0),
                    Color::BLUE,
                )]))
            })
            .collect();
        let moving = canvas.add(square(Color::RED));
        move |x| {
            let at = |index: usize| ((index % 20) as f32 * 12.0, (index / 20) as f32 * 12.0);
            let mut layers: Vec<_> = (dots.iter().enumerate())
                .map(|(index, dot)| moved(*dot, at(index).0, at(index).1))
                .collect();
            layers.insert(200, moved(moving, x, 100.0));
            layers
        }
    })?;
    assert_eq!(among[1].damaged, alone[1].damaged);
    assert_eq!(
        among[1].damaged,
        28 * 24,
        "the old and new bounds of the mark"
    );
    Ok(())
}

#[test]
fn rearranged_layers_match_a_full_redraw() -> TestResult {
    let cases: [(&str, Color, Vec<Layout>, Checks); 3] = [
        (
            "a layer turning into a copy of its neighbours",
            Color::WHITE,
            vec![
                &[(0, 0.0, 0.0), (1, 5.0, 5.0), (0, 20.0, 0.0), (0, 0.0, 0.0)],
                &[(0, 0.0, 0.0), (1, 5.0, 5.0), (0, 0.0, 0.0), (0, 0.0, 0.0)],
                &[(0, 0.0, 0.0), (1, 5.0, 5.0), (0, 20.0, 0.0), (0, 0.0, 0.0)],
            ],
            vec![(1, Below(64 * 64))],
        ),
        (
            "swapping the order of unchanged layers",
            Color::WHITE,
            vec![
                &[(0, 0.0, 0.0), (1, 5.0, 5.0)],
                &[(1, 5.0, 5.0), (0, 0.0, 0.0)],
            ],
            vec![],
        ),
        (
            "removing a layer over a transparent clear",
            Color::TRANSPARENT,
            vec![&[(0, 0.0, 0.0), (1, 20.0, 20.0)], &[(0, 0.0, 0.0)]],
            vec![(1, Below(64 * 64))],
        ),
    ];
    for (case, clear, layouts, checks) in cases {
        let frames = layouts.into_iter().map(|layout| (64, layout));
        let checked = Canvas::check_sized_frames(1.0, clear, frames, |canvas| {
            let squares = [Color::RED, Color::BLUE].map(|color| canvas.add(square(color)));
            move |layout: Layout| {
                (layout.iter())
                    .map(|&(index, x, y)| moved(squares[index], x, y))
                    .collect::<Vec<_>>()
            }
        });
        check(case, checked, &checks)?;
    }
    Ok(())
}

#[test]
fn a_change_under_glass_redraws_only_what_the_glass_can_reach() -> TestResult {
    let glass = |bounds: Rect, blur: f32| Draw {
        backdrop: Some(backdrop(bounds, blur)),
        ..Draw::default()
    };
    let wide = Rect::new(16.0, 16.0, 224.0, 224.0);
    let refracting = Draw {
        backdrop: Some(EffectDraw::new(
            &Glass::new().blur(4.0).edge_width(14.0),
            wide,
        )),
        ..Draw::default()
    };
    let within = |scale: f32| Below((224.0 * scale) as u64 * (224.0 * scale) as u64 / 2);
    let clipped = Draw {
        scissor: Some(Rect::new(60.0, 60.0, 20.0, 40.0)),
        ..glass(Rect::new(60.0, 60.0, 40.0, 40.0), 6.0)
    };
    let overlapping = vec![
        glass(Rect::new(30.0, 30.0, 40.0, 40.0), 4.0),
        glass(Rect::new(55.0, 55.0, 40.0, 40.0), 4.0),
    ];
    let cases = [
        (
            "a mark moved under small glass",
            128,
            1.0,
            vec![glass(Rect::new(88.0, 88.0, 32.0, 32.0), 4.0)],
            [(0.0, 0.0), (70.0, 70.0)],
            vec![Blurs(1), Below(128 * 128)],
        ),
        (
            "a nudge under wide glass",
            256,
            1.0,
            vec![glass(wide, 4.0)],
            [(100.0, 100.0), (104.0, 100.0)],
            vec![Blurs(1), within(1.0)],
        ),
        (
            "a nudge under wide glass at twice the scale",
            512,
            2.0,
            vec![glass(wide, 4.0)],
            [(100.0, 100.0), (104.0, 100.0)],
            vec![Blurs(1), within(2.0)],
        ),
        (
            "a nudge at the edge of wide glass at twice the scale",
            512,
            2.0,
            vec![glass(wide, 4.0)],
            [(0.0, 100.0), (4.0, 100.0)],
            vec![Blurs(1), within(2.0)],
        ),
        (
            "a nudge at the edge of wide glass with a wide blur",
            512,
            2.0,
            vec![glass(wide, 16.0)],
            [(0.0, 100.0), (4.0, 100.0)],
            vec![Blurs(1), within(2.0)],
        ),
        (
            "a nudge at the edge of wide refracting glass",
            512,
            2.0,
            vec![refracting],
            [(0.0, 100.0), (4.0, 100.0)],
            vec![Blurs(1), within(2.0)],
        ),
        (
            "a change beside a clipped backdrop",
            128,
            1.0,
            vec![clipped],
            [(0.0, 50.0), (62.0, 50.0)],
            vec![],
        ),
        (
            "a change under overlapping backdrops",
            128,
            1.0,
            overlapping,
            [(0.0, 15.0), (20.0, 15.0)],
            vec![Blurs(2)],
        ),
    ];
    for (case, size, scale, glasses, path, checks) in cases {
        let frames = path.map(|point| (size, point));
        let checked = Canvas::check_sized_frames(scale, Color::WHITE, frames, |canvas| {
            let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
            let glasses = glasses.clone();
            move |(x, y)| {
                let mut layers = vec![Draw::new(scene), moved(mark, x, y)];
                layers.extend_from_slice(&glasses);
                layers
            }
        });
        let checks: Vec<_> = checks.into_iter().map(|expect| (1, expect)).collect();
        check(case, checked, &checks)?;
    }
    Ok(())
}

#[test]
fn a_small_change_under_glass_after_other_frames_matches_a_full_redraw() -> TestResult {
    let wide = wide_glass(Rect::new(16.0, 16.0, 224.0, 224.0));
    let narrow = wide_glass(Rect::new(16.0, 16.0, 112.0, 224.0));
    let lower = wide_glass(Rect::new(16.0, 16.0, 160.0, 160.0));
    let upper = wide_glass(Rect::new(80.0, 80.0, 160.0, 160.0));
    let clipped = Draw {
        scissor: Some(Rect::new(16.0, 16.0, 100.0, 224.0)),
        ..wide.clone()
    };
    let slots = [16.0, 80.0, 144.0].map(|x| wide_glass(Rect::new(x, 140.0, 96.0, 96.0)));
    let (half, quarter, window) = (GLASS_PIXELS / 2, GLASS_PIXELS / 4, 256 * 256);
    let mut cases = vec![
        (
            "a nudge and a move elsewhere after a full frame",
            vec![wide.clone()],
            vec![at(0.0, 100.0), at(4.0, 100.0), at(150.0, 40.0)],
            vec![
                (1, Blurs(1)),
                (1, Below(half)),
                (2, Blurs(1)),
                (2, Below(half)),
            ],
        ),
        (
            "a small change after the glass was drawn in full twice",
            vec![wide.clone()],
            vec![
                at(0.0, 100.0),
                at(0.0, 100.0).shade(0.5),
                at(0.0, 100.0),
                at(4.0, 100.0),
                at(8.0, 100.0),
            ],
            vec![
                (1, Released),
                (2, Released),
                (3, Damaged(window)),
                (3, Held),
                (4, Below(half)),
            ],
        ),
        (
            "a small change after a change beside the glass",
            vec![narrow.clone()],
            vec![at(200.0, 100.0), at(204.0, 100.0), at(40.0, 100.0)],
            vec![
                (0, Reused(0)),
                (1, Reused(1)),
                (2, Reused(0)),
                (2, Below(quarter)),
            ],
        ),
        (
            "a small change after a change beside glass that was drawn in full",
            vec![narrow],
            vec![
                at(200.0, 100.0),
                at(200.0, 100.0).shade(0.5),
                at(204.0, 100.0).shade(0.5),
                at(40.0, 100.0).shade(0.5),
                at(44.0, 100.0).shade(0.5),
            ],
            vec![
                (0, Reused(0)),
                (1, Reused(0)),
                (2, Reused(1)),
                (3, Reused(0)),
                (3, Damaged(window)),
                (4, Reused(0)),
                (4, Below(quarter)),
            ],
        ),
        (
            "a small change after a resize",
            vec![lower.clone()],
            vec![
                at(0.0, 100.0),
                at(4.0, 100.0),
                at(4.0, 100.0).size(200),
                at(8.0, 100.0).size(200),
            ],
            vec![(2, Damaged(200 * 200)), (3, Below(160 * 160 / 2))],
        ),
        (
            "small changes under overlapping glass after full frames",
            vec![lower, upper],
            vec![
                at(100.0, 100.0),
                at(100.0, 100.0).shade(0.5),
                at(104.0, 100.0).shade(0.5),
                at(104.0, 104.0).shade(0.5),
                at(104.0, 104.0),
                at(108.0, 104.0),
            ],
            vec![(5, Blurs(2)), (5, Below(window))],
        ),
        (
            "small changes under clipped glass after full frames",
            vec![clipped],
            vec![
                at(100.0, 100.0),
                at(100.0, 100.0).shade(0.5),
                at(104.0, 100.0).shade(0.5),
                at(108.0, 100.0).shade(0.5),
            ],
            vec![(3, Below(window))],
        ),
        (
            "glass coming and going between small changes",
            vec![wide],
            vec![
                at(0.0, 100.0).showing(0),
                at(0.0, 100.0),
                at(4.0, 100.0),
                at(4.0, 100.0).showing(0),
                at(8.0, 100.0).showing(0),
                at(8.0, 100.0),
                at(12.0, 100.0),
            ],
            vec![(2, Below(half)), (4, Below(half)), (6, Below(half))],
        ),
        (
            "glass taking another glass's slot",
            slots.to_vec(),
            [0b011, 0b110, 0b101, 0b111]
                .map(|shown| at(100.0, 100.0).showing(shown))
                .to_vec(),
            vec![],
        ),
    ];
    for (blur, near) in [(4.0, 40.0), (8.0, 24.0), (16.0, 0.0)] {
        let glass = |at: f32| Draw {
            backdrop: Some(backdrop(Rect::new(at, at, 100.0, 100.0), blur)),
            ..Draw::default()
        };
        cases.push((
            "a change under one glass near another it overlaps",
            vec![glass(16.0), glass(100.0)],
            [0.0, 4.0, 8.0, 12.0, 16.0]
                .map(|step| at(near + step, near + step))
                .to_vec(),
            vec![],
        ));
    }
    for (index, (case, glasses, steps, checks)) in cases.into_iter().enumerate() {
        let frames = steps.into_iter().map(|step| (step.size, step));
        let checked = Canvas::check_sized_frames(1.0, Color::WHITE, frames, |canvas| {
            let frame = under_glass(canvas, &[]);
            let glasses = glasses.clone();
            move |step: Step| {
                let mut layers = frame((step.shade, step.x, step.y));
                let shown = (glasses.iter().enumerate())
                    .filter(|(slot, _)| step.shown >> slot & 1 == 1)
                    .map(|(_, glass)| glass.clone());
                layers.extend(shown);
                layers
            }
        });
        check(&format!("case {index}, {case}"), checked, &checks)?;
    }
    Ok(())
}

#[test]
fn glass_redrawn_frame_after_frame_matches_a_full_redraw() -> TestResult {
    let in_part = [
        (1.0, 1.0, 0.0),
        (1.0, 0.8, 0.0),
        (1.0, 0.6, 0.0),
        (1.0, 0.4, 0.0),
        (1.0, 0.2, 0.0),
        (1.0, 0.2, 4.0),
        (1.0, 0.2, 8.0),
        (1.0, 0.2, 12.0),
    ];
    let in_full = [
        (1.0, 1.0, 0.0),
        (0.9, 0.8, 0.0),
        (0.8, 0.6, 0.0),
        (0.7, 0.4, 0.0),
        (0.6, 0.2, 0.0),
        (0.6, 0.2, 4.0),
    ];
    for (case, (size, scale, bounds, blur)) in VEILED_GLASS.into_iter().enumerate() {
        let window = u64::from(size) * u64::from(size);
        let blurred = (1..8).map(|frame| (frame, Blurs(1)));
        let partial = (1..5).chain([7]).map(|frame| (frame, Below(window)));
        let whole = (0..5).map(|frame| (frame, Damaged(window)));
        let sequences: [(&str, &[_], Vec<_>); 2] = [
            ("in part", &in_part, blurred.chain(partial).collect()),
            ("in full", &in_full, whole.chain([(5, Blurs(1))]).collect()),
        ];
        for (how, steps, checks) in sequences {
            let frames = steps.iter().map(|step| (size, *step));
            let checked = Canvas::check_sized_frames(scale, Color::WHITE, frames, |canvas| {
                veiled_glass(canvas, size as f32 / scale, scale, bounds, blur)
            });
            check(&format!("case {case} redrawn {how}"), checked, &checks)?;
        }
    }
    Ok(())
}

#[test]
fn glass_sliding_and_growing_over_stripes_matches_a_full_redraw() -> TestResult {
    for blur in [4.0, 16.0, 24.0] {
        let stats = Canvas::check_frames(
            512,
            1.0,
            Color::WHITE,
            [
                (0.0, 0.0),
                (3.0, 0.0),
                (6.0, 0.0),
                (7.0, 5.0),
                (13.0, 5.0),
                (13.0, 9.0),
            ],
            |canvas| sliding_glass(canvas, blur),
        )
        .map_err(|error| format!("blur {blur}: {error}"))?;
        for (frame, stats) in stats.iter().enumerate().skip(1) {
            assert!(
                stats.damaged < 512 * 512,
                "blur {blur} frame {frame}: {}",
                stats.damaged
            );
        }
    }
    Ok(())
}

type Layout = &'static [(usize, f32, f32)];

type Checks = Vec<(usize, Expect)>;

#[derive(Clone, Copy, Debug)]
enum Expect {
    Damaged(u64),
    Below(u64),
    Blurs(u32),
    Reused(u32),
    Held,
    Released,
}

fn check(
    case: &str,
    checked: Result<Vec<(RenderStats, RenderMemory)>, Box<dyn Error>>,
    checks: &[(usize, Expect)],
) -> TestResult {
    let frames = checked.map_err(|error| format!("{case}: {error}"))?;
    let kept = frames.first().map_or(0, |(_, memory)| memory.backdrops);
    for &(frame, expect) in checks {
        let (stats, memory) = frames.get(frame).ok_or("no such frame")?;
        let met = match expect {
            Damaged(pixels) => stats.damaged == pixels,
            Below(pixels) => stats.damaged > 0 && stats.damaged < pixels,
            Blurs(blurs) => stats.backdrop_blurs == blurs,
            Reused(reused) => stats.backdrops_reused == reused,
            Held => memory.backdrops == kept,
            Released => memory.backdrops < kept / 2,
        };
        assert!(
            met,
            "{case}: frame {frame} is not {expect:?}: {stats:?} holding {} of {kept} backdrop bytes",
            memory.backdrops
        );
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
struct Step {
    size: u32,
    shade: f32,
    x: f32,
    y: f32,
    shown: u8,
}

fn at(x: f32, y: f32) -> Step {
    Step {
        size: 256,
        shade: 1.0,
        x,
        y,
        shown: u8::MAX,
    }
}

impl Step {
    fn shade(self, shade: f32) -> Self {
        Step { shade, ..self }
    }

    fn size(self, size: u32) -> Self {
        Step { size, ..self }
    }

    fn showing(self, shown: u8) -> Self {
        Step { shown, ..self }
    }
}

const VEILED_GLASS: [(u32, f32, Rect, f32); 6] = [
    (256, 1.0, Rect::new(77.0, 69.0, 90.0, 100.0), 8.0),
    (256, 1.0, Rect::new(81.0, 73.0, 94.0, 102.0), 8.0),
    (400, 1.0, Rect::new(139.0, 131.0, 50.0, 70.0), 32.0),
    (400, 1.0, Rect::new(129.0, 161.0, 62.0, 62.0), 32.0),
    (400, 2.0, Rect::new(69.0, 67.0, 25.0, 35.0), 16.0),
    (250, 1.0, Rect::new(13.0, 150.0, 60.0, 60.0), 16.0),
];

fn stripes(size: f32) -> DrawList {
    quads((0..(size as u32).div_ceil(16)).map(|stripe| {
        let shade = if stripe % 2 == 0 {
            Color::BLACK
        } else {
            Color::WHITE
        };
        Quad::new(Rect::new(stripe as f32 * 16.0, 0.0, 16.0, size), shade)
    }))
}

fn veiled_glass(
    canvas: &mut Canvas,
    size: f32,
    scale: f32,
    bounds: Rect,
    blur: f32,
) -> impl Fn((f32, f32, f32)) -> Vec<Draw> + use<> {
    let window = Rect::new(0.0, 0.0, size, size);
    let reach = blur_reach(blur * scale) / scale;
    let read = bounds.inflate(reach).intersect(&window);
    let outer = read.inflate(reach).intersect(&window);
    let ring = outer.around(&read).map(|rect| Quad::new(rect, Color::BLUE));
    let background = canvas.add(stripes(size));
    let veil = canvas.add(quads([Quad::new(read, Color::GREEN)]));
    let mark = canvas.add(square(Color::RED));
    let above = canvas.add(quads(ring));
    let tint = Color::new(1.0, 0.0, 1.0, 0.6);
    let glass = Draw {
        backdrop: Some(EffectDraw::new(
            &Glass::frosted(blur).edge_width(12.0).tint(tint),
            bounds,
        )),
        ..Draw::default()
    };
    move |(shade, veiled, x)| {
        let shaded = Draw {
            opacity: shade,
            ..Draw::new(background)
        };
        let veiled = Draw {
            opacity: veiled,
            ..Draw::new(veil)
        };
        vec![
            shaded,
            veiled,
            moved(mark, bounds.origin.x + x, bounds.origin.y),
            glass.clone(),
            Draw::new(above),
        ]
    }
}

fn sliding_glass(canvas: &mut Canvas, blur: f32) -> impl Fn((f32, f32)) -> Vec<Draw> + use<> {
    let background = canvas.add(stripes(512.0));
    move |(x, grow)| {
        let glass = Draw {
            backdrop: Some(backdrop(
                Rect::new(150.0 + x, 170.0, 150.0 + grow, 140.0 + grow),
                blur,
            )),
            ..Draw::default()
        };
        vec![Draw::new(background), glass]
    }
}
