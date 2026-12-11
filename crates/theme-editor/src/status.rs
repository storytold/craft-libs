//! What the status bar shows of the open theme: its base, the changes since saved and the contrast issues.

use crate::changes::{ChangesSubject, changes};
use crate::session::SessionKey;
use crate::subject::{ThemeSubject, ThemeWorkspace, mode_views};
use craft_theme::{AppId, Appearance, ColorToken, Mode, Variants, explain_sized};
use craft_ui::contract::MemoProps;
use egui::{Context, Id};
use std::sync::Arc;

/// The counts and codes the status bar shows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatusSummary {
    /// The id of the theme this one is based on.
    pub base: Option<String>,
    /// The changes of the draft against the saved theme.
    pub changes: usize,
    /// The contrast pairs below their minimum in any mode of the shown contrast, each counted once.
    pub issues: usize,
    /// The app the editor is scoped to; `None` for all apps.
    pub app: Option<AppId>,
    /// The mode shown.
    pub mode: Mode,
}

/// The tracked values the summary reads: a view keyed on it reruns exactly when one of them changes.
#[derive(Clone, Copy, MemoProps)]
pub struct ThemeStatus<'a> {
    subject: ThemeSubject<'a>,
    changes: ChangesSubject<'a>,
}

impl ThemeWorkspace {
    /// The status of the document `document` in `appearance`; `None` without a session.
    pub fn status<'a>(&'a self, document: impl Into<SessionKey>, appearance: Appearance) -> Option<ThemeStatus<'a>> {
        let session = self.sessions.get(document.into())?;
        let mut subject = ThemeSubject::new(session.draft(), appearance, &self.sizes);
        if let Some(app) = &*self.app {
            subject = subject.app(app);
        }
        Some(ThemeStatus { subject, changes: ChangesSubject { draft: session.draft(), saved: session.saved() } })
    }
}

impl ThemeStatus<'_> {
    /// The summary, from the diff and the explanation the panels share.
    pub fn summary(&self, ctx: &Context) -> StatusSummary {
        StatusSummary {
            base: self.subject.theme().based_on.as_ref().map(|base| base.id.to_string()),
            changes: changes(ctx, &self.changes).len(),
            issues: craft_theme::report::issue_groups(&crate::subject::explained_modes(&mode_views(ctx, &self.subject))).len(),
            app: self.subject.app.cloned(),
            mode: self.subject.appearance.mode,
        }
    }
}

impl ThemeStatus<'_> {
    /// The roles whose colour in the shown contrast and scope differs between the saved theme and the draft, in any mode
    /// the draft has: the places Highlight Changes outlines. Derived once per pair of values.
    pub fn changed_roles(&self, ctx: &Context) -> Arc<Vec<ColorToken>> {
        craft_ui::runtime::derived::derived(ctx, Id::NULL.with("craft-theme-editor.changed-roles"), self, || {
            let (saved, draft) = (&**self.changes.saved, self.subject.theme());
            let modes: &[Mode] = match draft.variants {
                Variants::Both => &[Mode::Light, Mode::Dark],
                Variants::LightOnly => &[Mode::Light],
                Variants::DarkOnly => &[Mode::Dark],
            };
            let mut changed = Vec::new();
            for &mode in modes {
                let appearance = Appearance { mode, ..self.subject.appearance };
                let before = explain_sized(saved, appearance, self.subject.app, self.subject.sizes);
                let after = explain_sized(draft, appearance, self.subject.app, self.subject.sizes);
                for role in ColorToken::ALL {
                    if before.resolved.tokens.color(*role) != after.resolved.tokens.color(*role) && !changed.contains(role) {
                        changed.push(*role);
                    }
                }
            }
            changed
        })
    }
}
