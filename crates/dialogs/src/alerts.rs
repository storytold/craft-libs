//! Native alerts: the platform's own alert for the framework's prompts, where the service can show one (on Linux and
//! the BSDs, zenity's message box, a dialog of an X11 app window). A prompt asks through `Files::alert` and polls `Files::take_alert` every pass while
//! it waits. The panels queue one alert at a time as a message box, behind any dialog already asked for, and close an
//! open one whose asker stopped polling (the prompt was answered or closed from outside, by automation).

use crate::{Answer, Message, MessageButtons, MessageLevel, MessageResult};
use craft_host::{AlertAnswer, AlertId, AlertRole, NativeAlert};
use std::collections::{HashMap, HashSet, VecDeque};

/// How many pumps an open alert stays up after its asker last polled: a prompt polls every pass, so a few pumps
/// without a poll mean nobody waits for the answer.
const UNASKED_PUMPS: u64 = 3;

/// The alerts asked for, shared by the service and the panels.
#[derive(Default)]
pub(crate) struct Alerts {
    /// Whether the service shows native alerts: on Linux and the BSDs with zenity installed, unless the panels are
    /// scripted.
    pub(crate) native: bool,
    /// The session is an X11 one ([`x11_session`]), read once when the service is made.
    pub(crate) x11_session: bool,
    /// The app window the panels last pumped with is a Wayland one.
    pub(crate) parent_on_wayland: bool,
    /// Alerts the service closed: their answers no longer count.
    closed: HashSet<AlertId>,
    next: u64,
    queued: VecDeque<(AlertId, NativeAlert)>,
    answers: HashMap<AlertId, AlertAnswer>,
    /// The pump at which each pending alert's asker last polled.
    asked: HashMap<AlertId, u64>,
    /// Alerts forgotten while open: the panels close them.
    forgotten: HashSet<AlertId>,
    pumps: u64,
}

impl Alerts {
    /// No alerts yet; `native` says whether the service shows them, `x11_session` whether the session is an X11 one.
    pub(crate) fn new(native: bool, x11_session: bool) -> Self {
        Alerts { native, x11_session, ..Alerts::default() }
    }

    /// Whether the prompts show as the platform's box now: on Linux and the BSDs, where [`route`] says so.
    pub(crate) fn shows_box(&self) -> bool {
        !cfg!(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))
            || route(self.x11_session, self.parent_on_wayland) == Route::X11Box
    }

    /// Queues `alert` and returns its ticket, or `None` where the service shows no native alerts, the app window can't
    /// own the box, or a message box cannot carry this one.
    pub(crate) fn ask(&mut self, alert: NativeAlert) -> Option<AlertId> {
        if !self.native || !self.shows_box() || message_for(&alert).is_none() {
            return None;
        }
        let id = AlertId(self.next);
        self.next += 1;
        self.asked.insert(id, self.pumps);
        self.queued.push_back((id, alert));
        Some(id)
    }

    /// The answer of `id`, once given; a poll before it keeps the alert wanted.
    pub(crate) fn take(&mut self, id: AlertId) -> Option<AlertAnswer> {
        let answer = self.answers.remove(&id);
        if answer.is_some() {
            self.asked.remove(&id);
        } else if let Some(at) = self.asked.get_mut(&id) {
            *at = self.pumps;
        }
        answer
    }

    /// Drops `id`: a queued alert never shows, and an open one closes.
    pub(crate) fn forget(&mut self, id: AlertId) {
        self.queued.retain(|(queued, _)| *queued != id);
        self.answers.remove(&id);
        if self.asked.remove(&id).is_some() {
            self.forgotten.insert(id);
        }
    }

    /// Counts a pump of the panels.
    pub(crate) fn pump(&mut self) {
        self.pumps += 1;
    }

    /// The next alert to show: the oldest one still wanted.
    pub(crate) fn next_to_show(&mut self) -> Option<(AlertId, NativeAlert)> {
        while let Some((id, alert)) = self.queued.pop_front() {
            if self.asked.contains_key(&id) {
                return Some((id, alert));
            }
        }
        None
    }

    /// Keeps `answer` for the asker of `id`, unless nobody waits for it any more. The answer of an alert the service
    /// closed, or gave up on because its asker stopped polling, is `Unavailable`: a Don't Save that raced the close never
    /// reaches a prompt, even one that asks again.
    pub(crate) fn answered(&mut self, id: AlertId, answer: AlertAnswer) {
        let given_up = self.closed.remove(&id) | self.abandoned(id);
        self.forgotten.remove(&id);
        if self.asked.contains_key(&id) {
            self.answers.insert(id, if given_up { AlertAnswer::Unavailable } else { answer });
        }
    }

    /// Notes that the service is closing the open alert `id`.
    pub(crate) fn closing(&mut self, id: AlertId) {
        self.closed.insert(id);
    }

    /// Whether the open alert `id` should close: it was forgotten, or its asker stopped polling.
    pub(crate) fn abandoned(&self, id: AlertId) -> bool {
        self.forgotten.contains(&id) || self.asked.get(&id).is_none_or(|at| self.pumps.saturating_sub(*at) > UNASKED_PUMPS)
    }
}

/// The ways a prompt shows on Linux and the BSDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// zenity's box, made a dialog of the app's X11 window.
    X11Box,
    /// Drawn in the app window.
    InWindow,
}

/// The Wayland rule, kept here alone: a prompt shows as zenity's box only in an X11 session with an app window that
/// isn't a Wayland one, where the crate can make the box a dialog of the window. In a Wayland session the prompts stay
/// in the window, XWayland windows included: zenity opens on Wayland there, and zenity can't be given another
/// program's window as its parent (in a GNOME session the box opened at the screen's centre and fell behind the app
/// window at a click). A route for Wayland changes this function.
pub(crate) fn route(x11_session: bool, parent_on_wayland: bool) -> Route {
    if x11_session && !parent_on_wayland { Route::X11Box } else { Route::InWindow }
}

/// Whether the session is an X11 one, from the environment `var` reads (the process's, in the app): `DISPLAY` set, and
/// neither `WAYLAND_DISPLAY` nor `WAYLAND_SOCKET`. An empty value counts as unset, as the toolkits read it.
pub(crate) fn x11_session(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    let set = |name: &str| var(name).is_some_and(|value| !value.is_empty());
    set("DISPLAY") && !set("WAYLAND_DISPLAY") && !set("WAYLAND_SOCKET")
}

/// The message box `alert` shows as: the default button on OK (or Yes), the Cancel button on Cancel, and one other
/// button as the extra one. `None` when a message box cannot carry it: no Cancel button beside other buttons, more
/// than one of a kind, more than three buttons, or labels a box cannot tell apart.
pub(crate) fn message_for(alert: &NativeAlert) -> Option<Message> {
    let labels: Vec<&str> = alert.buttons.iter().map(|button| button.label.as_str()).collect();
    let distinct = labels.iter().collect::<HashSet<_>>().len() == labels.len();
    if labels.is_empty() || !distinct || labels.iter().any(|label| label.trim().is_empty() || label.contains('\n')) {
        return None;
    }
    let with = |role: AlertRole| alert.buttons.iter().filter(move |button| button.role == role).map(|button| button.label.clone());
    let (defaults, cancels): (Vec<String>, Vec<String>) = (with(AlertRole::Default).collect(), with(AlertRole::Cancel).collect());
    let others: Vec<String> = alert
        .buttons
        .iter()
        .filter(|button| !matches!(button.role, AlertRole::Default | AlertRole::Cancel))
        .map(|button| button.label.clone())
        .collect();
    let buttons = match (defaults.as_slice(), cancels.as_slice(), others.as_slice()) {
        ([only], [], []) | ([], [], [only]) | ([], [only], []) => MessageButtons::OkCustom(only.clone()),
        ([ok], [cancel], []) => MessageButtons::OkCancelCustom(ok.clone(), cancel.clone()),
        ([yes], [cancel], [no]) => MessageButtons::YesNoCancelCustom(yes.clone(), no.clone(), cancel.clone()),
        _ => return None,
    };
    let description = [alert.message.trim(), alert.informative.trim()].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n");
    Some(Message { level: MessageLevel::Info, title: alert.title.clone(), description, buttons })
}

/// The order a sheet lays `alert`'s buttons out in, by their places in `alert.buttons`: the default first, then Cancel,
/// then the others in the order given (on macOS the first button is the rightmost, so a save question reads Don't
/// Save, Cancel, Save from the left).
#[cfg(any(target_os = "macos", test))]
pub(crate) fn sheet_order(alert: &NativeAlert) -> Vec<usize> {
    let rank = |role: AlertRole| match role {
        AlertRole::Default => 0,
        AlertRole::Cancel => 1,
        _ => 2,
    };
    let mut order: Vec<usize> = (0..alert.buttons.len()).collect();
    order.sort_by_key(|&at| rank(alert.buttons[at].role));
    order
}

/// The key a sheet's button takes ([`sheet_key`]).
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SheetKey {
    /// Return, the default's.
    Return,
    /// Escape, Cancel's, whatever its label's language.
    Escape,
    /// Command with the letter.
    Command(char),
    /// AppKit's own, from the label.
    Own,
}

/// The key `button` takes on a sheet where it is the first button (`first`, the default's place): Escape for Cancel,
/// Return for the first, else Command with its command letter, if any. A button takes one key, and a role's key wins:
/// Return and Escape answer every alert, a letter only its own button.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn sheet_key(button: &craft_host::AlertButton, first: bool) -> SheetKey {
    match (button.role, button.command_key) {
        (AlertRole::Cancel, _) => SheetKey::Escape,
        _ if first => SheetKey::Return,
        (_, Some(letter)) => SheetKey::Command(letter),
        (_, None) => SheetKey::Own,
    }
}

/// The answer a sheet gives for the `response` its completion handler hears, with `order` the sheet's buttons
/// ([`sheet_order`]) and `first` the first button's response (AppKit's `NSAlertFirstButtonReturn`): the button's place in
/// the alert, or `Unavailable` for a sheet ended without a button (by the app, or by AppKit), so that a prompt still
/// waiting draws itself.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn sheet_answer(order: &[usize], response: isize, first: isize) -> AlertAnswer {
    response
        .checked_sub(first)
        .and_then(|shown_at| usize::try_from(shown_at).ok())
        .and_then(|shown_at| order.get(shown_at))
        .map_or(AlertAnswer::Unavailable, |&at| AlertAnswer::Button(at))
}

/// The alert's answer for its message box's `answer`: the button with the label the box answered, the Cancel button
/// for Cancel, the one button of a notice however it closed, and `Unavailable` when no box could show.
pub(crate) fn answer_for(alert: &NativeAlert, answer: &Answer) -> AlertAnswer {
    let position = |role: AlertRole| alert.buttons.iter().position(|button| button.role == role);
    let only = (alert.buttons.len() == 1).then_some(0);
    let at = match answer {
        Answer::Message(MessageResult::Custom(label)) => alert.buttons.iter().position(|button| &button.label == label),
        Answer::Message(MessageResult::Ok | MessageResult::Yes) => only,
        Answer::Message(MessageResult::Cancel | MessageResult::No) | Answer::Cancelled => position(AlertRole::Cancel).or(only),
        Answer::Unavailable(_) | Answer::Paths(_) | Answer::Saved { .. } => None,
    };
    at.map_or(AlertAnswer::Unavailable, AlertAnswer::Button)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_host::AlertButton;
    use craft_ui::testing::trial;

    fn alert() -> NativeAlert {
        NativeAlert::new("Save?", "", vec![AlertButton::new("Save", AlertRole::Default), AlertButton::new("Cancel", AlertRole::Cancel)])
    }

    /// The Wayland rule: zenity's box only in an X11 session, with an app window that isn't a Wayland one. A Wayland
    /// session keeps the prompts in the window, an XWayland window's included, since zenity opens on Wayland there.
    #[trial]
    fn the_box_shows_only_in_an_x11_session() {
        let session = |vars: &[(&str, &str)]| x11_session(|name| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).into()));
        assert!(session(&[("DISPLAY", ":1")]), "an X11 session");
        assert!(session(&[("DISPLAY", ":1"), ("WAYLAND_DISPLAY", "")]), "an empty Wayland display is none");
        let wayland: [&[(&str, &str)]; 5] = [
            &[("DISPLAY", ":1"), ("WAYLAND_DISPLAY", "wayland-0")],
            &[("DISPLAY", ":1"), ("WAYLAND_SOCKET", "5")],
            &[("WAYLAND_DISPLAY", "wayland-0")],
            &[("DISPLAY", "")],
            &[],
        ];
        for vars in wayland {
            assert!(!session(vars), "not an X11 session: {vars:?}");
        }
        assert_eq!(route(true, false), Route::X11Box);
        assert_eq!(route(false, false), Route::InWindow, "an XWayland window in a Wayland session");
        assert_eq!(route(true, true), Route::InWindow, "a Wayland window");
        assert!(Alerts::new(true, false).ask(alert()).is_none(), "in a Wayland session an alert is refused when asked");
    }

    /// An alert whose asker stops polling is closed a few pumps later, so a prompt answered from outside (by
    /// automation) does not leave its box on screen; one that is polled stays.
    #[trial]
    fn an_alert_nobody_polls_is_closed() {
        let mut alerts = Alerts::new(true, true);
        let (polled, left) = (alerts.ask(alert()).expect("native"), alerts.ask(alert()).expect("native"));
        for _ in 0..=UNASKED_PUMPS + 1 {
            alerts.pump();
            assert!(alerts.take(polled).is_none());
        }
        assert!(!alerts.abandoned(polled), "a polled alert stays");
        assert!(alerts.abandoned(left), "an alert nobody asks about closes");
    }

    /// The alerts show one at a time in the order asked, a forgotten one never shows, and an answer reaches its asker
    /// once.
    #[trial]
    fn an_answer_reaches_its_asker_and_a_forgotten_alert_never_shows() {
        let mut alerts = Alerts::new(true, true);
        let (forgotten, asked) = (alerts.ask(alert()).expect("native"), alerts.ask(alert()).expect("native"));
        alerts.forget(forgotten);
        assert_eq!(alerts.next_to_show().map(|(id, _)| id), Some(asked), "a forgotten alert never shows");
        assert!(alerts.next_to_show().is_none(), "the queue holds no other");
        alerts.answered(asked, AlertAnswer::Button(1));
        assert_eq!(alerts.take(asked), Some(AlertAnswer::Button(1)), "the asker takes the answer");
        assert_eq!(alerts.take(asked), None, "once");
    }

    /// A sheet lays the save question out as macOS does, the default first and then Cancel, and each place on the sheet
    /// leads back to its own button.
    #[trial]
    fn a_sheet_puts_the_default_first_and_cancel_next() {
        let buttons = vec![
            AlertButton::new("Don't Save", AlertRole::Other),
            AlertButton::new("Cancel", AlertRole::Cancel),
            AlertButton::new("Save", AlertRole::Default),
        ];
        let question = NativeAlert::new("Save the changes?", "", buttons);
        let order = sheet_order(&question);
        let labels: Vec<&str> = order.iter().map(|&at| question.buttons[at].label.as_str()).collect();
        assert_eq!(labels, ["Save", "Cancel", "Don't Save"]);
        let mut back = order.clone();
        back.sort_unstable();
        assert_eq!(back, [0, 1, 2], "every button is on the sheet once");
    }

    /// A sheet answers the button pressed, by its place in the alert, and `Unavailable` for a sheet ended without one (by
    /// the app, or by AppKit), so a prompt still waiting draws itself instead of waiting for ever.
    #[trial]
    fn a_sheet_answers_its_buttons_and_nothing_else() {
        // AppKit's response for the first button (`NSAlertFirstButtonReturn`), and for a sheet ended otherwise
        // (`NSModalResponseStop`, `NSModalResponseAbort`).
        const FIRST: isize = 1000;
        let question = NativeAlert::new("Save the changes?", "", save_buttons());
        let order = sheet_order(&question);
        for (response, &at) in (FIRST..).zip(&order) {
            assert_eq!(sheet_answer(&order, response, FIRST), AlertAnswer::Button(at), "the button at {response}");
        }
        let past = (FIRST..).nth(order.len()).expect("a response past the buttons");
        for response in [-1000, -1001, FIRST - 1, past, isize::MIN, isize::MAX] {
            assert_eq!(sheet_answer(&order, response, FIRST), AlertAnswer::Unavailable, "a sheet ended with {response}");
        }
    }

    /// A button takes one key: Return for the sheet's default and Escape for Cancel win over a command letter, which
    /// only another button takes (Cmd+D for Don't Save).
    #[trial]
    fn a_role_key_wins_over_a_command_letter() {
        let lettered = |label: &str, role: AlertRole, letter: char| AlertButton::new(label, role).command_key(letter);
        assert_eq!(sheet_key(&lettered("Save", AlertRole::Default, 's'), true), SheetKey::Return);
        assert_eq!(sheet_key(&lettered("Cancel", AlertRole::Cancel, 'c'), false), SheetKey::Escape);
        assert_eq!(sheet_key(&lettered("Don't Save", AlertRole::Other, 'd'), false), SheetKey::Command('d'));
        assert_eq!(sheet_key(&AlertButton::new("Save", AlertRole::Default), true), SheetKey::Return);
        assert_eq!(sheet_key(&AlertButton::new("Cancel", AlertRole::Cancel), false), SheetKey::Escape);
        assert_eq!(sheet_key(&AlertButton::new("Later", AlertRole::Other), false), SheetKey::Own);
    }

    fn save_buttons() -> Vec<AlertButton> {
        vec![
            AlertButton::new("Don't Save", AlertRole::Other),
            AlertButton::new("Cancel", AlertRole::Cancel),
            AlertButton::new("Save", AlertRole::Default),
        ]
    }

    /// The save question goes to a box with Save on the default button, Don't Save as the extra one and Cancel on
    /// Cancel, and each of the box's answers comes back as its own button; one the box cannot carry stays the
    /// prompt's.
    #[trial]
    fn the_save_question_round_trips_through_a_message_box() {
        let buttons = vec![
            AlertButton::new("Don't Save", AlertRole::Other),
            AlertButton::new("Cancel", AlertRole::Cancel),
            AlertButton::new("Save", AlertRole::Default),
        ];
        let question = NativeAlert::new("Save the changes?", "", buttons).title("Unsaved changes");
        let message = message_for(&question).expect("a box carries the save question");
        assert_eq!(message.buttons, MessageButtons::YesNoCancelCustom("Save".into(), "Don't Save".into(), "Cancel".into()));
        let pressed = |label: &str| answer_for(&question, &Answer::Message(MessageResult::Custom(label.into())));
        for (at, button) in question.buttons.iter().enumerate() {
            assert_eq!(pressed(&button.label), AlertAnswer::Button(at), "{}", button.label);
        }
        assert_eq!(answer_for(&question, &Answer::Unavailable("no zenity".into())), AlertAnswer::Unavailable);
        let two_defaults = NativeAlert::new("?", "", vec![AlertButton::new("A", AlertRole::Default), AlertButton::new("B", AlertRole::Default)]);
        assert!(message_for(&two_defaults).is_none(), "a box has one default button");
    }
}
