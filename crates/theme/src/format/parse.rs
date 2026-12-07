//! Reading and validating a theme file.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{
    APP_ICONS, EDGE, Embedded, ErrorKind, FormatError, FormatErrors, ICON_PACK, KNOB, LENGTH, MAX_SHARED_THEME_BYTES, MAX_THEME_BYTES, OFFSET,
    SCHEMA, SCHEMA_VERSION, ThemeFile, WELLS,
};
use crate::color::Rgba;
use crate::scale::Radius;
use crate::theme::{
    AppOverrides, BasedOn, ContrastIntent, EdgeSeed, ModePins, ModeSeeds, Pins, RadiusOffset, SeedOverrides, Seeds, ShapeSeed, ThemeDef, Variants,
};
use crate::tokens::{ColorToken, KnobShape, RadiusSet, Status, WellShape};
use crate::{AppIconSetId, AppId, IconPackId, IdError, ThemeId, app_icons, icon_pack};

/// Parses and validates a theme file. Unknown keys are allowed anywhere except in colour maps, and
/// kept for [`write`](super::write). Every field error is reported, not
/// only the first.
/// This is the form of a library file: at most [`MAX_THEME_BYTES`], and an `embedded` key is an error.
pub fn parse(bytes: &[u8]) -> Result<ThemeFile, FormatErrors> {
    parse_with(bytes, true, false)
}

/// [`parse`] for a theme file outside the library: at most [`MAX_SHARED_THEME_BYTES`], with the sets it carries under
/// `embedded` read into [`ThemeFile::embedded`]. Each embedded set is checked as a file of its kind, its size against
/// its own limit, and must have the id the theme names it by; errors inside one carry the `embedded.icon_pack` or
/// `embedded.app_icons` path.
pub fn parse_shared(bytes: &[u8]) -> Result<ThemeFile, FormatErrors> {
    parse_with(bytes, true, true)
}

/// [`parse`] without the search for reference cycles, for the built-in themes. The built-in tests
/// run [`parse`] on each of them.
pub(crate) fn parse_builtin(bytes: &[u8]) -> Result<ThemeFile, FormatErrors> {
    parse_with(bytes, false, false)
}

#[cfg(test)]
thread_local! {
    /// How many times this thread searched a parsed theme for reference cycles.
    pub(crate) static CYCLE_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn parse_with(bytes: &[u8], find_cycles: bool, shared: bool) -> Result<ThemeFile, FormatErrors> {
    let limit = if shared { MAX_SHARED_THEME_BYTES } else { MAX_THEME_BYTES };
    let mut raw = super::read_object(bytes, SCHEMA, SCHEMA_VERSION, limit)?;
    let embedded_raw = raw.remove("embedded");

    let mut p = Parser::new();
    let theme = p.theme(&raw);
    let embedded = match embedded_raw {
        None | Some(Value::Null) => Embedded::default(),
        Some(_) if !shared => {
            p.at("embedded", |p| p.fail(ErrorKind::EmbeddedInLibrary));
            Embedded::default()
        }
        Some(value) => p.at("embedded", |p| p.embedded(value, theme.as_ref())),
    };
    match theme {
        Some(theme) if p.errors.is_empty() && !find_cycles => Ok(ThemeFile { theme, embedded, raw }),
        Some(theme) if p.errors.is_empty() => {
            #[cfg(test)]
            CYCLE_SEARCHES.set(CYCLE_SEARCHES.get() + 1);
            let cycles = theme.reference_errors();
            if cycles.is_empty() { Ok(ThemeFile { theme, embedded, raw }) } else { Err(FormatErrors(cycles)) }
        }
        _ => Err(FormatErrors(p.errors)),
    }
}

/// The token path inside a reference, `"{accent.solid}"` giving `accent.solid`.
fn reference_name(s: &str) -> Option<&str> {
    s.strip_prefix('{')?.strip_suffix('}')
}

/// Collects errors while walking the file; `path` is the position being read.
pub(crate) struct Parser {
    pub(crate) errors: Vec<FormatError>,
    path: Vec<String>,
}

impl Parser {
    pub(crate) fn new() -> Parser {
        Parser { errors: Vec::new(), path: Vec::new() }
    }

    pub(crate) fn fail(&mut self, kind: ErrorKind) {
        self.errors.push(FormatError { path: self.path.clone(), kind });
    }

    /// Runs `f` with `key` pushed onto the path.
    pub(crate) fn at<T>(&mut self, key: &str, f: impl FnOnce(&mut Self) -> T) -> T {
        self.path.push(key.to_owned());
        let out = f(self);
        self.path.pop();
        out
    }

    /// The object under `key`: `None` when absent or null; an error when anything else.
    fn optional_object<'a>(&mut self, obj: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
        match obj.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::Object(o)) => Some(o),
            Some(_) => {
                self.at(key, |p| p.fail(ErrorKind::WrongType { expected: "an object" }));
                None
            }
        }
    }

    /// The object under `key`; missing is an error too.
    fn required_object<'a>(&mut self, obj: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
        if obj.get(key).is_none_or(Value::is_null) {
            self.at(key, |p| p.fail(ErrorKind::Missing));
            return None;
        }
        self.optional_object(obj, key)
    }

    fn colour_at(&mut self, obj: &Map<String, Value>, key: &str) -> Option<Rgba> {
        match obj.get(key) {
            None | Some(Value::Null) => {
                self.at(key, |p| p.fail(ErrorKind::Missing));
                None
            }
            Some(v) => self.at(key, |p| p.colour(v)),
        }
    }

    fn colour(&mut self, v: &Value) -> Option<Rgba> {
        let c = v.as_str().and_then(Rgba::from_hex);
        if c.is_none() {
            self.fail(ErrorKind::BadColour);
        }
        c
    }

    /// The required `id`, read with `parse`.
    pub(crate) fn id<T>(&mut self, raw: &Map<String, Value>, parse: impl FnOnce(&str) -> Result<T, IdError>) -> Option<T> {
        self.at("id", |p| match raw.get("id") {
            None => {
                p.fail(ErrorKind::Missing);
                None
            }
            Some(Value::String(s)) => parse(s).map_err(|e| p.fail(ErrorKind::BadId(e))).ok(),
            Some(_) => {
                p.fail(ErrorKind::WrongType { expected: "a string" });
                None
            }
        })
    }

    /// The optional display `name`.
    pub(crate) fn name(&mut self, raw: &Map<String, Value>) -> Option<String> {
        self.at("name", |p| match raw.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                p.fail(ErrorKind::WrongType { expected: "a string" });
                None
            }
        })
    }

    /// The optional free text at `key`; an empty string is none.
    fn text(&mut self, raw: &Map<String, Value>, key: &'static str) -> Option<String> {
        self.at(key, |p| match raw.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()).filter(|s| !s.trim().is_empty()),
            Some(_) => {
                p.fail(ErrorKind::WrongType { expected: "a string" });
                None
            }
        })
    }

    /// The author's `version`, 1 when absent.
    pub(crate) fn version(&mut self, raw: &Map<String, Value>) -> u32 {
        self.at("version", |p| match raw.get("version") {
            None | Some(Value::Null) => 1,
            Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or_else(|| {
                p.fail(ErrorKind::BadValue { expected: "a non-negative integer" });
                1
            }),
        })
    }

    fn theme(&mut self, raw: &Map<String, Value>) -> Option<ThemeDef> {
        let id = self.id(raw, ThemeId::parse);
        let name = self.name(raw);
        let version = self.version(raw);
        let based_on = self.based_on(raw);
        let author = self.text(raw, "author");
        let description = self.text(raw, "description");
        let variants =
            self.choice(raw, "variants", Variants::Both, &[("both", Variants::Both), ("light", Variants::LightOnly), ("dark", Variants::DarkOnly)]);
        let contrast_intent =
            self.choice(raw, "contrast_intent", ContrastIntent::Standard, &[("standard", ContrastIntent::Standard), ("low", ContrastIntent::Low)]);
        let icon_pack = self.set_id(raw, "icon_pack", IconPackId::parse, ICON_PACK);
        let app_icons = self.set_id(raw, "app_icons", AppIconSetId::parse, APP_ICONS);
        let seeds = self.seeds(raw);
        let shape = self.shape(raw);
        let pins = self.mode_pins(raw, variants, true);
        let mode_seeds = self.mode_seeds(raw, variants);
        let high_contrast = match self.optional_object(raw, "high_contrast") {
            Some(hc) => self.at("high_contrast", |p| p.mode_pins(hc, variants, false)),
            None => Some(ModePins::default()),
        };
        let apps = self.apps(raw, variants);
        let id = id?;
        Some(ThemeDef {
            name: name.unwrap_or_else(|| id.as_str().to_owned()),
            id,
            version,
            based_on: based_on?,
            author,
            description,
            seeds: seeds?,
            mode_seeds: mode_seeds?,
            shape: shape?,
            variants,
            pins: pins?,
            high_contrast: high_contrast?,
            contrast_intent,
            icon_pack,
            app_icons,
            apps: apps?,
        })
    }

    /// A string-valued key restricted to `options`; `default` when absent.
    fn choice<T: Copy>(&mut self, obj: &Map<String, Value>, key: &str, default: T, options: &[(&str, T)]) -> T {
        match obj.get(key) {
            None | Some(Value::Null) => default,
            Some(Value::String(s)) => match options.iter().find(|(name, _)| name == s) {
                Some(&(_, v)) => v,
                None => {
                    self.at(key, |p| p.fail(ErrorKind::BadValue { expected: "one of the listed names" }));
                    default
                }
            },
            Some(_) => {
                self.at(key, |p| p.fail(ErrorKind::WrongType { expected: "a string" }));
                default
            }
        }
    }

    /// The id of a set under `key` (`icon_pack`, `app_icons`): `None` when absent or null. Only the form is checked;
    /// a set that is not installed falls back to the default drawings.
    fn set_id<T>(
        &mut self,
        raw: &Map<String, Value>,
        key: &str,
        parse: impl FnOnce(&str) -> Result<T, IdError>,
        expected: &'static str,
    ) -> Option<T> {
        self.at(key, |p| match raw.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => parse(s).map_err(|_| p.fail(ErrorKind::BadValue { expected })).ok(),
            Some(_) => {
                p.fail(ErrorKind::WrongType { expected: "a string" });
                None
            }
        })
    }

    /// The sets under `embedded`, each read by its own format's parser; `theme` is the theme read so far, whose
    /// references each set's id must match.
    fn embedded(&mut self, value: Value, theme: Option<&ThemeDef>) -> Embedded {
        let Value::Object(map) = value else {
            self.fail(ErrorKind::WrongType { expected: "an object" });
            return Embedded::default();
        };
        let mut out = Embedded::default();
        for (key, value) in map {
            self.at(&key, |p| {
                let Value::Object(set) = value else {
                    p.fail(ErrorKind::WrongType { expected: "an object" });
                    return;
                };
                match key.as_str() {
                    "icon_pack" => {
                        if let Some(file) = p.nested(icon_pack::parse_value(set)) {
                            if theme.is_some_and(|t| t.icon_pack.as_ref() != Some(&file.pack.id)) {
                                p.at("id", |p| p.fail(ErrorKind::BadValue { expected: "the id the theme's icon_pack names" }));
                            }
                            out.icon_pack = Some(file);
                        }
                    }
                    "app_icons" => {
                        if let Some(file) = p.nested(app_icons::parse_value(set)) {
                            if theme.is_some_and(|t| t.app_icons.as_ref() != Some(&file.set.id)) {
                                p.at("id", |p| p.fail(ErrorKind::BadValue { expected: "the id the theme's app_icons names" }));
                            }
                            out.app_icons = Some(file);
                        }
                    }
                    _ => p.fail(ErrorKind::BadValue { expected: "\"icon_pack\" or \"app_icons\"" }),
                }
            });
        }
        out
    }

    /// The value of a nested file's parse, its errors moved under the current path.
    fn nested<T>(&mut self, parsed: Result<T, FormatErrors>) -> Option<T> {
        match parsed {
            Ok(v) => Some(v),
            Err(FormatErrors(errors)) => {
                for e in errors {
                    let mut path = self.path.clone();
                    path.extend(e.path);
                    self.errors.push(FormatError { path, kind: e.kind });
                }
                None
            }
        }
    }

    fn seeds(&mut self, raw: &Map<String, Value>) -> Option<Seeds> {
        let seeds = self.required_object(raw, "seeds")?;
        self.at("seeds", |p| p.seed_values(seeds))
    }

    fn seed_values(&mut self, seeds: &Map<String, Value>) -> Option<Seeds> {
        let neutral = self.colour_at(seeds, "neutral");
        let accent = self.colour_at(seeds, "accent");
        let status = self.required_object(seeds, "status").and_then(|st| {
            self.at("status", |p| {
                let good = p.colour_at(st, "good");
                let warn = p.colour_at(st, "warn");
                let bad = p.colour_at(st, "bad");
                let info = p.colour_at(st, "info");
                Some(Status { good: good?, warn: warn?, bad: bad?, info: info? })
            })
        });
        Some(Seeds { neutral: neutral?, accent: accent?, status: status? })
    }

    /// `Some(None)` is a theme made from scratch; the base's `id` is required and its `version` defaults to 1.
    fn based_on(&mut self, raw: &Map<String, Value>) -> Option<Option<BasedOn>> {
        let Some(base) = self.optional_object(raw, "based_on") else { return Some(None) };
        self.at("based_on", |p| {
            let id = p.id(base, ThemeId::parse);
            let version = p.version(base);
            Some(Some(BasedOn { id: id?, version }))
        })
    }

    /// `Some(None)` is a theme without its own shape.
    fn shape(&mut self, raw: &Map<String, Value>) -> Option<Option<ShapeSeed>> {
        let Some(shape) = self.optional_object(raw, "shape") else { return Some(None) };
        self.at("shape", |p| {
            let radius = match p.optional_object(shape, "radius") {
                Some(r) => p.at("radius", |p| p.radius_set(r)).map(Some),
                None => Some(None),
            };
            let radius_offset = match p.optional_object(shape, "radius_offset") {
                Some(r) => p.at("radius_offset", |p| p.radius_offset(r)).map(Some),
                None => Some(None),
            };
            let button_radius = match shape.get("button_radius") {
                None | Some(Value::Null) => Some(None),
                Some(v) => p.at("button_radius", |p| p.length(v)).map(Some),
            };
            let edge = p.at("edge", |p| match shape.get("edge") {
                None | Some(Value::Null) => Some(None),
                Some(v) => p.edge(v).map(Some),
            });
            let knob = p.at("knob", |p| match shape.get("knob") {
                None | Some(Value::Null) => Some(None),
                Some(Value::String(s)) if s == "round" => Some(Some(KnobShape::Round)),
                Some(Value::String(s)) if s == "tab" => Some(Some(KnobShape::Tab)),
                Some(_) => {
                    p.fail(ErrorKind::BadValue { expected: KNOB });
                    None
                }
            });
            let wells = p.at("wells", |p| match shape.get("wells") {
                None | Some(Value::Null) => Some(None),
                Some(Value::String(s)) if s == "square" => Some(Some(WellShape::Square)),
                Some(Value::String(s)) if s == "round" => Some(Some(WellShape::Round)),
                Some(_) => {
                    p.fail(ErrorKind::BadValue { expected: WELLS });
                    None
                }
            });
            Some(Some(ShapeSeed {
                radius: radius?,
                radius_offset: radius_offset?,
                button_radius: button_radius?,
                edge: edge?,
                knob: knob?,
                wells: wells?,
            }))
        })
    }

    /// The radii; all but `pill` are required, and `pill` defaults to fully round.
    fn radius_set(&mut self, r: &Map<String, Value>) -> Option<RadiusSet> {
        let mut get = |key: &str| {
            self.at(key, |p| match r.get(key) {
                None | Some(Value::Null) => {
                    p.fail(ErrorKind::Missing);
                    None
                }
                Some(v) => p.length(v),
            })
        };
        let (control, surface, window, panel, button) = (get("control"), get("surface"), get("window"), get("panel"), get("button"));
        let pill = match r.get("pill") {
            None | Some(Value::Null) => Radius::Full.px(),
            Some(v) => self.at("pill", |p| p.length(v))?,
        };
        Some(RadiusSet { sm: 0.0, control: control?, surface: surface?, window: window?, panel: panel?, button: button?, pill })
    }

    /// The radius offsets; each key is optional, and a missing one is not set.
    fn radius_offset(&mut self, r: &Map<String, Value>) -> Option<RadiusOffset> {
        let mut get = |key: &str| match r.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(v) => self.at(key, |p| p.offset(v)).map(Some),
        };
        let (control, surface, window, panel) = (get("control"), get("surface"), get("window"), get("panel"));
        Some(RadiusOffset { control: control?, surface: surface?, window: window?, panel: panel? })
    }

    /// A signed length in logical pixels.
    fn offset(&mut self, v: &Value) -> Option<f32> {
        let out = v.as_f64().filter(|x| x.is_finite()).map(|x| x as f32);
        if out.is_none() {
            self.fail(ErrorKind::BadValue { expected: OFFSET });
        }
        out
    }

    /// A length in logical pixels: a number of 0 or more, or `"full"`.
    fn length(&mut self, v: &Value) -> Option<f32> {
        let out = match v {
            Value::String(s) if s == "full" => Some(Radius::Full.px()),
            Value::Number(n) => n.as_f64().filter(|x| x.is_finite() && *x >= 0.0).map(|x| x as f32),
            _ => None,
        };
        if out.is_none() {
            self.fail(ErrorKind::BadValue { expected: LENGTH });
        }
        out
    }

    /// `"flat"` or `{ "bevel": { "width": n } }`.
    fn edge(&mut self, v: &Value) -> Option<EdgeSeed> {
        let width = match v {
            Value::String(s) if s == "flat" => return Some(EdgeSeed::Flat),
            Value::Object(o) => o.get("bevel").and_then(|b| b.get("width")).and_then(Value::as_f64).filter(|w| w.is_finite() && *w > 0.0),
            _ => None,
        };
        if width.is_none() {
            self.fail(ErrorKind::BadValue { expected: EDGE });
        }
        width.map(|w| EdgeSeed::Bevel { width: w as f32 })
    }

    /// The `light` and `dark` maps of `obj`. A map for a mode `variants` leaves out is an error
    /// unless it is empty.
    fn mode_pins(&mut self, obj: &Map<String, Value>, variants: Variants, allow_seeds: bool) -> Option<ModePins> {
        let map = |p: &mut Self, key: &str, present: bool| {
            let m = p.optional_object(obj, key);
            p.at(key, |p| match m {
                Some(m) if !present => {
                    if !m.is_empty() {
                        p.fail(ErrorKind::NoSuchMode);
                    }
                    Some(Pins::default())
                }
                Some(m) => p.pins(m, allow_seeds),
                None => Some(Pins::default()),
            })
        };
        let light = map(self, "light", variants != Variants::DarkOnly);
        let dark = map(self, "dark", variants != Variants::LightOnly);
        Some(ModePins { light: light?, dark: dark? })
    }

    /// The `seeds` object of the theme's `light` and `dark` maps: any seed field it names replaces
    /// the theme's value in that mode.
    fn mode_seeds(&mut self, obj: &Map<String, Value>, variants: Variants) -> Option<ModeSeeds> {
        let one = |p: &mut Self, key: &str, present: bool| -> Option<SeedOverrides> {
            let Some(Value::Object(map)) = obj.get(key) else { return Some(SeedOverrides::default()) };
            let Some(seeds) = p.at(key, |p| p.optional_object(map, "seeds")) else { return Some(SeedOverrides::default()) };
            p.at(key, |p| {
                p.at("seeds", |p| {
                    if !present && !seeds.is_empty() {
                        p.fail(ErrorKind::NoSuchMode);
                        return None;
                    }
                    let neutral = p.optional_colour(seeds, "neutral");
                    let accent = p.optional_colour(seeds, "accent");
                    let status = match p.optional_object(seeds, "status") {
                        None => Some(Status { good: None, warn: None, bad: None, info: None }),
                        Some(st) => p.at("status", |p| {
                            let good = p.optional_colour(st, "good");
                            let warn = p.optional_colour(st, "warn");
                            let bad = p.optional_colour(st, "bad");
                            let info = p.optional_colour(st, "info");
                            Some(Status { good: good?, warn: warn?, bad: bad?, info: info? })
                        }),
                    };
                    Some(SeedOverrides { neutral: neutral?, accent: accent?, status: status? })
                })
            })
        };
        let light = one(self, "light", variants != Variants::DarkOnly);
        let dark = one(self, "dark", variants != Variants::LightOnly);
        Some(ModeSeeds { light: light?, dark: dark? })
    }

    /// `Some(None)` when `key` is absent; `None` when it is present and not a colour.
    fn optional_colour(&mut self, obj: &Map<String, Value>, key: &str) -> Option<Option<Rgba>> {
        match obj.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(v) => self.at(key, |p| p.colour(v)).map(Some),
        }
    }

    /// A map of colour paths to colours. Surfaces must be opaque.
    fn pins(&mut self, m: &Map<String, Value>, allow_seeds: bool) -> Option<Pins> {
        let mut pins = Pins::default();
        let mut ok = true;
        for (key, v) in m {
            if key == "seeds" {
                if !allow_seeds {
                    self.at(key, |p| p.fail(ErrorKind::SeedsNotAllowed));
                    ok = false;
                }
                continue;
            }
            ok &= self.at(key, |p| {
                let Some(token) = ColorToken::from_path(key) else {
                    p.fail(ErrorKind::UnknownToken);
                    return false;
                };
                if let Some(name) = v.as_str().and_then(reference_name) {
                    return match ColorToken::from_path(name) {
                        None => {
                            p.fail(ErrorKind::UnknownReference { name: name.to_owned() });
                            false
                        }
                        Some(target) => {
                            pins.refs.insert(token, target);
                            true
                        }
                    };
                }
                match p.colour(v) {
                    Some(c) if c.a() < 255 && token.is_opaque_surface() => {
                        p.fail(ErrorKind::NotOpaque);
                        false
                    }
                    Some(c) => {
                        pins.colors.insert(token, c);
                        true
                    }
                    None => false,
                }
            });
        }
        ok.then_some(pins)
    }

    fn apps(&mut self, raw: &Map<String, Value>, variants: Variants) -> Option<BTreeMap<AppId, AppOverrides>> {
        let Some(m) = self.optional_object(raw, "apps") else { return Some(BTreeMap::new()) };
        self.at("apps", |p| {
            let mut out = BTreeMap::new();
            let mut ok = true;
            for (key, v) in m {
                ok &= p.at(key, |p| {
                    let Ok(id) = AppId::parse(key) else {
                        p.fail(ErrorKind::BadAppId);
                        return false;
                    };
                    let Value::Object(app) = v else {
                        p.fail(ErrorKind::WrongType { expected: "an object" });
                        return false;
                    };
                    // Sizes belong to the app (`AppSizes`); a theme sets none.
                    if app.contains_key("sizes") {
                        p.at("sizes", |p| p.fail(ErrorKind::UnknownToken));
                        return false;
                    }
                    let pins = p.mode_pins(app, variants, false);
                    let high_contrast = match p.optional_object(app, "high_contrast") {
                        Some(hc) => p.at("high_contrast", |p| p.mode_pins(hc, variants, false)),
                        None => Some(ModePins::default()),
                    };
                    let shape = p.shape(app);
                    let controls = p.choice(
                        app,
                        "controls",
                        crate::values::ControlDerivation::Preserve,
                        &[("distinct", crate::values::ControlDerivation::Distinct)],
                    );
                    match (pins, high_contrast, shape) {
                        (Some(pins), Some(high_contrast), Some(shape)) => {
                            out.insert(id, AppOverrides { controls, pins, high_contrast, shape });
                            true
                        }
                        _ => false,
                    }
                });
            }
            ok.then_some(out)
        })
    }
}
