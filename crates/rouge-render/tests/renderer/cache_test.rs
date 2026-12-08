use crate::common::{
    BLUE, Canvas, Draw, GLASS_PIXELS, GREEN, INSTANCE_BYTES, RED, TestResult, WHITE, backdrop,
    checker, faded_group, moved, quads, split_scene, square, under_glass, wide_glass,
};
use rouge_render::headless::assert_near;
use rouge_render::{Affine, Color, DrawList, GpuError, ImageQuad, ListKey, Quad, Rect, Trim};
use std::error::Error;
use std::iter::repeat_n;

#[test]
fn unchanged_lists_are_not_uploaded_again() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let a = canvas.add(square(Color::RED));
    let b = canvas.add(square(Color::BLUE));
    let frame = |canvas: &mut Canvas, x: f32| {
        canvas.frame(&[
            Draw::new(a),
            Draw {
                transform: Affine::translate(x, 0.0),
                ..Draw::new(b)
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
fn lists_uploaded_before_the_instance_buffer_grows_still_draw() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let early = canvas.add(square(Color::BLUE));
    canvas.frame(&[Draw::new(early)]);

    let mut late = DrawList::new();
    for i in 0..2000 {
        let at = Rect::new((i % 50) as f32, (40 + i / 50 % 20) as f32, 1.0, 1.0);
        late.push_quad(Quad::new(at, Color::RED));
    }
    let late = canvas.add(late);
    let stats = canvas.frame(&[Draw::new(early), Draw::new(late)]);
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
fn cloned_lists_can_grow_and_reuse_slots_without_disturbing_the_original() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let bounds = Rect::new(0.0, 0.0, 2.0, 2.0);
    let blue = quads(repeat_n(Quad::new(bounds, Color::BLUE), 512));
    let kept = canvas.add(blue.clone());
    let mut plateau = None;
    for (color, pixel) in [(Color::RED, RED), (Color::GREEN, GREEN)]
        .into_iter()
        .cycle()
        .take(16)
    {
        let copy = canvas.add(blue.clone());
        let draws = [Draw::new(kept), moved(copy, 10.0, 0.0)];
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
fn a_backdrop_is_reused_until_something_behind_it_changes() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let (scene, above) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = Draw {
        backdrop: Some(backdrop(Rect::new(20.0, 0.0, 40.0, 40.0), 8.0)),
        ..Draw::default()
    };
    let frame = [Draw::new(scene), glass.clone()];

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

    let on_top = canvas.frame(&[Draw::new(scene), glass.clone(), Draw::new(above)]);
    assert_eq!(
        (on_top.backdrop_passes, on_top.backdrops_reused),
        (0, 1),
        "drawing above it changes nothing behind"
    );
    assert_eq!(canvas.image()?.pixel(15, 15), RED);

    let changed = canvas.frame(&[
        Draw {
            opacity: 0.5,
            ..Draw::new(scene)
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
    let glass = Draw {
        backdrop: Some(backdrop(Rect::new(44.0, 44.0, 16.0, 16.0), 2.0)),
        ..Draw::default()
    };
    let mark_at = |x: f32, y: f32| Draw {
        transform: Affine::translate(x, y),
        ..Draw::new(mark)
    };

    canvas.frame(&[Draw::new(scene), mark_at(0.0, 0.0), glass.clone()]);
    let moved = canvas.frame(&[Draw::new(scene), mark_at(2.0, 0.0), glass.clone()]);
    assert_eq!(
        (moved.backdrop_blurs, moved.backdrops_reused),
        (0, 1),
        "the mark never reaches the blurred region"
    );

    let reaching = canvas.frame(&[Draw::new(scene), mark_at(30.0, 30.0), glass]);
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
    canvas.frame(&[Draw::new(scene)]);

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
fn a_group_that_shrinks_a_little_keeps_its_texture() -> TestResult {
    let mut canvas = Canvas::new(256, 1.0, Color::WHITE)?;
    let mark = canvas.add(DrawList::new());
    let mut frame = |width: f32| -> Result<u64, Box<dyn Error>> {
        let list = canvas.list(mark)?;
        list.clear();
        list.push_quad(Quad::new(Rect::new(0.0, 0.0, width, 40.0), Color::RED));
        canvas.frame(&[faded_group(1, [Draw::new(mark)])]);
        Ok(canvas.memory().groups)
    };
    let wide = frame(200.0)?;
    assert!(wide > 0, "the group is rasterized into its own texture");
    assert_eq!(frame(190.0)?, wide, "a slightly smaller group reuses it");
    assert_eq!(frame(200.0)?, wide, "and so does growing back");
    Ok(())
}

#[test]
fn a_group_is_rasterized_again_when_only_the_scale_changes() -> TestResult {
    let split = || {
        quads([
            Quad::new(Rect::new(0.0, 0.0, 100.0, 40.0), Color::RED),
            Quad::new(Rect::new(0.0, 40.0, 100.0, 60.0), Color::BLUE),
        ])
    };
    let mut retained = Canvas::new(64, 1.0, Color::WHITE)?;
    let list = retained.add(split());
    retained.frame(&[faded_group(1, [Draw::new(list)])]);
    retained.resize(64, 2.0);
    retained.frame(&[faded_group(1, [Draw::new(list)])]);
    let mut fresh = Canvas::new(64, 2.0, Color::WHITE)?;
    let list = fresh.add(split());
    fresh.frame(&[faded_group(1, [Draw::new(list)])]);
    let diff = retained.image()?.diff(&fresh.image()?, 0);
    assert!(diff.is_empty(), "{diff}");
    Ok(())
}

#[test]
fn trimming_frees_every_cache_and_the_next_frame_redraws_it_in_full() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glass = Draw {
        backdrop: Some(backdrop(Rect::new(20.0, 20.0, 24.0, 24.0), 4.0)),
        ..Draw::default()
    };
    let draws = [Draw::new(scene), faded_group(1, [Draw::new(mark)]), glass];
    canvas.frame(&draws);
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

    let stats = canvas.frame(&draws);
    assert_eq!(
        (stats.group_passes, stats.damaged),
        (1, 64 * 64),
        "everything is drawn again"
    );
    assert!(canvas.image()?.pixels == first.pixels, "and looks the same");
    Ok(())
}

#[test]
fn a_low_memory_trim_returns_the_memory_to_the_driver() -> TestResult {
    let mut canvas = Canvas::new(512, 1.0, Color::WHITE)?;
    let scene = canvas.add(split_scene());
    canvas.frame(&[Draw::new(scene)]);
    let retained = canvas.memory().scene;
    assert!(retained > 0, "the frame retained a scene texture");
    let (textures, bytes) = (canvas.live_textures(), canvas.allocated_bytes());
    canvas.trim(Trim::LowMemory);
    assert!(
        canvas.live_textures() < textures,
        "the GPU backend released the scene texture"
    );
    if let Some(before) = bytes {
        let after = canvas
            .allocated_bytes()
            .ok_or("allocator report disappeared after trim")?;
        let freed = before.saturating_sub(after);
        assert!(
            freed >= retained,
            "freed {freed} bytes of the {retained} byte scene"
        );
    }
    Ok(())
}

#[test]
fn a_low_memory_trim_keeps_the_images_on_screen() -> TestResult {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let image = |canvas: &mut Canvas| -> Result<ListKey, Box<dyn Error>> {
        let mut list = DrawList::new();
        list.push_image(ImageQuad::new(Rect::new(0.0, 0.0, 8.0, 8.0), checker()?));
        Ok(canvas.add(list))
    };
    let (shown, gone) = (image(&mut canvas)?, image(&mut canvas)?);
    canvas.frame(&[Draw::new(shown), Draw::new(gone)]);
    let both = canvas.memory().images;
    canvas.frame(&[Draw::new(shown)]);

    canvas.trim(Trim::LowMemory);
    assert_eq!(
        canvas.memory().images,
        both / 2,
        "only the image still drawn is kept"
    );
    let stats = canvas.frame(&[Draw::new(shown)]);
    assert_eq!(stats.image_bytes_uploaded, 0, "so it is not uploaded again");
    Ok(())
}

#[test]
fn a_cache_the_last_frame_left_unused_expires_after_ten_seconds() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(64, 1.0, Color::WHITE)?;
    let mark = canvas.add(square(Color::RED));
    canvas.frame(&[
        faded_group(1, [Draw::new(mark)]),
        faded_group(2, [Draw::new(mark)]),
    ]);
    let both = canvas.memory().groups;
    canvas.advance(1.0);
    canvas.frame(&[faded_group(2, [Draw::new(mark)]), Draw::new(mark)]);
    assert_eq!(canvas.memory().groups, both, "kept in case it comes back");
    assert_eq!(canvas.next_expiry(), Some(10.0));

    canvas.trim(Trim::Expired(9.0));
    assert_eq!(canvas.memory().groups, both, "not yet");
    assert_eq!(canvas.next_expiry(), Some(10.0), "and still waiting");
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
fn a_backdrop_copy_left_unused_expires_after_ten_seconds() -> Result<(), GpuError> {
    let mut canvas = Canvas::new(256, 1.0, Color::WHITE)?;
    let glass = wide_glass(Rect::new(16.0, 16.0, 224.0, 224.0));
    let (frame, above) = (
        under_glass(&mut canvas, &[&glass]),
        canvas.add(square(Color::RED)),
    );
    canvas.frame(&frame((1.0, 0.0, 100.0)));
    let kept = canvas.memory().backdrops;
    canvas.advance(1.0);
    let mut layers = frame((1.0, 0.0, 100.0));
    layers.push(moved(above, 200.0, 200.0));
    let stats = canvas.frame(&layers);
    assert_eq!(stats.backdrops_reused, 1, "drawing above it reads nothing");
    assert_eq!(canvas.next_expiry(), Some(10.0));

    canvas.trim(Trim::Expired(9.0));
    assert_eq!(canvas.memory().backdrops, kept, "not yet");
    assert_eq!(canvas.next_expiry(), Some(10.0), "and still waiting");
    canvas.trim(Trim::Expired(10.0));
    let released = canvas.memory().backdrops;
    assert!(released < kept / 2, "{released} of {kept} bytes");
    assert_eq!(canvas.next_expiry(), None, "nothing else is waiting");

    canvas.advance(10.0);
    let stats = canvas.frame(&frame((1.0, 4.0, 100.0)));
    assert_eq!(stats.damaged, 256 * 256, "a small change needs it back");
    assert_eq!(canvas.memory().backdrops, kept);
    let stats = canvas.frame(&frame((1.0, 8.0, 100.0)));
    assert!(stats.damaged < GLASS_PIXELS / 2, "{}", stats.damaged);
    Ok(())
}
