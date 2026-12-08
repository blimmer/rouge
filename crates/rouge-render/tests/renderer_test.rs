use crate::common::{
    BLACK, BLUE, CLEAR, Canvas, Draw, GREEN, INSTANCE_BYTES, RED, TestResult, WHITE, backdrop,
    checker, faded_group, full, moved, quads, render_layers, split_scene, square,
};
use rouge_render::headless::{Image, assert_near};
use rouge_render::testing::{Pattern, TestSurface};
use rouge_render::{
    Affine, AlphaMode, Atlas, Blur, Color, Corners, DrawList, Edges, EffectDraw, Glass, GpuError,
    ImageData, ImageQuad, Inputs, Origin, Pixels, Point, Quad, Rect, ShaderEffect, Shadow, Sprite,
    Warmup, blur_reach,
};
use std::error::Error;
use std::f32::consts::FRAC_PI_4;
use std::slice::from_ref;

#[test]
fn solid_quad_fills_exactly_its_bounds() -> Result<(), GpuError> {
    let list = quads([Quad::new(Rect::new(10.0, 20.0, 30.0, 40.0), Color::RED)]);
    let img = render(1.0, 100, Color::TRANSPARENT, list)?;
    assert_near(img.pixel(10, 20), RED, "top-left inside");
    assert_near(img.pixel(39, 59), RED, "bottom-right inside");
    assert_near(img.pixel(25, 40), RED, "center");
    assert_near(img.pixel(9, 20), CLEAR, "left of quad");
    assert_near(img.pixel(10, 19), CLEAR, "above quad");
    assert_near(img.pixel(40, 59), CLEAR, "right of quad");
    assert_near(img.pixel(39, 60), CLEAR, "below quad");
    Ok(())
}

#[test]
fn scale_factor_maps_logical_to_device_pixels() -> Result<(), GpuError> {
    let list = quads([Quad::new(Rect::new(10.0, 10.0, 20.0, 20.0), Color::RED)]);
    let img = render(2.0, 100, Color::WHITE, list)?;
    assert_near(img.pixel(20, 20), RED, "device origin is doubled");
    assert_near(img.pixel(59, 59), RED, "device extent is doubled");
    assert_near(img.pixel(19, 19), WHITE, "outside");
    assert_near(img.pixel(60, 60), WHITE, "outside");
    Ok(())
}

#[test]
fn stacked_quads_meet_without_seams_at_fractional_scales() -> Result<(), GpuError> {
    let row = |index: u8, clipped: bool| {
        let bounds = Rect::new(0.0, f32::from(index) * 20.0, 100.0, 20.0);
        Quad {
            clip: if clipped { bounds } else { Rect::EVERYTHING },
            ..Quad::new(bounds, Color::RED)
        }
    };
    for clipped in [false, true] {
        let img = render(
            1.875,
            160,
            Color::BLACK,
            quads((0..4).map(|index| row(index, clipped))),
        )?;
        for y in 0..150 {
            assert_near(
                img.pixel(10, y),
                RED,
                &format!("row pixel {y}, clipped: {clipped}"),
            );
        }
        assert_near(img.pixel(10, 150), BLACK, "below the last row");
    }
    Ok(())
}

#[test]
fn translated_clipped_rows_share_device_pixel_edges() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(100, 1.0, Color::BLACK)?;
    let list = canvas.add(quads((0_u8..4).map(|index| {
        let bounds = Rect::new(0.0, f32::from(index) * 10.0, 20.0, 10.0);
        Quad {
            clip: bounds,
            ..Quad::new(bounds, Color::RED)
        }
    })));
    for (transform, bottom) in [(Affine::IDENTITY, 41), (Affine::scale(1.0, 2.0), 81)] {
        let mut layer = Draw::new(list);
        layer.transform = transform.then(&Affine::translate(0.0, 0.5));
        canvas.frame(&[layer]);
        let image = canvas.image()?;
        assert_eq!(image.pixel(10, 0), BLACK);
        for y in 1..bottom {
            assert_eq!(image.pixel(10, y), RED, "y={y}, transform={transform:?}");
        }
        assert_eq!(image.pixel(10, bottom), BLACK);
    }
    Ok(())
}

#[test]
fn rounded_corners_are_cut_and_antialiased() -> Result<(), GpuError> {
    let list = quads([Quad {
        corner_radii: Corners::all(50.0),
        ..full(Color::RED)
    }]);
    let img = render(1.0, 100, Color::TRANSPARENT, list)?;
    assert_near(img.pixel(50, 50), RED, "center of circle");
    assert_near(img.pixel(2, 2), CLEAR, "outside the rounded corner");
    assert_near(img.pixel(97, 97), CLEAR, "outside the opposite corner");
    assert_near(img.pixel(50, 0), RED, "top of circle");
    let partial = (0..50).any(|i| (17..240).contains(&img.pixel(i, i)[3]));
    assert!(partial, "expected an antialiased edge pixel");
    Ok(())
}

#[test]
fn per_corner_radii_are_independent() -> Result<(), GpuError> {
    let corner_radii = Corners {
        top_left: 40.0,
        ..Corners::ZERO
    };
    let img = render(
        1.0,
        100,
        Color::TRANSPARENT,
        quads([Quad {
            corner_radii,
            ..full(Color::RED)
        }]),
    )?;
    assert_near(img.pixel(3, 3), CLEAR, "rounded top-left");
    assert_near(img.pixel(96, 3), RED, "square top-right");
    assert_near(img.pixel(96, 96), RED, "square bottom-right");
    assert_near(img.pixel(3, 96), RED, "square bottom-left");
    Ok(())
}

#[test]
fn border_is_drawn_inside_bounds_with_per_side_widths() -> Result<(), GpuError> {
    let list = quads([Quad {
        border_color: Color::BLUE,
        border_widths: Edges {
            top: 10.0,
            right: 0.0,
            bottom: 4.0,
            left: 20.0,
        },
        ..full(Color::RED)
    }]);
    let img = render(1.0, 100, Color::TRANSPARENT, list)?;
    assert_near(img.pixel(50, 5), BLUE, "top border");
    assert_near(img.pixel(50, 12), RED, "just below top border");
    assert_near(img.pixel(10, 50), BLUE, "left border");
    assert_near(img.pixel(22, 50), RED, "just right of left border");
    assert_near(img.pixel(97, 50), RED, "no right border");
    assert_near(img.pixel(50, 97), BLUE, "bottom border");
    assert_near(img.pixel(50, 94), RED, "just above bottom border");
    Ok(())
}

#[test]
fn hairline_borders_are_whole_device_pixels_wherever_they_sit() -> Result<(), GpuError> {
    let boxed = |top: f32| Quad {
        border_color: Color::BLUE,
        border_widths: Edges {
            top: 1.0,
            ..Edges::ZERO
        },
        ..Quad::new(Rect::new(0.0, top, 100.0, 10.0), Color::RED)
    };
    let img = render(
        1.875,
        160,
        Color::BLACK,
        quads([0.0, 12.0, 24.0, 36.0, 48.0].map(boxed)),
    )?;
    assert_eq!(
        runs(column(&img), BLUE),
        vec![2; 5],
        "every border is 2 device pixels"
    );
    Ok(())
}

#[test]
fn lines_are_whole_device_pixels_wherever_they_sit() -> Result<(), GpuError> {
    let offsets = [0.0, 4.0, 8.0, 12.0, 16.0];
    let horizontal = offsets.map(|y| Quad::line(Rect::new(0.0, y, 100.0, 1.0), Color::BLUE));
    let vertical = offsets.map(|x| Quad::line(Rect::new(x, 0.0, 1.0, 100.0), Color::BLUE));
    let img = render(1.875, 160, Color::BLACK, quads(horizontal))?;
    assert_eq!(runs(column(&img), BLUE), vec![2; 5], "horizontal lines");
    let img = render(1.875, 160, Color::BLACK, quads(vertical))?;
    assert_eq!(runs(row(&img), BLUE), vec![2; 5], "vertical lines");
    Ok(())
}

#[test]
fn quads_keep_their_device_size_wherever_they_sit() -> Result<(), GpuError> {
    let strip = |top: f32| Quad::new(Rect::new(0.0, top, 100.0, 8.0), Color::RED);
    let img = render(
        1.875,
        160,
        Color::BLACK,
        quads([4.0, 16.0, 28.0, 40.0].map(strip)),
    )?;
    assert_eq!(
        runs(column(&img), RED),
        vec![15; 4],
        "8 logical pixels are 15 device pixels"
    );
    Ok(())
}

#[test]
fn translucent_quads_blend_in_gamma_space() -> Result<(), GpuError> {
    let list = quads([Quad::new(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        Color::BLACK.with_alpha(0.5),
    )]);
    let img = render(1.0, 10, Color::WHITE, list)?;
    assert_near(
        img.pixel(5, 5),
        [128, 128, 128, 255],
        "mid-gray as in CSS, not linear-light 188",
    );
    Ok(())
}

#[test]
fn clip_rect_limits_drawing() -> Result<(), GpuError> {
    let list = quads([Quad {
        clip: Rect::new(20.0, 30.0, 10.0, 10.0),
        ..full(Color::RED)
    }]);
    let img = render(1.0, 100, Color::TRANSPARENT, list)?;
    assert_near(img.pixel(20, 30), RED, "inside clip");
    assert_near(img.pixel(29, 39), RED, "inside clip");
    assert_near(img.pixel(19, 30), CLEAR, "outside clip");
    assert_near(img.pixel(30, 39), CLEAR, "outside clip");
    Ok(())
}

#[test]
fn later_primitives_draw_on_top_across_kinds() -> Result<(), GpuError> {
    let bounds = Rect::new(0.0, 0.0, 10.0, 10.0);
    let mut list = quads([Quad::new(bounds, Color::RED)]);
    list.push_shadow(Shadow::new(bounds, Color::BLACK, 0.0));
    list.push_quad(Quad::new(Rect::new(0.0, 0.0, 5.0, 10.0), Color::BLUE));
    let img = render(1.0, 10, Color::TRANSPARENT, list)?;
    assert_near(img.pixel(2, 5), BLUE, "last quad wins");
    assert_near(img.pixel(7, 5), BLACK, "the shadow covers the first quad");
    Ok(())
}

#[test]
fn shadow_is_soft_and_falls_off_with_distance() -> Result<(), GpuError> {
    let mut list = DrawList::new();
    list.push_shadow(Shadow {
        corner_radii: Corners::all(4.0),
        ..Shadow::new(Rect::new(40.0, 40.0, 40.0, 40.0), Color::BLACK, 16.0)
    });
    let img = render(1.0, 120, Color::TRANSPARENT, list)?;
    let alpha = |x, y| img.pixel(x, y)[3];
    assert!(
        alpha(60, 60) > 200,
        "dense in the middle, got {}",
        alpha(60, 60)
    );
    let edge = alpha(40, 60);
    assert!(
        (100..156).contains(&edge),
        "a Gaussian covers about half at the edge, got {edge}"
    );
    assert!(
        alpha(34, 60) < edge && alpha(34, 60) > alpha(26, 60),
        "monotonic falloff"
    );
    assert_eq!(alpha(5, 60), 0, "nothing far away");
    for (x, y) in [(79, 60), (60, 40), (60, 79)] {
        assert!(
            (i32::from(alpha(x, y)) - i32::from(edge)).abs() <= 12,
            "symmetry at {x},{y}"
        );
    }
    Ok(())
}

#[test]
fn alpha_sprites_are_tinted_and_pixel_exact() -> TestResult {
    let draw = |scale| {
        let mut canvas = Canvas::new(16, scale, Color::WHITE)?;
        let atlas = canvas.atlas();
        atlas.insert(&ImageData::alpha8(40, 9, vec![255; 360])?)?;
        let mask = atlas.insert(&ImageData::alpha8(3, 2, vec![255, 128, 0, 0, 128, 255])?)?;
        let mut list = DrawList::new();
        list.push_sprite(Sprite {
            origin: Point::new(4.0, 6.0),
            clip: Rect::EVERYTHING,
            color: Color::RED,
            pixels: Pixels::Atlas(mask),
        });
        let key = canvas.add(list);
        canvas.frame(&[Draw::new(key)]);
        Ok::<_, Box<dyn Error>>(canvas.image()?)
    };
    let img = draw(1.0)?;
    assert_near(img.pixel(4, 6), RED, "full coverage");
    assert_near(
        img.pixel(5, 6),
        [255, 127, 127, 255],
        "half coverage over white",
    );
    assert_near(img.pixel(6, 6), WHITE, "no coverage");
    assert_near(img.pixel(4, 7), WHITE, "second row starts empty");
    assert_near(img.pixel(6, 7), RED, "second row ends full");
    assert_near(img.pixel(3, 6), WHITE, "left of the mask");
    assert_near(img.pixel(7, 7), WHITE, "right of the mask");
    assert_near(img.pixel(4, 8), WHITE, "below the mask");

    let img = draw(2.0)?;
    assert_near(img.pixel(8, 12), RED, "origin scaled");
    assert_near(img.pixel(10, 13), RED, "one texel per device pixel");
    assert_near(img.pixel(11, 13), WHITE, "not stretched");
    Ok(())
}

#[test]
fn sprites_respect_clip_and_atlas_updates_reach_the_gpu() -> TestResult {
    let mut canvas = Canvas::new(8, 1.0, Color::WHITE)?;
    let first = canvas
        .atlas()
        .insert(&ImageData::alpha8(2, 2, vec![255; 4])?)?;
    let mut list = DrawList::new();
    list.push_sprite(Sprite {
        origin: Point::ZERO,
        clip: Rect::EVERYTHING,
        color: Color::RED,
        pixels: Pixels::Atlas(first),
    });
    let key = canvas.add(list);
    canvas.frame(&[Draw::new(key)]);

    let second = canvas
        .atlas()
        .insert(&ImageData::alpha8(4, 4, vec![255; 16])?)?;
    let list = canvas.list(key)?;
    list.clear();
    list.push_sprite(Sprite {
        origin: Point::ZERO,
        clip: Rect::new(0.0, 0.0, 2.0, 4.0),
        color: Color::BLUE,
        pixels: Pixels::Atlas(second),
    });
    let stats = canvas.frame(&[Draw::new(key)]);
    assert_eq!(stats.atlas_bytes_uploaded, 16, "only the new mask");
    let img = canvas.image()?;
    assert_near(
        img.pixel(1, 3),
        BLUE,
        "the mask added after the first frame was uploaded",
    );
    assert_near(img.pixel(2, 3), WHITE, "clipped");
    Ok(())
}

#[test]
fn sprites_draw_images_outside_the_atlas_texel_for_texel() -> TestResult {
    let mut canvas = Canvas::new(8, 2.0, Color::WHITE)?;
    let image = ImageData::alpha8(3, 1, vec![255, 0, 255])?;
    let mut list = DrawList::new();
    list.push_sprite(Sprite {
        origin: Point::new(1.0, 1.0),
        clip: Rect::EVERYTHING,
        color: Color::RED,
        pixels: Pixels::Image(image),
    });
    let key = canvas.add(list);
    let stats = canvas.frame(&[Draw::new(key)]);
    let img = canvas.image()?;
    assert_near(img.pixel(2, 2), RED, "first texel");
    assert_near(img.pixel(3, 2), WHITE, "second texel is empty");
    assert_near(img.pixel(4, 2), RED, "third texel");
    assert_near(img.pixel(5, 2), WHITE, "not stretched by the scale");
    assert_eq!(stats.images, 1);
    Ok(())
}

#[test]
fn quads_join_the_batch_of_the_sprites_around_them() -> TestResult {
    let mut canvas = Canvas::new(8, 1.0, Color::WHITE)?;
    let mask = canvas
        .atlas()
        .insert(&ImageData::alpha8(2, 2, vec![255; 4])?)?;
    let mut list = DrawList::new();
    list.push_quad(Quad::new(Rect::new(0.0, 4.0, 2.0, 2.0), Color::BLUE));
    for x in [0.0, 4.0] {
        list.push_sprite(Sprite {
            origin: Point::new(x, 0.0),
            clip: Rect::EVERYTHING,
            color: Color::RED,
            pixels: Pixels::Atlas(mask),
        });
        list.push_quad(Quad::new(Rect::new(x + 2.0, 0.0, 2.0, 2.0), Color::BLUE));
    }
    let key = canvas.add(list);
    let stats = canvas.frame(&[Draw::new(key)]);
    let img = canvas.image()?;
    assert_near(img.pixel(1, 5), BLUE, "a quad before any sprite");
    assert_near(img.pixel(5, 1), RED, "a sprite after a quad");
    assert_near(img.pixel(7, 1), BLUE, "a quad after a sprite");
    assert_eq!(stats.draw_calls, 1);
    Ok(())
}

#[test]
fn a_reset_atlas_grows_and_draws_only_what_was_packed_since() -> TestResult {
    let mut canvas = Canvas::new(8, 1.0, Color::WHITE)?;
    let old = canvas
        .atlas()
        .insert(&ImageData::alpha8(4, 4, vec![255; 16])?)?;
    let key = canvas.add(sprite_list(Pixels::Atlas(old), Color::RED));
    canvas.frame(&[Draw::new(key)]);
    let before = canvas.memory().atlas;

    let filler = ImageData::alpha8(Atlas::MAX_IMAGE, Atlas::MAX_IMAGE, vec![255; 1 << 16])?;
    while canvas.atlas().insert(&filler).is_ok() {}
    canvas.atlas().reset();
    let new = canvas
        .atlas()
        .insert(&ImageData::alpha8(2, 2, vec![255; 4])?)?;
    assert_eq!(
        (new.x, new.y),
        (old.x, old.y),
        "the new mask reuses old space"
    );
    canvas
        .list(key)?
        .replace(sprite_list(Pixels::Atlas(new), Color::RED));
    canvas.frame(&[Draw::new(key)]);
    let img = canvas.image()?;
    assert_near(img.pixel(1, 1), RED, "the new mask is drawn");
    assert_near(img.pixel(3, 3), WHITE, "nothing of the old masks remains");
    assert_eq!(canvas.memory().atlas, before * 2, "a full atlas doubles");
    Ok(())
}

#[test]
fn color_sprites_keep_their_colors_and_take_only_the_alpha() -> TestResult {
    let mut canvas = Canvas::new(8, 1.0, Color::WHITE)?;
    let blue = [0, 0, 255, 255];
    let mask = canvas
        .atlas()
        .insert(&ImageData::alpha8(2, 2, vec![255; 4])?)?;
    let emoji = canvas
        .atlas()
        .insert(&ImageData::rgba8(2, 2, blue.repeat(4))?)?;
    let mut list = sprite_list(Pixels::Atlas(mask), Color::RED);
    list.push_sprite(Sprite {
        origin: Point::new(2.0, 0.0),
        clip: Rect::EVERYTHING,
        color: Color::RED,
        pixels: Pixels::Atlas(emoji),
    });
    list.push_sprite(Sprite {
        origin: Point::new(4.0, 0.0),
        clip: Rect::EVERYTHING,
        color: Color::new(0.0, 0.0, 0.0, 0.5),
        pixels: Pixels::Atlas(emoji),
    });
    let key = canvas.add(list);
    let stats = canvas.frame(&[Draw::new(key)]);
    let img = canvas.image()?;
    assert_near(img.pixel(0, 0), RED, "an alpha sprite takes the color");
    assert_near(img.pixel(2, 0), BLUE, "a color sprite keeps its own colors");
    assert_near(
        img.pixel(4, 0),
        [127, 127, 255, 255],
        "a color sprite takes only the alpha",
    );
    assert_eq!(stats.draw_calls, 2, "each format is its own batch");
    Ok(())
}

#[test]
fn layer_transform_moves_scales_and_rotates_content() -> Result<(), GpuError> {
    let draw = |transform| {
        render_layers(100, |canvas| {
            vec![Draw {
                transform,
                ..Draw::new(canvas.add(square(Color::RED)))
            }]
        })
    };

    let moved = draw(Affine::translate(40.0, 30.0))?;
    assert_near(moved.pixel(50, 40), RED, "translated origin");
    assert_near(moved.pixel(69, 59), RED, "translated extent");
    assert_near(moved.pixel(15, 15), CLEAR, "old position is empty");
    assert_near(moved.pixel(70, 59), CLEAR, "exact edge is preserved");

    let center = Point::new(20.0, 20.0);
    let scaled = draw(Affine::scale(2.0, 2.0).about(center))?;
    assert_near(scaled.pixel(0, 0), RED, "grew to the corner");
    assert_near(scaled.pixel(39, 39), RED, "doubled extent");
    assert_near(scaled.pixel(40, 40), CLEAR, "but no further");

    let rotated = draw(Affine::rotate(FRAC_PI_4).about(center))?;
    assert_near(rotated.pixel(20, 20), RED, "center stays covered");
    assert_near(
        rotated.pixel(11, 11),
        CLEAR,
        "corners are cut off by a 45 degree turn",
    );
    assert_near(
        rotated.pixel(20, 8),
        RED,
        "the diamond's top point extends past the old edge",
    );
    let soft = (0..40).any(|x| (21..235).contains(&rotated.pixel(x, 14)[3]));
    assert!(soft, "rotated edges are antialiased");
    Ok(())
}

#[test]
fn layer_opacity_fades_content_and_layers_stack_in_order() -> Result<(), GpuError> {
    let img = render_layers(40, |canvas| {
        let faded = Draw {
            transform: Affine::translate(10.0, 0.0),
            opacity: 0.5,
            ..Draw::new(canvas.add(square(Color::BLUE)))
        };
        vec![Draw::new(canvas.add(square(Color::RED))), faded]
    })?;
    assert_near(img.pixel(12, 20), RED, "only the bottom layer");
    assert_near(
        img.pixel(25, 20),
        [127, 0, 127, 255],
        "half-transparent blue over red",
    );
    assert_near(
        img.pixel(35, 20),
        [0, 0, 127, 127],
        "half-transparent blue over nothing",
    );

    let hidden = render_layers(40, |canvas| {
        vec![Draw {
            opacity: 0.0,
            ..Draw::new(canvas.add(square(Color::RED)))
        }]
    })?;
    assert_near(
        hidden.pixel(20, 20),
        CLEAR,
        "fully transparent layer draws nothing",
    );
    Ok(())
}

#[test]
fn layers_spanning_many_uniform_pages_each_keep_their_own_transform() -> Result<(), GpuError> {
    let img = render_layers(40, |canvas| {
        let list = canvas.add(quads([Quad::new(
            Rect::new(0.0, 0.0, 1.0, 1.0),
            Color::WHITE,
        )]));
        Vec::from_fn(1600, |i| Draw {
            transform: Affine::translate((i % 40) as f32, (i / 40) as f32),
            ..Draw::new(list)
        })
    })?;
    for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (x, y))) {
        assert_near(img.pixel(x, y), WHITE, "every layer lands on its own pixel");
    }
    Ok(())
}

#[test]
fn appended_lists_match_the_same_primitives_pushed_in_place() -> TestResult {
    let piece = |at: Point| -> Result<DrawList, Box<dyn Error>> {
        let place = |x: f32, y: f32, w: f32, h: f32| Rect::new(at.x + x, at.y + y, w, h);
        let mut list = quads([Quad::new(place(0.0, 0.0, 12.0, 12.0), Color::RED)]);
        list.push_quad(Quad {
            clip: place(2.0, 2.0, 4.0, 20.0),
            ..Quad::new(place(0.0, 0.0, 12.0, 12.0), Color::BLUE)
        });
        list.push_image(ImageQuad {
            clip: place(12.0, 0.0, 6.0, 12.0),
            ..ImageQuad::new(place(12.0, 0.0, 12.0, 12.0), checker()?)
        });
        Ok(list)
    };
    let places = [Point::new(3.0, 5.0), Point::new(30.5, 40.25)];
    let source = piece(Point::ZERO)?;
    let (mut appended, mut pushed) = (DrawList::new(), DrawList::new());
    appended.append(&DrawList::new(), 0..0, Point::new(500.0, 500.0));
    assert!(appended.is_empty() && appended.extent().is_none());
    for at in places {
        appended.append(&source, 0..1, at);
        appended.append(&source, 1..source.len(), at);
        let piece = piece(at)?;
        pushed.append(&piece, 0..piece.len(), Point::ZERO);
    }
    assert_eq!(appended.len(), 2 * source.len());
    assert_eq!(appended.extent(), pushed.extent());
    assert_eq!(source.extent(), piece(Point::ZERO)?.extent());
    let appended = render(1.0, 64, Color::WHITE, appended)?;
    let pushed = render(1.0, 64, Color::WHITE, pushed)?;
    assert!(appended.pixels == pushed.pixels);
    assert_near(appended.pixel(7, 9), BLUE, "the clip moved with its quad");
    assert_near(appended.pixel(13, 9), RED, "and still clips");
    Ok(())
}

#[test]
fn backdrop_passes_are_counted_and_absent_without_effects() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let scene = canvas.add(split_scene());
    let glass = Draw {
        backdrop: Some(backdrop(Rect::new(0.0, 0.0, 20.0, 20.0), 8.0)),
        ..Draw::default()
    };

    let plain = canvas.frame(&[Draw::new(scene)]);
    assert_eq!(plain.backdrop_passes, 0, "no effects, no offscreen work");
    let two = canvas.frame(&[Draw::new(scene), glass.clone(), glass.clone()]);
    assert_eq!(two.backdrop_passes, 2);
    let hidden = canvas.frame(&[
        Draw::new(scene),
        Draw {
            opacity: 0.0,
            ..glass
        },
    ]);
    assert_eq!(
        hidden.backdrop_passes, 0,
        "a hidden glass layer costs nothing"
    );
    Ok(())
}

#[test]
fn backdrops_that_do_not_overlap_share_one_pass_break() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let scene = canvas.add(split_scene());
    let glass = |x: f32, y: f32| Draw {
        backdrop: Some(backdrop(Rect::new(x, y, 16.0, 16.0), 2.0)),
        ..Draw::default()
    };

    let stats = canvas.frame(&[Draw::new(scene), glass(0.0, 0.0), glass(40.0, 40.0)]);
    assert_eq!(
        (stats.backdrop_passes, stats.backdrop_blurs),
        (1, 2),
        "one break serves both"
    );

    let stats = canvas.frame(&[Draw::new(scene), glass(4.0, 4.0), glass(14.0, 14.0)]);
    assert_eq!(
        (stats.backdrop_passes, stats.backdrop_blurs),
        (2, 2),
        "the second must see the first"
    );
    Ok(())
}

#[test]
fn a_group_composites_its_content_like_a_layer_at_the_same_opacity() -> Result<(), GpuError> {
    let content = || {
        quads([Quad {
            corner_radii: Corners::all(7.5),
            ..Quad::new(Rect::new(10.3, 12.0, 30.0, 20.0), Color::RED)
        }])
    };
    let scissor = Some(Rect::new(0.0, 0.0, 60.0, 45.0));
    let mut composited = Canvas::new(64, 1.5, Color::WHITE)?;
    let list = composited.add(content());
    let inner = Draw {
        scissor: scissor.map(|scissor| scissor.translate(Point::new(-9.0, -6.0))),
        ..Draw::new(list)
    };
    let outer = Draw {
        transform: Affine::translate(6.0, 4.0),
        scissor,
        offset: Some((9, 6)),
        ..faded_group(1, [inner])
    };
    composited.frame(&[outer]);
    let mut layered = Canvas::new(64, 1.5, Color::WHITE)?;
    let list = layered.add(content());
    layered.frame(&[Draw {
        transform: Affine::translate(6.0, 4.0),
        opacity: 0.5,
        scissor,
        ..Draw::new(list)
    }]);

    let (grouped, layered) = (composited.image()?, layered.image()?);
    assert_near(
        grouped.pixel(40, 30),
        [255, 128, 128, 255],
        "the group is half red",
    );
    let diff = grouped.diff(&layered, 1);
    assert!(diff.is_empty(), "{diff}");
    Ok(())
}

#[test]
fn a_group_whose_node_has_no_offset_draws_its_content_directly() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let mark = canvas.add(overlapping_marks());
    let grouped = faded_group(1, [Draw::new(mark)]);
    let through = canvas.frame(from_ref(&grouped));
    assert_eq!(
        through.groups, 1,
        "a translucent node draws through its group"
    );
    let half = canvas.image()?;

    let direct = Draw {
        offset: None,
        opacity: 1.0,
        ..grouped.clone()
    };
    let drawn = canvas.frame(&[direct]);
    assert_eq!(drawn.groups, 0, "an opaque one draws its content in place");
    assert!(drawn.damaged > 0, "and redraws what the group covered");
    let mut plain = Canvas::new(64, 1.0, Color::WHITE)?;
    let alone = plain.add(overlapping_marks());
    plain.frame(&[Draw::new(alone)]);
    let diff = canvas.image()?.diff(&plain.image()?, 0);
    assert!(diff.is_empty(), "{diff}");
    assert_ne!(half, canvas.image()?, "it no longer fades");

    canvas.frame(&[grouped]);
    let diff = canvas.image()?.diff(&half, 0);
    assert!(diff.is_empty(), "back through the group: {diff}");
    Ok(())
}

#[test]
fn a_blurred_group_fades_with_its_opacity_and_stays_within_its_reach() -> Result<(), GpuError> {
    let draw = |opacity: f32| {
        let mut canvas = Canvas::new(96, 1.0, Color::TRANSPARENT)?;
        let mark = canvas.add(quads([Quad::new(
            Rect::new(30.0, 30.0, 36.0, 36.0),
            Color::RED,
        )]));
        let blur = EffectDraw::new(&Blur::new(4.0), Rect::new(0.0, 0.0, 96.0, 96.0));
        let group = Draw {
            opacity,
            ..Draw::group_with(1, blur, [Draw::new(mark)])
        };
        canvas.frame(&[group]);
        canvas.image()
    };
    let (solid, faded) = (draw(1.0)?, draw(0.5)?);

    assert_near(solid.pixel(48, 48), RED, "the middle stays solid");
    let edge = solid.pixel(30, 48);
    assert!(edge[3] > 40 && edge[3] < 220, "the edge is soft: {edge:?}");
    let beyond = 30 - blur_reach(4.0) as u32 - 1;
    assert_eq!(solid.pixel(beyond, 48), CLEAR, "nothing beyond the reach");
    for (x, y) in [(48, 48), (30, 48), (27, 27)] {
        let half = solid.pixel(x, y).map(|channel| channel / 2);
        assert_near(faded.pixel(x, y), half, "half as strong at half opacity");
    }
    Ok(())
}

#[test]
fn content_effects_inside_a_group_draw_nothing_beyond_their_content() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let inside = Rect::new(16.0, 16.0, 32.0, 32.0);
    let mark = canvas.add(quads([Quad::new(inside, Color::RED)]));
    let inner = Draw::group_with(2, EffectDraw::new(&Spread, inside), [Draw::new(mark)]);
    canvas.frame(&[Draw::group(1, [inner])]);

    let image = canvas.image()?;
    assert_eq!(image.pixel(16, 30), RED, "the content");
    assert_eq!(image.pixel(47, 47), RED);
    for (x, y) in [(15, 30), (10, 30), (48, 30), (30, 9), (30, 53)] {
        assert_eq!(
            image.pixel(x, y),
            WHITE,
            "the margin at {x},{y} stays clear"
        );
    }
    Ok(())
}

#[test]
fn group_quads_and_surfaces_draw_in_order_between_primitives() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let mut surface = attached(&mut canvas, 8, 8)?;
    surface.present(Pattern::Solid(GREEN))?;
    canvas.surfaces().latch();
    let square = |canvas: &mut Canvas, at: f32, size: f32, color: Color| {
        canvas.add(quads([Quad::new(Rect::new(at, at, size, size), color)]))
    };
    let below = square(&mut canvas, 0.0, 40.0, Color::RED);
    let grouped = square(&mut canvas, 10.0, 40.0, Color::BLUE);
    let above = square(&mut canvas, 20.0, 40.0, Color::BLACK);
    let top = square(&mut canvas, 40.0, 10.0, Color::RED);
    let stats = canvas.frame(&[
        Draw::new(below),
        Draw::group(1, [Draw::new(grouped)]),
        Draw::new(above),
        Draw::surface(surface.id(), Rect::new(30.0, 30.0, 30.0, 30.0)),
        Draw::new(top),
    ]);

    let image = canvas.image()?;
    assert_eq!(image.pixel(5, 5), RED, "the first layer");
    assert_eq!(
        image.pixel(15, 15),
        BLUE,
        "the group covers what came before it"
    );
    assert_eq!(
        image.pixel(25, 25),
        BLACK,
        "and is covered by what comes after"
    );
    assert_eq!(image.pixel(35, 35), GREEN, "the surface covers that layer");
    assert_eq!(image.pixel(45, 45), RED, "and is covered by the last one");
    assert_eq!((stats.groups, stats.surfaces), (1, 1));
    Ok(())
}

#[test]
fn a_surface_takes_rounded_corners_opacity_and_its_alpha_mode() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let mut surface = attached(&mut canvas, 16, 16)?;
    let base = Draw::surface(surface.id(), Rect::new(8.0, 8.0, 48.0, 48.0));
    let mut show = |alpha: AlphaMode, draw: Draw| -> Result<Image, Box<dyn Error>> {
        surface.pump()?;
        surface.present_frame(Pattern::Solid([0, 0, 128, 128]), |frame| frame.alpha(alpha))?;
        canvas.surfaces().latch();
        canvas.frame(&[draw]);
        Ok(canvas.image()?)
    };

    let blended = show(AlphaMode::Premultiplied, base.clone())?;
    assert_near(
        blended.pixel(32, 32),
        [127, 127, 255, 255],
        "blended over the clear",
    );
    let opaque = show(AlphaMode::Opaque, base.clone())?;
    assert_near(
        opaque.pixel(32, 32),
        [0, 0, 128, 255],
        "the frame's alpha is ignored",
    );
    let styled = Draw {
        radii: Corners::all(16.0),
        opacity: 0.5,
        ..base
    };
    let faded = show(AlphaMode::Opaque, styled)?;
    assert_near(
        faded.pixel(32, 32),
        [128, 128, 192, 255],
        "half over the clear",
    );
    assert_eq!(faded.pixel(9, 9), WHITE, "the corner is cut");
    Ok(())
}

#[test]
fn a_surface_drawn_bottom_up_matches_one_drawn_top_down() -> TestResult {
    let draw = |flipped: bool| -> Result<Image, Box<dyn Error>> {
        let mut canvas = Canvas::new(64, 1.5, Color::WHITE)?;
        let mut surface = attached(&mut canvas, 16, 16)?;
        let pattern = Pattern::quadrants([RED, GREEN, BLUE, [255, 255, 255, 128]]);
        if flipped {
            surface.present_flipped(pattern, |frame| frame.origin(Origin::BottomLeft))?;
        } else {
            surface.present(pattern)?;
        }
        canvas.surfaces().latch();
        let layer = Draw {
            transform: Affine::translate(4.0, 2.0).then(&Affine::rotate(0.2)),
            radii: Corners::all(6.0),
            ..Draw::surface(surface.id(), Rect::new(4.0, 4.0, 30.0, 24.0))
        };
        canvas.frame(&[layer]);
        Ok(canvas.image()?)
    };
    let (upright, flipped) = (draw(false)?, draw(true)?);
    assert!(upright.any(Rect::new(0.0, 0.0, 64.0, 64.0), |pixel| pixel == GREEN));
    let diff = upright.diff(&flipped, 0);
    assert!(diff.is_empty(), "{diff}");
    Ok(())
}

#[test]
fn backdrop_effects_follow_the_layer_transform() -> Result<(), GpuError> {
    let tint = Glass::frosted(0.0).tint(Color::RED);
    let glass = EffectDraw::new(&tint, Rect::new(40.0, 40.0, 20.0, 20.0));
    let turned = Affine::rotate(FRAC_PI_4).about(Point::new(50.0, 50.0));
    let img = render_layers(100, |canvas| {
        vec![
            Draw::new(canvas.add(quads([full(Color::WHITE)]))),
            Draw {
                backdrop: Some(glass),
                transform: turned,
                ..Draw::default()
            },
        ]
    })?;
    assert_near(img.pixel(50, 50), RED, "the middle is tinted");
    assert_near(
        img.pixel(50, 38),
        RED,
        "a diamond reaches further up than the square did",
    );
    assert_near(
        img.pixel(41, 41),
        WHITE,
        "and its corners no longer cover the square's",
    );
    Ok(())
}

#[test]
fn backing_primitives_take_fill_and_radii_from_the_layer() -> Result<(), GpuError> {
    let mut list = DrawList::new();
    list.push_shadow(Shadow {
        backing: true,
        ..Shadow::new(Rect::new(20.0, 20.0, 60.0, 60.0), Color::BLACK, 0.0)
    });
    list.push_quad(Quad::backing(Rect::new(30.0, 30.0, 40.0, 40.0)));
    let img = render_layers(100, |canvas| {
        vec![Draw {
            fill: Color::BLUE.premultiplied(),
            radii: Corners::all(20.0),
            ..Draw::new(canvas.add(list))
        }]
    })?;
    assert_near(img.pixel(50, 50), BLUE, "filled by the layer");
    assert_near(
        img.pixel(32, 32),
        BLACK,
        "the quad's corner is cut, showing the shadow",
    );
    assert_near(
        img.pixel(22, 22),
        CLEAR,
        "and the shadow is rounded the same way",
    );
    Ok(())
}

#[test]
fn images_are_sampled_into_their_bounds_between_other_primitives() -> TestResult {
    let mut list = quads([full(Color::WHITE)]);
    list.push_image(ImageQuad::new(
        Rect::new(10.0, 10.0, 40.0, 40.0),
        checker()?,
    ));
    list.push_quad(Quad::new(Rect::new(40.0, 40.0, 20.0, 20.0), Color::BLUE));
    let mut canvas = Canvas::new(100, 1.0, Color::TRANSPARENT)?;
    let list = canvas.add(list);
    let offscreen = Draw {
        backdrop: Some(backdrop(Rect::new(-200.0, 0.0, 20.0, 20.0), 2.0)),
        ..moved(list, 200.0, 0.0)
    };
    let hidden = canvas.frame(&[offscreen]);
    assert_eq!(
        (hidden.instance_bytes_uploaded, hidden.image_bytes_uploaded),
        (0, 0)
    );
    assert_eq!(hidden.backdrop_passes, 1);
    assert_near(canvas.image()?.pixel(45, 45), CLEAR, "list is outside");
    let stats = canvas.frame(&[Draw::new(list)]);
    assert_eq!(stats.instance_bytes_uploaded, 3 * INSTANCE_BYTES);
    let img = canvas.image()?;
    assert_near(img.pixel(12, 12), RED, "top-left texel");
    assert_near(img.pixel(48, 12), BLUE, "top-right texel");
    assert_near(img.pixel(12, 48), BLUE, "bottom-left texel");
    assert_near(
        img.pixel(30, 12),
        [121, 0, 134, 255],
        "texels are filtered between their centers",
    );
    assert_near(img.pixel(5, 5), WHITE, "quad drawn before the image");
    assert_near(
        img.pixel(45, 45),
        BLUE,
        "quad drawn after the image covers it",
    );
    assert_near(img.pixel(55, 30), WHITE, "outside the image");
    assert_eq!(
        (stats.images, stats.draw_calls),
        (1, 1),
        "quads sample nothing, so they draw with the image around them"
    );
    assert_eq!(stats.image_bytes_uploaded, 16);
    let again = canvas.frame(&[Draw::new(list)]);
    assert_eq!(
        again.image_bytes_uploaded, 0,
        "an uploaded image stays on the GPU"
    );
    Ok(())
}

#[test]
fn images_take_rounded_corners_clip_source_rect_and_tint() -> TestResult {
    let solid = ImageData::rgba8(1, 1, vec![255, 0, 0, 255])?;
    let mut list = DrawList::new();
    let rounded = ImageQuad::new(Rect::new(0.0, 0.0, 40.0, 40.0), solid.clone());
    list.push_image(ImageQuad {
        corner_radii: Corners::all(20.0),
        ..rounded
    });
    let clipped = ImageQuad::new(Rect::new(50.0, 0.0, 40.0, 40.0), solid.clone());
    list.push_image(ImageQuad {
        clip: Rect::new(50.0, 0.0, 20.0, 40.0),
        ..clipped
    });
    let quarter = ImageQuad::new(Rect::new(0.0, 50.0, 40.0, 40.0), checker()?);
    list.push_image(ImageQuad {
        source: Rect::new(0.5, 0.0, 0.5, 0.5),
        ..quarter
    });
    let faded = ImageQuad::new(Rect::new(50.0, 50.0, 40.0, 40.0), solid);
    list.push_image(ImageQuad {
        tint: Color::new(1.0, 1.0, 1.0, 0.5),
        ..faded
    });
    let img = render(1.0, 100, Color::TRANSPARENT, list)?;
    assert_near(img.pixel(20, 20), RED, "center of the rounded image");
    assert_near(img.pixel(1, 1), CLEAR, "corner is cut");
    assert_near(img.pixel(60, 20), RED, "inside the clip");
    assert_near(img.pixel(80, 20), CLEAR, "outside the clip");
    assert_near(img.pixel(5, 55), BLUE, "source rect selects one texel");
    assert_near(
        img.pixel(35, 85),
        BLUE,
        "source rect is clamped at its edges",
    );
    assert_near(
        img.pixel(70, 70),
        [128, 0, 0, 128],
        "tint alpha fades the image",
    );
    Ok(())
}

#[test]
fn alpha_images_are_masks_filled_with_the_tint_and_straight_alpha_is_premultiplied() -> TestResult {
    let mask = ImageData::alpha8(2, 1, vec![255, 0])?;
    let translucent = ImageData::rgba8(1, 1, vec![0, 255, 0, 128])?;
    let mut list = quads([full(Color::WHITE)]);
    let masked = ImageQuad::new(Rect::new(0.0, 0.0, 40.0, 20.0), mask);
    list.push_image(ImageQuad {
        tint: Color::BLUE,
        ..masked
    });
    list.push_image(ImageQuad::new(
        Rect::new(0.0, 50.0, 20.0, 20.0),
        translucent,
    ));
    let img = render(1.0, 100, Color::TRANSPARENT, list)?;
    assert_near(img.pixel(5, 10), BLUE, "covered texel takes the tint");
    assert_near(
        img.pixel(35, 10),
        WHITE,
        "empty texel leaves the background",
    );
    assert_near(
        img.pixel(10, 60),
        [127, 255, 127, 255],
        "half-transparent green over white",
    );
    Ok(())
}

#[test]
fn an_effect_pipeline_is_built_on_first_draw_unless_its_source_was_warmed() -> Result<(), GpuError>
{
    let glass = [Draw {
        backdrop: Some(EffectDraw::new(
            &Glass::new(),
            Rect::new(0.0, 0.0, 30.0, 30.0),
        )),
        ..Draw::default()
    }];
    let mut cold = Canvas::new(64, 1.0, Color::WHITE)?;
    assert_eq!(cold.frame(&glass).pipelines_created, 1);
    assert_eq!(cold.frame(&glass).pipelines_created, 0, "and is reused");

    let mut shared = cold.sharing(64, 1.0);
    assert_eq!(
        shared.frame(&glass).pipelines_created,
        0,
        "a window sharing a device compiles no shader of its own"
    );
    assert_eq!(
        cold.image()?,
        shared.image()?,
        "and draws the same thing with them"
    );

    let warmup = Warmup::default().effect::<GlassTwin>();
    let mut warm = Canvas::warmed(64, 1.0, Color::WHITE, warmup)?;
    assert_eq!(warm.frame(&glass).pipelines_created, 0);
    Ok(())
}

fn render(scale: f32, size: u32, clear: Color, list: DrawList) -> Result<Image, GpuError> {
    let mut canvas = Canvas::new(size, scale, clear)?;
    let list = canvas.add(list);
    canvas.frame(&[Draw::new(list)]);
    canvas.image()
}

fn column(img: &Image) -> Vec<[u8; 4]> {
    (0..img.height).map(|y| img.pixel(10, y)).collect()
}

fn row(img: &Image) -> Vec<[u8; 4]> {
    (0..img.width).map(|x| img.pixel(x, 10)).collect()
}

fn runs(pixels: Vec<[u8; 4]>, color: [u8; 4]) -> Vec<usize> {
    let mut runs = Vec::new();
    let mut length = 0;
    for (at, pixel) in pixels.into_iter().enumerate() {
        assert!(
            pixel == color || pixel == BLACK || pixel == RED,
            "pixel {at} is a blend: {pixel:?}"
        );
        if pixel == color {
            length += 1;
        } else if length > 0 {
            runs.push(length);
            length = 0;
        }
    }
    runs
}

fn overlapping_marks() -> DrawList {
    quads([
        Quad::new(Rect::new(8.0, 8.0, 32.0, 32.0), Color::RED),
        Quad::new(Rect::new(24.0, 24.0, 32.0, 32.0), Color::BLUE),
    ])
}

struct Spread;

impl ShaderEffect for Spread {
    const WGSL: &'static str =
        "fn effect(input: EffectInput) -> vec4<f32> { return sample_content(input.local); }";
    const INPUTS: Inputs = Inputs::BOTH;

    fn margin(&self) -> f32 {
        8.0
    }
}

struct GlassTwin;

impl ShaderEffect for GlassTwin {
    const WGSL: &'static str = include_str!("../src/shaders/glass.wgsl");
    const INPUTS: Inputs = Inputs::BACKDROP;
}

fn sprite_list(pixels: Pixels, color: Color) -> DrawList {
    let mut list = DrawList::new();
    list.push_sprite(Sprite {
        origin: Point::ZERO,
        clip: Rect::EVERYTHING,
        color,
        pixels,
    });
    list
}

fn attached(canvas: &mut Canvas, width: u32, height: u32) -> Result<TestSurface, Box<dyn Error>> {
    let (mut surface, source) = TestSurface::builder().size(width, height).build();
    canvas.surfaces().attach(source, |_| {});
    surface.pump()?;
    Ok(surface)
}
