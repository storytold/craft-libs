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
    /// The app window can't own a box: a Wayland window, which no protocol lets another program's window name as its
    /// parent. The prompts then stay in the window (set at each pump, from the parent).
    pub(crate) in_window: bool,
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
    /// No alerts yet; `native` says whether the service shows them.
    pub(crate) fn new(native: bool) -> Self {
        Alerts { native, ..Alerts::default() }
    }

    /// Queues `alert` and returns its ticket, or `None` where the service shows no native alerts, the app window can't
    /// own the box, or a message box cannot carry this one.
    pub(crate) fn ask(&mut self, alert: NativeAlert) -> Option<AlertId> {
        if !self.native || self.in_window || message_for(&alert).is_none() {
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

    /// Keeps `answer` for the asker of `id`, unless nobody waits for it any more.
    pub(crate) fn answered(&mut self, id: AlertId, answer: AlertAnswer) {
        self.forgotten.remove(&id);
        if self.asked.contains_key(&id) {
            self.answers.insert(id, answer);
        }
    }

    /// Whether the open alert `id` should close: it was forgotten, or its asker stopped polling.
    pub(crate) fn abandoned(&self, id: AlertId) -> bool {
        self.forgotten.contains(&id) || self.asked.get(&id).is_none_or(|at| self.pumps.saturating_sub(*at) > UNASKED_PUMPS)
    }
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

    /// An alert whose asker stops polling is closed a few pumps later, so a prompt answered from outside (by
    /// automation) does not leave its box on screen; one that is polled stays.
    #[trial]
    fn an_alert_nobody_polls_is_closed() {
        let mut alerts = Alerts::new(true);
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
        let mut alerts = Alerts::new(true);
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
    }
}
