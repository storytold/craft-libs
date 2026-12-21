//! The toast stack: draws the toast queue's cards as `Notice`s, a passing toast in `NoticeLayout::Toast` and a decision
//! in `NoticeLayout::Card`.

use crate::contract::toast::{CardOutcome, ToastHost};
use crate::contract::{Props as _, Show as _};
use crate::display::{Progress, Shade, Text};
use crate::notices::{Notice, NoticeAction, NoticeIcon, NoticeLayout};
use crate::runtime::env::{Env, Label, WindowKey, WordSet as _};
use crate::runtime::toast::{ToastEnd, ToastKind};
use crate::runtime::words::CommonWords;
use crate::style::TypeRole;
use egui::{Align2, Rect, Ui};

/// How the stack draws a passing toast. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum PassingToast {
    /// The inverse card with a close glyph.
    #[default]
    Inverse,
    /// A small card in the panel's colours, edged in its tone, its text alone, a step in from the corner. It leaves by
    /// its timeout; a toast with none, or with progress, keeps the close glyph.
    Compact,
}

/// What a notice card is drawn for, which the stack sets for a compact toast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
pub(crate) enum CardFit {
    /// A card among other content.
    #[default]
    Regular,
    /// A compact toast: rounder, closer above and below its text than beside it, an accent edge in the accent itself.
    Toast,
}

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
        let compact = Env::of(ui).view().get::<PassingToast>() == PassingToast::Compact;
        let body = if compact {
            let space = &Env::of(ui).tokens.space;
            let inner = body.shrink2(egui::vec2(space.pad.regular, 0.0));
            inner.with_max_y(body.max.y - space.gap.section)
        } else {
            body
        };
        ToastHost::show_at(ui, window, body, alignment, &mut |ui, toast, salt| {
            // A passing toast is the inverse card with a close glyph; a decision is a floating card whose actions end
            // with a Close button, all buttons.
            let decision = toast.kind == ToastKind::Decision;
            let compact = compact && !decision;
            let passes = toast.timeout.is_some() && toast.progress.is_none();
            let layout = if decision || compact { NoticeLayout::Card } else { NoticeLayout::Toast };
            // A compact toast is its text alone: the title reads as the message where there is no other
            let (title, message) = match (&toast.title, compact && toast.message.as_str().is_empty()) {
                (Some(title), true) => (None, title.clone()),
                (title, _) => (title.clone(), toast.message.clone()),
            };
            let mut notice = Notice::new(toast.tone, message).layout(layout).lines(toast.lines.clone()).id_salt(salt);
            notice = match (decision, compact && passes) {
                (true, _) => notice.button_actions(),
                (false, true) => notice,
                (false, false) => notice.dismiss(),
            };
            if compact {
                notice = notice.icon(NoticeIcon::None);
            }
            if let Some(title) = title {
                notice = notice.title(title);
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
            let out = if compact {
                crate::runtime::env::with_env(
                    ui,
                    |overrides| {
                        // A step larger than the panels it stands over
                        overrides.text_size = Some(craft_theme::TextSize::Medium);
                        overrides.values.set(CardFit::Toast);
                    },
                    |ui| notice.show(ui),
                )
            } else {
                notice.show(ui)
            };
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
