//! The picker's popup: the preview banner, the filter toggles, the class column and the list of the host's rows and
//! the family rows with the styles of the families opened in it. A family row reads, in reading order: its star, the disclosure of its styles
//! (or the empty disclosure column), the name, the format badge and the sample in the family's face. A style row reads
//! its style's name and the sample in that style's face. Style search lists matching faces as flat options.

use std::borrow::Cow;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, NavMove, PointerButton, Preview, Selection, SizeHint};
use craft_font_catalog::{Catalog, FaceInfo};
use craft_theme::Srgba;
use craft_ui::buttons::{Button, IconButton, ToggleButton};
use craft_ui::choice::{Radio, RadioGroup};
use craft_ui::contract::overlay::{Dismiss, OverlayFit, SizeLimits, ViewportShare};
use craft_ui::contract::{
    Bind, CollectionEvent, ColumnSpec, Cx, Edit as _, Entry, LeadSource, LeastHeight, LeastWidth, Overlay, OverlayUi, Overlays as _, Props as _,
    Remember as _, SaveKey, SettledLead, Show as _, ShowCollection as _, ShowContainer as _, Sizing, ToggleColumn, WordSetCx as _, clicked,
    lead_position,
};
use craft_ui::display::{Divider, Elide, Text};
use craft_ui::layout::measure_slot;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow, RowEvent, ThumbSize, ToggleCell, ToggleFace, ToggleState, TrailingFace, TreeLeaves};
use craft_ui::pickers::{Select, SelectLook};
use craft_ui::primitives::{FacesCx, IconSpec};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::keys::intents_of;
use craft_ui::runtime::memory::StageAccess;
use craft_ui::runtime::pointer;

use super::banner::FontPreviewBanner;
use super::rank::{
    FamilyInfos, Language, Listing, NameLanguage, RankedRows, active, closed_list, emoji_family, host_rows, sample_choice, shown_name, style_faces,
    ui_list,
};
use super::{
    FamilyRow, FamilySet, FilterLayout, FontCase, FontClass, FontFigures, FontFilters, FontFormat, FontPick, FontPicker, FontPickerKind,
    FontPickerSettings, FontPickerStyle, FontPickerWords, FontPreviewSize, FontProperties, FontScript, Grade, HostFontGroup, HostFontKind,
    HostFontRow, IndicFontPreset, POPUP, SIMILAR, Sample, SampleText, SearchLead, Typing, chosen_sample, infos_of, ui_language,
};
use crate::panel::faces::{self, Owner};
use crate::panel::specimen::{FontSample, SampleFace};

/// The width of the sample column in ems of the sample, where the window has room.
const SAMPLE_WIDTH: f32 = 5.7;
/// The least the sample column narrows to, in ems of the sample.
const LEAST_SAMPLE_WIDTH: f32 = 1.43;
/// The star column: a favourite's star, on every family row.
const STAR: ColumnKey = ColumnKey::new("star");
/// The column of the name, the disclosure, the check and, at its end, the format badge: as wide as the names the field
/// holds, whichever names are listed. A longer name is cut and shows whole in its row's tooltip.
const NAME: ColumnKey = ColumnKey::new("name");
/// The least rows the list's place has, so a catalog of a font or two leaves room for the text of an empty list.
const LEAST_ROWS: usize = 3;
/// The column of the sample in the family's face.
const SAMPLE: ColumnKey = ColumnKey::new("sample");

/// The headings of the `Plain` list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Heading {
    Recent,
    /// Over the group of the families that cover the interface language's script.
    Language(FontScript),
    All,
}

/// Which gap a gap slot is: the one after a host group (before the next group or the families), the one after the
/// recents, the one between the language's group and the other families, or the one after the emoji section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Gap {
    Host(usize),
    Recents,
    Language,
    Emoji,
}

/// One position of the list: a host group's heading, a host row (`at` in group `group`), a family, one style of an
/// open family (with the family's shown name and the face its sample draws in), a gap, a heading of the `Plain` list,
/// or one of the host's action rows.
enum Slot {
    HostHeading { group: usize, name: Label },
    Host { group: usize, at: usize, row: HostFontRow },
    Family { row: FamilyRow, open: bool },
    Style { family: String, shown: String, caption: String, face: Arc<FaceInfo> },
    Gap(Gap),
    Heading(Heading),
    Action(usize),
}

/// What shapes the slots besides the rows.
struct Layout {
    /// Headings over the recents and the families, and the action rows after them: the `Plain` list with nothing typed.
    sections: bool,
    /// How many action rows follow the families.
    actions: usize,
    /// The interface language's script, which names the language's group.
    script: Option<FontScript>,
}

/// What names a slot across passes. A family opening shifts the positions after it, so the list keys its rows by what
/// they are and the lead stays on its row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum SlotKey {
    Gap(Gap),
    Heading(Heading),
    HostHeading(usize),
    Host { group: usize, at: usize },
    Action(usize),
    Family { family: String, recent: bool, language_group: bool },
    Style { family: String, style: String },
}

impl Slot {
    fn key(&self) -> SlotKey {
        match self {
            Slot::HostHeading { group, .. } => SlotKey::HostHeading(*group),
            Slot::Host { group, at, .. } => SlotKey::Host { group: *group, at: *at },
            Slot::Family { row, .. } => SlotKey::Family { family: row.family.clone(), recent: row.recent, language_group: row.language_group },
            Slot::Style { family, face, .. } => SlotKey::Style { family: family.clone(), style: face.style.clone() },
            Slot::Gap(gap) => SlotKey::Gap(*gap),
            Slot::Heading(heading) => SlotKey::Heading(*heading),
            Slot::Action(at) => SlotKey::Action(*at),
        }
    }

    /// Compare a borrowed key while scanning the slots, without copying each row's font names.
    fn matches_key(&self, key: &SlotKey) -> bool {
        match (self, key) {
            (Slot::HostHeading { group, .. }, SlotKey::HostHeading(other)) => group == other,
            (Slot::Host { group, at, .. }, SlotKey::Host { group: other_group, at: other_at }) => group == other_group && at == other_at,
            (Slot::Family { row, .. }, SlotKey::Family { family, recent, language_group }) => {
                &row.family == family && row.recent == *recent && row.language_group == *language_group
            }
            (Slot::Style { family, face, .. }, SlotKey::Style { family: other, style }) => family == other && &face.style == style,
            (Slot::Gap(gap), SlotKey::Gap(other)) => gap == other,
            (Slot::Heading(heading), SlotKey::Heading(other)) => heading == other,
            (Slot::Action(at), SlotKey::Action(other)) => at == other,
            _ => false,
        }
    }

    /// The family the slot stands for, which the lead rests on. A host row has no catalogue family to preview or
    /// rest on.
    fn family(&self) -> Option<&str> {
        self.pick().map(|(family, _)| family)
    }

    /// What picking the slot picks, and what the lead on it previews: the family, and the style of a style row.
    fn pick(&self) -> Option<(&str, Option<&str>)> {
        match self {
            Slot::Family { row, .. } => Some((&row.family, None)),
            Slot::Style { family, face, .. } => Some((family, Some(&face.style))),
            Slot::HostHeading { .. } | Slot::Host { .. } | Slot::Gap(_) | Slot::Heading(_) | Slot::Action(_) => None,
        }
    }
}

fn slot_of<'s>(slots: &'s [Slot], key: &SlotKey) -> Option<&'s Slot> {
    slots.iter().find(|slot| slot.matches_key(key))
}

/// The list's slots as a collection source: a tree two levels deep. A family row is as high as its sample needs.
struct Slots<'a> {
    slots: &'a [Slot],
    style_search: bool,
    /// The family rows' height.
    row: f32,
    /// Whether a family row can open its styles; the similar view lists families only.
    opens: bool,
}

impl DisplayOrder<SlotKey> for Slots<'_> {
    fn len(&self) -> usize {
        self.slots.len()
    }

    fn key(&self, at: usize) -> SlotKey {
        self.slots[at].key()
    }

    fn index_of(&self, key: &SlotKey) -> Option<usize> {
        self.slots.iter().position(|slot| slot.matches_key(key))
    }

    fn depth(&self, at: usize) -> usize {
        usize::from(!self.style_search && matches!(self.slots[at], Slot::Style { .. }))
    }

    /// A family with several styles. A recent row and a row of the language's group have none: the family is listed
    /// again below the gap. In the similar view no family has any.
    fn has_children(&self, at: usize) -> bool {
        self.opens && !self.style_search && matches!(&self.slots[at], Slot::Family { row, .. } if row.styles > 1 && !listed_again(row))
    }

    fn open(&self, at: usize) -> bool {
        matches!(self.slots[at], Slot::Family { open: true, .. })
    }

    fn is_section(&self, at: usize) -> bool {
        matches!(self.slots[at], Slot::Gap(_) | Slot::Heading(_) | Slot::HostHeading { .. })
    }

    /// A notice is text, which neither the keys nor a click take.
    fn enabled(&self, at: usize) -> bool {
        !matches!(&self.slots[at], Slot::Host { row, .. } if matches!(row.kind, HostFontKind::Notice))
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        match &self.slots[at] {
            Slot::HostHeading { name, .. } => Some(Cow::Borrowed(name.as_str())),
            Slot::Host { row, .. } => Some(Cow::Borrowed(row.name.as_str())),
            Slot::Family { row, .. } => Some(Cow::Borrowed(row.shown.as_str())),
            Slot::Style { caption, .. } => Some(Cow::Borrowed(caption.as_str())),
            Slot::Gap(_) | Slot::Heading(_) | Slot::Action(_) => None,
        }
    }
}

impl ItemSource<SlotKey> for Slots<'_> {
    fn size_hint(&self, at: usize) -> SizeHint {
        match &self.slots[at] {
            Slot::Family { .. } | Slot::Style { .. } => SizeHint::Height(self.row),
            Slot::Host { row, .. } if matches!(row.kind, HostFontKind::Face(_)) => SizeHint::Height(self.row),
            _ => SizeHint::Auto,
        }
    }

    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        *column == STAR && matches!(&self.slots[at], Slot::Family { row, .. } if row.starred)
    }
}

/// Whether `row` stands in a group at the top (the recents or the language's group) for a family listed again below.
fn listed_again(row: &FamilyRow) -> bool {
    row.recent || row.language_group
}

/// The `shown` host rows (as `host_rows` lists them) by group, each under its group's heading, with a gap after each
/// group that has rows; then the family rows with a gap after the recents, after the language's group and after the
/// emoji section (headings over the recents, the language's group and the families under `layout.sections`), or the
/// matching styles, and the action rows at the end.
fn slots(
    catalog: &Catalog,
    host: &[HostFontGroup<'_>],
    shown: &[(usize, usize)],
    found: RankedRows,
    expanded: &[String],
    layout: &Layout,
) -> Vec<Slot> {
    let RankedRows { families: rows, styles } = found;
    let recents = rows.iter().take_while(|row| row.recent).count();
    let grouped = rows.iter().skip(recents).take_while(|row| row.language_group).count();
    let emoji = rows.iter().skip(recents + grouped).take_while(|row| row.emoji).count();
    let mut slots: Vec<Slot> = Vec::with_capacity(shown.len() + rows.len() + 4);
    let mut last_group: Option<usize> = None;
    for &(group, at) in shown {
        let Some(of) = host.get(group) else { continue };
        let Some(row) = of.rows.get(at) else { continue };
        if last_group != Some(group) {
            if let Some(last) = last_group {
                slots.push(Slot::Gap(Gap::Host(last)));
            }
            if let Some(name) = &of.heading {
                slots.push(Slot::HostHeading { group, name: name.clone() });
            }
            last_group = Some(group);
        }
        slots.push(Slot::Host { group, at, row: row.clone() });
    }
    if let Some(last) = last_group
        && !rows.is_empty()
    {
        slots.push(Slot::Gap(Gap::Host(last)));
    }

    for (at, row) in rows.into_iter().enumerate() {
        if let Some(faces) = styles.as_ref().and_then(|styles| styles.get(&row.family)) {
            slots.extend(faces.iter().map(|face| Slot::Style {
                family: row.family.clone(),
                shown: row.shown.clone(),
                caption: format!("{} {}", row.shown, face.style),
                face: Arc::clone(face),
            }));
            continue;
        }
        slots.extend(dividers(at, recents, grouped, emoji, layout));
        let open = styles.is_none() && !listed_again(&row) && row.styles > 1 && expanded.contains(&row.family);
        let styles_for = open.then(|| (row.family.clone(), row.shown.clone()));
        slots.push(Slot::Family { row, open });
        if let Some((family, shown)) = styles_for {
            slots.extend(style_faces(catalog, &family).into_iter().map(|face| Slot::Style {
                family: family.clone(),
                shown: shown.clone(),
                caption: face.style.clone(),
                face: Arc::new(face),
            }));
        }
    }
    if layout.sections {
        slots.extend((0..layout.actions).map(Slot::Action));
    }
    slots
}

/// The gaps and headings before the family row at `at` of a list whose first `recents` rows are recents, the `grouped`
/// rows after them the language's group and the `emoji` rows after those the emoji section: a gap after the recents, one
/// after the language's group and one after the emoji section, or under `layout.sections` the headings over the
/// recents, over the language's group and over the families listed once.
fn dividers(at: usize, recents: usize, grouped: usize, emoji: usize, layout: &Layout) -> Vec<Slot> {
    let listed_from = recents + grouped;
    let mut dividers = Vec::new();
    if layout.sections {
        if at == 0 && recents > 0 {
            dividers.push(Slot::Heading(Heading::Recent));
        }
        if let Some(script) = layout.script
            && at == recents
            && grouped > 0
        {
            dividers.push(Slot::Heading(Heading::Language(script)));
        }
        if at == listed_from {
            dividers.push(Slot::Heading(Heading::All));
        }
    } else {
        if at == recents && recents > 0 {
            dividers.push(Slot::Gap(Gap::Recents));
        }
        if at == listed_from && grouped > 0 {
            dividers.push(Slot::Gap(Gap::Language));
        }
        if at == listed_from + emoji && emoji > 0 {
            dividers.push(Slot::Gap(Gap::Emoji));
        }
    }
    dividers
}

/// The style a pick of `family`'s row reports: a style row's own `style`. A family row reports the family's first
/// listed style, the first row under its chevron, as the reference applications do, except for Enter or Tab on a
/// non-empty typed query (`drafting`, and the list's activation was not a click on a row: `row_clicked`): that commits
/// a typed name, which picks the family alone, as a name typed without the list does.
fn row_style(catalog: &Catalog, drafting: bool, row_clicked: bool, family: &str, style: Option<&str>) -> Option<String> {
    if let Some(style) = style {
        return Some(style.to_owned());
    }
    let typed = drafting && !row_clicked;
    if typed { None } else { style_faces(catalog, family).into_iter().next().map(|face| face.style) }
}

fn class_label(class: FontClass, words: &FontPickerWords) -> Label {
    match class {
        FontClass::Serif => words.serif.clone(),
        FontClass::SlabSerif => words.slab_serif.clone(),
        FontClass::SansSerif => words.sans_serif.clone(),
        FontClass::Script => words.script.clone(),
        FontClass::Monospace => words.monospace.clone(),
        FontClass::Handwritten => words.handwritten.clone(),
        FontClass::Blackletter => words.blackletter.clone(),
        FontClass::Decorative => words.decorative.clone(),
    }
}

/// The name of a format's badge.
fn format_label(format: FontFormat, words: &FontPickerWords) -> Label {
    match format {
        FontFormat::OpenType => words.format_open_type.clone(),
        FontFormat::TrueType => words.format_true_type.clone(),
        FontFormat::Variable => words.format_variable.clone(),
    }
}

/// The `Toolbar` filter row: the class column, Variable, Favorites and Similar toggles, a Script select when the host
/// offers scripts, and Clear, a standard push button (the app's `PushButtonLook`, no variant of its own), as tall as the
/// toggles beside it. `reference` is the family the Similar toggle compares with when it turns on.
///
/// While Show Similar Fonts is on (the similar view), the class column shows as collapsed and the collapse, Variable
/// and Favorites toggles are disabled; the summary line below names the reference family. The view never writes
/// `hide_classes`, so turning it off gives the column back as the user left it.
fn filter_bar(
    ui: &mut egui::Ui,
    filters: &mut FontFilters,
    hide_classes: &mut bool,
    reference: &str,
    scripts: &[FontScript],
    words: &FontPickerWords,
) {
    Row::new().show(ui, |ui, _| {
        let similar_view = filters.similar.is_some();
        let mut collapsed = *hide_classes || similar_view;
        let icon = if collapsed { "chevrons_right" } else { "chevrons_left" };
        ToggleButton::new(words.collapse_classes.clone(), Bind::bound(&mut collapsed))
            .icon(IconId::new(icon))
            .icon_only()
            .enabled(!similar_view)
            .show(ui);
        if !similar_view {
            *hide_classes = collapsed;
        }
        ToggleButton::new(words.variable_tip.clone(), Bind::bound(&mut filters.variable))
            .icon(IconId::new("font_variable"))
            .icon_only()
            .enabled(!similar_view)
            .show(ui);
        let star = if filters.favorites { "star_filled" } else { "star" };
        ToggleButton::new(words.favorites.clone(), Bind::bound(&mut filters.favorites))
            .icon(IconId::new(star))
            .icon_only()
            .enabled(!similar_view)
            .show(ui);
        let mut similar = similar_view;
        ToggleButton::new(words.similar.clone(), Bind::bound(&mut similar)).icon(IconId::new("font_similar")).icon_only().show(ui);
        if similar != similar_view {
            // A blank reference names no family to compare with, so the view stays off.
            filters.similar = similar.then_some(reference).filter(|family| !family.trim().is_empty()).map(str::to_owned);
        }
        if !scripts.is_empty() {
            let entries: Vec<Entry<Option<FontScript>>> = std::iter::once(Entry::new(None, words.all_scripts.clone()))
                .chain(scripts.iter().map(|s| Entry::new(Some(*s), script_label(*s, words))))
                .collect();
            // A kept script this host does not offer still narrows the list: the closed select names it.
            let unlisted = filters.script.filter(|s| !scripts.contains(s));
            let mut select = Select::new(words.script_filter.clone(), Bind::bound(&mut filters.script), &entries);
            if let Some(kept) = unlisted {
                select = select.unlisted_label(script_label(kept, words));
            }
            select.show(ui);
        }
        indic_preset_select(ui, filters, words);
        let clear = Button::new(words.clear.clone()).enabled(filters.any()).show(ui);
        if clicked(&clear) {
            filters.clear();
        }
    });
}

/// The summary line with no width to cut at but the menu's own, as the summary trials draw it; see [`summary_line`].
#[cfg(feature = "suite")]
fn filter_summary(ui: &mut egui::Ui, filters: &FontFilters, sets: &[FamilySet<'_>], (words, line): (&FontPickerWords, f32)) {
    summary_line(ui, filters, sets, (words, line, None));
}

/// The toolbar's active filters, below its controls, without changing which optional axes the host offers: one line,
/// whose room, `line` points high, stays while no filter is on. In the similar view the line starts with
/// "Similar to {family}…", naming the reference family, followed by the other active filters. The line is cut at
/// `width`, the width of the class column and the list in the last pass, when there is one, so a long reference family
/// or filter text does not widen the menu; with no width it is cut at the menu's.
fn summary_line(ui: &mut egui::Ui, filters: &FontFilters, sets: &[FamilySet<'_>], (words, line, width): (&FontPickerWords, f32, Option<f32>)) {
    let env = Env::of(ui);
    let sets: Vec<Label> = active(sets, &filters.sets).into_iter().map(|set| env.view().resolve(&set.label)).collect();
    let others = filters.similar.is_some().then(|| FontFilters { similar: None, ..filters.clone() });
    let filtering = filtering_label(others.as_ref().unwrap_or(filters), &sets, words);
    let label = match (filters.similar.as_deref(), filtering) {
        (Some(family), None) => Some(Label::from(words.similar_view.fill(&[("family", family)]))),
        (Some(family), Some(filtering)) => {
            Some(Label::from(words.similar_view_filtering.fill(&[("family", family), ("filtering", filtering.as_str())])))
        }
        (None, filtering) => filtering,
    };
    Row::new().fill_width().least_height(LeastHeight::Points(line)).show(ui, |ui, _| {
        let Some(label) = label.clone() else { return };
        match width {
            Some(width) => {
                Stack::new().sizing(Sizing::RoleWidthAtMost(LeastWidth::Points(width.floor() as u16))).show(ui, |ui, _| {
                    Text::new(label.clone()).elide(Elide::End).show(ui);
                });
            }
            None => {
                Text::new(label).elide(Elide::End).show(ui);
            }
        }
    });
}

/// Class first, then toggles in icon order, the optional host axes, then the Appearance properties. Hidden classes
/// still filter.
fn filtering_label(filters: &FontFilters, sets: &[Label], words: &FontPickerWords) -> Option<Label> {
    let mut labels = Vec::new();
    if let Some(class) = filters.class {
        labels.push(class_label(class, words));
    }
    if filters.variable {
        labels.push(words.filtering_variable.clone());
    }
    if filters.favorites {
        labels.push(words.filtering_favorites.clone());
    }
    if filters.similar.is_some() {
        labels.push(words.filtering_similar.clone());
    }
    if let Some(script) = filters.script {
        labels.push(script_label(script, words));
    }
    if let Some(preset) = filters.indic_preset {
        labels.push(indic_preset_label(preset, words));
    }
    labels.extend_from_slice(sets);
    labels.extend(property_labels(&filters.properties, words));
    if labels.is_empty() {
        None
    } else {
        let list = labels.iter().map(Label::as_str).collect::<Vec<_>>().join(", ");
        Some(Label::from(words.filtering.fill(&[("filters", list.as_str())])))
    }
}

/// The classes as a collection source: All Classes (key 0), then each class (its position in `FontClass::ALL` plus one).
struct Classes<'a>(&'a [Label]);

impl DisplayOrder<u8> for Classes<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> u8 {
        at as u8
    }

    fn index_of(&self, key: &u8) -> Option<usize> {
        (usize::from(*key) < self.0.len()).then_some(usize::from(*key))
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0[at].as_str()))
    }
}

impl ItemSource<u8> for Classes<'_> {}

/// The class column: All Classes and the eight classes as a list of options, the chosen one selected.
fn class_column(ui: &mut egui::Ui, filters: &mut FontFilters, words: &FontPickerWords) -> egui::Rect {
    let chosen = filters.class.and_then(|c| FontClass::ALL.iter().position(|a| *a == c)).map_or(0u8, |i| i as u8 + 1);
    let labels: Vec<Label> =
        std::iter::once(words.all_classes.clone()).chain(FontClass::ALL.into_iter().map(|class| class_label(class, words))).collect();
    let mut selection = Selection::single(chosen);
    let shown = List::<u8>::options(words.classes.clone())
        .selection(Bind::bound(&mut selection))
        .show_items(ui, &Classes(&labels), &mut |key, _| ListRow::new(labels[usize::from(*key)].clone()).option().check(*key == chosen));
    let picked = selection.items.first().copied().unwrap_or(chosen);
    filters.class = usize::from(picked).checked_sub(1).and_then(|i| FontClass::ALL.get(i).copied());
    shown.response.rect
}

/// The sizes the preview size row offers; a larger size the host sets (Extra Large, Huge) shows as the last of them.
const PREVIEW_SIZES: [FontPreviewSize; 3] = [FontPreviewSize::Small, FontPreviewSize::Medium, FontPreviewSize::Large];

fn script_label(script: FontScript, words: &FontPickerWords) -> Label {
    match script {
        FontScript::Latin => words.script_latin.clone(),
        FontScript::EastAsian => words.script_east_asian.clone(),
        FontScript::Japanese => words.script_japanese.clone(),
        FontScript::Thai => words.script_thai.clone(),
        FontScript::Devanagari => words.script_devanagari.clone(),
        FontScript::Bengali => words.script_bengali.clone(),
        FontScript::Gurmukhi => words.script_gurmukhi.clone(),
        FontScript::Gujarati => words.script_gujarati.clone(),
        FontScript::Odia => words.script_odia.clone(),
        FontScript::Tamil => words.script_tamil.clone(),
        FontScript::Telugu => words.script_telugu.clone(),
        FontScript::Kannada => words.script_kannada.clone(),
        FontScript::Malayalam => words.script_malayalam.clone(),
    }
}

fn indic_preset_label(preset: IndicFontPreset, words: &FontPickerWords) -> Label {
    match preset {
        IndicFontPreset::NotoSansDevanagari => words.indic_noto_sans_devanagari.clone(),
        IndicFontPreset::NotoSerifDevanagari => words.indic_noto_serif_devanagari.clone(),
        IndicFontPreset::NotoSansGujarati => words.indic_noto_sans_gujarati.clone(),
        IndicFontPreset::NotoSerifGujarati => words.indic_noto_serif_gujarati.clone(),
        IndicFontPreset::NotoSansSouthIndian => words.indic_noto_sans_south_indian.clone(),
        IndicFontPreset::NotoSerifSouthIndian => words.indic_noto_serif_south_indian.clone(),
    }
}

fn indic_preset_select(ui: &mut egui::Ui, filters: &mut FontFilters, words: &FontPickerWords) {
    let entries: Vec<Entry<Option<IndicFontPreset>>> = std::iter::once(Entry::new(None, words.no_indic_preset.clone()))
        .chain(IndicFontPreset::ALL.into_iter().map(|preset| Entry::new(Some(preset), indic_preset_label(preset, words))))
        .collect();
    Select::new(words.indic_fonts.clone(), Bind::bound(&mut filters.indic_preset), &entries).show(ui);
}

/// A chip of an exclusive choice: on while `slot` holds `value`. A click sets `value`, or `off` when it was on.
fn choice_chip<T: PartialEq>(ui: &mut egui::Ui, label: Label, slot: &mut T, value: T, off: T) {
    let held = *slot == value;
    let mut on = held;
    ToggleButton::new(label, Bind::bound(&mut on)).show(ui);
    if on != held {
        *slot = if on { value } else { off };
    }
}

/// The chip of a host set: on while its key is in `keys` and the set is enabled.
fn set_chip(ui: &mut egui::Ui, set: &FamilySet<'_>, keys: &mut Vec<String>) {
    let held = set.enabled && keys.iter().any(|key| key == set.key);
    let mut on = held;
    ToggleButton::new(set.label.clone(), Bind::bound(&mut on)).enabled(set.enabled).show(ui);
    if on != held {
        keys.retain(|key| key != set.key);
        if on {
            keys.push(set.key.to_owned());
        }
    }
}

/// How many sets a menu lists before its list has a search field.
const SEARCHED_SETS: usize = 12;

/// The menus the sets name ([`FamilySet::menu`]), each once, in the order of their first sets.
fn set_menus<'s>(sets: &'s [FamilySet<'_>]) -> Vec<&'s Label> {
    let mut menus: Vec<&Label> = Vec::new();
    for menu in sets.iter().filter_map(|set| set.menu.as_ref()) {
        if menus.iter().all(|other| other.as_str() != menu.as_str()) {
            menus.push(menu);
        }
    }
    menus
}

/// The host's family sets, with the colors their swatches show ([`FontPickerStyle::series`]).
#[derive(Clone, Copy)]
struct HostSets<'a> {
    sets: &'a [FamilySet<'a>],
    series: &'a [Srgba],
}

/// The dropdowns of the sets with a menu, one row: each menu's name, then Any and its sets.
fn set_menu_row(ui: &mut egui::Ui, host: HostSets<'_>, keys: &mut Vec<String>, words: &FontPickerWords) {
    let menus = set_menus(host.sets);
    if menus.is_empty() {
        return;
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        for menu in &menus {
            set_menu(ui, menu, host, keys, words);
        }
    });
}

/// The dropdown named `menu`: Any, then its sets under their section headings, each with the swatch of its color. A
/// pick, also one of the entry it shows, turns the menu's other sets off, those it does not show as on included.
fn set_menu(ui: &mut egui::Ui, menu: &Label, host: HostSets<'_>, keys: &mut Vec<String>, words: &FontPickerWords) {
    let listed: Vec<&FamilySet<'_>> = host.sets.iter().filter(|set| set.menu_name() == Some(menu.as_str())).collect();
    let mut entries: Vec<Entry<Option<String>>> = Vec::with_capacity(listed.len() + 1);
    entries.push(Entry::new(None, words.any_property.clone()));
    let mut section: Option<&Label> = None;
    for set in &listed {
        if set.section.as_ref().map(Label::as_str) != section.map(Label::as_str) {
            section = set.section.as_ref();
            entries.push(section.map_or_else(Entry::separator, |section| Entry::heading(section.clone())));
        }
        let mut entry = Entry::new(Some(set.key.to_owned()), set.label.clone()).key(set.key).enabled(set.enabled);
        if let Some(color) = set.series.and_then(|index| host.series.iter().cycle().nth(usize::from(index))) {
            entry = entry.swatch(*color);
        }
        if let Some(hint) = set.hint.as_ref().filter(|_| !set.enabled) {
            entry = entry.disabled_reason(hint.clone());
        }
        entries.push(entry);
    }
    let shown = active(host.sets, keys).into_iter().find(|set| set.menu_name() == Some(menu.as_str())).map(|set| set.key.to_owned());
    let mut picked = None;
    Row::new().show(ui, |ui, _| {
        Text::new(menu.clone()).show(ui);
        // The quiet box fits the pick up to a field's length, so a long name does not widen the menu.
        let select = Select::new(menu.clone(), Bind::given(shown.clone()), &entries).look(SelectLook::Quiet);
        let edit = if listed.len() > SEARCHED_SETS { select.searchable() } else { select }.show(ui);
        picked = edit.events.committed().cloned();
    });
    // The arrow keys and the wheel only preview an entry; Escape keeps the sets as they were.
    if let Some(chosen) = picked {
        keys.retain(|key| !listed.iter().any(|set| key == set.key));
        keys.extend(chosen);
    }
}

/// The Sample Text dropdown over the host's `texts`, showing `chosen`; a pick writes its key to `key`.
fn sample_text_select(
    ui: &mut egui::Ui,
    texts: &[SampleText<'_>],
    chosen: Option<&SampleText<'_>>,
    key: &mut Option<String>,
    words: &FontPickerWords,
) {
    let Some(chosen) = chosen else { return };
    let entries: Vec<Entry<Option<String>>> = texts.iter().map(|text| Entry::new(Some(text.key.to_owned()), text.label.clone())).collect();
    // Show the fallback when the stored key is absent or unavailable, without replacing it on open.
    // Binding the actual key also commits an explicit pick of that fallback.
    Select::new(words.sample_text.clone(), Bind::bound(key), &entries).unlisted_label(chosen.label.clone()).show(ui);
}

/// One Appearance choice: its name, then a dropdown of Any and each of `choices` named by it. Any clears `slot`.
fn property_select<T: Copy + PartialEq>(ui: &mut egui::Ui, name: &Label, any: &Label, slot: &mut Option<T>, choices: &[(T, &Label)]) {
    let before = slot.and_then(|value| choices.iter().position(|(choice, _)| *choice == value)).map_or(0u8, |at| at as u8 + 1);
    let entries: Vec<Entry<u8>> = std::iter::once(Entry::new(0u8, any.clone()))
        .chain(choices.iter().enumerate().map(|(at, (_, label))| Entry::new(at as u8 + 1, (*label).clone())))
        .collect();
    let mut chosen = before;
    Row::new().show(ui, |ui, _| {
        Text::new(name.clone()).show(ui);
        Select::new(name.clone(), Bind::bound(&mut chosen), &entries).sizing(Sizing::Content).show(ui);
    });
    if chosen != before {
        *slot = usize::from(chosen).checked_sub(1).and_then(|at| choices.get(at)).map(|(choice, _)| *choice);
    }
}

/// Each Appearance property's choices, named as its dropdown names them.
struct PropertyChoices<'w> {
    weights: [(Grade, &'w Label); 3],
    widths: [(Grade, &'w Label); 3],
    levels: [(Grade, &'w Label); 3],
    cases: [(FontCase, &'w Label); 2],
    figures: [(FontFigures, &'w Label); 2],
}

impl<'w> PropertyChoices<'w> {
    fn new(words: &'w FontPickerWords) -> Self {
        PropertyChoices {
            weights: [(Grade::Low, &words.weight_light), (Grade::Medium, &words.weight_regular), (Grade::High, &words.weight_heavy)],
            widths: [(Grade::Low, &words.width_narrow), (Grade::Medium, &words.width_normal), (Grade::High, &words.width_wide)],
            levels: [(Grade::Low, &words.grade_low), (Grade::Medium, &words.grade_medium), (Grade::High, &words.grade_high)],
            cases: [(FontCase::Standard, &words.case_standard), (FontCase::CapsOnly, &words.case_caps_only)],
            figures: [(FontFigures::Lining, &words.figures_lining), (FontFigures::Oldstyle, &words.figures_oldstyle)],
        }
    }
}

/// The chosen Appearance properties, in the Appearance row's order, each as its name and its chosen value.
fn property_labels(properties: &FontProperties, words: &FontPickerWords) -> Vec<Label> {
    fn chosen<T: Copy + PartialEq>(name: &Label, slot: Option<T>, choices: &[(T, &Label)], words: &FontPickerWords) -> Option<Label> {
        let value = choices.iter().find(|(choice, _)| Some(*choice) == slot)?.1;
        Some(Label::from(words.filtering_property.fill(&[("property", name.as_str()), ("value", value.as_str())])))
    }
    let choices = PropertyChoices::new(words);
    [
        chosen(&words.weight, properties.weight, &choices.weights, words),
        chosen(&words.width, properties.width, &choices.widths, words),
        chosen(&words.height, properties.height, &choices.levels, words),
        chosen(&words.contrast, properties.contrast, &choices.levels, words),
        chosen(&words.case, properties.case, &choices.cases, words),
        chosen(&words.figures, properties.figures, &choices.figures, words),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The Appearance row: its heading when `heading`, then a dropdown each for weight, width, height, contrast, case
/// and figures.
fn property_rows(ui: &mut egui::Ui, properties: &mut FontProperties, heading: bool, words: &FontPickerWords) {
    let choices = PropertyChoices::new(words);
    let any = &words.any_property;
    Row::new().wrap(true).show(ui, |ui, _| {
        if heading {
            Text::new(words.appearance.clone()).show(ui);
        }
        property_select(ui, &words.weight, any, &mut properties.weight, &choices.weights);
        property_select(ui, &words.width, any, &mut properties.width, &choices.widths);
        property_select(ui, &words.height, any, &mut properties.height, &choices.levels);
        property_select(ui, &words.contrast, any, &mut properties.contrast, &choices.levels);
        property_select(ui, &words.case, any, &mut properties.case, &choices.cases);
        property_select(ui, &words.figures, any, &mut properties.figures, &choices.figures);
    });
}

/// What the preview area of the `Chips` filters offers and writes: the preview size, and the host's sample texts with
/// the chosen one and the key a pick writes.
struct PreviewChoices<'s, 'a> {
    size: &'s mut Option<FontPreviewSize>,
    texts: &'s [SampleText<'a>],
    chosen: Option<&'s SampleText<'a>>,
    key: &'s mut Option<String>,
}

/// The `Chips` filter area: the script row; Favorites, the host sets, Any Kind and the classes; the dropdowns of the
/// host sets with a menu; Font Technology, Variable and, when `properties` is given, the Appearance chip, which opens
/// the property dropdowns under it and, turned off, clears them; and a line, at least `line` points high, with the
/// similar chip while Show Similar Fonts is on.
fn filter_chips(
    ui: &mut egui::Ui,
    filters: &mut FontFilters,
    host: HostSets<'_>,
    scripts: &[FontScript],
    mut properties: Option<&mut bool>,
    (words, line): (&FontPickerWords, f32),
) {
    Stack::new().show(ui, |ui, _| {
        if !scripts.is_empty() {
            Row::new().wrap(true).show(ui, |ui, _| {
                choice_chip(ui, words.all_scripts.clone(), &mut filters.script, None, None);
                for script in scripts {
                    choice_chip(ui, script_label(*script, words), &mut filters.script, Some(*script), None);
                }
            });
        }
        Row::new().wrap(true).show(ui, |ui, _| {
            ToggleButton::new(words.favorites.clone(), Bind::bound(&mut filters.favorites)).show(ui);
            for set in host.sets.iter().filter(|set| set.menu.is_none()) {
                set_chip(ui, set, &mut filters.sets);
            }
            choice_chip(ui, words.any_kind.clone(), &mut filters.class, None, None);
            for class in FontClass::ALL {
                choice_chip(ui, class_label(class, words), &mut filters.class, Some(class), None);
            }
        });
        for hint in host.sets.iter().filter(|set| !set.enabled && set.menu.is_none()).filter_map(|set| set.hint.as_ref()) {
            Text::new(hint.clone()).show(ui);
        }
        set_menu_row(ui, host, &mut filters.sets, words);
        let mut open = properties.as_deref_mut().map(|open| (*open || filters.properties.any(), open));
        Row::new().wrap(true).show(ui, |ui, _| {
            Text::new(words.font_technology.clone()).show(ui);
            ToggleButton::new(words.variable.clone(), Bind::bound(&mut filters.variable)).show(ui);
            indic_preset_select(ui, filters, words);
            if let Some((shown, _)) = open.as_mut() {
                ToggleButton::new(words.appearance.clone(), Bind::bound(shown)).show(ui);
            }
        });
        if let Some((shown, kept)) = open {
            if shown {
                property_rows(ui, &mut filters.properties, false, words);
            } else {
                filters.properties = FontProperties::default();
            }
            *kept = shown;
        }
        // The chip's line stays while it is off, so the list below does not move when a row's Show Similar turns it on.
        Row::new().fill_width().least_height(LeastHeight::Points(line)).show(ui, |ui, _| {
            let Some(reference) = filters.similar.clone() else { return };
            Text::new(Label::from(words.similar_to.fill(&[("family", reference.as_str())]))).elide(Elide::End).show(ui);
            let clear = IconButton::new(IconId::new("close")).label(words.clear_similar.clone()).show(ui);
            if clicked(&clear) {
                filters.similar = None;
            }
        });
    });
}

/// The filter area of a bound list: the `Chips` filters, or the filter bar with the dropdowns of the host sets with a
/// menu under it and, when `properties` is given, the property rows. `line` is the height of the line each keeps for
/// what only an active filter shows.
fn filter_area(
    ui: &mut egui::Ui,
    filters: &mut FontFilters,
    chips: bool,
    (host, scripts): (HostSets<'_>, &[FontScript]),
    properties: Option<&mut bool>,
    (hide_classes, family): (&mut bool, &str),
    (words, line, width): (&FontPickerWords, f32, Option<f32>),
) {
    if chips {
        filter_chips(ui, filters, host, scripts, properties, (words, line));
    } else {
        filter_bar(ui, filters, hide_classes, family, scripts, words);
        set_menu_row(ui, host, &mut filters.sets, words);
        if properties.is_some() {
            property_rows(ui, &mut filters.properties, true, words);
        }
        summary_line(ui, filters, host.sets, (words, line, width));
    }
}

/// The size the list asks for: its columns' widths, and the rows it holds before the query and the filters narrow it.
/// The list's place in the menu takes this size whatever is left in the list, so the menu keeps its edges and the class
/// column stays under the pointer.
#[derive(Clone, Copy)]
struct ListSize {
    /// The star column's width; 0 in the plain list.
    star: f32,
    /// The name column's width where there is room.
    name: f32,
    /// The least the name column narrows to.
    least_name: f32,
    /// The sample column's width where there is room; 0 without samples.
    sample: f32,
    /// The least the sample column narrows to ([`LEAST_SAMPLE_WIDTH`]).
    least_sample: f32,
    /// How many rows the list holds with nothing typed and no filter on.
    entries: usize,
}

/// The list's columns in the room the menu leaves it.
struct ListPlace {
    width: f32,
    /// The name column's width.
    name: f32,
    /// The sample column's width; 0 without samples and where they have no room.
    sample: f32,
}

impl ListPlace {
    /// The place with its name column `by` points wider.
    fn widened(self, by: f32) -> ListPlace {
        ListPlace { width: self.width + by, name: self.name + by, sample: self.sample }
    }

    /// Use extra room the user gave the menu for both names and samples.
    fn fill(self, room: f32) -> ListPlace {
        let extra = (room - self.width).max(0.0);
        let sample = if self.sample > 0.0 { extra / 2.0 } else { 0.0 };
        ListPlace { width: self.width + extra, name: self.name + extra - sample, sample: self.sample + sample }
    }
}

impl ListSize {
    fn new(style: &FontPickerStyle, plain: bool, sample: Sample, entries: usize) -> ListSize {
        ListSize {
            star: if plain { 0.0 } else { style.star_column },
            name: style.name_column,
            least_name: style.least_name_column,
            sample: sample.points * SAMPLE_WIDTH,
            least_sample: sample.points * LEAST_SAMPLE_WIDTH,
            entries,
        }
    }

    /// The columns in `room` points, narrowed to fit, the name before the sample. Their least widths may take up to
    /// `beyond` points more, which widens the menu. Where that does not hold the least of both, there is no sample
    /// column, and the name narrows to what is left.
    fn within(&self, room: f32, beyond: f32) -> ListPlace {
        let across = room - self.star;
        let most = (across + beyond).max(0.0);
        let samples = self.least_name + self.least_sample <= most;
        let (sample, least_sample) = if samples { (self.sample, self.least_sample) } else { (0.0, 0.0) };
        let name = self.name.min(across - sample).max(self.least_name).min(most);
        let sample = sample.min(across - name).max(least_sample);
        ListPlace { width: self.star + name + sample, name, sample }
    }

    /// The size with the name column `by` points wider where there is room: the list takes the room of the hidden class
    /// column, so it fills the menu the class column left. `keep` widens its least width as well, for a menu that takes
    /// its width from its columns: where the least widths and the class column went past the menu's share of the window,
    /// the list goes as far without the class column. A menu the user sizes may still narrow to the least of the names.
    fn wider(self, by: f32, keep: bool) -> ListSize {
        let by = by.max(0.0);
        ListSize { name: self.name + by, least_name: self.least_name + if keep { by } else { 0.0 }, ..self }
    }

    /// The height of as many whole rows, each `row` points high, as the list holds unfiltered, up to what fits in `room`
    /// points.
    fn height(&self, room: f32, row: f32) -> f32 {
        // The half point keeps the last row when the room is the height of these very rows.
        let fit = ((room + 0.5) / row).floor().max(1.0);
        (self.entries.max(LEAST_ROWS) as f32).min(fit) * row
    }

    /// The list's height beside something `beside` points high: [`ListSize::height`], and where that stops short of it,
    /// a cut row fills the rest as far as the list has rows, so no empty strip stays while more fonts follow. A style
    /// search can list more rows, `listed`, than the unfiltered list.
    fn height_beside(&self, room: f32, row: f32, beside: f32, listed: usize) -> f32 {
        self.height(room, row).max(beside.min(room).min(self.entries.max(listed) as f32 * row))
    }
}

/// How many rows the list holds with nothing typed and no filter on, each heading and gap counted as a row: the length
/// [`slots`] has for the unfiltered list. These are the host groups with rows, the recents among the families below, the
/// families of the language's group (`language`'s) whose script reads are held so far, the gap after the emoji section,
/// the listed families, each served family the catalog lacks, the `Plain` list's action rows, and the style rows of the
/// families opened in it, shown or not.
fn unfiltered_rows(
    picker: &FontPicker<'_>,
    infos: &FamilyInfos,
    settings: Option<&FontPickerSettings>,
    language: &str,
    expanded: &[String],
) -> usize {
    let listed = picker.catalog.listed_families();
    let served: HashSet<&String> = picker.served.iter().filter(|family| !infos.families.contains_key(*family)).collect();
    let families = listed.len() + served.len();
    // A family the catalog holds but lists nowhere has no row, recent or opened.
    let recents =
        settings.map_or(0, |s| s.recent.iter().take(s.recent_limit).filter(|family| listed.contains(*family) || served.contains(*family)).count());
    let opens = |family: &&String| infos.families.get(*family).is_some_and(|info| info.styles > 1) && listed.contains(*family);
    let styles: usize = expanded.iter().filter(opens).map(|family| style_faces(picker.catalog, family).len()).sum();
    let groups = picker.host.iter().filter(|group| !group.rows.is_empty());
    let host: usize = groups.map(|group| group.rows.len() + usize::from(group.heading.is_some()) + 1).sum();
    // With no families, no gap follows the last host group and no heading stands over them.
    let host = host.saturating_sub(usize::from(families == 0));
    let plain = picker.kind == FontPickerKind::Plain;
    // The emoji section's gap follows it only where other families come after it.
    let emoji = if picker.emoji_section && !plain { listed.iter().filter(|family| emoji_family(family)).count() } else { 0 };
    let emoji_gap = usize::from(emoji > 0 && emoji < families);
    let headings = usize::from(recents > 0) + usize::from(plain && families > 0);
    let script = settings.filter(|s| s.language_fonts_first).and_then(|_| FontScript::of_language(language));
    let grouped = script.map_or(0, |script| infos.held_covering(listed.iter(), script));
    // The gap after the group, or in the `Plain` list the heading over it.
    let grouped = grouped + usize::from(grouped > 0);
    let actions = if plain { picker.actions.len() } else { 0 };
    host + recents + grouped + headings + emoji_gap + families + actions + styles
}

/// The menu's layer in a window of the size `window`: a dropdown whose share of the window is `kept_room` points higher
/// than a dropdown's, so the line the filter area keeps while no filter is on takes no room from the classes and the
/// list. With it comes the window's width beyond the menu's share, which content at its least width may take.
fn menu_overlay(window: egui::Vec2, kept_room: f32) -> (Overlay, f32) {
    let overlay = Overlay::dropdown().dismiss(Dismiss::new().focus_left(true));
    match overlay.fit {
        OverlayFit::ContentCapped(share) if window.y > 0.0 => {
            let fit = OverlayFit::ContentCapped(ViewportShare::new(share.x, (share.y + kept_room / window.y).min(1.0)));
            (overlay.fit(fit), window.x * (1.0 - share.x))
        }
        _ => (overlay, 0.0),
    }
}

/// A resizable picker keeps the ordinary dropdown's first-measurement cap. The cap limits the body,
/// so leave room for the padding which the overlay adds outside it. Later user sizes use the room.
fn picker_overlay(window: egui::Vec2, kept_room: f32, resizable: bool, minimum: egui::Vec2, pad: f32) -> (Overlay, f32, egui::Vec2) {
    let (overlay, beyond) = menu_overlay(window, kept_room);
    let cap = match overlay.fit {
        OverlayFit::ContentCapped(share) => egui::vec2(window.x * share.x, window.y * share.y),
        _ => window,
    };
    let body_cap = (cap - egui::Vec2::splat(pad)).max(egui::Vec2::ZERO);
    let overlay = if resizable {
        overlay
            .resizable(true)
            .resize_corners_only()
            .resize_from_start(true)
            .fit(OverlayFit::Resizable)
            .fit_saved_layer_size_to_room(true)
            .size_limits(SizeLimits::new(minimum.min(window), window))
    } else {
        overlay
    };
    (overlay, beyond, body_cap)
}

/// The list's columns: the star column outside the plain list, the name and, while samples show, the sample column, as
/// wide as `place` has them.
fn list_columns(plain: bool, samples: bool, place: &ListPlace, words: &FontPickerWords) -> Vec<ColumnSpec> {
    let mut columns = Vec::with_capacity(4);
    if !plain {
        columns.push(ColumnSpec::toggle(STAR, words.favorites.clone(), ToggleColumn::default()).icon(IconId::new("star")));
    }
    columns.push(ColumnSpec::new(NAME, words.list.clone(), ColumnWidth::Fixed(place.name)));
    if samples {
        columns.push(ColumnSpec::new(SAMPLE, words.sample.clone(), ColumnWidth::Fixed(place.sample)));
    }
    columns
}

/// Whether the `Chips` preview area shows: while samples show at a size.
fn previews_shown(size: Option<FontPreviewSize>) -> bool {
    size.is_some_and(|size| size != FontPreviewSize::None)
}

/// The `Chips` preview area, while samples show: the Font Preview Size row and the Sample Text dropdown when the host
/// offers sample texts. It shows whether or not the filters are bound.
fn preview_chips(ui: &mut egui::Ui, choices: PreviewChoices<'_, '_>, words: &FontPickerWords) {
    let PreviewChoices { size: preview, texts, chosen: sample, key } = choices;
    Stack::new().show(ui, |ui, _| {
        if let Some(size) = preview.as_mut().filter(|size| **size != FontPreviewSize::None) {
            let last = PREVIEW_SIZES.len() as u8 - 1;
            let before = PREVIEW_SIZES.iter().position(|s| s == size).map_or(last, |at| at as u8);
            let mut chosen = before;
            Text::new(words.preview_size.clone()).show(ui);
            RadioGroup::new(words.preview_size.clone(), Bind::bound(&mut chosen)).show(ui, |ui, _| {
                Row::new().wrap(true).show(ui, |ui, _| {
                    for (at, label) in [&words.preview_small, &words.preview_medium, &words.preview_large].into_iter().enumerate() {
                        Radio::new(at as u8).label(label.clone()).show(ui);
                    }
                });
            });
            if chosen != before
                && let Some(next) = PREVIEW_SIZES.get(usize::from(chosen))
            {
                *size = *next;
            }
            sample_text_select(ui, texts, sample, key, words);
        }
    });
}

/// The fixed controls above the scrollable families. The same layout is used when measuring a restored size.
struct PickerControls<'a> {
    plain: bool,
    chips: bool,
    properties: bool,
    host: HostSets<'a>,
    scripts: &'a [FontScript],
    words: &'a FontPickerWords,
    kept_line: f32,
    rows_width: Option<f32>,
    reference: &'a str,
    texts: &'a [SampleText<'a>],
    chosen: Option<&'a SampleText<'a>>,
}

impl PickerControls<'_> {
    fn show(
        &self,
        ui: &mut egui::Ui,
        filters: &mut Option<FontFilters>,
        hide_classes: &mut bool,
        properties_open: &mut bool,
        preview_size: &mut Option<FontPreviewSize>,
        sample_key: &mut Option<String>,
    ) {
        let has_filters = filters.is_some();
        if let Some(filters) = filters.as_mut() {
            let open = self.properties.then_some(properties_open);
            filter_area(
                ui,
                filters,
                self.chips,
                (self.host, self.scripts),
                open,
                (hide_classes, self.reference),
                (self.words, self.kept_line, self.rows_width),
            );
        }
        let previews = self.chips && !self.plain && previews_shown(*preview_size);
        if previews {
            let choices = PreviewChoices { size: preview_size, texts: self.texts, chosen: self.chosen, key: sample_key };
            preview_chips(ui, choices, self.words);
        }
        if has_filters || previews {
            Divider::horizontal().show(ui);
        }
    }

    /// Measure unseen controls at the remembered width, before a new picker restores it. The banner has a
    /// fixed height independent of its font, and the controls use copies so a sizing pass cannot edit the filters.
    fn restored_height(
        &self,
        ui: &mut OverlayUi<'_>,
        save: &SaveKey,
        widths: std::ops::RangeInclusive<f32>,
        pad: f32,
        banner: bool,
        state: (Option<FontFilters>, bool, bool, Option<FontPreviewSize>, Option<String>),
    ) -> Option<f32> {
        let (mut filters, mut hide_classes, mut properties_open, mut preview_size, mut sample_key) = state;
        let mut height = 0.0;
        ui.measure_remembered_body(save, widths, pad, |ui| {
            Stack::new().show(ui, |ui, _| {
                let top = ui.cursor().min.y;
                if banner {
                    FontPreviewBanner::new(self.words.sample.clone(), "", "", SampleFace::Missing, &mut None).open(false).show(ui);
                }
                self.show(ui, &mut filters, &mut hide_classes, &mut properties_open, &mut preview_size, &mut sample_key);
                height = (ui.cursor().min.y - top).max(0.0);
            });
        })?;
        Some(height)
    }
}

/// The sample of a family row: its text ([`row_text`]) in the regular face of `family` at `size.points`, in a
/// band `size.side` high, named "{shown}: {text}" as the font manager names its
/// samples, so the row keeps the family's name to itself; no face for a family the catalog lacks.
fn sample<'a>(
    at: &impl FacesCx,
    catalog: &'a Arc<Catalog>,
    infos: &'a FamilyInfos,
    family: &str,
    shown: &str,
    text: &str,
    size: Sample,
) -> FontSample<'a> {
    let text = row_text(at, catalog, infos, family, text, shown);
    let face =
        infos.families.get(family).map_or(SampleFace::Missing, |info| SampleFace::Face { catalog, owner: Owner::Installed, face: &info.regular });
    FontSample::new(format!("{shown}: {text}"), text, face, size.points).band(size.side)
}

/// The sample of a style row: what its family's row says ([`row_text`]) in the style's own `face`, sized as the family
/// row's sample and named "{shown} {style}: {text}".
fn style_sample<'a>(
    at: &impl FacesCx,
    catalog: &'a Arc<Catalog>,
    infos: &'a FamilyInfos,
    (family, shown, style): (&str, &str, &str),
    face: &'a FaceInfo,
    text: &str,
    size: Sample,
) -> FontSample<'a> {
    let text = row_text(at, catalog, infos, family, text, shown);
    let face = SampleFace::Face { catalog, owner: Owner::Installed, face };
    FontSample::new(format!("{shown} {style}: {text}"), text, face, size.points).band(size.side)
}

/// What `family`'s sample says ([`FamilyInfos::sample_text`]), chosen from what its regular face draws once the face is
/// ready; `text` while it loads, when the sample shows nothing yet.
fn row_text(at: &impl FacesCx, catalog: &Arc<Catalog>, infos: &FamilyInfos, family: &str, text: &str, shown: &str) -> String {
    let Some(info) = infos.families.get(family) else { return text.to_owned() };
    infos
        .sample_text(family, text, || faces::chosen(at, catalog, Owner::Installed, &info.regular, (text, shown), sample_choice(text, shown)))
        .unwrap_or_else(|| text.to_owned())
}

/// The line of a host row: a face with its name as the sample in its own face, an action, or a notice that takes no
/// activation. A face row lays out in the list's columns as a family row does. `(checked, selected, on_white)`: the row is
/// the current font, the list shows the row selected in this pass (its sample in the selected row's ink), and samples
/// are drawn in black on white paper (`FontPickerSettings::samples_on_white`), as the family rows' are.
fn host_line<'r>(
    row: &'r HostFontRow,
    (checked, selected, on_white): (bool, bool, bool),
    cells: &[(ColumnKey, egui::Rect)],
    size: ThumbSize,
    sample: Sample,
) -> ListRow<'r> {
    match &row.kind {
        HostFontKind::Notice => ListRow::new(row.name.clone()).depth(0).enabled(false),
        HostFontKind::Action => ListRow::new(row.name.clone()).option().depth(0),
        HostFontKind::Face(face) => {
            let line = ListRow::new(row.name.clone()).cells(cells).option().depth(0).check(checked);
            match face.as_ref().filter(|_| size != ThumbSize::None) {
                Some(font) => {
                    let text = row.name.as_str();
                    let sample = FontSample::new(format!("{text}: {text}"), text, SampleFace::Font(font), sample.points)
                        .band(sample.side)
                        .on_white(on_white)
                        .chosen(selected);
                    line.cell_field(SAMPLE, sample, |_| {})
                }
                None => line,
            }
        }
    }
}

/// The name the banner shows for `family`: its row's shown name when the list holds one, else its name in the
/// interface language, else the family key.
fn banner_shown_name(slots: &[Slot], infos: &FamilyInfos, family: &str, language: &str, settings: Option<&FontPickerSettings>) -> String {
    let row = slots.iter().find_map(|slot| match slot {
        Slot::Family { row, .. } if row.family == family => Some(row.shown.clone()),
        _ => None,
    });
    row.or_else(|| {
        let english = settings.is_some_and(|s| s.names_in_english);
        infos.families.get(family).map(|info| shown_name(info, family, &NameLanguage::new(language), english))
    })
    .unwrap_or_else(|| family.to_owned())
}

/// Reports `family` as rested once per open list: the host fetches a served family on it.
fn rest<'a>(picker: &mut FontPicker<'a>, cx: &mut Cx<'_, FontPicker<'a>>, family: &str) {
    let typing = cx.memory::<Typing>();
    if !typing.rested.contains(family) {
        typing.rested.insert(family.to_owned());
        picker.rested = Some(family.to_owned());
    }
}

impl SearchLead {
    /// The lead of the search whose rows have `stamp`; other rows start over.
    fn of(typing: &Typing, stamp: u64) -> Self {
        let (of, lead) = typing.search_lead;
        if of == stamp { lead } else { Self::First }
    }

    /// Reads the moves the list `id` gets in this pass, ahead of the list: a lead on the only row stays where it is and
    /// reports no move. True when the first move enters the results: the first one is highlighted before any key, so the
    /// first Down selects that row instead of the one after it.
    fn step(&mut self, ctx: &egui::Context, id: egui::Id) -> bool {
        let mut enters = false;
        // A slow pass can hold several keys, and the list acts on each. The intents are a copy: the list still gets them.
        let mut intents = intents_of(ctx, Some(id), false);
        while let Some((step, _)) = intents.take_move() {
            enters |= *self == Self::First && step == NavMove::Down;
            if matches!(step, NavMove::Up | NavMove::Down) {
                *self = Self::Arrows;
            } else if *self == Self::First {
                *self = Self::Moved;
            }
        }
        enters
    }

    /// Keeps the lead of the rows with `stamp` for the next pass: a list that is no longer `open` starts over. With no
    /// rows the list is not shown and keeps its highlight for when they come back, so what moved it is kept too.
    fn keep(self, typing: &mut Typing, stamp: u64, open: bool, has_rows: bool) {
        if has_rows {
            typing.search_lead = (stamp, if open { self } else { Self::First });
        }
    }

    /// The list's lead moved.
    fn moved_by(&mut self, by: LeadSource) {
        if by == LeadSource::Pointer && *self == Self::First {
            *self = Self::Moved;
        }
    }
}

/// The first row that can be picked of the results `searched` stands for, once for each search: it is highlighted, so
/// it shows wherever the list was scrolled to, and after that the results stay where the user scrolls them. `shown`
/// keeps the results this was done for, also while a typo lists no rows: the list then keeps its highlight. A reveal also
/// moves the highlight, and the list applies it after the pass's keys, so when `moved_off` says those keys take the
/// highlight off the first row, the results count as shown and nothing is revealed: the list has scrolled to the row
/// the keys reached.
fn new_results_top(slots: &[Slot], searched: Option<u64>, shown: &mut Option<u64>, moved_off: impl FnOnce() -> bool) -> Option<SlotKey> {
    if searched.is_none() || searched == *shown {
        *shown = searched;
        return None;
    }
    // A notice is text the list's highlight never takes, and a reveal would put the highlight on it.
    let first = slots.iter().find(|slot| {
        !matches!(slot, Slot::Gap(_) | Slot::Heading(_) | Slot::HostHeading { .. })
            && !matches!(slot, Slot::Host { row, .. } if matches!(row.kind, HostFontKind::Notice))
    })?;
    *shown = searched;
    if moved_off() { None } else { Some(first.key()) }
}

/// The moves the list `id` finds waiting in this pass, in order. They are a copy: the list still gets them.
fn waiting_moves(ctx: &egui::Context, id: egui::Id) -> Vec<NavMove> {
    let mut intents = intents_of(ctx, Some(id), false);
    std::iter::from_fn(|| intents.take_move().map(|(step, _)| step)).collect()
}

/// Whether the list, with its highlight on the first row that can be picked, ends a pass that holds `moves` on another
/// row. `entering`: the first Down enters the results, so it leaves the highlight on the first row. A move that has
/// nowhere to go (Up on the first row, Down on the only row) leaves it where it is. A page key moves `page` rows.
fn leaves_first_row(source: &Slots<'_>, moves: &[NavMove], entering: bool, page: usize) -> bool {
    let rows: Vec<usize> = (0..source.len()).filter(|&at| source.enabled(at) && !source.is_section(at)).collect();
    let last = rows.len().saturating_sub(1);
    let (mut at, mut entering) = (0, entering);
    for step in moves {
        match step {
            NavMove::Down if entering => entering = false,
            NavMove::Down => at = (at + 1).min(last),
            NavMove::PageDown => at = (at + page).min(last),
            NavMove::Up => at = at.saturating_sub(1),
            NavMove::PageUp => at = at.saturating_sub(page),
            NavMove::Start => at = 0,
            NavMove::End => at = last,
            // An open family in the tree takes Forward to its first style; a style takes Back to its family.
            NavMove::Forward if rows.get(at).is_some_and(|&row| source.has_children(row) && source.open(row)) => at = (at + 1).min(last),
            NavMove::Back if rows.get(at).is_some_and(|&row| source.depth(row) > 0) => {
                at = rows[..at].iter().rposition(|&row| source.depth(row) == 0).unwrap_or(0);
            }
            _ => {}
        }
    }
    at != 0
}

/// The family list. When Down `enters_results` it starts from no lead, so it goes to the first row that can be picked.
fn family_list<'a>(name: impl Into<Label>, enters_results: bool, no_lead: &'a mut Option<SlotKey>) -> List<'a, SlotKey> {
    let list = List::options(name);
    if enters_results { list.keyboard_lead(Bind::bound(no_lead)) } else { list }
}

/// Shows `family` (in `style` for a style row) as the live preview, led by the pointer on the row `pointed` or by the keys;
/// the pass reports it when the family or the style changes.
fn show_preview<'a>(
    picker: &mut FontPicker<'a>,
    cx: &mut Cx<'_, FontPicker<'a>>,
    (family, style): (String, Option<String>),
    pointed: Option<SlotKey>,
) {
    let (ctx, owner) = (cx.stage().ctx().clone(), cx.base());
    let typing = cx.memory::<Typing>();
    typing.lead_row = pointed;
    typing.highlight = Some(family.clone());
    if typing.lead.as_ref() != Some(&family) || typing.lead_style != style {
        typing.lead = Some(family.clone());
        typing.lead_style = style.clone();
        typing.watch.arm(&ctx, owner);
        picker.preview = Preview::Shows(family);
        picker.preview_style = style;
    }
}

/// The family and style the lead on `slot` previews.
fn previewed(slot: &Slot) -> Option<(String, Option<String>)> {
    slot.pick().map(|(family, style)| (family.to_owned(), style.map(str::to_owned)))
}

/// Ends the live preview, if one runs; the pass reports the end.
pub(super) fn end_preview<'a>(picker: &mut FontPicker<'a>, cx: &mut Cx<'_, FontPicker<'a>>) {
    let typing = cx.memory::<Typing>();
    typing.lead_row = None;
    typing.rest_wait = None;
    typing.watch.disarm();
    typing.lead_style = None;
    if typing.lead.take().is_some() {
        picker.preview = Preview::Ended;
    }
}

/// Brings the live preview in line with the rows `slots` and the pointer. A preview the pointer proposed ends when the
/// pointer leaves the rows, and when the row it was on leaves the list, also where another row shows the same family (a
/// recent one among all families). The collection keeps its lead on the row, so the pointer coming back to that row
/// reports no move: the row under it proposes again. Nor does it report one when the pointer comes to its lead `lead_slot`
/// from a row that proposed under a still pointer, so the preview of that row ends there too. A preview the keys led ends
/// when no row shows its family (new results or a pending read left it out). The row under the pointer proposes in the pass
/// that ends a preview, and its family is reported as rested after the tooltip delay, also while the pointer stays still.
fn settle_preview<'a>(
    picker: &mut FontPicker<'a>,
    cx: &mut Cx<'_, FontPicker<'a>>,
    slots: &[Slot],
    over_rows: bool,
    under_pointer: Option<SlotKey>,
    lead_slot: Option<usize>,
) {
    let typing = cx.memory::<Typing>();
    let led = typing.lead.is_some();
    let on_lead = under_pointer.as_ref().filter(|row| lead_slot.and_then(|at| slots.get(at)).is_some_and(|slot| slot.matches_key(row)));
    let ends = match (&typing.lead_row, typing.lead.as_deref()) {
        (Some(row), _) => !over_rows || slot_of(slots, row).is_none() || on_lead.is_some_and(|lead| lead != row),
        (None, Some(family)) => !slots.iter().any(|slot| slot.pick() == Some((family, typing.lead_style.as_deref()))),
        (None, None) => false,
    };
    if ends {
        end_preview(picker, cx);
    }
    let under_pointer = under_pointer.filter(|_| over_rows);
    if (ends || !led)
        && let Some(row) = &under_pointer
        && let Some(shown) = slot_of(slots, row).and_then(previewed)
    {
        show_preview(picker, cx, shown, Some(row.clone()));
    }
    rest_preview(picker, cx, slots, under_pointer);
}

/// Reports the family that the pointer previews as rested once the pointer has been on its row for the tooltip delay. The
/// collection times only the row of its lead, and a search can put another row under a still pointer. Another row starts
/// the wait again, and so does the pointer leaving the row.
fn rest_preview<'a>(picker: &mut FontPicker<'a>, cx: &mut Cx<'_, FontPicker<'a>>, slots: &[Slot], under_pointer: Option<SlotKey>) {
    let ctx = cx.response.ctx.clone();
    let now = craft_ui::runtime::frame::clock(&ctx);
    let typing = cx.memory::<Typing>();
    let waited = typing.rest_wait.take();
    let Some(row) = under_pointer.filter(|row| typing.lead_row.as_ref() == Some(row)) else { return };
    let Some(family) = slot_of(slots, &row).and_then(Slot::family).filter(|family| !typing.rested.contains(*family)) else { return };
    let due = waited.filter(|(held, _)| *held == row).map_or(now + craft_ui::contract::tooltip::DELAY, |(_, due)| due);
    if now >= due {
        rest(picker, cx, family);
    } else {
        typing.rest_wait = Some((row, due));
        craft_ui::runtime::frame::request_repaint_after(&ctx, due - now);
    }
}

/// What the list shows when no rows are left: no favorites yet, no match for the filters, or no match for the query.
fn empty_message<'w>(words: &'w FontPickerWords, narrowing: &FontFilters, favorites_empty: bool) -> &'w str {
    if narrowing.favorites && favorites_empty {
        words.no_favorites.as_str()
    } else if narrowing.any() {
        words.no_match_filters.as_str()
    } else {
        words.no_match.as_str()
    }
}

/// Announces the loading line when the open list starts waiting on font information, and once it loads, `empty`, the
/// message the list shows for no rows, or that the list is ready. The two change away from focus, so each
/// change is announced once. A closed list announces nothing and forgets that it was loading.
fn announce_loading(cx: &mut Cx<'_, FontPicker<'_>>, words: &FontPickerWords, open: bool, loading: bool, empty: Option<&str>) {
    let was_loading = std::mem::replace(&mut cx.memory::<Typing>().loading, open && loading);
    if !open {
        return;
    }
    let text = match (was_loading, loading, empty) {
        (false, true, _) => words.information_loading.as_str(),
        (true, false, Some(message)) => message,
        (true, false, None) => words.list_ready.as_str(),
        _ => return,
    };
    craft_ui::contract::announce(&cx.response.ctx, text, craft_ui::contract::Politeness::Polite);
}

/// Saves the settings changed by the popup's stars and preview controls.
fn write_popup_settings<'a>(
    picker: &mut FontPicker<'a>,
    cx: &mut Cx<'_, FontPicker<'a>>,
    settings: Option<&FontPickerSettings>,
    stars: &[(String, bool)],
    preview_size: Option<FontPreviewSize>,
    sample_key: Option<String>,
) {
    if let Some(mut changed) = settings.cloned() {
        for (family, on) in stars {
            changed.set_favorite(family, *on);
        }
        if let Some(size) = preview_size {
            changed.preview = size;
        }
        let sample_changed = sample_key != changed.sample_text;
        changed.sample_text = sample_key;
        if Some(&changed) != settings {
            let label = if !stars.is_empty() {
                "Favorite font"
            } else if sample_changed {
                "Font sample text"
            } else {
                "Font preview size"
            };
            picker.write_settings(cx, changed, label);
        }
    }
}

/// The list popup: the host rows above, one option row per family, the current row selected, and the styles of the
/// open families under their rows. A pick comes back as `Activate` (Enter, Tab or a click), a family or style row the
/// lead moves to is reported as the preview, a style row with its style (the field's value and text stay), and a star
/// flips a favourite. A host face
/// or action row picked is reported as `host_picked` and proposes no family. Each pass reports only the events of its
/// own input.
pub(super) fn popup<'a>(picker: &mut FontPicker<'a>, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, FontPicker<'a>>) {
    let popup = cx.popup(POPUP);
    let words = cx.words::<FontPickerWords>();
    let (query, drafting, lead, highlight, expanded) = {
        let typing = cx.memory::<Typing>();
        (
            typing.draft.clone().unwrap_or_default(),
            typing.draft.is_some(),
            typing.lead.clone(),
            typing.highlight.clone(),
            Arc::clone(&typing.expanded),
        )
    };
    let mut hide_classes = cx.memory::<Typing>().hide_classes;
    let mut classes_room = cx.memory::<Typing>().classes_room;
    let mut rows_width = cx.memory::<Typing>().rows_width;
    let mut popup_floor = cx.memory::<Typing>().popup_floor;
    let mut properties_open = cx.memory::<Typing>().properties_open;
    let mut current_shown = cx.memory::<Typing>().current_shown;
    let mut list_height = cx.memory::<Typing>().list_height;
    let mut search_shown = cx.memory::<Typing>().search_shown;
    let mut unavailable = cx.memory::<Typing>().unavailable.clone();
    let family = cx.value().cloned().unwrap_or_default();
    let settings = picker.read_settings(cx);
    let plain = picker.kind == FontPickerKind::Plain;
    let bound_filters = picker.read_filters(cx);
    // The plain list hides the filter bar and class column while still applying filters bound by the host.
    let mut filters = bound_filters.clone().filter(|_| !plain);
    let actions = picker.actions;
    let has_filters = filters.is_some();
    let chips = picker.filter_layout == FilterLayout::Chips;
    let on_white = settings.as_ref().is_some_and(|s| s.samples_on_white);
    let mut preview_size = settings.as_ref().map(|s| s.preview);
    let (sets, scripts, properties) = (picker.sets, picker.scripts, picker.properties);
    let narrowing = bound_filters.unwrap_or_default();
    let catalog = picker.catalog;
    let infos = infos_of(&cx.response.ctx, cx.id, catalog);
    let language_code = ui_language(&cx.env);
    let (folder, collator) = (cx.env.folder(), cx.env.collator());
    let listing = Listing {
        query: &query,
        search_styles: !plain && picker.search_styles,
        settings: settings.as_ref(),
        filters: &narrowing,
        language: &language_code,
        served: picker.served,
        sets,
        emoji: picker.emoji_section && !plain,
    };
    let open = popup.is_open(cx);
    if !open {
        // The highlight belongs to one opening of the list.
        let typing = cx.memory::<Typing>();
        typing.highlight = None;
        typing.search_lead = (0, SearchLead::First);
        // Another picker can resize the same SaveKey while this one is closed.
        typing.popup_floor = None;
        popup_floor = None;
        (current_shown, list_height, search_shown) = (false, 0.0, None);
    }
    // A closed popup lists with the reads already held, so a bound property filter starts no reads for a list nobody
    // sees, and a fading popup keeps its rows.
    let language = Language { folder: &folder, collator: &collator };
    let (found, comparable, information_loading) =
        if open { ui_list(catalog, &infos, &listing, &language, cx) } else { closed_list(catalog, &infos, &listing, &language, cx) };
    let style_search = found.styles.is_some();
    let layout = Layout { sections: plain && query.trim().is_empty(), actions: actions.len(), script: FontScript::of_language(&language_code) };
    let shown_host = host_rows(picker.host, &query, &folder);
    // The sections at the top, the recents, the language's group and the emoji families, show when the list opens, unless
    // the current row lies further down.
    let has_recents = !plain && found.families.first().is_some_and(|row| listed_again(row) || row.emoji);
    // The `Toolbar` layout's similar view lists the ranked families only, with no styles to open between them. The
    // `Chips` layout and the plain list keep their tree.
    let similar_view = has_filters && !chips && narrowing.similar.is_some();
    let slots = slots(catalog, picker.host, &shown_host, found, if similar_view { &[] } else { expanded.as_slice() }, &layout);
    let favorites_empty = settings.as_ref().is_none_or(|s| s.favorites.is_empty());
    let empty_message = empty_message(&words, &narrowing, favorites_empty);
    announce_loading(cx, &words, open, information_loading, slots.is_empty().then_some(empty_message));
    let current = match picker.current_host.as_deref() {
        Some(key) => slots.iter().position(|slot| matches!(slot, Slot::Host { row, .. } if row.key == key)),
        None => slots.iter().position(|slot| matches!(slot, Slot::Family { row, .. } if row.family == family)),
    };
    let preview = settings.as_ref().map_or(FontPreviewSize::None, |s| s.preview);
    let (size, sample_size) = (preview.thumb(), cx.style.sample(preview));
    // Samples turned off in the settings take the format badges with them. A host that binds no settings keeps the badges,
    // and so does a list too narrow for its samples.
    let badges = !plain && settings.as_ref().is_none_or(|s| s.preview != FontPreviewSize::None);
    let list_size =
        ListSize::new(cx.style, plain, sample_size, unfiltered_rows(picker, &infos, settings.as_ref(), &language_code, expanded.as_slice()));
    let kept_line = cx.style.kept_line;
    // Rows are keyed, so the stamp names only what rebuilds the list: opening a family keeps the lead.
    let mut stamp = DefaultHasher::new();
    let narrowed_by =
        (narrowing.class, narrowing.favorites, narrowing.variable, &narrowing.similar, narrowing.script, narrowing.indic_preset, &narrowing.sets);
    (&query, style_search, narrowed_by, &narrowing.properties, on_white, chips).hash(&mut stamp);
    let stamp = stamp.finish();
    let mut search_lead = SearchLead::of(cx.memory::<Typing>(), stamp);
    // A lead whose family the rows no longer show draws no banner; the preview ends below.
    let banner_family = lead.filter(|lead| slots.iter().any(|slot| slot.family() == Some(lead.as_str()))).unwrap_or_else(|| family.clone());
    // Show Similar Fonts compares with the highlighted row: the one the pointer last hovered or the keys last reached
    // while the list is open, else the current font.
    let reference = highlight.filter(|row| slots.iter().any(|slot| slot.family() == Some(row.as_str()))).unwrap_or_else(|| family.clone());
    let texts = picker.sample_texts;
    let chosen = chosen_sample(texts, settings.as_ref());
    let mut sample_key = settings.as_ref().and_then(|s| s.sample_text.clone());
    // The chosen sample text, else the host's preview text.
    let host_text = chosen.map(|text| text.text).or(picker.preview_text);
    // The library picker always shows the banner, with the sample word when the host gives no text.
    let banner_text = host_text.or((!plain).then_some(words.sample.as_str()));
    // The rows show the sample word: the preview text shows in the banner only. A chosen sample text shows in both.
    let sample_text = chosen.map_or(words.sample.as_str(), |text| text.text);
    let name = words.list.clone();
    let mut stars: Vec<(String, bool)> = Vec::new();
    let mut over_rows = false;
    let mut under_pointer: Option<SlotKey> = None;
    let mut lead_slot: Option<usize> = None;
    let mut row_clicked = false;
    // The field's list keys go to the family list, not to the class column beside it.
    let families = cx.id.with("families");
    let enters_results = style_search && !slots.is_empty() && search_lead.step(&cx.response.ctx, families);
    let kept_room = if has_filters { kept_line + cx.style.row_gap } else { 0.0 };
    let window = cx.response.ctx.content_rect().size();
    let popup_size = picker.popup_size.clone();
    let resizable = popup_size.is_some();
    let pad = 2.0 * cx.style.popup_pad;
    let host = HostSets { sets, series: &cx.style.series };
    let controls =
        PickerControls { plain, chips, properties, host, scripts, words: &words, kept_line, rows_width, reference: &reference, texts, chosen };
    let base_minimum = egui::vec2(list_size.star + list_size.least_name + pad, sample_size.row * LEAST_ROWS as f32 + pad);
    let minimum = popup_floor.unwrap_or_else(|| {
        let restored = popup_size.as_ref().filter(|_| open).and_then(|save| {
            controls.restored_height(
                ui,
                save,
                base_minimum.x..=window.x,
                pad,
                banner_text.is_some(),
                (filters.clone(), hide_classes, properties_open, preview_size, sample_key.clone()),
            )
        });
        egui::vec2(base_minimum.x, base_minimum.y + restored.unwrap_or(0.0))
    });
    let (overlay, beyond, content_cap) = picker_overlay(window, kept_room, resizable, minimum, pad);
    let overlay = overlay.list(families);
    let faces_at = &*cx;
    let events = ui.show_remembered(popup, overlay, popup_size, |ui, _| {
        let sizing = ui.is_sizing_pass();
        if resizable && sizing {
            ui.set_max_width(ui.available_width().min(content_cap.x));
            ui.set_max_height(ui.available_height().min(content_cap.y));
        }
        let mut events = Vec::new();
        Stack::new().show(ui, |ui, _| {
            let stack_top = ui.cursor().min.y;
            if let Some(text) = banner_text {
                let shown_name = banner_shown_name(&slots, &infos, &banner_family, &language_code, settings.as_ref());
                let face = infos.families.get(&banner_family).map_or(SampleFace::Missing, |info| SampleFace::Face {
                    catalog,
                    owner: Owner::Installed,
                    face: &info.regular,
                });
                let label = words.preview_of.fill(&[("family", shown_name.as_str())]);
                // As in a row: the text, or the family's name or first glyphs when the face can't draw it.
                let shown_text = row_text(faces_at, catalog, &infos, &banner_family, text, &shown_name);
                FontPreviewBanner::new(label, &shown_name, &shown_text, face, &mut unavailable).on_white(on_white).open(open).show(ui);
            }
            controls.show(ui, &mut filters, &mut hide_classes, &mut properties_open, &mut preview_size, &mut sample_key);
            let fixed_height = (ui.cursor().min.y - stack_top).max(0.0);
            Row::new().show(ui, |ui, _| {
                // The similar view shows the column collapsed without writing the user's own `hide_classes`. Like any
                // filter it keeps the menu's rect: the list takes the room the column took when it last showed.
                let similar_collapse = !hide_classes && !chips && filters.as_ref().is_some_and(|filters| filters.similar.is_some());
                let before = ui.available_size();
                if let (Some(filters), false, false, false) = (filters.as_mut(), hide_classes, similar_collapse, chips) {
                    let column = class_column(ui, filters, &words);
                    classes_room = Some(egui::Vec2::new(before.x - ui.available_size().x, column.height()));
                }
                if similar_collapse && classes_room.is_none() {
                    // The view began before the column ever showed: measure it unseen, under the same height, so the
                    // list's room is the same as after the column has shown once. In the row the column also takes
                    // the item gap after it.
                    let mut measured = filters.clone().unwrap_or_default();
                    let took = measure_slot(ui, before.x, |unseen| {
                        unseen.set_max_height(before.y);
                        class_column(unseen, &mut measured, &words);
                    });
                    classes_room = Some(egui::Vec2::new(took.x + ui.spacing().item_spacing.x, took.y));
                }
                // A hidden class column leaves its room to the name column, so the list fills the menu's width.
                let list_size = if has_filters && hide_classes && !chips {
                    list_size.wider(classes_room.map_or(0.0, |room| room.x), !resizable || sizing)
                } else {
                    list_size
                };
                let room = ui.available_size();
                let kept = classes_room.filter(|_| similar_collapse).unwrap_or(egui::Vec2::ZERO);
                let place = if resizable && !sizing {
                    list_size.within(room.x - kept.x, 0.0).widened(kept.x).fill(room.x)
                } else {
                    list_size.within(room.x - kept.x, beyond).widened(kept.x)
                };
                let (size, sample_size) =
                    if place.sample > 0.0 { (size, sample_size) } else { (ThumbSize::None, faces_at.style.sample(FontPreviewSize::None)) };
                if resizable && !sizing {
                    let class_width = (before.x - room.x).max(0.0);
                    popup_floor = Some(egui::vec2(
                        class_width + list_size.star + list_size.least_name + pad,
                        fixed_height + sample_size.row * LEAST_ROWS as f32 + pad,
                    ));
                }
                let columns = list_columns(plain, size != ThumbSize::None, &place, &words);
                // A fitted remembered popup can clip its body before the layout's available room ends.
                // Give the list its actual visible height so keyboard scrolling uses the drawn viewport.
                let room_height = if resizable && !sizing { room.y.min((ui.clip_rect().bottom() - ui.cursor().min.y).max(0.0)) } else { room.y };
                // The class column beside the list can be higher than the whole rows that fit. Hiding it keeps the
                // menu's height.
                let column = classes_room.filter(|_| has_filters && !chips).map_or(0.0, |column| column.y.min(room_height));
                let beside = if resizable && !sizing { room_height } else { column };
                let height = list_size.height_beside(room_height, sample_size.row, beside, slots.len());
                // An opened list brings the current row into view until its height stands: the first passes can still
                // change it. A search ends that, so clearing the query later moves nothing.
                current_shown |= open && !query.trim().is_empty();
                let brings_current = open && !sizing && !current_shown;
                if brings_current {
                    current_shown = (height - list_height).abs() < 0.5;
                    list_height = height;
                    if !current_shown {
                        craft_ui::runtime::frame::request_repaint(ui.ctx());
                    }
                }
                let searched = (open && !query.trim().is_empty()).then_some(stamp);
                let moved_off = || {
                    let source = Slots { slots: &slots, style_search, row: sample_size.row, opens: !similar_view };
                    // The page the list's navigation takes: the whole rows that fit its height, less one.
                    let page = if sample_size.row > 0.0 { ((height / sample_size.row) as usize).saturating_sub(1).max(1) } else { 1 };
                    leaves_first_row(&source, &waiting_moves(ui.ctx(), families), enters_results, page)
                };
                let first_result = if sizing { None } else { new_results_top(&slots, searched, &mut search_shown, moved_off) };
                let revealed = current.filter(|_| brings_current).map(|at| slots[at].key()).or(first_result);
                let mut list = |ui: &mut egui::Ui| {
                    if information_loading {
                        Text::new(words.information_loading.clone()).show(ui);
                    }
                    if narrowing.similar.is_some() && !comparable {
                        Text::new(words.no_similar.clone()).show(ui);
                    }
                    if slots.is_empty() {
                        if information_loading {
                            return;
                        }
                        let message = Text::new(empty_message.to_owned());
                        let message = if narrowing.favorites && favorites_empty { message } else { message.italic() };
                        message.show(ui);
                        return;
                    }
                    let source = Slots { slots: &slots, style_search, row: sample_size.row, opens: !similar_view };
                    // The library list keeps the disclosure column on every row, so names stay put while a query
                    // narrows the list; the plain list and the similar view have no styles to open.
                    let leaves = if plain || similar_view { TreeLeaves::Compact } else { TreeLeaves::Aligned };
                    let selection =
                        current.filter(|_| query.trim().is_empty()).map_or_else(Selection::default, |at| Selection::single(slots[at].key()));
                    let mut no_lead: Option<SlotKey> = None;
                    let mut family_rows = family_list(name.clone(), enters_results, &mut no_lead);
                    if let Some(key) = revealed.clone() {
                        family_rows = family_rows.reveal(key);
                    }
                    // Rows past the list's height fill it to its foot, where a list as high as its rows ends on a whole one.
                    if slots.len() as f32 * sample_size.row > height.min(ui.available_height()) {
                        family_rows = family_rows.sizing(Sizing::Fill);
                    }
                    let rows = family_rows
                        .id(families)
                        .tree(!style_search)
                        .tree_leaves(leaves)
                        .columns(columns.clone())
                        .header(false)
                        .selection(Bind::given(selection))
                        .settled_lead(SettledLead::Silent)
                        .reset_scroll_on_open(has_recents)
                        .rows_stamp(stamp)
                        .show_items(ui, &source, &mut |_, item| match &slots[item.at] {
                            Slot::Gap(_) => ListRow::separator(),
                            Slot::HostHeading { name, .. } => ListRow::new(name.clone()).heading(),
                            Slot::Host { row, .. } => {
                                let marks = (current == Some(item.at), item.row.selected, on_white);
                                host_line(row, marks, item.cells(), size, sample_size)
                            }
                            Slot::Heading(Heading::Recent) => ListRow::new(words.recently_used.clone()).section_heading(),
                            Slot::Heading(Heading::Language(script)) => {
                                let name = words.language_fonts.fill(&[("script", script_label(*script, &words).as_str())]);
                                ListRow::new(Label::from(name)).section_heading()
                            }
                            Slot::Heading(Heading::All) => ListRow::new(words.all_fonts.clone()).section_heading(),
                            Slot::Action(at) => ListRow::new(actions[*at].clone()).option().depth(0),
                            Slot::Style { family, shown, caption, face } => {
                                let line = ListRow::new(caption.clone()).cells(item.cells()).in_label_column().option().check(false);
                                let line = if style_search { line } else { line.depth(1) };
                                if size == ThumbSize::None {
                                    return line;
                                }
                                let names = (family.as_str(), shown.as_str(), face.style.as_str());
                                let sample = style_sample(faces_at, catalog, &infos, names, face, sample_text, sample_size)
                                    .on_white(on_white)
                                    .chosen(item.row.selected);
                                line.cell_field(SAMPLE, sample, |_| {})
                            }
                            Slot::Family { row, open } => {
                                let line = ListRow::new(row.shown.clone()).cells(item.cells()).option().check(current == Some(item.at));
                                let mut line = if style_search { line } else { line.depth(0) };
                                // The plain list has no filters, so `has_filters` keeps the similar part off it too.
                                if chips && has_filters {
                                    let similar = TrailingFace::Icon(IconSpec::svg(IconId::new("font_similar")));
                                    let similar_name = Label::from(words.show_similar.fill(&[("row", row.shown.as_str())]));
                                    line = line.trailing_part(SIMILAR, similar, similar_name);
                                }
                                if !plain {
                                    let face = ToggleFace::icons(IconId::new("star_filled"), IconId::new("star"));
                                    let name = Label::from(words.favorite.fill(&[("row", row.shown.as_str())]));
                                    line = line.toggle(ToggleCell::new(STAR, face, ToggleState::of(row.starred), name).always_visible());
                                }
                                if source.has_children(item.at) {
                                    line = line.group(*open);
                                }
                                line = match row.format {
                                    Some(format) if badges => {
                                        line.trailing_named(Label::from(format.badge().to_owned()), format_label(format, &words))
                                    }
                                    Some(_) => line,
                                    None => line.trailing_named(words.served.clone(), words.served.clone()),
                                };
                                if size == ThumbSize::None {
                                    return line;
                                }
                                let sample = sample(faces_at, catalog, &infos, &row.family, &row.shown, sample_text, sample_size)
                                    .on_white(on_white)
                                    .chosen(item.row.selected);
                                line.cell_field(SAMPLE, sample, |_| {})
                            }
                        });
                    // A pointer click or an accessibility click activated the row; Enter and Tab (a typed name) did not.
                    row_clicked = rows.activation_clicks > 0;
                    let pointer = craft_ui::runtime::pointer::hover_point_in(ui.ctx(), rows.response.rect);
                    // A menu over the rows takes the pointer, as a layer of this window or in a popup window of its own.
                    over_rows = pointer.is_some() && rows.response.contains_pointer();
                    under_pointer = pointer.and_then(|at| rows.shown.iter().find(|row| row.rect.contains(at)).map(|row| row.key.clone()));
                    lead_slot = lead_position(ui.ctx(), rows.response.id);
                    events = rows.events;
                };
                // Whatever stands here, the rows or the text of an empty list, has the same room. The exact width wraps
                // the text at the list's width, also where the least widths take more than the menu's share.
                let width = Sizing::RoleWidth(LeastWidth::Points(place.width.ceil() as u16));
                rows_width = Some(before.x - room.x + place.width);
                Row::new().least_height(LeastHeight::Points(height.max(column))).show(ui, |ui, _| {
                    Stack::new().sizing(width).room_height(height).show(ui, |ui, _| list(ui));
                });
            });
        });
        events
    });
    let mut picked: Option<SlotKey> = None;
    let secondary = !plain && pointer::press_state(&cx.response.ctx).release == Some(PointerButton::Secondary);
    for event in events.into_iter().flatten() {
        match event {
            CollectionEvent::LeadMoved { key, by } => {
                search_lead.moved_by(by);
                if let Some(slot) = slot_of(&slots, &key) {
                    match previewed(slot) {
                        Some(shown) => show_preview(picker, cx, shown, (by == LeadSource::Pointer).then_some(key)),
                        // A host row previews nothing, so the family the lead left stops showing.
                        None => end_preview(picker, cx),
                    }
                }
            }
            CollectionEvent::Rested(key) => {
                if let Some(family) = slot_of(&slots, &key).and_then(Slot::family) {
                    rest(picker, cx, family);
                }
            }
            CollectionEvent::Open(change) => {
                if let Some(Slot::Family { row, .. }) = slot_of(&slots, &change.key) {
                    let typing = cx.memory::<Typing>();
                    let expanded = Arc::make_mut(&mut typing.expanded);
                    expanded.retain(|f| *f != row.family);
                    if change.open {
                        expanded.push(row.family.clone());
                    }
                }
            }
            CollectionEvent::Activate(key) => picked = Some(key),
            // The library uses a secondary click on a font to pick it. The collection also sends context requests
            // from the keyboard and from row controls, so take only a pointer release on the font row itself.
            CollectionEvent::ContextMenu(request)
                if secondary
                    && request.column.as_ref().is_some_and(|column| column != &STAR)
                    && request.part.is_none()
                    && matches!(&request.key, SlotKey::Family { .. } | SlotKey::Style { .. }) =>
            {
                picked = Some(request.key);
                row_clicked = true;
            }
            CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) if part == SIMILAR => {
                if let (Some(filters), Some(Slot::Family { row, .. })) = (filters.as_mut(), slot_of(&slots, &key)) {
                    filters.similar = Some(row.family.clone());
                }
            }
            CollectionEvent::Toggle(edit) => {
                if let Some(toggle) = edit.value()
                    && toggle.column == STAR
                    && let Some(Slot::Family { row, .. }) = slot_of(&slots, &toggle.key)
                {
                    stars.push((row.family.clone(), toggle.on));
                }
            }
            _ => {}
        }
    }
    let typing = cx.memory::<Typing>();
    typing.hide_classes = hide_classes;
    typing.properties_open = properties_open;
    typing.classes_room = classes_room;
    typing.rows_width = rows_width;
    typing.popup_floor = popup_floor;
    (typing.current_shown, typing.list_height) = (current_shown, list_height);
    typing.search_shown = search_shown;
    typing.over_rows = over_rows;
    search_lead.keep(typing, stamp, open, !slots.is_empty());
    typing.unavailable = unavailable;
    settle_preview(picker, cx, &slots, over_rows, under_pointer, lead_slot);
    write_popup_settings(picker, cx, settings.as_ref(), &stars, preview_size, sample_key);
    if has_filters
        && filters != Some(narrowing)
        && let Some(filters) = filters
    {
        picker.write_filters(cx, filters);
    }
    let chosen = picked.and_then(|key| slot_of(&slots, &key));
    if let Some(Slot::Action(at)) = chosen {
        picker.action = Some(*at);
        end_preview(picker, cx);
        popup.close(cx);
    } else if let Some(Slot::Host { row, .. }) = chosen
        && !matches!(row.kind, HostFontKind::Notice)
    {
        picker.host_picked = Some(row.key.clone());
        picker.picked_by = Some(FontPick::Row);
        end_preview(picker, cx);
        // A host pick writes no family, so a typed query goes back to the field's text.
        if drafting {
            cx.set_draft(None);
        }
        popup.close(cx);
    } else if let Some((family, style)) = chosen.and_then(Slot::pick) {
        picker.picked = Some(family.to_owned());
        // In a style search, Enter on a query that is a family's whole name commits that typed name: the family alone,
        // as a name typed without the list does, not the lead face's style. After an arrow key, Enter picks the highlighted row.
        let typed_family = style_search && drafting && !row_clicked && search_lead != SearchLead::Arrows && {
            let typed = folder.key(query.trim());
            let shown = chosen.and_then(|slot| match slot {
                Slot::Style { shown, .. } => Some(shown.as_str()),
                _ => None,
            });
            typed == folder.key(family) || shown.is_some_and(|shown| typed == folder.key(shown))
        };
        // A query typed and deleted again is no typed name: the family row is a row pick.
        // A click on a row, by pointer or by an assistive technology, is a row pick, whatever the query holds. A button
        // held elsewhere (in the field) activates no row, so Enter there still commits a typed name.
        let drafts_name = drafting && !query.trim().is_empty();
        picker.picked_style = if typed_family { None } else { row_style(catalog, drafts_name, row_clicked, family, style) };
        let by_name = typed_family || (style.is_none() && drafts_name && !row_clicked);
        picker.picked_by = Some(if by_name { FontPick::Typed } else { FontPick::Row });
        end_preview(picker, cx);
        // A press on a row can end a typed name first, and that commit may already have set this family. A typed query
        // the press held ends, so the field shows the picked family's name.
        if cx.value().map(String::as_str) != Some(family) {
            if style_search && style.is_some() && !typed_family {
                // A face pick is one action. A one-shot family edit lets the host apply it together with the style.
                cx.set(family.to_owned());
            } else {
                cx.propose(family.to_owned());
                cx.commit();
            }
        }
        if drafting {
            cx.set_draft(None);
        }
        popup.close(cx);
    }
}

#[cfg(feature = "suite")]
pub(crate) mod slot_tests {
    use super::{FamilyRow, Slot, Slots};
    use craft_behavior::DisplayOrder;
    use craft_ui::testing::trial;

    #[trial]
    fn matching_family_keys_distinguishes_the_recent_and_language_rows() {
        let row = |recent, language_group| Slot::Family {
            row: FamilyRow {
                family: "Inter".into(),
                shown: "Inter".into(),
                starred: false,
                class: None,
                format: None,
                styles: 2,
                recent,
                language_group,
                emoji: false,
            },
            open: false,
        };
        let rows = [row(true, false), row(false, true), row(false, false), Slot::Action(0)];
        let slots = Slots { slots: &rows, style_search: false, row: 24.0, opens: true };
        for (at, slot) in rows.iter().enumerate() {
            let key = slot.key();
            assert_eq!(slots.index_of(&key), Some(at));
            for (other, candidate) in rows.iter().enumerate() {
                assert_eq!(candidate.matches_key(&key), at == other);
            }
        }
    }
}

#[cfg(feature = "suite")]
pub(crate) mod resize_tests {
    use super::{ListPlace, OverlayFit, menu_overlay, picker_overlay};
    use craft_ui::testing::trial;

    /// The window that the picker opens in.
    const WINDOW: egui::Vec2 = egui::vec2(800.0, 600.0);
    /// The least size of the picker, below the cap of the menu.
    const LEAST: egui::Vec2 = egui::vec2(100.0, 100.0);

    #[trial]
    fn the_remembered_picker_first_body_measurement_leaves_room_for_padding() {
        let (ordinary, _) = menu_overlay(WINDOW, 24.0);
        let cap = match ordinary.fit {
            OverlayFit::ContentCapped(share) => Some(egui::vec2(WINDOW.x * share.x, WINDOW.y * share.y)),
            _ => None,
        };
        let pad = 12.0;
        let (_, _, body) = picker_overlay(WINDOW, 24.0, true, LEAST, pad);
        assert!(cap.is_some_and(|cap| (body + egui::Vec2::splat(pad) - cap).length() < 0.001), "{body:?} in the dropdown's cap {cap:?}");
    }

    #[trial]
    fn extra_popup_width_is_available_to_the_font_names_and_samples() {
        let place = ListPlace { width: 240.0, name: 140.0, sample: 70.0 }.fill(320.0);
        assert_eq!((place.width, place.name, place.sample), (320.0, 180.0, 110.0));
        let place = ListPlace { width: 170.0, name: 140.0, sample: 0.0 }.fill(240.0);
        assert_eq!((place.width, place.name, place.sample), (240.0, 210.0, 0.0));
    }
}

#[cfg(feature = "suite")]
#[path = "filtering_label_tests.rs"]
pub(crate) mod filtering_label_tests;

#[cfg(feature = "suite")]
#[path = "search_arrow_pick_tests.rs"]
pub(crate) mod search_arrow_pick_tests;

#[cfg(feature = "suite")]
#[path = "style_search_tests.rs"]
pub(crate) mod style_search_tests;

#[cfg(feature = "suite")]
#[path = "similar_view_tests.rs"]
pub(crate) mod similar_view_tests;
