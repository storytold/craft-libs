//! `TypeBar`: the type tool's options bar, the family, style, size, alignment, colour and panels buttons in one
//! strip.

use craft_behavior::{EditEvent, EditEvents, IconId, Preview};
use craft_theme::Srgba;
use craft_ui::buttons::{IconButton, ToggleButton};
use craft_ui::choice::Swatch;
use craft_ui::contract::{
    Bind, Entry, FieldLayout, Gap, GlyphLabel, LabelKind, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel, clicked,
};
use craft_ui::display::Divider;
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::patterns::form_dialogs::HostRequests;
use craft_ui::pickers::Select;
use craft_ui::primitives::{IconSpec, MixedMark};
use craft_ui::runtime::env::Env;
use craft_ui::text::RangeAlert;
use egui::{Response, Ui};

use crate::ui::character::paragraph::{align_toggles, direction_toggles};
use crate::ui::character::rows::{LengthRow, Lengths, family_field, hidden_side, mark, mixed, number_change, size_menu, string_entries, toggle_row};
use crate::ui::character::{
    BAR_SIZE_RANGE, COLOR_KEY, CharacterChange, CharacterValues, CharacterWords, ParagraphChange, ParagraphValues, ParagraphWords,
};
use crate::ui::length::{DocUnit, fraction_decimals, report_decimals};
use crate::ui::type_options::{TextAntiAlias, TextOrientation, TypeOptionWords};

#[cfg(feature = "font-picker")]
use crate::ui::character::FontPickerSource;
#[cfg(feature = "font-picker")]
use craft_font_manager::picker::FontPick;

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The type bar's tooltips, English by default (PhotoCraft's). Family, alignment and direction names are
    /// [`CharacterWords`] and [`ParagraphWords`].
    #[non_exhaustive]
    pub struct TypeBarWords {
        orientation: "typeBar.orientation" = "Toggle text orientation";
        style: "typeBar.style" = "Set font style";
        size: "typeBar.size" = "Set font size";
        warp: "typeBar.warp" = "Create warped text";
        panels: "typeBar.panels" = "Toggle Character and Paragraph panels";
    }
}

/// One change from the type bar.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TypeBarChange {
    /// A character field.
    Character(CharacterChange),
    /// A paragraph field.
    Paragraph(ParagraphChange),
    /// The anti-aliasing method.
    AntiAlias(TextAntiAlias),
    /// The text orientation.
    Orientation(TextOrientation),
}

/// What the type bar did this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct TypeBarOutput {
    /// The bar's response.
    pub response: Response,
    /// The edit events of this pass.
    pub edits: Vec<EditEvent<TypeBarChange>>,
    /// What this pass did to the live preview of the selected text: the family under the pointer or the keyboard row
    /// of the open font list.
    pub preview_family: Preview<String>,
    /// The style the preview shows while the lead is on a style row of an expanded family in the open font list; `None`
    /// for a family row.
    pub preview_style: Option<String>,
    /// The family the pointer rested on in the open font list.
    pub rested_family: Option<String>,
    /// The key of the host's font row picked in this pass (only with `font-picker`).
    /// Such a row is no family, so [`Self::edits`] has no edit for it.
    pub host_picked: Option<String>,
    /// How the font picker picked the family or the host row of this pass: a row of the open list, a typed name, or a
    /// step of the closed field. `None` in a pass without such a pick.
    #[cfg(feature = "font-picker")]
    pub family_picked_by: Option<FontPick>,
    /// The colour well was clicked.
    pub requests: HostRequests,
    /// A value typed into the size field outside its range was clamped to the nearest limit, in the pass it
    /// committed; never for an arrow, wheel or scrub step. The bar shows nothing itself: the host words this
    /// report as the out-of-range alert (PhotoCraft #12053). Its ends, its decimals and whether they are whole
    /// are the size field's own, in the unit the bar shows.
    pub size_out_of_range: Option<RangeAlert>,
    /// The size field took text with the other decimal mark ("12,5" where the decimal mark is the dot) and kept the
    /// number in front of it, in the pass it committed, or Enter over text that is no number ("abc") put the size
    /// back, in a bar that shows points: the host raises the invalid-entry alert (`Alert::restored`) over the field's range, in the unit it shows.
    pub size_invalid_entry: Option<RangeAlert>,
    /// The Warp Text button was pressed.
    pub warp: bool,
    /// The Character and Paragraph panels button was pressed.
    pub panels: bool,
}

impl Outcome for TypeBarOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The options bar of the type tool: the family and style, the size, the anti-aliasing menu, the alignment buttons,
/// the colour well, Warp Text and the panels button. Show it as children of the app's `Bar::new(label,
/// BarKind::Options)`. The alignment buttons show the vertical glyphs when `orientation` is `Some(Vertical)`. The size
/// changes when its typed or stepped text commits (Enter, Tab, a click elsewhere), not on each key; Escape puts the
/// text back. Enter over an emptied size takes the smallest one, with no report.
#[must_use = "show the bar with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct TypeBar<'a> {
    character: &'a CharacterValues,
    paragraph: &'a ParagraphValues,
    families: &'a [String],
    styles: &'a [String],
    /// The unit the length fields show. Default points.
    #[prop]
    unit: DocUnit,
    /// The text's orientation; `None` while the selection mixes.
    #[prop]
    orientation: Option<TextOrientation>,
    /// The anti-aliasing method; `None` while the selection mixes.
    #[prop]
    anti_alias: Option<TextAntiAlias>,
    /// The methods the anti-aliasing menu offers.
    #[prop]
    anti_alias_methods: &'a [TextAntiAlias],
    /// Warp Text is available.
    #[prop]
    can_warp: bool,
    /// The glyph the colour well shows in place of a colour, because the host's target has no colour to change: a host
    /// whose type target takes no colour will name the suite's `question_mark`, as PhotoCraft's bar will for a Type Mask
    /// edit. Default `None`, which shows the colour as the bar always has. A placeholder well carries the mixed fill with
    /// its glyph painted on the empty sunken well, and reports no colour value; it still files its `ColorRequest` when it
    /// is clicked, and that request carries no colour, so what the host makes of the answer is the host's decision.
    #[prop(into)]
    color_placeholder: Option<IconId>,
    /// The mark the colour well shows while the characters in hand differ in colour. Default
    /// [`MixedMark::Dash`], the shared mixed well; a host whose picker opens such a target at white names
    /// [`MixedMark::QuestionOnWhite`], the black question mark on white. The well still reads "Mixed" and its request
    /// still carries no colour, whichever mark it shows. A [`color_placeholder`](Self::color_placeholder) glyph wins over it.
    #[prop]
    mixed_mark: MixedMark,
    /// The orientation toggle is available: the host has a text layer whose orientation can change. Default `true`,
    /// which is how the toggle has always been shown.
    #[prop]
    can_orient: bool,
    /// The orientation toggle's icon while the target is vertical, in place of the suite's `text_cursor`, which a
    /// horizontal target keeps and a host that names no icon of its own gets in both states.
    #[prop(into)]
    vertical_orientation_icon: Option<IconSpec<'a>>,
    /// The family field is craft-font-manager's font picker over `source`.
    #[cfg(feature = "font-picker")]
    #[prop(name = "font_picker")]
    picker: Option<FontPickerSource<'a>>,
}

impl<'a> TypeBar<'a> {
    /// The bar over `character` and `paragraph` values, with the installed `families` and the family's `styles`.
    pub fn new(character: &'a CharacterValues, paragraph: &'a ParagraphValues, families: &'a [String], styles: &'a [String]) -> Self {
        TypeBar {
            character,
            paragraph,
            families,
            styles,
            unit: DocUnit::points(),
            orientation: None,
            anti_alias: None,
            anti_alias_methods: &TextAntiAlias::BAR,
            can_warp: false,
            color_placeholder: None,
            mixed_mark: MixedMark::default(),
            can_orient: true,
            vertical_orientation_icon: None,
            #[cfg(feature = "font-picker")]
            picker: None,
        }
    }

    /// Shows the bar and returns the changes the user made. The bar keeps no state: each pass reports only the
    /// edits of its own input.
    pub fn show(self, ui: &mut Ui) -> TypeBarOutput {
        let character = self.character;
        let paragraph = self.paragraph;
        let (families, styles, unit) = (self.families, self.styles, self.unit);
        let (orientation, anti_alias, methods, can_warp, can_orient) =
            (self.orientation, self.anti_alias, self.anti_alias_methods, self.can_warp, self.can_orient);
        let vertical_icon = self.vertical_orientation_icon;
        let placeholder = self.color_placeholder;
        let mixed_mark = self.mixed_mark;
        #[cfg(feature = "font-picker")]
        let mut picker = self.picker;
        let env = Env::of(ui);
        let bar_words = env.words::<TypeBarWords>();
        let character_words = env.words::<CharacterWords>();
        let paragraph_words = env.words::<ParagraphWords>();
        let option_words = env.words::<TypeOptionWords>();
        let units = env.units();
        let lengths = Lengths { units: &units, unit, target: None };
        let vertical = orientation == Some(TextOrientation::Vertical);

        let style_entries = string_entries(styles.iter().map(|name| (name.clone(), name.clone())));
        let size_presets = size_menu(&units, unit);
        let method_entries: Vec<Entry<TextAntiAlias>> =
            methods.iter().map(|&method| Entry::new(method, method.label(&option_words).clone())).collect();
        let aligns = align_toggles(paragraph, &paragraph_words, vertical);
        let directions = direction_toggles(paragraph, &paragraph_words);

        let mut edits: Vec<EditEvent<TypeBarChange>> = Vec::new();
        let mut preview_family = Preview::Unchanged;
        let mut preview_style = None;
        let (mut rested_family, mut host_picked) = (None, None);
        #[cfg(feature = "font-picker")]
        let mut family_picked_by = None;
        let mut requests = HostRequests::new();
        let (mut warp, mut panels) = (false, false);
        let mut size_out_of_range = None;
        let mut size_invalid_entry = None;

        let row = Row::new().gap(Gap::Item).show(ui, |ui, _| {
            let shown_vertical = orientation.map(|o| o == TextOrientation::Vertical);
            let cursor = IconSpec::svg(IconId::new("text_cursor"));
            let toggle = ToggleButton::new(bar_words.orientation.clone(), Bind::given(mixed(shown_vertical)))
                .icon(cursor.clone())
                .on_icon(vertical_icon.clone().unwrap_or_else(|| cursor.clone()))
                .enabled(can_orient)
                .icon_only()
                .show(ui);
            edits.extend(
                toggle.edit.events.map(|on| TypeBarChange::Orientation(if on { TextOrientation::Vertical } else { TextOrientation::Horizontal })),
            );

            #[cfg(feature = "font-picker")]
            let family = family_field(ui, &character_words, character, families, None, None, picker.as_mut());
            #[cfg(not(feature = "font-picker"))]
            let family = family_field(ui, &character_words, character, families, None, None);
            preview_family = family.preview;
            preview_style = family.preview_style;
            rested_family = family.rested;
            host_picked = family.host_picked;
            #[cfg(feature = "font-picker")]
            {
                family_picked_by = family.picked_by;
            }
            edits.extend(family.edits.into_iter().map(|event| event.map(TypeBarChange::Character)));

            // Once the style select has focus, the wheel leaves the style alone; the keys and the list still pick.
            let style = Field::new(bar_words.style.clone()).side(hidden_side()).show(ui, |ui, _| {
                Select::new(bar_words.style.clone(), Bind::given(mixed(character.style.clone())), &style_entries)
                    .placeholder("—")
                    .no_wheel_when_focused()
                    .show(ui)
                    .events
            });
            edits.extend(style.inner.unwrap_or_default().map(|style| TypeBarChange::Character(CharacterChange::Style(style))));

            // The size glyph the Character panel's size row shows. The bar's range ends in fractions (0.01 pt), so
            // the field writes up to its own decimals, without trailing zeros ("12 pt", "0.01 pt"): what it paints
            // stays inside its range, and the report names its ends at one count of decimals that keeps both inside
            // it, in the unit the field shows (PhotoCraft #12053). The two counts are separate: the report's can be
            // higher (0.0833 px at 600 ppi), and must not lengthen every size the field paints.
            let side = mark(GlyphLabel::text("tT"), None, FieldLayout::Inside);
            let decimals = fraction_decimals(&units, unit, BAR_SIZE_RANGE, character.size.map(f64::from));
            let report = report_decimals(&units, unit, BAR_SIZE_RANGE);
            let size = LengthRow {
                label: bar_words.size.clone(),
                side,
                value: character.size,
                range: BAR_SIZE_RANGE,
                presets: &size_presets,
                disabled: None,
            };
            // The size changes when its typed or stepped text commits, not on each key.
            let (event, _, alerts) = lengths.row_with_alert(ui, size, decimals, report);
            // Enter over an emptied size takes the smallest one, with no report (photocraft#28401). Leaving the field
            // emptied keeps the size.
            let smallest = alerts.emptied.then_some(*BAR_SIZE_RANGE.start());
            let event: EditEvents<_> = event.into_iter().map(|event| event.map(|size| size.or(smallest))).collect();
            size_out_of_range = alerts.out_of_range;
            size_invalid_entry = alerts.invalid_entry;
            edits.extend(number_change(event, CharacterChange::Size).into_iter().map(|event| event.map(TypeBarChange::Character)));

            let method = Field::new(option_words.anti_alias.clone()).side(hidden_side()).show(ui, |ui, _| {
                Select::new(option_words.anti_alias.clone(), Bind::given(mixed(anti_alias)), &method_entries).placeholder("—").show(ui).events
            });
            edits.extend(method.inner.unwrap_or_default().map(TypeBarChange::AntiAlias));
            Divider::vertical().show(ui);

            edits.extend(toggle_row(ui, None, &aligns).into_iter().map(|event| event.map(TypeBarChange::Paragraph)));
            Divider::vertical().show(ui);
            edits.extend(toggle_row(ui, None, &directions).into_iter().map(|event| event.map(TypeBarChange::Paragraph)));
            Divider::vertical().show(ui);

            let color = mixed(character.color.map(Srgba::from));
            let side = SideLabel::new().kind(LabelKind::Hidden).layout(FieldLayout::Beside);
            let well = Field::new(character_words.text_color.clone()).side(side).show(ui, |ui, _| {
                let swatch = match placeholder.as_ref() {
                    Some(icon) => Swatch::icon(character_words.text_color.clone(), icon.clone()),
                    None => Swatch::new(character_words.text_color.clone(), color).mixed_mark(mixed_mark),
                };
                swatch.picker(COLOR_KEY).show(ui).pick_color
            });
            if let Some(request) = well.inner.flatten() {
                requests.request_color(request);
            }

            let button = IconButton::new(IconId::new("text_warp")).label(bar_words.warp.clone()).enabled(can_warp).show(ui);
            warp = clicked(&button);
            let button = IconButton::new(IconId::new("panels_top_left")).label(bar_words.panels.clone()).show(ui);
            panels = clicked(&button);
        });
        TypeBarOutput {
            response: row.output.response().clone(),
            edits,
            preview_family,
            preview_style,
            rested_family,
            host_picked,
            #[cfg(feature = "font-picker")]
            family_picked_by,
            requests,
            size_out_of_range,
            size_invalid_entry,
            warp,
            panels,
        }
    }
}
