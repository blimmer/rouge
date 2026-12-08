use rouge_core::testing::{
    BLUE, GREEN, LINEAR, RED, TestError, TestResult, TestUi, TestUiBuilder, WHITE, assert_near,
};
use rouge_core::{
    Color, ColorMatrix, Corners, Glass, Pose, Rect, Scrollable, Styled, SurfaceError,
    SurfaceSource, SurfaceStatus, View, div, scroll, scroll_handle, show, surface, text,
};
use rouge_reactive::signal;
#[cfg(target_os = "macos")]
use rouge_render::Sharing;
use rouge_render::testing::{Pattern, TestSurface, TestSurfaceBuilder, TestSurfaceError};
use rouge_render::{
    AlphaMode, BufferDesc, Frame, Origin, Point, SurfaceConfig, SurfaceEvent, SurfaceId,
    surface_channel,
};
use std::assert_matches;
use std::cell::Cell;
use std::error::Error;
use std::time::{Duration, Instant};
use wgpu::{TexelCopyBufferLayout, TextureFormat};

const QUADRANTS: Pattern = Pattern::quadrants([RED, GREEN, BLUE, WHITE]);

#[rouge_core::test]
fn a_surface_is_laid_out_like_a_leaf_and_shows_its_producers_frames() -> TestResult {
    let (mut producer, source) = TestSurface::new();
    let mut ui = TestUiBuilder::default()
        .size(100.0, 100.0)
        .scale(2.0)
        .build(|| div().p(10.0).child(surface(source).w(80.0).h(40.0)));
    ui.draw()?;
    producer.pump()?;
    assert_eq!(config(&producer)?, (160, 80, 2.0, true));
    producer.present(Pattern::quadrants([RED, GREEN, BLUE, WHITE]))?;
    let image = ui.render()?;
    assert_near(image.pixel(40, 40), RED, "top left");
    assert_near(image.pixel(160, 90), WHITE, "bottom right");
    assert_near(image.pixel(10, 10), [0, 0, 0, 0], "padding");
    assert_eq!(ui.bounds(50.0, 30.0)?, Rect::new(10.0, 10.0, 80.0, 40.0));
    Ok(())
}

#[rouge_core::test]
fn a_new_frame_costs_no_reactive_layout_or_paint_work() -> TestResult {
    let (mut producer, mut ui) = filled(|source| surface(source).size(100.0))?;
    producer.present(Pattern::Solid(RED))?;
    ui.render()?;
    let before = ui.stats();
    producer.present(Pattern::Solid(BLUE))?;
    ui.advance(0.016);
    assert_near(ui.pixel(50, 50)?, BLUE, "the new frame");
    let after = ui.stats();
    assert_eq!(
        (after.layouts, after.paints, after.reactive.effects_run),
        (before.layouts, before.paints, before.reactive.effects_run)
    );
    Ok(())
}

#[rouge_core::test]
fn a_surface_is_attached_again_to_a_new_gpu_and_shows_its_next_frame() -> TestResult {
    let (mut producer, mut ui) = filled(|source| {
        div()
            .flex()
            .col()
            .size_full()
            .child(div().p(4.0).bg(Color::RED).child(text("Hello")))
            .child(surface(source).size(50.0))
    })?;
    producer.present(Pattern::Solid(GREEN))?;
    let before = ui.render()?;
    ui.reconnect_gpu()?;
    assert_matches!(
        producer.pump()?,
        [SurfaceEvent::Attached, SurfaceEvent::Configure(_)]
    );
    producer.present(Pattern::Solid(GREEN))?;
    assert_eq!(ui.render()?, before, "layers, text, and surface match");
    Ok(())
}

#[rouge_core::test]
fn resizing_reconfigures_the_producer_and_stretches_the_old_frame() -> TestResult {
    let width = signal(50.0);
    let (mut producer, mut ui) =
        filled(move |source| surface(source).w(move || width.get()).h(100.0))?;
    producer.present(Pattern::quadrants([RED, GREEN, BLUE, WHITE]))?;
    ui.render()?;
    width.set(100.0);
    ui.advance(0.0);
    let image = ui.render()?;
    assert_near(image.pixel(75, 25), GREEN, "the old frame stretches");
    producer.pump()?;
    assert_eq!(config(&producer)?, (100, 100, 1.0, true));
    Ok(())
}

#[rouge_core::test]
fn hidden_clipped_and_occluded_surfaces_are_not_visible() -> TestResult {
    let handle = scroll_handle();
    let (mut producer, mut ui) = filled(move |source| {
        scroll()
            .size(100.0)
            .scroll_handle(handle)
            .child(div().h(100.0))
            .child(surface(source).size(100.0))
    })?;
    assert!(!config(&producer)?.3, "scrolled out of view");
    handle.scroll_to(Point::new(0.0, 100.0));
    ui.advance(0.0);
    ui.draw()?;
    producer.pump()?;
    assert!(config(&producer)?.3, "scrolled into view");
    ui.set_visible(false);
    ui.draw()?;
    producer.pump()?;
    assert!(!config(&producer)?.3, "the window is occluded");
    let (invisible, _ui) = filled(|source| surface(source).size(100.0).invisible())?;
    assert!(!config(&invisible)?.3, "the element is invisible");
    Ok(())
}

#[rouge_core::test]
fn a_surface_under_an_invisible_ancestor_is_not_visible() -> TestResult {
    let hidden = signal(false);
    let (mut producer, mut ui) = filled(move |source| {
        div()
            .size(100.0)
            .when(hidden, Styled::invisible)
            .child(surface(source).size(100.0))
    })?;
    assert!(config(&producer)?.3, "shown");
    hidden.set(true);
    ui.advance(0.0);
    ui.draw()?;
    producer.pump()?;
    assert!(!config(&producer)?.3, "the ancestor is invisible");
    Ok(())
}

#[rouge_core::test]
fn a_failed_surface_shows_its_fallback_and_reports_its_status() -> TestResult {
    let status = signal(SurfaceStatus::Waiting);
    let (mut producer, mut ui) = filled(move |source| {
        surface(source)
            .size(100.0)
            .status(status)
            .fallback(|error| div().test_id("fallback").child(text(error.to_string())))
    })?;
    producer.present(Pattern::Solid(RED))?;
    ui.draw()?;
    ui.advance(0.0);
    assert_eq!(status.get_untracked(), SurfaceStatus::Live);
    assert!(ui.rect_of("fallback").is_err());
    producer.fail(SurfaceError::Producer("no GPU".into()));
    ui.draw()?;
    ui.advance(0.0);
    assert_eq!(
        status.get_untracked(),
        SurfaceStatus::Failed(SurfaceError::Producer("no GPU".into()))
    );
    assert!(ui.rect_of("fallback").is_ok());
    Ok(())
}

#[rouge_core::test]
fn removing_a_surface_detaches_the_producer_after_its_exit() -> TestResult {
    let open = signal(true);
    let (mut producer, mut ui) = filled(move |source| {
        let source = Cell::new(Some(source));
        show(
            move || open.get(),
            move || source.take().map(|source| surface(source).size(100.0)),
        )
        .exit(Pose::new().opacity(0.0), LINEAR)
    })?;
    producer.present(Pattern::Solid(RED))?;
    ui.render()?;
    open.set(false);
    ui.advance(0.0);
    ui.draw()?;
    producer.pump()?;
    assert!(producer.is_detached());
    ui.advance(0.5);
    assert!(ui.pixel(50, 50)?[0] > 0, "the last frame fades out");
    assert_eq!(ui.surfaces()?.stats().surfaces, 1);
    ui.run(1.0);
    ui.draw()?;
    assert_eq!(ui.surfaces()?.stats().surfaces, 0);
    Ok(())
}

#[rouge_core::test]
fn a_presented_frame_is_sampled_in_place_and_costs_no_upload() -> TestResult {
    let status = signal(SurfaceStatus::Waiting);
    let (mut surface, mut ui) = scene(TestSurface::builder().size(100, 100), |source| {
        surface(source).size(100.0).status(status)
    })?;
    surface.present(QUADRANTS)?;
    let first = ui.draw()?;
    let image = ui.render()?;
    assert_near(image.pixel(25, 25), RED, "top left");
    assert_near(image.pixel(75, 25), GREEN, "top right");
    assert_near(image.pixel(25, 75), BLUE, "bottom left");
    assert_near(image.pixel(75, 75), WHITE, "bottom right");
    assert_eq!(first.surfaces, 1);
    ui.advance(0.0);
    assert_eq!(status.get_untracked(), SurfaceStatus::Live);

    surface.present(Pattern::Solid(BLUE))?;
    let second = ui.draw()?;
    assert_near(ui.pixel(25, 25)?, BLUE, "the next frame");
    assert_eq!(
        (second.instance_bytes_uploaded, second.image_bytes_uploaded),
        (0, 0),
        "a new surface frame uploads nothing"
    );
    Ok(())
}

#[rouge_core::test]
fn bottom_left_frames_are_flipped_while_sampling() -> TestResult {
    let (mut surface, mut ui) = square(TestSurface::builder().size(100, 100))?;
    surface.present_flipped(QUADRANTS, |frame| frame.origin(Origin::BottomLeft))?;
    let image = ui.render()?;
    assert_near(image.pixel(25, 25), RED, "top left");
    assert_near(image.pixel(25, 75), BLUE, "bottom left");
    Ok(())
}

#[rouge_core::test]
fn alpha_modes_blend_premultiplied_pixels_or_ignore_alpha() -> TestResult {
    let half = [0, 0, 128, 128];
    let (mut surface, mut ui) = square(TestSurface::builder().size(100, 100))?;
    surface.present(Pattern::Solid(half))?;
    assert_near(ui.pixel(50, 50)?, [127, 127, 255, 255], "over white");

    surface.present_frame(Pattern::Solid(half), |frame| frame.alpha(AlphaMode::Opaque))?;
    assert_near(ui.pixel(50, 50)?, [0, 0, 128, 255], "opaque");
    Ok(())
}

#[rouge_core::test]
fn the_region_selects_part_of_the_buffer_and_stretches_it() -> TestResult {
    let (mut surface, mut ui) = square(TestSurface::builder().size(100, 100))?;
    surface.present_frame(QUADRANTS, |frame| {
        frame.region(Rect::new(50.0, 0.0, 50.0, 50.0))
    })?;
    let image = ui.render()?;
    assert_near(image.pixel(5, 5), GREEN, "top left of the region");
    assert_near(image.pixel(95, 95), GREEN, "the region fills the layer");
    Ok(())
}

#[rouge_core::test]
fn a_surface_layer_is_clipped_transformed_and_faded_like_any_layer() -> TestResult {
    let (mut surface, mut ui) = scene(TestSurface::builder().size(100, 100), |source| {
        surface(source)
            .size(100.0)
            .rounded(Corners::all(30.0))
            .scale(0.5)
            .opacity(0.5)
    })?;
    surface.present(Pattern::Solid(RED))?;
    let image = ui.render()?;
    assert_near(image.pixel(10, 10), WHITE, "outside the scaled layer");
    assert_near(image.pixel(27, 27), WHITE, "the rounded corner is clipped");
    assert_near(image.pixel(50, 50), [255, 128, 128, 255], "half opacity");
    Ok(())
}

#[rouge_core::test]
fn a_content_effect_over_a_surface_refreshes_on_every_frame() -> TestResult {
    let (mut surface, mut ui) = scene(TestSurface::builder().size(100, 100), |source| {
        div()
            .size(100.0)
            .layer()
            .effect(ColorMatrix::IDENTITY)
            .child(surface(source).size_full())
    })?;
    surface.present(Pattern::Solid(RED))?;
    assert_near(ui.pixel(50, 50)?, RED, "first frame");
    surface.present(Pattern::Solid(BLUE))?;
    let stats = ui.draw()?;
    assert_near(ui.pixel(50, 50)?, BLUE, "the cached group re-rendered");
    assert_eq!(stats.group_passes, 1);
    Ok(())
}

#[rouge_core::test]
fn glass_over_a_surface_does_not_reuse_a_stale_backdrop() -> TestResult {
    let (mut producer, mut ui) = scene(TestSurface::builder().size(100, 100), |source| {
        div().size_full().child(surface(source).size(100.0)).child(
            div()
                .absolute()
                .left(20.0)
                .top(20.0)
                .size(60.0)
                .backdrop(Glass::frosted(8.0)),
        )
    })?;
    producer.present(Pattern::Solid(RED))?;
    ui.draw()?;
    let before = ui.pixel(50, 50)?;
    ui.draw()?;
    producer.present(Pattern::Solid(BLUE))?;
    let stats = ui.draw()?;
    let after = ui.pixel(50, 50)?;
    assert!(
        before[0] > after[0] && after[2] > before[2],
        "{before:?} -> {after:?}"
    );
    assert_eq!(stats.backdrops_reused, 0);
    Ok(())
}

#[rouge_core::test]
fn the_mailbox_keeps_the_newest_frame_and_returns_the_rest() -> TestResult {
    let (mut surface, mut ui) = square(TestSurface::builder().size(100, 100))?;
    surface.present(Pattern::Solid(RED))?;
    surface.present(Pattern::Solid(BLUE))?;
    assert_near(ui.pixel(50, 50)?, BLUE, "the newest frame");
    surface.pump()?;
    assert_eq!(
        surface.free_buffers(),
        2,
        "the discarded buffer is free again"
    );
    assert_eq!(ui.surfaces()?.stats().frames_discarded, 1);
    Ok(())
}

#[rouge_core::test]
fn a_replaced_buffer_is_released_after_the_gpu_finishes_with_it() -> TestResult {
    let (mut surface, mut ui) = square(TestSurface::builder().size(100, 100).buffers(2))?;
    surface.present(Pattern::Solid(RED))?;
    ui.draw()?;
    surface.present(Pattern::Solid(BLUE))?;
    assert_matches!(
        surface.present(Pattern::Solid(RED)),
        Err(TestSurfaceError::NoFreeBuffer)
    );
    ui.draw()?;
    ui.wait()?;
    ui.surfaces()?.maintain();
    surface.pump()?;
    assert_eq!(surface.free_buffers(), 1);
    surface.present(Pattern::Solid(RED))?;
    Ok(())
}

#[rouge_core::test]
fn frame_requests_are_answered_after_presenting_only_while_visible() -> TestResult {
    let (mut surface, mut ui) = square(TestSurface::builder().size(100, 100))?;
    let now = Instant::now();
    let interval = Duration::from_millis(8);
    surface.request_frame();
    let surfaces = ui.surfaces()?;
    surfaces.latch();
    assert!(surfaces.needs_frame());
    surfaces.presented(now, interval);
    assert!(!surfaces.needs_frame());
    let events = surface.pump()?.to_vec();
    assert!(events.iter().any(
        |event| matches!(event, SurfaceEvent::FrameRequest { target } if *target == now + interval)
    ));

    place(&mut ui, surface.id(), false)?;
    surface.request_frame();
    ui.surfaces()?.latch();
    assert!(
        !ui.surfaces()?.needs_frame(),
        "hidden surfaces are not paced"
    );
    Ok(())
}

#[rouge_core::test]
fn configuration_changes_are_sent_once() -> TestResult {
    let (mut surface, mut ui) = square(TestSurface::builder())?;
    assert!(surface.config().is_some());
    place(&mut ui, surface.id(), true)?;
    ui.surfaces()?.latch();
    assert!(
        surface.pump()?.is_empty(),
        "an unchanged placement is not resent"
    );
    place(&mut ui, surface.id(), false)?;
    ui.surfaces()?.latch();
    let events = surface.pump()?.to_vec();
    assert_eq!(events.len(), 1);
    let config = surface.config().ok_or("no config")?;
    assert!(!config.visible);
    assert_eq!((config.width, config.height), (100, 100));
    Ok(())
}

#[rouge_core::test]
fn a_detached_surface_keeps_its_last_frame_until_its_layer_is_gone() -> TestResult {
    let mounted = signal(true);
    let (mut surface, mut ui) = scene(TestSurface::builder().size(100, 100), move |source| {
        let source = Cell::new(Some(source));
        show(
            move || mounted.get(),
            move || source.take().map(|source| surface(source).size(100.0)),
        )
    })?;
    surface.present(Pattern::Solid(RED))?;
    ui.draw()?;
    ui.surfaces()?.detach(surface.id());
    ui.draw()?;
    surface.pump()?;
    assert!(surface.is_detached());
    assert_near(ui.pixel(50, 50)?, RED, "the last frame stays");
    assert_eq!(ui.surfaces()?.stats().surfaces, 1);

    mounted.set(false);
    ui.advance(0.0);
    ui.draw()?;
    ui.wait()?;
    ui.surfaces()?.maintain();
    assert_eq!(ui.surfaces()?.stats().surfaces, 0);
    surface.pump()?;
    assert_eq!(surface.free_buffers(), 3, "the last buffer is released");
    Ok(())
}

#[rouge_core::test]
fn a_failing_producer_reports_its_error() -> TestResult {
    let status = signal(SurfaceStatus::Waiting);
    let (surface, mut ui) = scene(TestSurface::builder().size(100, 100), |source| {
        surface(source).size(100.0).status(status)
    })?;
    surface.fail(SurfaceError::Producer("the page crashed".into()));
    ui.draw()?;
    ui.advance(0.0);
    assert_eq!(
        status.get_untracked(),
        SurfaceStatus::Failed(SurfaceError::Producer("the page crashed".into()))
    );
    Ok(())
}

#[rouge_core::test]
fn srgb_buffers_are_rejected() -> TestResult {
    let builder = TestSurface::builder()
        .size(100, 100)
        .format(TextureFormat::Bgra8UnormSrgb);
    let (mut producer, source) = builder.build();
    mount(|| surface(source).size(100.0))?;
    assert_matches!(
        producer.pump(),
        Err(TestSurfaceError::Surface(SurfaceError::Format(
            TextureFormat::Bgra8UnormSrgb
        )))
    );
    Ok(())
}

#[rouge_core::test]
fn a_producer_can_drive_the_protocol_directly() -> TestResult {
    let (mut producer, source) = surface_channel();
    let mut ui = mount(|| surface(source).size(100.0))?;
    assert_eq!(producer.try_recv(), Some(SurfaceEvent::Attached));
    assert_matches!(producer.try_recv(), Some(SurfaceEvent::Configure(_)));
    producer.configure(BufferDesc::new(4, 4).count(1))?;
    let queue = producer
        .cx()
        .ok_or("the producer was not attached")?
        .queue()
        .clone();
    let (buffer, shared) = producer.acquire().ok_or("no free buffer")?;
    let pixels: Vec<u8> = [0u8, 0, 255, 255].repeat(16);
    queue.write_texture(
        shared.texture().as_image_copy(),
        &pixels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(16),
            rows_per_image: None,
        },
        shared.texture().size(),
    );
    assert!(producer.acquire().is_none(), "the only buffer is in use");
    producer.submit(Frame::new(buffer));
    assert_near(ui.pixel(50, 50)?, RED, "BGRA bytes from the producer");
    Ok(())
}

#[cfg(target_os = "macos")]
#[rouge_core::test]
fn io_surface_buffers_are_rendered_into_and_sampled_without_copies() -> TestResult {
    let builder = TestSurface::builder()
        .size(100, 100)
        .sharing(Sharing::Native);
    let (mut surface, mut ui) = square(builder)?;
    assert!(surface.buffers().iter().all(|b| b.io_surface().is_some()));
    surface.present(QUADRANTS)?;
    let image = ui.render()?;
    assert_near(image.pixel(25, 25), RED, "top left");
    assert_near(image.pixel(75, 75), WHITE, "bottom right");
    Ok(())
}

#[cfg(target_os = "macos")]
#[rouge_core::test]
fn an_io_surface_written_by_the_producer_is_shown_as_is() -> TestResult {
    let (mut producer, source) = surface_channel();
    let mut ui = mount(|| surface(source).size(100.0))?;
    assert_eq!(producer.try_recv(), Some(SurfaceEvent::Attached));
    producer.configure(BufferDesc::new(8, 8).count(1).sharing(Sharing::Native))?;
    let (buffer, shared) = producer.acquire().ok_or("no free buffer")?;
    let io = shared.io_surface().ok_or("not an IOSurface")?;
    io.write(|bytes, stride| {
        for row in bytes.chunks_mut(stride) {
            for pixel in row[..32].chunks_mut(4) {
                pixel.copy_from_slice(&[255, 0, 0, 255]);
            }
        }
    })?;
    producer.submit(Frame::new(buffer));
    let stats = ui.draw()?;
    assert_near(ui.pixel(50, 50)?, BLUE, "the producer's BGRA pixels");
    assert_eq!(stats.image_bytes_uploaded, 0);
    Ok(())
}

fn mount<T: View>(view: impl FnOnce() -> T) -> Result<TestUi, TestError> {
    let mut ui = TestUiBuilder::default()
        .size(100.0, 100.0)
        .clear(Color::WHITE)
        .build(view);
    ui.draw()?;
    Ok(ui)
}

fn scene<T: View>(
    builder: TestSurfaceBuilder,
    view: impl FnOnce(SurfaceSource) -> T,
) -> Result<(TestSurface, TestUi), Box<dyn Error>> {
    let (mut producer, source) = builder.build();
    let ui = mount(|| view(source))?;
    producer.pump()?;
    Ok((producer, ui))
}

fn filled<T: View>(
    view: impl FnOnce(SurfaceSource) -> T,
) -> Result<(TestSurface, TestUi), Box<dyn Error>> {
    scene(TestSurface::builder(), view)
}

fn square(builder: TestSurfaceBuilder) -> Result<(TestSurface, TestUi), Box<dyn Error>> {
    scene(builder, |source| surface(source).size(100.0))
}

fn config(producer: &TestSurface) -> Result<(u32, u32, f32, bool), &'static str> {
    let SurfaceConfig {
        width,
        height,
        scale,
        visible,
        ..
    } = producer
        .config()
        .ok_or("the producer was never configured")?;
    Ok((width, height, scale, visible))
}

fn place(ui: &mut TestUi, id: SurfaceId, visible: bool) -> Result<(), TestError> {
    let config = SurfaceConfig {
        width: 100,
        height: 100,
        scale: 1.0,
        visible,
    };
    ui.surfaces()?.place(id, config);
    Ok(())
}
