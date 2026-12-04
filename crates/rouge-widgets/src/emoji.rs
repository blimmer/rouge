use crate::components::{ControlSize, icon_button, muted_text};
use crate::icon::IconName;
use crate::picker::fuzzy::fuzzy_filter;
use crate::progress::separator;
use crate::search_field::search_field;
use crate::tokens::{CARD_WIDTH, GROUP_HEIGHT, ICON_SIZE_LARGE, Radius, Space, UNIT};
use crate::typography::UiStyles;
use crate::util::TestId;
use emojis::{Emoji, Group};
use rouge_core::access;
use rouge_core::{
    Apply, Color, Div, Fill, FocusPolicy, Key, KeyEvent, Role, Styled, component, div, dynamic, px,
    scroll, text, view,
};
use rouge_reactive::{Callback, effect, memo, signal};
use std::rc::Rc;

#[component]
pub fn emoji_picker(
    #[prop(into)] on_pick: Callback<(String,)>,
    #[prop(default)] frequent: Vec<&'static str>,
    #[prop(into)] test_id: Option<String>,
) -> Div {
    let id = test_id;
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
    let pick = move |emoji: &Emoji| on_pick.call(emoji.as_str().to_owned());
    let keys = move |key: &Key| {
        let Some(last) = shown.with(|(_, emoji)| emoji.len().checked_sub(1)) else {
            return false;
        };
        let at = highlighted.get_untracked().min(last);
        highlighted.set(match key {
            Key::ArrowDown => (at + COLUMNS).min(last),
            Key::ArrowUp => at.saturating_sub(COLUMNS),
            Key::ArrowRight if !searching() => (at + 1).min(last),
            Key::ArrowLeft if !searching() => at.saturating_sub(1),
            _ => return false,
        });
        true
    };
    let tabs = sections.iter().enumerate().map(|(index, (name, icon, _))| {
        icon_button(*icon, (*name).to_owned())
            .control_size(ControlSize::Small)
            .selected(move || !searching() && category.get() == index)
            .focus_policy(FocusPolicy::None)
            .on_click(move || {
                query.set(String::new());
                category.set(index);
                highlighted.set(0);
            })
    });
    let cell_id = id.clone();
    let grid = dynamic(move || {
        let (name, emoji) = shown.get();
        if emoji.is_empty() {
            return view! { <div p=Space::X2><muted_text>"No emoji found"</muted_text></div> };
        }
        let cells = emoji.into_iter().enumerate().map(|(position, emoji)| {
            cell(emoji, move || highlighted.get() == position)
                .when_some(cell_id.part(code(emoji)), Div::test_id)
                .on_hover(move |inside| {
                    if inside {
                        highlighted.set(position);
                    }
                })
                .on_activate(move || pick(emoji))
        });
        view! {
            <div flex col gap=Space::X1>
                <text caption muted>{name}</text>
                <div flex flex_wrap w=GRID_WIDTH>{..cells}</div>
            </div>
        }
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
                         pick(emoji);
                     }
                 }}/>
            <div flex justify_between w=GRID_WIDTH>{..tabs}</div>
            <scroll max_h=px(GRID_HEIGHT)>{grid}</scroll>
            {separator().border_color(Role::BorderSubtle)}
            {preview}
        </div>
    }
}

pub(crate) fn code(emoji: &Emoji) -> &str {
    emoji.shortcode().unwrap_or(emoji.name())
}

fn cell(emoji: &'static Emoji, highlighted: impl Fn() -> bool + 'static) -> Div {
    view! {
        <div flex flex_none items_center justify_center size=CELL rounded=Radius::Inner
             border=1.0 border_color=Color::TRANSPARENT role=access::Role::Button
             access_label={format!(":{}:", code(emoji))}
             bg={move || if highlighted() { Fill::Role(Role::SurfaceSelected) } else { Fill::Color(Color::TRANSPARENT) }}>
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
