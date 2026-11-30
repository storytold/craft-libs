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
//! The parent: zenity 4 cannot be attached to another program's window (its `--attach` does nothing), so the box is a
//! window of its own, marked modal; zenity 3 attaches to an X11 parent, which it is given.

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
    let extra = output.lines().map(str::trim).rfind(|line| !line.is_empty());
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
/// `Unavailable`, which nobody reads).
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
pub(crate) fn run(m: &Message, parent_xid: Option<std::ffi::c_ulong>, closed: &std::sync::atomic::AtomicBool) -> Answer {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    let started = std::time::Instant::now();
    let spawned = Command::new("zenity").args(args(m, parent_xid)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => return Answer::Unavailable(format!("zenity couldn't start: {e}")),
    };
    // Read on a thread of its own, so a zenity writing much (GLib's debug output) never waits on a full pipe.
    let reader = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = out.read_to_string(&mut text);
            text
        })
    });
    let status = loop {
        if closed.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Answer::Unavailable("the box was closed by the app".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Answer::Unavailable(format!("zenity couldn't be waited for: {e}")),
        }
    };
    let output = reader.and_then(|reader| reader.join().ok()).unwrap_or_default();
    answer(&m.buttons, status.code(), &output, started.elapsed() < crate::portal::TOO_QUICK)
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
