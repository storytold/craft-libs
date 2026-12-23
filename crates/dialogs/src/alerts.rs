//! Native alerts: the platform's own alert for the framework's prompts, where the service can show one (on Linux and
//! the BSDs, zenity's message box, a dialog of an X11 app window). A prompt asks through `Files::alert` and polls `Files::take_alert` every pass while
//! it waits. The panels queue one alert at a time as a message box, behind any dialog already asked for, and close an
//! open one whose asker stopped polling (the prompt was answered or closed from outside, by automation).

use crate::{Answer, Message, MessageButtons, MessageLevel, MessageResult};
use craft_host::{AlertAnswer, AlertId, AlertRole, NativeAlert};
use std::collections::{HashMap, HashSet, VecDeque};

/// How many pumps an alert stays wanted after its asker last polled: a prompt polls every pass, so a few pumps
/// without a poll mean nobody waits for the answer.
pub(super) const UNASKED_PUMPS: u64 = 3;

/// The alerts asked for, shared by the service and the panels.
#[derive(Default)]
pub(crate) struct Alerts {
    /// Whether the service shows native alerts: on Linux and the BSDs with zenity installed, unless the panels are
    /// scripted.
    pub(crate) native: bool,
    /// The session is an X11 one ([`x11_session`]), read once when the service is made.
    pub(crate) x11_session: bool,
    /// The panels were last pumped with no app window the box could be a dialog of: a Wayland one, or none.
    unowned: bool,
    /// Alerts the service closed: their answers no longer count.
    closed: HashSet<AlertId>,
    next: u64,
    queued: VecDeque<(AlertId, NativeAlert)>,
    answers: HashMap<AlertId, AlertAnswer>,
    /// The pump at which each pending alert's asker last polled.
    asked: HashMap<AlertId, u64>,
    pumps: u64,
}

impl Alerts {
    /// No alerts yet; `native` says whether the service shows them, `x11_session` whether the session is an X11 one.
    pub(crate) fn new(native: bool, x11_session: bool) -> Self {
        Alerts { native, x11_session, ..Alerts::default() }
    }

    /// `native` says whether the service has a backend; the session and window decide whether it can show here.
    fn shows_box(&self) -> bool {
        route(self.x11_session, self.unowned) == Route::X11Box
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
        if let Some(at) = self.asked.get_mut(&id) {
            *at = self.pumps;
        }
        self.answers.remove(&id)
    }

    /// Drops `id`: a queued alert never shows, and an open one closes.
    pub(crate) fn forget(&mut self, id: AlertId) {
        self.queued.retain(|(queued, _)| *queued != id);
        self.answers.remove(&id);
        self.asked.remove(&id);
    }

    /// Settle queued alerts even while another dialog holds the slot. Otherwise a late poll could revive an
    /// expired request before it reaches the front. Returns whether an asker has an answer to collect.
    pub(crate) fn pump(&mut self, unowned: bool) -> bool {
        self.pumps += 1;
        self.unowned = unowned;
        let mut queued = std::mem::take(&mut self.queued);
        let before = queued.len();
        queued.retain(|(id, _)| {
            if self.shows_box() && !self.abandoned(*id) {
                return true;
            }
            self.answered(*id, AlertAnswer::Unavailable);
            false
        });
        self.queued = queued;
        self.queued.len() < before
    }

    /// The next alert to show: the oldest one still wanted.
    pub(crate) fn next_to_show(&mut self) -> Option<(AlertId, NativeAlert)> {
        self.queued.pop_front()
    }

    /// Keeps `answer` for the asker of `id`, unless nobody waits for it any more. The answer of an alert the service
    /// closed, or gave up on because its asker stopped polling, is `Unavailable`: a Don't Save that raced the close never
    /// reaches a prompt, even one that asks again.
    pub(crate) fn answered(&mut self, id: AlertId, answer: AlertAnswer) {
        let given_up = self.closed.remove(&id) || self.abandoned(id);
        if self.asked.remove(&id).is_some() {
            self.answers.insert(id, if given_up { AlertAnswer::Unavailable } else { answer });
        }
    }

    /// Notes that the service is closing the open alert `id`.
    pub(crate) fn closing(&mut self, id: AlertId) {
        self.closed.insert(id);
    }

    /// A forgotten alert has no poll record. An unpolled one expires whether queued or already open.
    pub(crate) fn abandoned(&self, id: AlertId) -> bool {
        self.asked.get(&id).is_none_or(|at| self.pumps.saturating_sub(*at) > UNASKED_PUMPS)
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

/// The Wayland rule, kept here alone: a prompt shows as zenity's box only in an X11 session with an X11 app window (it
/// isn't `unowned`), where the crate can make the box a dialog of the window. In a Wayland session the prompts stay
/// in the window, XWayland windows included: zenity opens on Wayland there, and zenity can't be given another
/// program's window as its parent (in a GNOME session the box opened at the screen's centre and fell behind the app
/// window at a click). A route for Wayland changes this function.
pub(crate) fn route(x11_session: bool, unowned: bool) -> Route {
    if x11_session && !unowned { Route::X11Box } else { Route::InWindow }
}

/// Whether the session is an X11 one, from the environment `var` reads (the process's, in the app): `DISPLAY` set, and
/// neither `WAYLAND_DISPLAY` nor `WAYLAND_SOCKET`. An empty value counts as unset, as the toolkits read it.
pub(crate) fn x11_session(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    let set = |name: &str| var(name).is_some_and(|value| !value.is_empty());
    set("DISPLAY") && !set("WAYLAND_DISPLAY") && !set("WAYLAND_SOCKET")
}

/// The message box `alert` shows as: the default button on OK (or Yes), the Cancel button on Cancel, and one other
/// button as the extra one. `None` when a message box cannot carry it: no default button (Return in a box always gives
/// one of its answers), no Cancel button beside other buttons, more than one of a kind, more than three buttons, or
/// labels a box cannot tell apart.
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
        ([only], [], []) => MessageButtons::OkCustom(only.clone()),
        ([ok], [cancel], []) => MessageButtons::OkCancelCustom(ok.clone(), cancel.clone()),
        ([yes], [cancel], [no]) => MessageButtons::YesNoCancelCustom(yes.clone(), no.clone(), cancel.clone()),
        _ => return None,
    };
    let description = [alert.message.trim(), alert.informative.trim()].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n");
    Some(Message { level: MessageLevel::Info, title: alert.title.clone(), description, buttons })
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

    /// The Wayland rule: zenity's box only in an X11 session, with an X11 app window. A Wayland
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
        assert_eq!(route(true, true), Route::InWindow, "a Wayland window, or none");
        assert!(Alerts::new(true, false).ask(alert()).is_none(), "in a Wayland session an alert is refused when asked");
    }

    /// An alert whose asker stops polling is closed a few pumps later, so a prompt answered from outside (by
    /// automation) does not leave its box on screen; one that is polled stays.
    #[trial]
    fn an_alert_nobody_polls_is_closed() {
        let mut alerts = Alerts::new(true, true);
        let (polled, left) = (alerts.ask(alert()).expect("native"), alerts.ask(alert()).expect("native"));
        for _ in 0..=UNASKED_PUMPS + 1 {
            alerts.pump(false);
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
        let no_default =
            NativeAlert::new("?", "", vec![AlertButton::new("Revert", AlertRole::Destructive), AlertButton::new("Cancel", AlertRole::Cancel)]);
        assert!(message_for(&no_default).is_none(), "Return in a box always answers, so a question that Enter must not answer has none");
        let notice = |role| message_for(&NativeAlert::new("Restart to apply it.", "", vec![AlertButton::new("Restart", role)])).is_some();
        let one_button = [AlertRole::Default, AlertRole::Cancel, AlertRole::Other].map(notice);
        assert_eq!(one_button, [true, false, false], "nor has a notice whose one button Enter must not press");
    }
}
