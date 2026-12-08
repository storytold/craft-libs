//! The ops of `theme.edit`, read from JSON, and the codes they and the change list use. Values are spelled as a theme
//! file and the editor spell them: `accent-9`, `surface.panel`, `#3a3a3a`, `light`, `both`, `low`.

use craft_theme::code::{self, SourceInput};
use craft_theme::edit::{Key, Meta, Seed, ShapeValue, Value as ThemeValue};
use craft_theme::format::keys::{CONTRAST_INTENT, SHAPE_FIELDS, VARIANTS, lookup, spelling};
use craft_theme::{AppIconSetId, AppId, ColorToken, Contrast, ControlDerivation, IconPackId, Mode, Rgba};
use serde_json::{Map, Value, json};

use crate::error::{Code, CommandError};

/// One op of `theme.edit`.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// `{seed, color, mode?}`: a seed's colour, in every mode or one.
    Seed {
        /// The seed.
        seed: Seed,
        /// Its colour.
        color: Rgba,
        /// One mode only.
        mode: Option<Mode>,
    },
    /// `{seed, clear: "overrides", mode?}`: the roles set by hand under the seed follow it again.
    ClearOverrides {
        /// The seed.
        seed: Seed,
        /// One mode only.
        mode: Option<Mode>,
    },
    /// `{role, source, mode?, app?, contrast?}`: a role's source.
    Role {
        /// The role.
        role: ColorToken,
        /// What it takes.
        source: Source,
        /// One mode only.
        mode: Option<Mode>,
        /// One app's value; `None` for every app.
        app: Option<AppId>,
        /// The contrast whose pins it writes.
        contrast: Contrast,
    },
    /// `{shape, value, app?}`: one shape field; null takes the Size preset's.
    Shape {
        /// The value.
        value: ShapeValue,
        /// One app's shape; `None` for the theme's.
        app: Option<AppId>,
    },
    /// `{app, controls: "same"|"distinct"}`: how the app's controls take their fill from the theme's (the Controls
    /// toggle of the app's Basics section).
    Controls {
        /// The app.
        app: AppId,
        /// The derivation.
        controls: ControlDerivation,
    },
    /// `{name}`, `{author}`, `{description}`, `{variants}`, `{contrastIntent}`, `{iconPack}`, `{appIcons}`.
    Meta(Meta),
    /// `{removeApp}`: every value an app sets.
    RemoveApp(AppId),
    /// `{revert: "base", keys?}`: changes since the base theme set back, all or those whose code `keys` lists.
    RevertToBase {
        /// The change codes to revert ([`key_code`]); `None` for every change.
        keys: Option<Vec<String>>,
    },
}

/// What a role op sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A step, another role or a hex colour.
    Input(SourceInput),
    /// `follow`: no pin; the role follows its rule again.
    Follow,
}

/// The meta ops: the op key and the theme file's key it writes.
const META_KEYS: [&str; 7] = ["name", "author", "description", "variants", "contrastIntent", "iconPack", "appIcons"];

impl Op {
    /// Whether the op sets values back (a seed clear or a revert) rather than writing new ones: such an op is a
    /// change of its own.
    pub fn is_revert(&self) -> bool {
        matches!(self, Op::ClearOverrides { .. } | Op::RevertToBase { .. })
    }

    /// The op `value` describes; `at` names it in refusals (`ops[2]`).
    pub fn parse(value: &Value, at: &str) -> Result<Op, CommandError> {
        let Some(obj) = value.as_object() else { return Err(CommandError::invalid(at)) };
        let field = |key: &str| format!("{at}.{key}");
        let allow = |keys: &[&str]| match obj.keys().find(|key| !keys.contains(&key.as_str())) {
            Some(key) => Err(CommandError::invalid(field(key))),
            None => Ok(()),
        };
        let text = |key: &str| -> Result<Option<&str>, CommandError> {
            match obj.get(key) {
                None => Ok(None),
                Some(Value::String(s)) => Ok(Some(s)),
                Some(_) => Err(CommandError::invalid(field(key))),
            }
        };
        let mode = || text("mode")?.map(|m| parse_mode(m).ok_or_else(|| CommandError::invalid(field("mode")).valid(&MODE_CODES))).transpose();
        let app = || text("app")?.map(|a| AppId::parse(a).map_err(|_| CommandError::invalid(field("app")))).transpose();

        if let Some(seed) = text("seed")? {
            let seed = parse_seed(seed).ok_or_else(|| CommandError::invalid(field("seed")).valid(&seed_codes()))?;
            if obj.contains_key("clear") {
                allow(&["seed", "clear", "mode"])?;
                if text("clear")? != Some("overrides") {
                    return Err(CommandError::invalid(field("clear")).valid(&["overrides"]));
                }
                return Ok(Op::ClearOverrides { seed, mode: mode()? });
            }
            allow(&["seed", "color", "mode"])?;
            let color = text("color")?.ok_or_else(|| CommandError::invalid(field("color")))?;
            let color = match code::parse(color) {
                Some(SourceInput::Hex(color)) => color,
                _ => return Err(CommandError::new(Code::BadSource).detail(field("color"))),
            };
            return Ok(Op::Seed { seed, color, mode: mode()? });
        }
        if let Some(role) = text("role")? {
            allow(&["role", "source", "mode", "app", "contrast"])?;
            let role = ColorToken::from_path(role).ok_or_else(|| CommandError::invalid(field("role")))?;
            let source = text("source")?.ok_or_else(|| CommandError::invalid(field("source")))?;
            let source = match source {
                FOLLOW => Source::Follow,
                other => {
                    Source::Input(code::parse(other).ok_or_else(|| CommandError::new(Code::BadSource).detail(field("source")).valid(&SOURCE_FORMS))?)
                }
            };
            let contrast = text("contrast")?
                .map(|c| parse_contrast(c).ok_or_else(|| CommandError::invalid(field("contrast")).valid(&CONTRAST_CODES)))
                .transpose()?;
            return Ok(Op::Role { role, source, mode: mode()?, app: app()?, contrast: contrast.unwrap_or_default() });
        }
        if let Some(name) = text("shape")? {
            allow(&["shape", "value", "app"])?;
            let shape = lookup(&SHAPE_FIELDS, name)
                .ok_or_else(|| CommandError::invalid(field("shape")).valid(&SHAPE_FIELDS.iter().map(|(name, _)| *name).collect::<Vec<_>>()))?;
            let value = obj.get("value").ok_or_else(|| CommandError::invalid(field("value")))?;
            let value = craft_theme::format::shape_value(shape, value).map_err(|e| CommandError::invalid(format!("{}: {e}", field("value"))))?;
            return Ok(Op::Shape { value, app: app()? });
        }
        if obj.contains_key("removeApp") {
            allow(&["removeApp"])?;
            let app = text("removeApp")?.and_then(|a| AppId::parse(a).ok()).ok_or_else(|| CommandError::invalid(field("removeApp")))?;
            return Ok(Op::RemoveApp(app));
        }
        if obj.contains_key("controls") {
            allow(&["app", "controls"])?;
            let app = app()?.ok_or_else(|| CommandError::invalid(field("app")))?;
            let controls = match text("controls")? {
                Some(SAME) => ControlDerivation::Preserve,
                Some(DISTINCT) => ControlDerivation::Distinct,
                _ => return Err(CommandError::invalid(field("controls")).valid(&[SAME, DISTINCT])),
            };
            return Ok(Op::Controls { app, controls });
        }
        if obj.contains_key("revert") {
            allow(&["revert", "keys"])?;
            if text("revert")? != Some("base") {
                return Err(CommandError::invalid(field("revert")).valid(&["base"]));
            }
            let keys = match obj.get("keys") {
                None => None,
                Some(Value::Array(keys)) => Some(
                    keys.iter()
                        .map(|k| k.as_str().map(str::to_owned).ok_or_else(|| CommandError::invalid(field("keys"))))
                        .collect::<Result<_, _>>()?,
                ),
                Some(_) => return Err(CommandError::invalid(field("keys"))),
            };
            return Ok(Op::RevertToBase { keys });
        }
        let Some(key) = META_KEYS.iter().find(|key| obj.contains_key(**key)) else {
            return Err(CommandError::invalid(obj.keys().next().map_or_else(|| at.to_owned(), |key| field(key))));
        };
        allow(&[key])?;
        meta(key, &obj[*key]).map(Op::Meta).ok_or_else(|| CommandError::invalid(field(key)).valid(&meta_valid(key)))
    }
}

/// The spellings of `controls`: the Controls toggle's two entries.
const SAME: &str = "same";
const DISTINCT: &str = "distinct";

/// The modes' codes.
pub const MODE_CODES: [&str; 2] = ["light", "dark"];

/// The forms of a role source.
const SOURCE_FORMS: [&str; 4] = ["<seed>-<1..12>: accent-9", "<role path>: surface.panel", "#rrggbb or #rrggbbaa", FOLLOW];

/// The seeds' codes.
fn seed_codes() -> Vec<&'static str> {
    Seed::ALL.iter().map(|seed| code::seed_code(*seed)).collect()
}

/// The values a meta op key takes when it takes a closed set.
fn meta_valid(key: &str) -> Vec<&'static str> {
    match key {
        "variants" => VARIANTS.iter().map(|(name, _)| *name).collect(),
        "contrastIntent" => CONTRAST_INTENT.iter().map(|(name, _)| *name).collect(),
        _ => Vec::new(),
    }
}

/// The source word that clears a role's pin.
pub const FOLLOW: &str = "follow";

/// The meta value of op key `key`.
fn meta(key: &str, value: &Value) -> Option<Meta> {
    let text = || value.as_str().map(str::to_owned);
    // `null` or an empty string removes an optional value.
    let optional = || match value {
        Value::Null => Some(None),
        Value::String(s) if s.trim().is_empty() => Some(None),
        Value::String(s) => Some(Some(s.clone())),
        _ => None,
    };
    Some(match key {
        "name" => Meta::Name(text()?),
        "author" => Meta::Author(optional()?),
        "description" => Meta::Description(optional()?),
        "variants" => Meta::Variants(lookup(&VARIANTS, value.as_str()?)?),
        "contrastIntent" => Meta::ContrastIntent(lookup(&CONTRAST_INTENT, value.as_str()?)?),
        "iconPack" => Meta::IconPack(optional()?.map(|id| IconPackId::parse(&id)).transpose().ok()?),
        "appIcons" => Meta::AppIcons(optional()?.map(|id| AppIconSetId::parse(&id)).transpose().ok()?),
        _ => return None,
    })
}

/// The seed whose code is `text`: `neutral`, `accent`, `good`, …
pub fn parse_seed(text: &str) -> Option<Seed> {
    Seed::ALL.into_iter().find(|seed| code::seed_code(*seed) == text)
}

/// `light` or `dark`.
pub fn parse_mode(text: &str) -> Option<Mode> {
    [Mode::Light, Mode::Dark].into_iter().find(|mode| code::mode_code(*mode) == text)
}

/// The codes of the two contrast levels: every `contrast` param and `format.describe` list these.
pub const CONTRAST_CODES: [&str; 2] = ["standard", "high"];

/// `standard` or `high`.
pub fn parse_contrast(text: &str) -> Option<Contrast> {
    [Contrast::Standard, Contrast::High].into_iter().find(|contrast| contrast_code(*contrast) == text)
}

/// The code of a contrast: `standard` or `high`.
pub fn contrast_code(contrast: Contrast) -> &'static str {
    match contrast {
        Contrast::Standard => "standard",
        Contrast::High => "high",
    }
}

/// The text code of a change's key, as `theme.changes` lists it and `{revert: "base", keys}` names it: the op key for
/// a meta value (`name`, `contrastIntent`), the seed's code (`accent`, `accent dark` for one mode), the role's path
/// with its mode, `high` for high contrast and the app (`text.normal dark high photocraft`), `shape.<field>` with the
/// app for an app's own shape.
pub fn key_code(key: &Key) -> String {
    let shape = |field| format!("shape.{}", spelling(&SHAPE_FIELDS, field).unwrap_or_default());
    match key {
        Key::Name => "name".to_owned(),
        Key::Author => "author".to_owned(),
        Key::Description => "description".to_owned(),
        Key::Variants => "variants".to_owned(),
        Key::ContrastIntent => "contrastIntent".to_owned(),
        Key::IconPack => "iconPack".to_owned(),
        Key::AppIcons => "appIcons".to_owned(),
        Key::Seed(seed) => code::seed_code(*seed).to_owned(),
        Key::ModeSeed(mode, seed) => format!("{} {}", code::seed_code(*seed), code::mode_code(*mode)),
        Key::Pin(slot, mode, token) => {
            let mut text = format!("{} {}", token.path(), code::mode_code(*mode));
            if slot.high_contrast {
                text.push_str(" high");
            }
            if let Some(app) = &slot.app {
                text.push(' ');
                text.push_str(app.as_str());
            }
            text
        }
        Key::Shape(field) => shape(*field),
        Key::AppSection(app) => format!("app {app}"),
        Key::AppControls(app) => format!("controls {app}"),
        Key::AppShape(app, field) => format!("{} {app}", shape(*field)),
    }
}

/// A theme value as JSON in the file's spelling; `None` is `null` (unset).
pub fn value_json(value: Option<&ThemeValue>) -> Value {
    let Some(value) = value else { return Value::Null };
    match value {
        ThemeValue::Name(text) | ThemeValue::Text(text) => json!(text),
        ThemeValue::Variants(variants) => json!(spelling(&VARIANTS, *variants)),
        ThemeValue::ContrastIntent(intent) => json!(spelling(&CONTRAST_INTENT, *intent)),
        ThemeValue::IconPack(pack) => json!(pack.to_string()),
        ThemeValue::AppIcons(set) => json!(set.to_string()),
        ThemeValue::Color(color) => json!(color.to_hex()),
        ThemeValue::Pin(entry) => match (entry.reference, entry.color) {
            (Some(token), _) => json!(token.path()),
            (None, Some(color)) => json!(color.to_hex()),
            (None, None) => Value::Null,
        },
        ThemeValue::Shape(shape) => craft_theme::format::shape_json(shape.field(), shape),
        ThemeValue::Section => json!("present"),
        ThemeValue::Controls(ControlDerivation::Distinct) => json!(DISTINCT),
        ThemeValue::Controls(_) => json!(SAME),
    }
}

/// The params object of a command: `null` is no params; anything but an object is refused.
pub(crate) fn params_object(params: &Value) -> Result<Map<String, Value>, CommandError> {
    match params {
        Value::Null => Ok(Map::new()),
        Value::Object(obj) => Ok(obj.clone()),
        _ => Err(CommandError::invalid("params")),
    }
}
