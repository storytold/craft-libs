//! The Linux desktop with its version, and the versions of the desktop portals.

use std::collections::BTreeMap;

use serde::Serialize;

use super::probe::{Os, Probe};

/// The window system that the session runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SessionKind {
    /// Wayland.
    Wayland,
    /// X11.
    X11,
}

/// The Linux desktop of the session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DesktopFacts {
    /// The desktop or window manager; `other` for one that is not in the list of known names.
    pub name: &'static str,
    /// Its version, where the system tells it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The window system of the session. An app can still run through XWayland in a Wayland session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionKind>,
}

/// The versions of the desktop portal's interfaces, by name. Without a portal, or where the portal leaves out an
/// interface because no installed part answers it, the name is missing.
pub type PortalVersions = BTreeMap<&'static str, u32>;

/// An entry of `XDG_CURRENT_DESKTOP` in lower case, and the name for a report.
const DESKTOPS: [(&str, &str); 23] = [
    ("gnome", "GNOME"),
    ("gnome-flashback", "GNOME Flashback"),
    ("gnome-classic", "GNOME Classic"),
    ("kde", "KDE Plasma"),
    ("xfce", "Xfce"),
    ("x-cinnamon", "Cinnamon"),
    ("cinnamon", "Cinnamon"),
    ("mate", "MATE"),
    ("lxqt", "LXQt"),
    ("lxde", "LXDE"),
    ("budgie", "Budgie"),
    ("pantheon", "Pantheon"),
    ("cosmic", "COSMIC"),
    ("unity", "Unity"),
    ("deepin", "Deepin"),
    ("dde", "Deepin"),
    ("sway", "sway"),
    ("hyprland", "Hyprland"),
    ("niri", "niri"),
    ("river", "river"),
    ("labwc", "labwc"),
    ("i3", "i3"),
    ("enlightenment", "Enlightenment"),
];

/// The desktop of the session; `None` when no variable names one. `shell_version` asks GNOME's shell for its version.
pub(super) fn desktop(os: Os, probe: &dyn Probe, shell_version: impl FnOnce() -> Option<String>) -> Option<DesktopFacts> {
    if os != Os::Linux {
        return None;
    }
    let names = ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"].into_iter().find_map(|name| probe.var(name))?;
    // `ubuntu:GNOME` and `Budgie:GNOME` name the more exact desktop first.
    let known = |entry: &str| DESKTOPS.iter().find(|(id, _)| entry.eq_ignore_ascii_case(id)).map(|(_, name)| *name);
    let name = names.split(':').find_map(known).unwrap_or("other");
    let version = match name {
        "KDE Plasma" => plasma_version(probe),
        "GNOME" | "GNOME Classic" => gnome_version(probe).or_else(shell_version),
        "Cinnamon" => probe.var("CINNAMON_VERSION"),
        "MATE" => probe.read("/usr/share/mate-about/mate-version.xml").and_then(|xml| xml_version(&xml, &["platform", "minor", "micro"])),
        _ => None,
    };
    Some(DesktopFacts { name, version: version.as_deref().and_then(version_text), session: session(probe) })
}

/// The window system of the session. A sandbox can hide the Wayland socket, so the type of the session counts first.
pub(super) fn session(probe: &dyn Probe) -> Option<SessionKind> {
    match probe.var("XDG_SESSION_TYPE").as_deref() {
        Some("wayland") => Some(SessionKind::Wayland),
        Some("x11") => Some(SessionKind::X11),
        _ if probe.var("WAYLAND_DISPLAY").is_some() => Some(SessionKind::Wayland),
        _ => probe.var("DISPLAY").map(|_| SessionKind::X11),
    }
}

/// `text` when it looks like a version.
fn version_text(text: &str) -> Option<String> {
    let text = text.trim();
    let plain = text.len() <= 32 && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '~' | '+'));
    (plain && text.starts_with(|c: char| c.is_ascii_digit())).then(|| text.to_owned())
}

/// Plasma writes its version into its session files. `KDE_SESSION_VERSION` has the first number only.
fn plasma_version(probe: &dyn Probe) -> Option<String> {
    ["/usr/share/wayland-sessions/plasma.desktop", "/usr/share/xsessions/plasmax11.desktop", "/usr/share/xsessions/plasma.desktop"]
        .into_iter()
        .filter_map(|path| probe.read(path))
        .find_map(|text| text.lines().find_map(|line| line.strip_prefix("X-KDE-PluginInfo-Version=")).and_then(version_text))
        .or_else(|| probe.var("KDE_SESSION_VERSION"))
}

fn gnome_version(probe: &dyn Probe) -> Option<String> {
    let version = xml_version(&probe.read("/usr/share/gnome/gnome-version.xml")?, &["platform", "minor", "micro"])?;
    version_text(&version)
}

/// The numbers in the elements `parts` of `xml`, joined with dots, up to the first one that is missing.
fn xml_version(xml: &str, parts: &[&str]) -> Option<String> {
    let number = |part: &&str| {
        let text = xml.split_once(&format!("<{part}>"))?.1.split_once("</")?.0.trim();
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.to_owned())
    };
    let numbers: Vec<String> = parts.iter().map_while(number).collect();
    (!numbers.is_empty()).then(|| numbers.join("."))
}

/// The session bus. A call that takes longer than any time limit of a report ends too, so its thread does not stay.
#[cfg(target_os = "linux")]
fn session_bus() -> Option<zbus::blocking::Connection> {
    zbus::blocking::connection::Builder::session().ok()?.method_timeout(std::time::Duration::from_secs(20)).build().ok()
}

#[cfg(target_os = "linux")]
fn property<T>(bus: &zbus::blocking::Connection, service: &'static str, path: &'static str, interface: &str, name: &str) -> zbus::Result<T>
where
    T: TryFrom<zbus::zvariant::OwnedValue>,
    T::Error: Into<zbus::Error>,
{
    let reply = bus.call_method(Some(service), path, Some("org.freedesktop.DBus.Properties"), "Get", &(interface, name))?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize()?;
    T::try_from(value).map_err(Into::into)
}

/// The version that GNOME's shell gives on the session bus.
#[cfg(target_os = "linux")]
pub(super) fn gnome_shell_version() -> Option<String> {
    property(&session_bus()?, "org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "ShellVersion").ok()
}

#[cfg(not(target_os = "linux"))]
pub(super) fn gnome_shell_version() -> Option<String> {
    None
}

/// The versions of the portals an app uses; `None` without a session bus.
#[cfg(target_os = "linux")]
pub(super) fn portal() -> Option<PortalVersions> {
    let bus = session_bus()?;
    portal_versions(|interface| {
        let interface = format!("org.freedesktop.portal.{interface}");
        match property(&bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", &interface, "version") {
            Ok(version) => Answer::Version(version),
            Err(zbus::Error::MethodError(name, _, _)) => portal_error(name.as_str()),
            Err(_) => Answer::Lost,
        }
    })
}

#[cfg(not(target_os = "linux"))]
pub(super) fn portal() -> Option<PortalVersions> {
    None
}

/// What the portal says about one interface.
#[cfg(any(target_os = "linux", test))]
pub(super) enum Answer {
    Version(u32),
    /// The portal, or this interface of it, is not there.
    Missing,
    /// The bus gave no usable answer.
    Lost,
}

/// Classifies a D-Bus error from reading a portal version.
#[cfg(any(target_os = "linux", test))]
pub(super) fn portal_error(name: &str) -> Answer {
    match name.strip_prefix("org.freedesktop.DBus.Error.") {
        Some("ServiceUnknown" | "NameHasNoOwner" | "UnknownObject" | "UnknownInterface" | "UnknownMethod" | "UnknownProperty" | "InvalidArgs") => {
            Answer::Missing
        }
        _ => Answer::Lost,
    }
}

/// Asks for each interface that the apps use. The first question without an answer ends the list as unknown.
#[cfg(any(target_os = "linux", test))]
pub(super) fn portal_versions(mut ask: impl FnMut(&str) -> Answer) -> Option<PortalVersions> {
    let mut versions = PortalVersions::new();
    for interface in ["FileChooser", "OpenURI", "Print", "Screenshot", "Settings"] {
        match ask(interface) {
            Answer::Version(version) => {
                versions.insert(interface, version);
            }
            Answer::Missing => {}
            Answer::Lost => return None,
        }
    }
    Some(versions)
}
