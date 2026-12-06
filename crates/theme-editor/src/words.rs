//! The words the theme panels use for tokens, sources, sizes and counts.

use craft_theme::edit::{Change, Key, PinSlot, Seed, ShapeField, Value};
use craft_theme::{AppId, ColorSource, ColorToken, Contrast, Mode, PinLayer, Size, SizeLayer, SizeOrigin, SizeValue, StatusKind};

/// The count of a contrast job in words: "3 pairs below minimum" in Standard contrast, "3 pairs fail" in High, which
/// must meet every minimum; `None` while the job runs.
pub fn count_words(count: Option<usize>, contrast: Contrast) -> String {
    let Some(count) = count else { return "Checking…".to_owned() };
    let pairs = if count == 1 { "1 pair".to_owned() } else { format!("{count} pairs") };
    match (count, contrast) {
        (0, _) => "Every pair meets its minimum".to_owned(),
        (1, Contrast::High) => format!("{pairs} fails"),
        (_, Contrast::High) => format!("{pairs} fail"),
        _ => format!("{pairs} below minimum"),
    }
}

/// "Dark, High contrast, Compact", with the app's id first for an app section.
pub fn appearance_words(app: Option<&AppId>, mode: Mode, contrast: Contrast, size: Size) -> String {
    let app = app.map_or(String::new(), |app| format!("{app}: "));
    let mode = if mode == Mode::Light { "Light" } else { "Dark" };
    let contrast = if contrast == Contrast::High { "High contrast" } else { "Standard contrast" };
    let size = if size == Size::Compact { "Compact" } else { "Comfortable" };
    format!("{app}{mode}, {contrast}, {size}")
}

/// The label of the button that pins a failing pair's foreground to the nearest passing colour.
pub const NEAREST_PASSING: &str = "Use nearest passing colour";

/// The token's group as in `ColorTokens`: its first path segment.
pub(crate) fn group_of(token: ColorToken) -> &'static str {
    let path = token.path();
    path.split_once('.').map_or(path, |(group, _)| group)
}

/// The heading a size row is listed under.
pub(crate) fn size_group(origin: &SizeOrigin) -> &'static str {
    match origin.path.split_once('.').map_or(origin.path.as_str(), |(group, _)| group) {
        "size" => "sizes",
        "space" => "spacing",
        "radius" => "corner radii",
        _ => "type",
    }
}

/// A size value as shown in a list and the detail.
pub(crate) fn value_words(value: SizeValue) -> String {
    match value {
        SizeValue::Number(n) => n.to_string(),
    }
}

/// The layer that set a size, in words.
pub(crate) fn layer_words(layer: SizeLayer) -> &'static str {
    match layer {
        SizeLayer::SizeSet => "size set",
        SizeLayer::App => "app",
        _ => "other",
    }
}

/// Where a pin came from.
pub(crate) fn pin_words(layer: PinLayer) -> &'static str {
    match layer {
        PinLayer::Theme => "theme pin",
        PinLayer::App => "app pin",
        PinLayer::ThemeHighContrast => "theme high-contrast pin",
        PinLayer::AppHighContrast => "app high-contrast pin",
        _ => "pin",
    }
}

fn status_name(kind: StatusKind) -> &'static str {
    match kind {
        StatusKind::Good => "good",
        StatusKind::Warn => "warn",
        StatusKind::Bad => "bad",
        StatusKind::Info => "info",
    }
}

/// The ramp a colour takes its step from.
pub(crate) fn ramp_name(source: ColorSource) -> String {
    match source {
        ColorSource::Neutral(_) | ColorSource::Anchored(_) | ColorSource::StateVariant { .. } | ColorSource::NeutralAlpha(..) => "neutral".to_owned(),
        ColorSource::Accent(_) | ColorSource::AccentMix { .. } => "accent".to_owned(),
        ColorSource::Status(kind, _) | ColorSource::StatusMix { kind, .. } => format!("status {}", status_name(kind)),
        _ => String::new(),
    }
}

fn mode_name(mode: Mode) -> &'static str {
    if mode == Mode::Light { "Light" } else { "Dark" }
}

fn seed_name(seed: Seed) -> &'static str {
    match seed {
        Seed::Neutral => "Neutral",
        Seed::Accent => "Accent",
        Seed::Good => "Good",
        Seed::Warn => "Warn",
        Seed::Bad => "Bad",
        Seed::Info => "Info",
    }
}

fn shape_name(field: ShapeField) -> &'static str {
    match field {
        ShapeField::Radius => "Radius set",
        ShapeField::RadiusOffset => "Radius offset",
        ShapeField::ButtonRadius => "Button radius",
        ShapeField::Edge => "Edge style",
        ShapeField::Knob => "Knob",
        ShapeField::Wells => "Wells",
    }
}

/// "Dark, High contrast, PhotoCraft" for a pin slot and mode: where a pin applies.
fn slot_words(slot: &PinSlot, mode: Mode) -> String {
    let mut words = mode_name(mode).to_owned();
    if slot.high_contrast {
        words.push_str(", High contrast");
    }
    if let Some(app) = &slot.app {
        words.push_str(", ");
        words.push_str(app.as_str());
    }
    words
}

/// The key of a change in words: "Accent seed", "Dark accent seed", "Pin text.normal (Dark, High contrast)".
pub(crate) fn change_words(change: &Change) -> String {
    match &change.key {
        Key::Name => "Name".to_owned(),
        Key::Variants => "Variants".to_owned(),
        Key::ContrastIntent => "Contrast intent".to_owned(),
        Key::IconPack => "Icons".to_owned(),
        Key::AppIcons => "App icons".to_owned(),
        Key::Seed(seed) => format!("{} seed", seed_name(*seed)),
        Key::ModeSeed(mode, seed) => format!("{} {} seed", mode_name(*mode), seed_name(*seed).to_lowercase()),
        Key::Pin(slot, mode, token) => {
            let kind = match &change.draft.as_ref().or(change.saved.as_ref()) {
                Some(Value::Pin(entry)) if entry.reference.is_some() && entry.color.is_none() => "Reference",
                _ => "Pin",
            };
            format!("{kind} {} ({})", token.path(), slot_words(slot, *mode))
        }
        Key::Shape(field) => shape_name(*field).to_owned(),
        Key::AppSection(app) => format!("App {app}"),
        Key::AppControls(app) => format!("Controls ({app})"),
        Key::AppShape(app, field) => format!("{} ({app})", shape_name(*field)),
    }
}

/// A change's value as text; `None` is "unset". Colours show as hex too, beside their chip.
pub(crate) fn value_text(value: Option<&Value>) -> String {
    let Some(value) = value else { return "unset".to_owned() };
    match value {
        Value::Name(name) => name.clone(),
        Value::Variants(variants) => match variants {
            craft_theme::Variants::Both => "Light and dark",
            craft_theme::Variants::LightOnly => "Light only",
            craft_theme::Variants::DarkOnly => "Dark only",
        }
        .to_owned(),
        Value::ContrastIntent(intent) => format!("{intent:?}"),
        Value::IconPack(pack) => pack.to_string(),
        Value::AppIcons(set) => set.to_string(),
        Value::Color(color) => color.to_hex(),
        Value::Pin(entry) => match (entry.color, entry.reference) {
            (Some(color), _) => color.to_hex(),
            (None, Some(token)) => format!("same as {}", token.path()),
            (None, None) => "unset".to_owned(),
        },
        Value::Shape(shape) => shape_text(shape),
        Value::Section => "present".to_owned(),
        Value::Controls(controls) => match controls {
            craft_theme::ControlDerivation::Preserve => "Shared hover fill",
            craft_theme::ControlDerivation::Distinct => "Distinct",
        }
        .to_owned(),
    }
}

fn shape_text(shape: &craft_theme::edit::ShapeValue) -> String {
    use craft_theme::edit::ShapeValue as S;
    fn option<T: std::fmt::Debug>(value: &Option<T>) -> String {
        value.as_ref().map_or_else(|| "Preset".to_owned(), |value| format!("{value:?}"))
    }
    match shape {
        S::Radius(v) => option(v),
        S::RadiusOffset(v) => option(v),
        S::ButtonRadius(v) => option(v),
        S::Edge(v) => option(v),
        S::Knob(v) => option(v),
        S::Wells(v) => option(v),
    }
}

/// The color a change's value shows as a chip, when it is one.
pub(crate) fn value_color(value: Option<&Value>) -> Option<craft_theme::Rgba> {
    match value? {
        Value::Color(color) => Some(*color),
        Value::Pin(entry) => entry.color,
        _ => None,
    }
}
