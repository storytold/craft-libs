//! Message boxes on Linux and the BSDs through zenity, the dialog tool rfd falls back to, which draws the desktop
//! toolkit's own dialog (GTK 4 and libadwaita from zenity 4).
//!
//! The crate runs zenity itself, with the arguments rfd 0.17.2 passes (`backend/linux/zenity.rs`), so the box looks
//! the same, because rfd's reading of the result can lose work. rfd takes any text zenity writes for the extra
//! button's label, and GLib writes its debug output there when `G_MESSAGES_DEBUG` is set: with it set, Escape, Cancel
//! and even the default button would answer the extra button, Don't Save in a save question. Here the extra button
//! answers only when its exact label is the last line zenity writes, and a zenity that cannot start answers
//! [`Answer::Unavailable`] where rfd answers Cancel.
//!
//! The parent: zenity 4 cannot be attached to another program's window (its `--attach` does nothing). With an X11
//! parent the crate makes the box a dialog of the app window itself ([`owner`]), which the window manager places over
//! the app window, keeps over it and leaves off the taskbar. zenity 3 also takes `--attach`. In a Wayland session zenity
//! opens on Wayland, where it can't be given the app window as its parent, so a message box asked there is a window of
//! its own; the framework's prompts stay in the window there instead (`service`).

use crate::{Answer, Message, MessageButtons, MessageLevel, MessageResult};

/// The command-line arguments that show `m`, as rfd passes them, with `--attach` for an X11 parent window.
pub(crate) fn args(m: &Message, parent_xid: Option<std::ffi::c_ulong>) -> Vec<String> {
    let mut args: Vec<String> = vec!["--no-markup".into()];
    let mut push = |items: &[&str]| args.extend(items.iter().map(|item| (*item).to_owned()));
    match &m.buttons {
        MessageButtons::Ok | MessageButtons::OkCustom(_) => {
            let kind = match m.level {
                MessageLevel::Info => "--info",
                MessageLevel::Warning => "--warning",
                MessageLevel::Error => "--error",
            };
            push(&[kind, "--title", &m.title, "--text", &m.description]);
            if let MessageButtons::OkCustom(ok) = &m.buttons {
                push(&["--ok-label", ok]);
            }
        }
        buttons => {
            push(&["--question", "--title", &m.title, "--text", &m.description]);
            match buttons {
                MessageButtons::OkCancel => push(&["--ok-label", "Ok", "--cancel-label", "Cancel"]),
                MessageButtons::OkCancelCustom(ok, cancel) => push(&["--ok-label", ok, "--cancel-label", cancel]),
                MessageButtons::YesNoCancel => push(&["--extra-button", "No", "--cancel-label", "Cancel"]),
                MessageButtons::YesNoCancelCustom(yes, no, cancel) => push(&["--ok-label", yes, "--cancel-label", cancel, "--extra-button", no]),
                _ => {}
            }
        }
    }
    if let Some(xid) = parent_xid {
        args.push(format!("--attach={xid}"));
    }
    args
}

/// The answer for zenity's exit `status` (`None` when a signal stopped it) and what it wrote to its output. zenity ends
/// with 0 for the OK button, and with 1 for Cancel, Escape, closing the box and an extra button, whose label it then
/// writes on a line of its own. It also ends with 1, at once, when it cannot show the box (no display): a Cancel that
/// came `at_once` showed nothing, and answers `Unavailable` so the caller shows its own.
pub(crate) fn answer(buttons: &MessageButtons, status: Option<i32>, output: &str, at_once: bool) -> Answer {
    let extra = output.lines().rfind(|line| !line.trim().is_empty());
    let named = match buttons {
        MessageButtons::YesNoCancel => extra == Some("No"),
        MessageButtons::YesNoCancelCustom(_, no, _) => extra == Some(no.as_str()),
        _ => false,
    };
    if status == Some(1) && at_once && !named {
        return Answer::Unavailable("zenity closed at once: it could not show the box".into());
    }
    let result = match status {
        Some(0) => match buttons {
            MessageButtons::Ok | MessageButtons::OkCustom(_) | MessageButtons::OkCancel => MessageResult::Ok,
            MessageButtons::YesNo | MessageButtons::YesNoCancel => MessageResult::Yes,
            MessageButtons::OkCancelCustom(ok, _) => MessageResult::Custom(ok.clone()),
            MessageButtons::YesNoCancelCustom(yes, _, _) => MessageResult::Custom(yes.clone()),
        },
        Some(1) => match buttons {
            // As rfd answers: a box closed without its one button.
            MessageButtons::Ok | MessageButtons::OkCustom(_) | MessageButtons::OkCancel => MessageResult::Cancel,
            MessageButtons::YesNo => MessageResult::No,
            MessageButtons::YesNoCancel if extra == Some("No") => MessageResult::No,
            MessageButtons::YesNoCancel => MessageResult::Cancel,
            MessageButtons::OkCancelCustom(_, cancel) => MessageResult::Custom(cancel.clone()),
            MessageButtons::YesNoCancelCustom(_, no, _) if extra == Some(no.as_str()) => MessageResult::Custom(no.clone()),
            MessageButtons::YesNoCancelCustom(_, _, cancel) => MessageResult::Custom(cancel.clone()),
        },
        Some(code) => return Answer::Unavailable(format!("zenity ended with exit status {code}")),
        None => return Answer::Unavailable("zenity was stopped".into()),
    };
    Answer::Message(result)
}

/// Shows `m` with zenity and waits for the answer; `closed` set from outside closes the box (its answer is then
/// `Unavailable`, which nobody reads). With an X11 parent the box shows only as a dialog of the parent: if it isn't one
/// within [`OWN_WITHIN`], or zenity ends before it is, zenity is stopped and the answer is `Unavailable`.
pub(crate) fn run(m: &Message, parent_xid: Option<std::ffi::c_ulong>, closed: &std::sync::atomic::AtomicBool) -> Answer {
    let mut command = std::process::Command::new("zenity");
    command.args(args(m, parent_xid));
    run_command(command, &m.buttons, parent_xid.and_then(|parent| u32::try_from(parent).ok()), None, closed)
}

/// [`run`] with the command given (zenity, or a stand-in in a trial), the X11 parent to make the box a dialog of, and
/// the X display to reach it on (`None`: `DISPLAY`).
fn run_command(
    mut command: std::process::Command,
    buttons: &MessageButtons,
    parent: Option<u32>,
    display: Option<&str>,
    closed: &std::sync::atomic::AtomicBool,
) -> Answer {
    use std::process::Stdio;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    // With an X11 parent the box shows only as the parent's dialog: the crate watches for its window before zenity
    // starts, and shows no box when it can't reach the X server to do that.
    let mut owner = match parent {
        Some(parent) => match owner::Owner::new(parent, display) {
            Some(owner) => Some(owner),
            None => return Answer::Unavailable("no X server to make the box a dialog of the app window".into()),
        },
        None => None,
    };
    let (output, theirs) = match output::Output::open() {
        Ok(pair) => pair,
        Err(e) => return Answer::Unavailable(format!("zenity's output couldn't be set up: {e}")),
    };
    let started = std::time::Instant::now();
    let spawned = command.stdin(Stdio::null()).stdout(theirs).stderr(Stdio::null()).spawn();
    // The command holds zenity's end of the output: without it the output closes when zenity, and anything it left
    // running, has ended.
    drop(command);
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => return Answer::Unavailable(format!("zenity couldn't start: {e}")),
    };
    if let Some(owner) = &mut owner {
        owner.watch(child.id());
    }
    let stop = |child: &mut std::process::Child, output: output::Output, why: &str| {
        let _ = child.kill();
        let _ = child.wait();
        output.stop();
        Answer::Unavailable(why.into())
    };
    let status = loop {
        if closed.load(Ordering::Relaxed) {
            return stop(&mut child, output, "the box was closed by the app");
        }
        if let Some(waiting) = &mut owner {
            if waiting.own() {
                owner = None;
            } else if started.elapsed() > OWN_WITHIN {
                // A box that isn't the app window's own could fall behind it while the app waits: the prompt draws
                // itself instead.
                return stop(&mut child, output, "zenity's box wasn't a dialog of the app window in time");
            }
        }
        match child.try_wait() {
            // While the crate watches for the box, a short wait: the window manager takes the box on right after zenity
            // creates it.
            Ok(None) if owner.is_some() => std::thread::sleep(Duration::from_millis(1)),
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return stop(&mut child, output, &format!("zenity couldn't be waited for: {e}")),
        }
    };
    // Ending at once says that the box never showed. With a parent the crate saw it on screen, or answers for it below.
    let at_once = parent.is_none() && started.elapsed() < crate::portal::TOO_QUICK;
    if owner.is_some() {
        // zenity ended before its box was the app window's own: whatever it answered wasn't asked as the app's.
        output.stop();
        return Answer::Unavailable("zenity ended before its box was a dialog of the app window".into());
    }
    match output.finish(OUTPUT_WITHIN) {
        Some(text) => answer(buttons, status.code(), &text, at_once),
        None => Answer::Unavailable("zenity's output didn't close: something it left running holds it".into()),
    }
}

/// How long after zenity ends its output may take to close: at once, unless something zenity left running holds it.
const OUTPUT_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// zenity's output, over a socket pair of the crate's own rather than a pipe, so that reading it can be stopped: a
/// program zenity leaves running could otherwise hold it open, and a reader with it.
mod output {
    use std::io::Read as _;
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use std::process::Stdio;
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::thread::JoinHandle;
    use std::time::Duration;

    pub(super) struct Output {
        ours: UnixStream,
        reader: JoinHandle<String>,
        /// Says when the reader has read to the end of the output.
        ended: Receiver<()>,
    }

    impl Output {
        /// The output, read on a thread of its own (so a zenity writing much, GLib's debug output, never waits on a
        /// full buffer), and zenity's end of it.
        pub(super) fn open() -> std::io::Result<(Output, Stdio)> {
            let (ours, theirs) = UnixStream::pair()?;
            let mut reading = ours.try_clone()?;
            let (sent, ended) = std::sync::mpsc::channel();
            let reader = std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if reading.read_to_end(&mut bytes).is_ok() {
                    let _ = sent.send(());
                }
                // zenity writes its answer in UTF-8, GLib its debug output in the locale's encoding.
                String::from_utf8_lossy(&bytes).into_owned()
            });
            Ok((Output { ours, reader, ended }, Stdio::from(std::os::fd::OwnedFd::from(theirs))))
        }

        /// The whole output, if it closes `within` the time given; `None` if it doesn't, and the reading stops.
        pub(super) fn finish(self, within: Duration) -> Option<String> {
            match self.ended.recv_timeout(within) {
                Ok(()) => self.reader.join().ok(),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                    self.stop();
                    None
                }
            }
        }

        /// Stops the reading: the reader's read ends at once, and the thread with it.
        pub(super) fn stop(self) {
            let _ = self.ours.shutdown(Shutdown::Read);
            let _ = self.reader.join();
        }
    }
}

/// How long after zenity starts the crate looks for its box to make it the parent's own.
const OWN_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// The box made the app window's own on X11, through a connection of the crate's own to the app's X server
/// (`DISPLAY`): zenity's window gets the hints of a dialog of the app window, `WM_TRANSIENT_FOR` (the app window) and
/// the dialog window type. The crate watches the root for new windows and gives the hints as soon as zenity's window
/// exists, before the window manager takes it on, and again if zenity's toolkit writes them over before the box maps:
/// a window manager reads them as it takes the window on, to place the box over the app window, keep it over it and
/// leave it off the taskbar and dock (GNOME's does all three for a dialog, and keeps zenity's own type, a normal
/// window's, out on the screen's centre with an entry of its own). If the box maps without them, the crate sets them
/// then, which keeps the box over the app window at least. Before the box maps the crate also moves it over the app
/// window, with no position hint: xfwm4 (Xfce) puts a new window still at the screen's origin at the screen's centre,
/// and centres a dialog that comes with a position on its parent; the others place a dialog by its parent either way.
mod owner {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, EventMask, MapState, PropMode, Window,
    };
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    pub(super) struct Owner {
        connection: RustConnection,
        root: Window,
        /// `_NET_WM_PID`, `_NET_WM_WINDOW_TYPE` and `_NET_WM_WINDOW_TYPE_DIALOG`.
        atoms: [Atom; 3],
        /// The app window.
        parent: Window,
        /// zenity's process.
        pid: u32,
        /// zenity's windows, each given the hints as it appears.
        windows: Vec<Window>,
    }

    impl Owner {
        /// Watches the X server on `display` (`None`: `DISPLAY`) for new windows, before zenity starts; `None` without
        /// an X server to reach.
        pub(super) fn new(parent: Window, display: Option<&str>) -> Option<Self> {
            let (connection, screen) = x11rb::connect(display).ok()?;
            let root = connection.setup().roots.get(screen)?.root;
            let atom = |name: &[u8]| connection.intern_atom(false, name).ok()?.reply().ok().map(|reply| reply.atom);
            let atoms = [atom(b"_NET_WM_PID")?, atom(b"_NET_WM_WINDOW_TYPE")?, atom(b"_NET_WM_WINDOW_TYPE_DIALOG")?];
            let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
            connection.change_window_attributes(root, &watch).ok()?.check().ok()?;
            Some(Owner { connection, root, atoms, parent, pid: 0, windows: Vec::new() })
        }

        /// The process whose window is the box: zenity's, once started.
        pub(super) fn watch(&mut self, pid: u32) {
            self.pid = pid;
        }

        /// Takes the X events since the last call and gives zenity's windows the hints; answers whether the box is mapped
        /// with them. Call it often: the window manager takes the box on as soon as zenity maps it.
        pub(super) fn own(&mut self) -> bool {
            let [pid_atom, type_atom, _] = self.atoms;
            while let Ok(Some(event)) = self.connection.poll_for_event() {
                match event {
                    Event::CreateNotify(created) if created.parent == self.root && !created.override_redirect => self.consider(created.window),
                    Event::PropertyNotify(changed) if self.windows.contains(&changed.window) => {
                        if changed.atom == u32::from(AtomEnum::WM_TRANSIENT_FOR) || changed.atom == type_atom {
                            self.mark(changed.window);
                        }
                    }
                    Event::PropertyNotify(changed) if changed.atom == pid_atom => self.consider(changed.window),
                    _ => {}
                }
            }
            let _ = self.connection.flush();
            let Some(window) = self.windows.iter().copied().find(|&window| self.mapped(window)) else { return false };
            if self.value(window, AtomEnum::WM_TRANSIENT_FOR.into(), AtomEnum::WINDOW.into()) == Some(self.parent) {
                return true;
            }
            // The box mapped without them: set them now, for the stacking at least.
            self.mark(window);
            false
        }

        /// A window created on the root: zenity's when its `_NET_WM_PID` is zenity's. Either way the crate hears its
        /// property changes, as zenity's toolkit names the process just after it creates the window and may write the
        /// hints again.
        fn consider(&mut self, window: Window) {
            let hear = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
            let _ = self.connection.change_window_attributes(window, &hear);
            if self.value(window, self.atoms[0], AtomEnum::CARDINAL.into()) == Some(self.pid) && !self.windows.contains(&window) {
                self.windows.push(window);
                self.mark(window);
                if !self.mapped(window) {
                    self.centre(window);
                }
            }
        }

        /// Gives `window` the hints it lacks.
        fn mark(&self, window: Window) {
            let [_, type_atom, dialog] = self.atoms;
            if self.value(window, AtomEnum::WM_TRANSIENT_FOR.into(), AtomEnum::WINDOW.into()) != Some(self.parent) {
                let _ = self.connection.change_property32(PropMode::REPLACE, window, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[self.parent]);
            }
            if self.value(window, type_atom, AtomEnum::ATOM.into()) != Some(dialog) {
                let _ = self.connection.change_property32(PropMode::REPLACE, window, type_atom, AtomEnum::ATOM, &[dialog]);
            }
            let _ = self.connection.flush();
        }

        /// Moves `window`, not yet mapped, to the middle of the parent, with no position hint, so it doesn't come at the
        /// screen's origin (see the module).
        fn centre(&self, window: Window) {
            let geometry = |window: Window| self.connection.get_geometry(window).ok()?.reply().ok();
            let (Some(own), Some(parent)) = (geometry(window), geometry(self.parent)) else { return };
            let Some(at) = self.connection.translate_coordinates(self.parent, self.root, 0, 0).ok().and_then(|cookie| cookie.reply().ok()) else {
                return;
            };
            let x = i32::from(at.dst_x) + (i32::from(parent.width) - i32::from(own.width)) / 2;
            let y = i32::from(at.dst_y) + (i32::from(parent.height) - i32::from(own.height)) / 2;
            let _ = self.connection.configure_window(window, &ConfigureWindowAux::new().x(x.max(1)).y(y.max(1)));
            let _ = self.connection.flush();
        }

        /// The first value of a 32-bit property.
        fn value(&self, window: Window, property: Atom, kind: Atom) -> Option<u32> {
            let reply = self.connection.get_property(false, window, property, kind, 0, 1).ok()?.reply().ok()?;
            reply.value32()?.next()
        }

        fn mapped(&self, window: Window) -> bool {
            self.connection
                .get_window_attributes(window)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .is_some_and(|attributes| attributes.map_state == MapState::VIEWABLE)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    fn save_question() -> MessageButtons {
        MessageButtons::YesNoCancelCustom("Save".into(), "Don't Save".into(), "Cancel".into())
    }

    /// The extra button (Don't Save) answers only when zenity wrote its exact label last: other text on zenity's output
    /// (GLib's debug lines) leaves Escape and Cancel as Cancel and the default as the default, where rfd answers the
    /// extra button for any text.
    #[trial]
    fn only_the_extra_buttons_own_label_answers_it() {
        let debug = "(zenity:4242): Gtk-DEBUG: 23:31:24.589: Connecting to session manager\n";
        let custom = |label: &str| Answer::Message(MessageResult::Custom(label.into()));
        assert_eq!(answer(&save_question(), Some(0), debug, false), custom("Save"), "the default, with debug output");
        assert_eq!(answer(&save_question(), Some(1), debug, false), custom("Cancel"), "Escape, with debug output");
        assert_eq!(answer(&save_question(), Some(1), "", false), custom("Cancel"), "Escape or Cancel");
        assert_eq!(answer(&save_question(), Some(1), "Don't Save\n", false), custom("Don't Save"), "the extra button");
        assert_eq!(
            answer(&save_question(), Some(1), &format!("{debug}Don't Save\n"), false),
            custom("Don't Save"),
            "the extra button after debug output"
        );
        assert_eq!(answer(&save_question(), Some(1), "Don't Save now\n", false), custom("Cancel"), "another label is no answer");
        let spaced = MessageButtons::YesNoCancelCustom("Save".into(), " Don't Save ".into(), "Cancel".into());
        assert_eq!(answer(&spaced, Some(1), " Don't Save \n", false), custom(" Don't Save "), "spaces at its ends are the label's own");
    }

    /// A stand-in for zenity: `sh -c script` with the box's arguments taken as `$0` and on.
    fn stand_in(script: &str, first: &std::path::Path) -> std::process::Command {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg(script).arg(first);
        command
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("craft-dialogs-trial-{}-{name}", std::process::id()))
    }

    /// With an X11 parent the box shows only as a dialog of the parent: when the crate can't reach the X server to make
    /// it one, zenity isn't started and the prompt draws itself, rather than a box of its own that can fall behind the
    /// app window while the app waits for it.
    #[trial]
    fn a_box_that_cant_be_the_windows_own_never_shows() {
        let started = scratch("started");
        let closed = std::sync::atomic::AtomicBool::new(false);
        // A display no X server answers on (`:59000`, a valid number: x11rb adds 6000 to it for TCP).
        let answer = run_command(stand_in("touch \"$0\"; exit 0", &started), &save_question(), Some(1), Some(":59000"), &closed);
        let was_started = started.exists();
        let _ = std::fs::remove_file(&started);
        assert!(matches!(answer, Answer::Unavailable(_)), "the prompt draws itself: {answer:?}");
        assert!(!was_started, "no box was started");
    }

    /// zenity's answer is read whole when zenity ends, and doesn't wait for a program zenity leaves holding its output:
    /// that answer comes back while the program still runs, and as `Unavailable` (an output that never closed answers
    /// nothing, and the prompt draws itself).
    #[trial]
    fn an_answer_doesnt_wait_for_what_zenity_leaves_holding_its_output() {
        let closed = std::sync::atomic::AtomicBool::new(false);
        let unused = scratch("unused");
        // Past the crate's `TOO_QUICK`, so status 1 is an answer.
        let answered = run_command(stand_in("printf 'Don'\\''t Save\\n'; sleep 0.5; exit 1", &unused), &save_question(), None, None, &closed);
        assert_eq!(answered, Answer::Message(MessageResult::Custom("Don't Save".into())), "zenity's own answer");
        let pid_file = scratch("holder");
        let script = "sleep 30 & echo $! > \"$0\"; printf 'Don'\\''t Save\\n'; sleep 0.5; exit 1";
        let answer = run_command(stand_in(script, &pid_file), &save_question(), None, None, &closed);
        let holder = std::fs::read_to_string(&pid_file).expect("the holder's pid").trim().to_owned();
        let _ = std::fs::remove_file(&pid_file);
        let alive = std::process::Command::new("kill").args(["-0", &holder]).status().is_ok_and(|status| status.success());
        let _ = std::process::Command::new("kill").arg(&holder).status();
        assert!(alive, "the answer came back while the holder still ran");
        assert!(matches!(answer, Answer::Unavailable(_)), "an output that never closed answers nothing: {answer:?}");
    }

    /// zenity's answer counts beside output that isn't UTF-8: GLib writes its debug output in the locale's encoding.
    #[trial]
    fn an_answer_counts_beside_output_that_isnt_utf_8() {
        let closed = std::sync::atomic::AtomicBool::new(false);
        let answered = run_command(stand_in("printf 'N\\343o\\n'; exit 0", &scratch("unused")), &save_question(), None, None, &closed);
        assert_eq!(answered, Answer::Message(MessageResult::Custom("Save".into())), "the default answer");
    }

    /// A zenity that ends otherwise (an error status, a signal), or cancels at once (no display: it ends with Cancel's
    /// status before anyone could answer), showed no answer: the caller shows its own.
    #[trial]
    fn a_zenity_that_ends_otherwise_is_unavailable() {
        assert!(matches!(answer(&save_question(), Some(1), "", true), Answer::Unavailable(_)), "a Cancel at once");
        assert_eq!(
            answer(&save_question(), Some(1), "Don't Save\n", true),
            Answer::Message(MessageResult::Custom("Don't Save".into())),
            "a named answer stands"
        );
        assert!(matches!(answer(&save_question(), Some(255), "", false), Answer::Unavailable(_)));
        assert!(matches!(answer(&save_question(), None, "", false), Answer::Unavailable(_)));
    }
}
