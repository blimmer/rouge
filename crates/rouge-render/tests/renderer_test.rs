use crate::common::{
    BLUE, CLEAR, Canvas, RED, WHITE, backdrop, full, quads, render_layers, render_layers_on,
    split_scene,
};
use rouge_render::headless::{Image, assert_near};
use rouge_render::{
    Affine, Atlas, Color, Command, Corners, DrawList, DrawLists, Edges, EffectDraw, Glass,
    GpuError, Group, ImageData, ImageQuad, Inputs, LayerDraw, ListKey, Pixels, Point, Quad, Rect,
    ShaderEffect, Shadow, Sprite, Trim, Warmup,
};
use std::error::Error;
use std::f32::consts::FRAC_PI_4;
use std::iter::repeat_n;
use std::mem::replace;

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
        assert_near(img.pixel(10, 150), [0, 0, 0, 255], "below the last row");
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
        let mut layer = LayerDraw::new(list);
        layer.transform = transform.then(&Affine::translate(0.0, 0.5));
        canvas.frame(&[layer]);
        let image = canvas.image()?;
        assert_eq!(image.pixel(10, 0), [0, 0, 0, 255]);
        for y in 1..bottom {
            assert_eq!(image.pixel(10, y), RED, "y={y}, transform={transform:?}");
        }
        assert_eq!(image.pixel(10, bottom), [0, 0, 0, 255]);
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
    assert_near(
        img.pixel(7, 5),
        [0, 0, 0, 255],
        "the shadow covers the first quad",
    );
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
fn alpha_sprites_are_tinted_and_pixel_exact() -> Result<(), Box<dyn Error>> {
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
        canvas.frame(&[LayerDraw::new(key)]);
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
fn sprites_respect_clip_and_atlas_updates_reach_the_gpu() -> Result<(), Box<dyn Error>> {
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
    canvas.frame(&[LayerDraw::new(key)]);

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
    let stats = canvas.frame(&[LayerDraw::new(key)]);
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
fn sprites_draw_images_outside_the_atlas_texel_for_texel() -> Result<(), Box<dyn Error>> {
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
    let stats = canvas.frame(&[LayerDraw::new(key)]);
    let img = canvas.image()?;
    assert_near(img.pixel(2, 2), RED, "first texel");
    assert_near(img.pixel(3, 2), WHITE, "second texel is empty");
    assert_near(img.pixel(4, 2), RED, "third texel");
    assert_near(img.pixel(5, 2), WHITE, "not stretched by the scale");
    assert_eq!(stats.images, 1);
    Ok(())
}

#[test]
fn quads_join_the_batch_of_the_sprites_around_them() -> Result<(), Box<dyn Error>> {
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
    let stats = canvas.frame(&[LayerDraw::new(key)]);
    let img = canvas.image()?;
    assert_near(img.pixel(1, 5), BLUE, "a quad before any sprite");
    assert_near(img.pixel(5, 1), RED, "a sprite after a quad");
    assert_near(img.pixel(7, 1), BLUE, "a quad after a sprite");
    assert_eq!(stats.draw_calls, 1);
    Ok(())
}

#[test]
fn a_reset_atlas_grows_and_draws_only_what_was_packed_since() -> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(8, 1.0, Color::WHITE)?;
    let old = canvas
        .atlas()
        .insert(&ImageData::alpha8(4, 4, vec![255; 16])?)?;
    let key = canvas.add(sprite_list(Pixels::Atlas(old), Color::RED));
    canvas.frame(&[LayerDraw::new(key)]);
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
    canvas.frame(&[LayerDraw::new(key)]);
    let img = canvas.image()?;
    assert_near(img.pixel(1, 1), RED, "the new mask is drawn");
    assert_near(img.pixel(3, 3), WHITE, "nothing of the old masks remains");
    assert_eq!(canvas.memory().atlas, before * 2, "a full atlas doubles");
    Ok(())
}

#[test]
fn color_sprites_keep_their_colors_and_take_only_the_alpha() -> Result<(), Box<dyn Error>> {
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
    let stats = canvas.frame(&[LayerDraw::new(key)]);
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
            vec![LayerDraw {
                transform,
                ..LayerDraw::new(canvas.add(square(Color::RED)))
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
        let faded = LayerDraw {
            transform: Affine::translate(10.0, 0.0),
            opacity: 0.5,
            ..LayerDraw::new(canvas.add(square(Color::BLUE)))
        };
        vec![LayerDraw::new(canvas.add(square(Color::RED))), faded]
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
        vec![LayerDraw {
            opacity: 0.0,
            ..LayerDraw::new(canvas.add(square(Color::RED)))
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
fn unchanged_lists_are_not_uploaded_again() -> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let a = canvas.add(square(Color::RED));
    let b = canvas.add(square(Color::BLUE));
    let frame = |canvas: &mut Canvas, x: f32| {
        canvas.frame(&[
            LayerDraw::new(a),
            LayerDraw {
                transform: Affine::translate(x, 0.0),
                ..LayerDraw::new(b)
            },
        ])
    };

    let first = frame(&mut canvas, 0.0);
    assert_eq!(
        first.instance_bytes_uploaded,
        2 * INSTANCE_BYTES,
        "both lists uploaded once"
    );
    assert_eq!((first.layers, first.draw_calls), (2, 2));
    canvas.list(a)?.replace(square(Color::RED));
    let identical = frame(&mut canvas, 0.0);
    assert_eq!(
        (identical.instance_bytes_uploaded, identical.damaged),
        (0, 0)
    );
    for x in 1..10 {
        assert_eq!(
            frame(&mut canvas, x as f32).instance_bytes_uploaded,
            0,
            "transforms send no instances"
        );
    }

    let list = canvas.list(a)?;
    list.clear();
    list.push_quad(Quad::new(Rect::new(0.0, 0.0, 5.0, 5.0), Color::RED));
    assert_eq!(
        frame(&mut canvas, 0.0).instance_bytes_uploaded,
        INSTANCE_BYTES,
        "only the rebuilt list"
    );
    assert_eq!(frame(&mut canvas, 0.0).instance_bytes_uploaded, 0);

    let list = canvas.list(a)?;
    list.clear();
    for i in 0..1000 {
        let at = Rect::new((i % 50) as f32, (40 + i / 50) as f32, 1.0, 1.0);
        list.push_quad(Quad::new(at, Color::RED));
    }
    assert_eq!(
        frame(&mut canvas, 0.0).instance_bytes_uploaded,
        1000 * INSTANCE_BYTES,
        "a longer list grows the buffer"
    );
    let img = canvas.image()?;
    assert_near(img.pixel(0, 40), RED, "first");
    assert_near(img.pixel(49, 59), RED, "last");
    assert_near(img.pixel(0, 60), WHITE, "beyond");
    Ok(())
}

#[test]
fn many_layers_grow_the_uniform_buffer() -> Result<(), GpuError> {
    let img = render_layers(20, |canvas| {
        let list = canvas.add(quads([Quad::new(
            Rect::new(0.0, 0.0, 1.0, 1.0),
            Color::WHITE,
        )]));
        Vec::from_fn(200, |i| LayerDraw {
            transform: Affine::translate((i % 20) as f32, (i / 20) as f32),
            ..LayerDraw::new(list)
        })
    })?;
    assert_near(img.pixel(0, 0), WHITE, "first layer");
    assert_near(img.pixel(19, 9), WHITE, "last layer");
    assert_near(img.pixel(0, 10), CLEAR, "beyond the last layer");
    Ok(())
}

#[test]
fn layers_spanning_many_uniform_pages_each_keep_their_own_transform() -> Result<(), GpuError> {
    let img = render_layers(40, |canvas| {
        let list = canvas.add(quads([Quad::new(
            Rect::new(0.0, 0.0, 1.0, 1.0),
            Color::WHITE,
        )]));
        Vec::from_fn(1600, |i| LayerDraw {
            transform: Affine::translate((i % 40) as f32, (i / 40) as f32),
            ..LayerDraw::new(list)
        })
    })?;
    for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (x, y))) {
        assert_near(img.pixel(x, y), WHITE, "every layer lands on its own pixel");
    }
    Ok(())
}

#[test]
fn lists_uploaded_before_the_instance_buffer_grows_still_draw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let early = canvas.add(square(Color::BLUE));
    canvas.frame(&[LayerDraw::new(early)]);

    let mut late = DrawList::new();
    for i in 0..2000 {
        let at = Rect::new((i % 50) as f32, (40 + i / 50 % 20) as f32, 1.0, 1.0);
        late.push_quad(Quad::new(at, Color::RED));
    }
    let late = canvas.add(late);
    let stats = canvas.frame(&[LayerDraw::new(early), LayerDraw::new(late)]);
    assert_eq!(
        stats.instance_bytes_uploaded,
        2000 * INSTANCE_BYTES,
        "only the new list is uploaded"
    );
    let img = canvas.image()?;
    assert_near(
        img.pixel(20, 20),
        BLUE,
        "the earlier list survives the growth",
    );
    assert_near(img.pixel(49, 59), RED, "the new list is drawn");
    Ok(())
}

#[test]
fn cloned_lists_can_grow_and_reuse_slots_without_disturbing_the_original()
-> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let bounds = Rect::new(0.0, 0.0, 2.0, 2.0);
    let blue = quads(repeat_n(Quad::new(bounds, Color::BLUE), 512));
    let kept = canvas.add(blue.clone());
    let mut plateau = None;
    for (color, pixel) in [(Color::RED, RED), (Color::GREEN, [0, 255, 0, 255])]
        .into_iter()
        .cycle()
        .take(16)
    {
        let copy = canvas.add(blue.clone());
        let draws = [LayerDraw::new(kept), moved(copy, 10.0, 0.0)];
        canvas.frame(&draws);
        canvas.list(copy)?.push_quad(Quad::new(bounds, color));
        assert_eq!(
            canvas.frame(&draws).instance_bytes_uploaded,
            513 * INSTANCE_BYTES
        );
        let memory = canvas.memory().instances;
        assert_eq!(*plateau.get_or_insert(memory), memory);
        let image = canvas.image()?;
        assert_near(image.pixel(1, 1), BLUE, "original");
        assert_near(image.pixel(11, 1), pixel, "grown copy");
        canvas.remove(copy);
    }
    Ok(())
}

#[test]
fn removing_a_list_frees_only_its_own_slot_across_scenes() -> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let kept = canvas.add(square(Color::RED));
    let mut other = DrawLists::new();
    let theirs = other.insert(square(Color::BLUE));
    let doomed = other.insert(square(Color::BLUE));
    let draws = [LayerDraw::new(theirs), moved(doomed, 20.0, 0.0)];
    assert_eq!(
        canvas
            .frame(&[LayerDraw::new(kept)])
            .instance_bytes_uploaded,
        INSTANCE_BYTES
    );
    assert_eq!(
        canvas.frame_of(&other, &draws).instance_bytes_uploaded,
        2 * INSTANCE_BYTES
    );
    other.remove(doomed);
    let memory = canvas.memory().instances;
    for _ in 0..3 {
        let replacement = other.insert(square(Color::RED));
        let draws = [LayerDraw::new(theirs), moved(replacement, 20.0, 0.0)];
        assert_eq!(
            canvas.frame_of(&other, &draws).instance_bytes_uploaded,
            INSTANCE_BYTES,
            "only the new list is uploaded"
        );
        assert_near(canvas.image()?.pixel(45, 20), RED, "into the freed slot");
        assert_eq!(
            canvas
                .frame(&[LayerDraw::new(kept)])
                .instance_bytes_uploaded,
            0,
            "the other scene keeps its slot"
        );
        other.remove(replacement);
    }
    assert_eq!(canvas.memory().instances, memory);
    Ok(())
}

#[test]
fn appended_lists_match_the_same_primitives_pushed_in_place() -> Result<(), Box<dyn Error>> {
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
    appended.append(&DrawList::new(), Point::new(500.0, 500.0));
    assert!(appended.is_empty() && appended.extent().is_none());
    for at in places {
        appended.append(&source, at);
        pushed.append(&piece(at)?, Point::ZERO);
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
    let glass = LayerDraw {
        backdrop: Some(backdrop(Rect::new(0.0, 0.0, 20.0, 20.0), 8.0)),
        ..LayerDraw::default()
    };

    let plain = canvas.frame(&[LayerDraw::new(scene)]);
    assert_eq!(plain.backdrop_passes, 0, "no effects, no offscreen work");
    let two = canvas.frame(&[LayerDraw::new(scene), glass, glass]);
    assert_eq!(two.backdrop_passes, 2);
    let hidden = canvas.frame(&[
        LayerDraw::new(scene),
        LayerDraw {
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
    let glass = |x: f32, y: f32| LayerDraw {
        backdrop: Some(backdrop(Rect::new(x, y, 16.0, 16.0), 2.0)),
        ..LayerDraw::default()
    };

    let stats = canvas.frame(&[LayerDraw::new(scene), glass(0.0, 0.0), glass(40.0, 40.0)]);
    assert_eq!(
        (stats.backdrop_passes, stats.backdrop_blurs),
        (1, 2),
        "one break serves both"
    );

    let stats = canvas.frame(&[LayerDraw::new(scene), glass(4.0, 4.0), glass(14.0, 14.0)]);
    assert_eq!(
        (stats.backdrop_passes, stats.backdrop_blurs),
        (2, 2),
        "the second must see the first"
    );
    Ok(())
}

#[test]
fn a_backdrop_is_reused_until_something_behind_it_changes() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let (scene, above) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = LayerDraw {
        backdrop: Some(backdrop(Rect::new(20.0, 0.0, 40.0, 40.0), 8.0)),
        ..LayerDraw::default()
    };
    let frame = [LayerDraw::new(scene), glass];

    let first = canvas.frame(&frame);
    assert_eq!((first.backdrop_passes, first.backdrops_reused), (1, 0));
    let blurred = canvas.image()?.pixel(40, 20);
    assert!(
        blurred[0] > 20 && blurred[0] < 235,
        "a blurred edge: {blurred:?}"
    );

    let again = canvas.frame(&frame);
    assert_eq!(
        (
            again.backdrop_passes,
            again.backdrop_blurs,
            again.backdrops_reused
        ),
        (0, 0, 1)
    );
    assert_eq!(
        canvas.image()?.pixel(40, 20),
        blurred,
        "the reused texture gives the same picture"
    );

    let on_top = canvas.frame(&[LayerDraw::new(scene), glass, LayerDraw::new(above)]);
    assert_eq!(
        (on_top.backdrop_passes, on_top.backdrops_reused),
        (0, 1),
        "drawing above it changes nothing behind"
    );
    assert_eq!(canvas.image()?.pixel(15, 15), RED);

    let changed = canvas.frame(&[
        LayerDraw {
            opacity: 0.5,
            ..LayerDraw::new(scene)
        },
        glass,
    ]);
    assert_eq!(
        (changed.backdrop_passes, changed.backdrops_reused),
        (1, 0),
        "a change behind re-blurs"
    );
    Ok(())
}

#[test]
fn a_change_behind_a_backdrop_but_away_from_it_keeps_the_blur() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = LayerDraw {
        backdrop: Some(backdrop(Rect::new(44.0, 44.0, 16.0, 16.0), 2.0)),
        ..LayerDraw::default()
    };
    let mark_at = |x: f32, y: f32| LayerDraw {
        transform: Affine::translate(x, y),
        ..LayerDraw::new(mark)
    };

    canvas.frame(&[LayerDraw::new(scene), mark_at(0.0, 0.0), glass]);
    let moved = canvas.frame(&[LayerDraw::new(scene), mark_at(2.0, 0.0), glass]);
    assert_eq!(
        (moved.backdrop_blurs, moved.backdrops_reused),
        (0, 1),
        "the mark never reaches the blurred region"
    );

    let reaching = canvas.frame(&[LayerDraw::new(scene), mark_at(30.0, 30.0), glass]);
    assert_eq!(
        (reaching.backdrop_blurs, reaching.backdrops_reused),
        (1, 0),
        "a mark moved under the glass re-blurs"
    );
    Ok(())
}

#[test]
fn memory_accounts_for_the_retained_scene_and_its_buffers() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    assert_eq!(
        canvas.memory().scene,
        0,
        "nothing is retained before a frame"
    );
    let scene = canvas.add(split_scene());
    canvas.frame(&[LayerDraw::new(scene)]);

    let memory = canvas.memory();
    assert_eq!(
        memory.scene,
        64 * 64 * 4,
        "one retained window-sized target"
    );
    assert_eq!(memory.groups + memory.backdrops + memory.scratch, 0);
    assert!(memory.total() > memory.scene, "buffers are counted too");
    Ok(())
}

#[test]
fn a_group_that_shrinks_a_little_keeps_its_texture() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(256, 1.0, Color::WHITE)?;
    let mark = canvas.add(square(Color::RED));
    let mut frame = |width: f32| {
        let group = Group {
            key: 1,
            signature: width.to_bits().into(),
            bounds: Rect::new(0.0, 0.0, width, 40.0),
            offset: (0, 0),
            opacity: 0.5,
            scissor: None,
            transform: Affine::IDENTITY,
            effect: None,
            len: 1,
        };
        canvas.commands_frame(&[Command::Group(group), Command::Draw(LayerDraw::new(mark))]);
        canvas.memory().groups
    };
    let wide = frame(200.0);
    assert!(wide > 0, "the group is rasterized into its own texture");
    assert_eq!(frame(190.0), wide, "a slightly smaller group reuses it");
    assert_eq!(frame(200.0), wide, "and so does growing back");
    Ok(())
}

#[test]
fn trimming_frees_every_cache_and_the_next_frame_redraws_it_in_full() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = LayerDraw {
        backdrop: Some(backdrop(Rect::new(20.0, 20.0, 24.0, 24.0), 4.0)),
        ..LayerDraw::default()
    };
    let commands = [
        Command::Draw(LayerDraw::new(scene)),
        Command::Group(group(1)),
        Command::Draw(LayerDraw::new(mark)),
        Command::Draw(glass),
    ];
    canvas.commands_frame(&commands);
    let (first, held) = (canvas.image()?, canvas.memory());
    assert!(
        held.scene > 0 && held.groups > 0 && held.backdrops > 0 && held.scratch > 0,
        "{held:?}"
    );

    canvas.trim(Trim::LowMemory);
    let trimmed = canvas.memory();
    assert_eq!(
        (
            trimmed.scene,
            trimmed.groups,
            trimmed.group_blurs,
            trimmed.backdrops,
            trimmed.scratch,
            trimmed.images,
        ),
        (0, 0, 0, 0, 0, 0)
    );
    assert!(trimmed.total() < held.total(), "{trimmed:?}");

    let stats = canvas.commands_frame(&commands);
    assert_eq!(
        (stats.group_passes, stats.damaged),
        (1, 64 * 64),
        "everything is drawn again"
    );
    assert!(canvas.image()?.pixels == first.pixels, "and looks the same");
    Ok(())
}

#[test]
fn a_low_memory_trim_returns_the_memory_to_the_driver() -> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(512, 1.0, Color::WHITE)?;
    let scene = canvas.add(split_scene());
    canvas.frame(&[LayerDraw::new(scene)]);
    let (before, retained) = (canvas.allocated()?, canvas.memory().scene);
    canvas.trim(Trim::LowMemory);
    let freed = before.saturating_sub(canvas.allocated()?);
    assert!(
        freed >= retained,
        "freed {freed} bytes of the {retained} byte scene"
    );
    Ok(())
}

#[test]
fn a_low_memory_trim_keeps_the_images_on_screen() -> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let image = |canvas: &mut Canvas| -> Result<ListKey, Box<dyn Error>> {
        let mut list = DrawList::new();
        list.push_image(ImageQuad::new(Rect::new(0.0, 0.0, 8.0, 8.0), checker()?));
        Ok(canvas.add(list))
    };
    let (shown, gone) = (image(&mut canvas)?, image(&mut canvas)?);
    canvas.frame(&[LayerDraw::new(shown), LayerDraw::new(gone)]);
    let both = canvas.memory().images;
    canvas.frame(&[LayerDraw::new(shown)]);

    canvas.trim(Trim::LowMemory);
    assert_eq!(
        canvas.memory().images,
        both / 2,
        "only the image still drawn is kept"
    );
    let stats = canvas.frame(&[LayerDraw::new(shown)]);
    assert_eq!(stats.image_bytes_uploaded, 0, "so it is not uploaded again");
    Ok(())
}

#[test]
fn a_cache_the_last_frame_left_unused_expires_after_ten_seconds() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let mark = canvas.add(square(Color::RED));
    let grouped = |key| {
        [
            Command::Group(group(key)),
            Command::Draw(LayerDraw::new(mark)),
        ]
    };
    canvas.commands_frame(&[grouped(1), grouped(2)].concat());
    let both = canvas.memory().groups;
    canvas.advance(1.0);
    canvas.commands_frame(&grouped(2));
    assert_eq!(canvas.memory().groups, both, "kept in case it comes back");
    assert_eq!(canvas.next_expiry(), Some(10.0));

    canvas.trim(Trim::Expired(9.0));
    assert_eq!(canvas.memory().groups, both, "not yet");
    canvas.trim(Trim::Expired(10.0));
    assert_eq!(
        canvas.memory().groups,
        both / 2,
        "only the group still drawn is kept"
    );
    assert_eq!(canvas.next_expiry(), None, "nothing else is waiting");
    Ok(())
}

#[test]
fn sustained_large_damage_draws_straight_into_the_target() -> Result<(), Box<dyn Error>> {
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
        let layers = [LayerDraw::new(panel), moved(mark, x, 0.0)];
        let stats = canvas.frame(&layers);
        let expected = render_layers_on(64, Color::WHITE, |fresh| {
            let panel = fresh.add(quads([Quad::new(bounds, color)]));
            let mark = fresh.add(square(Color::BLUE));
            vec![LayerDraw::new(panel), moved(mark, x, 0.0)]
        })?;
        assert!(
            canvas.image()?.pixels == expected.pixels,
            "{color:?} at {x}"
        );
        Ok((stats.direct, stats.damaged))
    };
    let full = 64 * 64;
    assert_eq!(
        frame(&mut canvas, Color::RED, 0.0)?,
        (0, full),
        "the first frame"
    );
    assert_eq!(
        frame(&mut canvas, Color::GREEN, 0.0)?,
        (1, full),
        "a second one"
    );
    assert_eq!(frame(&mut canvas, Color::RED, 0.0)?, (1, full));
    assert_eq!(
        frame(&mut canvas, Color::RED, 4.0)?,
        (0, full),
        "a small change redraws the skipped scene in full"
    );
    let (direct, damaged) = frame(&mut canvas, Color::RED, 8.0)?;
    assert!(direct == 0 && damaged < full, "and then only what changed");
    Ok(())
}

#[test]
fn a_frame_that_reads_the_scene_is_not_drawn_straight_into_the_target() -> Result<(), Box<dyn Error>>
{
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let panel = canvas.add(square(Color::RED));
    let glass = LayerDraw {
        backdrop: Some(backdrop(Rect::new(0.0, 0.0, 32.0, 32.0), 4.0)),
        ..LayerDraw::default()
    };
    for color in [Color::RED, Color::GREEN, Color::RED] {
        *canvas.list(panel)? = quads([Quad::new(Rect::new(0.0, 0.0, 60.0, 60.0), color)]);
        let stats = canvas.frame(&[LayerDraw::new(panel), glass]);
        assert_eq!(stats.direct, 0, "glass samples the retained scene");
    }
    Ok(())
}

#[test]
fn an_opaque_quad_covering_the_window_becomes_the_clear_color() -> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(100, 1.0, Color::WHITE)?;
    let background = canvas.add(quads([full(Color::RED)]));
    let mark = canvas.add(square(Color::BLUE));
    let stats = canvas.frame(&[LayerDraw::new(background)]);
    assert_eq!(stats.draw_calls, 0, "nothing is drawn over the clear");
    assert_near(canvas.image()?.pixel(50, 50), RED, "the background");

    let stats = canvas.frame(&[LayerDraw::new(background), moved(mark, 40.0, 40.0)]);
    assert!(stats.damaged < 100 * 100, "a partial redraw");
    let image = canvas.image()?;
    assert_near(image.pixel(55, 55), BLUE, "the mark");
    assert_near(image.pixel(10, 10), RED, "the background around it");

    let translucent = Color {
        a: 0.5,
        ..Color::RED
    };
    *canvas.list(background)? = quads([full(translucent)]);
    let stats = canvas.frame(&[LayerDraw::new(background)]);
    assert_eq!(stats.draw_calls, 1, "a translucent quad is blended");
    *canvas.list(background)? = quads([Quad::new(Rect::new(0.0, 0.0, 90.0, 100.0), Color::RED)]);
    let stats = canvas.frame(&[LayerDraw::new(background)]);
    assert_eq!(stats.draw_calls, 1, "and so is one that leaves a gap");
    assert_eq!(canvas.image()?.pixel(95, 50), WHITE);
    Ok(())
}

#[test]
fn a_frame_redraws_only_what_changed_and_matches_a_full_redraw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let frame = |x: f32| [LayerDraw::new(scene), moved(mark, x, 0.0)];

    assert_eq!(
        canvas.frame(&frame(0.0)).damaged,
        64 * 64,
        "the first frame is drawn whole"
    );
    let moved_once = canvas.frame(&frame(4.0));
    assert!(
        moved_once.damaged > 0 && moved_once.damaged < 64 * 64 / 4,
        "only around the mark: {}",
        moved_once.damaged
    );
    assert_eq!(
        canvas.frame(&frame(4.0)).damaged,
        0,
        "an unchanged frame redraws nothing"
    );

    let fresh = render_layers_on(64, Color::WHITE, |canvas| {
        let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
        vec![LayerDraw::new(scene), moved(mark, 4.0, 0.0)]
    })?;
    assert_eq!(canvas.image()?.pixels, fresh.pixels);
    Ok(())
}

#[test]
fn a_small_change_encodes_only_the_layers_it_touches() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(256, 1.0, Color::WHITE)?;
    let marks: Vec<_> = (0..8).map(|_| canvas.add(square(Color::BLUE))).collect();
    let moving = canvas.add(square(Color::RED));
    let frame = |x: f32| {
        let row = marks.iter().enumerate();
        let mut layers: Vec<_> = row
            .map(|(i, mark)| moved(*mark, i as f32 * 30.0, 0.0))
            .collect();
        layers.push(moved(moving, x, 200.0));
        layers
    };
    let first = canvas.frame(&frame(0.0));
    assert_eq!(first.draw_calls, 9, "the first frame draws every layer");
    let nudged = canvas.frame(&frame(4.0));
    assert_eq!(nudged.draw_calls, 1, "only the moved layer is encoded");

    let fresh = render_layers_on(256, Color::WHITE, |canvas| {
        let marks: Vec<_> = (0..8).map(|_| canvas.add(square(Color::BLUE))).collect();
        let moving = canvas.add(square(Color::RED));
        let row = marks.iter().enumerate();
        let mut layers: Vec<_> = row
            .map(|(i, mark)| moved(*mark, i as f32 * 30.0, 0.0))
            .collect();
        layers.push(moved(moving, 4.0, 200.0));
        layers
    })?;
    assert_eq!(canvas.image()?.pixels, fresh.pixels);
    Ok(())
}

#[test]
fn swapping_the_order_of_unchanged_layers_matches_a_full_redraw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let (red, blue) = (
        canvas.add(square(Color::RED)),
        canvas.add(square(Color::BLUE)),
    );
    canvas.frame(&[LayerDraw::new(red), moved(blue, 5.0, 5.0)]);
    canvas.frame(&[moved(blue, 5.0, 5.0), LayerDraw::new(red)]);

    let fresh = render_layers_on(64, Color::WHITE, |canvas| {
        let (red, blue) = (
            canvas.add(square(Color::RED)),
            canvas.add(square(Color::BLUE)),
        );
        vec![moved(blue, 5.0, 5.0), LayerDraw::new(red)]
    })?;
    assert_eq!(canvas.image()?.pixels, fresh.pixels);
    Ok(())
}

#[test]
fn a_change_under_glass_redraws_what_it_blurs_and_matches_a_full_redraw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(128, 1.0, Color::WHITE)?;
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = LayerDraw {
        backdrop: Some(backdrop(Rect::new(88.0, 88.0, 32.0, 32.0), 4.0)),
        ..LayerDraw::default()
    };
    let frame = |x: f32, y: f32| [LayerDraw::new(scene), moved(mark, x, y), glass];

    canvas.frame(&frame(0.0, 0.0));
    let under = canvas.frame(&frame(70.0, 70.0));
    assert_eq!(under.backdrop_blurs, 1);
    assert!(
        under.damaged < 128 * 128,
        "still not the whole frame: {}",
        under.damaged
    );

    let fresh = render_layers_on(128, Color::WHITE, |canvas| {
        let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
        vec![LayerDraw::new(scene), moved(mark, 70.0, 70.0), glass]
    })?;
    assert_eq!(canvas.image()?.pixels, fresh.pixels);
    Ok(())
}

#[test]
fn a_small_change_under_wide_glass_redraws_only_the_glass_it_can_reach() -> Result<(), GpuError> {
    let bounds = Rect::new(16.0, 16.0, 224.0, 224.0);
    let refracting = EffectDraw::new(&Glass::new().blur(4.0).edge_width(14.0), bounds);
    let cases = [
        (1.0, backdrop(bounds, 4.0), 100.0, 104.0),
        (2.0, backdrop(bounds, 4.0), 100.0, 104.0),
        (2.0, backdrop(bounds, 4.0), 0.0, 4.0),
        (2.0, backdrop(bounds, 16.0), 0.0, 4.0),
        (2.0, refracting, 0.0, 4.0),
    ];
    for (case, (scale, effect, from, to)) in cases.into_iter().enumerate() {
        let size = (256.0 * scale) as u32;
        let mut canvas = Canvas::new(size, scale, Color::WHITE)?;
        let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
        let glass = LayerDraw {
            backdrop: Some(effect),
            ..LayerDraw::default()
        };
        let frame = |x: f32| [LayerDraw::new(scene), moved(mark, x, 100.0), glass];

        canvas.frame(&frame(from));
        let nudged = canvas.frame(&frame(to));
        let glass_pixels = (224.0 * scale) as u64 * (224.0 * scale) as u64;
        assert_eq!(
            nudged.backdrop_blurs, 1,
            "the blur is redone in case {case}"
        );
        assert!(
            nudged.damaged > 0 && nudged.damaged < glass_pixels / 2,
            "but only glass within reach of the mark is redrawn in case {case}: {}",
            nudged.damaged
        );

        let fresh = Canvas::new(size, scale, Color::WHITE).map(|mut fresh| {
            let (scene, mark) = (fresh.add(split_scene()), fresh.add(square(Color::RED)));
            fresh.frame(&[LayerDraw::new(scene), moved(mark, to, 100.0), glass]);
            fresh.image()
        })??;
        assert_eq!(canvas.image()?.pixels, fresh.pixels, "case {case}");
    }
    Ok(())
}

#[test]
fn removing_a_layer_over_a_transparent_clear_matches_a_full_redraw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::TRANSPARENT)?;
    let (red, blue) = (
        canvas.add(square(Color::RED)),
        canvas.add(square(Color::BLUE)),
    );
    canvas.frame(&[LayerDraw::new(red), moved(blue, 20.0, 20.0)]);
    let removed = canvas.frame(&[LayerDraw::new(red)]);
    assert!(removed.damaged < 64 * 64, "only where blue was");

    let fresh = render_layers(64, |canvas| {
        vec![LayerDraw::new(canvas.add(square(Color::RED)))]
    })?;
    assert_eq!(canvas.image()?.pixels, fresh.pixels);
    Ok(())
}

#[test]
fn a_change_beside_a_clipped_backdrop_matches_a_full_redraw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(128, 1.0, Color::WHITE)?;
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = LayerDraw {
        backdrop: Some(backdrop(Rect::new(60.0, 60.0, 40.0, 40.0), 6.0)),
        scissor: Some(Rect::new(60.0, 60.0, 20.0, 40.0)),
        ..LayerDraw::default()
    };
    let frame = |x: f32| [LayerDraw::new(scene), moved(mark, x, 50.0), glass];

    canvas.frame(&frame(0.0));
    canvas.frame(&frame(62.0));

    let fresh = render_layers_on(128, Color::WHITE, |canvas| {
        let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
        vec![LayerDraw::new(scene), moved(mark, 62.0, 50.0), glass]
    })?;
    assert_eq!(canvas.image()?.pixels, fresh.pixels);
    Ok(())
}

#[test]
fn a_change_under_overlapping_backdrops_matches_a_full_redraw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(128, 1.0, Color::WHITE)?;
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = |x: f32, y: f32| LayerDraw {
        backdrop: Some(backdrop(Rect::new(x, y, 40.0, 40.0), 4.0)),
        ..LayerDraw::default()
    };
    let (lower, upper) = (glass(30.0, 30.0), glass(55.0, 55.0));
    let frame = |x: f32| [LayerDraw::new(scene), moved(mark, x, 15.0), lower, upper];

    canvas.frame(&frame(0.0));
    let under = canvas.frame(&frame(20.0));
    assert_eq!(under.backdrop_blurs, 2, "both glasses see the change");

    let fresh = render_layers_on(128, Color::WHITE, |canvas| {
        let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
        vec![LayerDraw::new(scene), moved(mark, 20.0, 15.0), lower, upper]
    })?;
    assert_eq!(canvas.image()?.pixels, fresh.pixels);
    Ok(())
}

#[test]
fn backdrop_effects_follow_the_layer_transform() -> Result<(), GpuError> {
    let tint = Glass::frosted(0.0).tint(Color::RED);
    let glass = EffectDraw::new(&tint, Rect::new(40.0, 40.0, 20.0, 20.0));
    let turned = Affine::rotate(FRAC_PI_4).about(Point::new(50.0, 50.0));
    let img = render_layers(100, |canvas| {
        vec![
            LayerDraw::new(canvas.add(quads([full(Color::WHITE)]))),
            LayerDraw {
                backdrop: Some(glass),
                transform: turned,
                ..LayerDraw::default()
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
        vec![LayerDraw {
            fill: Color::BLUE.premultiplied(),
            radii: Corners::all(20.0),
            ..LayerDraw::new(canvas.add(list))
        }]
    })?;
    assert_near(img.pixel(50, 50), BLUE, "filled by the layer");
    assert_near(
        img.pixel(32, 32),
        [0, 0, 0, 255],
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
fn images_are_sampled_into_their_bounds_between_other_primitives() -> Result<(), Box<dyn Error>> {
    let mut list = quads([full(Color::WHITE)]);
    list.push_image(ImageQuad::new(
        Rect::new(10.0, 10.0, 40.0, 40.0),
        checker()?,
    ));
    list.push_quad(Quad::new(Rect::new(40.0, 40.0, 20.0, 20.0), Color::BLUE));
    let mut canvas = Canvas::new(100, 1.0, Color::TRANSPARENT)?;
    let list = canvas.add(list);
    let offscreen = LayerDraw {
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
    let stats = canvas.frame(&[LayerDraw::new(list)]);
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
    let again = canvas.frame(&[LayerDraw::new(list)]);
    assert_eq!(
        again.image_bytes_uploaded, 0,
        "an uploaded image stays on the GPU"
    );
    Ok(())
}

#[test]
fn images_take_rounded_corners_clip_source_rect_and_tint() -> Result<(), Box<dyn Error>> {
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
fn alpha_images_are_masks_filled_with_the_tint_and_straight_alpha_is_premultiplied()
-> Result<(), Box<dyn Error>> {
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
    let glass = [LayerDraw {
        backdrop: Some(EffectDraw::new(
            &Glass::new(),
            Rect::new(0.0, 0.0, 30.0, 30.0),
        )),
        ..LayerDraw::default()
    }];
    let mut cold = Canvas::new(64, 1.0, Color::WHITE)?;
    assert_eq!(cold.frame(&glass).pipelines_created, 1);
    assert_eq!(cold.frame(&glass).pipelines_created, 0, "and is reused");

    let warmup = Warmup::default().effect::<GlassTwin>();
    let mut warm = Canvas::warmed(64, 1.0, Color::WHITE, warmup)?;
    assert_eq!(warm.frame(&glass).pipelines_created, 0);
    Ok(())
}

fn checker() -> Result<ImageData, Box<dyn Error>> {
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    Ok(ImageData::rgba8(2, 2, [red, blue, blue, red].concat())?)
}

fn render(scale: f32, size: u32, clear: Color, list: DrawList) -> Result<Image, GpuError> {
    let mut canvas = Canvas::new(size, scale, clear)?;
    let list = canvas.add(list);
    canvas.frame(&[LayerDraw::new(list)]);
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
            pixel == color || pixel == [0, 0, 0, 255] || pixel == RED,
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

fn moved(list: ListKey, x: f32, y: f32) -> LayerDraw {
    LayerDraw {
        transform: Affine::translate(x, y),
        ..LayerDraw::new(list)
    }
}

fn group(key: u64) -> Group {
    Group {
        key,
        signature: 0,
        bounds: Rect::new(0.0, 0.0, 40.0, 40.0),
        offset: (0, 0),
        opacity: 0.5,
        scissor: None,
        transform: Affine::IDENTITY,
        effect: None,
        len: 1,
    }
}

fn square(color: Color) -> DrawList {
    quads([Quad::new(Rect::new(10.0, 10.0, 20.0, 20.0), color)])
}

struct GlassTwin;

impl ShaderEffect for GlassTwin {
    const WGSL: &'static str = include_str!("../src/shaders/glass.wgsl");
    const INPUTS: Inputs = Inputs::BACKDROP;
}

const INSTANCE_BYTES: u64 = 84;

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
