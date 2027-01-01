//! [`AdjustmentKind`]: the adjustments the Adjustments panel offers, with their command key, icon and title.

use craft_behavior::IconId;
use craft_ui::runtime::env::Label;

use super::AdjustWords;

/// One of the adjustments the Adjustments panel offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AdjustmentKind {
    /// Brightness/Contrast.
    BrightnessContrast,
    /// Levels.
    Levels,
    /// Curves.
    Curves,
    /// Exposure.
    Exposure,
    /// Vibrance.
    Vibrance,
    /// Hue/Saturation.
    HueSaturation,
    /// Color Balance.
    ColorBalance,
    /// Black & White.
    BlackWhite,
    /// Photo Filter.
    PhotoFilter,
    /// Channel Mixer.
    ChannelMixer,
    /// Invert.
    Invert,
    /// Posterize.
    Posterize,
    /// Threshold.
    Threshold,
    /// Gradient Map.
    GradientMap,
    /// Selective Color.
    SelectiveColor,
    /// Color Lookup.
    ColorLookup,
    /// Light: exposure, contrast, highlights, shadows, whites and blacks.
    Light,
    /// Clarity and dehaze.
    ClarityDehaze,
    /// Grain.
    Grain,
}

impl AdjustmentKind {
    /// Every kind, in the panel's order, group by group: tone and colour at a glance, tone by level, colour, and effects.
    pub const ALL: [AdjustmentKind; 19] = [
        AdjustmentKind::Light,
        AdjustmentKind::BrightnessContrast,
        AdjustmentKind::Vibrance,
        AdjustmentKind::ClarityDehaze,
        AdjustmentKind::Grain,
        AdjustmentKind::Levels,
        AdjustmentKind::Curves,
        AdjustmentKind::Exposure,
        AdjustmentKind::HueSaturation,
        AdjustmentKind::ColorBalance,
        AdjustmentKind::BlackWhite,
        AdjustmentKind::PhotoFilter,
        AdjustmentKind::ChannelMixer,
        AdjustmentKind::ColorLookup,
        AdjustmentKind::SelectiveColor,
        AdjustmentKind::Invert,
        AdjustmentKind::Posterize,
        AdjustmentKind::Threshold,
        AdjustmentKind::GradientMap,
    ];

    /// The group the kind stands in, in the order of [`ALL`](Self::ALL).
    pub(super) fn group(self) -> u8 {
        match self {
            AdjustmentKind::Light
            | AdjustmentKind::BrightnessContrast
            | AdjustmentKind::Vibrance
            | AdjustmentKind::ClarityDehaze
            | AdjustmentKind::Grain => 0,
            AdjustmentKind::Levels | AdjustmentKind::Curves | AdjustmentKind::Exposure => 1,
            AdjustmentKind::HueSaturation
            | AdjustmentKind::ColorBalance
            | AdjustmentKind::BlackWhite
            | AdjustmentKind::PhotoFilter
            | AdjustmentKind::ChannelMixer
            | AdjustmentKind::ColorLookup
            | AdjustmentKind::SelectiveColor => 2,
            AdjustmentKind::Invert | AdjustmentKind::Posterize | AdjustmentKind::Threshold | AdjustmentKind::GradientMap => 3,
        }
    }

    /// The kind's key (`"brightnessContrast"`): the suffix of the app's `layer.newAdjustmentLayer.{key}` command.
    pub fn key(self) -> &'static str {
        match self {
            AdjustmentKind::BrightnessContrast => "brightnessContrast",
            AdjustmentKind::Levels => "levels",
            AdjustmentKind::Curves => "curves",
            AdjustmentKind::Exposure => "exposure",
            AdjustmentKind::Vibrance => "vibrance",
            AdjustmentKind::HueSaturation => "hueSaturation",
            AdjustmentKind::ColorBalance => "colorBalance",
            AdjustmentKind::BlackWhite => "blackWhite",
            AdjustmentKind::PhotoFilter => "photoFilter",
            AdjustmentKind::ChannelMixer => "channelMixer",
            AdjustmentKind::Invert => "invert",
            AdjustmentKind::Posterize => "posterize",
            AdjustmentKind::Threshold => "threshold",
            AdjustmentKind::GradientMap => "gradientMap",
            AdjustmentKind::SelectiveColor => "selectiveColor",
            AdjustmentKind::ColorLookup => "colorLookup",
            AdjustmentKind::Light => "light",
            AdjustmentKind::ClarityDehaze => "clarityDehaze",
            AdjustmentKind::Grain => "grain",
        }
    }

    /// The kind's own glyph from the catalog, also the one an adjustment layer of this kind shows in the Layers panel.
    pub fn icon(self) -> IconId {
        IconId::new(match self {
            AdjustmentKind::BrightnessContrast => "adjustment_brightness_contrast",
            AdjustmentKind::Levels => "adjustment_levels",
            AdjustmentKind::Curves => "adjustment_curves",
            AdjustmentKind::Exposure => "adjustment_exposure",
            AdjustmentKind::Vibrance => "adjustment_vibrance",
            AdjustmentKind::HueSaturation => "adjustment_hue_saturation",
            AdjustmentKind::ColorBalance => "adjustment_color_balance",
            AdjustmentKind::BlackWhite => "adjustment_black_white",
            AdjustmentKind::PhotoFilter => "adjustment_photo_filter",
            AdjustmentKind::ChannelMixer => "adjustment_channel_mixer",
            AdjustmentKind::Invert => "adjustment_invert",
            AdjustmentKind::Posterize => "adjustment_posterize",
            AdjustmentKind::Threshold => "adjustment_threshold",
            AdjustmentKind::GradientMap => "adjustment_gradient_map",
            AdjustmentKind::SelectiveColor => "adjustment_selective_color",
            AdjustmentKind::ColorLookup => "adjustment_color_lookup",
            AdjustmentKind::Light => "sun",
            AdjustmentKind::ClarityDehaze => "contrast",
            AdjustmentKind::Grain => "adjustment_grain",
        })
    }

    /// The kind's title, from `words`.
    pub fn label(self, words: &AdjustWords) -> Label {
        match self {
            AdjustmentKind::BrightnessContrast => words.brightness_contrast.clone(),
            AdjustmentKind::Levels => words.levels.clone(),
            AdjustmentKind::Curves => words.curves.clone(),
            AdjustmentKind::Exposure => words.exposure.clone(),
            AdjustmentKind::Vibrance => words.color_vibrance.clone(),
            AdjustmentKind::HueSaturation => words.hue_saturation.clone(),
            AdjustmentKind::ColorBalance => words.color_balance.clone(),
            AdjustmentKind::BlackWhite => words.black_white.clone(),
            AdjustmentKind::PhotoFilter => words.photo_filter.clone(),
            AdjustmentKind::ChannelMixer => words.channel_mixer.clone(),
            AdjustmentKind::Invert => words.invert.clone(),
            AdjustmentKind::Posterize => words.posterize.clone(),
            AdjustmentKind::Threshold => words.threshold.clone(),
            AdjustmentKind::GradientMap => words.gradient_map.clone(),
            AdjustmentKind::SelectiveColor => words.selective_color.clone(),
            AdjustmentKind::ColorLookup => words.color_lookup.clone(),
            AdjustmentKind::Light => words.light.clone(),
            AdjustmentKind::ClarityDehaze => words.clarity_dehaze.clone(),
            AdjustmentKind::Grain => words.grain.clone(),
        }
    }
}
