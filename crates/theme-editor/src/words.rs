//! The words the theme panels use for tokens, sources, sizes and counts.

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
