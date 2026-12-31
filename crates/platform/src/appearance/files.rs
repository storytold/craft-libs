//! Motion from the GNOME and KDE settings files, for a desktop whose portal does not answer, and the
//! caret blink from GTK's.
//!
//! A bare window manager, or a session with no bus, has no portal to ask; the toolkits still
//! follow the user's own settings files, so those answer instead.

use super::CaretBlink;
use std::io::{self, Read as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

/// The most of a settings file that is read; they are a few kilobytes, and a bigger one is not a
/// settings file the toolkits wrote.
const CAP: u64 = 256 * 1024;

/// GTK's settings files, the newest version's first.
const GTK_FILES: [&str; 2] = ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"];

/// Whether the desktop's settings files under `config_home` ask for reduced motion; `None` when
/// they say nothing.
///
/// KDE Plasma's `kdeglobals` `[KDE] AnimationDurationFactor` (0 makes every animation instant)
/// and GTK's `gtk-4.0/settings.ini` and `gtk-3.0/settings.ini` `[Settings] gtk-enable-animations`.
/// Within a file the last value wins, as the toolkits read it; across files any one asking for
/// reduced motion wins. A file that is absent, over 256 KiB or not UTF-8 says nothing.
pub(crate) fn reduced_motion_from_files(config_home: &Path) -> Option<bool> {
    let text = |file: &str| read_capped(&config_home.join(file));
    let kde = text("kdeglobals")
        .and_then(|t| ini_value(&t, "KDE", "AnimationDurationFactor").and_then(|v| v.parse::<f64>().ok()).and_then(kde_factor_reduces));
    let gtk = GTK_FILES.map(|file| {
        let on = text(file).and_then(|t| ini_value(&t, "Settings", "gtk-enable-animations").and_then(gtk_switch));
        on.map(|on| !on)
    });
    let mut answer = None;
    for reduced in std::iter::once(kde).chain(gtk).flatten() {
        if reduced {
            return Some(true);
        }
        answer = Some(false);
    }
    answer
}

/// The caret keys of each of [`GTK_FILES`] as last read: `[Settings] gtk-cursor-blink` and
/// `gtk-cursor-blink-time`.
#[derive(Default)]
pub(crate) struct GtkCaretFiles([(Option<bool>, Option<i32>); GTK_FILES.len()]);

impl GtkCaretFiles {
    /// Reads the files under `config_home` again. A file that can't be read keeps the values it last had;
    /// one that is absent, or is not a settings file ([`read_settings`]), has none.
    /// Gives the caret blink, each key from the newest version's file that has a usable value; `None` when
    /// the files say nothing.
    pub(crate) fn reread(&mut self, config_home: &Path) -> Option<CaretBlink> {
        for (file, values) in GTK_FILES.iter().zip(&mut self.0) {
            match read_settings(&config_home.join(file)) {
                Ok(text) => {
                    let value = |key| text.as_deref().and_then(|text| ini_value(text, "Settings", key));
                    *values = (value("gtk-cursor-blink").and_then(gtk_switch), value("gtk-cursor-blink-time").and_then(|millis| millis.parse().ok()));
                }
                Err(error) => log::debug!("caret blink settings {file}: {error}"),
            }
        }
        super::caret::from_gtk(self.0.iter().find_map(|(blink, _)| *blink), self.0.iter().find_map(|(_, cycle)| *cycle))
    }
}

/// KDE's `AnimationDurationFactor`, a factor on every animation's length, from the file or the
/// portal: reduced at 0 (or below); a non-finite factor is no answer.
pub(super) fn kde_factor_reduces(factor: f64) -> Option<bool> {
    factor.is_finite().then_some(factor <= 0.0)
}

/// Whether a GTK switch, written as a boolean or 0/1, is on.
fn gtk_switch(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// The value of `key` in `[section]` of a settings file in INI form, trimmed; the last one wins.
/// Comment lines (`#`, `;`) and keys outside any section don't count.
fn ini_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    let mut found = None;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.trim() == section;
        } else if inside
            && !line.starts_with(['#', ';'])
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            found = Some(v.trim());
        }
    }
    found
}

/// Reads UTF-8 text up to [`CAP`] bytes from a regular settings file; `None` when it can't be read or
/// [`read_settings`] finds none.
fn read_capped(path: &Path) -> Option<String> {
    read_settings(path).ok().flatten()
}

/// The text of the settings file at `path`. `Ok(None)` when there is none: nothing at the path, not a
/// regular file, over [`CAP`] bytes or not UTF-8. An error when the system couldn't open or read it.
fn read_settings(path: &Path) -> io::Result<Option<String>> {
    let file = match std::fs::OpenOptions::new().read(true).custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32).open(path) {
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(None),
        // A socket is not a settings file either, but it fails to open.
        Err(_) if path.metadata().is_ok_and(|found| !found.is_file()) => return Ok(None),
        file => file?,
    };
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(CAP + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= CAP).then_some(bytes).and_then(|bytes| String::from_utf8(bytes).ok()))
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod files_tests;
