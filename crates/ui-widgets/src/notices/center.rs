//! `NoticeCenter` (20.3): posts the app's notices (saved, exported, couldn't open) to the toast queue of
//! `runtime::toast`, which `ToastStack` shows, and reports how each one ended.

use crate::contract::{NoValue, Outcome, Politeness};
use crate::runtime::env::{Label, WindowKey, WordSet};
use crate::runtime::memory::{SaveKey, saved_value, set_saved_value, unique, with_session};
use crate::runtime::toast::{self, Toast, ToastAction, ToastEnd, ToastId, ToastKind};
use crate::runtime::words::CommonWords;
use craft_theme::variant::Tone;
use egui::{Context, Response, Ui};
use std::sync::{Arc, Mutex};

/// The id of the "Don't Show Again" word, which the toast card resolves in the viewport's language.
const DONT_SHOW_AGAIN: &str = "common.dontShowAgain";

/// Posted notices the center still waits to hear the end of; the oldest go first.
const TRACKED: usize = 32;

/// One notice, already translated and filled in.
#[derive(Clone, Debug, PartialEq, crate::contract::Props)]
#[non_exhaustive]
pub struct PostedNotice {
    /// The title line.
    #[prop(into)]
    title: String,
    /// The lines under the title, shown as bullet lines.
    #[prop(into)]
    lines: Vec<String>,
    /// The tone the notice reads in; a failure is announced at once.
    #[prop]
    tone: Tone,
    /// A preference key. A notice whose key the user has silenced is not posted.
    #[prop(into)]
    dismiss_key: Option<String>,
    /// Stays until dismissed, whatever the center's timeout (an error the user must read).
    #[prop(flag)]
    sticky: bool,
    /// Seconds the notice shows before it hides by itself, in place of the center's timeout; `None` takes the
    /// center's own. A sticky notice ignores it.
    timeout: Option<f32>,
    /// How far the job has got, between 0 and 1: the card shows a progress bar and the percentage.
    #[prop(quantity = "fraction done")]
    progress: Option<f32>,
    /// The notice's own action; activating it ends the notice as `NoticeEnd::Action`.
    #[prop(into)]
    action: Option<Label>,
    /// The message under the title: a title and a message on one card.
    #[prop(into)]
    message: Option<String>,
    /// The script name of the toast card; its action and close are parts of it.
    #[prop(into)]
    automation_key: Option<std::sync::Arc<str>>,
    /// The part name of the notice's own action under the card's key.
    #[prop]
    action_key: &'static str,
    /// What the notice is for: a passing message, or a decision drawn as a card with button actions and a Close.
    #[prop]
    kind: ToastKind,
}

impl PostedNotice {
    /// A notice titled `title` in the neutral tone.
    pub fn new(title: impl Into<String>) -> Self {
        PostedNotice {
            title: title.into(),
            lines: Vec::new(),
            tone: Tone::Neutral,
            dismiss_key: None,
            sticky: false,
            timeout: None,
            progress: None,
            action: None,
            message: None,
            automation_key: None,
            action_key: "action",
            kind: ToastKind::Passing,
        }
    }

<<<<<<< HEAD
    /// Hides the notice after `seconds` in place of the center's timeout, as a plain notice and an error last
    /// differently long; `None` takes the center's. A sticky notice stays whatever this says.
    #[must_use]
    pub fn timeout(mut self, seconds: Option<f32>) -> Self {
        self.timeout = seconds;
=======
    /// The notice asks the user to decide (a fallback mode with a way back): it shows as a floating card with its
    /// action and a Close as buttons, not as a passing toast.
    #[must_use]
    pub fn card(mut self) -> Self {
        self.kind = ToastKind::Decision;
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        self
    }
}

/// Why a posted notice left the screen, for the app to act on.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoticeEnd {
    /// The user closed the notice.
    Closed(ToastId),
    /// The timeout passed.
    Expired(ToastId),
    /// The window's card limit removed the notice to make room for a newer one.
    Dropped(ToastId),
    /// The notice's own action ([`PostedNotice::action`]) was activated.
    Action(ToastId),
    /// "Don't Show Again": the center saves `key` as silenced and reports it to the app.
    #[non_exhaustive]
    Silenced {
        /// The notice.
        id: ToastId,
        /// The notice's dismiss key.
        key: String,
    },
}

/// The id `NoticeCenter::enqueue` gives a queued notice; `NoticeCenterOutput::delivered` names it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoticeId(u64);

/// What `NoticeCenter::show` reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct NoticeCenterOutput {
    /// The pattern's response; it paints nothing.
    pub response: Response,
    /// The notices that ended since the last pass.
    pub ends: Vec<NoticeEnd>,
    /// The queued notices that produced a toast this pass, each with its toast id; a notice silenced by its dismiss
    /// key is not listed.
    pub delivered: Vec<(NoticeId, ToastId)>,
}

impl Outcome for NoticeCenterOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A notice the center posted and has not heard the end of.
#[derive(Clone)]
struct Tracked {
    id: ToastId,
    /// The notice's dismiss key: its card then ends with a "Don't Show Again" action.
    key: Option<String>,
    /// The notice has its own action, the card's first.
    action: bool,
}

impl Tracked {
    /// What the app hears of the card's `end`. The card's actions are the notice's own action, if any, then "Don't
    /// Show Again", if it has a dismiss key.
    fn end(&self, end: ToastEnd) -> NoticeEnd {
        let id = self.id;
        match (end, &self.key) {
            (ToastEnd::Action(0), _) if self.action => NoticeEnd::Action(id),
            (ToastEnd::Action(_), Some(key)) => NoticeEnd::Silenced { id, key: key.clone() },
            (ToastEnd::Action(_) | ToastEnd::Dismissed, _) => NoticeEnd::Closed(id),
            (ToastEnd::Expired, _) => NoticeEnd::Expired(id),
            (ToastEnd::Dropped, _) => NoticeEnd::Dropped(id),
        }
    }
}

/// The notices the center posted that have not ended.
#[derive(Clone, Default)]
struct Posted(Vec<Tracked>);

fn posted_slot() -> egui::Id {
    unique("craft_ui.notice_center")
}

#[derive(Debug, Default)]
struct Delivery {
    /// The queued notices in posting order, each under the id `enqueue` returned for it.
    notices: Vec<(NoticeId, PostedNotice)>,
    /// The id the next queued notice gets; shared by every sender clone, so ids stay unique across threads.
    next_id: u64,
    wake: Option<craft_host::Wake>,
}

/// Sender clones share ownership so background jobs deliver to the center the window shows.
#[derive(Clone, Debug, Default)]
struct Pending(Arc<Mutex<Delivery>>);

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The app's way to post notices to a window. Context-free posts wait in its shared sender until `show` can read
/// the user's silenced keys. The delivered cards, timers, hover pause and announcements belong to the toast service.
/// So does the cap of `toast::MAX_CARDS` cards: a new notice
/// always shows, and makes room by dropping the oldest earlier card that would leave by itself (no action, a timeout),
/// else the oldest without progress; a progress notice is never dropped. `show` reports a dropped notice as
/// `NoticeEnd::Dropped`. A body posts to its shell's window (`BodyCx::shell`). A notice's own action comes first on its
/// card and a dismiss key's "Don't Show Again" last; `show` reports how posted notices ended.
#[derive(Clone, Debug, PartialEq, crate::contract::Pattern, crate::contract::Props)]
pub struct NoticeCenter {
    /// The window whose toasts show the notices.
    #[prop]
    window: WindowKey,
    /// Seconds before a notice hides, from the app's notification duration.
    #[prop(quantity = "seconds")]
    timeout: Option<f32>,
    pending: Pending,
}

impl Default for NoticeCenter {
    fn default() -> Self {
        NoticeCenter::new()
    }
}

impl NoticeCenter {
    /// Saved dismiss keys shared by notice centers in the installed host's preferences.
    pub const SILENCED: SaveKey = SaveKey::new("craft_ui.notices.silenced");

    /// A center for the app's first window whose notices hide after the toast service's default time.
    pub fn new() -> Self {
        NoticeCenter { window: WindowKey::main(), timeout: Some(toast::TIMEOUT), pending: Pending::default() }
    }

    /// Wakes the event loop after a context-free post; sender clones share the callback.
    pub fn wake(self, wake: craft_host::Wake) -> Self {
        self.pending.0.lock().unwrap_or_else(|error| error.into_inner()).wake = Some(wake);
        self
    }

    /// Queues a notice from any thread for delivery at `show`, using the silenced keys current at delivery, and
    /// returns the id under which `show` reports its toast.
    pub fn enqueue(&self, notice: PostedNotice) -> NoticeId {
        let (id, wake) = {
            let mut pending = self.pending.0.lock().unwrap_or_else(|error| error.into_inner());
            let id = NoticeId(pending.next_id);
            pending.next_id = pending.next_id.wrapping_add(1);
            pending.notices.push((id, notice));
            (id, pending.wake.clone())
        };
        if let Some(wake) = wake {
            wake.wake();
        }
        id
    }

    /// Posts `notice` to the center's window in the running viewport; `None` when its dismiss key is saved as
    /// silenced or is in the additional `silenced` keys, and in a measuring run, which posts and tracks nothing.
    /// A notice with progress has no timer.
    pub fn post(&self, ctx: &Context, notice: &PostedNotice, silenced: &[String]) -> Option<ToastId> {
        let mut keys = saved_value::<Vec<String>>(ctx, &Self::SILENCED);
        keys.extend_from_slice(silenced);
        self.deliver(ctx, notice, &keys)
    }

    fn deliver(&self, ctx: &Context, notice: &PostedNotice, silenced: &[String]) -> Option<ToastId> {
        if notice.dismiss_key.as_ref().is_some_and(|key| silenced.contains(key)) {
            return None;
        }
        if !crate::runtime::measure::effect(ctx, "notices::post") {
            return None;
        }
        let politeness = if notice.tone == Tone::Bad { Politeness::Assertive } else { Politeness::Polite };
        let timeout = if notice.sticky { None } else { notice.timeout.or(self.timeout) };
        let message = notice.message.clone().map_or(Label::Empty, Label::from);
        let mut card = Toast::new(message).title(notice.title.clone()).lines(notice.lines.clone());
        card = card.tone(notice.tone).timeout(timeout).politeness(politeness).kind(notice.kind);
        if let Some(fraction) = notice.progress {
            card = card.progress(fraction);
        }
        if let Some(key) = &notice.automation_key {
            card = card.automation_key(key.clone());
        }
        if let Some(action) = &notice.action {
            card = card.action(ToastAction::new(action.clone()).part(notice.action_key));
        }
        if notice.dismiss_key.is_some() {
            card = card.action(ToastAction::new(dont_show_again()));
        }
        let id = toast::post(ctx, &self.window, card);
        with_session(ctx, posted_slot(), |posted: &mut Posted| {
            posted.0.push(Tracked { id, key: notice.dismiss_key.clone(), action: notice.action.is_some() });
            if posted.0.len() > TRACKED {
                posted.0.remove(0);
            }
        });
        Some(id)
    }

    /// Keeps notice `id` until it is closed, whatever the timeout (an error the user must read).
    pub fn keep(&self, ctx: &Context, id: ToastId) {
        toast::keep(ctx, id);
    }

    /// Sets how far the job of notice `id` has got, `fraction` between 0 and 1, and its message; the center keeps
    /// tracking the id.
    pub fn set_progress(&self, ctx: &Context, id: ToastId, fraction: f32, message: Option<Label>) {
        toast::set_progress(ctx, id, fraction, message);
    }

    /// Removes a notice the app no longer needs (the job it reported on was cancelled).
    pub fn remove(&self, ctx: &Context, id: ToastId) {
        toast::dismiss(ctx, id);
    }

    /// Collects ended notices, saves silenced keys and delivers queued posts under the current policy.
    /// Measuring runs leave the queue intact. A second layout pass takes only posts queued since the first pass;
    /// it neither replays delivered posts nor repeats the first pass's toast actions.
    pub fn show(self, ui: &mut Ui) -> NoticeCenterOutput {
        let ctx = ui.ctx().clone();
        let mut ends = Vec::new();
        if !crate::runtime::measure::effect(&ctx, "notices::show") {
            return NoticeCenterOutput { response: ui.response(), ends, delivered: Vec::new() };
        }
        with_session(&ctx, posted_slot(), |posted: &mut Posted| {
            posted.0.retain(|tracked| {
                let Some(end) = toast::end(&ctx, tracked.id) else { return true };
                ends.push(tracked.end(end));
                false
            });
        });
        let mut silenced = saved_value::<Vec<String>>(&ctx, &Self::SILENCED);
        let mut edited = false;
        for end in &ends {
            if let NoticeEnd::Silenced { key, .. } = end
                && !silenced.contains(key)
            {
                silenced.push(key.clone());
                edited = true;
            }
        }
        if edited {
            set_saved_value(&ctx, &Self::SILENCED, silenced.clone());
        }
        let notices = {
            let mut pending = self.pending.0.lock().unwrap_or_else(|error| error.into_inner());
            std::mem::take(&mut pending.notices)
        };
        // The queue is taken in this pass, so a second pass of the frame lists only notices queued since.
        let delivered = notices.into_iter().filter_map(|(id, notice)| self.deliver(&ctx, &notice, &silenced).map(|toast| (id, toast))).collect();
        NoticeCenterOutput { response: ui.response(), ends, delivered }
    }
}

/// The "Don't Show Again" action's label: the word of `common.dontShowAgain`.
fn dont_show_again() -> Label {
    CommonWords::word(DONT_SHOW_AGAIN).map_or(Label::Empty, Label::Word)
}
