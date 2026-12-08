use crate::tokens::{Radius, TINT_ALPHA};
use crate::typography::UiStyles;
use crate::util::TestId;
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    BuildCx, Color, DelegateStyle, Div, Fill, Fit, ImageSource, IntoProp, Mask, Point, Prop, Role,
    StyleDelta, Styled, Text, Theme, View, component, div, image, text, view,
};
use rouge_reactive::{Memo, memo};
use rouge_theme::{Rgba, identity, identity_slot};
use std::f32::consts::FRAC_1_SQRT_2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Presence {
    #[default]
    Offline,
    Active,
    Away,
    DoNotDisturb,
}

impl Presence {
    pub const fn label(self) -> &'static str {
        match self {
            Presence::Offline => "Offline",
            Presence::Active => "Active",
            Presence::Away => "Away",
            Presence::DoNotDisturb => "Do not disturb",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AvatarSize {
    XSmall,
    Small,
    #[default]
    Medium,
    Large,
    XLarge,
}

impl AvatarSize {
    pub const fn px(self) -> f32 {
        match self {
            AvatarSize::XSmall => 20.0,
            AvatarSize::Small => 24.0,
            AvatarSize::Medium => 28.0,
            AvatarSize::Large => 40.0,
            AvatarSize::XLarge => 56.0,
        }
    }

    const fn dot(self) -> f32 {
        match self {
            AvatarSize::XSmall => 6.0,
            AvatarSize::Small | AvatarSize::Medium => 8.0,
            AvatarSize::Large => 10.0,
            AvatarSize::XLarge => 14.0,
        }
    }

    const fn gap(self) -> f32 {
        match self {
            AvatarSize::XLarge => 3.0,
            _ => 2.0,
        }
    }

    const fn overlap(self) -> f32 {
        match self {
            AvatarSize::XSmall | AvatarSize::Small => 6.0,
            AvatarSize::Medium => 8.0,
            AvatarSize::Large => 10.0,
            AvatarSize::XLarge => 14.0,
        }
    }

    fn initials(self, name: &str) -> Text {
        let letters = match self {
            AvatarSize::XSmall | AvatarSize::Small => 1,
            AvatarSize::Medium | AvatarSize::Large | AvatarSize::XLarge => 2,
        };
        let initials = text(initials(name, letters)).no_wrap().access_hidden(true);
        match self {
            AvatarSize::XSmall | AvatarSize::Small | AvatarSize::Medium => {
                initials.caption_strong()
            }
            AvatarSize::Large => initials.title(),
            AvatarSize::XLarge => initials.heading(),
        }
    }

    fn dot_center(self) -> f32 {
        self.px() / 2.0 * (1.0 + FRAC_1_SQRT_2)
    }
}

pub struct Avatar {
    name: String,
    image: Option<Prop<ImageSource>>,
    identity: Option<String>,
    presence: Option<Prop<Presence>>,
    size: AvatarSize,
    covered: bool,
    style: StyleDelta,
}

#[component]
pub fn avatar(#[prop(into)] name: String) -> Avatar {
    Avatar {
        name,
        image: None,
        identity: None,
        presence: None,
        size: AvatarSize::default(),
        covered: false,
        style: StyleDelta::default(),
    }
}

impl Avatar {
    pub fn image<T>(mut self, source: impl IntoProp<ImageSource, T>) -> Self {
        self.image = Some(source.into_prop());
        self
    }

    pub fn avatar_size(mut self, size: AvatarSize) -> Self {
        self.size = size;
        self
    }

    pub fn identity(mut self, id: impl Into<String>) -> Self {
        self.identity = Some(id.into());
        self
    }

    pub fn presence<T>(mut self, presence: impl IntoProp<Presence, T>) -> Self {
        self.presence = Some(presence.into_prop());
        self
    }
}

impl DelegateStyle for Avatar {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl View for Avatar {
    fn build(self, cx: &mut BuildCx<'_>) {
        let theme = Theme::current();
        let ink = match self.identity {
            Some(id) => identity_color(id),
            None => theme.color(Role::Accent),
        };
        let size = self.size;
        let face = match self.image {
            Some(source) => view! {
                <image source=source fit=Fit::Cover size_full rounded=Radius::Full/>
            }
            .into_any(),
            None => size.initials(&self.name).into_any(),
        };
        let presence = self.presence.map(|presence| memo(move || presence.get()));
        let name = self.name.clone();
        let label = move || match presence {
            Some(presence) if presence.get() != Presence::Offline => {
                format!("{name}, {}", presence.get().label())
            }
            _ => name.clone(),
        };
        let shown = move || presence.is_some_and(|presence| presence.get() != Presence::Offline);
        let dot = presence
            .map(|presence| presence_dot(presence, size, self.style.test_id.part("presence")));
        let disc = view! {
            <disc size=size text_color={move || ink.get()}
                 bg={move || ink.get().with_alpha(TINT_ALPHA).over(theme.get().canvas)}>
                {face}
            </disc>
        }
        .mask(move || {
            let center = size.dot_center() / size.px();
            let reach = if shown() {
                size.dot() / 2.0 + size.gap()
            } else {
                0.0
            };
            knockout(size, Point::new(center, center), reach)
        });
        let root = view! {
            <div relative flex_none size={size.px()} role=AccessRole::Image access_label=label>
                {disc}
                {dot}
            </div>
        };
        let root = if self.covered {
            let next = (1.5 * size.px() - size.overlap()) / size.px();
            root.mask(knockout(
                size,
                Point::new(next, 0.5),
                size.px() / 2.0 + size.gap(),
            ))
        } else {
            root
        };
        self.style.apply(root).build(cx);
    }
}

fn knockout(size: AvatarSize, center: Point, reach: f32) -> Mask {
    let edge = EDGE_SOFTNESS / reach.max(EDGE_SOFTNESS);
    Mask::radial_gradient(center, reach / size.px())
        .stops(1.0 - edge, 1.0 + edge)
        .invert()
}

pub fn identity_color(id: impl AsRef<str>) -> Memo<Color> {
    let theme = Theme::current();
    let slot = identity_slot(id.as_ref());
    memo(move || {
        let [r, g, b, a] = theme.get().canvas.to_rgba8();
        Color::from(identity(slot, Rgba::new(r, g, b, a).is_dark()))
    })
}

fn presence_dot(presence: Memo<Presence>, size: AvatarSize, test_id: Option<Prop<String>>) -> Div {
    let fill = move || match presence.get() {
        Presence::Active => Fill::Role(Role::Positive),
        Presence::DoNotDisturb => Fill::Role(Role::Destructive),
        Presence::Away | Presence::Offline => Fill::Color(Color::TRANSPARENT),
    };
    let corner = size.dot_center() - size.dot() / 2.0;
    view! {
        <div absolute left=corner top=corner size={size.dot()} rounded=Radius::Full bg=fill
             border={move || if presence.get() == Presence::Away { AWAY_EDGE } else { 0.0 }}
             border_color=Role::TextMuted pass_through test_id?=test_id
             opacity={move || if presence.get() == Presence::Offline { 0.0 } else { 1.0 }}/>
    }
}

#[component]
fn disc(size: AvatarSize) -> Div {
    view! {
        <div flex flex_none items_center justify_center size={size.px()} rounded=Radius::Full
             overflow_hidden/>
    }
}

fn initials(name: &str, letters: usize) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(letters)
        .flat_map(char::to_uppercase)
        .collect()
}

pub struct AvatarGroup {
    avatars: Vec<Avatar>,
    max: usize,
    size: Option<AvatarSize>,
    style: StyleDelta,
}

#[component]
pub fn avatar_group(avatars: impl IntoIterator<Item = Avatar>) -> AvatarGroup {
    AvatarGroup {
        avatars: avatars.into_iter().collect(),
        max: 4,
        size: None,
        style: StyleDelta::default(),
    }
}

impl AvatarGroup {
    pub fn max(mut self, max: usize) -> Self {
        self.max = max.max(1);
        self
    }

    pub fn avatar_size(mut self, size: AvatarSize) -> Self {
        self.size = Some(size);
        self
    }
}

impl DelegateStyle for AvatarGroup {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl View for AvatarGroup {
    fn build(self, cx: &mut BuildCx<'_>) {
        let hidden = self.avatars.len().saturating_sub(self.max);
        let size = self
            .size
            .or_else(|| self.avatars.first().map(|first| first.size))
            .unwrap_or_default();
        let overflow_id = self.style.test_id.part("overflow");
        let overflow = (hidden > 0).then(|| {
            view! {
                <disc size=size ml=-size.overlap() bg=Role::SurfaceSelected text_color=Role::TextSecondary
                     test_id?=overflow_id>
                    <text caption_strong no_wrap>{format!("+{hidden}")}</text>
                </disc>
            }
        });
        let shown = self.avatars.len().min(self.max);
        let last = if hidden > 0 {
            shown
        } else {
            shown.saturating_sub(1)
        };
        let avatars =
            self.avatars
                .into_iter()
                .take(self.max)
                .enumerate()
                .map(move |(index, mut avatar)| {
                    avatar.size = size;
                    avatar.covered = index < last;
                    if index > 0 {
                        avatar.ml(-size.overlap())
                    } else {
                        avatar
                    }
                });
        let root = view! {
            <div flex flex_none items_center>
                {..avatars}
                {overflow}
            </div>
        };
        self.style.apply(root).build(cx);
    }
}

const AWAY_EDGE: f32 = 1.5;
const EDGE_SOFTNESS: f32 = 0.5;
