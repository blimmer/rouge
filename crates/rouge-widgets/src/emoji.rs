use crate::components::{ControlSize, icon_button, muted_text};
use crate::icon::IconName;
use crate::picker::fuzzy_filter;
use crate::progress::separator;
use crate::search_field::search_field;
use crate::tokens::{CARD_WIDTH, GROUP_HEIGHT, ICON_SIZE_LARGE, Radius, Space, UNIT};
use crate::typography::UiStyles;
use crate::util::TestId;
use emojis::{Emoji, Group};
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    Apply, Color, Div, Fill, FocusPolicy, Key, KeyEvent, Point, Prop, Role, Styled, View,
    VirtualListHandle, VirtualSource, component, div, dynamic, px, show, text, view, virtual_list,
    virtual_list_handle,
};
use rouge_reactive::{
    Callback, Memo, ReadSignal, Selector, Signal, effect, memo, selector, signal, untrack,
};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

#[component]
pub fn emoji_picker(
    #[prop(into)] on_pick: Callback<(String,)>,
    #[prop(default)] frequent: Vec<&'static str>,
    #[prop(into)] test_id: Option<String>,
) -> Div {
    let id = test_id.map(Prop::Static);
    let frequent: Vec<_> = frequent
        .into_iter()
        .filter_map(emojis::get_by_shortcode)
        .collect();
    let sections: Rc<[_]> = (!frequent.is_empty())
        .then_some(("Frequently used", IconName::Timer, frequent))
        .into_iter()
        .chain(Group::iter().map(|group| {
            let (name, icon) = heading(group);
            (name, icon, group.emojis().collect())
        }))
        .collect();
    let everything: Rc<[_]> = emojis::iter()
        .map(|emoji| {
            let codes: Vec<_> = emoji.shortcodes().collect();
            (emoji, format!("{} {}", codes.join(" "), emoji.name()))
        })
        .collect();
    let (query, category, highlighted) = (signal(String::new()), signal(0usize), signal(0usize));
    let searching = move || !query.with(|query| query.trim().is_empty());
    let shown = {
        let sections = sections.clone();
        memo(move || {
            if !searching() {
                let (name, _, emoji) = &sections[category.get().min(sections.len() - 1)];
                return (*name, emoji.clone());
            }
            let mut matches = Vec::new();
            let keys = everything.iter().map(|(_, key)| key);
            query.with(|query| fuzzy_filter(query, keys, &mut matches));
            let found = matches.into_iter().take(MAX_RESULTS);
            ("Results", found.map(|index| everything[index].0).collect())
        })
    };
    effect(move || {
        query.with(|_| ());
        highlighted.set(0);
    });
    let current = memo(move || shown.with(|(_, emoji)| emoji.get(highlighted.get()).copied()));
    let grid = Grid {
        shown,
        highlighted,
        selected: selector(move || highlighted.get()),
        scroll: virtual_list_handle(),
        on_pick,
    };
    let keys = move |key: &Key| grid.step(key, searching());
    let active = selector(move || (!searching()).then(|| category.get()));
    let tabs = sections.iter().enumerate().map(|(index, (name, icon, _))| {
        icon_button(*icon, (*name).to_owned())
            .control_size(ControlSize::Small)
            .selected(active.is(Some(index)))
            .focus_policy(FocusPolicy::None)
            .on_click(move || {
                query.set(String::new());
                category.set(index);
                grid.reset();
            })
    });
    let preview = dynamic(move || {
        current.get().map(|emoji| {
            view! {
                <div flex items_center gap=Space::X2 h=GROUP_HEIGHT>
                    <text text_size=PREVIEW_EMOJI line_height=1.0 no_wrap>{emoji.as_str()}</text>
                    <text small secondary no_wrap>{format!(":{}:", code(emoji))}</text>
                </div>
            }
        })
    });
    view! {
        <div flex col gap=Space::X2 w=CARD_WIDTH p=Space::X3 test_id?=id.clone()
             on_key_down={move |event| {
                 if keys(&event.key) {
                     event.stop_propagation();
                 }
             }}>
            <search_field value=query placeholder="Search emoji" test_id?={id.part("search")}
                 on_key_down={move |event: &KeyEvent| {
                     if keys(&event.key) {
                         event.stop_propagation();
                     }
                 }}
                 on_submit={move |_: String| {
                     if let Some(emoji) = current.get_untracked() {
                         grid.pick(emoji);
                     }
                 }}/>
            <div flex justify_between w=GRID_WIDTH>{..tabs}</div>
            {emoji_grid(grid, id)}
            {separator().border_color(Role::BorderSubtle)}
            {preview}
        </div>
    }
}

#[derive(Clone, Copy)]
struct Grid {
    shown: Memo<(&'static str, Vec<&'static Emoji>)>,
    highlighted: Signal<usize>,
    selected: Selector<usize>,
    scroll: VirtualListHandle,
    on_pick: Callback<(String,)>,
}

impl Grid {
    fn rows(self) -> usize {
        self.shown.with(|(_, emoji)| emoji.len().div_ceil(COLUMNS))
    }

    fn row(self, row: usize) -> Vec<&'static Emoji> {
        self.shown.with(|(_, emoji)| row_of(emoji, row).to_vec())
    }

    fn row_revision(self, row: usize) -> u64 {
        let mut hasher = DefaultHasher::new();
        for emoji in self.row(row) {
            emoji.as_str().hash(&mut hasher);
        }
        hasher.finish()
    }

    fn step(self, key: &Key, searching: bool) -> bool {
        let Some(last) = self.shown.with(|(_, emoji)| emoji.len().checked_sub(1)) else {
            return false;
        };
        let at = self.highlighted.get_untracked().min(last);
        let Some(next) = next_highlight(key, at, last, searching) else {
            return false;
        };
        self.highlighted.set(next);
        self.scroll.reveal_row(next / COLUMNS, 0.0);
        true
    }

    fn reset(self) {
        self.highlighted.set(0);
        self.scroll.scroll_to(Point::ZERO);
    }

    fn pick(self, emoji: &Emoji) {
        self.on_pick.call(emoji.as_str().to_owned());
    }
}

fn next_highlight(key: &Key, at: usize, last: usize, searching: bool) -> Option<usize> {
    match key {
        Key::ArrowDown => Some((at + COLUMNS).min(last)),
        Key::ArrowUp => Some(at.saturating_sub(COLUMNS)),
        Key::ArrowRight if !searching => Some((at + 1).min(last)),
        Key::ArrowLeft if !searching => Some(at.saturating_sub(1)),
        _ => None,
    }
}

fn row_of<'a>(emoji: &'a [&'static Emoji], row: usize) -> &'a [&'static Emoji] {
    let start = (row * COLUMNS).min(emoji.len());
    &emoji[start..(start + COLUMNS).min(emoji.len())]
}

fn emoji_grid(grid: Grid, test_id: Option<Prop<String>>) -> impl View {
    let name = move || grid.shown.with(|(name, _)| *name);
    view! {
        <div flex col gap=Space::X1>
            <show when={move || grid.rows() > 0} otherwise=no_results>
                <text caption muted>{name}</text>
            </show>
            <virtual_list rows={(move || grid.rows()).revised(move |row| grid.row_revision(row))}
                 row_height=CELL let:row handle=grid.scroll overscan=OVERSCAN
                 w=GRID_WIDTH max_h=px(GRID_HEIGHT)>
                {grid_row(grid, row, test_id.clone())}
            </virtual_list>
        </div>
    }
}

fn no_results() -> Div {
    view! { <div p=Space::X2><muted_text>"No emoji found"</muted_text></div> }
}

fn grid_row(grid: Grid, row: usize, test_id: Option<Prop<String>>) -> Div {
    let cells = untrack(|| grid.row(row))
        .into_iter()
        .enumerate()
        .map(|(column, emoji)| {
            grid_cell(grid, row * COLUMNS + column, emoji)
                .when_some(test_id.part(code(emoji)), Div::test_id)
        });
    view! { <div flex w=GRID_WIDTH h=CELL>{..cells}</div> }
}

fn grid_cell(grid: Grid, position: usize, emoji: &'static Emoji) -> Div {
    cell(emoji, grid.selected.is(position))
        .on_hover(move |inside| {
            if inside {
                grid.highlighted.set(position);
            }
        })
        .on_activate(move || grid.pick(emoji))
}

pub(crate) fn code(emoji: &Emoji) -> &str {
    emoji.shortcode().unwrap_or(emoji.name())
}

fn cell(emoji: &'static Emoji, highlighted: ReadSignal<bool>) -> Div {
    view! {
        <div flex flex_none items_center justify_center size=CELL rounded=Radius::Inner
             border=1.0 border_color=Color::TRANSPARENT role=AccessRole::Button
             access_label={format!(":{}:", code(emoji))}
             bg={move || if highlighted.get() { Fill::Role(Role::SurfaceSelected) } else { Fill::Color(Color::TRANSPARENT) }}>
            <text text_size=EMOJI_SIZE no_wrap>{emoji.as_str()}</text>
        </div>
    }
}

const fn heading(group: Group) -> (&'static str, IconName) {
    match group {
        Group::SmileysAndEmotion => ("Smileys & emotion", IconName::Smile),
        Group::PeopleAndBody => ("People & body", IconName::Users),
        Group::AnimalsAndNature => ("Animals & nature", IconName::Leaf),
        Group::FoodAndDrink => ("Food & drink", IconName::Coffee),
        Group::TravelAndPlaces => ("Travel & places", IconName::Plane),
        Group::Activities => ("Activities", IconName::Trophy),
        Group::Objects => ("Objects", IconName::Lightbulb),
        Group::Symbols => ("Symbols", IconName::Heart),
        Group::Flags => ("Flags", IconName::Flag),
    }
}

const COLUMNS: usize = 8;
const CELL: f32 = GROUP_HEIGHT;
const GRID_WIDTH: f32 = CELL * COLUMNS as f32;
const EMOJI_SIZE: f32 = ICON_SIZE_LARGE;
const PREVIEW_EMOJI: f32 = Space::X6.px();
const GRID_HEIGHT: f32 = 60.0 * UNIT;
const MAX_RESULTS: usize = COLUMNS * 12;
const OVERSCAN: usize = 2;
