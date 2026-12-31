//! Stories of the row types of the list family: `ListRow`.

use super::{
    CellStatus, HueTarget, LabelLeast, LabelUnderline, LeadAlign, LeadColumn, ListRow, ProgressLayout, RowInk, RowProgress, RowRun, StripeLook,
    ThumbRows, ThumbSize, ThumbTarget, ToggleCell, ToggleFace, ToggleState, TrailingFace, TrailingPart,
};
use crate::buttons::Button;
use crate::contract::{Props as _, SetPosition, Show as _, ShowContainer as _, measure_item, show_item, show_item_in_flow};
use crate::layout_components::Stack;
use crate::primitives::{ContentPainterCx, IconSpec, Span, StrokeWidth};
use crate::runtime::env::{Env, with_env};
use crate::style::{Corners, DataColor, SurfaceKind};
use crate::testing::{Drive, StoryData, StoryOutput, show_as_only_item, show_as_only_item_across, story};
use craft_behavior::Proposal;
use craft_behavior::{ColumnKey, IconId};
use craft_theme::variant::Tone;
use egui::{Color32, Pos2, Rangef, Rect, Ui};

#[story(ListRow<'static>, covers = [Default], drive = Drive::Activate)]
fn list_row(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ListRow::new("Background").show(ui).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_lead_column(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(ui, ListRow::new("A caption").lead_column(LeadColumn::new("00:00:00:00").text("12").text("00:01:24:10").text("00:01:27:04")))
        .into()
}

/// `LeadAlign::Top`: the number heads its stack of times at the slot's start, and the label stands at the row's top.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_lead_column_top(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let lead = LeadColumn::new("00:00:00:00")
        .align(LeadAlign::Top)
        .text("2")
        .field(crate::buttons::Link::new("00:00:04:23"), |_| {})
        .field(crate::buttons::Link::new("00:00:07:23"), |_| {});
    show_as_only_item(ui, ListRow::new("Tonight we look at the sea").lead_column(lead)).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_lead_link(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(
        ui,
        ListRow::new("A caption").lead_column(LeadColumn::new("00:00:00:00").field(crate::buttons::Link::new("00:01:24:10"), |_| {})),
    )
    .into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_progress_states(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![
            ListRow::new("Rendering").progress(0.5),
            ListRow::new("Working").progress(RowProgress::unknown()),
            ListRow::new("Failed").progress(RowProgress::new(0.3).tone(Tone::Bad)),
        ]
    })
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_progress_cards(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        let card = |label: &'static str, detail: &'static str, progress: RowProgress| {
            ListRow::new(label).strong(true).detail(detail).detail_tabular().progress(progress).progress_layout(ProgressLayout::Card)
        };
        vec![
            card("Export", "40 % (40 / 100)", RowProgress::new(0.4)),
            card("Conform audio", "Reading", RowProgress::unknown()),
            card("Proxy", "Failed", RowProgress::new(0.3).tone(Tone::Bad)),
        ]
    })
}

/// `progress_field`: a running job's Cancel at the end of its bar's line, its state after its name; `label_tone`: a
/// failed job titled in the failure ink over its reason.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_progress_field_and_label_tone(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    use crate::buttons::Button;
    use crate::contract::Props as _;
    use craft_theme::ControlSize;
    show_rows(ui, || {
        vec![
            ListRow::new("Song.wav")
                .detail("Rendering 40%")
                .detail_after()
                .progress(RowProgress::new(0.4))
                .progress_field(Button::new("Cancel").size(ControlSize::Sm), |_| {}),
            ListRow::new("Stems failed").label_tone(Tone::Bad).detail("The disk is full"),
        ]
    })
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_detail_tones(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![ListRow::new("Working").detail("00:01:24").detail_tabular(), ListRow::new("Failed").detail("Could not finish").detail_tone(Tone::Bad)]
    })
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_thumb_scale(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![
            ListRow::new("Small").thumb(ThumbSize::Medium, thumb).thumb_scale(0.7),
            ListRow::new("Large").thumb(ThumbSize::Medium, thumb).thumb_scale(1.5),
        ]
    })
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_label_chip(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const NAME: ColumnKey = ColumnKey::new("name");
    const LABEL: ColumnKey = ColumnKey::new("label");
    let (left, width, height) = (ui.cursor().min.x, ui.available_width(), ui.spacing().interact_size.y);
    let split = left + width * 0.6;
    let cells = [
        (NAME, Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(split, height))),
        (LABEL, Rect::from_min_max(Pos2::new(split, 0.0), Pos2::new(left + width, height))),
    ];
    let red = craft_theme::Srgba::rgb(0.8, 0.2, 0.2);
    let row = ListRow::new("Labelled")
        .cells(&cells)
        .label_chip(red, "Red")
        .icon(IconSpec::svg(IconId::new("eye")))
        .cell(LABEL, "Red")
        .cell_swatch(LABEL, red);
    show_as_only_item_across(ui, row, Rangef::new(left, left + width)).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_move_buttons(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(
        ui,
        ListRow::new("Item")
            .trailing_part(TrailingPart::new(0), TrailingFace::Strong("Up".into()), "Move up")
            .part_enabled(TrailingPart::new(0), false)
            .trailing_part(TrailingPart::new(1), TrailingFace::Strong("Down".into()), "Move down"),
    )
    .into()
}

#[story(ListRow<'static>, covers = [LongText], drive = Drive::Never)]
fn list_row_long_text(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let label = "A layer whose name is far longer than the room its row gives the label";
    ListRow::new(label).detail("A second line under it").show(ui).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_tree_group(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(ui, ListRow::new("Group 1").depth(1).group(true).icon(IconSpec::svg(craft_behavior::IconId::new("eye")))).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_clipped_dimmed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ListRow::new("Shadow").clipped(true).ink(RowInk::Dimmed).italic(true).lines("Clipped to the layer below, hidden").show(ui).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_text_cell(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const NAME: ColumnKey = ColumnKey::new("name");
    const SIZE: ColumnKey = ColumnKey::new("size");
    let (left, width, height) = (ui.cursor().min.x, ui.available_width(), ui.spacing().interact_size.y);
    let split = left + width * 0.6;
    let cells = [
        (NAME, Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(split, height))),
        (SIZE, Rect::from_min_max(Pos2::new(split, 0.0), Pos2::new(left + width, height))),
    ];
    show_as_only_item_across(ui, ListRow::new("report.pdf").cells(&cells).cell(SIZE, "2.4 MB"), Rangef::new(left, left + width)).into()
}

/// A search result: the match in the label reads in the highlight look.
///
/// The excerpt neither starts nor ends with a neutral character such as "…": in a right-to-left paragraph a neutral
/// at the paragraph's edge next to left-to-right text takes the paragraph's direction (UAX #9 N1/N2), so it is shaped
/// apart from the letter beside it and the run's width changes by direction, which the suite's right-to-left case
/// rejects.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_match_highlight(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let spans = vec![Span::new("the light over the "), Span::new("harbour").highlight(), Span::new(" turned grey")];
    let joined: String = spans.iter().map(|span| span.text.as_ref()).collect();
    show_as_only_item(ui, ListRow::new(joined).label_spans(spans).detail("Page 4")).into()
}

fn trailing_row() -> ListRow<'static> {
    ListRow::new("Background copy")
        .trailing("100%")
        .trailing_icon(IconId::new("lock"), "Locked")
        .trailing_part(TrailingPart::new(0), TrailingFace::disclosure(false), "Effects")
        .optional("Multiply")
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_trailing_items(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(ui, trailing_row()).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_trailing_items_narrow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(ui.available_width() * 0.3);
    show_as_only_item(ui, trailing_row()).into()
}

/// The narrow row with the short label least: the trailing items stay whole and the name elides first.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_trailing_items_narrow_short_label(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(ui.available_width() * 0.3);
    show_as_only_item(ui, trailing_row().label_least(LabelLeast::Short)).into()
}

/// Texts with a short form: the mode tags of a theme row, the Dark one in the accent ink.
fn short_forms_row() -> ListRow<'static> {
    ListRow::new("Graphite Midnight").trailing_short("Light", IconId::new("sun"), "Light", false).trailing_short(
        "Dark",
        IconId::new("moon"),
        "Dark",
        true,
    )
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_short_forms(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(ui, short_forms_row()).into()
}

/// The row too narrow for the full forms: every text with a short form shows it.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_short_forms_narrow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(ui.available_width() * 0.25);
    show_as_only_item(ui, short_forms_row()).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_clamped_description_with_rail(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let text = "Retouched the sky, then rebuilt the horizon from the second exposure and matched its grain and tone to the foreground";
    let row = ListRow::new("Version 3").lines(text).line_limit(3).lead_painter(|cx, rect| {
        cx.painter.circle_filled(rect.center(), rect.width() / 4.0, cx.ink());
    });
    show_as_only_item(ui, row).into()
}

/// Lamp toggle cells (`ToggleFace::Lamp`) in a leading column, as a list of plugins marks the ones it offers: lit on
/// the row that is on, half lit on the mixed row and marked with a dash only when off and enabled.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn toggle_cell_lamp(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const OFFERED: ColumnKey = ColumnKey::new("offered");
    const NAME: ColumnKey = ColumnKey::new("name");
    let (left, width, height) = (ui.cursor().min.x, ui.available_width(), ui.spacing().interact_size.y);
    // The toggle column is a square as high as a row.
    let split = left + height;
    let mut cells = [
        (OFFERED, Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(split, height))),
        (NAME, Rect::from_min_max(Pos2::new(split, 0.0), Pos2::new(left + width, height))),
    ];
    // The columns are screen rects: under right-to-left the toggle column is at the right.
    if Env::of(ui).view().direction().is_rtl() {
        for (_, cell) in &mut cells {
            *cell =
                Rect::from_min_max(Pos2::new(2.0 * left + width - cell.max.x, cell.min.y), Pos2::new(2.0 * left + width - cell.min.x, cell.max.y));
        }
    }
    let rows =
        [("Synth", ToggleState::On, true), ("Drums", ToggleState::Off, true), ("Bass", ToggleState::Mixed, true), ("Lead", ToggleState::Off, false)];
    let count = rows.len();
    let mut shown = StoryOutput::default();
    // Each row spans the columns, as a collection shows its rows, and is as high as it measures across them.
    for (at, (label, state, enabled)) in rows.into_iter().enumerate() {
        let position = SetPosition::new(at).of(count);
        let mut row = ListRow::new(label)
            .enabled(enabled)
            .cells(&cells)
            .toggle(ToggleCell::new(OFFERED, ToggleFace::Lamp, state, "Offer {row}"))
            .with_changes(ui);
        let tall = measure_item(ui, &mut row, position, Proposal::Width(width)).y;
        let top = ui.cursor().min.y;
        let rect = Rect::from_x_y_ranges(left..=left + width, top..=top + tall);
        // Lamp faces and their hit areas use each cell's full screen rectangle.
        for (_, cell) in &mut cells {
            cell.min.y = rect.top();
            cell.max.y = rect.bottom();
        }
        shown = show_item(ui, rect, row.cells(&cells), position).into();
        ui.advance_cursor_after_rect(rect);
    }
    shown
}

/// Shows the rows `rows` builds one under the other, as the items of one set, and reports the last one's output.
fn show_rows(ui: &mut Ui, rows: impl Fn() -> Vec<ListRow<'static>>) -> StoryOutput {
    let mut shown = StoryOutput::default();
    Stack::new().show(ui, |ui, _| {
        let rows = rows();
        let count = rows.len();
        for (at, row) in rows.into_iter().enumerate() {
            shown = show_item_in_flow(ui, row, SetPosition::new(at).of(count)).into();
        }
    });
    shown
}

fn thumb(cx: &ContentPainterCx, rect: Rect) {
    cx.surface(rect, SurfaceKind::Raised, Corners::None);
}

const STRIPE: DataColor = DataColor::new(Color32::from_rgb(0x2e, 0x7d, 0xd1));

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_label_emphasis(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![
            ListRow::new("Italic").italic(true),
            ListRow::new("Solid underline").underline(LabelUnderline::Solid),
            ListRow::new("Dashed underline").underline(LabelUnderline::Dashed),
            ListRow::new("Italic and dashed").italic(true).underline(LabelUnderline::Dashed),
            ListRow::new("A dashed label far longer than the room its row gives it").underline(LabelUnderline::Dashed),
        ]
    })
}

/// The stripe in the two widths, the current row's corner mark, a stripe on a nested row. The suite shows it in
/// right-to-left too.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_stripe_and_corner_mark(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![
            ListRow::new("Thick").stripe(STRIPE, StrokeWidth::Thick),
            ListRow::new("Heavy").stripe(STRIPE, StrokeWidth::Heavy),
            ListRow::new("Heavy with corner mark").stripe(STRIPE, StrokeWidth::Heavy).corner_mark(true),
            ListRow::new("Nested").depth(1).stripe(STRIPE, StrokeWidth::Heavy),
        ]
    })
}

/// The stripe as an inset bar with rounded corners (`StripeLook::Bar`), the label past it, as a list of markers
/// draws its rows. The suite shows it in right-to-left too.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_stripe_bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![
            ListRow::new("Opening").stripe(STRIPE, StrokeWidth::Heavy).stripe_look(StripeLook::Bar),
            ListRow::new("Music hit").stripe(STRIPE, StrokeWidth::Thick).stripe_look(StripeLook::Bar),
            ListRow::new("Closing shot").detail("00:01:12:04").stripe(STRIPE, StrokeWidth::Heavy).stripe_look(StripeLook::Bar),
        ]
    })
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_runs(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![
            ListRow::new("Alone").run(RowRun::Alone),
            ListRow::new("First").run(RowRun::First),
            ListRow::new("Middle").run(RowRun::Middle),
            ListRow::new("Last").run(RowRun::Last),
        ]
    })
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_thumbnails_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let row =
        ListRow::new("Layer mask").thumbnails_only().thumb(ThumbSize::Medium, thumb).extra_thumb(thumb).thumb_link(true, "Link the mask to {row}");
    row.show(ui).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_thumb_height(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let icon = || IconSpec::svg(IconId::new("eye"));
    show_rows(ui, || {
        vec![
            ListRow::new("Small").thumb_height(ThumbSize::Small).icon(icon()),
            ListRow::new("Medium").thumb_height(ThumbSize::Medium).icon(icon()),
            ListRow::new("Large").thumb_height(ThumbSize::Large).icon(icon()),
        ]
    })
}

/// Thumbnail rows of a list under `ThumbRows::Tight` (VectorCraft's Layers panel): the thumbnail with a tight gap, no
/// taller than a control, and a nested row indented by a small icon and a tight gap.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_tight_thumb_rows(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ThumbRows::Tight);
        },
        |ui| {
            show_rows(ui, || {
                vec![
                    ListRow::new("Layer 1").depth(0).thumb(ThumbSize::Medium, thumb),
                    ListRow::new("Ellipse").depth(1).thumb(ThumbSize::Medium, thumb),
                ]
            })
        },
    )
}

/// A colour from the document's data: a bookmark's or a tag's own colour.
const DATA_RED: DataColor = DataColor::new(egui::Color32::from_rgb(0xd0, 0x30, 0x30));

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_icon_hue(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let row = ListRow::new("Chapter 2").icon(IconSpec::svg(IconId::new("bookmark"))).hue(DATA_RED, HueTarget::Icon);
    show_as_only_item(ui, row).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_label_hue(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(ui, ListRow::new("Chapter 2").hue(DATA_RED, HueTarget::Label)).into()
}

#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_status_cell(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const NAME: ColumnKey = ColumnKey::new("name");
    const WARNINGS: ColumnKey = ColumnKey::new("warnings");
    let (left, width, height) = (ui.cursor().min.x, ui.available_width(), ui.spacing().interact_size.y);
    let split = left + width * 0.4;
    let mut cells = [
        (NAME, Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(split, height))),
        (WARNINGS, Rect::from_min_max(Pos2::new(split, 0.0), Pos2::new(left + width, height))),
    ];
    in_reading_order(ui, &mut cells, left, width);
    let status = CellStatus::new(Tone::Warn, "2 warnings")
        .tip("The file has form fields that will be flattened.\nIts bookmarks point to pages that are not kept.")
        .action("Details");
    // The row spans its columns, as a list's row does: the reflection of its cells is the reflection in the row.
    show_as_only_item_across(ui, ListRow::new("report.pdf").cells(&cells).cell_status(WARNINGS, status), Rangef::new(left, left + width)).into()
}

/// Makes the column rects of `left..left + width`, laid out from the left, screen rects: under right-to-left the
/// first column is at the right.
fn in_reading_order(ui: &Ui, cells: &mut [(ColumnKey, Rect)], left: f32, width: f32) {
    if Env::of(ui).view().direction().is_rtl() {
        for (_, cell) in cells {
            *cell =
                Rect::from_min_max(Pos2::new(2.0 * left + width - cell.max.x, cell.min.y), Pos2::new(2.0 * left + width - cell.min.x, cell.max.y));
        }
    }
}

fn eye(on: bool) -> IconSpec<'static> {
    IconSpec::svg(IconId::new(if on { "eye" } else { "eye_off" }))
}

/// Trailing toggles: one off, one on and revealed (it shows without hover while on), and a disabled part beside them.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_trailing_toggles(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_rows(ui, || {
        vec![
            ListRow::new("Normal map").trailing_part(
                TrailingPart::new(0),
                TrailingFace::toggle_icons(eye(false), eye(true), false),
                "Preview Normal map",
            ),
            ListRow::new("Ambient occlusion").trailing_part_revealed(
                TrailingPart::new(0),
                TrailingFace::toggle_icons(eye(false), eye(true), true),
                "Preview Ambient occlusion",
            ),
            ListRow::new("Curvature")
                .trailing_part(TrailingPart::new(0), TrailingFace::Icon(IconSpec::svg(IconId::new("settings"))), "Curvature options")
                .part_enabled(TrailingPart::new(0), false),
        ]
    })
}

/// A warning badge on a thumbnail, with its tip.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_thumb_status(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let status = CellStatus::new(Tone::Warn, "Out of date").tip("The mesh changed after this map was baked.\nBake it again to update it.");
    let row = ListRow::new("Ambient occlusion")
        .thumb(ThumbSize::Medium, thumb)
        .thumb_name(ThumbTarget::First, "Preview of {row}", Some("The baked map as it looks now".into()))
        .thumb_status(status);
    show_as_only_item(ui, row).into()
}

/// A thumbnail that acts as a button of its own, which opens and closes what it shows (a layer's effect stack): a
/// focus stop of the row that reads out whether that is open.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_thumb_button(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let row = ListRow::new("Rust")
        .thumb(ThumbSize::Medium, thumb)
        .thumb_name(ThumbTarget::First, "Effects of {row}", None)
        .thumb_button(ThumbTarget::First, Some(false));
    show_as_only_item(ui, row).into()
}

/// A cell holding a stack of two controls, one over the other: the row is as tall as the stack.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_composite_cell(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const NAME: ColumnKey = ColumnKey::new("name");
    const BAKE: ColumnKey = ColumnKey::new("bake");
    let (left, width, height) = (ui.cursor().min.x, ui.available_width(), ui.spacing().interact_size.y);
    let split = left + width * 0.5;
    let mut cells = [
        (NAME, Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(split, height))),
        (BAKE, Rect::from_min_max(Pos2::new(split, 0.0), Pos2::new(left + width, height))),
    ];
    in_reading_order(ui, &mut cells, left, width);
    let row = ListRow::new("Normal map").cells(&cells).cell_body(
        BAKE,
        Stack::new(),
        |ui, _| {
            let _ = Button::new("Bake").show(ui);
            let _ = Button::new("Clear").show(ui);
        },
        |_| {},
    );
    show_as_only_item_across(ui, row, Rangef::new(left, left + width)).into()
}

/// A row outline, a thumbnail outline and a toggle glyph in a tone.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_outlines(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const EYE: ColumnKey = ColumnKey::new("eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    let (left, width, height) = (ui.cursor().min.x, ui.available_width(), ui.spacing().interact_size.y);
    let mut cells = [
        (EYE, Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(left + height, height))),
        (NAME, Rect::from_min_max(Pos2::new(left + height, 0.0), Pos2::new(left + width, height))),
    ];
    in_reading_order(ui, &mut cells, left, width);
    show_rows(ui, move || {
        vec![
            ListRow::new("Soloed layer").outline(Tone::Accent),
            ListRow::new("Layer with mask").thumb(ThumbSize::Medium, thumb).extra_thumb(thumb).thumb_outline(ThumbTarget::Extra(0), Tone::Info),
            ListRow::new("Toned toggle").cells(&cells).toggle(ToggleCell::eye(EYE, true).on_tone(Tone::Warn)),
        ]
    })
}

/// A row with a status look: an outdated resource reads in the danger tint with a thin danger border, its state also
/// said in its detail line; an up-to-date one beside it has no status look.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_status_tone(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            ListRow::new("Brushes.tcbrush").detail("Outdated").status_tone(Tone::Bad).id_salt("outdated").show(ui);
            ListRow::new("Materials.mcmat").detail("Up to date").id_salt("current").show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}
