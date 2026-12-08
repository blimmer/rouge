use crate::tokens::ICON_SIZE;
use kurbo::{BezPath, Circle, Ellipse, Line, PathEl, Point, RoundedRect, Shape};
use lucide_static_svg::Icon as Lucide;
use rouge_core::{BuildCx, Fill, IntoProp, Path, Prop, Styled, View, div, icon, view};
use roxmltree::{Document, Node};
use std::cell::OnceCell;

macro_rules! icons {
    ($($name:ident => $lucide:ident,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum IconName {
            $($name,)*
        }

        impl IconName {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            fn svg(self) -> &'static str {
                match self {
                    $(Self::$name => const { Lucide::$lucide.svg_str() },)*
                }
            }
        }
    };
}

icons! {
    ALargeSmall => ALargeSmall,
    Archive => Archive,
    ArchiveRestore => ArchiveArrowUp,
    ArrowDown => ArrowDown,
    ArrowLeft => ArrowLeft,
    ArrowRight => ArrowRight,
    ArrowUp => ArrowUp,
    AtSign => AtSign,
    AudioLines => AudioLines,
    Bell => Bell,
    BellOff => BellOff,
    Bold => LetterB,
    Bookmark => Bookmark,
    Bot => Bot,
    Brain => Brain,
    Check => Check,
    ChevronDown => ChevronDown,
    ChevronLeft => ChevronLeft,
    ChevronRight => ChevronRight,
    ChevronUp => ChevronUp,
    ChevronsDownUp => ChevronsDownUp,
    ChevronsUpDown => ChevronsUpDown,
    Circle => Circle,
    CircleCheck => CircleCheck,
    CircleDot => CircleDot,
    CircleSlash => CircleSlash,
    CircleX => CircleX,
    Cloud => Cloud,
    Code => Code,
    Coffee => Coffee,
    Columns2 => Columns2,
    Copy => Copy,
    Cpu => Cpu,
    Download => Download,
    Ellipsis => Ellipsis,
    ExternalLink => ExternalLink,
    Eye => Eye,
    File => File,
    FileDiff => FileDiff,
    FileText => FileText,
    Flag => Flag,
    Folder => Folder,
    FolderOpen => FolderOpen,
    FolderPlus => FolderPlus,
    Forward => Forward,
    GitBranch => GitBranch,
    GitCommit => GitCommitHorizontal,
    GitCompare => GitCompare,
    GitPullRequest => GitPullRequest,
    Globe => Globe,
    Hash => Hash,
    Headphones => Headphones,
    Heart => Heart,
    Image => Image,
    Info => Info,
    Italic => Italic,
    Laptop => Laptop,
    Leaf => Leaf,
    Lightbulb => Lightbulb,
    Link => Link,
    List => List,
    LoaderCircle => LoaderCircle,
    Lock => Lock,
    Maximize => Maximize2,
    MessageCircle => MessageCircle,
    MessageSquareText => MessageSquareText,
    Minimize => Minimize2,
    Minus => Minus,
    Moon => Moon,
    MoveHorizontal => MoveHorizontal,
    Palette => Palette,
    PanelLeft => PanelLeft,
    PanelRight => PanelRight,
    Paperclip => Paperclip,
    Pause => Pause,
    Pencil => Pencil,
    Pin => Pin,
    PinOff => PinOff,
    Plane => Plane,
    Play => Play,
    Plus => Plus,
    Power => Power,
    Reply => Reply,
    RotateCw => RotateCw,
    Rows2 => Rows2,
    Search => Search,
    Settings => Settings,
    Smile => FaceSlightlySmiling,
    SmilePlus => FaceSlightlySmilingPlus,
    Square => Square,
    SquareStop => SquareStop,
    SquarePen => SquarePen,
    SquareTerminal => SquareTerminal,
    Strikethrough => Strikethrough,
    Sun => Sun,
    TextQuote => TextQuote,
    Timer => Timer,
    Trash => Trash,
    TriangleAlert => TriangleExclamationPoint,
    Trophy => Trophy,
    Unplug => Unplug,
    Users => Users,
    WrapText => TextWrap,
    X => X,
}

impl From<IconName> for Path {
    fn from(name: IconName) -> Self {
        thread_local! {
            static PATHS: [OnceCell<Path>; IconName::ALL.len()] =
                const { [const { OnceCell::new() }; IconName::ALL.len()] };
        }
        PATHS.with(|paths| {
            paths[name as usize]
                .get_or_init(|| outline(name.svg()))
                .clone()
        })
    }
}

pub struct Icon {
    path: Path,
    size: f32,
    color: Option<Prop<Fill>>,
}

impl Icon {
    pub fn new<T>(icon: impl Into<Path>, color: impl IntoProp<Fill, T>) -> Self {
        Self {
            path: icon.into(),
            size: ICON_SIZE,
            color: Some(color.into_prop()),
        }
    }

    pub fn inherit(icon: impl Into<Path>) -> Self {
        Self {
            path: icon.into(),
            size: ICON_SIZE,
            color: None,
        }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl View for Icon {
    fn build(self, cx: &mut BuildCx<'_>) {
        let icon = match self.color {
            Some(color) => icon(self.path).color(color),
            None => icon(self.path).inherit_color(),
        };
        view! {
            <div flex_none w=self.size h=self.size>
                {icon.stroke_round(2.0).size_full()}
            </div>
        }
        .build(cx);
    }
}

fn outline(svg: &str) -> Path {
    let Ok(document) = Document::parse(svg) else {
        return Path::builder().build();
    };
    let shapes = document.root_element().children().filter(Node::is_element);
    let at = |point: Point| (point.x as f32, point.y as f32);
    shapes
        .flat_map(shape)
        .fold(Path::builder(), |path, segment| match segment {
            PathEl::MoveTo(to) => path.move_to(at(to).0, at(to).1),
            PathEl::LineTo(to) => path.line_to(at(to).0, at(to).1),
            PathEl::QuadTo(by, to) => path.quad_to(at(by).0, at(by).1, at(to).0, at(to).1),
            PathEl::CurveTo(first, second, to) => {
                let (first, second, to) = (at(first), at(second), at(to));
                path.cubic_to(first.0, first.1, second.0, second.1, to.0, to.1)
            }
            PathEl::ClosePath => path.close(),
        })
        .build()
}

fn shape(node: Node<'_, '_>) -> BezPath {
    let text = |name| node.attribute(name).unwrap_or_default();
    let at = |name| text(name).parse::<f64>().unwrap_or_default();
    let traced = |data: String| BezPath::from_svg(&data).unwrap_or_default();
    match node.tag_name().name() {
        "path" => traced(text("d").to_owned()),
        "polyline" => traced(format!("M{}", text("points"))),
        "polygon" => traced(format!("M{}Z", text("points"))),
        "line" => Line::new((at("x1"), at("y1")), (at("x2"), at("y2"))).to_path(TOLERANCE),
        "circle" => Circle::new((at("cx"), at("cy")), at("r")).to_path(TOLERANCE),
        "ellipse" => {
            Ellipse::new((at("cx"), at("cy")), (at("rx"), at("ry")), 0.0).to_path(TOLERANCE)
        }
        "rect" => {
            let (x, y) = (at("x"), at("y"));
            RoundedRect::new(x, y, x + at("width"), y + at("height"), at("rx")).to_path(TOLERANCE)
        }
        _ => BezPath::new(),
    }
}

const TOLERANCE: f64 = 0.01;
