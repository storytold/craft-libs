//! The window managers' configuration files and GTK's settings file. None of them announces a change, so each is
//! looked at (its size, times, inode and permissions) once a second while the app is active, every ten seconds
//! otherwise and at once when the app becomes active, and read again when that changed. An I/O failure keeps the last
//! reading and is retried with backoff even when the metadata stays the same. A file replaced by a
//! rename, removed, made again or made unreadable is seen as such; an unreadable one is no answer, and is read again at
//! each look, as its folder's permissions are not in its metadata. A file over 1 MiB, or not UTF-8, is no answer
//! rather than a cut-off one. A file is opened without waiting and read only when it is a regular file: a FIFO with no
//! writer, a device or a socket in its place is no answer, and holds up neither this worker's other sources nor the
//! watcher's end.
//!
//! | Window manager | Files, by its documented search | Value |
//! |---|---|---|
//! | KWin | `kwinrc` in the user's folder, then each `$XDG_CONFIG_DIRS` (KDE's cascade and locks) | `ButtonsOnLeft`, `ButtonsOnRight` |
//! | xfwm4 | `xfce4/xfconf/xfce-perchannel-xml/xfwm4.xml`, the user's then the system's | `general` `button_layout`, as Xfconf last saved it |
//! | Openbox | the first of `openbox/rc.xml` in the user's folder and `$XDG_CONFIG_DIRS` | `<theme><titleLayout>` |
//! | labwc | the first of `labwc/rc.xml` in the user's folder and `$XDG_CONFIG_DIRS` | `<theme><titlebar><layout>` |
//! | Budgie on labwc | `budgie-desktop/labwc/rc.xml`, which its labwc bridge writes | the same |
//! | any | `gtk-3.0/settings.ini`, the user's then the system's | `[Settings] gtk-decoration-layout` |
//!
//! Where no file of KWin's, Openbox's or labwc's exists, the window manager runs on its built-in defaults, which are
//! published as its layout; in a sandbox a missing file says nothing (it may only be out of the sandbox's reach), and
//! system folders are the runtime's, so only the user's files are read. A window manager started with another
//! configuration file (Openbox's `--config-file`, labwc's `-C`) is not followed, except Budgie's known folder.

use super::super::files::{ReadError, ini_value, read_text};
use super::super::{LayoutSource, RawLayout, Shared};
use super::{Env, RETRY, RETRY_MAX};
use craft_host::caption_layout::{LayoutDesktop, LayoutReading, MAX_LAYOUT_BYTES, kwin_layout};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The largest configuration file read.
const CAP: u64 = 1 << 20;
const ACTIVE: Duration = Duration::from_secs(1);
const INACTIVE: Duration = Duration::from_secs(10);

/// What a file source reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// KWin's `kwinrc`, every file of the cascade.
    Kwin,
    /// xfwm4's channel file, the first that has the property.
    Xfwm,
    /// Openbox's `rc.xml`, the first that exists.
    Openbox,
    /// labwc's `rc.xml`, the first that exists.
    Labwc,
    /// GTK's `settings.ini`, the first that has the key.
    Gtk,
}

/// One source and the files it reads, most important first.
#[derive(Debug)]
pub(super) struct Watched {
    kind: Kind,
    paths: Vec<PathBuf>,
    /// The layout when no file exists: the window manager's built-in default, outside a sandbox.
    default: Option<RawLayout>,
}

impl Watched {
    fn source(&self) -> LayoutSource {
        if self.kind == Kind::Gtk { LayoutSource::GtkConfig } else { LayoutSource::WmConfig }
    }
}

/// The files `desktop`'s window manager and GTK keep the layout in, for `env`: the user's, where there is a user
/// folder, then the system's.
pub(super) fn watched(env: &Env, desktop: LayoutDesktop) -> Vec<Watched> {
    let home = env.config_home.as_deref();
    let all = |relative: &str| home.into_iter().chain(env.config_dirs.iter().map(PathBuf::as_path)).map(|dir| dir.join(relative)).collect::<Vec<_>>();
    let built_in = |raw: RawLayout| (!env.sandboxed).then_some(raw);
    let mut sources = Vec::new();
    match desktop {
        LayoutDesktop::Plasma | LayoutDesktop::Kwin => {
            sources.push(Watched { kind: Kind::Kwin, paths: all("kwinrc"), default: built_in(RawLayout::Kwin { left: None, right: None }) })
        }
        LayoutDesktop::Xfce | LayoutDesktop::Xfwm => {
            sources.push(Watched { kind: Kind::Xfwm, paths: all("xfce4/xfconf/xfce-perchannel-xml/xfwm4.xml"), default: None })
        }
        LayoutDesktop::Openbox => {
            sources.push(Watched { kind: Kind::Openbox, paths: all("openbox/rc.xml"), default: built_in(RawLayout::Openbox("NLIMC".into())) });
        }
        LayoutDesktop::Labwc => {
            sources.push(Watched {
                kind: Kind::Labwc,
                paths: all("labwc/rc.xml"),
                default: built_in(RawLayout::Labwc("icon:iconify,max,close".into())),
            });
        }
        LayoutDesktop::BudgieLabwc => {
            if let Some(home) = home {
                sources.push(Watched { kind: Kind::Labwc, paths: vec![home.join("budgie-desktop/labwc/rc.xml")], default: None })
            }
        }
        _ => {}
    }
    sources.push(Watched { kind: Kind::Gtk, paths: all("gtk-3.0/settings.ini"), default: None });
    sources
}

/// Follows the files of `desktop` until the watcher is dropped.
pub(super) async fn watch(shared: &Shared, env: &Env, desktop: LayoutDesktop) {
    let sources = watched(env, desktop);
    let mut observations: Vec<_> = sources.iter().map(|_| Observation::new()).collect();
    loop {
        for (source, observation) in sources.iter().zip(&mut observations) {
            let stamp = source.paths.iter().map(|path| Stamp::of(path)).collect();
            observation.refresh(shared, source, Instant::now(), stamp, read_file);
        }
        let wait = if shared.active.load(Ordering::Acquire) { ACTIVE } else { INACTIVE };
        futures_lite::future::race(
            async {
                async_io::Timer::after(wait).await;
            },
            async {
                let _ = shared.nudge.1.recv().await;
            },
        )
        .await;
    }
}

/// A source's last metadata and its next retry, on the existing file-watcher cadence. Only an I/O failure retries:
/// absence and unusable contents are definitive until the metadata changes. After a denied read there is no last
/// metadata, so the next look reads again.
struct Observation {
    stamp: Option<Vec<Stamp>>,
    retry: Duration,
    retry_at: Option<Instant>,
}

impl Observation {
    fn new() -> Self {
        Self { stamp: None, retry: RETRY, retry_at: None }
    }

    fn refresh(
        &mut self,
        shared: &Shared,
        source: &Watched,
        now: Instant,
        stamp: Vec<Stamp>,
        mut read_file: impl FnMut(&Path) -> Result<Option<String>, ReadError>,
    ) {
        let changed = self.stamp.as_ref() != Some(&stamp);
        if !changed && self.retry_at.is_none_or(|at| now < at) {
            return;
        }
        if changed {
            self.retry = RETRY;
        }
        self.stamp = Some(stamp);
        let mut denied = false;
        let answer = read(source, |path| {
            let text = read_file(path);
            denied |= text == Err(ReadError::Denied);
            text
        });
        match answer {
            Err(ReadError::Retry) => {
                self.retry_at = Some(now + self.retry);
                self.retry = (self.retry * 2).min(RETRY_MAX);
            }
            answer => {
                shared.publish_caption(source.source(), answer.ok().flatten());
                self.retry_at = None;
                self.retry = RETRY;
                if denied {
                    // A folder's permissions can come back with this metadata the same: the next look reads again.
                    self.stamp = None;
                }
            }
        }
    }
}

/// What a file's metadata says, to tell that it changed: its size, change times (to the nanosecond), inode (a rename
/// over it is a new one) and permissions. `None` when metadata is unavailable; the read decides whether it is absent.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp(Option<Meta>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Meta {
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
    file: (u64, u64),
    mode: u32,
}

impl Stamp {
    fn of(path: &Path) -> Stamp {
        Stamp(std::fs::metadata(path).ok().map(|m| Meta {
            len: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
            file: (m.dev(), m.ino()),
            mode: m.mode(),
        }))
    }
}

/// A file's text, at most [`CAP`], read as every settings file on the worker is (`files::read_text`): `Ok(None)` when it
/// does not exist, `Err` when it exists but can't be read whole, a FIFO or another file that is not a regular one too,
/// whose open does not wait.
fn read_file(path: &Path) -> Result<Option<String>, ReadError> {
    read_text(path, CAP)
}

/// The source's layout now, `Ok(None)` when its files give none. An I/O failure in a file that could decide the
/// layout leaves the whole source unknown, including a cascade's otherwise readable lower-priority files.
fn read(source: &Watched, mut read_file: impl FnMut(&Path) -> Result<Option<String>, ReadError>) -> Result<Option<LayoutReading>, ReadError> {
    let reading = |raw: RawLayout, origin: String| Some(LayoutReading::new(source.source(), raw, origin));
    let defaulted = |what: &str| source.default.clone().and_then(|raw| reading(raw, format!("{what}'s built-in default: no configuration file")));
    match source.kind {
        Kind::Kwin => {
            // KDE reads the least important file first; one that exists but can't be read leaves the value unknown.
            let mut texts = Vec::new();
            for path in source.paths.iter().rev() {
                texts.extend(read_file(path)?);
            }
            if texts.is_empty() {
                return Ok(defaulted("KWin"));
            }
            let user = source.paths.first().map_or_else(String::new, |path| path.display().to_string());
            Ok(reading(kwin_layout(&texts.iter().map(String::as_str).collect::<Vec<_>>()), format!("{user} and the system's kwinrc")))
        }
        Kind::Xfwm | Kind::Gtk => {
            for path in &source.paths {
                let text = match read_file(path) {
                    Ok(Some(text)) => text,
                    Ok(None) | Err(ReadError::Denied | ReadError::Unusable) => continue,
                    Err(error) => return Err(error),
                };
                let raw = if source.kind == Kind::Xfwm {
                    xfwm_channel_layout(&text).map(RawLayout::Xfwm)
                } else {
                    ini_value(&text, "Settings", "gtk-decoration-layout")
                        .filter(|value| value.len() <= MAX_LAYOUT_BYTES)
                        .map(|value| RawLayout::Names(value.to_owned()))
                };
                if let Some(raw) = raw {
                    let origin =
                        if source.kind == Kind::Xfwm { format!("{} (as Xfconf last saved it)", path.display()) } else { path.display().to_string() };
                    return Ok(reading(raw, origin));
                }
            }
            Ok(None)
        }
        Kind::Openbox | Kind::Labwc => {
            let what = if source.kind == Kind::Openbox { "Openbox" } else { "labwc" };
            // The first file that exists is the one in force; one that can't be read leaves the value unknown.
            let Some((path, text)) = source.paths.iter().find_map(|path| read_file(path).transpose().map(|text| (path, text))) else {
                return Ok(defaulted(what));
            };
            let text = text?;
            let raw = if source.kind == Kind::Openbox {
                openbox_title_layout(&text).map(|layout| RawLayout::Openbox(layout.unwrap_or_else(|| "NLIMC".into())))
            } else {
                labwc_title_layout(&text).map(|layout| RawLayout::Labwc(layout.unwrap_or_else(|| "icon:iconify,max,close".into())))
            };
            Ok(raw.and_then(|raw| reading(raw, path.display().to_string())))
        }
    }
}

/// Parses `text` as XML with no DTD (so no entities) and at most 65 536 nodes; `None` for anything else.
fn xml(text: &str) -> Option<roxmltree::Document<'_>> {
    let options = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 65_536, ..roxmltree::ParsingOptions::default() };
    roxmltree::Document::parse_with_options(text, options).ok()
}

/// The element child of `node` named `name` (namespaces aside).
fn child<'a, 'input>(node: roxmltree::Node<'a, 'input>, name: &str) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|child| child.is_element() && child.tag_name().name() == name)
}

/// An element's text, trimmed, at most `MAX_LAYOUT_BYTES` long; empty for an empty element.
fn text_of(node: roxmltree::Node<'_, '_>) -> Option<String> {
    let text = node.text().unwrap_or_default().trim();
    (text.len() <= MAX_LAYOUT_BYTES).then(|| text.to_owned())
}

/// Openbox's `<theme><titleLayout>`: `None` for a file that is not XML or a value too long, `Some(None)` when it sets
/// none (Openbox's default applies).
pub(super) fn openbox_title_layout(text: &str) -> Option<Option<String>> {
    let document = xml(text)?;
    match child(document.root_element(), "theme").and_then(|theme| child(theme, "titleLayout")) {
        Some(layout) => text_of(layout).map(Some),
        None => Some(None),
    }
}

/// labwc's `<theme><titlebar><layout>`: as [`openbox_title_layout`]; a value without its one mandatory colon is
/// malformed.
pub(super) fn labwc_title_layout(text: &str) -> Option<Option<String>> {
    let document = xml(text)?;
    match child(document.root_element(), "theme").and_then(|theme| child(theme, "titlebar")).and_then(|bar| child(bar, "layout")) {
        Some(layout) => text_of(layout).filter(|layout| layout.matches(':').count() == 1).map(Some),
        None => Some(None),
    }
}

/// `button_layout` of the `general` property of an Xfconf channel file for `xfwm4`.
pub(super) fn xfwm_channel_layout(text: &str) -> Option<String> {
    let document = xml(text)?;
    let channel = document.root_element();
    if channel.tag_name().name() != "channel" || channel.attribute("name") != Some("xfwm4") {
        return None;
    }
    let value = xfconf_property(xfconf_property(channel, "general")?, "button_layout")?.attribute("value")?;
    (value.len() <= MAX_LAYOUT_BYTES).then(|| value.trim().to_owned())
}

/// The `<property name="name">` child of an Xfconf channel file's `node`.
fn xfconf_property<'a, 'input>(node: roxmltree::Node<'a, 'input>, name: &str) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|child| child.is_element() && child.tag_name().name() == "property" && child.attribute("name") == Some(name))
}

/// LXQt's chosen window manager, `[General] window_manager` of its `session.conf`, the user's then the system's; `None`
/// outside LXQt.
pub(super) fn lxqt_window_manager(env: &Env) -> Option<String> {
    let lxqt = ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .any(|names| names.split(':').any(|name| name.trim().eq_ignore_ascii_case("lxqt")));
    if !lxqt {
        return None;
    }
    let dirs = env.config_home.iter().chain(&env.config_dirs).cloned().chain((!env.sandboxed).then(|| PathBuf::from("/usr/share")));
    dirs.filter_map(|dir| read_file(&dir.join("lxqt/session.conf")).ok().flatten())
        .find_map(|text| ini_value(&text, "General", "window_manager").filter(|wm| !wm.is_empty()).map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::{
        Env, Kind, Observation, ReadError, Stamp, Watched, labwc_title_layout, openbox_title_layout, read_file, watch, watched, xfwm_channel_layout,
    };
    use crate::appearance::fake_bus::eventually;
    use crate::appearance::{LayoutSource, RawLayout, Shared, Watcher};
    use craft_host::caption_layout::LayoutDesktop;
    use std::path::Path;

    fn env(home: &Path, system: &Path, sandboxed: bool) -> Env {
        Env {
            sandboxed,
            config_home: Some(home.to_owned()),
            config_dirs: if sandboxed { Vec::new() } else { vec![system.to_owned()] },
            path: None,
            x11: false,
        }
    }

    fn watcher(env: Env, desktop: LayoutDesktop) -> Option<Watcher> {
        Watcher::spawn_shared(Shared::new(true, Box::new(|| {})), move |shared| async move {
            watch(&shared, &env, desktop).await;
        })
    }

    fn layout(watcher: &Watcher) -> Option<RawLayout> {
        watcher.caption_layout().map(|reading| reading.raw)
    }

    fn kwin(left: Option<&str>, right: Option<&str>) -> Option<RawLayout> {
        Some(RawLayout::Kwin { left: left.map(str::to_owned), right: right.map(str::to_owned) })
    }

    // Synthetic settings and injected I/O failures, with the existing watcher's single observation step and a manual
    // clock. An error must neither publish a fallback nor cache a successful read of unchanged metadata.
    #[test]
    fn a_transient_file_failure_keeps_the_layout_and_retries_unchanged_metadata() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::temp::TempDir::new("craft-caption-file-retry")?;
        let path = dir.path().join("settings.ini");
        let fallback = dir.path().join("system.ini");
        std::fs::write(&fallback, "[Settings]\ngtk-decoration-layout=minimize:\n")?;
        let source = Watched { kind: Kind::Gtk, paths: vec![path.clone(), fallback], default: None };
        let shared = Shared::new(false, Box::new(|| {}));
        let best = || shared.captions.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[LayoutSource::GtkConfig.rank()].clone();
        let mut observation = Observation::new();
        let now = std::time::Instant::now();
        let stamp = || source.paths.iter().map(|path| Stamp::of(path)).collect();
        std::fs::write(&path, "[Settings]\ngtk-decoration-layout=close:\n")?;
        observation.refresh(&shared, &source, now, stamp(), read_file);
        let before = best().ok_or("the first file was not read")?;

        std::fs::write(&path, "[Settings]\ngtk-decoration-layout=:minimize,close\n")?;
        let unavailable = |file: &Path| if file == path.as_path() { Err(ReadError::Retry) } else { read_file(file) };
        observation.refresh(&shared, &source, now, stamp(), unavailable);
        assert_eq!(best(), Some(before.clone()), "an I/O failure is not absence");
        let first_retry = observation.retry_at.ok_or("no retry after an I/O failure")?;
        observation.refresh(&shared, &source, now, stamp(), |_| panic!("read before its retry"));
        observation.refresh(&shared, &source, first_retry, stamp(), unavailable);
        let second_retry = observation.retry_at.ok_or("no retry after another I/O failure")?;
        assert!(second_retry.duration_since(first_retry) > first_retry.duration_since(now), "repeated failures back off");
        assert_eq!(best(), Some(before.clone()), "the readable system file must not replace the unread user file");
        observation.refresh(&shared, &source, second_retry, stamp(), read_file);
        assert_ne!(best(), Some(before), "the same metadata is reread after recovery");
        assert_eq!(best().map(|reading| reading.raw), Some(RawLayout::Names(":minimize,close".into())));
        observation.refresh(&shared, &source, second_retry + super::RETRY_MAX, stamp(), |_| panic!("reread after success"));
        Ok(())
    }

    // A rejected file must still give way and must not be reread on every retry tick; a file change takes effect even
    // if the previous I/O failure's backoff has not elapsed.
    #[test]
    fn a_changed_file_ends_backoff_and_unusable_contents_are_not_retried() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::temp::TempDir::new("craft-caption-file-unusable")?;
        let path = dir.path().join("rc.xml");
        let source = Watched { kind: Kind::Openbox, paths: vec![path.clone()], default: Some(RawLayout::Openbox("NLIMC".into())) };
        let shared = Shared::new(false, Box::new(|| {}));
        let mut observation = Observation::new();
        let now = std::time::Instant::now();
        let stamp = || source.paths.iter().map(|path| Stamp::of(path)).collect();
        std::fs::write(&path, "<openbox_config><theme><titleLayout>C</titleLayout></theme></openbox_config>")?;
        observation.refresh(&shared, &source, now, stamp(), read_file);
        assert!(shared.has_caption(LayoutSource::WmConfig));
        // A new stamp starts a read that fails before the next replacement arrives.
        std::fs::write(&path, "<openbox_config/>")?;
        observation.refresh(&shared, &source, now, stamp(), |_| Err(ReadError::Retry));
        assert!(observation.retry_at.is_some());
        // Original synthetic invalid UTF-8, rejected by the real capped reader.
        std::fs::write(&path, [0xff])?;
        observation.refresh(&shared, &source, now, stamp(), read_file);
        assert!(!shared.has_caption(LayoutSource::WmConfig), "unusable contents give way without waiting for backoff");
        observation.refresh(&shared, &source, now + super::RETRY_MAX, stamp(), |_| panic!("reread unchanged rejected contents"));
        // A path that has never existed is a definitive absence; Openbox's default is then applicable.
        let absent = Watched { paths: vec![dir.path().join("absent.xml")], ..source };
        let stamp = absent.paths.iter().map(|path| Stamp::of(path)).collect();
        observation.refresh(&shared, &absent, now + super::RETRY_MAX, stamp, read_file);
        assert!(shared.has_caption(LayoutSource::WmConfig), "confirmed absence permits the built-in default");
        Ok(())
    }

    // A settings file made unreadable gives way to the next file, as a removed one does, and is no I/O failure to retry:
    // each look reads it again, and it is back once readable. Its folder can deny the read too, which the file's own
    // metadata does not show.
    #[test]
    fn a_settings_file_made_unreadable_gives_way_until_it_is_readable() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::temp::TempDir::new("craft-caption-file-unreadable")?;
        let folder = dir.path().join("gtk-3.0");
        std::fs::create_dir(&folder)?;
        let path = folder.join("settings.ini");
        let fallback = dir.path().join("system.ini");
        std::fs::write(&path, "[Settings]\ngtk-decoration-layout=close:\n")?;
        std::fs::write(&fallback, "[Settings]\ngtk-decoration-layout=:minimize,close\n")?;
        let source = Watched { kind: Kind::Gtk, paths: vec![path.clone(), fallback], default: None };
        let shared = Shared::new(false, Box::new(|| {}));
        let best = || {
            shared.captions.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[LayoutSource::GtkConfig.rank()]
                .clone()
                .map(|reading| reading.raw)
        };
        let stamp = || source.paths.iter().map(|path| Stamp::of(path)).collect();
        let mut observation = Observation::new();
        let now = std::time::Instant::now();
        observation.refresh(&shared, &source, now, stamp(), read_file);
        assert_eq!(best(), Some(RawLayout::Names("close:".into())));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000))?;
        if std::fs::read(&path).is_ok() {
            // Root reads it anyway: the file can't be made unreadable for this user.
            return Ok(());
        }
        observation.refresh(&shared, &source, now, stamp(), read_file);
        assert_eq!(best(), Some(RawLayout::Names(":minimize,close".into())), "an unreadable file gives way to the next");
        assert!(observation.retry_at.is_none(), "and is not an I/O failure to retry");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
        observation.refresh(&shared, &source, now, stamp(), read_file);
        assert_eq!(best(), Some(RawLayout::Names("close:".into())), "readable again, it is back");

        // The folder is closed after a look at the changed file's metadata, and open again before the next look.
        std::fs::write(&path, "[Settings]\ngtk-decoration-layout=menu:close\n")?;
        let seen = stamp();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o000))?;
        observation.refresh(&shared, &source, now, seen, read_file);
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
        assert_eq!(best(), Some(RawLayout::Names(":minimize,close".into())), "a file in a closed folder gives way too");
        observation.refresh(&shared, &source, now, stamp(), read_file);
        assert_eq!(best(), Some(RawLayout::Names("menu:close".into())), "the next look reads it, its metadata unchanged");
        Ok(())
    }

    // Original synthetic settings: a regular file replacing the user's settings directory makes the requested
    // settings file absent, not temporarily unreadable. The system layout takes over until the directory returns.
    #[test]
    fn a_non_directory_parent_withdraws_the_old_file_reading() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::temp::TempDir::new("craft-caption-file-parent")?;
        let user = dir.path().join("gtk-3.0");
        std::fs::create_dir(&user)?;
        let path = user.join("settings.ini");
        let fallback = dir.path().join("system.ini");
        std::fs::write(&path, "[Settings]\ngtk-decoration-layout=close:\n")?;
        std::fs::write(&fallback, "[Settings]\ngtk-decoration-layout=:minimize,close\n")?;
        let source = Watched { kind: Kind::Gtk, paths: vec![path, fallback], default: None };
        let shared = Shared::new(false, Box::new(|| {}));
        let best = || {
            shared.captions.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[LayoutSource::GtkConfig.rank()]
                .clone()
                .map(|reading| reading.raw)
        };
        let stamp = || source.paths.iter().map(|path| Stamp::of(path)).collect();
        let mut observation = Observation::new();
        let now = std::time::Instant::now();
        observation.refresh(&shared, &source, now, stamp(), read_file);
        let before = best();
        assert_eq!(before, Some(RawLayout::Names("close:".into())));

        let saved = dir.path().join("gtk-3.0.saved");
        std::fs::rename(&user, &saved)?;
        std::fs::write(&user, "not a directory")?;
        observation.refresh(&shared, &source, now, stamp(), read_file);
        assert_eq!(best(), Some(RawLayout::Names(":minimize,close".into())), "a non-directory parent cannot contain the user's settings");
        assert!(observation.retry_at.is_none(), "confirmed absence needs no I/O retry");
        observation.refresh(&shared, &source, now + super::RETRY_MAX, stamp(), |_| panic!("reread unchanged absent settings"));

        std::fs::rename(&user, dir.path().join("obstruction.saved"))?;
        std::fs::rename(&saved, &user)?;
        observation.refresh(&shared, &source, now + super::RETRY_MAX, stamp(), read_file);
        assert_eq!(best(), before, "restoring the directory restores the higher-priority layout");
        Ok(())
    }

    /// Writes `text` to `path` the way settings tools do: to a new file, then renamed over the old one.
    fn replace(path: &Path, text: &str) -> std::io::Result<()> {
        let fresh = path.with_extension("new");
        std::fs::write(&fresh, text)?;
        std::fs::rename(fresh, path)
    }

    // With no user folder (no `XDG_CONFIG_HOME`, no `HOME`), the system's files are still read.
    #[test]
    fn without_a_user_folder_the_systems_files_are_read() {
        let system = Path::new("/craft-caption-system");
        let env = Env { sandboxed: false, config_home: None, config_dirs: vec![system.to_owned()], path: None, x11: false };
        let paths: Vec<_> = watched(&env, LayoutDesktop::Openbox).into_iter().flat_map(|source| source.paths).collect();
        assert!(paths.contains(&system.join("openbox/rc.xml")) && paths.contains(&system.join("gtk-3.0/settings.ini")), "{paths:?}");
    }

    // KWin's file is followed while the app runs, with no focus change: a change replaced by a rename, the user's file
    // removed (the system's then answers), every file gone (KWin's own defaults). The user's file wins over the
    // system's. A few seconds: each step waits for the once-a-second look at the files.
    #[test]
    fn kwinrc_is_followed_while_the_app_runs() -> Result<(), Box<dyn std::error::Error>> {
        let home = crate::temp::TempDir::new("craft-caption-home")?;
        let system = crate::temp::TempDir::new("craft-caption-system")?;
        let group = "[org.kde.kdecoration2]\n";
        std::fs::write(system.path().join("kwinrc"), format!("{group}ButtonsOnLeft=X\nButtonsOnRight=IA\n"))?;
        std::fs::write(home.path().join("kwinrc"), format!("{group}ButtonsOnRight=IAX\n"))?;
        let watcher = watcher(env(home.path(), system.path(), false), LayoutDesktop::Plasma).ok_or("worker creation failed")?;
        assert!(eventually(|| layout(&watcher) == kwin(Some("X"), Some("IAX"))), "the user's key wins, the system's fills in");
        replace(&home.path().join("kwinrc"), &format!("{group}ButtonsOnLeft=\nButtonsOnRight=X\n"))?;
        assert!(eventually(|| layout(&watcher) == kwin(Some(""), Some("X"))), "a renamed-over file is read again");
        std::fs::remove_file(home.path().join("kwinrc"))?;
        assert!(eventually(|| layout(&watcher) == kwin(Some("X"), Some("IA"))), "without the user's file the system's answers");
        std::fs::remove_file(system.path().join("kwinrc"))?;
        assert!(eventually(|| layout(&watcher) == kwin(None, None)), "with no file KWin's defaults stand");
        Ok(())
    }

    // A sandbox reads only the user's files, and a file it can't see says nothing: no system default, no built-in
    // default taken for the host's setting. About a second: the file's arrival waits for the next look.
    #[test]
    fn a_sandbox_reads_only_the_users_files_and_takes_no_default_for_the_hosts_setting() -> Result<(), Box<dyn std::error::Error>> {
        let home = crate::temp::TempDir::new("craft-caption-home")?;
        let system = crate::temp::TempDir::new("craft-caption-system")?;
        std::fs::write(system.path().join("kwinrc"), "[org.kde.kdecoration2]\nButtonsOnLeft=X\n")?;
        std::fs::create_dir_all(home.path().join("gtk-3.0"))?;
        std::fs::write(home.path().join("gtk-3.0/settings.ini"), "[Settings]\ngtk-decoration-layout=menu:close\n")?;
        let sandboxed = env(home.path(), system.path(), true);
        assert!(watched(&sandboxed, LayoutDesktop::Plasma).iter().all(|source| source.paths.iter().all(|path| path.starts_with(home.path()))));
        let watcher = watcher(sandboxed, LayoutDesktop::Openbox).ok_or("worker creation failed")?;
        // GTK's file is read in the same look as Openbox's would be, and ranks after it.
        assert!(eventually(|| watcher.caption_layout().is_some()), "the files were looked at");
        assert_eq!(
            watcher.caption_layout().map(|reading| reading.source),
            Some(LayoutSource::GtkConfig),
            "Openbox's built-in default is not taken for the host's"
        );
        std::fs::create_dir_all(home.path().join("openbox"))?;
        std::fs::write(home.path().join("openbox/rc.xml"), "<openbox_config><theme><titleLayout>CLIM</titleLayout></theme></openbox_config>")?;
        assert!(eventually(|| layout(&watcher) == Some(RawLayout::Openbox("CLIM".into()))), "a file given to the sandbox is read");
        Ok(())
    }

    // Openbox's and labwc's first file is the one in force; GTK's file stands in after the window manager's, and a
    // file that is too big, not a file or not XML is no answer. A few seconds: each step waits for the next look.
    #[test]
    fn the_window_managers_files_rank_before_gtks_and_bad_files_are_no_answer() -> Result<(), Box<dyn std::error::Error>> {
        let home = crate::temp::TempDir::new("craft-caption-home")?;
        let system = crate::temp::TempDir::new("craft-caption-system")?;
        for dir in [home.path(), system.path()] {
            std::fs::create_dir_all(dir.join("labwc"))?;
            std::fs::create_dir_all(dir.join("gtk-3.0"))?;
        }
        std::fs::write(
            system.path().join("labwc/rc.xml"),
            "<labwc_config><theme><titlebar><layout>close:</layout></titlebar></theme></labwc_config>",
        )?;
        std::fs::write(home.path().join("gtk-3.0/settings.ini"), "[Settings]\ngtk-decoration-layout=close,minimize:maximize\n")?;
        let watcher = watcher(env(home.path(), system.path(), false), LayoutDesktop::Labwc).ok_or("worker creation failed")?;
        assert!(eventually(|| layout(&watcher) == Some(RawLayout::Labwc("close:".into()))), "the system's file, the first that exists");
        std::fs::write(
            home.path().join("labwc/rc.xml"),
            "<labwc_config><theme><titlebar><layout>:iconify,close</layout></titlebar></theme></labwc_config>",
        )?;
        assert!(eventually(|| layout(&watcher) == Some(RawLayout::Labwc(":iconify,close".into()))), "the user's file is the first");
        std::fs::write(home.path().join("labwc/rc.xml"), format!("<labwc_config>{}</labwc_config>", " ".repeat(1 << 20)))?;
        assert!(
            eventually(|| watcher.caption_layout().map(|reading| reading.source) == Some(LayoutSource::GtkConfig)),
            "a file over 1 MiB is no answer"
        );
        assert_eq!(layout(&watcher), Some(RawLayout::Names("close,minimize:maximize".into())));
        std::fs::remove_file(home.path().join("labwc/rc.xml"))?;
        std::fs::create_dir(home.path().join("labwc/rc.xml"))?;
        // GTK's file changes too, so its new value shows that the files were looked at again.
        std::fs::write(home.path().join("gtk-3.0/settings.ini"), "[Settings]\ngtk-decoration-layout=close:\n")?;
        let gtk = || watcher.caption_layout().filter(|reading| reading.source == LayoutSource::GtkConfig).map(|reading| reading.raw);
        assert!(
            eventually(|| gtk() == Some(RawLayout::Names("close:".into()))),
            "a folder in its place is no answer: {:?}",
            watcher.caption_layout()
        );
        Ok(())
    }

    /// Ends a FIFO's open, which a reader blocked in waits on, when the sources were not dropped; see the trial below.
    struct Unblock {
        fifo: std::path::PathBuf,
        dropped: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Drop for Unblock {
        fn drop(&mut self) {
            if !self.dropped.load(std::sync::atomic::Ordering::Acquire) {
                // A reader waits in its open: this one completes it, and the reader sees the end of the file. It does
                // not wait itself, for a reader gone by then.
                use std::os::unix::fs::OpenOptionsExt as _;
                let _ = std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&self.fifo);
            }
        }
    }

    /// Sets its flag when dropped, as the worker drops the sources it runs.
    struct Dropped(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    // A FIFO with no writer in a configuration file's place is no answer and holds nothing up: its open does not wait,
    // the next file is read, another source on the same worker goes on, and dropping the watcher ends the sources.
    #[test]
    fn a_fifo_in_a_configuration_files_place_holds_up_no_source() -> Result<(), Box<dyn std::error::Error>> {
        use crate::appearance::Theme;
        let home = crate::temp::TempDir::new("craft-caption-home")?;
        let system = crate::temp::TempDir::new("craft-caption-system")?;
        let fifo = home.path().join("kwinrc");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status()?.success(), "a FIFO made");
        std::fs::create_dir_all(home.path().join("gtk-3.0"))?;
        std::fs::write(home.path().join("gtk-3.0/settings.ini"), "[Settings]\ngtk-decoration-layout=close:minimize\n")?;
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let _unblock = Unblock { fifo, dropped: std::sync::Arc::clone(&dropped) };
        let (flag, env) = (Dropped(std::sync::Arc::clone(&dropped)), env(home.path(), system.path(), false));
        let watcher = Watcher::spawn_shared(Shared::new(true, Box::new(|| {})), move |shared| async move {
            let _flag = flag;
            let other = async {
                async_io::Timer::after(std::time::Duration::from_millis(20)).await;
                shared.publish(Some(Theme::Dark));
                std::future::pending::<()>().await;
            };
            futures_lite::future::zip(watch(&shared, &env, LayoutDesktop::Kwin), other).await;
        })
        .ok_or("worker creation failed")?;
        assert!(eventually(|| watcher.current() == Some(Theme::Dark)), "another source on the worker goes on");
        assert!(eventually(|| layout(&watcher) == Some(RawLayout::Names("close:minimize".into()))), "the next file: {:?}", watcher.caption_layout());
        drop(watcher);
        assert!(eventually(|| dropped.load(std::sync::atomic::Ordering::Acquire)), "dropping the watcher ended the sources");
        Ok(())
    }

    #[test]
    fn the_xml_values_are_read_by_element_and_hostile_files_are_refused() {
        assert_eq!(
            openbox_title_layout(
                "<openbox_config xmlns=\"http://openbox.org/3.4/rc\"><theme><titleLayout> NLIMC </titleLayout></theme></openbox_config>"
            ),
            Some(Some("NLIMC".into()))
        );
        assert_eq!(openbox_title_layout("<openbox_config><theme><titleLayout/></theme></openbox_config>"), Some(Some(String::new())), "no button");
        assert_eq!(openbox_title_layout("<openbox_config><theme/></openbox_config>"), Some(None), "unset: Openbox's default");
        assert_eq!(
            labwc_title_layout("<labwc_config><theme><titlebar><layout>icon:iconify,max,close</layout></titlebar></theme></labwc_config>"),
            Some(Some("icon:iconify,max,close".into()))
        );
        assert_eq!(
            labwc_title_layout("<labwc_config><theme><titlebar><layout>close,max</layout></titlebar></theme></labwc_config>"),
            None,
            "labwc's colon is mandatory"
        );
        assert_eq!(labwc_title_layout("<labwc_config/>"), Some(None));
        let channel = "<channel name=\"xfwm4\" version=\"1.0\"><property name=\"general\" type=\"empty\"><property name=\"theme\" type=\"string\" value=\"Default\"/><property name=\"button_layout\" type=\"string\" value=\"O|HMC\"/></property></channel>";
        assert_eq!(xfwm_channel_layout(channel).as_deref(), Some("O|HMC"));
        assert_eq!(xfwm_channel_layout(&channel.replace("xfwm4", "xsettings")), None, "another channel's file");
        let entity = "<!DOCTYPE x [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;&a;&a;\">]><openbox_config><theme><titleLayout>&b;</titleLayout></theme></openbox_config>";
        for hostile in [entity, "<openbox_config><theme><titleLayout>NLIMC</titleLayout>", "not xml", ""] {
            assert_eq!(openbox_title_layout(hostile), None, "{hostile}");
        }
        let long = format!("<openbox_config><theme><titleLayout>{}</titleLayout></theme></openbox_config>", "C".repeat(5000));
        assert_eq!(openbox_title_layout(&long), None, "longer than a layout");
    }
}
