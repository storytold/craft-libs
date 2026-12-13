//! Image Size's fixed fitting boxes. Presets keep the opening aspect and never rotate the box.
use crate::contract::Entry;
use crate::runtime::env::{Label, UnitKind};
use serde::{Deserialize, Serialize};

use super::super::SizingWords;
use super::ImageSizeValues;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum FitTo {
    OriginalSize,
    AutoResolution,
    Pixels960x640,
    Pixels1024x768,
    Pixels1136x640,
    Pixels1366x768,
    A4,
    A6,
    Legal,
    Letter,
    Inches4x6,
    Inches5x7,
    Inches8x10,
    Inches11x14,
    LoadPreset,
    SavePreset,
    DeletePreset,
    Custom,
}

impl FitTo {
    fn label(self, words: &SizingWords) -> Label {
        match self {
            Self::OriginalSize => words.original_size.clone(),
            Self::AutoResolution => words.auto_resolution.clone(),
            Self::Pixels960x640 => words.fit_960.clone(),
            Self::Pixels1024x768 => words.fit_1024.clone(),
            Self::Pixels1136x640 => words.fit_1136.clone(),
            Self::Pixels1366x768 => words.fit_1366.clone(),
            Self::A4 => words.fit_a4.clone(),
            Self::A6 => words.fit_a6.clone(),
            Self::Legal => words.fit_legal.clone(),
            Self::Letter => words.fit_letter.clone(),
            Self::Inches4x6 => words.fit_4x6.clone(),
            Self::Inches5x7 => words.fit_5x7.clone(),
            Self::Inches8x10 => words.fit_8x10.clone(),
            Self::Inches11x14 => words.fit_11x14.clone(),
            Self::LoadPreset => words.load_preset.clone(),
            Self::SavePreset => words.save_preset.clone(),
            Self::DeletePreset => words.delete_preset.clone(),
            Self::Custom => words.custom.clone(),
        }
    }

    fn preset(self) -> Option<(f64, f64, UnitKind, f64)> {
        use UnitKind::{Inches, Millimetres, Pixels};
        Some(match self {
            Self::Pixels960x640 => (960.0, 640.0, Pixels, 144.0),
            Self::Pixels1024x768 => (1024.0, 768.0, Pixels, 72.0),
            Self::Pixels1136x640 => (1136.0, 640.0, Pixels, 144.0),
            Self::Pixels1366x768 => (1366.0, 768.0, Pixels, 72.0),
            Self::A4 => (210.0, 297.0, Millimetres, 300.0),
            Self::A6 => (105.0, 148.0, Millimetres, 300.0),
            Self::Legal => (8.5, 14.0, Inches, 300.0),
            Self::Letter => (8.5, 11.0, Inches, 300.0),
            Self::Inches4x6 => (4.0, 6.0, Inches, 300.0),
            Self::Inches5x7 => (5.0, 7.0, Inches, 300.0),
            Self::Inches8x10 => (8.0, 10.0, Inches, 300.0),
            Self::Inches11x14 => (11.0, 14.0, Inches, 300.0),
            _ => return None,
        })
    }

    pub(super) fn available(self, resampling: bool) -> bool {
        matches!(self, Self::OriginalSize | Self::Custom) || (resampling && self.preset().is_some())
    }

    pub(super) fn entries(words: &SizingWords, resampling: bool, can_open_auto: bool) -> Vec<Entry<Self>> {
        use FitTo::{
            A4, A6, AutoResolution, Custom, DeletePreset, Inches4x6, Inches5x7, Inches8x10, Inches11x14, Legal, Letter, LoadPreset, OriginalSize,
            Pixels960x640, Pixels1024x768, Pixels1136x640, Pixels1366x768, SavePreset,
        };
        let groups: &[&[Self]] = &[
            &[OriginalSize, AutoResolution],
            &[Pixels960x640, Pixels1024x768, Pixels1136x640, Pixels1366x768],
            &[A4, A6, Legal, Letter],
            &[Inches4x6, Inches5x7, Inches8x10, Inches11x14],
            &[LoadPreset, SavePreset, DeletePreset],
            &[Custom],
        ];
        let mut entries = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            if index != 0 {
                entries.push(Entry::separator());
            }
            entries.extend(group.iter().map(|&choice| {
                let action = choice == AutoResolution;
                let enabled = choice.available(resampling) || (action && can_open_auto && resampling);
                Entry::new(choice, choice.label(words)).enabled(enabled).stepped(!action)
            }));
        }
        entries
    }
}

impl ImageSizeValues {
    pub(super) fn set_fit_to(&mut self, fit: FitTo) -> bool {
        if !fit.available(self.size.is_resampling()) {
            return false;
        }
        if fit == FitTo::OriginalSize {
            self.size.reset();
            self.size = self.size.clone().paper(None);
        } else if let Some((width, height, unit, ppi)) = fit.preset() {
            let factor = if unit == UnitKind::Pixels {
                1.0
            } else {
                let Some(per_inch) = unit.per_inch(UnitKind::POINTS_PER_INCH) else { return false };
                ppi / per_inch
            };
            // Prepare on a copy: an empty/invalid source cannot partially change resolution or units.
            let mut size = self.size.clone();
            size.set_width_unit(UnitKind::Pixels);
            size.set_resolution_unit(UnitKind::PixelsPerInch);
            size.set_resolution(ppi);
            let Some(fitted) = size.fit_inside([width * factor, height * factor]) else { return false };
            size.set_width_unit(unit);
            self.size = size.paper(Some([fitted[0] / ppi, fitted[1] / ppi]));
        }
        self.fit_to = fit;
        true
    }
}
