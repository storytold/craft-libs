//! The Variants view: the target story repeated over one axis of the appearance, a card for each value, in place of the
//! front centre tab's content.

use super::card::Look;
use super::overview::{Centre, Spec, SpecStory, apply, grid, on_background};
use super::panels::{selected_of, target_story};
use crate::viewer::{DENSITIES, DIRECTIONS, MODES, SETS, VariantAxis, entry_of};
use craft_theme::variant::Tone;
use craft_theme::{Contrast, ControlSize, Mode, ModeChoice};
use craft_theme_editor::ThemeList;
use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, Show as _, ShowContainer as _, StoryLayout};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::notices::Notice;
use craft_ui::style::TypeRole;
use egui::Ui;

/// The Variants view open in a centre tab: its axis, and the window's look, which the card that shows it now notes.
#[derive(Clone, Debug, PartialEq, MemoProps)]
#[non_exhaustive]
pub struct VariantsIn {
    /// What the view repeats the story over.
    pub axis: VariantAxis,
    /// The window's mode, direction and component set.
    pub shown: Look,
}

impl VariantsIn {
    /// The view of `axis` under the window's `shown` look.
    pub fn new(axis: VariantAxis, shown: Look) -> Self {
        VariantsIn { axis, shown }
    }
}

/// What the Variants view asks of the viewer.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum VariantsEvent {
    /// Close the view.
    Close,
    /// Make a card's look the window's, and close the view.
    Use(Look),
}

/// One value of an axis: its name, the look a card shows it with, and what picking it sets.
struct Value {
    label: String,
    look: Look,
}

/// The words after "in every" in the view's heading.
fn noun(axis: VariantAxis) -> &'static str {
    match axis {
        VariantAxis::Theme => "theme",
        VariantAxis::Mode => "mode",
        VariantAxis::Contrast => "contrast",
        VariantAxis::Size => "size",
        VariantAxis::Set => "set",
        VariantAxis::Direction => "direction",
        VariantAxis::ControlSize => "control size",
        VariantAxis::DirectionAndControlSize => "direction and control size",
    }
}

/// The values of `axis`: a card for each, shown under that value.
fn values(axis: VariantAxis, themes: &ThemeList) -> Vec<Value> {
    let value = |label: &str, look: Look| Value { label: label.to_owned(), look };
    let sizes = [(ControlSize::Sm, "Sm"), (ControlSize::Md, "Md")];
    match axis {
        VariantAxis::Theme => themes.iter().map(|listed| value(&listed.name, Look { theme: Some(listed.id.clone()), ..Look::default() })).collect(),
        VariantAxis::Mode => {
            // The two modes a card can show; System is the window's own choice.
            let mode_of = |choice: ModeChoice| match choice {
                ModeChoice::Light => Some(Mode::Light),
                ModeChoice::Dark => Some(Mode::Dark),
                _ => None,
            };
            MODES
                .0
                .iter()
                .filter_map(|choice| mode_of(choice.value).map(|mode| value(choice.label, Look { mode: Some(mode), ..Look::default() })))
                .collect()
        }
        VariantAxis::Contrast => [(Contrast::Standard, "Standard"), (Contrast::High, "High")]
            .into_iter()
            .map(|(contrast, label)| value(label, Look { contrast: Some(contrast), ..Look::default() }))
            .collect(),
        VariantAxis::Size => DENSITIES.0.iter().map(|choice| value(choice.label, Look { density: Some(choice.value), ..Look::default() })).collect(),
        VariantAxis::Direction => {
            DIRECTIONS.0.iter().map(|choice| value(choice.label, Look { direction: Some(choice.value), ..Look::default() })).collect()
        }
        VariantAxis::Set => SETS.0.iter().map(|choice| value(choice.label, Look { set: Some(choice.value), ..Look::default() })).collect(),
        VariantAxis::ControlSize => sizes.iter().map(|(size, label)| value(label, Look { size: Some(*size), ..Look::default() })).collect(),
        VariantAxis::DirectionAndControlSize => DIRECTIONS
            .0
            .iter()
            .flat_map(|choice| {
                sizes.iter().map(move |(size, _)| Value {
                    label: if choice.value.is_rtl() {
                        if *size == ControlSize::Sm { "RTL, Sm" } else { "RTL, Md" }
                    } else if *size == ControlSize::Sm {
                        "LTR, Sm"
                    } else {
                        "LTR, Md"
                    }
                    .to_owned(),
                    look: Look { direction: Some(choice.value), size: Some(*size), ..Look::default() },
                })
            })
            .collect(),
    }
}

/// Shows the Variants view when one is open in the tab `c` shows. Returns whether it did. Close and Use leave through
/// `c.variants_out`.
pub(super) fn show(ui: &mut Ui, c: &mut Centre<'_>) -> bool {
    let Some(VariantsIn { axis, shown: window }) = c.variants.clone() else { return false };
    let themes = c.themes;
    let mut closed = false;
    let target = selected_of(c.selection).and_then(|type_name| target_story(c.catalog, c.story_of, type_name).map(|index| (type_name, index)));
    let cards: Vec<Spec> = match target {
        Some((type_name, index)) => {
            let values = values(axis, themes);
            let Some(entry) = entry_of(type_name) else { return false };
            let shown = |look: &Look| match axis {
                VariantAxis::Theme => look.theme == window.theme,
                VariantAxis::Contrast => look.contrast == window.contrast,
                VariantAxis::Size => look.density == window.density,
                VariantAxis::Mode => look.mode == window.mode,
                VariantAxis::Direction => look.direction == window.direction,
                VariantAxis::Set => look.set == window.set,
                _ => false,
            };
            values
                .iter()
                .map(|value| Spec {
                    key: format!("variant/{}/{}", noun(axis), value.look.theme.as_ref().map_or(value.label.as_str(), |id| id.as_str())),
                    type_name,
                    title: value.label.clone(),
                    note: shown(&value.look).then(|| "shown now".to_owned()),
                    stories: vec![SpecStory::of(c.catalog, index, &entry.name)],
                    layout: StoryLayout::Stacked,
                    surface: entry.surface,
                    open: false,
                    usable: true,
                    selected: false,
                    look: Look {
                        // The card of the theme the window shows inherits it, so it follows the draft.
                        theme: value.look.theme.clone().filter(|id| window.theme.as_ref() != Some(id)),
                        ..value.look.clone()
                    },
                    gated: false,
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let heading = target.and_then(|(type_name, index)| {
        let entry = entry_of(type_name)?;
        Some(format!("{} · {} in every {}", entry.name, c.catalog.entries[index].registration.story.caption(&entry.name), noun(axis)))
    });
    let mut reported = Vec::new();
    let generation = c.generation;
    on_background(ui, "variants", |ui, cx| {
        Row::new().show(ui, |ui, _| {
            Text::new(heading.clone().unwrap_or_else(|| "Variants".to_owned())).role(TypeRole::Heading).show(ui);
            Text::new("Use one to set it").shade(Shade::Muted).show(ui);
            closed |= Button::new("Close").show(ui).clicks > 0;
        });
        if cards.is_empty() {
            let _ = Notice::new(Tone::Info, "Select a component to see its variants.").show(ui);
        } else {
            reported = grid(ui, "variants", None, &cards, c.cells, generation, false, None, Some(themes));
        }
        closed |= cx.take_cancel();
    });
    let used = reported.iter().find(|reported| reported.events.used).map(|reported| reported.spec);
    apply(c, &cards, reported);
    if let Some(card) = used.and_then(|spec| values(axis, themes).into_iter().nth(spec)) {
        c.variants_out.send(VariantsEvent::Use(card.look));
    } else if closed {
        c.variants_out.send(VariantsEvent::Close);
    }
    true
}
