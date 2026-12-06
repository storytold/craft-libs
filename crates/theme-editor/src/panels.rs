//! The theme panels as memoized views over a [`ThemeWorkspace`]: each reads the subject (the open session's draft, the
//! appearance, the app and the app layer) and the pick, and runs only when one of them changes. They share one
//! explanation per subject ([`explained`]). The App sizes panel sends the layer it edited out; the host applies it,
//! with whatever else follows the app layer.

use crate::editing::{EditLayer, ReadOnly, Refusal};
use crate::detail::Editing;
use crate::session::SessionEdit;
use crate::subject::{Pick, ThemeSubject, ThemeWorkspace, explained};
use crate::{AppLayerEditor, Problems, TokenBrowser, TokenDetail};
use craft_theme::{AppId, AppSizes, Appearance, ThemeDef, ThemeId};
use std::sync::Arc;
use craft_ui::contract::{Bind, MemoProps, MemoView, Outbox, Tracked, bind_tracked};
use egui::Ui;

/// One of the theme panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThemePanel {
    /// The token browser.
    Tokens,
    /// The picked row's facts.
    Detail,
    /// The contrast problems.
    Problems,
    /// The app layer editor.
    AppSizes,
}

/// The theme panels of one pass: the workspace they read and edit, the theme whose session they show, the appearance
/// and the app.
pub struct ThemePanels<'a> {
    workspace: &'a mut ThemeWorkspace,
    theme: &'a ThemeId,
    appearance: Appearance,
    app: Option<&'a AppId>,
    /// The layers the App sizes panel sent in this pass.
    sizes: Vec<AppSizes>,
}

impl<'a> ThemePanels<'a> {
    /// The panels of `workspace` over the session of `theme` in `appearance`. A theme without a session shows nothing.
    pub fn new(workspace: &'a mut ThemeWorkspace, theme: &'a ThemeId, appearance: Appearance) -> Self {
        ThemePanels { workspace, theme, appearance, app: None, sizes: Vec::new() }
    }

    /// The pins of `app` apply.
    #[must_use]
    pub fn app(mut self, app: &'a AppId) -> Self {
        self.app = Some(app);
        self
    }

    /// Shows the body of `panel`. A body may show more than once in a pass.
    pub fn show(&mut self, ui: &mut Ui, panel: ThemePanel) {
        let ThemeWorkspace { sessions, pick, reveal, sizes, .. } = &mut *self.workspace;
        let Some(session) = sessions.get(self.theme) else { return };
        let mut subject = ThemeSubject::new(session.draft(), self.appearance, sizes);
        if let Some(app) = self.app {
            subject = subject.app(app);
        }
        let id = ("craft-theme-editor.panel", panel);
        match panel {
            ThemePanel::Tokens => {
                let _ = MemoView::new(id, TokensProps { subject, pick, reveal }, tokens_view).show(ui);
            }
            ThemePanel::Detail => {
                let edits = Outbox::new(&mut self.edits);
                let _ = MemoView::new(id, DetailProps { subject, pick, edits, live, read_only, refused }, detail_view).show(ui);
            }
            ThemePanel::Problems => {
                let _ = MemoView::new(id, ProblemsProps { subject, pick, reveal }, problems_view).show(ui);
            }
            ThemePanel::AppSizes => {
                let edited = Outbox::new(&mut self.sizes);
                let _ = MemoView::new(id, SizesProps { subject, pick, edited }, sizes_view).show(ui);
            }
        }
    }

    /// The app layer the App sizes panel last sent in this pass: the host makes it the workspace's layer.
    pub fn into_sizes(self) -> Option<AppSizes> {
        self.sizes.into_iter().last()
    }
}

/// What the token browser reads and edits.
#[derive(MemoProps)]
struct TokensProps<'a> {
    subject: ThemeSubject<'a>,
    pick: &'a mut Tracked<Option<Pick>>,
    reveal: &'a mut Tracked<Option<Pick>>,
}

fn tokens_view(props: &mut TokensProps<'_>, ui: &mut Ui) {
    let TokensProps { subject, pick, reveal } = props;
    let explained = explained(ui.ctx(), subject);
    let revealed = (***reveal).clone();
    let mut browser = TokenBrowser::new(&explained, bind_tracked!(pick));
    if let Some(row) = &revealed {
        browser = browser.reveal(row);
    }
    browser.show(ui);
    if revealed.is_some() {
        reveal.edit(|reveal| *reveal = None);
    }
}

/// What the detail reads.
#[derive(MemoProps)]
struct DetailProps<'a> {
    subject: ThemeSubject<'a>,
    pick: &'a Tracked<Option<Pick>>,
    edits: Outbox<'a, SessionEdit>,
    live: &'a Tracked<Option<Arc<ThemeDef>>>,
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
}

fn detail_view(props: &mut DetailProps<'_>, ui: &mut Ui) {
    let DetailProps { subject, pick, edits, live, read_only, refused } = props;
    let explained = explained(ui.ctx(), subject);
    let shown = (***live).as_ref().unwrap_or(&**subject.theme);
    let layer = EditLayer::of(shown, subject.appearance, subject.app);
    let refusal = (***refused).as_ref().filter(|refusal| refusal.theme == shown.id);
    let mut detail = TokenDetail::new(&explained).editing(Editing { theme: shown, layer: &layer, read_only: *read_only, refused: refusal });
    if let Some(pick) = &***pick {
        detail = detail.pick(pick);
    }
    for edit in detail.show(ui) {
        edits.send(edit);
    }
}

/// What the Problems view reads and edits: a pair it reports becomes the pick, and the browser brings it into view.
#[derive(MemoProps)]
struct ProblemsProps<'a> {
    subject: ThemeSubject<'a>,
    pick: &'a mut Tracked<Option<Pick>>,
    reveal: &'a mut Tracked<Option<Pick>>,
}

fn problems_view(props: &mut ProblemsProps<'_>, ui: &mut Ui) {
    let ProblemsProps { subject, pick, reveal } = props;
    let explained = explained(ui.ctx(), subject);
    if let Some(picked) = Problems::new(&explained, subject).show(ui).picked {
        pick.edit(|pick| *pick = Some(picked.clone()));
        reveal.edit(|reveal| *reveal = Some(picked));
    }
}

/// What the app layer editor reads, and where it sends the layer it edited.
#[derive(MemoProps)]
struct SizesProps<'a> {
    subject: ThemeSubject<'a>,
    pick: &'a Tracked<Option<Pick>>,
    edited: Outbox<'a, AppSizes>,
}

fn sizes_view(props: &mut SizesProps<'_>, ui: &mut Ui) {
    let SizesProps { subject, pick, edited } = props;
    let explained = explained(ui.ctx(), subject);
    let mut layer = (**subject.sizes).clone();
    let mut editor = AppLayerEditor::new(Bind::bound(&mut layer), &explained);
    if let Some(pick) = &***pick {
        editor = editor.pick(pick);
    }
    if editor.show(ui) {
        edited.send(layer);
    }
}
