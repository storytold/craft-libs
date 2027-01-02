//! Pro Medium Gray: the mid-grey palette `craft.artcraft` had before it took the launcher's look. PhotoCraft draws its
//! own chrome in that grey and shows this theme's menus and dialogs beside it, so the two must stay the same colour.

use craft_theme::{Appearance, Contrast, Mode, Rgba, Size, TextSize, builtins, resolve};

#[test]
fn pro_medium_gray_keeps_the_grey_photocraft_draws_its_panels_in() {
    let panel_of = |id: &str, app: Option<&str>| {
        let theme = builtins().iter().find(|theme| theme.id.as_str() == id).unwrap_or_else(|| panic!("{id} is not built in"));
        let app = app.map(|app| theme.apps.keys().find(|key| key.as_str() == app).unwrap_or_else(|| panic!("{id} has no {app} section")));
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        resolve(theme, appearance, app).tokens.color.surface.panel
    };
    let grey = Rgba::rgb(0x53, 0x53, 0x53);
    // The apps that show this theme as their medium dark.
    for app in [None, Some("photocraft"), Some("vectorcraft")] {
        assert_eq!(panel_of("craft.pro-medium-gray", app), grey, "{app:?}");
    }
}
