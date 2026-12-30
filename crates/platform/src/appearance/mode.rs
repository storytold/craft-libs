//! The system's light or dark mode, from what each system's settings say.

use super::Theme;

/// macOS' settings. `style` is the user default `AppleInterfaceStyle`: `Dark`, or not set in the light mode. With the
/// automatic mode it follows the time of day. `NSRequiresAquaSystemAppearance` keeps the app light in the dark mode
/// (<https://developer.apple.com/documentation/appkit/choosing-a-specific-appearance-for-your-macos-app>):
/// `aqua_default` is the user default of that name, which wins where it is set, and `aqua_bundle` the key of the app's
/// `Info.plist`. `None` for a style this doesn't know.
#[cfg(any(target_os = "macos", test))]
pub(super) fn from_macos(style: Option<&str>, aqua_default: Option<bool>, aqua_bundle: Option<bool>) -> Option<Theme> {
    if aqua_default.or(aqua_bundle) == Some(true) {
        return Some(Theme::Light);
    }
    match style {
        None | Some("Light") => Some(Theme::Light),
        Some("Dark") => Some(Theme::Dark),
        Some(_) => None,
    }
}

/// Windows' mode for apps, from the red, green and blue of the system's text color: light text is the dark mode
/// (<https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-windows-themes>). A contrast
/// theme is light, as the windowing integration reports it: its text can be light too. `contrast_before` and
/// `contrast_after` are whether one is on, asked before and after the color. `None` when the color or either of them
/// could not be read, or when a contrast theme came or went between them.
#[cfg(any(windows, test))]
pub(super) fn from_windows(text: Option<[u8; 3]>, contrast_before: Option<bool>, contrast_after: Option<bool>) -> Option<Theme> {
    if contrast_before? != contrast_after? {
        return None;
    }
    if contrast_after? {
        return Some(Theme::Light);
    }
    let [red, green, blue] = text?.map(u32::from);
    let light_text = 5 * green + 2 * red + blue > 8 * 128;
    Some(if light_text { Theme::Dark } else { Theme::Light })
}

#[cfg(test)]
mod tests {
    use super::{Theme, from_macos, from_windows};

    #[test]
    fn macos_is_dark_only_where_the_style_says_so_and_the_app_follows_it() {
        let dark = Some("Dark");
        assert_eq!(from_macos(dark, None, None), Some(Theme::Dark));
        assert_eq!(from_macos(None, None, None), Some(Theme::Light), "the light mode leaves the style out");
        assert_eq!(from_macos(Some("Light"), None, None), Some(Theme::Light));
        assert_eq!(from_macos(Some("Sepia"), None, None), None, "an unknown style is no answer");

        assert_eq!(from_macos(dark, None, Some(true)), Some(Theme::Light), "an app that requires Aqua stays light");
        assert_eq!(from_macos(dark, None, Some(false)), Some(Theme::Dark));
        assert_eq!(from_macos(dark, Some(true), Some(false)), Some(Theme::Light), "the user default wins");
        assert_eq!(from_macos(dark, Some(false), Some(true)), Some(Theme::Dark), "the user default wins");
    }

    #[test]
    fn windows_is_dark_where_the_text_is_light() {
        let mode = |text| from_windows(Some(text), Some(false), Some(false));
        assert_eq!(mode([255, 255, 255]), Some(Theme::Dark));
        assert_eq!(mode([0, 0, 0]), Some(Theme::Light));
        // Green weighs most and blue least.
        assert_eq!(mode([0, 255, 0]), Some(Theme::Dark));
        assert_eq!(mode([255, 0, 255]), Some(Theme::Light));
        assert_eq!(from_windows(None, Some(false), Some(false)), None, "a failed read is no answer");
    }

    #[test]
    fn light_text_of_a_windows_contrast_theme_is_not_the_dark_mode() {
        let light_text = Some([255, 255, 255]);
        assert_eq!(from_windows(light_text, Some(true), Some(true)), Some(Theme::Light));
        assert_eq!(from_windows(light_text, None, Some(false)), None);
        assert_eq!(from_windows(light_text, Some(false), None), None);
        assert_eq!(from_windows(light_text, Some(false), Some(true)), None, "it came on around the read of the text");
        assert_eq!(from_windows(light_text, Some(true), Some(false)), None, "it went off around the read of the text");
    }
}
