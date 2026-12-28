//! Which desktop's own settings schemas hold the text size, contrast and animations, how their tools are run, and
//! whether an X11 window's scale already carries the text size.
//!
//! The portal answers first where it has a preference; these answer where it has none, as the desktop's own tools
//! (`gsettings`) report them. In a Flatpak those tools run on the host (`flatpak-spawn --host`), where the desktop's
//! settings are; in the sandbox they read the sandbox's defaults.

/// The desktop whose schemas hold the accessibility settings, from `XDG_CURRENT_DESKTOP`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Schemas {
    /// GNOME and the desktops built on it (Unity, Budgie, Pantheon, Ubuntu's session): `org.gnome.desktop.*`.
    Gnome,
    /// Cinnamon (Linux Mint names its session `X-Cinnamon`), which keeps its own `org.cinnamon.*` schemas.
    Cinnamon,
    /// Any other desktop: its schemas, if installed, are not what it applies.
    Other,
}

impl Schemas {
    /// The schemas of the desktop `current` names (`XDG_CURRENT_DESKTOP`, entries split by `:`).
    pub(super) fn of(current: &str) -> Schemas {
        let names: Vec<String> = current.split(':').map(|name| name.trim().to_ascii_lowercase()).collect();
        let is = |any: &[&str]| names.iter().any(|name| any.contains(&name.as_str()));
        if is(&["cinnamon", "x-cinnamon"]) {
            Schemas::Cinnamon
        } else if is(&["gnome", "unity", "budgie", "pantheon", "ubuntu"]) {
            Schemas::Gnome
        } else {
            Schemas::Other
        }
    }

    /// The schema whose `text-scaling-factor` is the desktop's text size.
    pub(super) fn text_scale_schema(self) -> Option<&'static str> {
        match self {
            Schemas::Gnome => Some(GNOME_INTERFACE),
            Schemas::Cinnamon => Some(CINNAMON_INTERFACE),
            Schemas::Other => None,
        }
    }
}

pub(super) const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
pub(super) const CINNAMON_INTERFACE: &str = "org.cinnamon.desktop.interface";

/// Whether the text size is already in the window's own scale on X11: GNOME's and Cinnamon's settings daemons turn
/// the text size into the Xft DPI, which the window toolkit reads as the window's scale, unless
/// `WINIT_X11_SCALE_FACTOR` sets that scale outright. Wayland and the other desktops keep the two apart; the host
/// knows which of X11 and Wayland the window is on.
pub(super) fn text_in_x11_window(schemas: Schemas, var: impl Fn(&str) -> Option<String>) -> bool {
    schemas != Schemas::Other && !var("WINIT_X11_SCALE_FACTOR").is_some_and(|value| !value.is_empty())
}

/// The words that run `gsettings get schema key`: on the host from a Flatpak (`sandboxed`), as is elsewhere.
pub(super) fn gsettings_get<'a>(sandboxed: bool, schema: &'a str, key: &'a str) -> Vec<&'a str> {
    let get = ["gsettings", "get", schema, key];
    if sandboxed { [&["flatpak-spawn", "--host"][..], &get[..]].concat() } else { get.to_vec() }
}

/// The desktop's contrast from its own schemas, as `ask(schema, key)` prints the value: Cinnamon's high contrast is its
/// high-contrast theme (printed quoted), GNOME's the `high-contrast` switch. `Some(true)` is high.
pub(super) async fn high_contrast<F: std::future::Future<Output = Option<String>>>(
    schemas: Schemas,
    ask: impl Fn(&'static str, &'static str) -> F,
) -> Option<bool> {
    match schemas {
        Schemas::Cinnamon => ask(CINNAMON_INTERFACE, "gtk-theme").await.map(|theme| theme.contains("HighContrast")),
        Schemas::Gnome => ask("org.gnome.desktop.a11y.interface", "high-contrast").await.as_deref().and_then(switch),
        Schemas::Other => None,
    }
}

/// Whether the desktop's own schemas ask for reduced motion: Cinnamon's desktop effects, or GNOME's animations, off.
pub(super) async fn reduced_motion<F: std::future::Future<Output = Option<String>>>(
    schemas: Schemas,
    ask: impl Fn(&'static str, &'static str) -> F,
) -> Option<bool> {
    let on = match schemas {
        Schemas::Cinnamon => ask("org.cinnamon", "desktop-effects").await,
        Schemas::Gnome => ask(GNOME_INTERFACE, "enable-animations").await,
        Schemas::Other => None,
    };
    on.as_deref().and_then(switch).map(|on| !on)
}

/// A switch as `gsettings` prints it.
fn switch(said: &str) -> Option<bool> {
    match said.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Schemas, gsettings_get, high_contrast, reduced_motion, text_in_x11_window};
    use std::cell::RefCell;

    /// A desktop whose `gsettings` answers from `known` (`schema key`); every key asked is noted.
    fn answers<'a>(
        known: &'a [(&str, &str)],
        asked: &'a RefCell<Vec<String>>,
    ) -> impl Fn(&'static str, &'static str) -> std::future::Ready<Option<String>> + 'a {
        move |schema, key| {
            let words = format!("{schema} {key}");
            asked.borrow_mut().push(words.clone());
            std::future::ready(known.iter().find(|(asked, _)| *asked == words).map(|(_, said)| said.to_string()))
        }
    }

    // Production LoopCraft's `cinnamon_is_read_from_its_own_schemas_under_either_session_name` (c4e01b3): Mint's
    // session names, its high-contrast theme and its desktop effects; GNOME's schemas are not asked there.
    #[test]
    fn cinnamon_is_read_from_its_own_schemas_under_either_session_name() {
        let asked = RefCell::new(Vec::new());
        let mint = [("org.cinnamon.desktop.interface gtk-theme", "'HighContrast'\n"), ("org.cinnamon desktop-effects", "false\n")];
        for session in ["X-Cinnamon", "Cinnamon"] {
            let schemas = Schemas::of(session);
            assert_eq!(schemas, Schemas::Cinnamon, "{session}");
            assert_eq!(futures_lite::future::block_on(high_contrast(schemas, answers(&mint, &asked))), Some(true), "{session}");
            assert_eq!(futures_lite::future::block_on(reduced_motion(schemas, answers(&mint, &asked))), Some(true), "{session}");
        }
        let plain = [("org.cinnamon.desktop.interface gtk-theme", "'Mint-Y'\n"), ("org.cinnamon desktop-effects", "true\n")];
        assert_eq!(futures_lite::future::block_on(high_contrast(Schemas::Cinnamon, answers(&plain, &asked))), Some(false));
        assert_eq!(futures_lite::future::block_on(reduced_motion(Schemas::Cinnamon, answers(&plain, &asked))), Some(false));
        assert!(asked.borrow().iter().all(|words| !words.starts_with("org.gnome")), "{:?}", asked.borrow());
    }

    // GNOME and the desktops built on it answer from GNOME's schemas; a desktop without them asks nothing.
    #[test]
    fn gnome_is_read_from_its_schemas_and_other_desktops_ask_nothing() {
        let asked = RefCell::new(Vec::new());
        let gnome = [("org.gnome.desktop.a11y.interface high-contrast", "true\n"), ("org.gnome.desktop.interface enable-animations", "false\n")];
        for session in ["ubuntu:GNOME", "GNOME", "Budgie:GNOME", "Pantheon", "Unity"] {
            let schemas = Schemas::of(session);
            assert_eq!(schemas, Schemas::Gnome, "{session}");
            assert_eq!(futures_lite::future::block_on(high_contrast(schemas, answers(&gnome, &asked))), Some(true));
            assert_eq!(futures_lite::future::block_on(reduced_motion(schemas, answers(&gnome, &asked))), Some(true));
        }
        asked.borrow_mut().clear();
        for session in ["KDE", "XFCE", ""] {
            assert_eq!(Schemas::of(session), Schemas::Other, "{session}");
            assert_eq!(futures_lite::future::block_on(high_contrast(Schemas::of(session), answers(&gnome, &asked))), None);
            assert_eq!(futures_lite::future::block_on(reduced_motion(Schemas::of(session), answers(&gnome, &asked))), None);
        }
        assert!(asked.borrow().is_empty(), "{:?}", asked.borrow());
    }

    // Production's `in_the_flatpak_the_desktops_own_settings_are_read_on_the_host`: in the sandbox `gsettings` reads the
    // sandbox's defaults, so it runs on the host.
    #[test]
    fn in_the_flatpak_the_desktops_own_settings_are_read_on_the_host() {
        let key = ("org.cinnamon.desktop.interface", "text-scaling-factor");
        assert_eq!(gsettings_get(true, key.0, key.1)[..2], ["flatpak-spawn", "--host"]);
        assert_eq!(gsettings_get(true, key.0, key.1)[2..], gsettings_get(false, key.0, key.1)[..]);
        assert_eq!(gsettings_get(false, key.0, key.1)[0], "gsettings");
    }

    // Production's `on_x11_gnome_and_cinnamon_already_scale_the_window_by_the_text_size`, the desktop's half: GNOME's and
    // Cinnamon's daemons put the text size into the X11 window's scale, unless the toolkit is told the scale outright.
    #[test]
    fn gnome_and_cinnamon_put_the_text_size_in_an_x11_windows_scale() {
        let nothing = |_: &str| None;
        for current in ["X-Cinnamon", "Cinnamon", "ubuntu:GNOME", "GNOME"] {
            assert!(text_in_x11_window(Schemas::of(current), nothing), "{current}");
        }
        assert!(!text_in_x11_window(Schemas::of("KDE"), nothing) && !text_in_x11_window(Schemas::of("XFCE"), nothing));
        let told = |name: &str| (name == "WINIT_X11_SCALE_FACTOR").then(|| "1".to_string());
        assert!(!text_in_x11_window(Schemas::Gnome, told));
        let blank = |name: &str| (name == "WINIT_X11_SCALE_FACTOR").then(String::new);
        assert!(text_in_x11_window(Schemas::Gnome, blank), "an empty value tells the toolkit nothing");
    }
}
