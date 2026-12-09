//! Stories of `PresetBrowser`.

use super::{PresetBrowser, PresetDrop, PresetReorder};
use crate::buttons::Button;
use crate::choice::SwatchFace;
use crate::contract::{Bind, DropAt, DropPlace, ListDrag, SelectMode, Show as _, ShowContainer as _};
use crate::layout_components::{Row, Stack};
use crate::list::ThumbAspect;
use crate::menu::MenuItem;
use crate::patterns::presets::{
    CellShape, GroupHeads, PresetEvent, PresetFns, PresetFooterOptions, PresetListStyle, PresetMark, PresetRow, PresetRowMenu, PresetSource,
    PresetState, PresetTiles, PresetView,
};
use crate::primitives::{FacePaint, IconSpec};
use crate::runtime::env::{Env, Label};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use crate::tile_grid::{BadgeKind, BadgeSlot, CaptionPlace, TileBadge};
use craft_behavior::{IconId, Selection, SelectionModel};
use craft_theme::Srgba;
use craft_theme::variant::Tone;
use egui::Ui;
use egui::ecolor::{Color32, Hsva};
use std::cell::RefCell;

/// The deepest level a group sits at: the Standard folders.
const NESTING: usize = 2;

/// The swatch colour of preset `n`: hues spread round the wheel, three saturations.
fn swatch(n: u32) -> Srgba {
    let saturation = 0.55 + 0.3 * ((n % 3) as f32 / 2.0);
    Srgba::from(Color32::from(Hsva::new((n as f32 * 0.137).fract(), saturation, 0.85, 1.0)))
}

/// A library of 28 swatches: two loose ones, then Warm and Cool, each with three swatches and the folders Pastel and
/// Deep, which hold three swatches and a Standard folder of two. Presets are keyed 1 to 28, groups from 100 on. No
/// preset has a caption, so the grid shows bare tiles.
fn library_rows(_: &(), _: &Env) -> Vec<PresetRow<u32>> {
    let mut rows = Vec::new();
    let mut n = 0;
    let mut group = 100;
    let mut fill = |rows: &mut Vec<PresetRow<u32>>, depth: usize, count: u32| {
        for _ in 0..count {
            n += 1;
            let color = swatch(n);
            rows.push(
                PresetRow::item(n, format!("Preset {n}"), depth)
                    .preview_face(ThumbAspect::SQUARE, FacePaint::new(n.into(), move |cx, rect| SwatchFace::new(color).paint(cx, rect))),
            );
        }
    };
    let mut open = |rows: &mut Vec<PresetRow<u32>>, name: &str, depth: usize, count: usize| {
        group += 1;
        rows.push(PresetRow::group(group, name, depth).count(count));
    };
    fill(&mut rows, 0, 2);
    for top in ["Warm", "Cool"] {
        open(&mut rows, top, 0, 13);
        fill(&mut rows, 1, 3);
        for inner in ["Pastel", "Deep"] {
            open(&mut rows, inner, 1, 5);
            fill(&mut rows, 2, 3);
            open(&mut rows, "Standard", 2, 2);
            fill(&mut rows, 3, 2);
        }
    }
    rows
}

#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    let slider = *data.value("slider", true);
    let new_group = *data.value("new_group", true);
    let selected = *data.value("selected", None::<u32>);
    let mut browser = PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows)
        .toolbar(true)
        .reorder(PresetReorder::items_and_groups().nest(NESTING))
        .footer(PresetFooterOptions::new().slider(slider).new_group(new_group).can_delete(selected.is_some()));
    if let Some(key) = selected {
        browser = browser.selection(Bind::given(Selection::single(key)));
    }
    let out = browser.show(ui);
    let selected = data.value("selected", None::<u32>);
    for event in &out.events {
        if let PresetEvent::Select { key, .. } | PresetEvent::Activate { key, .. } = event {
            *selected = Some(*key);
        }
    }
    let readout = match *selected {
        Some(n) => format!("Selected: Preset {n}"),
        None => String::from("Nothing selected."),
    };
    StoryOutput::from(out).readout(readout)
}

/// Three presets selected under `SelectMode::Multi`, in both views: Shift extends from the anchor, Cmd/Ctrl toggles.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_multi(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    let shown = data.value("selection", Selection::new(vec![1, 2, 3], Some(3), Some(1))).clone();
    let out = PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows)
        .toolbar(true)
        .select(SelectMode::Multi)
        .selection(Bind::given(shown))
        .show(ui);
    let held = data.value("selection", Selection::<u32>::default());
    for event in &out.events {
        if let PresetEvent::Selection(change) = event {
            held.apply(change.clone());
        }
    }
    let readout = format!("Selected: {} presets", held.items.len());
    StoryOutput::from(out).readout(readout)
}

/// Group heads as full-width rules between the groups, over wide chips, with no row menu.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_rule_groups(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    PresetBrowser::new("Gradients", data.bind("state", PresetState::<u32>::new()), &rows)
        .tiles(PresetTiles::Chips)
        .cell_shape(CellShape::ratio(64, 28))
        .group_heads(GroupHeads::Rule)
        .row_menu(PresetRowMenu::Off)
        .show(ui)
        .into()
}

<<<<<<< HEAD
/// A drop target on the presets (a preset dragged onto another), and a row menu of the host's own body: a checked
/// row and a disabled row with its reason.
=======
/// The list of names alone, each group always open under a muted caption title: an export preset menu.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_list_names(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    PresetBrowser::new("Export presets", data.bind("state", PresetState::<u32>::new()), &rows)
        .view_lock(PresetView::List)
        .list_style(PresetListStyle::Names)
        .show(ui)
        .into()
}

/// Framed cards at the card thumbnail, the name and caption under each picture: a library of templates.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_cards(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    PresetBrowser::new("Templates", data.bind("state", PresetState::<u32>::new()), &rows)
        .view_lock(PresetView::Grid)
        .tiles(PresetTiles::Cards)
        .cell_shape(CellShape::ratio(16, 9))
        .toolbar(true)
        .show(ui)
        .into()
}

/// Framed cards marked as a whole when chosen (`CardMark::Card`): the chosen card is outlined round its picture and
/// caption, with no ring round the picture, as a template library shows its choice.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never, title = "Cards marked whole")]
fn preset_browser_cards_marked_whole(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    PresetBrowser::new("Templates", data.bind("state", PresetState::<u32>::new()), &rows)
        .view_lock(PresetView::Grid)
        .tiles(PresetTiles::Cards)
        .card_mark(crate::tile_grid::CardMark::Card)
        .cell_shape(CellShape::ratio(16, 9))
        .selection(Bind::given(Selection::single(1)))
        .show(ui)
        .into()
}

/// A drop target on the presets (a preset dragged onto another), and a row menu of the host's own rows.
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
// PLAN: the sheet's `DropAction` around the browser and `FooterBar` in a `Panel` footer are not shown: their builders are not in this set's bundle.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_drops(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    let out = PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows)
        .view_lock(PresetView::List)
        .drags(true)
        .takes_drop(PresetDrop::new::<ListDrag<u32>>(DropPlace::Onto, |drag, at| matches!(at, DropAt::Onto(key) if *key != drag.grabbed)))
        .row_menu(PresetRowMenu::Host)
        .row_body(|ui: &mut Ui, key: &u32| {
            let _ = MenuItem::new(Label::from(format!("Use Preset {key}"))).entry_checked(*key == 1).show(ui);
            let _ = MenuItem::new(Label::from(String::from("Lock"))).disabled_reason(Label::from(String::from("Already locked"))).show(ui);
        })
        .show(ui);
    let dropped = data.value("dropped", String::new());
    for event in &out.events {
        if let PresetEvent::Dropped { at, .. } = event {
            *dropped = format!("Dropped {at:?}");
        }
    }
    let readout = if dropped.is_empty() { String::from("Nothing dropped.") } else { dropped.clone() };
    StoryOutput::from(out).readout(readout)
}

/// The library with a caption long enough to wrap under every preset.
fn captioned_rows(inputs: &(), env: &Env) -> Vec<PresetRow<u32>> {
    library_rows(inputs, env)
        .into_iter()
        .map(|row| if row.is_group() { row } else { row.caption(String::from("Soft round, pressure size")) })
        .collect()
}

/// The width of each browser of the captions story: too narrow for a caption on one line.
const NARROW: f32 = 170.0;
/// The height of each browser of the captions story.
const NARROW_HEIGHT: f32 = 260.0;

/// Both caption places in a narrow room: below each tile on one elided line, and below it wrapped.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_captions(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(captioned_rows));
    let mut output = StoryOutput::default();
    Row::new().show(ui, |ui, _| {
        for (key, label, place) in [("below", "Brushes", CaptionPlace::Below), ("wrapped", "Wrapped Brushes", CaptionPlace::BelowWrapped)] {
            Stack::new().show(ui, |ui, _| {
                ui.set_max_width(NARROW);
                let out = PresetBrowser::new(label, data.bind(key, PresetState::<u32>::new()), &rows)
                    .view_lock(PresetView::Grid)
                    .caption_place(place)
                    .room_height(NARROW_HEIGHT)
                    .show(ui);
                // A story reports one component: the first browser stands for both.
                if place == CaptionPlace::Below {
                    output = StoryOutput::from(out);
                }
            });
        }
    });
    output
}

/// A body after the last preset, which scrolls with the presets.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_after(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows)
        .toolbar(true)
        .after(|ui: &mut Ui| {
            Button::new("New Swatch Set").show(ui);
        })
        .show(ui)
        .into()
}

/// The library with a lock glyph badge on every fourth preset and a text badge on the next one, in the grid's
/// corners and as trailing marks in the list.
fn badged_rows(inputs: &(), env: &Env) -> Vec<PresetRow<u32>> {
    library_rows(inputs, env)
        .into_iter()
        .map(|row| match (row.is_group(), row.key % 4) {
            (false, 0) => row.badge(TileBadge::new(
                BadgeSlot::EndTop,
                BadgeKind::Glyph(IconId::new("lock")),
                Tone::Neutral,
                Some(Label::from(String::from("Locked"))),
            )),
            (false, 1) => row.badge(TileBadge::new(
                BadgeSlot::StartBottom,
                BadgeKind::Text(Label::from(String::from("New"))),
                Tone::Neutral,
                Some(Label::from(String::from("Added this week"))),
            )),
            _ => row,
        })
        .collect()
}

/// Corner badges on the presets; the toolbar's list view shows them after the label.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_badges(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(badged_rows));
    PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows).toolbar(true).show(ui).into()
}

/// Two presets in use at once, each with the current ring, beside a selection of its own.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_two_current(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows)
        .toolbar(true)
        .current(vec![3, 5])
        .selection(Bind::given(Selection::single(4)))
        .show(ui)
        .into()
}

/// A row menu that is the host's body alone: its own Rename, which starts the browser's rename, and a command of its
/// own, reported in the readout.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_host_menu_body(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    let ran = RefCell::new(None::<String>);
    let browser_id = ui.scope_id().with("host menu body");
    let out = PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows)
        .browser_id(browser_id)
        .view_lock(PresetView::List)
        .row_menu(PresetRowMenu::Host)
        .row_body(|ui: &mut Ui, key: &u32| {
            if MenuItem::new(Label::from(String::from("Rename…"))).show(ui).ran {
                PresetBrowser::request_rename(ui.ctx(), browser_id, key);
            }
            if MenuItem::new(Label::from(format!("Duplicate Preset {key}"))).show(ui).ran {
                *ran.borrow_mut() = Some(format!("Duplicate on Preset {key}"));
            }
        })
        .show(ui);
    let readout = data.value("ran", String::from("No command run."));
    if let Some(text) = ran.take() {
        *readout = text;
    }
    let readout = readout.clone();
    StoryOutput::from(out).readout(readout)
}

/// The library with a lock icon after every fifth preset's label.
fn locked_rows(inputs: &(), env: &Env) -> Vec<PresetRow<u32>> {
    let mut rows = library_rows(inputs, env);
    for row in rows.iter_mut().filter(|row| !row.is_group() && row.key % 5 == 0) {
        row.trailing.push((IconSpec::svg(IconId::new("lock")), String::from("Locked")));
    }
    rows
}

/// Trailing icons after a row's label in the list view, and a preset scrolled into view once.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_trailing_and_reveal(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(locked_rows));
    PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows)
        .view_lock(PresetView::List)
        .max_rows(8)
        .reveal(28)
        .show(ui)
        .into()
}

/// The chips variant: the same library as small bare chips under text-high group names, as a palette in a popover.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_chips(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new((), PresetFns::new(library_rows));
    let selected = *data.value("selected", None::<u32>);
    let mut browser = PresetBrowser::new("Swatches", data.bind("state", PresetState::<u32>::new()), &rows).tiles(PresetTiles::Chips);
    if let Some(key) = selected {
        browser = browser.selection(Bind::given(Selection::single(key)));
    }
    let out = browser.show(ui);
    let selected = data.value("selected", None::<u32>);
    for event in &out.events {
        if let PresetEvent::Select { key, .. } | PresetEvent::Activate { key, .. } = event {
            *selected = Some(*key);
        }
    }
    let readout = match *selected {
        Some(n) => format!("Selected: Preset {n}"),
        None => String::from("Nothing selected."),
    };
    StoryOutput::from(out).readout(readout)
}

/// A list of favourites and a user preset.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_list_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    marks_list(ui, data, craft_theme::variant::Tone::Neutral)
}

/// Favourites marked in the attention tone (`PresetMark::on_tone`): FilmCraft's Preset Manager stars.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never, title = "List marks in a tone")]
fn preset_browser_list_marks_toned(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    marks_list(ui, data, craft_theme::variant::Tone::Warn)
}

fn marks_list(ui: &mut Ui, data: &mut StoryData, tone: craft_theme::variant::Tone) -> StoryOutput {
    let marks = data.value("marks", vec![true, false, false]).clone();
    let rows = PresetSource::new(
        marks,
        PresetFns::new(|marks: &Vec<bool>, _| {
            vec![
                PresetRow::group(10, "Built in", 0),
                PresetRow::item(1, "Amber", 1).mark(marks[0]).automation_key("amber"),
                PresetRow::item(2, "Coral", 1).mark(marks[1]).automation_key("coral"),
                PresetRow::group(20, "Custom", 0),
                PresetRow::item(3, "Teal", 1).mark(marks[2]).tag("User").automation_key("teal"),
            ]
        }),
    );
    let out = PresetBrowser::new("Presets", data.bind("marks_state", PresetState::<u32>::new()), &rows)
        .view_lock(PresetView::List)
        .toolbar(true)
        .mark(PresetMark::new(IconId::new("star_filled"), IconId::new("star"), "Favourite {row}").on_tone(tone))
        .show(ui);
    let marks = data.value("marks", vec![true, false, false]);
    for event in &out.events {
        if let PresetEvent::Mark { target, on, .. } = event
            && let Some(mark) = marks.get_mut((*target as usize).saturating_sub(1))
        {
            *mark = *on;
        }
    }
    out.into()
}

/// Search matches hidden keywords as well as visible names.
#[story(PresetBrowser<'static, u32>, covers = [], drive = Drive::Never)]
fn preset_browser_keywords(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| {
            vec![
                PresetRow::item(1, "Amber", 0).caption("Golden").keywords(["warm"]),
                PresetRow::item(2, "Coral", 0).caption("Pink").keywords(["warm"]),
                PresetRow::item(3, "Teal", 0).caption("Blue green").keywords(["cool"]),
            ]
        }),
    );
    PresetBrowser::new("Swatches", data.bind("keywords_state", PresetState::<u32>::new()), &rows)
        .view_lock(PresetView::Grid)
        .toolbar(true)
        .show(ui)
        .into()
}
