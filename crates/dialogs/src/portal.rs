//! Save through the XDG desktop portal on Linux and the BSDs.
//!
//! The GTK file chooser behind the portal keeps the typed name when the user picks another file
//! type, and rfd 0.17 reads only the file name from the portal's answer, so `image.psd` with PNG
//! picked came back as `image.psd`. The answer does say which type was picked (`current_filter`),
//! so Save asks the portal itself and reports that type with the typed path; the service gives a
//! name the dialog left alone the type's extension ([`crate::service::with_chosen_type`]). rfd stays
//! the fallback (zenity, or no portal), and this can go once an rfd release reads the picked type
//! (PolyMeilex/rfd#341).
//!
//! A Save in flight can be stopped through its [`Cancel`] (its pick was forgotten): the wait for
//! the portal's answer races the cancel and the portal leaving the bus, and a cancel closes the
//! portal's request. How each answer reads is [`classify`]'s one rule.
//!
//! The dialog is attached to an X11 window in an X11 session, and in a Wayland session (the window
//! runs through XWayland) only on GNOME: see [`attachable`]. A Wayland window is no parent: naming it
//! to the portal needs an xdg-foreign handle, which takes `unsafe` code the workspace forbids.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use craft_host::target::DesktopKind;
use raw_window_handle::RawWindowHandle;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::service::{ends_with_extension, matches_suffix_pattern, normal, suggested_type, supported_suffix};
use crate::{Answer, DialogAnswer, FileDialog, Filter, SaveHint};

/// How soon an empty answer means the dialog never showed: a portal that fails answers at once
/// (#2999), and no user closes a file dialog this quickly.
pub(crate) const TOO_QUICK: Duration = Duration::from_millis(300);

/// The cause a pick answers when the system dialog closed at once, twice.
pub(crate) const CLOSED_AT_ONCE: &str = "the system file dialog closed at once";

/// The cause of a Save whose file type the portal did not report and the typed name does not
/// tell: no dialog can answer it, and a guessed type would write the wrong format.
pub(crate) const AMBIGUOUS: &str = "ambiguous file type";

/// The portal's bus name.
const PORTAL: &str = "org.freedesktop.portal.Desktop";

/// A Save dialog to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SaveRequest {
    /// The portal's parent window identifier (`x11:<xid>`), or empty.
    pub parent: String,
    /// The name the dialog shows. A dialog that explicitly keeps its extension shows the whole name.
    /// When the recipient settles the picked type, an offered glob other than `*` that matches
    /// the suggested basename as `*.{pattern}`, ignoring ASCII case, also keeps the whole name.
    /// When neither rule keeps the whole name, the picked-type hint allows the longest offered
    /// literal suffix to be hidden if it has no ASCII uppercase letters. A nonempty suffix with
    /// no ASCII uppercase letters can also be hidden if the stem has no extension of its own.
    pub name: Option<String>,
    /// The folder the dialog opens in.
    pub folder: Option<PathBuf>,
    /// The file types offered.
    pub filters: Vec<Filter>,
    /// The filter the dialog starts on.
    pub current: Option<usize>,
    /// The suffix removed from the shown name, when the recipient settles the picked type.
    omitted_suffix: Option<String>,
    /// The whole suggested name, which the dialog may show without its suffix.
    suggested: Option<String>,
}

impl SaveRequest {
    /// The portal request for a Save `dialog` attached to the window `parent` names. When the
    /// recipient settles the picked type, the longest matching literal suffix identifies the initial
    /// type, and any offered glob other than `*` that matches the suggested basename as
    /// `*.{pattern}`, ignoring ASCII case, keeps the suggestion whole. A valid filter in `hint`
    /// takes precedence when choosing the initial type.
    // pc: apps/photocraft/src/services.rs:244-280 show_file_dialog (the Linux Save request)
    pub(crate) fn new(dialog: &FileDialog, hint: SaveHint, parent: String) -> Self {
        let suggested = dialog.file_name.as_deref().and_then(|n| Path::new(n).file_name()).map(|n| n.to_string_lossy().into_owned());
        let current = hint
            .filter
            .filter(|&at| at < dialog.filters.len())
            .or_else(|| {
                let name = suggested.as_deref()?;
                if hint.picked_type {
                    suggested_type(dialog.filters.iter().map(|filter| filter.extensions.as_slice()), name)
                } else {
                    dialog.filters.iter().position(|filter| filter.extensions.iter().any(|ext| ends_with_extension(name, ext)))
                }
            })
            .or(Some(0));
        // Keep the suggestion whole under the picked-type hint if an offered glob other than `*` matches it.
        let matches_glob = hint.picked_type
            && suggested.as_deref().is_some_and(|name| {
                dialog.filters.iter().flat_map(|filter| &filter.extensions).any(|extension| matches_suffix_pattern(name, extension))
            });
        let cut = !hint.keeps_extension && !matches_glob;
        let stripped = suggested.as_deref().filter(|_| hint.picked_type && cut).and_then(|name| {
            offered_suffix(name, dialog.filters.iter().flat_map(|filter| &filter.extensions)).or_else(|| {
                // A suffix no type lists is left off as for a raw caller, and recorded.
                let (stem, suffix) = name.rsplit_once('.')?;
                (crate::service::dialog_file_name(name, true).as_deref() == Some(stem)).then(|| (stem, suffix.to_owned()))
            })
        });
        Self {
            parent,
            name: stripped
                .as_ref()
                .map(|(stem, _)| (*stem).to_owned())
                .or_else(|| suggested.as_deref().and_then(|name| crate::service::dialog_file_name(name, cut))),
            folder: dialog.directory.clone(),
            filters: dialog.filters.clone(),
            current: current.filter(|_| !dialog.filters.is_empty()),
            omitted_suffix: stripped.map(|(_, suffix)| suffix),
            suggested,
        }
    }

    /// Records the portal's raw answer and the chosen name when a suffix was hidden and
    /// the submitted basename still matches the name shown.
    fn answer(&self, saved: Saved) -> SaveOutcome {
        let filter = saved.filter.as_deref().and_then(|label| {
            let mut matches = self.filters.iter().enumerate().filter(|(_, filter)| filter.name == label);
            let (index, _) = matches.next()?;
            matches.next().is_none().then_some(index)
        });
        let untouched = saved.path.file_name().and_then(|name| name.to_str()) == self.name.as_deref();
        // A name left as the dialog showed it stands for the whole suggested one.
        let ambiguous = |path: &Path| SaveOutcome::Ambiguous {
            path: self.suggested.as_deref().filter(|_| untouched).map_or_else(|| path.to_path_buf(), |name| path.with_file_name(name)),
            started_on: self.current,
        };
        let omitted = self.omitted_suffix.as_deref().filter(|_| untouched);
        let settled_portal_path = if let Some(suffix) = omitted {
            let chosen = filter.and_then(|index| self.filters.get(index)).or_else(|| self.filters.first());
            let offered = chosen.map_or(&[][..], |filter| filter.extensions.as_slice());
            let settled = with_untouched_suffix(&saved.path, suffix, offered);
            if filter.is_none() && self.filters.iter().skip(1).any(|f| with_untouched_suffix(&saved.path, suffix, &f.extensions) != settled) {
                return ambiguous(&saved.path);
            }
            Some(settled)
        } else {
            if filter.is_none() && is_ambiguous(&self.filters, &saved.path) {
                return ambiguous(&saved.path);
            }
            None
        };
        SaveOutcome::Saved(DialogAnswer { answer: Answer::Saved { path: saved.path, filter }, settled_portal_path, given: None })
    }
}

/// The portal leaves the entered name alone when the filter changes. Remove an offered lowercase
/// suffix from the initial name so the selected type can supply its own. The longest offered suffix
/// in any letter case is the one considered: `backup.TAR.gz` stays whole where `tar.gz` is offered,
/// even if another type offers `gz`.
fn offered_suffix<'a, 'ext>(name: &'a str, extensions: impl Iterator<Item = &'ext String>) -> Option<(&'a str, String)> {
    let suffix =
        extensions.filter(|extension| ends_with_extension(name, extension)).filter_map(|ext| supported_suffix(ext)).max_by_key(String::len)?;
    let stem = name.strip_suffix(suffix.as_str())?.strip_suffix('.')?;
    Some((stem, suffix))
}

/// Settle a name the person accepted exactly as shown. A dot at the end of that stem belongs
/// to the name. The original suffix returns when the chosen type lists it (a compound or alternate
/// suffix) or names no suffix of its own (`*`, or no type offered).
fn with_untouched_suffix(answered: &Path, original: &str, chosen: &[String]) -> PathBuf {
    let listed = chosen.iter().any(|ext| normal(ext) == original);
    let own = chosen.iter().find_map(|ext| supported_suffix(ext)).filter(|_| !listed);
    let mut path = answered.as_os_str().to_owned();
    path.push(".");
    path.push(own.as_deref().unwrap_or(original));
    PathBuf::from(path)
}

/// What the user chose: the path, as typed, and the label of the file type picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Saved {
    path: PathBuf,
    filter: Option<String>,
}

/// A flag that cancels a portal Save in flight. Clones share the flag: the dialog's owner keeps
/// one, the worker waiting for the portal another.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cancel(Arc<CancelState>);

#[derive(Debug, Default)]
struct CancelState {
    cancelled: AtomicBool,
    /// The task waiting in [`Cancel::cancelled`], woken by [`Cancel::cancel`].
    waiter: Mutex<Option<Waker>>,
}

impl Cancel {
    /// Asks the Save to stop.
    pub(crate) fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        if let Some(waker) = self.0.waiter.lock().unwrap_or_else(|e| e.into_inner()).take() {
            waker.wake();
        }
    }

    /// Whether [`cancel`](Self::cancel) was called.
    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    /// Resolves once [`cancel`](Self::cancel) is called.
    fn cancelled(&self) -> impl Future<Output = ()> + '_ {
        std::future::poll_fn(move |cx| {
            if self.is_cancelled() {
                return Poll::Ready(());
            }
            *self.0.waiter.lock().unwrap_or_else(|e| e.into_inner()) = Some(cx.waker().clone());
            // A cancel between the check and the store found no waker to wake: look again.
            if self.is_cancelled() { Poll::Ready(()) } else { Poll::Pending }
        })
    }
}

/// How a portal Save ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SaveOutcome {
    /// The saved path, picked type and any name that follows from an unchanged portal stem.
    Saved(DialogAnswer),
    /// The user cancelled, or the Save was cancelled.
    Cancelled,
    /// The portal could not show the dialog: the caller shows rfd's. The reason is for the log and names no file.
    UseRfd(String),
    /// The file type picked is ambiguous: no dialog can answer.
    Ambiguous {
        /// The path the user gave, for the in-app chooser to start from.
        path: PathBuf,
        /// The type the dialog started on, which the user may have changed.
        started_on: Option<usize>,
    },
}

/// What a portal response means for a Save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// The user saved: the path and the file type picked.
    Saved(Saved),
    /// The user cancelled, or the Save was cancelled.
    Cancelled,
    /// The answer came too quickly to be the user's: the dialog never showed, ask another way.
    Retry,
    /// No portal answered usefully; the text says why.
    Unavailable(String),
}

/// Reads one portal response into a [`Decision`]: the response `code`, how long the dialog was
/// open, whether a cancel was queued, whether the portal left the bus, and the `results`.
///
/// A queued cancel wins over any answer that arrived after it. Code 0 is a save with the first
/// `uris` entry; 1 is Cancel (KDE's Esc too). 2 is a dialog closed some other way: Esc in GNOME's
/// after a while, which is a cancel and no reason to show another dialog, or, within
/// [`TOO_QUICK`], a portal that failed to show it (#2999), which is a [`Decision::Retry`].
// pc: apps/photocraft/src/portal_save.rs:111 answer
pub(crate) fn classify(code: u32, elapsed: Duration, cancel_queued: bool, backend_gone: bool, results: &HashMap<String, OwnedValue>) -> Decision {
    if cancel_queued {
        return Decision::Cancelled;
    }
    if backend_gone {
        return Decision::Unavailable("the desktop portal left the session bus".into());
    }
    match code {
        0 => {}
        1 => return Decision::Cancelled,
        2 if elapsed < TOO_QUICK => return Decision::Retry,
        2 => {
            log::info!("the portal's Save dialog ended without an answer (response 2) after {} ms", elapsed.as_millis());
            return Decision::Cancelled;
        }
        _ => return Decision::Unavailable(format!("the save dialog failed (portal response {code})")),
    }
    match saved(results) {
        Ok(saved) => Decision::Saved(saved),
        Err(why) => Decision::Unavailable(why),
    }
}

/// The file and type a code-0 response names. The error goes to the log and names no file.
fn saved(results: &HashMap<String, OwnedValue>) -> Result<Saved, String> {
    let uris = results.get("uris").ok_or("no file in the portal's answer")?;
    let uris: Vec<String> = uris.try_clone().and_then(Vec::try_from).map_err(|_| "invalid file list in the portal's answer")?;
    let uri = uris.first().ok_or("no file in the portal's answer")?;
    let path = file_uri_path(uri).ok_or("the portal's answer is not a local file")?;
    let filter = results.get("current_filter").and_then(|v| filter_label(v));
    Ok(Saved { path, filter })
}

/// `window` when a file dialog of the portal can be attached to it, in the session the environment
/// variables `var` reads describe. An X11 window in a Wayland session runs through XWayland: it is
/// returned only where the compositor is GNOME's.
pub(crate) fn attachable(window: Option<RawWindowHandle>, var: &dyn Fn(&str) -> Option<String>) -> Option<RawWindowHandle> {
    // Under another compositor GNOME's file chooser can crash on such a parent (niri issue 4691),
    // and KDE's portal ignores it.
    window.filter(|window| {
        let x11 = matches!(window, RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_));
        !x11 || !is_wayland_session(var) || is_mutter_session(var)
    })
}

/// Whether the session is Wayland: `WAYLAND_DISPLAY`, `WAYLAND_SOCKET` or the own variable of a
/// Wayland compositor is set and not empty, or `XDG_SESSION_TYPE` says so. The compositor's variable
/// still tells it for an app that was started without the Wayland ones to make it use X11.
fn is_wayland_session(var: &dyn Fn(&str) -> Option<String>) -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "NIRI_SOCKET", "SWAYSOCK", "HYPRLAND_INSTANCE_SIGNATURE"]
        .iter()
        .any(|name| var(name).is_some_and(|value| !value.is_empty()))
        || var("XDG_SESSION_TYPE").is_some_and(|kind| kind.eq_ignore_ascii_case("wayland"))
}

/// Whether the desktop runs on GNOME's compositor. Budgie counts as GNOME by its names and has
/// another compositor on Wayland.
fn is_mutter_session(var: &dyn Fn(&str) -> Option<String>) -> bool {
    let budgie = |name: &&str| var(name).is_some_and(|value| value.to_ascii_lowercase().contains("budgie"));
    DesktopKind::from_vars(var) == DesktopKind::Gnome && !["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"].iter().any(budgie)
}

/// The portal's parent window identifier for `window`: `x11:<xid>` on X11, empty elsewhere.
// pc: apps/photocraft/src/portal_save.rs:47 parent_id
pub(crate) fn parent_id(window: Option<RawWindowHandle>) -> String {
    match window {
        Some(RawWindowHandle::Xlib(h)) => format!("x11:{:x}", h.window),
        Some(RawWindowHandle::Xcb(h)) => format!("x11:{:x}", h.window.get()),
        _ => String::new(),
    }
}

/// The category of a D-Bus error, for the log. The error's own text can hold the session's address or
/// a file path.
fn bus_failure(error: zbus::Error) -> &'static str {
    match error {
        zbus::Error::Address(_) => "invalid D-Bus address",
        zbus::Error::Connection(..) | zbus::Error::InputOutput(_) => "D-Bus connection failed",
        zbus::Error::Handshake(_) => "D-Bus handshake failed",
        zbus::Error::MethodError(..) | zbus::Error::FDO(_) => "D-Bus method call failed",
        zbus::Error::Variant(_) | zbus::Error::InvalidReply => "invalid D-Bus reply",
        _ => "D-Bus request failed",
    }
}

/// Shows the portal's Save dialog and waits for its answer, the portal leaving the bus or
/// `cancel`, whichever comes first. A cancel closes the portal's request. `Err` when the portal
/// couldn't be asked (no portal, no FileChooser).
// pc: apps/photocraft/src/portal_save.rs:310 save_file, :266 close_request, :333 NameOwnerChanged
fn save_file(conn: &zbus::blocking::Connection, req: &SaveRequest, cancel: &Cancel) -> Result<Decision, &'static str> {
    use futures_lite::StreamExt;
    use futures_lite::future::{block_on, or};
    use zbus::blocking::Proxy;

    enum Event {
        Reply(Option<zbus::message::Message>),
        Gone,
        Cancelled,
    }

    let unique = conn.unique_name().ok_or("Portal connection has no unique name")?.as_str().trim_start_matches(':').replace('.', "_");
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    // random/source: allow(the token only has to be unique on this bus connection)
    let token = format!("craft_dialogs_save_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let path = format!("/org/freedesktop/portal/desktop/request/{unique}/{token}");
    // Listen before asking, so a quick answer isn't missed: to the request's answer, and to the
    // portal leaving the bus, after which no answer comes.
    let request = Proxy::new(conn, PORTAL, path.as_str(), "org.freedesktop.portal.Request").map_err(bus_failure)?;
    let replies = block_on(request.inner().receive_signal("Response")).map_err(bus_failure)?;
    let bus = Proxy::new(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus").map_err(bus_failure)?;
    let mut owners = block_on(bus.inner().receive_signal_with_args("NameOwnerChanged", &[(0, PORTAL)])).map_err(bus_failure)?;
    let chooser = Proxy::new(conn, PORTAL, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser").map_err(bus_failure)?;
    let started = Instant::now();
    let handle: OwnedObjectPath = chooser.call("SaveFile", &(req.parent.as_str(), "Save As", options(req, &token))).map_err(bus_failure)?;
    // A portal older than 0.9 ignores `handle_token` and answers on a request path of its own,
    // which it returns: listen there instead, as the Request documentation asks.
    let (request, mut replies) = if handle.as_str() == path {
        (request, replies)
    } else {
        let request = Proxy::new(conn, PORTAL, handle.as_str(), "org.freedesktop.portal.Request").map_err(bus_failure)?;
        let replies = block_on(request.inner().receive_signal("Response")).map_err(bus_failure)?;
        (request, replies)
    };
    let event = block_on(or(
        async { Event::Reply(replies.next().await) },
        or(
            async {
                cancel.cancelled().await;
                Event::Cancelled
            },
            async {
                // NameOwnerChanged(name, old owner, new owner): no new owner is the portal gone.
                while let Some(change) = owners.next().await {
                    if change.body().deserialize::<(String, String, String)>().is_ok_and(|(_, _, new)| new.is_empty()) {
                        return Event::Gone;
                    }
                }
                Event::Gone
            },
        ),
    ));
    let elapsed = started.elapsed();
    let nothing = HashMap::new();
    // Without a response there is no code: the cancel and backend flags decide.
    Ok(match event {
        Event::Reply(Some(reply)) => {
            let (code, results): (u32, HashMap<String, OwnedValue>) = reply.body().deserialize().map_err(bus_failure)?;
            classify(code, elapsed, cancel.is_cancelled(), false, &results)
        }
        Event::Reply(None) | Event::Gone => classify(0, elapsed, cancel.is_cancelled(), true, &nothing),
        Event::Cancelled => {
            // The portal closes its dialog; a request it already answered has nothing to close.
            let _ = request.call_method("Close", &());
            classify(0, elapsed, true, false, &nothing)
        }
    })
}

/// A filter as the portal takes it: its label and one `*.ext` glob per pattern (the case-insensitive
/// patterns [`Filter`] gives rfd).
fn wire(filter: &Filter) -> (String, Vec<(u32, String)>) {
    (filter.name.clone(), filter.patterns().iter().map(|p| (0u32, if p == "*" { p.clone() } else { format!("*.{p}") })).collect())
}

/// The `SaveFile` options for `req`.
// pc: apps/photocraft/src/portal_save.rs:86 options
fn options<'a>(req: &'a SaveRequest, token: &'a str) -> HashMap<&'static str, Value<'a>> {
    let mut o: HashMap<&'static str, Value<'a>> = HashMap::from([("handle_token", Value::from(token)), ("modal", Value::from(true))]);
    if let Some(name) = &req.name {
        o.insert("current_name", Value::from(name.as_str()));
    }
    if let Some(folder) = &req.folder {
        // A byte string with its terminating NUL, as the portal specifies.
        use std::os::unix::ffi::OsStrExt;
        let mut bytes = folder.as_os_str().as_bytes().to_vec();
        bytes.push(0);
        o.insert("current_folder", Value::from(bytes));
    }
    if !req.filters.is_empty() {
        o.insert("filters", Value::from(req.filters.iter().map(wire).collect::<Vec<_>>()));
    }
    if let Some(f) = req.current.and_then(|i| req.filters.get(i)) {
        o.insert("current_filter", Value::from(wire(f)));
    }
    o
}

/// The label of a file type as the portal sends it, a `(sa(us))` structure; `None` for a value of
/// another shape.
fn filter_label(value: &Value<'_>) -> Option<String> {
    match value {
        Value::Structure(s) => match s.fields() {
            [Value::Str(label), Value::Array(globs)] if globs.element_signature() == "(us)" => Some(label.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// `file:///home/me/A%20b.psd` → `/home/me/A b.psd`; `None` for other schemes.
// pc: apps/photocraft/src/portal_save.rs:134 file_uri_path
fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // Only local files: `file:///…` or `file://localhost/…`.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(b) = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

/// Whether a Save answer with no file type picked leaves the format open: several types were
/// offered and the typed name ends with none of their extensions (`tar.gz` whole).
// pc: apps/wordcraft/src/portal_save.rs:446 is_ambiguous_filter
fn is_ambiguous(filters: &[Filter], path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let listed = filters.iter().any(|f| f.extensions.iter().any(|e| ends_with_extension(&name, e)));
    filters.len() > 1 && !listed
}

/// Save on Linux and the BSDs: the portal's dialog, answering the typed path and the index of the
/// file type picked (into `req.filters`); the service settles the name from them.
/// When the request hid a suffix under the picked-type hint, an unchanged name also comes with its
/// settled path.
/// An unreachable portal or one that can't show the dialog returns [`SaveOutcome::UseRfd`].
/// A reply with no usable type and no unambiguous name returns [`SaveOutcome::Ambiguous`].
// pc: apps/photocraft/src/portal_save.rs:174 save_as, services.rs:244-280; apps/wordcraft/src/portal_save.rs:471 save_as
pub(crate) fn save_as(req: SaveRequest, cancel: &Cancel) -> SaveOutcome {
    let conn = match zbus::blocking::connection::Builder::session().and_then(|b| b.build()) {
        Ok(conn) => conn,
        Err(e) => return SaveOutcome::UseRfd(format!("could not connect to the session bus ({})", bus_failure(e))),
    };
    let saved = match save_file(&conn, &req, cancel) {
        Ok(Decision::Saved(saved)) => saved,
        Ok(Decision::Cancelled) => return SaveOutcome::Cancelled,
        Ok(Decision::Retry) => return SaveOutcome::UseRfd(CLOSED_AT_ONCE.into()),
        Ok(Decision::Unavailable(why)) => return SaveOutcome::UseRfd(why),
        Err(why) => return SaveOutcome::UseRfd(why.into()),
    };
    req.answer(saved)
}

#[cfg(test)]
pub(crate) mod tests;
