//! [`CmykModel`]: a colour as the inks of one CMYK profile.

use craft_cms::convert::CmykConverter;
use craft_theme::{Channel, ColorModel, DefaultOn, MAX_CHANNELS, ModelValues, Srgba};

/// CMYK through a CMYK profile, as PhotoCraft's Color Picker shows it: four channels C, M, Y and K,
/// ink in percent (0 no ink, 100 full). It converts through the [`CmykConverter`] it holds (the
/// document's CMYK profile, or the built-in coated CMYK), so the same sRGB colour reads as different
/// inks in different documents.
///
/// A host offers it by passing it to the picker
/// (`ColorPicker::models`, feature `ui`); the
/// `ColorPickerDialog` adds it when it is given a
/// `ColorPickerDialog::gamut`. Inks the user typed stay as typed while they
/// still give the colour (`PickedColor::model`): a CMYK document
/// fills with them, not with what its sRGB stand-in converts back to (storytold/photocraft#4196).
/// [`with_edit_converter`](Self::with_edit_converter) lets a host retain opening ink values from one
/// profile while applying newly edited values through another.
#[derive(Clone)]
pub struct CmykModel {
    converter: CmykConverter,
    edit_converter: CmykConverter,
    retained_values: Option<[f32; MAX_CHANNELS]>,
    edited: bool,
}

const CMYK_CHANNELS: [Channel; 4] = [
    Channel { name: "Cyan", qualified: "CMYK cyan", label: "C", min: 0.0, max: 100.0, unit: "%", decimals: 0, step: 1.0, track_stops: 9 },
    Channel { name: "Magenta", qualified: "CMYK magenta", label: "M", min: 0.0, max: 100.0, unit: "%", decimals: 0, step: 1.0, track_stops: 9 },
    Channel { name: "Yellow", qualified: "CMYK yellow", label: "Y", min: 0.0, max: 100.0, unit: "%", decimals: 0, step: 1.0, track_stops: 9 },
    Channel { name: "Black", qualified: "CMYK black", label: "K", min: 0.0, max: 100.0, unit: "%", decimals: 0, step: 1.0, track_stops: 9 },
];

impl CmykModel {
    /// The model on `converter` (cheap: the transforms are shared).
    pub fn new(converter: CmykConverter) -> CmykModel {
        CmykModel { edit_converter: converter.clone(), converter, retained_values: None, edited: true }
    }

    /// The model displays colours through `converter` and converts edited inks through `edit_converter`.
    /// `retained_values` are the opening CMYK channels; while `edited` is false, only those exact values
    /// validate against the display converter. After a CMYK edit, all values use the edit converter.
    pub fn with_edit_converter(
        converter: CmykConverter,
        edit_converter: CmykConverter,
        retained_values: Option<[f32; MAX_CHANNELS]>,
        edited: bool,
    ) -> CmykModel {
        CmykModel { converter, edit_converter, retained_values, edited }
    }

    /// The converter the model converts through.
    pub fn converter(&self) -> &CmykConverter {
        &self.converter
    }
}

impl std::fmt::Debug for CmykModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CmykModel").field("profile", &self.converter.profile().description).finish()
    }
}

impl ColorModel for CmykModel {
    fn id(&self) -> &'static str {
        "cmyk"
    }
    fn name(&self) -> &'static str {
        "CMYK"
    }
    fn channels(&self) -> &[Channel] {
        &CMYK_CHANNELS
    }
    // New RGB values use the edit profile; only exact retained opening channels validate via the display profile.
    fn from_srgb(&self, color: Srgba) -> ModelValues {
        let inks = self.edit_converter.from_srgb([color.r, color.g, color.b]);
        ModelValues::new("cmyk", &inks.map(|v| v * 100.0))
    }
    // The dialog preserves its opening CMYK channels through the display converter until edit intent is set.
    fn to_srgb(&self, values: &[f32; MAX_CHANNELS]) -> Srgba {
        let converter =
            if !self.edited && self.retained_values.is_some_and(|retained| retained == *values) { &self.converter } else { &self.edit_converter };
        let rgb = converter.to_srgb([values[0] / 100.0, values[1] / 100.0, values[2] / 100.0, values[3] / 100.0]);
        Srgba { r: rgb[0].clamp(0.0, 1.0), g: rgb[1].clamp(0.0, 1.0), b: rgb[2].clamp(0.0, 1.0), a: 1.0 }
    }
    fn default_on(&self) -> DefaultOn {
        DefaultOn { full: false, compact: false }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn retained_inks_use_display_profile_until_the_dialog_records_an_edit() {
        let display = CmykConverter::coated().clone();
        let profile = craft_cms::synth::cmyk_profile(&craft_cms::synth::CmykParams {
            description: "Picker edit profile".into(),
            tvi: [0.26, 0.26, 0.26, 0.3],
            grid_a2b: 5,
            grid_b2a: 9,
            ..Default::default()
        })
        .expect("small synthetic profile builds");
        let edited = CmykConverter::new(std::sync::Arc::new(profile)).expect("profile links to sRGB");
        let inks = ModelValues::new("cmyk", &[80.0, 20.0, 10.0, 5.0]);
        let opening_rgb = display.to_srgb([0.8, 0.2, 0.1, 0.05]);
        let retained = CmykModel::with_edit_converter(display.clone(), edited.clone(), Some(inks.values), false);
        assert_eq!(retained.from_srgb(Srgba::rgb(opening_rgb[0], opening_rgb[1], opening_rgb[2])).model, "cmyk");
        assert_eq!(retained.to_srgb(&inks.values).to_rgb_array(), opening_rgb, "opening inks stay valid under their display profile");

        let other_rgb = Srgba::rgb(0.3, 0.5, 0.7);
        let fields = retained.from_srgb(other_rgb);
        let expected_fields = edited.from_srgb(other_rgb.to_rgb_array());
        assert_eq!(fields.values[..4], expected_fields.map(|ink| ink * 100.0));

        let after_edit = CmykModel::with_edit_converter(display, edited.clone(), Some(inks.values), true);
        assert_eq!(after_edit.to_srgb(&inks.values).to_rgb_array(), edited.to_srgb([0.8, 0.2, 0.1, 0.05]));
        assert_ne!(after_edit.to_srgb(&inks.values).to_rgb_array(), opening_rgb, "edited-back channels use the current profile");
    }
}
