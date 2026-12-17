//! Editing a [`ThemeDef`]: [`Edit`] operations, [`diff`] between a saved theme and a draft, and
//! the revert of one [`Change`].
//!
//! A [`Key`] names one editable value of a theme. [`read`] and [`write`] are the only code that
//! knows where a value lives; edits, diffs and reverts all go through them. Every result is
//! checked with [`ThemeDef::validate`], so an edit is refused exactly where a theme file would be.
//!
//! The editor's compound edits are built here too, for every caller alike (the editor's panels, the CLI and agents):
//! [`role_edit`], [`seed_edit`] and [`shape_edit`] in a [`Scope`] and [`Modes`], [`seed_overrides`], [`base_diff`] and
//! [`copy_of`].

use crate::color::Rgba;
use crate::format::FormatErrors;
use crate::id::{AppIconSetId, AppId, IconPackId, ThemeId};
use crate::ramp::Mode;
use crate::theme::{
    AppOverrides, BasedOn, Contrast, ContrastIntent, EdgeSeed, ModePins, Pins, RadiusOffset, SeedOverrides, Seeds, ShapeSeed, ThemeDef, Variants,
};
use crate::tokens::{ColorToken, KnobShape, RadiusSet, StatusKind, WellShape};
use crate::values::{ColorSource, ControlDerivation};

/// One of the six seed colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum Seed {
    /// The grey family and its tint.
    Neutral,
    /// The accent hue.
    Accent,
    /// The `good` status hue.
    Good,
    /// The `warn` status hue.
    Warn,
    /// The `bad` status hue.
    Bad,
    /// The `info` status hue.
    Info,
}

impl Seed {
    /// Every seed, in the order a theme file lists them.
    pub const ALL: [Seed; 6] = [Seed::Neutral, Seed::Accent, Seed::Good, Seed::Warn, Seed::Bad, Seed::Info];

    fn get(self, seeds: &Seeds) -> Rgba {
        match self {
            Seed::Neutral => seeds.neutral,
            Seed::Accent => seeds.accent,
            Seed::Good => seeds.status.good,
            Seed::Warn => seeds.status.warn,
            Seed::Bad => seeds.status.bad,
            Seed::Info => seeds.status.info,
        }
    }

    fn set(self, seeds: &mut Seeds, color: Rgba) {
        match self {
            Seed::Neutral => seeds.neutral = color,
            Seed::Accent => seeds.accent = color,
            Seed::Good => seeds.status.good = color,
            Seed::Warn => seeds.status.warn = color,
            Seed::Bad => seeds.status.bad = color,
            Seed::Info => seeds.status.info = color,
        }
    }

    fn override_slot(self, o: &mut SeedOverrides) -> &mut Option<Rgba> {
        match self {
            Seed::Neutral => &mut o.neutral,
            Seed::Accent => &mut o.accent,
            Seed::Good => &mut o.status.good,
            Seed::Warn => &mut o.status.warn,
            Seed::Bad => &mut o.status.bad,
            Seed::Info => &mut o.status.info,
        }
    }
}

/// Which pin map of a theme an edit writes: the theme's own or an app's, Standard contrast or
/// High.
#[derive(Clone, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct PinSlot {
    /// The app whose section is written; `None` for the theme's own pins.
    pub app: Option<AppId>,
    /// Whether the map applies with high contrast only.
    pub high_contrast: bool,
}

impl PinSlot {
    /// The theme's own Standard-contrast pins.
    pub fn theme() -> PinSlot {
        PinSlot { app: None, high_contrast: false }
    }

    /// The theme's own high-contrast pins.
    pub fn theme_high_contrast() -> PinSlot {
        PinSlot { app: None, high_contrast: true }
    }

    /// Every slot a theme can hold: its own two, then two per app.
    fn all(theme: &ThemeDef) -> Vec<PinSlot> {
        let mut slots = vec![PinSlot::theme(), PinSlot::theme_high_contrast()];
        for id in theme.apps.keys() {
            slots.push(PinSlot { app: Some(id.clone()), high_contrast: false });
            slots.push(PinSlot { app: Some(id.clone()), high_contrast: true });
        }
        slots
    }

    fn pins<'a>(&self, theme: &'a ThemeDef) -> Option<&'a ModePins> {
        match &self.app {
            None if self.high_contrast => Some(&theme.high_contrast),
            None => Some(&theme.pins),
            Some(id) => theme.apps.get(id).map(|a| if self.high_contrast { &a.high_contrast } else { &a.pins }),
        }
    }

    /// The pins to write; an app's section is created when `create` is set.
    fn pins_mut<'a>(&self, theme: &'a mut ThemeDef, create: bool) -> Option<&'a mut ModePins> {
        match &self.app {
            None if self.high_contrast => Some(&mut theme.high_contrast),
            None => Some(&mut theme.pins),
            Some(id) => {
                if create && !theme.apps.contains_key(id) {
                    theme.apps.insert(id.clone(), AppOverrides::default());
                }
                theme.apps.get_mut(id).map(|a| if self.high_contrast { &mut a.high_contrast } else { &mut a.pins })
            }
        }
    }
}

/// A shape field of a theme and its value; `None` takes the Size preset's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeValue {
    /// [`ShapeSeed::radius`].
    Radius(Option<RadiusSet>),
    /// [`ShapeSeed::radius_offset`].
    RadiusOffset(Option<RadiusOffset>),
    /// [`ShapeSeed::button_radius`].
    ButtonRadius(Option<f32>),
    /// [`ShapeSeed::edge`].
    Edge(Option<EdgeSeed>),
    /// [`ShapeSeed::knob`].
    Knob(Option<KnobShape>),
    /// [`ShapeSeed::wells`].
    Wells(Option<WellShape>),
}

/// Which field of the shape a [`ShapeValue`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum ShapeField {
    /// [`ShapeSeed::radius`].
    Radius,
    /// [`ShapeSeed::radius_offset`].
    RadiusOffset,
    /// [`ShapeSeed::button_radius`].
    ButtonRadius,
    /// [`ShapeSeed::edge`].
    Edge,
    /// [`ShapeSeed::knob`].
    Knob,
    /// [`ShapeSeed::wells`].
    Wells,
}

impl ShapeField {
    /// Every shape field, in the order a theme file lists them.
    pub const ALL: [ShapeField; 6] =
        [ShapeField::Radius, ShapeField::RadiusOffset, ShapeField::ButtonRadius, ShapeField::Edge, ShapeField::Knob, ShapeField::Wells];

    pub(crate) fn get(self, s: &ShapeSeed) -> ShapeValue {
        match self {
            ShapeField::Radius => ShapeValue::Radius(s.radius),
            ShapeField::RadiusOffset => ShapeValue::RadiusOffset(s.radius_offset),
            ShapeField::ButtonRadius => ShapeValue::ButtonRadius(s.button_radius),
            ShapeField::Edge => ShapeValue::Edge(s.edge),
            ShapeField::Knob => ShapeValue::Knob(s.knob),
            ShapeField::Wells => ShapeValue::Wells(s.wells),
        }
    }
}

impl ShapeValue {
    /// The field this value belongs to.
    pub fn field(self) -> ShapeField {
        match self {
            ShapeValue::Radius(_) => ShapeField::Radius,
            ShapeValue::RadiusOffset(_) => ShapeField::RadiusOffset,
            ShapeValue::ButtonRadius(_) => ShapeField::ButtonRadius,
            ShapeValue::Edge(_) => ShapeField::Edge,
            ShapeValue::Knob(_) => ShapeField::Knob,
            ShapeValue::Wells(_) => ShapeField::Wells,
        }
    }

    /// The value of `field` left to the Size preset.
    pub(crate) fn unset(field: ShapeField) -> ShapeValue {
        match field {
            ShapeField::Radius => ShapeValue::Radius(None),
            ShapeField::RadiusOffset => ShapeValue::RadiusOffset(None),
            ShapeField::ButtonRadius => ShapeValue::ButtonRadius(None),
            ShapeField::Edge => ShapeValue::Edge(None),
            ShapeField::Knob => ShapeValue::Knob(None),
            ShapeField::Wells => ShapeValue::Wells(None),
        }
    }

    fn is_set(self) -> bool {
        match self {
            ShapeValue::Radius(v) => v.is_some(),
            ShapeValue::RadiusOffset(v) => v.is_some(),
            ShapeValue::ButtonRadius(v) => v.is_some(),
            ShapeValue::Edge(v) => v.is_some(),
            ShapeValue::Knob(v) => v.is_some(),
            ShapeValue::Wells(v) => v.is_some(),
        }
    }

    pub(crate) fn set(self, s: &mut ShapeSeed) {
        match self {
            ShapeValue::Radius(v) => s.radius = v,
            ShapeValue::RadiusOffset(v) => s.radius_offset = v,
            ShapeValue::ButtonRadius(v) => s.button_radius = v,
            ShapeValue::Edge(v) => s.edge = v,
            ShapeValue::Knob(v) => s.knob = v,
            ShapeValue::Wells(v) => s.wells = v,
        }
    }
}

pub(crate) const NO_SHAPE: ShapeSeed = ShapeSeed { radius: None, radius_offset: None, button_radius: None, edge: None, knob: None, wells: None };

/// A theme's name, variants, contrast intent, icon pack or app-icon set.
#[derive(Clone, Debug, PartialEq)]
pub enum Meta {
    /// [`ThemeDef::name`].
    Name(String),
    /// [`ThemeDef::author`]; `None` names no one.
    Author(Option<String>),
    /// [`ThemeDef::description`]; `None` removes it.
    Description(Option<String>),
    /// [`ThemeDef::variants`].
    Variants(Variants),
    /// [`ThemeDef::contrast_intent`].
    ContrastIntent(ContrastIntent),
    /// [`ThemeDef::icon_pack`]; `None` takes the suite's pack.
    IconPack(Option<IconPackId>),
    /// [`ThemeDef::app_icons`]; `None` shows each app's shipped icon.
    AppIcons(Option<AppIconSetId>),
}

/// What a pin map holds for one token: a colour, a reference to another token, or both (a
/// reference wins when resolving).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinEntry {
    /// The pinned colour.
    pub color: Option<Rgba>,
    /// The token whose final value this one takes.
    pub reference: Option<ColorToken>,
}

/// One editable value of a theme.
#[derive(Clone, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum Key {
    /// [`ThemeDef::name`].
    Name,
    /// [`ThemeDef::author`].
    Author,
    /// [`ThemeDef::description`].
    Description,
    /// [`ThemeDef::variants`].
    Variants,
    /// [`ThemeDef::contrast_intent`].
    ContrastIntent,
    /// [`ThemeDef::icon_pack`].
    IconPack,
    /// [`ThemeDef::app_icons`].
    AppIcons,
    /// A seed of [`ThemeDef::seeds`].
    Seed(Seed),
    /// A seed one mode replaces.
    ModeSeed(Mode, Seed),
    /// The pin of a token in one slot and mode.
    Pin(PinSlot, Mode, ColorToken),
    /// A field of [`ThemeDef::shape`].
    Shape(ShapeField),
    /// Whether the theme has a section for the app. [`diff`] does not list it: a section's content is listed by its own keys.
    AppSection(AppId),
    /// The control derivation of an app's section.
    AppControls(AppId),
    /// A field of an app's own shape.
    AppShape(AppId, ShapeField),
}

/// The value of a [`Key`].
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// The name.
    Name(String),
    /// The author or the description, as text.
    Text(String),
    /// The variants.
    Variants(Variants),
    /// The contrast intent.
    ContrastIntent(ContrastIntent),
    /// The icon pack.
    IconPack(IconPackId),
    /// The app-icon set.
    AppIcons(AppIconSetId),
    /// A seed colour, for [`Key::Seed`] and [`Key::ModeSeed`].
    Color(Rgba),
    /// A pin.
    Pin(PinEntry),
    /// A shape field; a field left to the Size preset is `None` inside.
    Shape(ShapeValue),
    /// An app section is present.
    Section,
    /// An app's control derivation.
    Controls(ControlDerivation),
}

/// One edit of a theme.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Sets a seed for every mode.
    SetSeed {
        /// Which seed.
        seed: Seed,
        /// Its new colour.
        color: Rgba,
    },
    /// Sets a seed for one mode only, or with `None` removes that mode's override.
    SetModeSeed {
        /// The mode.
        mode: Mode,
        /// Which seed.
        seed: Seed,
        /// Its colour in that mode.
        color: Option<Rgba>,
    },
    /// Pins a token to a colour, replacing a reference on that token in the slot.
    SetPin {
        /// The pin map.
        slot: PinSlot,
        /// The mode.
        mode: Mode,
        /// The token.
        token: ColorToken,
        /// The colour.
        color: Rgba,
    },
    /// Makes a token take another token's value, replacing a colour pin on it in the slot.
    SetReference {
        /// The pin map.
        slot: PinSlot,
        /// The mode.
        mode: Mode,
        /// The token that follows.
        token: ColorToken,
        /// The token followed.
        target: ColorToken,
    },
    /// Removes a token's pin and reference from the slot, back to the derived value.
    ClearPin {
        /// The pin map.
        slot: PinSlot,
        /// The mode.
        mode: Mode,
        /// The token.
        token: ColorToken,
    },
    /// Sets one shape field.
    SetShape(ShapeValue),
    /// Sets the name, variants, contrast intent or icon pack.
    SetMeta(Meta),
    /// Adds an empty section for an app.
    AddApp(AppId),
    /// Removes an app's section with everything in it.
    RemoveApp(AppId),
    /// Sets an app's control derivation.
    SetAppControls {
        /// The app.
        app: AppId,
        /// The derivation.
        controls: ControlDerivation,
    },
    /// Sets one field of an app's own shape.
    SetAppShape {
        /// The app.
        app: AppId,
        /// The value.
        value: ShapeValue,
    },
}

impl Edit {
    /// The value the edit writes: the key [`diff`] reports for it.
    pub fn key(&self) -> Key {
        self.target().0
    }

    fn target(&self) -> (Key, Option<Value>) {
        match self {
            Edit::SetSeed { seed, color } => (Key::Seed(*seed), Some(Value::Color(*color))),
            Edit::SetModeSeed { mode, seed, color } => (Key::ModeSeed(*mode, *seed), color.map(Value::Color)),
            Edit::SetPin { slot, mode, token, color } => {
                (Key::Pin(slot.clone(), *mode, *token), Some(Value::Pin(PinEntry { color: Some(*color), reference: None })))
            }
            Edit::SetReference { slot, mode, token, target } => {
                (Key::Pin(slot.clone(), *mode, *token), Some(Value::Pin(PinEntry { color: None, reference: Some(*target) })))
            }
            Edit::ClearPin { slot, mode, token } => (Key::Pin(slot.clone(), *mode, *token), None),
            Edit::SetShape(v) => (Key::Shape(v.field()), Some(Value::Shape(*v))),
            Edit::AddApp(app) => (Key::AppSection(app.clone()), Some(Value::Section)),
            Edit::RemoveApp(app) => (Key::AppSection(app.clone()), None),
            Edit::SetAppControls { app, controls } => (Key::AppControls(app.clone()), Some(Value::Controls(*controls))),
            Edit::SetAppShape { app, value } => (Key::AppShape(app.clone(), value.field()), Some(Value::Shape(*value))),
            Edit::SetMeta(Meta::Name(n)) => (Key::Name, Some(Value::Name(n.clone()))),
            Edit::SetMeta(Meta::Author(v)) => (Key::Author, v.clone().map(Value::Text)),
            Edit::SetMeta(Meta::Description(v)) => (Key::Description, v.clone().map(Value::Text)),
            Edit::SetMeta(Meta::Variants(v)) => (Key::Variants, Some(Value::Variants(*v))),
            Edit::SetMeta(Meta::ContrastIntent(v)) => (Key::ContrastIntent, Some(Value::ContrastIntent(*v))),
            Edit::SetMeta(Meta::IconPack(v)) => (Key::IconPack, v.clone().map(Value::IconPack)),
            Edit::SetMeta(Meta::AppIcons(v)) => (Key::AppIcons, v.clone().map(Value::AppIcons)),
        }
    }
}

/// `theme` with `edit` applied, or the errors [`ThemeDef::validate`] reports for the result: a
/// pin for a mode the theme's variants leave out, a translucent surface pin, a reference cycle, a
/// bad length. Setting the variants also drops the pins (the theme's and each app's, Standard and
/// High contrast) and mode seeds of a mode the new variants leave out, so turning a mode off is
/// accepted and [`diff`] lists what it dropped as removed. `theme` is not changed.
pub fn apply(theme: &ThemeDef, edit: &Edit) -> Result<ThemeDef, FormatErrors> {
    apply_all(theme, std::slice::from_ref(edit))
}

/// `theme` with `edits` applied in order and the result validated once, as [`apply`] validates one edit: the edits are
/// one change (both modes of a token, a value and the app section it adds), so a state between them is never judged.
/// `theme` is not changed.
pub fn apply_all(theme: &ThemeDef, edits: &[Edit]) -> Result<ThemeDef, FormatErrors> {
    let mut out = theme.clone();
    for edit in edits {
        let (key, value) = edit.target();
        write(&mut out, &key, value);
        if let Edit::SetMeta(Meta::Variants(variants)) = edit {
            drop_absent_modes(&mut out, *variants);
        }
    }
    checked(out)
}

/// Drops what `theme` holds for a mode `variants` leaves out: its pins in every slot and its mode
/// seeds. An app section left with nothing in it goes too, as clearing its last pin does.
fn drop_absent_modes(theme: &mut ThemeDef, variants: Variants) {
    for mode in [Mode::Light, Mode::Dark] {
        if variants.mode_for(mode) == mode {
            continue;
        }
        match mode {
            Mode::Light => theme.mode_seeds.light = SeedOverrides::default(),
            Mode::Dark => theme.mode_seeds.dark = SeedOverrides::default(),
        }
        for maps in [&mut theme.pins, &mut theme.high_contrast] {
            *mode_pins_mut(maps, mode) = Pins::default();
        }
        for app in theme.apps.values_mut() {
            for maps in [&mut app.pins, &mut app.high_contrast] {
                *mode_pins_mut(maps, mode) = Pins::default();
            }
        }
    }
    theme.apps.retain(|_, app| *app != AppOverrides::default());
}

/// The seed whose ramp `source` steps through: the neutral ramp's sources give
/// [`Seed::Neutral`], the accent ramp's [`Seed::Accent`], a status ramp's that status. `None` for
/// a source defined by other tokens or by a fixed colour.
pub fn seed_of(source: ColorSource) -> Option<Seed> {
    match source {
        ColorSource::Neutral(_) | ColorSource::Anchored(_) | ColorSource::StateVariant { .. } | ColorSource::NeutralAlpha(..) => Some(Seed::Neutral),
        ColorSource::Accent(_) | ColorSource::AccentMix { .. } => Some(Seed::Accent),
        ColorSource::Status(kind, _) | ColorSource::StatusMix { kind, .. } => Some(match kind {
            StatusKind::Good => Seed::Good,
            StatusKind::Warn => Seed::Warn,
            StatusKind::Bad => Seed::Bad,
            StatusKind::Info => Seed::Info,
        }),
        ColorSource::Lighting(_)
        | ColorSource::Faded(..)
        | ColorSource::Same(_)
        | ColorSource::SolidFrom(_)
        | ColorSource::ShiftedFrom { .. }
        | ColorSource::OnSolid(_)
        | ColorSource::Follows(_)
        | ColorSource::DisabledSolid(_)
        | ColorSource::Fixed(_)
        | ColorSource::Oklch(..) => None,
    }
}

fn checked(theme: ThemeDef) -> Result<ThemeDef, FormatErrors> {
    theme.validate()?;
    Ok(theme)
}

fn pin_map(pins: &Pins, token: ColorToken) -> Option<PinEntry> {
    let entry = PinEntry { color: pins.colors.get(&token).copied(), reference: pins.refs.get(&token).copied() };
    (entry.color.is_some() || entry.reference.is_some()).then_some(entry)
}

fn mode_pins(pins: &ModePins, mode: Mode) -> &Pins {
    pins.get(mode)
}

fn mode_pins_mut(pins: &mut ModePins, mode: Mode) -> &mut Pins {
    match mode {
        Mode::Light => &mut pins.light,
        Mode::Dark => &mut pins.dark,
    }
}

/// The value of `key` in `theme`; `None` for an unset mode seed or pin.
pub fn read(theme: &ThemeDef, key: &Key) -> Option<Value> {
    match key {
        Key::Name => Some(Value::Name(theme.name.clone())),
        Key::Author => theme.author.clone().map(Value::Text),
        Key::Description => theme.description.clone().map(Value::Text),
        Key::Variants => Some(Value::Variants(theme.variants)),
        Key::ContrastIntent => Some(Value::ContrastIntent(theme.contrast_intent)),
        Key::IconPack => theme.icon_pack.clone().map(Value::IconPack),
        Key::AppIcons => theme.app_icons.clone().map(Value::AppIcons),
        Key::Seed(seed) => Some(Value::Color(seed.get(&theme.seeds))),
        Key::ModeSeed(mode, seed) => {
            let mut o = *theme.mode_seeds.get(*mode);
            (*seed.override_slot(&mut o)).map(Value::Color)
        }
        Key::Pin(slot, mode, token) => {
            let pins = slot.pins(theme)?;
            pin_map(mode_pins(pins, *mode), *token).map(Value::Pin)
        }
        Key::Shape(field) => Some(Value::Shape(field.get(&theme.shape.unwrap_or(NO_SHAPE)))),
        Key::AppSection(id) => theme.apps.contains_key(id).then_some(Value::Section),
        Key::AppControls(id) => theme.apps.get(id).map(|a| a.controls).filter(|c| *c != ControlDerivation::default()).map(Value::Controls),
        Key::AppShape(id, field) => {
            let value = field.get(&theme.apps.get(id)?.shape.unwrap_or(NO_SHAPE));
            value.is_set().then_some(Value::Shape(value))
        }
    }
}

/// Removes an app's section once it equals the default: the one rule for every write.
fn prune(theme: &mut ThemeDef, id: &AppId) {
    if theme.apps.get(id).is_some_and(|a| *a == AppOverrides::default()) {
        theme.apps.remove(id);
    }
}

/// Sets `key` to `value`, `None` removing a mode seed or pin. A value of the wrong kind for the
/// key is ignored. The result is not validated.
fn write(theme: &mut ThemeDef, key: &Key, value: Option<Value>) {
    match (key, value) {
        (Key::Name, Some(Value::Name(n))) => theme.name = n,
        (Key::Author, Some(Value::Text(v))) => theme.author = Some(v),
        (Key::Author, None) => theme.author = None,
        (Key::Description, Some(Value::Text(v))) => theme.description = Some(v),
        (Key::Description, None) => theme.description = None,
        (Key::Variants, Some(Value::Variants(v))) => theme.variants = v,
        (Key::ContrastIntent, Some(Value::ContrastIntent(v))) => theme.contrast_intent = v,
        (Key::IconPack, Some(Value::IconPack(v))) => theme.icon_pack = Some(v),
        (Key::IconPack, None) => theme.icon_pack = None,
        (Key::AppIcons, Some(Value::AppIcons(v))) => theme.app_icons = Some(v),
        (Key::AppIcons, None) => theme.app_icons = None,
        (Key::Seed(seed), Some(Value::Color(c))) => seed.set(&mut theme.seeds, c),
        (Key::ModeSeed(mode, seed), value) => {
            let o = match mode {
                Mode::Light => &mut theme.mode_seeds.light,
                Mode::Dark => &mut theme.mode_seeds.dark,
            };
            match value {
                Some(Value::Color(c)) => *seed.override_slot(o) = Some(c),
                None => *seed.override_slot(o) = None,
                Some(_) => {}
            }
        }
        (Key::Pin(slot, mode, token), value) => {
            let entry = match value {
                Some(Value::Pin(e)) => Some(e),
                None => None,
                Some(_) => return,
            };
            let Some(maps) = slot.pins_mut(theme, entry.is_some()) else { return };
            let pins = mode_pins_mut(maps, *mode);
            pins.colors.remove(token);
            pins.refs.remove(token);
            if let Some(e) = entry {
                if let Some(c) = e.color {
                    pins.colors.insert(*token, c);
                }
                if let Some(r) = e.reference {
                    pins.refs.insert(*token, r);
                }
            }
            if let Some(id) = &slot.app {
                prune(theme, id);
            }
        }
        (Key::Shape(_), Some(Value::Shape(v))) => {
            let mut shape = theme.shape.unwrap_or(NO_SHAPE);
            v.set(&mut shape);
            theme.shape = (shape != NO_SHAPE).then_some(shape);
        }
        (Key::AppSection(id), Some(Value::Section)) => {
            theme.apps.entry(id.clone()).or_default();
        }
        (Key::AppSection(id), None) => {
            theme.apps.remove(id);
        }
        (Key::AppControls(id), Some(Value::Controls(c))) => {
            theme.apps.entry(id.clone()).or_default().controls = c;
            prune(theme, id);
        }
        (Key::AppControls(id), None) => {
            if let Some(app) = theme.apps.get_mut(id) {
                app.controls = ControlDerivation::default();
                prune(theme, id);
            }
        }
        (Key::AppShape(id, _), Some(Value::Shape(v))) => {
            let app = theme.apps.entry(id.clone()).or_default();
            let mut shape = app.shape.unwrap_or(NO_SHAPE);
            v.set(&mut shape);
            app.shape = (shape != NO_SHAPE).then_some(shape);
            prune(theme, id);
        }
        (Key::AppShape(id, field), None) => {
            if let Some(app) = theme.apps.get_mut(id) {
                let mut shape = app.shape.unwrap_or(NO_SHAPE);
                ShapeValue::unset(*field).set(&mut shape);
                app.shape = (shape != NO_SHAPE).then_some(shape);
                prune(theme, id);
            }
        }
        _ => {}
    }
}

/// How a value differs between the saved theme and the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Set in the draft only.
    Added,
    /// Set in the saved theme only.
    Removed,
    /// Set in both, with different values.
    Changed,
}

/// One difference between a saved theme and a draft.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// What differs.
    pub key: Key,
    /// How it differs.
    pub kind: ChangeKind,
    /// The saved theme's value.
    pub saved: Option<Value>,
    /// The draft's value.
    pub draft: Option<Value>,
}

impl Change {
    /// `draft` with this one value set back to the saved theme's, the other changes kept. Refused
    /// when the result is not valid, for instance when reverting the variants would leave pins for
    /// a mode out.
    pub fn revert(&self, draft: &ThemeDef) -> Result<ThemeDef, FormatErrors> {
        revert_changes(draft, std::slice::from_ref(self))
    }
}

/// `draft` with every value of `changes` set back to the saved theme's, the other values kept, and the result validated
/// once: the changes are one edit, so a state between them is never judged.
pub fn revert_changes(draft: &ThemeDef, changes: &[Change]) -> Result<ThemeDef, FormatErrors> {
    let mut out = draft.clone();
    for change in changes {
        write(&mut out, &change.key, change.saved.clone());
    }
    checked(out)
}

/// Every key a theme sets or may set: the fixed ones, then each pin and reference present.
fn keys(theme: &ThemeDef, into: &mut Vec<Key>) {
    let mut push = |k: Key| {
        if !into.contains(&k) {
            into.push(k);
        }
    };
    push(Key::Name);
    push(Key::Author);
    push(Key::Description);
    push(Key::Variants);
    push(Key::ContrastIntent);
    push(Key::IconPack);
    push(Key::AppIcons);
    for seed in Seed::ALL {
        push(Key::Seed(seed));
    }
    for mode in [Mode::Light, Mode::Dark] {
        for seed in Seed::ALL {
            push(Key::ModeSeed(mode, seed));
        }
    }
    for field in ShapeField::ALL {
        push(Key::Shape(field));
    }
    for id in theme.apps.keys() {
        push(Key::AppControls(id.clone()));
        for field in ShapeField::ALL {
            push(Key::AppShape(id.clone(), field));
        }
    }
    for slot in PinSlot::all(theme) {
        let Some(maps) = slot.pins(theme) else { continue };
        for mode in [Mode::Light, Mode::Dark] {
            let pins = mode_pins(maps, mode);
            for &token in pins.colors.keys().chain(pins.refs.keys()) {
                push(Key::Pin(slot.clone(), mode, token));
            }
        }
    }
}

/// Every difference between `saved` and `draft`: name, variants and intent, seeds, mode seeds,
/// shape, then pins of the theme, its high-contrast pins and each app's.
pub fn diff(saved: &ThemeDef, draft: &ThemeDef) -> Vec<Change> {
    let mut all = Vec::new();
    keys(saved, &mut all);
    keys(draft, &mut all);
    all.into_iter()
        .filter_map(|key| {
            let (s, d) = (read(saved, &key), read(draft, &key));
            if s == d {
                return None;
            }
            let kind = match (&s, &d) {
                (None, _) => ChangeKind::Added,
                (_, None) => ChangeKind::Removed,
                _ => ChangeKind::Changed,
            };
            Some(Change { key, kind, saved: s, draft: d })
        })
        .collect()
}

/// The pin map an editor writes: the theme's (all apps) or one app's, standard or high contrast.
#[derive(Clone, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
#[non_exhaustive]
pub struct Scope {
    /// The app whose values edits write; `None` writes the theme's, which every app shows.
    pub app: Option<AppId>,
    /// High contrast writes the high-contrast pins.
    pub contrast: Contrast,
}

impl Scope {
    /// The scope of `app` (`None`: all apps) in `contrast`.
    pub fn new(app: Option<AppId>, contrast: Contrast) -> Self {
        Scope { app, contrast }
    }

    /// The pin map the scope writes.
    pub fn slot(&self) -> PinSlot {
        PinSlot { app: self.app.clone(), high_contrast: self.contrast == Contrast::High }
    }
}

/// Whether an edit writes every mode of the theme (the ☀☾ link, on by default) or the one it is made in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum ModeLink {
    /// Edits write every mode.
    #[default]
    Linked,
    /// Edits write the mode they are made in.
    Unlinked,
}

/// The modes one edit writes: every mode the theme has (the ☀☾ link on), or one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum Modes {
    /// Every mode of the theme.
    Linked,
    /// One mode.
    One(Mode),
}

impl Modes {
    /// The modes an edit made in `mode` writes under `link`.
    pub fn of(link: ModeLink, mode: Mode) -> Modes {
        match link {
            ModeLink::Linked => Modes::Linked,
            ModeLink::Unlinked => Modes::One(mode),
        }
    }

    /// The modes of `theme` an edit writes: a one-mode theme has one whichever is asked for.
    pub fn in_theme(self, theme: &ThemeDef) -> Vec<Mode> {
        match (self, theme.variants) {
            (Modes::Linked, Variants::Both) => vec![Mode::Light, Mode::Dark],
            (Modes::Linked, variants) => vec![variants.mode_for(Mode::Light)],
            (Modes::One(mode), variants) => vec![variants.mode_for(mode)],
        }
    }
}

/// What a role edit writes in each mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum RoleWrite {
    /// A colour set by hand.
    Color(Rgba),
    /// The value of another role.
    Reference(ColorToken),
    /// No pin: the role follows its source again.
    Follow,
}

/// `write` of `token` in `scope`, in each of `modes` the theme has: one change. A first value in an app's scope adds the
/// app's section with it, and following the source again in its last value removes the section.
pub fn role_edit(theme: &ThemeDef, scope: &Scope, modes: Modes, token: ColorToken, write: RoleWrite) -> Vec<Edit> {
    modes
        .in_theme(theme)
        .into_iter()
        .map(|mode| {
            let slot = scope.slot();
            match write {
                RoleWrite::Color(color) => Edit::SetPin { slot, mode, token, color },
                RoleWrite::Reference(target) => Edit::SetReference { slot, mode, token, target },
                RoleWrite::Follow => Edit::ClearPin { slot, mode, token },
            }
        })
        .collect()
}

/// `seed` set to `color` in `modes`: linked sets the seed and drops each mode's own value, so every mode shows `color`;
/// one mode sets that mode's own value. A one-mode theme sets the seed. Seeds belong to the theme: no app or contrast
/// has its own.
pub fn seed_edit(theme: &ThemeDef, modes: Modes, seed: Seed, color: Rgba) -> Vec<Edit> {
    match (modes, theme.variants) {
        (Modes::One(mode), Variants::Both) => vec![Edit::SetModeSeed { mode, seed, color: Some(color) }],
        _ => {
            let mut edits = vec![Edit::SetSeed { seed, color }];
            for mode in [Mode::Light, Mode::Dark] {
                if read(theme, &Key::ModeSeed(mode, seed)).is_some() {
                    edits.push(Edit::SetModeSeed { mode, seed, color: None });
                }
            }
            edits
        }
    }
}

/// One shape field set for `app`: the theme's shape for all apps (`None`), else the app's own shape (merged over the
/// theme's). Shape has no high-contrast value, so a [`Scope`]'s contrast does not matter to it.
pub fn shape_edit(app: Option<&AppId>, value: ShapeValue) -> Edit {
    match app {
        None => Edit::SetShape(value),
        Some(app) => Edit::SetAppShape { app: app.clone(), value },
    }
}

/// The overrides of a seed: the pins of `roles` in `slot`, in each of `modes` the theme has, as changes whose revert
/// ([`revert_changes`]) removes them, so the seed drives those roles again. The roles are the ones set by hand that the
/// seed would drive ([`DependencyGraph::hand_set_under`](crate::graph::DependencyGraph::hand_set_under)). Empty when
/// none of them is pinned in those modes.
pub fn seed_overrides(theme: &ThemeDef, slot: &PinSlot, modes: Modes, roles: &[ColorToken]) -> Vec<Change> {
    modes
        .in_theme(theme)
        .into_iter()
        .flat_map(|mode| roles.iter().map(move |&token| Key::Pin(slot.clone(), mode, token)))
        .filter_map(|key| {
            let draft = read(theme, &key)?;
            Some(Change { key, kind: ChangeKind::Added, saved: None, draft: Some(draft) })
        })
        .collect()
}

/// The differences between a theme's base and the theme, as reverting them would undo: a copy has its own name, author
/// and description, which are not changes since the base.
pub fn base_diff(base: &ThemeDef, draft: &ThemeDef) -> Vec<Change> {
    let mut changes = diff(base, draft);
    changes.retain(|change| !matches!(change.key, Key::Name | Key::Author | Key::Description));
    changes
}

/// A new theme named `name` made of `base`: `base`'s definition under the name's id ([`ThemeId::slug`]) and the trimmed
/// name, version 1, based on `base`. `None` when the name gives no id.
pub fn copy_of(base: &ThemeDef, name: &str) -> Option<ThemeDef> {
    let id = ThemeId::slug(name)?;
    let mut theme = base.clone();
    theme.based_on = Some(BasedOn { id: base.id.clone(), version: base.version });
    theme.id = id;
    theme.name = name.trim().to_owned();
    theme.version = 1;
    Some(theme)
}
