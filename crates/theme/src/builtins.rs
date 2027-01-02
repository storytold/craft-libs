//! The built-in themes: nineteen `craft-design-theme` files in `crates/theme/themes/`, embedded in
//! the binary and parsed once.

use std::sync::LazyLock;

use super::ThemeDef;
use super::format;
use crate::SUITE_DEFAULT;

/// Each built-in's file name (without `.json`) and its text.
pub(super) const SOURCES: [(&str, &str); 19] = [
    ("artcraft", include_str!("../themes/artcraft.json")),
    ("pro", include_str!("../themes/pro.json")),
    ("pro-light-gray", include_str!("../themes/pro-light-gray.json")),
    ("graphite", include_str!("../themes/graphite.json")),
    ("studio", include_str!("../themes/studio.json")),
    ("solarized-dark", include_str!("../themes/solarized-dark.json")),
    ("adwaita", include_str!("../themes/adwaita.json")),
    ("breeze", include_str!("../themes/breeze.json")),
    ("classic", include_str!("../themes/classic.json")),
    ("soft", include_str!("../themes/soft.json")),
    // PLAN: an `apps` block takes pins and no seeds, so TextureCraft's bad and warn hues pin only
    // `status.*.solid` there; the other status tokens keep the theme's ramps.
    ("vectorcraft-modern", include_str!("../themes/vectorcraft-modern.json")),
    ("vectorcraft-modern-medium", include_str!("../themes/vectorcraft-modern-medium.json")),
    ("solarized-light", include_str!("../themes/solarized-light.json")),
    ("tokyo-night", include_str!("../themes/tokyo-night.json")),
    ("nord", include_str!("../themes/nord.json")),
    ("one-dark", include_str!("../themes/one-dark.json")),
    ("gruvbox", include_str!("../themes/gruvbox.json")),
    ("loopcraft-charcoal", include_str!("../themes/loopcraft-charcoal.json")),
    ("loopcraft-desk", include_str!("../themes/loopcraft-desk.json")),
];

static BUILTINS: LazyLock<Vec<ThemeDef>> = LazyLock::new(load);

/// Parses every embedded file, without the search for reference cycles that
/// `every_builtin_passes_the_full_check` runs on each of them.
// An invalid embedded file is a build defect that the built-in tests catch.
#[allow(clippy::panic)]
fn load() -> Vec<ThemeDef> {
    SOURCES
        .iter()
        .map(|(name, text)| match format::parse_builtin(text.as_bytes()) {
            Ok(file) => file.theme,
            Err(errors) => {
                let list: Vec<String> = errors.0.iter().map(ToString::to_string).collect();
                panic!("built-in theme {name}.json is invalid: {}", list.join("; "))
            }
        })
        .collect()
}

/// The built-in themes, in picker order. Panics if an embedded file is invalid, which the
/// built-in tests rule out.
pub fn builtins() -> &'static [ThemeDef] {
    &BUILTINS
}

/// The built-in [`SUITE_DEFAULT`], the last fallback of selection resolution.
// Its absence is a build defect that the built-in tests catch.
#[allow(clippy::expect_used)]
pub(super) fn suite_default() -> &'static ThemeDef {
    builtins().iter().find(|t| t.id.as_str() == SUITE_DEFAULT).expect("SUITE_DEFAULT is a built-in")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every embedded file passes the full check of a theme file, the reference cycles included.
    #[test]
    fn every_builtin_passes_the_full_check() {
        for (name, text) in SOURCES {
            match format::parse(text.as_bytes()) {
                Ok(file) => assert!(file.theme.id.is_builtin(), "{name}.json: stores look for its id in the library"),
                Err(errors) => panic!("{name}.json: {errors:?}"),
            }
        }
    }

    /// Loading the built-ins parses each file once and does not search it for reference cycles.
    #[test]
    fn loading_the_builtins_does_not_search_for_reference_cycles() {
        format::CYCLE_SEARCHES.set(0);
        let themes = load();
        assert_eq!(themes.len(), SOURCES.len());
        assert_eq!(format::CYCLE_SEARCHES.get(), 0, "cycle searches while loading the built-ins");
        // A file read with the full check is searched.
        assert!(format::parse(SOURCES[0].1.as_bytes()).is_ok());
        assert_eq!(format::CYCLE_SEARCHES.get(), 1);
    }
}
