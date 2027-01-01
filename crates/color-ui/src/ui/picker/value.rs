//! The picker's colour logic: the values a colour is shown in, and each edit as a new [`PickedColor`].

use std::rc::Rc;

use craft_theme::{ChannelPrecision, ColorModel, ModelValues, RgbModel, Rgba, Srgba};

use super::channel::ChannelRule;
use super::{PickedColor, ShownSpace};
use crate::ui::channels::{WEB_LEVELS, snapped};

impl ShownSpace {
    /// `color` as the rows show it: under `Linear`, its linear triplet handed to the children as an encoded colour.
    pub(super) fn shown(self, color: Srgba) -> Srgba {
        match self {
            ShownSpace::Encoded => color,
            ShownSpace::Linear => {
                let [r, g, b] = color.to_linear_rgb();
                Srgba::new(r, g, b, color.a)
            }
        }
    }

    /// The colour held for `shown`, a colour as the rows show it: the inverse of [`shown`](ShownSpace::shown).
    pub(super) fn held(self, shown: Srgba) -> Srgba {
        match self {
            ShownSpace::Encoded => shown,
            ShownSpace::Linear => Srgba::from_linear_rgb([shown.r, shown.g, shown.b]).with_alpha(shown.a),
        }
    }
}

/// The host's constraint on every colour the picker reports.
#[derive(Clone)]
pub struct ColorConstraint<'a>(Rc<dyn Fn(Srgba) -> Srgba + 'a>);

impl<'a> ColorConstraint<'a> {
    /// A constraint that maps every colour through `constrain`.
    pub fn new(constrain: impl Fn(Srgba) -> Srgba + 'a) -> Self {
        ColorConstraint(Rc::new(constrain))
    }
}

/// What every colour an edit makes goes through: the space the children showed it in, converted back to the held
/// encoding, then Only Web Colors' snap, then the host's constraint.
#[derive(Clone)]
pub(super) struct Rules<'a> {
    pub web: bool,
    pub constrain: Option<ColorConstraint<'a>>,
    pub exact_rgb: Option<&'a dyn ColorModel>,
    /// The space the children show and edit the colour in; the snap and the constraint act on the held colour.
    pub space: ShownSpace,
    /// Colors whose model values the host gave with them. The fields show those values also when the picker's own model
    /// converts them to another sRGB color, as it does when the host converted them through another profile.
    /// The last is the colour of the picker's first show, which its compare block can set again.
    pub given: [Option<PickedColor>; 3],
}

impl Rules<'_> {
    /// Whether the host gave `picked` with its model values.
    pub(super) fn is_given(&self, picked: &PickedColor) -> bool {
        let same = |given: &PickedColor| given.model == picked.model && given.color.to_rgb_array() == picked.color.to_rgb_array();
        picked.model.is_some() && self.given.iter().flatten().any(same)
    }

    /// The values the host gave with `picked`, when `picked` is still one of its colors and the values are of `model`.
    /// If any channel is non-finite, the fields fall back to converting the color.
    /// A float RGB model's values are the color itself, so they always have to give it.
    fn given_values(&self, picked: &PickedColor, model: &dyn ColorModel) -> Option<ModelValues> {
        let values = picked.model.filter(|values| values.model == model.id())?;
        let trusted = self.space == ShownSpace::Encoded && model.channel_precision() != ChannelPrecision::Float32;
        (trusted && channels_are_finite(&values, model) && self.is_given(picked)).then_some(values)
    }

    pub(super) fn same(&self, a: Srgba, b: Srgba) -> bool {
        if self.exact_rgb.is_some() { a.to_rgb_array() == b.to_rgb_array() } else { a.same_rgb8(b) }
    }

    pub(super) fn apply(&self, color: Srgba) -> Srgba {
        let color = self.exact_rgb.map_or(color, |model| model.to_srgb(&model.from_srgb(color).values).with_alpha(color.a));
        let color = if self.web { snapped(color, WEB_LEVELS) } else { color };
        self.constrain.as_ref().map_or(color, |constrain| (constrain.0)(color))
    }
}

fn channels_are_finite(values: &ModelValues, model: &dyn ColorModel) -> bool {
    values.values.iter().take(model.channels().len()).all(|value| value.is_finite())
}

/// `values` with every hue at the end of a full turn (360° in a 0° to 360° channel) set to 0°.
pub(crate) fn hue_wrapped(values: &ModelValues, model: &dyn ColorModel) -> ModelValues {
    let mut values = *values;
    for (channel, value) in model.channels().iter().zip(values.values.iter_mut()) {
        let full_turn = channel.unit == "°" && channel.min == 0.0 && channel.max == 360.0;
        if full_turn && *value >= channel.max {
            *value = channel.min;
        }
    }
    values
}

impl PickedColor {
    /// Keeps finite values in `model` if they still match the color, comparing exact sRGB for float models and 8-bit
    /// sRGB otherwise. This preserves hue for grays, hue and saturation for black, and Lab values outside sRGB.
    /// If the stored values cannot be kept, converts the color to `model`.
    pub(super) fn values_in(&self, model: &dyn ColorModel) -> ModelValues {
        match self.model {
            Some(values)
                if values.model == model.id()
                    && channels_are_finite(&values, model)
                    && match model.channel_precision() {
                        ChannelPrecision::Float32 => model.to_srgb(&values.values).to_rgb_array() == self.color.to_rgb_array(),
                        _ => model.to_srgb(&values.values).same_rgb8(self.color),
                    } =>
            {
                values
            }
            _ => model.from_srgb(self.color),
        }
    }

    /// This colour as the children of a pass in `space` see it. The kept model values belong to the shown colour, so a
    /// black keeps its hue and saturation across a change of space.
    pub(super) fn in_space(&self, space: ShownSpace) -> PickedColor {
        PickedColor { color: space.shown(self.color), model: self.model }
    }

    /// The values of the colour in `model`, as the rules' space shows it: the ones the host gave with it, else
    /// [`values_in`](Self::values_in).
    pub(super) fn shown_values(&self, model: &dyn ColorModel, rules: &Rules<'_>) -> ModelValues {
        rules.given_values(self, model).unwrap_or_else(|| self.in_space(rules.space).values_in(model))
    }

    /// Area/strip RGB uses its own units, even when the working RGB model shares its id, so RGB values the host gave
    /// have to give the colour in those units.
    pub(super) fn area_values(&self, model: &dyn ColorModel, rules: &Rules<'_>) -> ModelValues {
        if rules.exact_rgb.is_some_and(|rgb| rgb.id() == model.id() && rgb.channel_precision() != model.channel_precision()) {
            model.from_srgb(rules.space.shown(self.color))
        } else if model.id() == RgbModel.id() {
            self.in_space(rules.space).values_in(model)
        } else {
            self.shown_values(model, rules)
        }
    }

    /// The colour `values` of `model` give in the rules' space, with this alpha, through the rules. The values stay
    /// with the colour while the rules left it alone. A hue at the top of its range (360°) is kept as 0°, the same
    /// red, as the reference image editor's Color Picker shows it, typed or at the slider's top end.
    pub(super) fn with_values(&self, values: &ModelValues, model: &dyn ColorModel, rules: &Rules<'_>) -> PickedColor {
        let values = &hue_wrapped(values, model);
        let made = rules.space.held(model.to_srgb(&values.values).with_alpha(self.color.a));
        if rules.exact_rgb.is_some() && ![made.r, made.g, made.b, made.a].iter().all(|v| v.is_finite()) {
            return *self;
        }
        let color = rules.apply(made);
        PickedColor { color, model: rules.same(color, made).then_some(*values) }
    }

    /// An area or strip changes only its edited channels. The RGB controls use legacy units; untouched raw RGB
    /// components must not pass through their multiply-and-divide conversion.
    pub(super) fn with_area_values(&self, values: &ModelValues, model: &dyn ColorModel, edited: &[usize], rules: &Rules<'_>) -> PickedColor {
        if rules.exact_rgb.is_some_and(|rgb| rgb.id() == model.id() && rgb.channel_precision() != model.channel_precision()) {
            let before = self.area_values(model, rules);
            let converted = model.to_srgb(&values.values).to_rgb_array();
            let mut rgb = rules.space.shown(self.color).to_rgb_array();
            for &channel in edited {
                if values.values[channel] != before.values[channel] {
                    rgb[channel] = converted[channel];
                }
            }
            self.with_color(rules.space.held(Srgba::rgb(rgb[0], rgb[1], rgb[2]).with_alpha(self.color.a)), rules)
        } else {
            self.with_values(values, model, rules)
        }
    }

    /// Channel `channel` of `model`, in the rules' space, set to `value`.
    pub(super) fn with_channel(&self, model: &dyn ColorModel, channel: usize, value: f64, rules: &Rules<'_>) -> PickedColor {
        let mut values = self.shown_values(model, rules);
        let value = value as f32;
        if model.channel_precision() == ChannelPrecision::Float32 && !value.is_finite() {
            return *self;
        }
        values.values[channel] = value;
        self.with_values(&values, model, rules)
    }

    /// [`Self::with_channel`] with the model's other channels as their fields show them, rounded to each channel's
    /// decimals the way the field formats them (exact halves to even): what the person sees is what is kept.
    pub(super) fn with_channel_as_shown(&self, model: &dyn ColorModel, channel: usize, value: f64, rules: &Rules<'_>) -> PickedColor {
        let mut values = self.shown_values(model, rules);
        for (i, (v, rule)) in values.values.iter_mut().zip(model.channels().iter().map(|ch| ChannelRule::in_model(model, ch))).enumerate() {
            if i != channel {
                let shown = format!("{:.*}", usize::from(rule.decimals), f64::from(*v));
                *v = shown.parse::<f64>().map_or(*v, |n| n as f32);
            }
        }
        if model.channel_precision() == ChannelPrecision::Float32 && !value.is_finite() {
            return *self;
        }
        values.values[channel] = value as f32;
        self.with_values(&values, model, rules)
    }

    /// The alpha set to `percent`.
    pub(super) fn with_alpha(&self, percent: f64, rules: &Rules<'_>) -> PickedColor {
        let made = self.color.with_alpha((percent / 100.0) as f32);
        let color = rules.apply(made);
        PickedColor { color, model: self.model.filter(|_| rules.same(color, made)) }
    }

    /// This colour set again (a click on the compare swatch or a warning chip), through the rules. Its values stay
    /// while the rules leave the colour alone.
    pub(super) fn through(self, rules: &Rules<'_>) -> PickedColor {
        let color = rules.apply(self.color);
        PickedColor { color, model: self.model.filter(|_| rules.same(color, self.color)) }
    }

    /// A colour set as such (a sample, a click on a swatch): no model values stay with it.
    pub(super) fn with_color(&self, color: Srgba, rules: &Rules<'_>) -> PickedColor {
        if rules.exact_rgb.is_some() && ![color.r, color.g, color.b, color.a].iter().all(|v| v.is_finite()) {
            return *self;
        }
        PickedColor { color: rules.apply(color), model: None }
    }

    /// The hex field's colour, a code of the rules' space; this value itself while the field shows it.
    pub(super) fn with_hex(&self, rgba: Rgba, rules: &Rules<'_>) -> PickedColor {
        if rules.exact_rgb.is_none() && rgba == self.hex(rules) {
            return *self;
        }
        let color = rules.space.held(Srgba::from(rgba));
        self.with_color(if rules.exact_rgb.is_some() { color.with_alpha(self.color.a) } else { color }, rules)
    }

    /// The code the hex field shows: the colour in the rules' space.
    pub(super) fn hex(&self, rules: &Rules<'_>) -> Rgba {
        rules.space.shown(self.color).to_rgba()
    }

    /// The hex field's commit of typed digits (a code of the rules' space) whose draft already applied: the typed
    /// colour through the rules, once. The draft stays, with its values, while that is exactly the colour it already
    /// is (so a host constraint that is not idempotent does not apply twice), or while the digits are the ones it
    /// shows and the rules leave it as it is (an unchanged field keeps a colour between two 8-bit steps). Otherwise the
    /// typed colour commits, snapped by Only Web Colors, and with exact RGB at the typed 8-bit value and the current
    /// alpha.
    pub(super) fn with_typed_hex(&self, rgba: Rgba, rules: &Rules<'_>) -> PickedColor {
        let typed = rules.space.held(Srgba::from(rgba));
        let committed = self.with_color(if rules.exact_rgb.is_some() { typed.with_alpha(self.color.a) } else { typed }, rules);
        let unchanged = rules.exact_rgb.is_none() && rgba == self.hex(rules) && rules.apply(self.color) == self.color;
        if committed.color == self.color || unchanged { *self } else { committed }
    }

    /// The alpha in percent.
    pub(super) fn alpha_percent(&self) -> f64 {
        f64::from(self.color.a) * 100.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_theme::FloatRgbModel;
    use craft_ui::testing::trial;

    #[trial]
    fn exact_rgb_identity_reset_and_explicit_sdr_edits_use_actual_components() {
        let model = FloatRgbModel::raw();
        let rules = Rules { web: false, constrain: None, exact_rgb: Some(&model), space: ShownSpace::Encoded, given: [None; 3] };
        let color = Srgba::rgb(2.0, 0.1234567, -0.25).with_alpha(0.37);
        let stale = ModelValues::new("rgb", &[3.0, 0.1234567, -0.25]);
        let picked = PickedColor { color, model: Some(stale) };
        assert!(model.to_srgb(&stale.values).same_rgb8(color));
        assert_eq!(picked.values_in(&model).values[0], 2.0, "an equal projection cannot reuse stale raw values");
        assert_eq!(picked.through(&rules).color, color, "restoring the opening color retains its raw components");
        for invalid in [f64::NAN, f64::INFINITY, f64::MAX] {
            assert_eq!(picked.with_channel(&model, 0, invalid, &rules), picked);
            assert_eq!(picked.with_color(color.with_alpha(invalid as f32), &rules), picked);
        }
        let hex = picked.with_hex(color.to_rgba(), &rules);
        assert_eq!(hex.color.to_rgb_array(), Srgba::from(color.to_rgba()).to_rgb_array());
        assert_eq!(hex.color.a, color.a);
        assert!(hex.model.is_none());
        let web_source =
            PickedColor { color: Srgba::rgb(2.0, 0.0, -0.25).with_alpha(0.37), model: Some(ModelValues::new("rgb", &[2.0, 0.0, -0.25])) };
        let web = web_source.through(&Rules { web: true, ..rules.clone() });
        assert!(web.color.same_rgb8(web_source.color), "this pair deliberately has the same SDR projection");
        assert_ne!(web.color, web_source.color);
        assert!(web.model.is_none(), "a Web clamp invalidates raw metadata even at an equal projection");
        let bounded = FloatRgbModel::bounded();
        let bounded_rules = Rules { web: false, constrain: None, exact_rgb: Some(&bounded), space: ShownSpace::Encoded, given: [None; 3] };
        assert_eq!(picked.through(&bounded_rules).color, Srgba::rgb(1.0, 0.1234567, 0.0).with_alpha(0.37));
    }
}

#[cfg(test)]
pub(crate) mod exact_review_tests {
    use super::*;
    use craft_theme::{FloatRgbModel, HsbModel, LabModel, RgbModel};
    use craft_ui::testing::trial;

    #[trial]
    fn raw_rgb_metadata_is_converted_before_an_sdr_strip_edit() {
        let rgb = FloatRgbModel::raw();
        let rules = Rules { web: false, constrain: None, exact_rgb: Some(&rgb), space: ShownSpace::Encoded, given: [None; 3] };
        let color = Srgba::rgb(-255.0, -255.0, -255.0).with_alpha(0.37);
        let picked = PickedColor { color, model: Some(rgb.from_srgb(color)) };
        let mut values = picked.area_values(&RgbModel, &rules);
        values.values[0] = 127.5;
        let edited = picked.with_area_values(&values, &RgbModel, &[0], &rules);
        assert_eq!(edited.color.to_rgb_array(), [0.5, -255.0, -255.0]);
        assert_eq!(edited.color.a, color.a);
        // The Red strip preserves both untouched components, including an overflowing legacy conversion and a
        // finite value whose multiply-and-divide conversion rounds to a different f32.
        for untouched in [f32::MAX, -f32::MAX, 0.123456] {
            let color = Srgba::rgb(0.25, untouched, -0.123456).with_alpha(0.37);
            let picked = PickedColor { color, model: Some(rgb.from_srgb(color)) };
            let mut values = picked.area_values(&RgbModel, &rules);
            values.values[0] = 127.5;
            let strip = picked.with_area_values(&values, &RgbModel, &[0], &rules);
            assert_eq!(strip.color.to_rgb_array(), [0.5, untouched, color.b]);
            assert_eq!(strip.color.a, color.a);
            assert_eq!(strip.values_in(&rgb).values[..3], [0.5, untouched, color.b]);
            // The Red/Blue area can update both coordinates, or only one coordinate with an arrow key.
            let one_axis = picked.with_area_values(&values, &RgbModel, &[0, 2], &rules);
            assert_eq!(one_axis.color, strip.color);
            values.values[2] = 63.75;
            let area = picked.with_area_values(&values, &RgbModel, &[0, 2], &rules);
            assert_eq!(area.color.to_rgb_array(), [0.5, untouched, 0.25]);
            assert_eq!(area.color.a, color.a);
        }
        let hsb_values = HsbModel.from_srgb(Srgba::rgb(0.3, 0.4, 0.5));
        assert_eq!(
            picked.with_area_values(&hsb_values, &HsbModel, &[1, 2], &rules),
            picked.with_values(&hsb_values, &HsbModel, &rules),
            "non-RGB area conversions keep the existing behavior"
        );
        let legacy = Rules { exact_rgb: None, ..rules };
        assert_eq!(picked.area_values(&RgbModel, &legacy), picked.values_in(&RgbModel), "default metadata retention is unchanged");
        assert_eq!(
            picked.with_area_values(&values, &RgbModel, &[0], &legacy),
            picked.with_values(&values, &RgbModel, &legacy),
            "default area edits keep the existing behavior"
        );
    }

    #[trial]
    fn alpha_edits_keep_metadata_only_while_rgb_is_unchanged_by_rules() {
        let rgb = FloatRgbModel::raw();
        let picked = PickedColor { color: Srgba::rgb(2.0, 0.0, -0.25), model: Some(ModelValues::new("rgb", &[2.0, 0.0, -0.25])) };
        let rules = Rules { web: false, constrain: None, exact_rgb: Some(&rgb), space: ShownSpace::Encoded, given: [None; 3] };
        let alpha = picked.with_alpha(50.0, &rules);
        assert_eq!(alpha.color.to_rgb_array(), picked.color.to_rgb_array());
        assert_eq!(alpha.model, picked.model);
        assert_eq!(alpha.color.a, 0.5);
        let snapped = picked.with_alpha(50.0, &Rules { web: true, ..rules.clone() });
        assert_eq!(snapped.color.to_rgb_array(), [1.0, 0.0, 0.0]);
        assert!(snapped.model.is_none());
        let constrained = picked.with_alpha(50.0, &Rules { constrain: Some(ColorConstraint::new(|c| c.with_alpha(0.25))), ..rules });
        assert_eq!(constrained.model, picked.model, "alpha-only constraints do not invalidate RGB metadata");
        assert_eq!(constrained.color.a, 0.25);
    }
    #[trial]
    fn a_typed_hex_commit_applies_the_rules_once_and_keeps_exact_rgb_digits() {
        let twice = Rules {
            web: false,
            constrain: Some(ColorConstraint::new(|c| Srgba { r: c.r * 0.999, ..c })),
            exact_rgb: None,
            space: ShownSpace::Encoded,
            given: [None; 3],
        };
        let draft = PickedColor::rgb(Srgba::rgb(0.0, 0.0, 0.0)).with_hex(Srgba::rgb(1.0, 0.0, 0.0).to_rgba(), &twice);
        let committed = draft.with_typed_hex(Srgba::rgb(1.0, 0.0, 0.0).to_rgba(), &twice);
        assert_eq!(committed.color.to_hex(), draft.color.to_hex(), "the constraint applies once: the draft's ff0000 stays");
        let unconstrained = PickedColor::rgb(Srgba::rgb(1.0, 0.0, 0.0));
        let constrained = unconstrained.with_typed_hex(Srgba::rgb(1.0, 0.0, 0.0).to_rgba(), &twice);
        assert_ne!(constrained.color, unconstrained.color, "a colour the constraint moves commits moved, though its digits are the same");
        let between = PickedColor::rgb(Srgba::rgb(0.5, 0.25, 0.75));
        let plain = Rules { web: false, constrain: None, exact_rgb: None, space: ShownSpace::Encoded, given: [None; 3] };
        assert_eq!(between.with_typed_hex(between.color.to_rgba(), &plain), between, "unchanged digits keep a colour between 8-bit steps");
        let web = Rules { web: true, constrain: None, exact_rgb: None, space: ShownSpace::Encoded, given: [None; 3] };
        let typed = Srgba::from_hex("#123456").expect("a colour");
        let unsnapped = PickedColor::rgb(typed);
        assert_eq!(unsnapped.with_typed_hex(typed.to_rgba(), &web).color.to_hex(), "#003366", "Only Web Colors snaps the commit");
        let rgb = FloatRgbModel::raw();
        let exact = Rules { web: false, constrain: None, exact_rgb: Some(&rgb), space: ShownSpace::Encoded, given: [None; 3] };
        let float = PickedColor { color: Srgba::rgb(0.534, 0.0, 0.0).with_alpha(0.4), model: None };
        let committed = float.with_typed_hex(float.color.to_rgba(), &exact);
        assert_eq!(committed.color.to_rgb_array(), Srgba::from(float.color.to_rgba()).to_rgb_array(), "exact RGB commits the typed digits");
        assert_eq!(committed.color.a, 0.4);
    }

    /// Values given with a color are shown for that color in their own model only: another color, the linear space and
    /// a float RGB model convert, and the RGB area does not take RGB values that are in the host's units.
    #[trial]
    fn given_values_are_shown_for_their_own_color_and_model() {
        let color = Srgba::rgb(0.0, 0.0, 1.0);
        let lab = PickedColor { color, model: Some(ModelValues::new(LabModel.id(), &[40.0, 20.0, -30.0])) };
        let rgb = PickedColor { color, model: Some(ModelValues::new(RgbModel.id(), &[10.0, 20.0, 30.0])) };
        let rules = Rules { web: false, constrain: None, exact_rgb: None, space: ShownSpace::Encoded, given: [Some(rgb), Some(lab), None] };
        assert_eq!(Some(lab.shown_values(&LabModel, &rules)), lab.model);
        assert_eq!(Some(lab.area_values(&LabModel, &rules)), lab.model);
        assert_eq!(Some(rgb.shown_values(&RgbModel, &rules)), rgb.model);
        assert_eq!(rgb.area_values(&RgbModel, &rules), RgbModel.from_srgb(color));
        assert_eq!(lab.shown_values(&HsbModel, &rules), HsbModel.from_srgb(color));

        let infinite_values = ModelValues::new(LabModel.id(), &[40.0, 20.0, f32::INFINITY]);
        let infinite = PickedColor { color, model: Some(infinite_values) };
        let with_infinite = Rules { given: [Some(infinite), None, None], ..rules.clone() };
        assert_eq!(infinite.shown_values(&LabModel, &with_infinite), LabModel.from_srgb(color));

        let matching = PickedColor { color: LabModel.to_srgb(&infinite_values.values), ..infinite };
        let converted = LabModel.from_srgb(matching.color);
        let with_matching = Rules { given: [Some(matching), None, None], ..rules.clone() };
        let without_given = Rules { given: [None; 3], ..rules.clone() };
        assert_eq!(matching.shown_values(&LabModel, &with_matching), converted);
        assert_eq!(matching.shown_values(&LabModel, &without_given), converted);

        let moved = PickedColor { color: Srgba::rgb(1.0, 0.0, 0.0), ..lab };
        assert_eq!(moved.shown_values(&LabModel, &rules), LabModel.from_srgb(moved.color));
        let linear = Rules { space: ShownSpace::Linear, ..rules.clone() };
        assert_eq!(lab.shown_values(&LabModel, &linear), LabModel.from_srgb(ShownSpace::Linear.shown(color)));
        let float = FloatRgbModel::raw();
        assert_eq!(rgb.shown_values(&float, &rules), float.from_srgb(color));
    }

    #[trial]
    fn unedited_channels_round_as_their_fields_show_them() {
        let values = ModelValues::new(HsbModel.id(), &[44.5, 50.0, 50.0]);
        let picked = PickedColor { color: HsbModel.to_srgb(&values.values), model: Some(values) };
        let rules = Rules { web: false, constrain: None, exact_rgb: None, space: ShownSpace::Encoded, given: [None; 3] };
        let hue = ChannelRule::in_model(&HsbModel, &HsbModel.channels()[0]);
        let shown = format!("{:.*}", usize::from(hue.decimals), 44.5f64);
        let edited = picked.with_channel_as_shown(&HsbModel, 2, 60.0, &rules);
        assert_eq!(edited.values_in(&HsbModel).values[0].to_string(), shown, "the hue keeps the value its field shows");
    }
}
