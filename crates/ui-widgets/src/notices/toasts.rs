//! The toast stack: draws the toast queue's cards as `Notice`s, a passing toast in `NoticeLayout::Toast` and a decision
//! in `NoticeLayout::Card`.

use crate::contract::toast::{CardOutcome, ToastHost};
use crate::contract::{Props as _, Show as _};
use crate::display::{Progress, Shade, Text};
use crate::notices::{Notice, NoticeAction, NoticeLayout};
use crate::runtime::env::{Env, Label, WindowKey, WordSet as _};
use crate::runtime::toast::{ToastEnd, ToastKind};
use crate::runtime::words::CommonWords;
use crate::style::TypeRole;
use egui::{Align2, Rect, Ui};

/// The id of the Close word that ends a decision card.
const CLOSE: &str = "common.close";

/// The cards of a window's toast queue. Whoever owns the window root calls `show` once per pass. A card with progress
/// shows a progress bar named by its title (else its message) and the percentage under its text, before its actions.
#[derive(Clone, Copy, Debug, Default, crate::contract::Pattern)]
pub struct ToastStack;

impl ToastStack {
    /// Shows every queued toast of `window` at the end-bottom corner of `body`, a rect of `ui`'s layer, through the
    /// toast host.
    pub fn show(ui: &Ui, window: &WindowKey, body: Rect) {
        Self::show_at(ui, window, body, None);
    }

    /// Shows the queue at a bottom alignment of the body, or its locale's trailing bottom corner when `None`.
    pub fn show_at(ui: &Ui, window: &WindowKey, body: Rect, alignment: Option<Align2>) {
        ToastHost::show_at(ui, window, body, alignment, &mut |ui, toast, salt| {
            // A passing toast is the inverse card with a close glyph; a decision is a floating card whose actions end
            // with a Close button, all buttons.
            let decision = toast.kind == ToastKind::Decision;
            let layout = if decision { NoticeLayout::Card } else { NoticeLayout::Toast };
            let mut notice = Notice::new(toast.tone, toast.message.clone()).layout(layout).lines(toast.lines.clone()).id_salt(salt);
            notice = if decision { notice.button_actions() } else { notice.dismiss() };
            if let Some(title) = &toast.title {
                notice = notice.title(title.clone());
            }
            if let Some(fraction) = toast.progress {
                // The bar and the percentage read as `StatusProgress` shows a task's progress.
                let name = toast.title.clone().unwrap_or_else(|| toast.message.clone());
                let percent = Env::of(ui).format().percent(f64::from(Progress::clamped(fraction)), 0);
                notice = notice
                    .content(Progress::new(fraction).label(name), |_| {})
                    .content(Text::new(percent).role(TypeRole::Mono).shade(Shade::Muted), |_| {});
            }
            if let Some(key) = &toast.automation_key {
                notice = notice.automation_key(key.clone());
            }
            for action in &toast.actions {
                let mut shown = NoticeAction::new(action.label.clone());
                if let Some(part) = action.part {
                    shown = shown.part(part);
                }
                notice = notice.action(shown);
            }
            let close = decision.then_some(toast.actions.len());
            if decision {
                let word = CommonWords::word(CLOSE).map_or(Label::Empty, Label::Word);
                notice = notice.action(NoticeAction::new(word).part("close"));
            }
            let out = notice.over_the_window().show(ui);
            let end = match (out.action, out.dismissed) {
                (Some(taken), _) if Some(taken) == close => Some(ToastEnd::Dismissed),
                (Some(taken), _) => Some(ToastEnd::Action(taken)),
                (None, true) => Some(ToastEnd::Dismissed),
                (None, false) => None,
            };
            CardOutcome::new(out.response.contains_pointer(), end)
        });
    }
}
