use rouge_core::{
    Color, CompositorEvent, Credit, Frame, Message, Pacing, Size, Styled, Ui, WindowConfig,
    WindowId, div, mailbox, spawn,
};
use rouge_render::Target;
use rouge_render::headless::headless_gpu;
use std::error::Error;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const WINDOW: WindowId = WindowId(3);
const WAIT: Duration = Duration::from_secs(5);

#[rouge_core::test]
fn commits_cross_to_the_compositor_thread_and_are_acknowledged() -> Result<(), Box<dyn Error>> {
    let gpu = headless_gpu()?;
    let (messages, mailbox, events) = mailbox();
    let (woken, wakes) = channel();
    let wake = move || {
        let _ = woken.send(());
    };
    let thread = spawn(gpu.clone(), messages.clone(), mailbox, Instant::now(), wake)?;
    let config = WindowConfig {
        interval: Duration::from_millis(8),
        visible: true,
        pacing: Pacing::Compositor,
    };
    let open = Message::Open(WINDOW, Target::offscreen(&gpu, 32, 32), config);
    messages.send(open).map_err(|_| "the thread is gone")?;
    let mut ui = Ui::new(Size::new(32.0, 32.0), || div().size_full().bg(Color::WHITE));
    ui.update();
    let mut credit = Credit::default();
    let commit = Message::Commit(WINDOW, credit.send(ui.commit()));
    messages.send(commit).map_err(|_| "the thread is gone")?;

    wakes.recv_timeout(WAIT)?;
    let (window, event) = events.recv_timeout(WAIT)?;
    assert_eq!(window, WINDOW);
    assert!(
        matches!(
            event,
            CompositorEvent::Presented(Frame {
                seq: 1,
                size: (32, 32),
                composite: Some(_),
            })
        ),
        "{event:?}"
    );
    (messages.send(Message::Shutdown)).map_err(|_| "the thread is gone")?;
    let targets = thread.join().map_err(|_| "the compositor panicked")?;
    assert_eq!(targets.len(), 1, "targets come back to the caller's thread");
    Ok(())
}
