use crate::access::Role;
use crate::container::InputKind;
use crate::event::{KeyEvent, PointerButton, TouchPhase};
use crate::outline::Outline;
use crate::tree::FrameStats;
use crate::ui::Ui;
use rouge_render::GpuError;
#[cfg(not(target_arch = "wasm32"))]
use rouge_render::headless::{EncodeError, Image};
use rouge_render::{Edges, Point, Rect, Size};
use std::fmt::{Display, Formatter, Result as FmtResult};
#[cfg(not(target_arch = "wasm32"))]
use std::fs::{create_dir_all, write};
use std::io::Error as IoError;
use std::iter::from_fn;
use std::ops::DerefMut;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::str::FromStr;
use std::task::{Context, Poll, Waker};
use std::vec::IntoIter;
use thiserror::Error;

mod journal;
mod lift;

pub use journal::Journal;
pub(crate) use lift::{Input, Snapshot, round};
pub use rouge_inspect::{Actor, Entry, Turn};

pub(crate) const DRAG_STEPS: u8 = 8;
const NEAR_SHOWN: usize = 3;
const STEPS: &str = "click, double-click, right-click, hover, tap, type, press, scroll, drag, size, \
                     input, safe-area, keyboard, back, advance, run, idle, outline, diff, text, rect, \
                     inspect, work, shot, film, expect, explain";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub name: String,
    pub near: Vec<String>,
    pub known: usize,
}

impl Missing {
    pub fn new(name: impl Into<String>, known: &[String]) -> Missing {
        let name = name.into();
        let wanted = name.to_lowercase();
        let mut scored: Vec<(usize, &String)> = known
            .iter()
            .filter_map(|candidate| {
                let have = candidate.to_lowercase();
                let distance = distance(&wanted, &have);
                let contains = have.contains(&wanted) || wanted.contains(&have);
                let close = distance <= (wanted.chars().count() / 2).max(2);
                (contains || close).then_some((if contains { 0 } else { distance }, candidate))
            })
            .collect();
        scored.sort();
        scored.dedup();
        Missing {
            name,
            near: scored
                .into_iter()
                .take(NEAR_SHOWN)
                .map(|(_, candidate)| candidate.clone())
                .collect(),
            known: known.len(),
        }
    }
}

impl Display for Missing {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write!(f, "{:?}", self.name)?;
        if self.known == 0 {
            return write!(f, "; there are none on screen");
        }
        if self.near.is_empty() {
            return write!(f, "; none of the {} on screen is close", self.known);
        }
        let near: Vec<String> = self.near.iter().map(|near| format!("{near:?}")).collect();
        write!(f, "; closest of {}: {}", self.known, near.join(", "))
    }
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, from) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, to) in b.iter().enumerate() {
            let substituted = previous + usize::from(from != *to);
            previous = row[j + 1];
            row[j + 1] = substituted.min(previous + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[derive(Debug, Error)]
pub enum InspectError {
    #[error("no element at ({x}, {y})")]
    NoElement { x: f32, y: f32 },
    #[error("no element with test id {0}")]
    NoTestId(Missing),
    #[error("no text containing {0}")]
    NoText(Missing),
    #[error("no accessible {role:?} named {name}")]
    NoAccessNode { role: Role, name: Missing },
    #[error("{target:?} would not receive the pointer at ({x}, {y}); it would go to {by}")]
    Blocked {
        target: String,
        by: String,
        x: f32,
        y: f32,
    },
    #[error("{0:?} never scrolled into view")]
    NotScrolledIntoView(String),
    #[error("the ui was still busy after {frames} frames: {}", busy.join("; "))]
    NeverIdle { frames: usize, busy: Vec<String> },
    #[error("expected {0}")]
    Expected(String),
    #[error("the test window is closed")]
    Closed,
    #[error("{0}")]
    Unsupported(String),
    #[error(transparent)]
    Step(#[from] StepError),
    #[error(transparent)]
    Gpu(#[from] GpuError),
    #[error(transparent)]
    Io(#[from] IoError),
    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    Encode(#[from] EncodeError),
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum StepError {
    #[error("unknown step {0:?}; steps are: {STEPS}")]
    Unknown(String),
    #[error("`{step}` needs {needs}")]
    Incomplete { step: String, needs: &'static str },
    #[error("`{0}` is not a number")]
    Number(String),
    #[error("a quote is never closed in {0:?}")]
    Quote(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Id(String, usize),
    Within(String, usize, Point),
    Text(String),
    Point(Point),
}

impl Display for Target {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Target::Id(name, 0) => write!(f, "{name}"),
            Target::Id(name, index) => write!(f, "{name}#{index}"),
            Target::Within(name, index, at) => {
                write!(f, "{}@{},{}", Target::Id(name.clone(), *index), at.x, at.y)
            }
            Target::Text(text) => write!(f, "{text:?}"),
            Target::Point(point) => write!(f, "@{},{}", point.x, point.y),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutlineQuery {
    pub within: Option<String>,
    pub depth: Option<usize>,
    pub interactive: bool,
    pub visible: bool,
}

impl Display for OutlineQuery {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        if let Some(within) = &self.within {
            write!(f, " {within}")?;
        }
        if let Some(depth) = self.depth {
            write!(f, " --depth {depth}")?;
        }
        let flags = [
            (self.interactive, " --interactive"),
            (self.visible, " --visible"),
        ];
        let mut set = flags.into_iter().filter(|(set, _)| *set);
        set.try_for_each(|(_, flag)| f.write_str(flag))
    }
}

impl OutlineQuery {
    pub fn apply(&self, outline: &Outline) -> Outline {
        let mut outline = match &self.within {
            Some(id) => outline.within(id),
            None => outline.clone(),
        };
        if self.visible {
            outline = outline.visible();
        }
        if let Some(depth) = self.depth {
            outline = outline.depth(depth);
        }
        if self.interactive {
            outline = outline.interactive();
        }
        outline
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expectation {
    Text { id: String, text: String },
    Exists(String),
    Missing(String),
    Fit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Click,
    DoubleClick,
    RightClick,
    Hover,
    Tap,
}

const GESTURES: [(&str, Gesture); 5] = [
    ("click", Gesture::Click),
    ("double-click", Gesture::DoubleClick),
    ("right-click", Gesture::RightClick),
    ("hover", Gesture::Hover),
    ("tap", Gesture::Tap),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Pointer(Gesture, Target),
    Type(String),
    Press(String),
    Scroll {
        target: Target,
        delta: Point,
    },
    Drag {
        target: Target,
        to: Point,
    },
    Size(Size),
    Input(InputKind),
    SafeArea(Edges),
    Keyboard(f32),
    Back,
    Advance(f64),
    Run(f64),
    Idle,
    Outline(OutlineQuery),
    Diff,
    Text(String),
    Rect(String),
    Inspect(Target),
    Work,
    Shot {
        name: String,
        of: Option<String>,
    },
    Film {
        name: String,
        frames: usize,
        seconds: f64,
        of: Option<String>,
    },
    Expect(Expectation),
    Explain(Box<Step>),
}

impl Step {
    pub fn is_stable(&self) -> bool {
        !matches!(
            self,
            Step::Work | Step::Shot { .. } | Step::Film { .. } | Step::Explain(_)
        )
    }
}

impl Display for Step {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let of = |of: &Option<String>| of.as_ref().map_or_default(|of| format!(" {of}"));
        match self {
            Step::Pointer(gesture, target) => {
                let verb = GESTURES.iter().find(|(_, known)| known == gesture);
                write!(f, "{} {target}", verb.map_or("", |(verb, _)| verb))
            }
            Step::Type(text) => write!(f, "type {text:?}"),
            Step::Press(chords) => write!(f, "press {chords}"),
            Step::Scroll { target, delta } => write!(f, "scroll {target} {} {}", delta.x, delta.y),
            Step::Drag { target, to } => write!(f, "drag {target} {} {}", to.x, to.y),
            Step::Size(size) => write!(f, "size {} {}", size.width, size.height),
            Step::Input(InputKind::Touch) => write!(f, "input touch"),
            Step::Input(InputKind::Pointer) => write!(f, "input pointer"),
            Step::SafeArea(insets) => write!(
                f,
                "safe-area {} {} {} {}",
                insets.top, insets.right, insets.bottom, insets.left
            ),
            Step::Keyboard(inset) => write!(f, "keyboard {inset}"),
            Step::Back => write!(f, "back"),
            Step::Advance(seconds) => write!(f, "advance {seconds}"),
            Step::Run(seconds) => write!(f, "run {seconds}"),
            Step::Idle => write!(f, "idle"),
            Step::Outline(query) => write!(f, "outline{query}"),
            Step::Diff => write!(f, "diff"),
            Step::Text(id) => write!(f, "text {id}"),
            Step::Rect(id) => write!(f, "rect {id}"),
            Step::Inspect(target) => write!(f, "inspect {target}"),
            Step::Work => write!(f, "work"),
            Step::Shot { name, of: area } => write!(f, "shot {name}{}", of(area)),
            Step::Film {
                name,
                frames,
                seconds,
                of: area,
            } => write!(f, "film {name} {frames} {seconds}{}", of(area)),
            Step::Expect(Expectation::Text { id, text }) => {
                write!(f, "expect text {id} {text:?}")
            }
            Step::Expect(Expectation::Exists(id)) => write!(f, "expect exists {id}"),
            Step::Expect(Expectation::Missing(id)) => write!(f, "expect missing {id}"),
            Step::Expect(Expectation::Fit) => write!(f, "expect fit"),
            Step::Explain(step) => write!(f, "explain {step}"),
        }
    }
}

struct Line<'a> {
    step: &'a str,
    words: IntoIter<(String, bool)>,
}

impl Line<'_> {
    fn incomplete(&self, needs: &'static str) -> StepError {
        StepError::Incomplete {
            step: self.step.to_owned(),
            needs,
        }
    }

    fn word(&mut self, needs: &'static str) -> Result<(String, bool), StepError> {
        self.words.next().ok_or_else(|| self.incomplete(needs))
    }

    fn name(&mut self, needs: &'static str) -> Result<String, StepError> {
        Ok(self.word(needs)?.0)
    }

    fn optional(&mut self) -> Option<String> {
        self.words.next().map(|(word, _)| word)
    }

    fn number<T: FromStr>(&mut self, needs: &'static str) -> Result<T, StepError> {
        number(&self.name(needs)?)
    }

    fn point(&mut self, needs: &'static str) -> Result<Point, StepError> {
        Ok(Point::new(self.number(needs)?, self.number(needs)?))
    }

    fn target(&mut self) -> Result<Target, StepError> {
        let needs = "a test id, a quoted text or @x,y";
        let (word, quoted) = self.word(needs)?;
        if quoted {
            return Ok(Target::Text(word));
        }
        let (word, at) = match word.rsplit_once('@') {
            Some((name, at)) => (name.to_owned(), Some(at)),
            None => (word.clone(), None),
        };
        let at = at
            .map(|at| {
                let (x, y) = at.split_once(',').ok_or_else(|| self.incomplete(needs))?;
                Ok(Point::new(number(x)?, number(y)?))
            })
            .transpose()?;
        let nth = word.rsplit_once('#').filter(|(name, _)| !name.is_empty());
        let nth = nth.and_then(|(name, index)| Some((name.to_owned(), index.parse().ok()?)));
        let (name, index) = nth.unwrap_or((word, 0));
        Ok(match at {
            Some(at) if name.is_empty() => Target::Point(at),
            Some(at) => Target::Within(name, index, at),
            None => Target::Id(name, index),
        })
    }
}

fn number<T: FromStr>(word: &str) -> Result<T, StepError> {
    word.parse().map_err(|_| StepError::Number(word.to_owned()))
}

fn words(line: &str) -> Result<Vec<(String, bool)>, StepError> {
    let mut words = Vec::new();
    let mut characters = line.chars().peekable();
    let open = || StepError::Quote(line.to_owned());
    while let Some(first) = characters.next() {
        if first.is_whitespace() {
            continue;
        }
        let mut word = String::new();
        if first == '"' {
            loop {
                match characters.next().ok_or_else(open)? {
                    '"' => break,
                    '\\' => match characters.next().ok_or_else(open)? {
                        'n' => word.push('\n'),
                        escaped => word.push(escaped),
                    },
                    character => word.push(character),
                }
            }
        } else {
            word.push(first);
            word.extend(from_fn(|| characters.next_if(|next| !next.is_whitespace())));
        }
        words.push((word, first == '"'));
    }
    Ok(words)
}

impl FromStr for Step {
    type Err = StepError;

    fn from_str(line: &str) -> Result<Step, StepError> {
        parse(&mut Line {
            step: line.trim(),
            words: words(line)?.into_iter(),
        })
    }
}

fn parse(words: &mut Line<'_>) -> Result<Step, StepError> {
    let verb = words.name("a step")?;
    if let Some((_, gesture)) = GESTURES.iter().find(|(name, _)| *name == verb) {
        return Ok(Step::Pointer(*gesture, words.target()?));
    }
    Ok(match verb.as_str() {
        "type" => Step::Type(words.name("the text to type")?),
        "press" => {
            let chords: Vec<String> = from_fn(|| words.optional()).collect();
            if chords.is_empty() {
                return Err(words.incomplete("one or more chords such as Enter or Cmd+A"));
            }
            Step::Press(chords.join(" "))
        }
        "scroll" => Step::Scroll {
            target: words.target()?,
            delta: words.point("a horizontal and a vertical distance")?,
        },
        "drag" => Step::Drag {
            target: words.target()?,
            to: words.point("the x and y to drag to")?,
        },
        "size" => {
            let size = words.point("a width and a height")?;
            Step::Size(Size::new(size.x, size.y))
        }
        "input" => {
            let needs = "touch or pointer";
            Step::Input(match words.name(needs)?.as_str() {
                "touch" => InputKind::Touch,
                "pointer" => InputKind::Pointer,
                _ => return Err(words.incomplete(needs)),
            })
        }
        "safe-area" => {
            let needs = "the top, right, bottom and left insets";
            let (start, end) = (words.point(needs)?, words.point(needs)?);
            Step::SafeArea(Edges {
                top: start.x,
                right: start.y,
                bottom: end.x,
                left: end.y,
            })
        }
        "keyboard" => Step::Keyboard(words.number("the height of the keyboard")?),
        "back" => Step::Back,
        "advance" => Step::Advance(words.number("a number of seconds")?),
        "run" => Step::Run(words.number("a number of seconds")?),
        "idle" => Step::Idle,
        "outline" => {
            let mut query = OutlineQuery::default();
            while let Some(word) = words.optional() {
                match word.as_str() {
                    "--interactive" => query.interactive = true,
                    "--visible" => query.visible = true,
                    "--depth" => query.depth = Some(words.number("a depth after --depth")?),
                    _ => query.within = Some(word),
                }
            }
            Step::Outline(query)
        }
        "diff" => Step::Diff,
        "text" => Step::Text(words.name("a test id")?),
        "rect" => Step::Rect(words.name("a test id")?),
        "inspect" => Step::Inspect(words.target()?),
        "work" => Step::Work,
        "shot" => Step::Shot {
            name: words.name("a name for the image")?,
            of: words.optional(),
        },
        "film" => Step::Film {
            name: words.name("a name for the image")?,
            frames: words.number("a number of frames")?,
            seconds: words.number("a number of seconds")?,
            of: words.optional(),
        },
        "expect" => {
            let needs = "text <id> \"…\", exists <id>, missing <id> or fit";
            let kind = words.name(needs)?;
            if kind == "fit" {
                return Ok(Step::Expect(Expectation::Fit));
            }
            let id = words.name(needs)?;
            Step::Expect(match kind.as_str() {
                "text" => Expectation::Text {
                    id,
                    text: words.name(needs)?,
                },
                "exists" => Expectation::Exists(id),
                "missing" => Expectation::Missing(id),
                _ => return Err(words.incomplete(needs)),
            })
        }
        "explain" => Step::Explain(Box::new(parse(words)?)),
        _ => return Err(StepError::Unknown(verb)),
    })
}

#[derive(Default)]
pub(crate) struct Session {
    outline: Option<Outline>,
    work: Option<FrameStats>,
}

pub trait Stage {
    fn ui(&mut self) -> impl DerefMut<Target = Ui>;

    fn advance(&mut self, seconds: f64) -> impl Future<Output = ()>;

    fn rest(&mut self) -> impl Future<Output = ()>;

    fn run(&mut self, seconds: f64) -> impl Future<Output = ()>;

    fn idle(&mut self, strict: bool) -> impl Future<Output = Result<(), InspectError>>;

    fn resize(&mut self, size: Size) -> impl Future<Output = Result<(), InspectError>>;

    fn image(
        &mut self,
        name: &str,
        area: Option<Rect>,
        film: Option<(usize, f64)>,
    ) -> impl Future<Output = Result<String, InspectError>>;
}

pub fn immediate<T>(step: impl Future<Output = T>) -> T {
    let mut context = Context::from_waker(Waker::noop());
    match pin!(step).poll(&mut context) {
        Poll::Ready(done) => done,
        Poll::Pending => unreachable!("a headless stage never waits"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    pub name: String,
    pub path: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub digest: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Shot {
    pub fn keep(dir: Option<&Path>, name: &str, image: &Image) -> Result<Shot, InspectError> {
        let path = dir.map(|dir| dir.join(format!("{name}.png")));
        if let (Some(dir), Some(path)) = (dir, &path) {
            create_dir_all(dir)?;
            write(path, image.to_png()?)?;
        }
        Ok(Shot {
            name: name.to_owned(),
            path,
            width: image.width,
            height: image.height,
            digest: image.digest(),
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Display for Shot {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let place = self
            .path
            .as_ref()
            .map_or_else(|| self.name.clone(), |path| path.display().to_string());
        write!(
            f,
            "{place} {}x{} {:016x}",
            self.width, self.height, self.digest
        )
    }
}

pub(crate) fn locate(ui: &Ui, name: &str, index: usize) -> Result<Rect, InspectError> {
    let found = ui.bounds_of_all(name).get(index).copied();
    found.ok_or_else(|| {
        let shown = Target::Id(name.to_owned(), index).to_string();
        InspectError::NoTestId(Missing::new(shown, &ui.tree.test_ids()))
    })
}

async fn point_of<T: Stage>(
    stage: &mut T,
    target: &Target,
    receives: bool,
) -> Result<Point, InspectError> {
    if let Target::Point(point) = target {
        return Ok(*point);
    }
    stage.idle(false).await?;
    stage.advance(0.0).await;
    let ui = stage.ui();
    let (name, index, point) = match target {
        Target::Id(name, index) => (name, *index, locate(&ui, name, *index)?.center()),
        Target::Within(name, index, at) => (name, *index, locate(&ui, name, *index)?.origin + *at),
        Target::Text(needle) => {
            let bounds = ui.text_bounds(needle);
            let missing = || InspectError::NoText(Missing::new(needle, &ui.texts()));
            return bounds.map(|bounds| bounds.center()).ok_or_else(missing);
        }
        Target::Point(point) => return Ok(*point),
    };
    match ui.tree.blocker(name, index, point).filter(|_| receives) {
        Some(by) => Err(InspectError::Blocked {
            target: target.to_string(),
            by,
            x: point.x,
            y: point.y,
        }),
        None => Ok(point),
    }
}

pub(crate) async fn settle_pointer<T: Stage>(stage: &mut T, point: Point) {
    for _ in 0..2 {
        stage.ui().pointer_moved(point);
        stage.advance(0.0).await;
    }
}

async fn press_pointer<T: Stage>(stage: &mut T, button: PointerButton) {
    stage.ui().pointer_down(button);
    stage.ui().pointer_up(button);
    stage.advance(0.0).await;
}

pub(crate) async fn drag_pointer<T: Stage>(stage: &mut T, from: Point, to: Point) {
    stage.ui().pointer_moved(from);
    stage.ui().pointer_down(PointerButton::Primary);
    for point in steps(from, to) {
        stage.ui().pointer_moved(point);
        stage.advance(0.0).await;
    }
    stage.ui().pointer_up(PointerButton::Primary);
    stage.advance(0.0).await;
}

pub(crate) fn steps(from: Point, to: Point) -> impl Iterator<Item = Point> {
    (1..=DRAG_STEPS).map(move |step| {
        let progress = f32::from(step) / f32::from(DRAG_STEPS);
        Point::new(
            from.x + (to.x - from.x) * progress,
            from.y + (to.y - from.y) * progress,
        )
    })
}

pub(crate) async fn press_chords<T: Stage>(stage: &mut T, chords: &str) -> bool {
    let mut handled = true;
    for chord in chords.split_whitespace() {
        handled &= stage.ui().press_chord(chord);
        stage.advance(0.0).await;
    }
    handled
}

pub async fn perform<T: Stage>(stage: &mut T, step: &Step) -> Result<String, InspectError> {
    match step {
        Step::Pointer(gesture, target) => {
            let point = point_of(stage, target, *gesture != Gesture::Hover).await?;
            if *gesture == Gesture::Tap {
                stage.ui().touch(TouchPhase::Start, point);
                stage.ui().touch(TouchPhase::End, point);
                stage.advance(0.0).await;
                return Ok(String::new());
            }
            if *gesture != Gesture::Hover {
                stage.rest().await;
            }
            settle_pointer(stage, point).await;
            match gesture {
                Gesture::Click => press_pointer(stage, PointerButton::Primary).await,
                Gesture::RightClick => press_pointer(stage, PointerButton::Secondary).await,
                Gesture::DoubleClick => {
                    press_pointer(stage, PointerButton::Primary).await;
                    press_pointer(stage, PointerButton::Primary).await;
                }
                Gesture::Hover | Gesture::Tap => {}
            }
        }
        Step::Type(text) => {
            for character in text.chars() {
                stage.ui().key_down(KeyEvent::typed(&character.to_string()));
            }
            stage.advance(0.0).await;
        }
        Step::Press(chords) => {
            if !press_chords(stage, chords).await {
                return Ok("unhandled: nothing was bound to it".to_owned());
            }
        }
        Step::Scroll { target, delta } => {
            let point = point_of(stage, target, false).await?;
            stage.ui().pointer_moved(point);
            stage.ui().scroll(*delta);
            stage.advance(0.0).await;
        }
        Step::Drag { target, to } => {
            let from = point_of(stage, target, false).await?;
            drag_pointer(stage, from, *to).await;
        }
        Step::Size(size) => stage.resize(*size).await?,
        Step::Input(input) => {
            stage.ui().set_input(*input);
            stage.advance(0.0).await;
        }
        Step::SafeArea(insets) => {
            stage.ui().set_safe_area(*insets);
            stage.advance(0.0).await;
        }
        Step::Keyboard(inset) => {
            stage.ui().set_keyboard_inset(*inset);
            stage.advance(0.0).await;
        }
        Step::Back => {
            let handled = stage.ui().go_back();
            stage.advance(0.0).await;
            if !handled {
                return Ok("unhandled: nothing to go back from".to_owned());
            }
        }
        Step::Advance(seconds) => stage.advance(*seconds).await,
        Step::Run(seconds) => stage.run(*seconds).await,
        Step::Idle => stage.idle(true).await?,
        step => return inspect(stage, step).await,
    }
    Ok(String::new())
}

async fn inspect<T: Stage>(stage: &mut T, step: &Step) -> Result<String, InspectError> {
    let area = |stage: &mut T, of: &Option<String>| {
        let id = of.as_ref();
        id.map(|id| locate(&stage.ui(), id, 0)).transpose()
    };
    let text = |ui: &Ui, id: &str| locate(ui, id, 0).map(|_| ui.text_of(id).unwrap_or_default());
    stage.advance(0.0).await;
    Ok(match step {
        Step::Outline(query) => {
            let outline = stage.ui().outline();
            let shown = query.apply(&outline).to_string();
            stage.ui().session.outline = Some(outline);
            shown
        }
        Step::Diff => {
            let outline = stage.ui().outline();
            let before = stage.ui().session.outline.replace(outline.clone());
            let shown = before.map(|before| before.diff(&outline).to_string());
            shown.unwrap_or_else(|| outline.to_string())
        }
        Step::Text(id) => text(&stage.ui(), id)?,
        Step::Rect(id) => locate(&stage.ui(), id, 0)?.to_string(),
        Step::Inspect(target) => {
            let point = point_of(stage, target, false).await?;
            let ui = stage.ui();
            let found = match target {
                Target::Id(name, index) => ui.tree.inspect_named(name, *index),
                Target::Within(..) | Target::Text(_) | Target::Point(_) => ui.inspect_at(point),
            };
            let (x, y) = (point.x, point.y);
            found.ok_or(InspectError::NoElement { x, y })?
        }
        Step::Work => {
            let now = stage.ui().stats();
            let before = stage.ui().session.work.replace(now).unwrap_or_default();
            (now - before).to_string()
        }
        Step::Shot { name, of } => {
            let area = area(stage, of)?;
            stage.image(name, area, None).await?
        }
        Step::Film {
            name,
            frames,
            seconds,
            of,
        } => {
            let area = area(stage, of)?;
            stage.image(name, area, Some((*frames, *seconds))).await?
        }
        Step::Expect(expectation) => {
            let ui = stage.ui();
            let failed = match expectation {
                Expectation::Text { id, text: wanted } => {
                    let actual = text(&ui, id)?;
                    let reads = || format!("{id} to read {wanted:?}, but it reads {actual:?}");
                    (actual != *wanted).then(reads)
                }
                Expectation::Exists(id) => locate(&ui, id, 0).map(|_| None)?,
                Expectation::Missing(id) => {
                    let found = ui.bounds_of(id);
                    found.map(|bounds| format!("no {id:?}, but it is at {bounds}"))
                }
                Expectation::Fit => {
                    let cut = ui.outline().cut_off();
                    let listed = || format!("everything to fit, but cut off: {}", cut.join("; "));
                    (!cut.is_empty()).then(listed)
                }
            };
            failed.map_or(Ok(String::new()), |failed| {
                Err(InspectError::Expected(failed))
            })?
        }
        Step::Explain(inner) => {
            stage.ui().start_explaining();
            let reply = Box::pin(perform(stage, inner)).await;
            stage.advance(0.0).await;
            let explanation = stage.ui().take_explanation();
            let reply = reply?;
            let lead = if reply.is_empty() { "" } else { "\n" };
            format!("{reply}{lead}{explanation}")
        }
        _ => String::new(),
    })
}
