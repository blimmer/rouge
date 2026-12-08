use crate::common::TestResult;
use rouge_render::headless::headless_gpu;
use rouge_render::testing::{Pattern, TestSurface};
use rouge_render::{BufferDesc, Frame, SurfaceEvent, Surfaces, surface_channel};

#[test]
fn a_frame_queued_before_a_reconnect_is_released_and_never_shown() -> TestResult {
    let mut surfaces = Surfaces::new(&headless_gpu()?);
    let (mut producer, source) = TestSurface::builder().size(8, 8).build();
    surfaces.attach(source, |_| {});
    producer.pump()?;
    producer.present(Pattern::Solid([255, 0, 0, 255]))?;
    surfaces.reconnect(&headless_gpu()?);
    surfaces.latch();
    assert_eq!(
        surfaces.frame(producer.id()),
        None,
        "nothing from the old device"
    );
    let stats = surfaces.stats();
    assert_eq!((stats.frames_submitted, stats.frames_discarded), (1, 1));
    Ok(())
}

#[test]
fn a_producer_still_using_the_old_attachment_cannot_register_a_texture() -> TestResult {
    let mut surfaces = Surfaces::new(&headless_gpu()?);
    let (mut producer, source) = surface_channel();
    surfaces.attach(source, |_| {});
    assert_eq!(producer.try_recv(), Some(SurfaceEvent::Attached));
    surfaces.reconnect(&headless_gpu()?);
    let desc = BufferDesc::new(4, 4).count(1);
    producer.configure(desc)?;
    let (old, _) = producer.acquire().ok_or("missing old buffer")?;
    producer.submit(Frame::new(old));
    assert!(!surfaces.latch());
    assert_eq!(surfaces.frame(producer.id()), None);
    assert_eq!(producer.try_recv(), Some(SurfaceEvent::Attached));
    producer.configure(desc)?;
    let (fresh, _) = producer.acquire().ok_or("missing replacement buffer")?;
    producer.submit(Frame::new(fresh));
    assert!(surfaces.latch());
    assert_eq!(surfaces.frame(producer.id()), Some(1));
    Ok(())
}

#[test]
fn reconnect_returns_latched_and_queued_buffers_to_a_producer_that_is_not_reattached() -> TestResult
{
    let mut surfaces = Surfaces::new(&headless_gpu()?);
    let (mut producer, source) = surface_channel();
    surfaces.attach(source, |_| {});
    assert_eq!(producer.try_recv(), Some(SurfaceEvent::Attached));
    producer.configure(BufferDesc::new(4, 4).count(2))?;
    let (latched, _) = producer.acquire().ok_or("missing first buffer")?;
    producer.submit(Frame::new(latched));
    assert!(surfaces.latch());
    let (queued, _) = producer.acquire().ok_or("missing second buffer")?;
    producer.submit(Frame::new(queued));
    assert_eq!(producer.free_buffers(), 0);
    surfaces.detach(producer.id());
    surfaces.reconnect(&headless_gpu()?);
    assert_eq!(producer.try_recv(), Some(SurfaceEvent::Detached));
    assert_eq!(producer.try_recv(), None);
    assert_eq!(producer.free_buffers(), 2);
    Ok(())
}
