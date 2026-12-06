//! The theme panels as memoized views over a [`ThemeWorkspace`]: each reads the subject (the open session's draft, the
//! appearance, the app and the app layer) and the pick, and runs only when one of them changes. They share one
//! explanation per subject ([`explained`]). The App sizes panel sends the layer it edited out; the host applies it,
//! with whatever else follows the app layer.

use crate::changes::{Changes, ChangesSubject, changed_tokens, changes};
use crate::subject::{Pick, ThemeSubject, ThemeWorkspace, explained};
use crate::{AppLayerEditor, Problems, TokenBrowser, TokenDetail};
use crate::editing::{ReadOnly, Refusal};
use crate::session::SessionEdit;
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
    /// The differences between the saved theme and the draft.
    Changes,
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
                let saved = session.saved();
                let _ = MemoView::new(id, TokensProps { subject, saved, pick, reveal }, tokens_view).show(ui);
            }
            ThemePanel::Detail => {
                let _ = MemoView::new(id, DetailProps { subject, pick }, detail_view).show(ui);
            }
            ThemePanel::Problems => {
                let _ = MemoView::new(id, ProblemsProps { subject, pick, reveal }, problems_view).show(ui);
            }
            ThemePanel::Changes => {
                let subject = ChangesSubject { draft: session.draft(), saved: session.saved() };
                let read_only = ReadOnly::of(session.source());
                let edits = Outbox::new(&mut self.edits);
                let props = ChangesProps { subject, theme: self.theme, read_only, refused, edits };
                let _ = MemoView::new(id, props, changes_view).show(ui);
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
    /// The saved theme, which the edited marks differ from.
    saved: &'a Tracked<Arc<ThemeDef>>,
    pick: &'a mut Tracked<Option<Pick>>,
    reveal: &'a mut Tracked<Option<Pick>>,
}

fn tokens_view(props: &mut TokensProps<'_>, ui: &mut Ui) {
    let TokensProps { subject, saved, pick, reveal } = props;
    let explained = explained(ui.ctx(), subject);
    let changed = changed_tokens(&changes(ui.ctx(), &ChangesSubject { draft: subject.theme, saved: *saved }));
    let revealed = (***reveal).clone();
    let mut browser = TokenBrowser::new(&explained, bind_tracked!(pick)).changed(&changed);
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
}

fn detail_view(props: &mut DetailProps<'_>, ui: &mut Ui) {
    let DetailProps { subject, pick } = props;
    let explained = explained(ui.ctx(), subject);
    let mut detail = TokenDetail::new(&explained);
    if let Some(pick) = &***pick {
        detail = detail.pick(pick);
    }
    detail.show(ui);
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

/// What the Changes panel reads and edits: the diff of the saved theme and the draft, why the session takes no edits,
/// the refusal of the last edit, and where the reverts go.
#[derive(MemoProps)]
struct ChangesProps<'a> {
    subject: ChangesSubject<'a>,
    #[memo_props(hash = "a theme id: the refusal shows only at its own theme")]
    theme: &'a ThemeId,
    #[memo_props(hash = "a plain value: why the session is read-only")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
    edits: Outbox<'a, SessionEdit>,
}

fn changes_view(props: &mut ChangesProps<'_>, ui: &mut Ui) {
    let ChangesProps { subject, theme, read_only, refused, edits } = props;
    let diff = changes(ui.ctx(), subject);
    let refusal = (***refused).as_ref().filter(|refusal| refusal.theme == **theme);
    for edit in Changes::new(&diff).read_only(*read_only).refused(refusal).show(ui) {
        edits.send(edit);
    }
}
