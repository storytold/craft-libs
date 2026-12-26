//! Synchronize, Copy and Paste of settings groups: which settings each group carries, the window that picks the groups,
//! and the settings menu (the "…" button and the filmstrip's right-click menu) whose rows fire the workspace's commands.
//!
//! The groups are `craft-develop-model`'s [`SettingsGroup`]s. The window lists them as rows in the reference
//! application's order, some rows standing for several groups (Color is White Balance and Color); a row whose groups have
//! no RAW Develop settings yet shows greyed with a note.

use std::collections::BTreeSet;

use craft_behavior::{IconId, Mixed};
use craft_develop_model::SettingsGroup;
use craft_theme::TypeRole;
use craft_ui::buttons::IconButton;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::dialog::Dialog;
use craft_ui::display::{Divider, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::Ui;
use serde_json::Value;

use super::commands::RawDevelopCommands;
use super::words::RawDevelopWords;
use crate::raw::RawDevelopSettings;

/// The settings fields a pick names, by their serde names.
pub(super) type Fields = BTreeSet<&'static str>;

/// The `RawDevelopSettings` fields, by serde name, that `group` carries; empty for a group RAW Develop has no settings
/// for yet.
pub fn group_fields(group: SettingsGroup) -> &'static [&'static str] {
    match group {
        SettingsGroup::WhiteBalance => &["temperature", "tint"],
        SettingsGroup::Light => LIGHT_FIELDS,
        SettingsGroup::Color => &["vibrance", "saturation"],
        SettingsGroup::ToneCurve => &[
            "curveHighlights",
            "curveLights",
            "curveDarks",
            "curveShadows",
            "curveSplits",
            "pointCurve",
            "pointCurveRed",
            "pointCurveGreen",
            "pointCurveBlue",
        ],
        SettingsGroup::ColorMixer => &["hslHue", "hslSat", "hslLum"],
        SettingsGroup::ColorGrading => &["gradeShadows", "gradeMidtones", "gradeHighlights", "gradeGlobal", "gradeBlending", "gradeBalance"],
        SettingsGroup::Effects => &["texture", "clarity", "dehaze"],
        SettingsGroup::Vignette => {
            &["vignetteAmount", "vignetteMidpoint", "vignetteRoundness", "vignetteFeather", "vignetteHighlights", "vignetteStyle"]
        }
        SettingsGroup::Grain => &["grainAmount", "grainSize", "grainRoughness"],
        SettingsGroup::Detail => &[
            "sharpenAmount",
            "sharpenRadius",
            "sharpenDetail",
            "sharpenMasking",
            "noiseLuminance",
            "noiseLuminanceDetail",
            "noiseColor",
            "noiseColorDetail",
        ],
        SettingsGroup::Calibration => &["shadowTint", "calibrationHue", "calibrationSat"],
        SettingsGroup::Profile
        | SettingsGroup::Treatment
        | SettingsGroup::Optics
        | SettingsGroup::Geometry
        | SettingsGroup::Crop
        | SettingsGroup::Masks
        | SettingsGroup::Spots
        | SettingsGroup::RedEye
        | SettingsGroup::LensBlur => &[],
    }
}

/// The Light group's six sliders, the sub-rows its row expands to.
const LIGHT_FIELDS: &[&str] = &["exposure", "contrast", "highlights", "shadows", "whites", "blacks"];

/// One row of the Synchronize and Copy windows: its name and the groups it stands for.
pub(super) struct GroupRow {
    word: fn(&RawDevelopWords) -> &Label,
    groups: &'static [SettingsGroup],
}

impl GroupRow {
    /// The fields of the row's groups.
    fn fields(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.groups.iter().flat_map(|group| group_fields(*group).iter().copied())
    }
}

/// The rows in the reference application's order. High Dynamic Range and Process Version have no group: RAW Develop has
/// neither setting.
pub(super) const ROWS: &[GroupRow] = &[
    GroupRow { word: |w| &w.group_profile, groups: &[SettingsGroup::Profile, SettingsGroup::Treatment] },
    GroupRow { word: |w| &w.group_hdr, groups: &[] },
    GroupRow { word: |w| &w.section_light, groups: &[SettingsGroup::Light] },
    GroupRow { word: |w| &w.section_color, groups: &[SettingsGroup::WhiteBalance, SettingsGroup::Color] },
    GroupRow { word: |w| &w.section_effects, groups: &[SettingsGroup::Effects, SettingsGroup::Vignette, SettingsGroup::Grain] },
    GroupRow { word: |w| &w.section_curve, groups: &[SettingsGroup::ToneCurve] },
    GroupRow { word: |w| &w.section_detail, groups: &[SettingsGroup::Detail] },
    GroupRow { word: |w| &w.section_color_mixer, groups: &[SettingsGroup::ColorMixer] },
    GroupRow { word: |w| &w.section_color_grading, groups: &[SettingsGroup::ColorGrading] },
    GroupRow { word: |w| &w.group_optics, groups: &[SettingsGroup::Optics] },
    GroupRow { word: |w| &w.group_lens_blur, groups: &[SettingsGroup::LensBlur] },
    GroupRow { word: |w| &w.section_calibration, groups: &[SettingsGroup::Calibration] },
    GroupRow { word: |w| &w.group_process_version, groups: &[] },
    GroupRow { word: |w| &w.group_crop_geometry, groups: &[SettingsGroup::Crop, SettingsGroup::Geometry] },
    GroupRow { word: |w| &w.group_remove, groups: &[SettingsGroup::Spots, SettingsGroup::RedEye] },
    GroupRow { word: |w| &w.group_masking, groups: &[SettingsGroup::Masks] },
];

/// Every field a group carries: what Copy Edit Settings copies.
pub(super) fn all_fields() -> Fields {
    SettingsGroup::ALL.into_iter().flat_map(|group| group_fields(group).iter().copied()).collect()
}

/// The fields of the groups whose settings in `source` differ from `defaults`, the raw's own defaults (those Reset to
/// Default gives it).
fn modified_fields(source: &RawDevelopSettings, defaults: &RawDevelopSettings) -> Fields {
    let (Ok(now), Ok(default)) = (serde_json::to_value(source), serde_json::to_value(defaults)) else { return Fields::new() };
    SettingsGroup::ALL
        .into_iter()
        .filter(|group| group_fields(*group).iter().any(|field| now.get(field) != default.get(field)))
        .flat_map(|group| group_fields(group).iter().copied())
        .collect()
}

/// `onto` with the `fields` of `from`; every other setting stays as `onto` has it.
pub(super) fn copy_fields(from: &RawDevelopSettings, onto: &RawDevelopSettings, fields: &Fields) -> RawDevelopSettings {
    let (Ok(Value::Object(from)), Ok(Value::Object(mut merged))) = (serde_json::to_value(from), serde_json::to_value(onto)) else {
        return onto.clone();
    };
    for field in fields {
        if let Some(value) = from.get(*field) {
            merged.insert((*field).to_owned(), value.clone());
        }
    }
    serde_json::from_value(Value::Object(merged)).unwrap_or_else(|_| onto.clone())
}

/// The fields an automation request names: `true` for every group with settings, or a list of group names
/// (`SettingsGroup`'s serde names, such as `"light"` and `"whiteBalance"`). A group without RAW Develop settings is
/// refused, so a request is never answered as done for settings that were not copied.
pub(super) fn requested_fields(field: &str, value: &Value) -> Result<Fields, String> {
    if value.as_bool() == Some(true) {
        return Ok(all_fields());
    }
    let groups: Vec<SettingsGroup> =
        serde_json::from_value(value.clone()).map_err(|_| format!("{field} takes true or a list of settings groups, not {value}"))?;
    let mut fields = Fields::new();
    for group in groups {
        let carried = group_fields(group);
        if carried.is_empty() {
            return Err(format!("{field}: RAW Develop has no {} settings yet", group.label()));
        }
        fields.extend(carried.iter().copied());
    }
    if fields.is_empty() {
        return Err(format!("{field} names no settings group"));
    }
    Ok(fields)
}

/// The names of the groups `fields` carries whole, for the automation reply.
pub(super) fn group_names(fields: &Fields) -> Vec<Value> {
    SettingsGroup::ALL
        .into_iter()
        .filter(|group| !group_fields(*group).is_empty() && group_fields(*group).iter().all(|field| fields.contains(field)))
        .filter_map(|group| serde_json::to_value(group).ok())
        .collect()
}

/// The shown raw's settings and its defaults, which the Modified subset compares.
pub(super) type Shown<'a> = (&'a RawDevelopSettings, &'a RawDevelopSettings);

/// What the Subset list picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Subset {
    All,
    Modified,
    Default,
    None,
    /// Only temperature and tint, which have no row of their own.
    WhiteBalance,
    /// Only the row at this place of [`ROWS`].
    Row(usize),
    /// Any other pick of check boxes.
    Custom,
}

impl Subset {
    /// The fields the entry picks for `source` and its defaults; `None` for Custom Subset, which picks nothing itself.
    fn fields(self, (source, defaults): Shown<'_>) -> Option<Fields> {
        match self {
            // Every row with settings starts checked, so Default is All until RAW Develop has a group that starts off.
            Subset::All | Subset::Default => Some(all_fields()),
            Subset::Modified => Some(modified_fields(source, defaults)),
            Subset::None => Some(Fields::new()),
            Subset::WhiteBalance => Some(group_fields(SettingsGroup::WhiteBalance).iter().copied().collect()),
            Subset::Row(at) => ROWS.get(at).map(|row| row.fields().collect()),
            Subset::Custom => None,
        }
    }

    /// The entry `chosen` matches, in the list's order; Custom Subset when none does.
    fn of(chosen: &Fields, shown: Shown<'_>) -> Subset {
        // None before Modified, so a pick of nothing on an unedited raw reads as None.
        let mut named = [Subset::All, Subset::None, Subset::Modified, Subset::WhiteBalance].into_iter().chain((0..ROWS.len()).map(Subset::Row));
        named.find(|subset| subset.fields(shown).as_ref() == Some(chosen)).unwrap_or(Subset::Custom)
    }
}

/// What the window is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    /// Sync Settings: OK copies the ticked groups from the shown raw to the other selected raws.
    Sync,
    /// Copy Selected Edit Settings: Copy puts the ticked groups of the shown raw on the clipboard.
    Copy,
}

/// The open Synchronize or Copy Edit Settings window.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Picking {
    pub(super) purpose: Purpose,
    pub(super) chosen: Fields,
    light_open: bool,
    /// The Subset entry last picked, shown while the ticks still match it: several entries can tick the same groups.
    subset: Subset,
}

impl Picking {
    /// The window for `purpose`, with every group that has settings ticked.
    pub(super) fn new(purpose: Purpose) -> Self {
        Picking { purpose, chosen: all_fields(), light_open: false, subset: Subset::Default }
    }
}

/// How the window ended in a pass.
pub(super) enum Picked {
    /// OK or Copy, with the ticked fields.
    Accept(Fields),
    /// Cancel, Escape or the close action.
    Cancel,
}

/// Shows the window over `picking`; `source` is the shown raw's settings and defaults, which Modified compares. `None`
/// while it stays open.
pub(super) fn show_picker(ui: &mut Ui, picking: &mut Picking, source: Shown<'_>, words: &RawDevelopWords, common: &CommonWords) -> Option<Picked> {
    let sync = picking.purpose == Purpose::Sync;
    let (title, accept) = if sync { (words.sync_title.clone(), common.ok.clone()) } else { (words.copy_title.clone(), words.copy.clone()) };
    let mut buttons = vec![
        FooterButton::new(accept, DialogRole::Accept).enabled(!picking.chosen.is_empty()),
        FooterButton::new(common.cancel.clone(), DialogRole::Cancel),
    ];
    if sync {
        buttons.push(FooterButton::new(words.check_all.clone(), DialogRole::Other).stays_open(true));
        buttons.push(FooterButton::new(words.check_none.clone(), DialogRole::Other).stays_open(true));
    }
    let mut open = true;
    let shown = Dialog::new(title).opened(Bind::bound(&mut open)).buttons(buttons).show(ui, |ui, _| {
        let kept = picking.subset.fields(source).is_some_and(|fields| fields == picking.chosen);
        let subset = if kept { picking.subset } else { Subset::of(&picking.chosen, source) };
        let mut entries = vec![
            Entry::new(Subset::All, words.subset_all.clone()),
            Entry::new(Subset::Modified, words.subset_modified.clone()),
            Entry::new(Subset::Default, words.subset_default.clone()),
            Entry::new(Subset::None, words.subset_none.clone()),
        ];
        entries.extend(
            ROWS.iter().enumerate().map(|(at, row)| Entry::new(Subset::Row(at), (row.word)(words).clone()).enabled(row.fields().next().is_some())),
        );
        // White Balance stands between High Dynamic Range and Light.
        if let Some(light) = ROWS.iter().position(|row| row.groups == [SettingsGroup::Light]) {
            let at = entries.iter().position(|entry| entry.value() == Some(&Subset::Row(light))).unwrap_or(entries.len());
            entries.insert(at, Entry::new(Subset::WhiteBalance, words.group_white_balance.clone()));
        }
        entries.push(Entry::new(Subset::Custom, words.subset_custom.clone()));
        let field =
            Field::new(words.subset.clone()).show(ui, |ui, _| Select::new(words.subset.clone(), Bind::given(subset), &entries).show(ui).events);
        let picked = field.inner;
        if let Some(&picked) = picked.as_ref().and_then(|events| events.value())
            && let Some(fields) = picked.fields(source)
        {
            picking.chosen = fields;
            picking.subset = picked;
        }
        Stack::new().label(words.groups.clone()).show(ui, |ui, _| {
            for row in ROWS {
                let fields: Vec<&'static str> = row.fields().collect();
                let label = (row.word)(words).clone();
                if fields.is_empty() {
                    // Listed so the window reads as the reference's, but greyed: there is nothing here to copy yet.
                    Row::new().show(ui, |ui, _| {
                        Checkbox::new(Bind::given(false)).label(label.clone()).enabled(false).description(words.not_yet.as_str().to_owned()).show(ui);
                        Text::new(words.not_yet.clone()).role(TypeRole::Caption).show(ui);
                    });
                    continue;
                }
                let light = row.groups == [SettingsGroup::Light];
                Row::new().show(ui, |ui, _| {
                    let ticked = fields.iter().filter(|field| picking.chosen.contains(*field)).count();
                    let state = match ticked {
                        0 => Mixed::Same(false),
                        n if n == fields.len() => Mixed::Same(true),
                        _ => Mixed::Mixed,
                    };
                    if let Some(&on) = Checkbox::new(Bind::given(state)).label(label.clone()).show(ui).events.value() {
                        for field in &fields {
                            if on {
                                picking.chosen.insert(field);
                            } else {
                                picking.chosen.remove(field);
                            }
                        }
                    }
                    if light {
                        Disclosure::new(Bind::bound(&mut picking.light_open)).label(label.clone()).show(ui);
                    }
                });
                if light && picking.light_open {
                    for field in LIGHT_FIELDS {
                        let Some(word) = super::controls::field_word(words, field) else { continue };
                        let on = picking.chosen.contains(field);
                        if let Some(&now) = Checkbox::new(Bind::given(on)).label(word.clone()).id_salt(*field).show(ui).events.value() {
                            if now {
                                picking.chosen.insert(field);
                            } else {
                                picking.chosen.remove(field);
                            }
                        }
                    }
                }
            }
        });
    });
    match shown.output.picked {
        Some(2) if sync => {
            picking.chosen = all_fields();
            picking.subset = Subset::All;
        }
        Some(3) if sync => picking.chosen.clear(),
        _ => {}
    }
    match shown.output.closed {
        Some(CloseReason::Enter | CloseReason::Activated) if shown.output.picked.is_none_or(|at| at == 0) => {
            Some(Picked::Accept(picking.chosen.clone()))
        }
        Some(_) => Some(Picked::Cancel),
        None if !open => Some(Picked::Cancel),
        None => None,
    }
}

/// The settings menu's rows, in order; `None` is a divider.
const MENU: &[Option<RawDevelopCommands>] = &[
    Some(RawDevelopCommands::ResetToOpen),
    Some(RawDevelopCommands::ResetToDefault),
    Some(RawDevelopCommands::ApplyPrevious),
    None,
    Some(RawDevelopCommands::SyncSettings),
    None,
    Some(RawDevelopCommands::CopySettings),
    Some(RawDevelopCommands::CopySelectedSettings),
    Some(RawDevelopCommands::PasteSettings),
];

/// The settings menu's rows: each fires its command, which shows its label, key and enabled state.
fn menu_rows(ui: &mut Ui) {
    for row in MENU {
        match row {
            Some(command) => {
                MenuItem::command(*command).show(ui);
            }
            None => {
                Divider::horizontal().show(ui);
            }
        }
    }
}

/// The "…" button, More image settings, and the settings menu it opens.
pub(super) fn settings_button(ui: &mut Ui, words: &RawDevelopWords) {
    let button = IconButton::new(IconId::new("more"))
        .label(words.more_settings.clone())
        .tooltip(words.more_settings.clone())
        .id_salt("settings-menu")
        .show(ui);
    Menu::new(words.more_settings.clone()).opened_by(&button, Trigger::Press).show(ui, |ui, _| menu_rows(ui));
}

/// The settings rows of the filmstrip's right-click menu, in the reference application's order: the copy rows, then
/// Sync Settings.
pub(super) fn strip_rows(ui: &mut Ui) {
    MenuItem::command(RawDevelopCommands::CopySettings).show(ui);
    MenuItem::command(RawDevelopCommands::CopySelectedSettings).show(ui);
    MenuItem::command(RawDevelopCommands::PasteSettings).show(ui);
    Divider::horizontal().show(ui);
    MenuItem::command(RawDevelopCommands::SyncSettings).show(ui);
}
