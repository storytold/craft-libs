//! [`CropPresetList`]: the crop preset list as one cell for the crop bar and the task bar.

use super::bar_words::CropBarWords;
use super::options::{CROP_RATIOS, CROP_SIZES, CropPresetChoice, CropRatio, CropSizeFields};
use super::{CropDocument, CropRatioChange, CropSettings, CropUserPreset};
use craft_behavior::{EditedPart, newer_or_start};
use craft_ui::contract::{Bind, Entry, LabelKind, NoValue, Outcome, Props as _, Remember as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Units};
use egui::{Response, Ui};

/// The preset list: Free, Size, the ratios, the sizes, the user presets, Front Image, New, Delete,
/// and Selection when [`selection_entry`](Self::selection_entry) is set. Picks go through
/// `CropSettings::choose`.
#[must_use = "show the list with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct CropPresetList<'a> {
    settings: &'a mut CropSettings,
    document: &'a CropDocument,
    /// The user's saved crop presets, oldest first.
    #[prop]
    user_presets: &'a [CropUserPreset],
    /// Offers Selection as the first entry.
    #[prop]
    selection_entry: bool,
    /// Shows Selection as the chosen entry (`CropTool::shows_selection_entry`); it takes effect with the entry offered.
    /// The stored ratio or size then does not show, and goes with the first pick.
    #[prop]
    selection_chosen: bool,
}

/// What [`CropPresetList::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies what the list reports"]
pub struct CropPresetListOutput {
    /// The list.
    pub response: Response,
    /// The ratio changed.
    pub ratio: Option<CropRatioChange>,
    /// New Crop Preset… was picked.
    pub new_preset: bool,
    /// Delete Crop Preset… was picked.
    pub delete_preset: bool,
    /// Selection was picked: the app calls `CropTool::take_selection_frame`.
    pub selection: bool,
}

impl Outcome for CropPresetListOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The name of size preset `index` of [`CROP_SIZES`]: its values as New Crop Preset… would name them.
fn size_name(words: &CropBarWords, index: usize, units: &Units) -> String {
    let Some(preset) = CROP_SIZES.get(index) else { return String::new() };
    let size = CropSizeFields {
        width: Some(preset.width),
        height: Some(preset.height),
        resolution: preset.resolution.to_owned(),
        ..CropSizeFields::default()
    };
    let settings = CropSettings { ratio: CropRatio::Size, size, ..CropSettings::default() };
    settings.preset_name(words, units).unwrap_or_default()
}

/// What an entry of the list sets: the ratio, the ratio fields and the size. Last comes the entry itself.
type Parts = (CropRatio, [f64; 2], CropSizeFields, CropPresetChoice);

impl<'a> CropPresetList<'a> {
    /// The list editing `settings` over `document`.
    pub fn new(settings: &'a mut CropSettings, document: &'a CropDocument) -> Self {
        CropPresetList { settings, document, user_presets: &[], selection_entry: false, selection_chosen: false }
    }

    /// Shows the list.
    pub fn show(self, ui: &mut Ui) -> CropPresetListOutput {
        let CropPresetList { settings, document, user_presets, selection_entry, selection_chosen } = self;
        let env = Env::of(ui);
        let words = env.words::<CropBarWords>();
        let units = env.units();
        let has_document = document.size.width > 0.0 && document.size.height > 0.0;
        let stored = settings.clone();
        if selection_chosen {
            settings.clear();
        }
        let mut entries = Vec::new();
        if selection_entry {
            entries.push(Entry::new(CropPresetChoice::Selection, words.selection.clone()));
        }
        entries.push(Entry::new(CropPresetChoice::Free, words.ratio.clone()));
        entries.push(Entry::new(CropPresetChoice::Size, words.size_mode.clone()));
        for (i, ratio) in CROP_RATIOS.iter().enumerate() {
            let entry = Entry::new(CropPresetChoice::Ratio(i), words.ratio_name(i).to_owned());
            entries.push(if *ratio == CropRatio::Original { entry.enabled(has_document) } else { entry });
        }
        for i in 0..CROP_SIZES.len() {
            entries.push(Entry::new(CropPresetChoice::SizePreset(i), size_name(&words, i, &units)));
        }
        for (i, preset) in user_presets.iter().enumerate() {
            entries.push(Entry::new(CropPresetChoice::User(i), preset.name.clone()));
        }
        entries.push(Entry::new(CropPresetChoice::FrontImage, words.front_image.clone()).enabled(has_document));
        entries.push(Entry::separator());
        entries.push(Entry::new(CropPresetChoice::NewPreset, words.new_preset.clone()).enabled(settings.preset_name(&words, &units).is_some()));
        entries.push(Entry::new(CropPresetChoice::DeletePreset, words.delete_preset.clone()).enabled(!user_presets.is_empty()));
        let current = if selection_chosen { CropPresetChoice::Selection } else { settings.choice(user_presets) };
        // The list sets the ratio, the ratio fields and the size, so the edit keeps only these for Escape. They come from
        // the stored settings, which are not empty while Selection is chosen.
        let parts =
            |settings: &CropSettings, entry: CropPresetChoice| -> Parts { (settings.ratio, settings.ratio_fields, settings.size.clone(), entry) };
        // The ratio and its fields belong together. Escape keeps what the app set in the meantime.
        let merged = |start: &Parts, left: &Parts, now: &Parts| -> Parts {
            let (ratio, fields) = newer_or_start(&(start.0, start.1), &(left.0, left.1), &(now.0, now.1));
            (ratio, fields, CropSizeFields::merged(&start.2, &left.2, &now.2), start.3)
        };
        let set = |next: &mut Parts, choice: CropPresetChoice| {
            if !matches!(choice, CropPresetChoice::NewPreset | CropPresetChoice::DeletePreset) {
                let mut chosen = stored.clone();
                (chosen.ratio, chosen.ratio_fields, chosen.size) = (next.0, next.1, next.2.clone());
                if selection_chosen {
                    chosen.clear();
                }
                chosen.choose(choice, document, user_presets);
                *next = parts(&chosen, choice);
            }
        };
        let mut next = parts(&stored, current);
        let shown = Field::new(words.presets.clone()).side(SideLabel::new().kind(LabelKind::Hidden)).id_salt("crop-preset").show(ui, |ui, cx| {
            let edited = cx.memory::<EditedPart<Parts>>();
            // Sizes and ratios of the app match no preset and read as one of these two.
            let is_custom = |entry: &CropPresetChoice| matches!(entry, CropPresetChoice::Size | CropPresetChoice::Free);
            // Two entries can set the same values. The one that the list applied stays as long as it gives the current values.
            let last = edited.entry(current, |left| left.3, |_| true);
            let mut again = next.clone();
            set(&mut again, last);
            let is_listed = !matches!(last, CropPresetChoice::User(index) if index >= user_presets.len());
            let is_same = is_listed && (&again.0, &again.1, &again.2) == (&next.0, &next.1, &next.2);
            let entry = if is_custom(&current) || is_same { last } else { current };
            let pick = Select::new(words.presets.clone(), Bind::given(entry), &entries).show(ui);
            edited.land_entry(&pick.events, &mut next, merged, set);
            pick
        });
        let mut out = CropPresetListOutput { response: shown.output, ratio: None, new_preset: false, delete_preset: false, selection: false };
        let Some(pick) = shown.inner else {
            *settings = stored;
            return out;
        };
        out.response = pick.response().clone();
        let choice = pick.value().copied();
        let back_to_selection = choice.is_none() && pick.landed() == Some(&CropPresetChoice::Selection);
        let is_changed = (next.0, next.1) != (stored.ratio, stored.ratio_fields) || next.2 != stored.size;
        match choice {
            // Escape in the open list puts the ratio and the size from before back. When the list opened on Selection, the
            // app puts the selection's frame back too, also when the settings are the same.
            None if back_to_selection || is_changed => {
                out.ratio = Some(CropRatioChange { editing: false, swapped: false, cancelled: back_to_selection });
                *settings = stored;
                (settings.ratio, settings.ratio_fields, settings.size) = (next.0, next.1, next.2);
            }
            None | Some(CropPresetChoice::NewPreset | CropPresetChoice::DeletePreset) => {
                out.new_preset = choice == Some(CropPresetChoice::NewPreset);
                out.delete_preset = choice == Some(CropPresetChoice::DeletePreset);
                *settings = stored;
            }
            Some(choice) => {
                out.selection = choice == CropPresetChoice::Selection;
                settings.choose(choice, document, user_presets);
                // The bar has already emptied the fields while Selection is chosen: a pick counts even when it leaves
                // them so, or the stored ratio or size would come back.
                if *settings != stored || (selection_chosen && !out.selection) {
                    out.ratio = Some(CropRatioChange { editing: false, swapped: false, cancelled: false });
                }
            }
        }
        out
    }
}
