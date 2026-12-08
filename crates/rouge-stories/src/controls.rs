use crate::stories::slug;
use rouge::core::{AnyView, Styled, View, div, text, view};
use rouge::persist::{Persist, persisted};
use rouge::reactive::{Callback, Memo, Scope, Signal, Stored, memo, signal, stored};
use rouge::widgets::tokens::Space;
use rouge::widgets::{
    SegmentedControl, Slotted, UiStyles, segment, segmented_control, select, slider, text_input,
    toggle,
};
use std::any::Any;
use std::collections::HashMap;
use std::fmt::Debug;
use std::ops::RangeInclusive;
use std::rc::Rc;

const SEGMENTS: usize = 4;
const EDITOR_WIDTH: f32 = 240.0;
const KEPT_EVENTS: usize = 200;

#[derive(Clone)]
pub(crate) struct Control {
    pub(crate) name: String,
    pub(crate) editor: Rc<dyn Fn() -> AnyView>,
}

#[derive(Clone, Copy)]
pub(crate) struct Store {
    scope: Scope,
    values: Stored<HashMap<String, Box<dyn Any>>>,
    pub(crate) shown: Signal<Vec<Control>>,
    pub(crate) events: Signal<Vec<String>>,
}

impl Store {
    pub(crate) fn new() -> Store {
        Store {
            scope: Scope::current().unwrap_or_else(Scope::root),
            values: stored(HashMap::new()),
            shown: signal(Vec::new()),
            events: signal(Vec::new()),
        }
    }

    pub(crate) fn controls(self, story: &str) -> Controls {
        self.shown.set(Vec::new());
        Controls {
            story: stored(story.to_owned()),
            store: self,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Controls {
    story: Stored<String>,
    store: Store,
}

impl Controls {
    pub fn bool(self, name: &str, default: bool) -> Signal<bool> {
        self.control(name, default, |value, id, label| {
            view! { <toggle checked=value access_label=label test_id=id/> }
        })
    }

    pub fn text(self, name: &str, default: impl Into<String>) -> Signal<String> {
        self.control(name, default.into(), |value, id, label| {
            view! { <text_input value=value access_label=label test_id=id w=EDITOR_WIDTH/> }
        })
    }

    pub fn number(self, name: &str, default: f32, range: RangeInclusive<f32>) -> Signal<f32> {
        let range = (*range.start(), *range.end());
        self.control(name, default, move |value, id, label| {
            view! {
                <div flex items_center gap=Space::X3>
                    <slider value=value range=range access_label=label test_id=id w=EDITOR_WIDTH/>
                    <text small secondary>{move || format!("{:.2}", value.get())}</text>
                </div>
            }
        })
    }

    pub fn choice<T: Clone + PartialEq + Debug + 'static>(
        self,
        name: &str,
        options: impl IntoIterator<Item = T>,
        default: T,
    ) -> Memo<T> {
        let options: Vec<(String, T)> = options
            .into_iter()
            .map(|option| (format!("{option:?}"), option))
            .collect();
        let labels: Vec<(String, String)> = options
            .iter()
            .map(|(label, _)| (label.clone(), label.clone()))
            .collect();
        let chosen = self.control(name, format!("{default:?}"), move |value, id, label| {
            if labels.len() <= SEGMENTS {
                return segments(&id, value, labels.clone()).into_any();
            }
            let menu = select(value, labels.clone()).access_label(label);
            div().w(EDITOR_WIDTH).test_id(id).child(menu).into_any()
        });
        memo(move || {
            let found = chosen.with(|label| options.iter().find(|(name, _)| name == label));
            found.map_or_else(|| default.clone(), |(_, option)| option.clone())
        })
    }

    pub fn action(self, name: &str) -> Callback {
        let (events, name) = (self.store.events, name.to_owned());
        Callback::from(move || {
            events.update(|events| {
                events.push(name.clone());
                let extra = events.len().saturating_sub(KEPT_EVENTS);
                events.drain(..extra);
            });
        })
    }

    fn control<T: 'static, U: View>(
        self,
        name: &str,
        default: T,
        editor: impl Fn(Signal<T>, String, String) -> U + 'static,
    ) -> Signal<T>
    where
        Signal<T>: Persist,
    {
        let (store, slug) = (self.store, slug(name));
        let key = self.story.with(|story| format!("control-{story}-{slug}"));
        let known = store.values.with(|values| {
            let value = values.get(&key)?;
            value.downcast_ref::<Signal<T>>().copied()
        });
        let value = known.unwrap_or_else(|| {
            let value = store.scope.run(|| persisted(key.clone(), signal(default)));
            store.values.update(|values| {
                values.insert(key, Box::new(value));
            });
            value
        });
        let (id, name) = (format!("control-{slug}"), name.to_owned());
        store.shown.update(|shown| {
            if shown.iter().all(|control| control.name != name) {
                let label = name.clone();
                let editor = move || editor(value, id.clone(), label.clone()).into_any();
                shown.push(Control {
                    name,
                    editor: Rc::new(editor),
                });
            }
        });
        value
    }
}

pub(crate) fn segments<T: Clone + PartialEq + 'static>(
    id: &str,
    value: Signal<T>,
    options: impl IntoIterator<Item = (T, String)>,
) -> SegmentedControl {
    let segments = options.into_iter().map(|(option, label)| {
        let (picked, part) = (option.clone(), format!("{id}-{}", label.to_lowercase()));
        view! {
            <segment label=label test_id=part selected={move || value.with(|now| *now == option)}
                     on_click={move || value.set(picked.clone())}/>
        }
    });
    view! { <segmented_control test_id=id>{..segments}</segmented_control> }
}
