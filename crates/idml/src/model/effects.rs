//! The IDML transparency/effect settings found on page items and object styles.

use craft_xml::{El, Local, Node};

use super::Values;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropShadowValues {
    pub mode: Option<String>,
    pub x_offset: Option<f64>,
    pub y_offset: Option<f64>,
    pub color: Option<String>,
    pub opacity: Option<f64>,
    pub size: Option<f64>,
    pub spread: Option<f64>,
    pub blend_mode: Option<String>,
}

impl DropShadowValues {
    pub fn to_el(&self) -> El {
        let mut element = El::new("DropShadowSetting");
        if let Some(value) = &self.mode {
            element.set_attr("Mode", value);
        }
        for (key, value) in
            [("XOffset", self.x_offset), ("YOffset", self.y_offset), ("Size", self.size), ("Spread", self.spread), ("Opacity", self.opacity)]
        {
            if let Some(value) = value {
                element.set_attr(key, crate::value::num(value));
            }
        }
        if let Some(value) = &self.blend_mode {
            element.set_attr("BlendMode", value);
        }
        if let Some(value) = &self.color {
            element.set_attr("EffectColor", value);
        }
        element
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatherValues {
    pub mode: Option<String>,
    pub width: Option<f64>,
    pub choke_amount: Option<f64>,
    pub corner_type: Option<String>,
}

impl FeatherValues {
    pub fn to_el(&self) -> El {
        let mut element = El::new("FeatherSetting");
        if let Some(value) = &self.mode {
            element.set_attr("Mode", value);
        }
        for (key, value) in [("Width", self.width), ("ChokeAmount", self.choke_amount)] {
            if let Some(value) = value {
                element.set_attr(key, crate::value::num(value));
            }
        }
        if let Some(value) = &self.corner_type {
            element.set_attr("CornerType", value);
        }
        element
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpacityStopValues {
    pub location: Option<f64>,
    pub opacity: Option<f64>,
}

impl OpacityStopValues {
    pub fn to_el(&self, self_id: &str, midpoint: bool) -> El {
        let mut element = El::new("OpacityGradientStop").with_attr("Self", self_id);
        if let Some(value) = self.opacity {
            element.set_attr("Opacity", crate::value::num(value));
        }
        if let Some(value) = self.location {
            element.set_attr("Location", crate::value::num(value));
        }
        if midpoint {
            element.set_attr("Midpoint", "50");
        }
        element
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GradientFeatherValues {
    pub applied: bool,
    pub radial: bool,
    pub angle: Option<f64>,
    pub length: Option<f64>,
    pub start: Option<[f64; 2]>,
    pub stops: Vec<OpacityStopValues>,
}

impl GradientFeatherValues {
    pub fn to_el(&self, id_prefix: &str) -> El {
        self.to_el_in(id_prefix, "TransparencySetting")
    }

    /// The setting as a child of `parent` (`TransparencySetting`, `FillTransparencySetting`, ...),
    /// whose name goes into the stops' ids so the settings of several levels keep unique ids.
    pub fn to_el_in(&self, id_prefix: &str, parent: &str) -> El {
        let mut element =
            El::new("GradientFeatherSetting").with_attr("Applied", "true").with_attr("Type", if self.radial { "Radial" } else { "Linear" });
        if let Some(value) = self.angle {
            element.set_attr("Angle", crate::value::num(value));
        }
        if let Some(value) = self.length {
            element.set_attr("Length", crate::value::num(value));
        }
        if let Some([x, y]) = self.start {
            element.set_attr("GradientStart", format!("{} {}", crate::value::num(x), crate::value::num(y)));
        }
        for (index, stop) in self.stops.iter().enumerate() {
            let stop_id = format!("{id_prefix}{parent}1GradientFeatherSetting1OpacityGradientStop{index}");
            element.push(stop.to_el(&stop_id, index > 0));
        }
        element
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DirectionalFeatherValues {
    pub applied: bool,
    pub widths: [Option<f64>; 4],
}

impl DirectionalFeatherValues {
    pub fn to_el(&self) -> El {
        let mut element = El::new("DirectionalFeatherSetting").with_attr("Applied", "true");
        for (key, value) in
            [("LeftWidth", self.widths[1]), ("RightWidth", self.widths[3]), ("TopWidth", self.widths[0]), ("BottomWidth", self.widths[2])]
        {
            if let Some(value) = value {
                element.set_attr(key, crate::value::num(value));
            }
        }
        element
    }
}

/// An `InnerShadowSetting`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InnerShadowValues {
    pub applied: bool,
    pub blend_mode: Option<String>,
    pub color: Option<String>,
    pub opacity: Option<f64>,
    pub angle: Option<f64>,
    pub distance: Option<f64>,
    pub use_global_light: Option<bool>,
    pub choke_amount: Option<f64>,
    pub size: Option<f64>,
}

impl InnerShadowValues {
    pub fn to_el(&self) -> El {
        let mut element = applied_el("InnerShadowSetting", self.applied);
        set_strs(&mut element, [("BlendMode", &self.blend_mode), ("EffectColor", &self.color)]);
        set_nums(
            &mut element,
            [("Opacity", self.opacity), ("Angle", self.angle), ("Distance", self.distance), ("ChokeAmount", self.choke_amount), ("Size", self.size)],
        );
        set_bool(&mut element, "UseGlobalLight", self.use_global_light);
        element
    }

    fn from_values(values: &Values) -> Self {
        Self {
            applied: values.boolean("Applied") == Some(true),
            blend_mode: values.prop("BlendMode"),
            color: values.prop("EffectColor"),
            opacity: values.num("Opacity"),
            angle: values.num("Angle"),
            distance: values.num("Distance"),
            use_global_light: values.boolean("UseGlobalLight"),
            choke_amount: values.num("ChokeAmount"),
            size: values.num("Size"),
        }
    }
}

/// An `OuterGlowSetting`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OuterGlowValues {
    pub applied: bool,
    pub blend_mode: Option<String>,
    pub color: Option<String>,
    pub opacity: Option<f64>,
    /// `Softer` or `Precise`.
    pub technique: Option<String>,
    pub spread: Option<f64>,
    pub size: Option<f64>,
}

impl OuterGlowValues {
    pub fn to_el(&self) -> El {
        let mut element = applied_el("OuterGlowSetting", self.applied);
        set_strs(&mut element, [("BlendMode", &self.blend_mode), ("EffectColor", &self.color), ("Technique", &self.technique)]);
        set_nums(&mut element, [("Opacity", self.opacity), ("Spread", self.spread), ("Size", self.size)]);
        element
    }

    fn from_values(values: &Values) -> Self {
        Self {
            applied: values.boolean("Applied") == Some(true),
            blend_mode: values.prop("BlendMode"),
            color: values.prop("EffectColor"),
            opacity: values.num("Opacity"),
            technique: values.prop("Technique"),
            spread: values.num("Spread"),
            size: values.num("Size"),
        }
    }
}

/// An `InnerGlowSetting`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InnerGlowValues {
    pub applied: bool,
    pub blend_mode: Option<String>,
    pub color: Option<String>,
    pub opacity: Option<f64>,
    /// `Softer` or `Precise`.
    pub technique: Option<String>,
    /// InDesign's "Choke" for Inner Glow is written as `Spread` in IDML.
    pub spread: Option<f64>,
    pub size: Option<f64>,
    /// `EdgeSourced` or `CenterSourced`.
    pub source: Option<String>,
}

impl InnerGlowValues {
    pub fn to_el(&self) -> El {
        let mut element = applied_el("InnerGlowSetting", self.applied);
        set_strs(
            &mut element,
            [("BlendMode", &self.blend_mode), ("EffectColor", &self.color), ("Technique", &self.technique), ("Source", &self.source)],
        );
        set_nums(&mut element, [("Opacity", self.opacity), ("Spread", self.spread), ("Size", self.size)]);
        element
    }

    fn from_values(values: &Values) -> Self {
        Self {
            applied: values.boolean("Applied") == Some(true),
            blend_mode: values.prop("BlendMode"),
            color: values.prop("EffectColor"),
            opacity: values.num("Opacity"),
            technique: values.prop("Technique"),
            spread: values.num("Spread"),
            size: values.num("Size"),
            source: values.prop("Source"),
        }
    }
}

/// A `BevelAndEmbossSetting`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BevelAndEmbossValues {
    pub applied: bool,
    /// `InnerBevel`, `OuterBevel`, `Emboss` or `PillowEmboss`.
    pub style: Option<String>,
    pub size: Option<f64>,
    pub depth: Option<f64>,
    pub angle: Option<f64>,
    pub use_global_light: Option<bool>,
    pub highlight_color: Option<String>,
    pub highlight_opacity: Option<f64>,
    pub shadow_color: Option<String>,
    pub shadow_opacity: Option<f64>,
}

impl BevelAndEmbossValues {
    pub fn to_el(&self) -> El {
        let mut element = applied_el("BevelAndEmbossSetting", self.applied);
        set_strs(&mut element, [("Style", &self.style), ("HighlightColor", &self.highlight_color), ("ShadowColor", &self.shadow_color)]);
        set_nums(
            &mut element,
            [
                ("Size", self.size),
                ("Depth", self.depth),
                ("Angle", self.angle),
                ("HighlightOpacity", self.highlight_opacity),
                ("ShadowOpacity", self.shadow_opacity),
            ],
        );
        set_bool(&mut element, "UseGlobalLight", self.use_global_light);
        element
    }

    fn from_values(values: &Values) -> Self {
        Self {
            applied: values.boolean("Applied") == Some(true),
            style: values.prop("Style"),
            size: values.num("Size"),
            depth: values.num("Depth"),
            angle: values.num("Angle"),
            use_global_light: values.boolean("UseGlobalLight"),
            highlight_color: values.prop("HighlightColor"),
            highlight_opacity: values.num("HighlightOpacity"),
            shadow_color: values.prop("ShadowColor"),
            shadow_opacity: values.num("ShadowOpacity"),
        }
    }
}

/// A `SatinSetting`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SatinValues {
    pub applied: bool,
    pub blend_mode: Option<String>,
    pub color: Option<String>,
    pub opacity: Option<f64>,
    pub angle: Option<f64>,
    pub distance: Option<f64>,
    pub size: Option<f64>,
    pub invert_effect: Option<bool>,
}

impl SatinValues {
    pub fn to_el(&self) -> El {
        let mut element = applied_el("SatinSetting", self.applied);
        set_strs(&mut element, [("BlendMode", &self.blend_mode), ("EffectColor", &self.color)]);
        set_nums(&mut element, [("Opacity", self.opacity), ("Angle", self.angle), ("Distance", self.distance), ("Size", self.size)]);
        set_bool(&mut element, "InvertEffect", self.invert_effect);
        element
    }

    fn from_values(values: &Values) -> Self {
        Self {
            applied: values.boolean("Applied") == Some(true),
            blend_mode: values.prop("BlendMode"),
            color: values.prop("EffectColor"),
            opacity: values.num("Opacity"),
            angle: values.num("Angle"),
            distance: values.num("Distance"),
            size: values.num("Size"),
            invert_effect: values.boolean("InvertEffect"),
        }
    }
}

fn applied_el(name: &str, applied: bool) -> El {
    El::new(name).with_attr("Applied", if applied { "true" } else { "false" })
}

fn set_strs<const N: usize>(element: &mut El, values: [(&str, &Option<String>); N]) {
    for (key, value) in values {
        if let Some(value) = value {
            element.set_attr(key, value);
        }
    }
}

fn set_nums<const N: usize>(element: &mut El, values: [(&str, Option<f64>); N]) {
    for (key, value) in values {
        if let Some(value) = value {
            element.set_attr(key, crate::value::num(value));
        }
    }
}

fn set_bool(element: &mut El, key: &str, value: Option<bool>) {
    if let Some(value) = value {
        element.set_attr(key, if value { "true" } else { "false" });
    }
}

/// A typed view of an IDML `TransparencySetting` and its effect elements.
///
/// It leaves out part of the effects' attributes, such as `Noise` and the gradient feather's
/// midpoints. To keep those too, read [`EffectAttributes`] from the same element and write it onto
/// the element this type returns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransparencySetting {
    pub blend_mode: Option<String>,
    pub opacity: Option<f64>,
    pub drop_shadow: Option<DropShadowValues>,
    pub feather: Option<FeatherValues>,
    pub gradient_feather: Option<GradientFeatherValues>,
    pub directional_feather: Option<DirectionalFeatherValues>,
    pub inner_shadow: Option<InnerShadowValues>,
    pub outer_glow: Option<OuterGlowValues>,
    pub inner_glow: Option<InnerGlowValues>,
    pub bevel_and_emboss: Option<BevelAndEmbossValues>,
    pub satin: Option<SatinValues>,
}

impl TransparencySetting {
    pub fn to_el(&self, id_prefix: &str) -> El {
        self.to_el_named("TransparencySetting", id_prefix)
    }

    /// The setting written as the element `name`: `TransparencySetting` for the object, or
    /// `FillTransparencySetting`, `StrokeTransparencySetting` or `ContentTransparencySetting` for
    /// one part of it. All four hold the same children.
    pub fn to_el_named(&self, name: &str, id_prefix: &str) -> El {
        let mut element = El::new(name);
        if self.blend_mode.is_some() || self.opacity.is_some() {
            let mut blending = El::new("BlendingSetting");
            if let Some(value) = &self.blend_mode {
                blending.set_attr("BlendMode", value);
            }
            if let Some(value) = self.opacity {
                blending.set_attr("Opacity", crate::value::num(value));
            }
            element.push(blending);
        }
        if let Some(effect) = &self.drop_shadow {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.feather {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.inner_shadow {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.outer_glow {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.inner_glow {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.bevel_and_emboss {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.satin {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.directional_feather {
            element.push(effect.to_el());
        }
        if let Some(effect) = &self.gradient_feather {
            element.push(effect.to_el_in(id_prefix, name));
        }
        element
    }

    pub fn from_el(el: &El) -> Self {
        let child = |name: &str| el.child(Local(name));
        let blending = child("BlendingSetting").map(Values::of);
        let drop_shadow = child("DropShadowSetting").map(|el| {
            let values = Values::of(el);
            DropShadowValues {
                mode: values.get("Mode").map(str::to_owned),
                x_offset: values.num("XOffset"),
                y_offset: values.num("YOffset"),
                color: values.get("EffectColor").map(str::to_owned),
                opacity: values.num("Opacity"),
                size: values.num("Size"),
                spread: values.num("Spread"),
                blend_mode: values.get("BlendMode").map(str::to_owned),
            }
        });
        let feather = child("FeatherSetting").map(|el| {
            let values = Values::of(el);
            FeatherValues {
                mode: values.get("Mode").map(str::to_owned),
                width: values.num("Width"),
                choke_amount: values.num("ChokeAmount"),
                corner_type: values.get("CornerType").map(str::to_owned),
            }
        });
        let gradient_feather = child("GradientFeatherSetting").map(|el| {
            let values = Values::of(el);
            let start = values
                .prop("GradientStart")
                .and_then(|value| value.split_whitespace().map(|part| part.parse::<f64>().ok().filter(|n| n.is_finite())).collect::<Option<Vec<_>>>())
                .and_then(|parts| <[f64; 2]>::try_from(parts).ok());
            GradientFeatherValues {
                applied: values.boolean("Applied") == Some(true),
                radial: values.get("Type") == Some("Radial"),
                angle: values.num("Angle"),
                length: values.num("Length"),
                start,
                stops: el
                    .elements()
                    .filter(|stop| stop.local() == "OpacityGradientStop")
                    .map(|stop| {
                        let values = Values::of(stop);
                        OpacityStopValues { location: values.num("Location"), opacity: values.num("Opacity") }
                    })
                    .collect(),
            }
        });
        let directional_feather = child("DirectionalFeatherSetting").map(|el| {
            let values = Values::of(el);
            DirectionalFeatherValues {
                applied: values.boolean("Applied") == Some(true),
                widths: [values.num("TopWidth"), values.num("LeftWidth"), values.num("BottomWidth"), values.num("RightWidth")],
            }
        });
        Self {
            blend_mode: blending.as_ref().and_then(|values| values.get("BlendMode").map(str::to_owned)),
            opacity: blending.as_ref().and_then(|values| values.num("Opacity")),
            drop_shadow,
            feather,
            gradient_feather,
            directional_feather,
            inner_shadow: child("InnerShadowSetting").map(|el| InnerShadowValues::from_values(&Values::of(el))),
            outer_glow: child("OuterGlowSetting").map(|el| OuterGlowValues::from_values(&Values::of(el))),
            inner_glow: child("InnerGlowSetting").map(|el| InnerGlowValues::from_values(&Values::of(el))),
            bevel_and_emboss: child("BevelAndEmbossSetting").map(|el| BevelAndEmbossValues::from_values(&Values::of(el))),
            satin: child("SatinSetting").map(|el| SatinValues::from_values(&Values::of(el))),
        }
    }
}

/// A group's Isolate Blending and Knockout Group: the `IsolateBlending` and `KnockoutGroup`
/// attributes on the `BlendingSetting` of its `TransparencySetting`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlendingGroup {
    pub isolate_blending: Option<bool>,
    pub knockout_group: Option<bool>,
}

impl BlendingGroup {
    /// The flags of a `TransparencySetting` element.
    pub fn from_el(transparency: &El) -> Self {
        let blending = transparency.child(Local("BlendingSetting")).map(Values::of);
        BlendingGroup {
            isolate_blending: blending.as_ref().and_then(|values| values.boolean("IsolateBlending")),
            knockout_group: blending.as_ref().and_then(|values| values.boolean("KnockoutGroup")),
        }
    }

    /// Writes the flags that are set onto the `BlendingSetting` of `transparency`, adding that
    /// element as its first child when it has none.
    pub fn write(&self, transparency: &mut El) {
        if self.isolate_blending.is_none() && self.knockout_group.is_none() {
            return;
        }
        if transparency.child(Local("BlendingSetting")).is_none() {
            transparency.children.insert(0, Node::El(El::new("BlendingSetting")));
        }
        if let Some(blending) = transparency.child_mut(Local("BlendingSetting")) {
            set_bool(blending, "IsolateBlending", self.isolate_blending);
            set_bool(blending, "KnockoutGroup", self.knockout_group);
        }
    }
}

/// The effect attributes of a `TransparencySetting` that [`TransparencySetting`] leaves out, by
/// effect.
///
/// Read it with [`EffectAttributes::from_el`] from the element `TransparencySetting` was read from,
/// and write it with [`EffectAttributes::write`] onto the element `TransparencySetting` returns.
/// Names (blend modes, techniques, directions) and out-of-range numbers are kept as read; numbers
/// are written with at most nine decimals. A number that is not finite, or a flag other than `true`
/// or `false`, counts as absent.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectAttributes {
    pub drop_shadow: Option<DropShadowAttributes>,
    pub feather: Option<FeatherAttributes>,
    pub inner_shadow: Option<InnerShadowAttributes>,
    pub outer_glow: Option<OuterGlowAttributes>,
    pub inner_glow: Option<InnerGlowAttributes>,
    pub bevel_and_emboss: Option<BevelAndEmbossAttributes>,
    pub directional_feather: Option<DirectionalFeatherAttributes>,
    pub gradient_feather: Option<GradientFeatherAttributes>,
}

/// The attributes of a `DropShadowSetting` that [`DropShadowValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropShadowAttributes {
    pub noise: Option<f64>,
    pub knocked_out: Option<bool>,
    pub honor_other_effects: Option<bool>,
    pub use_global_light: Option<bool>,
}

/// The attributes of a `FeatherSetting` that [`FeatherValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatherAttributes {
    pub noise: Option<f64>,
}

/// The attributes of an `InnerShadowSetting` that [`InnerShadowValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InnerShadowAttributes {
    pub noise: Option<f64>,
}

/// The attributes of an `OuterGlowSetting` that [`OuterGlowValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OuterGlowAttributes {
    pub noise: Option<f64>,
}

/// The attributes of an `InnerGlowSetting` that [`InnerGlowValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InnerGlowAttributes {
    pub noise: Option<f64>,
}

/// The attributes of a `BevelAndEmbossSetting` that [`BevelAndEmbossValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BevelAndEmbossAttributes {
    /// Such as `SmoothContour`, `ChiselHard` or `ChiselSoft`.
    pub technique: Option<String>,
    /// `Up` or `Down`.
    pub direction: Option<String>,
    pub soften: Option<f64>,
    pub altitude: Option<f64>,
    pub highlight_blend_mode: Option<String>,
    pub shadow_blend_mode: Option<String>,
}

/// The attributes of a `DirectionalFeatherSetting` that [`DirectionalFeatherValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DirectionalFeatherAttributes {
    pub noise: Option<f64>,
    pub choke_amount: Option<f64>,
    pub angle: Option<f64>,
    /// Such as `LeadingEdge` or `AllEdges`.
    pub follow_shape_mode: Option<String>,
}

/// The attributes of a `GradientFeatherSetting` that [`GradientFeatherValues`] leaves out.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GradientFeatherAttributes {
    pub hilite_angle: Option<f64>,
    pub hilite_length: Option<f64>,
    /// The `Midpoint` of each opacity stop, in the order of the stops: where the midpoint between
    /// the stop before and this one lies, in percent of the way. The first stop has no midpoint, so
    /// its entry reads as `None` and is not written. A stop whose entry is `None` or missing keeps
    /// the midpoint it was written with; entries beyond the last stop are ignored.
    pub midpoints: Vec<Option<f64>>,
}

impl EffectAttributes {
    /// The attributes in a `TransparencySetting` element, or in the fill, stroke or content one. An
    /// effect that has none of them is `None`.
    pub fn from_el(transparency: &El) -> Self {
        fn part<T: Default + PartialEq>(transparency: &El, name: &str, read: impl FnOnce(&El, &Values) -> T) -> Option<T> {
            let element = transparency.child(Local(name))?;
            Some(read(element, &Values::of(element))).filter(|part| *part != T::default())
        }
        Self {
            drop_shadow: part(transparency, "DropShadowSetting", |_, values| DropShadowAttributes {
                noise: values.num("Noise"),
                knocked_out: values.boolean("KnockedOut"),
                honor_other_effects: values.boolean("HonorOtherEffects"),
                use_global_light: values.boolean("UseGlobalLight"),
            }),
            feather: part(transparency, "FeatherSetting", |_, values| FeatherAttributes { noise: values.num("Noise") }),
            inner_shadow: part(transparency, "InnerShadowSetting", |_, values| InnerShadowAttributes { noise: values.num("Noise") }),
            outer_glow: part(transparency, "OuterGlowSetting", |_, values| OuterGlowAttributes { noise: values.num("Noise") }),
            inner_glow: part(transparency, "InnerGlowSetting", |_, values| InnerGlowAttributes { noise: values.num("Noise") }),
            bevel_and_emboss: part(transparency, "BevelAndEmbossSetting", |_, values| BevelAndEmbossAttributes {
                technique: values.prop("Technique"),
                direction: values.prop("Direction"),
                soften: values.num("Soften"),
                altitude: values.num("Altitude"),
                highlight_blend_mode: values.prop("HighlightBlendMode"),
                shadow_blend_mode: values.prop("ShadowBlendMode"),
            }),
            directional_feather: part(transparency, "DirectionalFeatherSetting", |_, values| DirectionalFeatherAttributes {
                noise: values.num("Noise"),
                choke_amount: values.num("ChokeAmount"),
                angle: values.num("Angle"),
                follow_shape_mode: values.prop("FollowShapeMode"),
            }),
            gradient_feather: part(transparency, "GradientFeatherSetting", |element, values| {
                let stops = element.elements().filter(|stop| stop.local() == "OpacityGradientStop");
                let midpoints: Vec<_> =
                    stops.enumerate().map(|(index, stop)| if index == 0 { None } else { Values::of(stop).num("Midpoint") }).collect();
                GradientFeatherAttributes {
                    hilite_angle: values.num("HiliteAngle"),
                    hilite_length: values.num("HiliteLength"),
                    midpoints: if midpoints.iter().any(Option::is_some) { midpoints } else { Vec::new() },
                }
            }),
        }
    }

    /// Writes the attributes that are set onto the effect elements of `transparency`, replacing the
    /// ones there. Adds no element: an effect `transparency` lacks is skipped, so set it in
    /// [`TransparencySetting`] as well. An element read from a file may also hold a value in its
    /// `<Properties>`; that one is left as it is, and it wins when
    /// [`ObjectStyleStack::merged_child`] merges the element over a style's.
    pub fn write(&self, transparency: &mut El) {
        if let (Some(part), Some(element)) = (&self.drop_shadow, transparency.child_mut(Local("DropShadowSetting"))) {
            set_nums(element, [("Noise", part.noise)]);
            set_bool(element, "KnockedOut", part.knocked_out);
            set_bool(element, "HonorOtherEffects", part.honor_other_effects);
            set_bool(element, "UseGlobalLight", part.use_global_light);
        }
        if let (Some(part), Some(element)) = (&self.feather, transparency.child_mut(Local("FeatherSetting"))) {
            set_nums(element, [("Noise", part.noise)]);
        }
        if let (Some(part), Some(element)) = (&self.inner_shadow, transparency.child_mut(Local("InnerShadowSetting"))) {
            set_nums(element, [("Noise", part.noise)]);
        }
        if let (Some(part), Some(element)) = (&self.outer_glow, transparency.child_mut(Local("OuterGlowSetting"))) {
            set_nums(element, [("Noise", part.noise)]);
        }
        if let (Some(part), Some(element)) = (&self.inner_glow, transparency.child_mut(Local("InnerGlowSetting"))) {
            set_nums(element, [("Noise", part.noise)]);
        }
        if let (Some(part), Some(element)) = (&self.bevel_and_emboss, transparency.child_mut(Local("BevelAndEmbossSetting"))) {
            set_strs(
                element,
                [
                    ("Technique", &part.technique),
                    ("Direction", &part.direction),
                    ("HighlightBlendMode", &part.highlight_blend_mode),
                    ("ShadowBlendMode", &part.shadow_blend_mode),
                ],
            );
            set_nums(element, [("Soften", part.soften), ("Altitude", part.altitude)]);
        }
        if let (Some(part), Some(element)) = (&self.directional_feather, transparency.child_mut(Local("DirectionalFeatherSetting"))) {
            set_nums(element, [("Noise", part.noise), ("ChokeAmount", part.choke_amount), ("Angle", part.angle)]);
            set_strs(element, [("FollowShapeMode", &part.follow_shape_mode)]);
        }
        if let (Some(part), Some(element)) = (&self.gradient_feather, transparency.child_mut(Local("GradientFeatherSetting"))) {
            set_nums(element, [("HiliteAngle", part.hilite_angle), ("HiliteLength", part.hilite_length)]);
            let stops = element.elements_mut().filter(|stop| stop.local() == "OpacityGradientStop");
            for (stop, midpoint) in stops.zip(&part.midpoints).skip(1) {
                set_nums(stop, [("Midpoint", *midpoint)]);
            }
        }
    }
}

/// Resolved object-style chain used to inherit item-level IDML settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectStyleStack {
    chain: Vec<El>,
}

impl ObjectStyleStack {
    /// Resolves a style reference and its `BasedOn` chain (nearest first, cycle-safe, max 16).
    pub fn from_styles(styles: &[El], reference: Option<&str>, include_none: bool) -> Self {
        let find = |reference: &str| {
            styles.iter().find(|style| Values::of(style).self_id() == Some(reference)).or_else(|| {
                let normalized = if reference.starts_with("ObjectStyle/") {
                    reference.to_owned()
                } else {
                    format!("ObjectStyle/{}", crate::value::escape_id(reference.trim()))
                };
                styles.iter().find(|style| Values::of(style).self_id() == Some(normalized.as_str()))
            })
        };
        let mut chain = Vec::new();
        let mut next = reference.map(str::to_owned);
        while let Some(id) = next {
            let Some(style) = find(&id) else { break };
            let self_id = Values::of(style).self_id().map(str::to_owned);
            if chain.len() >= 16 || self_id.as_deref().is_some_and(|id| chain.iter().any(|entry: &El| Values::of(entry).self_id() == Some(id))) {
                break;
            }
            chain.push(style.clone());
            next = Values::of(style).prop("BasedOn").map(|base| {
                let base = base.trim();
                if base.starts_with("ObjectStyle/") { base.to_owned() } else { format!("ObjectStyle/{}", crate::value::escape_id(base)) }
            });
        }
        if include_none
            && !chain.iter().any(|style| Values::of(style).self_id() == Some("ObjectStyle/$ID/[None]"))
            && let Some(none) = find("ObjectStyle/$ID/[None]")
        {
            chain.push(none.clone());
        }
        Self { chain }
    }

    /// The resolved style elements, nearest first.
    pub fn styles(&self) -> &[El] {
        &self.chain
    }

    /// Merges an item's child over the corresponding elements in the resolved style chain.
    pub fn merged_child(&self, item: &El, name: &str) -> Option<El> {
        let category = match name {
            "TransparencySetting" => Some("ObjectStyleObjectEffectsCategorySettings"),
            "StrokeTransparencySetting" => Some("ObjectStyleStrokeEffectsCategorySettings"),
            "FillTransparencySetting" => Some("ObjectStyleFillEffectsCategorySettings"),
            "ContentTransparencySetting" => Some("ObjectStyleContentEffectsCategorySettings"),
            _ => None,
        };
        let enabled = |effect: &str| {
            let (Some(category), Some(flag)) = (category, effect_flag(effect)) else { return true };
            self.chain.iter().find_map(|style| style.child(Local(category)).and_then(|c| Values::of(c).get(flag).map(str::to_owned))).as_deref()
                != Some("false")
        };
        let mut result = None;
        for style in self.chain.iter().rev() {
            let Some(child) = style.child(Local(name)) else { continue };
            let mut child = child.clone();
            child.children.retain(|node| !matches!(node, Node::El(element) if !enabled(element.local())));
            match &mut result {
                Some(current) => overlay(current, &child, 0),
                None => result = Some(child),
            }
        }
        if let Some(child) = item.child(Local(name)) {
            match &mut result {
                Some(current) => overlay(current, child, 0),
                None => result = Some(child.clone()),
            }
        }
        result
    }

    /// Returns the drop-shadow and feather records enabled by the style's effect category.
    pub fn enabled_shadow_feather(&self) -> Option<El> {
        let category = self.chain.iter().find_map(|style| style.child(Local("ObjectStyleObjectEffectsCategorySettings")));
        let setting = |name: &str| self.chain.iter().find_map(|style| style.child(Local("TransparencySetting"))?.child(Local(name)).cloned());
        let mut result = El::new("TransparencySetting");
        let mut any = false;
        for (name, flag) in [("DropShadowSetting", "EnableDropShadow"), ("FeatherSetting", "EnableFeather")] {
            let element = setting(name);
            let on = match category {
                Some(category) => Values::of(category).get(flag) == Some("true"),
                None => element.as_ref().and_then(|element| Values::of(element).get("Mode").map(str::to_owned)).is_some_and(|mode| mode != "None"),
            };
            any |= on;
            if let (true, Some(element)) = (on, element) {
                result.push(element);
            }
        }
        any.then_some(result)
    }
}

fn effect_flag(effect: &str) -> Option<&'static str> {
    Some(match effect {
        "BlendingSetting" => "EnableTransparency",
        "DropShadowSetting" => "EnableDropShadow",
        "FeatherSetting" => "EnableFeather",
        "InnerShadowSetting" => "EnableInnerShadow",
        "OuterGlowSetting" => "EnableOuterGlow",
        "InnerGlowSetting" => "EnableInnerGlow",
        "BevelAndEmbossSetting" => "EnableBevelEmboss",
        "SatinSetting" => "EnableSatin",
        "DirectionalFeatherSetting" => "EnableDirectionalFeather",
        "GradientFeatherSetting" => "EnableGradientFeather",
        _ => return None,
    })
}

fn overlay(base: &mut El, top: &El, depth: usize) {
    if depth > 32 {
        *base = top.clone();
        return;
    }
    for (key, value) in &top.attrs {
        base.set_attr(key, value);
        if let Some(Node::El(properties)) = base.children.iter_mut().find(|node| matches!(node, Node::El(el) if el.local() == "Properties")) {
            properties.children.retain(|node| !matches!(node, Node::El(el) if el.local() == key));
        }
    }
    if let Some(properties) = top.child(Local("Properties")) {
        let names: Vec<&str> = properties.elements().map(El::local).collect();
        base.attrs.retain(|(key, _)| !names.contains(&key.as_str()));
    }
    let has_text = top.children.iter().any(|node| matches!(node, Node::Text(text) | Node::CData(text) if !text.trim().is_empty()));
    if has_text {
        base.children.retain(|node| !matches!(node, Node::Text(_) | Node::CData(_)));
    }
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for node in &top.children {
        match node {
            Node::El(child) => {
                let index = seen.entry(child.local()).or_insert(0);
                let slot = base
                    .children
                    .iter_mut()
                    .filter_map(|node| match node {
                        Node::El(el) if el.local() == child.local() => Some(el),
                        _ => None,
                    })
                    .nth(*index);
                *index += 1;
                match slot {
                    Some(slot) => overlay(slot, child, depth + 1),
                    None => base.children.push(node.clone()),
                }
            }
            Node::Text(_) | Node::CData(_) if has_text => base.children.push(node.clone()),
            Node::Text(_) | Node::CData(_) | Node::Comment(_) | Node::Pi { .. } => {}
        }
    }
}
