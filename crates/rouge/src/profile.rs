use crate::platform::{log, warn};
use rouge_core::{FrameStats, FrameTiming, Ui};
use rouge_render::Point;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use tracing::level_filters::LevelFilter;
use tracing::subscriber::set_global_default;
use tracing::trace;
#[cfg(not(target_arch = "wasm32"))]
use tracing_chrome::{ChromeLayerBuilder, FlushGuard};
use tracing_subscriber::Registry;
#[cfg(not(target_arch = "wasm32"))]
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::{Layer, SubscriberExt};
use web_time::Instant;
use wgpu::PresentMode;

const BUDGET: Duration = Duration::from_micros(16_667);

#[derive(Clone, Debug)]
pub(crate) struct ProfileSettings {
    pub(crate) bench: Option<String>,
    pub(crate) trace: Option<String>,
    pub(crate) present_mode: Option<PresentMode>,
    pub(crate) exit_after_frames: Option<u64>,
    pub(crate) proof: bool,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub(crate) layout_delay: Option<Duration>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub(crate) present_delay: Option<Duration>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub(crate) resize_sync: bool,
}

impl ProfileSettings {
    pub(crate) fn read(setting: impl Fn(&str) -> Option<String>) -> Self {
        ProfileSettings {
            bench: setting("rouge_bench"),
            trace: setting("rouge_profile"),
            present_mode: setting("rouge_present_mode").and_then(|mode| present_mode(&mode)),
            exit_after_frames: setting("rouge_exit_after_frames").and_then(|n| n.parse().ok()),
            proof: setting("rouge_proof").is_some_and(|proof| proof != "0"),
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            layout_delay: setting("rouge_layout_delay").and_then(|delay| millis(&delay)),
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            present_delay: setting("rouge_present_delay").and_then(|delay| millis(&delay)),
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            resize_sync: setting("rouge_resize_sync").is_none_or(|sync| sync != "off"),
        }
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn millis(delay: &str) -> Option<Duration> {
    let millis = delay.parse().ok().map(Duration::from_millis);
    if millis.is_none() {
        warn(&format!(
            "a delay is a whole number of milliseconds, not `{delay}`"
        ));
    }
    millis
}

fn present_mode(mode: &str) -> Option<PresentMode> {
    match mode.to_ascii_lowercase().as_str() {
        "fifo" => Some(PresentMode::Fifo),
        "fifo-relaxed" => Some(PresentMode::FifoRelaxed),
        "mailbox" => Some(PresentMode::Mailbox),
        "immediate" => Some(PresentMode::Immediate),
        "auto-vsync" => Some(PresentMode::AutoVsync),
        "auto-no-vsync" => Some(PresentMode::AutoNoVsync),
        _ => {
            warn(&format!("unknown present mode `{mode}`"));
            None
        }
    }
}

pub(crate) fn subscribe(layer: impl Layer<Registry> + Send + Sync + 'static) -> bool {
    let subscribed = set_global_default(Registry::default().with(layer)).is_ok();
    if !subscribed {
        warn("profiling is ignored because a tracing subscriber is already set");
    }
    subscribed
}

struct Bench {
    pixels: f32,
    remaining: u32,
    direction: f32,
}

pub(crate) struct Profile {
    environment: String,
    bench: Option<Bench>,
    intervals: Vec<Duration>,
    timings: Vec<FrameTiming>,
    last: Option<Instant>,
    counting: bool,
    previous: FrameStats,
    first: FrameStats,
    settles: Vec<Duration>,
    unsettled: usize,
}

impl Profile {
    pub(crate) fn new(
        stats: FrameStats,
        settings: &ProfileSettings,
        environment: impl FnOnce() -> String,
    ) -> Result<Option<Profile>, String> {
        let bench = match &settings.bench {
            Some(spec) => Some(parse_bench(spec)?),
            None => None,
        };
        if bench.is_none() && settings.trace.is_none() {
            return Ok(None);
        }
        Ok(Some(Profile {
            environment: environment(),
            bench,
            intervals: Vec::new(),
            timings: Vec::new(),
            last: None,
            counting: true,
            previous: stats,
            first: stats,
            settles: Vec::new(),
            unsettled: 0,
        }))
    }

    pub(crate) fn wants_frames(&self) -> bool {
        self.bench.as_ref().is_some_and(|bench| bench.remaining > 0)
    }

    pub(crate) fn finished(&self) -> bool {
        self.bench
            .as_ref()
            .is_some_and(|bench| bench.remaining == 0)
    }

    pub(crate) fn before_update(&mut self, ui: &mut Ui, center: Point) {
        let Some(bench) = self.bench.as_mut().filter(|bench| bench.remaining > 0) else {
            return;
        };
        ui.pointer_moved(center);
        let delta = |direction: f32| Point::new(0.0, -bench.pixels * direction);
        self.counting = ui.scroll(delta(bench.direction)) || {
            bench.direction = -bench.direction;
            ui.scroll(delta(bench.direction))
        };
    }

    pub(crate) fn after_frame(&mut self, ui: &mut Ui) {
        if let Some(bench) = &mut self.bench {
            bench.remaining -= u32::from(self.counting && bench.remaining > 0);
        }
        let now = Instant::now();
        if let Some(last) = self.last.replace(now)
            && self.counting
        {
            self.intervals.push(now - last);
            self.timings.push(ui.frame_timing());
        }
        let stats = ui.stats();
        let frame = stats - self.previous;
        let timing = ui.frame_timing();
        trace!(target: "rouge::frame", ?frame, ?timing);
        self.previous = stats;
    }

    fn summary(&self) -> String {
        let intervals = Percentiles::new(self.intervals.iter().copied());
        let over = self
            .intervals
            .iter()
            .filter(|interval| **interval > BUDGET)
            .count();
        let phase = |name: &str, duration: fn(&FrameTiming) -> Duration| {
            let durations = Percentiles::new(self.timings.iter().map(duration));
            format!("{name:<10} {durations}")
        };
        let phases = [
            phase("advance", |t| t.advance),
            phase("flush", |t| t.flush),
            phase("publish", |t| t.publish),
            phase("layout", |t| t.layout),
            phase("paint", |t| t.paint),
            phase("surfaces", |t| t.surfaces),
            phase("commit", |t| t.commit),
            phase("encode", |t| t.composite.encode),
            phase("acquire", |t| t.composite.acquire),
            phase("present", |t| t.composite.present),
        ];
        let settles = Percentiles::new(self.settles.iter().copied());
        format!(
            "rouge profile: {} frames, interval {intervals}, {over} over {:.1} ms\nresizes: {} waited for a frame, {} without one, settle {settles}\nphases:\n{}\n{}\n{:#?}",
            self.intervals.len(),
            BUDGET.as_secs_f64() * 1000.0,
            self.settles.len(),
            self.unsettled,
            phases.join("\n"),
            self.environment,
            self.previous - self.first,
        )
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
impl Profile {
    pub(crate) fn settled(&mut self, waited: Duration, settled: bool) {
        self.settles.push(waited);
        self.unsettled += usize::from(!settled);
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        log(&self.summary());
    }
}

struct Percentiles(Vec<Duration>);

impl Percentiles {
    fn new(durations: impl Iterator<Item = Duration>) -> Self {
        let mut sorted: Vec<Duration> = durations.collect();
        sorted.sort();
        Percentiles(sorted)
    }

    fn ms(&self, p: f64) -> f64 {
        let index = ((p * self.0.len() as f64) as usize).min(self.0.len().max(1) - 1);
        self.0
            .get(index)
            .map_or(0.0, |duration| duration.as_secs_f64() * 1000.0)
    }
}

impl Display for Percentiles {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write!(
            f,
            "ms p50 {:.2} p90 {:.2} p99 {:.2} max {:.2}",
            self.ms(0.5),
            self.ms(0.9),
            self.ms(0.99),
            self.ms(1.0),
        )
    }
}

fn parse_bench(spec: &str) -> Result<Bench, String> {
    let mut parts = spec.strip_prefix("scroll:").unwrap_or_default().split(':');
    let pixels = parts.next().and_then(|p| p.parse().ok());
    let frames = parts.next().and_then(|f| f.parse().ok());
    match (pixels, frames) {
        (Some(pixels), Some(remaining)) => Ok(Bench {
            pixels,
            remaining,
            direction: 1.0,
        }),
        _ => Err(format!(
            "a bench must look like `scroll:<px per frame>:<frames>`, not `{spec}`"
        )),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn trace(settings: &ProfileSettings) -> Option<FlushGuard> {
    let path = settings.trace.as_deref().filter(|path| !path.is_empty())?;
    let (layer, guard) = ChromeLayerBuilder::new()
        .file(path)
        .include_args(true)
        .build();
    let layer = layer.with_filter(
        Targets::new()
            .with_target("winit", LevelFilter::OFF)
            .with_default(LevelFilter::TRACE),
    );
    subscribe(layer).then(|| {
        eprintln!("rouge profile: tracing to {path}");
        guard
    })
}
