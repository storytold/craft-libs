//! The words the theme panels use for tokens, sources, sizes and counts.

use crate::code::{Coded, Mark};
use craft_theme::edit::{Change, Key, PinSlot, Seed, ShapeField, Value};
use craft_theme::{ColorToken, Mode, SizeLayer, SizeValue};

/// The label of the button that pins a failing pair's foreground to the nearest passing colour in each mode it fails.
pub const FIX: &str = "Fix";

/// The name of the button that shows a pair's places in the preview.
pub const SHOW_IN_PREVIEW: &str = "Show in preview";

/// The tooltip of a seed control that takes no edit while an app is in scope.
pub const SEEDS_LOCKED: &str = "Seeds belong to the theme: switch to All apps";

/// The label of the undo step that fixes contrast.
pub const FIX_CONTRAST: &str = "Fix contrast";

/// The token's group as in `ColorTokens`: its first path segment.
pub(crate) fn group_of(token: ColorToken) -> &'static str {
    let path = token.path();
    path.split_once('.').map_or(path, |(group, _)| group)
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
        Key::Author => "Author".to_owned(),
        Key::Description => "Description".to_owned(),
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

/// The code of a change: `accent`, `accent` with the dark mark, `state.selected` with the dark and high-contrast marks
/// (and the app's id for an app's value), `shape.radius`.
pub(crate) fn change_code(change: &Change) -> Coded {
    match &change.key {
        Key::Seed(seed) => Coded::new([], crate::code::seed_code(*seed)),
        Key::ModeSeed(mode, seed) => Coded::new([Mark::of_mode(*mode)], crate::code::seed_code(*seed)),
        Key::Pin(slot, mode, token) => {
            let marks = [Some(Mark::of_mode(*mode)), slot.high_contrast.then_some(Mark::HighContrast)].into_iter().flatten();
            let mut text = token.path().to_owned();
            if let Some(app) = &slot.app {
                text.push_str(&format!(" {app}"));
            }
            Coded::new(marks, text)
        }
        Key::Shape(field) => Coded::new([], format!("shape.{}", shape_name(*field).to_lowercase().replace(' ', "-"))),
        Key::AppShape(app, field) => Coded::new([], format!("shape.{} {app}", shape_name(*field).to_lowercase().replace(' ', "-"))),
        _ => Coded::new([], change_words(change)),
    }
}

/// A change's value as text; `None` is "unset". Colours show as hex too, beside their chip.
pub(crate) fn value_text(value: Option<&Value>) -> String {
    let Some(value) = value else { return "unset".to_owned() };
    match value {
        Value::Name(name) | Value::Text(name) => name.clone(),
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

/// The tooltip of the mark that lists the roles a seed would drive were they not set by hand.
pub const BY_HAND: &str = "Set by hand: the seed would drive these roles if they followed it";

/// What the Seed inspector says of a seed whose roles are all set by hand.
pub const ALL_BY_HAND: &str = "Every role this seed would drive is set by hand, so changing it changes nothing here.";

/// What a seed does, as the tooltip of its button in Basics.
pub(crate) fn seed_tip(seed: Seed) -> &'static str {
    match seed {
        Seed::Neutral => "Greys of surfaces, lines and text. Chroma stays low, so a strong colour only tints them",
        Seed::Accent => "The brand colour: selection, focus, primary buttons and links",
        Seed::Good => "Success colours: confirmations and passing checks",
        Seed::Warn => "Warning colours: cautions",
        Seed::Bad => "Error colours: failures and destructive actions",
        Seed::Info => "Information colours: notices and hints",
    }
}

/// The label of the action that unpins every role a seed would drive.
pub(crate) fn drive_all(seed: Seed) -> String {
    format!("Let {} drive all", crate::code::seed_code(seed))
}

/// The text of a seed's drive count: the roles it moves and those set by hand.
pub(crate) fn drives_line(drives: usize, by_hand: usize) -> String {
    if by_hand == 0 { format!("drives {drives}") } else { format!("drives {drives} · {by_hand} by hand") }
}

/// What a Shape row changes, as the tooltip of its control.
pub(crate) fn shape_tip(label: &str) -> &'static str {
    match label {
        "Controls" => "Corner radius of buttons, fields and other controls, added to the density's radius",
        "Popups" => "Corner radius of menus, popovers and tooltips, added to the density's radius",
        "Windows" => "Corner radius of dialogs and floating windows, added to the density's radius",
        "Panels" => "Corner radius of docked panels, added to the density's radius",
        "Buttons" => "Corner radius of buttons alone, in points",
        "Edge" => "Whether controls and panels have a flat edge or a raised, bevelled one",
        "Knob" => "The thumb of sliders: a round dot or a narrow tab",
        "Wells" => "The colour wells that show the foreground and background colours: square or round",
        _ => "",
    }
}

/// The help line of a Shape row that has no value of its own to show.
pub(crate) fn shape_help(label: &str) -> Option<&'static str> {
    match label {
        "Knob" => Some("Slider thumbs"),
        "Wells" => Some("Foreground and background colour wells"),
        _ => None,
    }
}
