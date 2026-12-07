//! The theme panels as memoized views over a [`ThemeWorkspace`]: each reads the subject (the open session's draft, the
//! appearance, the scope's app and the app layer) and the selection, and runs only when one of them changes. They share one
//! explanation per subject ([`explained`]). The editing panels send their edits out and the App sizes panel the layer
//! it edited ([`PanelsOutput`]); the host applies them.

use crate::app_icon_sheet::AppIconSheet;
use crate::app_icons::{AppIconRefusal, AppIconsAction, AppIconsPanel, app_rows};
use crate::basics::Basics;
use crate::changes::{
    BaseSubject, Changes, ChangesSubject, CompanionChangesSubject, Since, base_changes, changed_tokens, changes, companion_changes,
};
use crate::commands::WorkspaceCommands;
use crate::editing::{ReadOnly, Refusal};
use crate::icon_sheet::IconSheet;
use crate::icons::{IconRefusal, IconsAction, IconsPanel};
use crate::inspector::{AppScope, Before, Editing, IconsContext, Inspector, Step};
use crate::library::{self, LibraryAction};
use crate::scope::{ModeLink, Scope};
use crate::selection::{ContrastPair, IconSlot, Selected, Selection};
use crate::session::{SessionEdit, SessionKey};
use crate::subject::{SuiteApp, ThemeSubject, ThemeWorkspace, explained, library_with_draft, mode_views, mode_views_of};
use crate::uses::{PlaceCounts, ShowUses, UsedBy, highlighted_roles};
use crate::{AppLayerEditor, Problems, RolesPanel};
use craft_theme::app_icons::AppIconSetDef;
use craft_theme::icon_pack::IconPackDef;
use craft_theme::{AppId, AppSizes, Appearance, ColorToken, ThemeDef, ThemeId};
use craft_ui::contract::{Bind, MemoProps, MemoView, Outbox, Tracked};
use craft_ui::primitives::{AppIconNames, app_icon_names};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::style::{AppIconSets, IconPacks};
use egui::Ui;
use std::sync::Arc;

/// One of the theme panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThemePanel {
    /// The role browser.
    Roles,
    /// The selection's view.
    Inspector,
    /// The contrast problems.
    Problems,
    /// The app layer editor.
    AppSizes,
    /// The differences between the saved theme and the draft.
    Changes,
    /// The theme's name, variants, seeds, shape and icons.
    Basics,
    /// The suite library's themes, icon packs and app-icon sets.
    Library,
    /// The pack the theme draws its icons from: coverage, stroke width, and replacing icons.
    Icons,
    /// The app-icon set the theme draws its apps' icons from: each app's icon, and replacing it.
    AppIcons,
}

/// What the panels of one pass sent out: the host applies the edits to the open session
/// ([`ThemeWorkspace::apply`]) and makes the app layer the workspace's.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct PanelsOutput {
    /// The app layer the App sizes panel last sent.
    pub sizes: Option<AppSizes>,
    /// The edits the editing panels sent, in order.
    pub edits: Vec<SessionEdit>,
    /// The pair whose places an Issues row asked the preview to show.
    pub issue: Option<ContrastPair>,
    /// What the Library panel asked for, in order.
    pub library: Vec<LibraryAction>,
    /// What the Icons panel asked for, in order.
    pub icons: Vec<IconsAction>,
    /// What the App icons panel asked for, in order.
    pub app_icons: Vec<AppIconsAction>,
    /// What a Show Uses row, the Inspector's toggle or a Used by row asked the preview to outline: the host sets it.
    pub show_uses: Option<ShowUses>,
}

/// The theme panels of one pass: the workspace they read and edit (its app is the scope's), the document whose
/// session they show, and the appearance (its contrast is the scope's).
pub struct ThemePanels<'a> {
    workspace: &'a mut ThemeWorkspace,
    document: SessionKey,
    appearance: Appearance,
    /// The layers the App sizes panel sent in this pass.
    sizes: Vec<AppSizes>,
    /// The edits the editing panels sent in this pass.
    edits: Vec<SessionEdit>,
    /// The pairs the Issues rows asked the preview to show in this pass.
    issues: Vec<ContrastPair>,
    /// The actions the Library panel sent in this pass.
    library: Vec<LibraryAction>,
    /// The actions the Icons panel sent in this pass.
    icons: Vec<IconsAction>,
    /// The actions the App icons panel sent in this pass.
    app_icons: Vec<AppIconsAction>,
    /// The Show Uses requests of the menus and the Inspector in this pass.
    show_uses: Vec<ShowUses>,
    /// Whether the preview outlines the selection's places now.
    highlighting: bool,
    /// The scope commands the Inspector sent in this pass.
    scope: Vec<CommandRef>,
    /// What the Used by section shows.
    uses: UsedBy,
    /// The places of each role, for the Issues rows.
    places: PlaceCounts,
}

impl<'a> ThemePanels<'a> {
    /// The panels of `workspace` over the session of `document` in `appearance`. A document without a session shows
    /// nothing.
    pub fn new(workspace: &'a mut ThemeWorkspace, document: impl Into<SessionKey>, appearance: Appearance) -> Self {
        ThemePanels {
            workspace,
            document: document.into(),
            appearance,
            sizes: Vec::new(),
            edits: Vec::new(),
            issues: Vec::new(),
            library: Vec::new(),
            icons: Vec::new(),
            app_icons: Vec::new(),
            show_uses: Vec::new(),
            highlighting: false,
            scope: Vec::new(),
            uses: UsedBy::default(),
            places: PlaceCounts::default(),
        }
    }

    /// The Issues rows show the places of each role in `places`.
    #[must_use]
    pub fn places(mut self, places: PlaceCounts) -> Self {
        self.places = places;
        self
    }

    /// The Inspector's ◎ shows whether the preview highlights the selection now.
    #[must_use]
    pub fn highlighting(mut self, highlighting: bool) -> Self {
        self.highlighting = highlighting;
        self
    }

    /// The Inspector's Used by section shows `uses`.
    #[must_use]
    pub fn uses(mut self, uses: UsedBy) -> Self {
        self.uses = uses;
        self
    }

    /// The roles the preview highlights for the selection: the role, or the roles a seed drives in the shown mode.
    pub fn highlighted_roles(&self, ctx: &egui::Context) -> Vec<ColorToken> {
        let ThemeWorkspace { sessions, selection, app, sizes, .. } = &*self.workspace;
        let selection = selection.get();
        let Some(session) = sessions.get(&self.document) else { return Vec::new() };
        if !matches!(selection, Selection::Seed(_)) {
            return highlighted_roles(selection, None);
        }
        let mut subject = ThemeSubject::new(session.draft(), self.appearance, sizes);
        if let Some(app) = &**app {
            subject = subject.app(app);
        }
        let modes = mode_views(ctx, &subject);
        highlighted_roles(selection, modes.first().map(|mode| &mode.graph))
    }

    /// The value of `token` in the shown mode, in the scope's app, for the swatch of the context bar's legend.
    pub fn role_value(&self, ctx: &egui::Context, token: ColorToken) -> Option<craft_theme::Rgba> {
        let ThemeWorkspace { sessions, app, sizes, .. } = &*self.workspace;
        let session = sessions.get(&self.document)?;
        let mut subject = ThemeSubject::new(session.draft(), self.appearance, sizes);
        if let Some(app) = &**app {
            subject = subject.app(app);
        }
        mode_views(ctx, &subject).first().and_then(|mode| mode.explained.color(token)).map(|origin| origin.value)
    }

    /// Shows the body of `panel`. A body may show more than once in a pass.
    pub fn show(&mut self, ui: &mut Ui, panel: ThemePanel) {
        let ThemeWorkspace {
            sessions,
            selection,
            reveal,
            find,
            app,
            fix_contrast,
            base,
            changes_against,
            link,
            sizes,
            library,
            library_level,
            icon_packs,
            icon_refusal,
            app_icon_sets,
            app_icon_refusal,
            apps,
            ..
        } = &mut *self.workspace;
        let app: &Tracked<Option<AppId>> = app;
        if panel == ThemePanel::Library {
            let props = LibraryProps { state: library, level: library_level, actions: Outbox::new(&mut self.library) };
            let _ = MemoView::new(("craft-theme-editor.panel", panel), props, library_view).show(ui);
            return;
        }
        let Some(session) = sessions.get(&self.document) else { return };
        let refused = session.refused();
        let mut subject = ThemeSubject::new(session.draft(), self.appearance, sizes);
        if let Some(app) = &**app {
            subject = subject.app(app);
        }
        let id = ("craft-theme-editor.panel", panel);
        match panel {
            ThemePanel::Roles => {
                let saved = session.saved();
                let read_only = ReadOnly::of(session.source());
                let props = TokensProps {
                    subject,
                    saved,
                    link,
                    selection,
                    reveal,
                    find,
                    edits: Outbox::new(&mut self.edits),
                    show_uses: Outbox::new(&mut self.show_uses),
                    read_only,
                    apps,
                };
                let _ = MemoView::new(id, props, tokens_view).show(ui);
            }
            ThemePanel::Inspector => {
                // Only a picked colour has an editor to follow a gesture; without one the detail keys on the draft alone.
                let live = selection.get().role().is_some().then(|| session.live());
                let read_only = ReadOnly::of(session.source());
                let undo = session.undo_theme();
                let props = DetailProps {
                    subject,
                    selection,
                    link,
                    live,
                    saved: session.saved(),
                    read_only,
                    refused,
                    draft: session.draft(),
                    pack: session.pack(),
                    pack_saved: session.pack_saved(),
                    icon_packs,
                    set: session.app_icons(),
                    set_saved: session.app_icons_saved(),
                    app_icon_sets,
                    apps,
                    icon_refusal,
                    app_icon_refusal,
                    edits: Outbox::new(&mut self.edits),
                    icons: Outbox::new(&mut self.icons),
                    app_icons: Outbox::new(&mut self.app_icons),
                    scope: Outbox::new(&mut self.scope),
                    undo,
                    uses: self.uses.clone(),
                    show_uses: Outbox::new(&mut self.show_uses),
                    highlighting: self.highlighting,
                    base,
                };
                let _ = MemoView::new(id, props, detail_view).show(ui);
            }
            ThemePanel::Problems => {
                let (edits, issues) = (Outbox::new(&mut self.edits), Outbox::new(&mut self.issues));
                let read_only = ReadOnly::of(session.source());
                let props = ProblemsProps {
                    subject,
                    selection,
                    reveal,
                    edits,
                    issues,
                    fix_open: fix_contrast,
                    places: self.places.clone(),
                    read_only,
                    refused,
                };
                let _ = MemoView::new(id, props, problems_view).show(ui);
            }
            ThemePanel::Changes => {
                let subject = ChangesSubject { draft: session.draft(), saved: session.saved() };
                let companions = CompanionChangesSubject {
                    pack: session.pack(),
                    pack_saved: session.pack_saved(),
                    icons: session.app_icons(),
                    icons_saved: session.app_icons_saved(),
                };
                let read_only = ReadOnly::of(session.source());
                let edits = Outbox::new(&mut self.edits);
                let props = ChangesProps { subject, base, against: changes_against, companions, read_only, refused, edits, selection };
                let _ = MemoView::new(id, props, changes_view).show(ui);
            }
            ThemePanel::AppSizes => {
                let edited = Outbox::new(&mut self.sizes);
                let _ = MemoView::new(id, SizesProps { subject, selection, edited }, sizes_view).show(ui);
            }
            ThemePanel::Basics => {
                let props = BasicsProps {
                    subject,
                    live: session.live(),
                    saved: session.saved(),
                    selection,
                    link,
                    read_only: ReadOnly::of(session.source()),
                    refused,
                    library: &*library,
                    edits: Outbox::new(&mut self.edits),
                };
                let _ = MemoView::new(id, props, basics_view).show(ui);
            }
            ThemePanel::Library => {}
            ThemePanel::Icons => {
                let props = IconsProps {
                    theme: session.draft(),
                    pack: session.pack(),
                    id: session.id(),
                    read_only: ReadOnly::of(session.source()),
                    library,
                    icon_packs,
                    app_names: app_icon_names(),
                    selection,
                    refusal: icon_refusal,
                    edits: Outbox::new(&mut self.edits),
                    actions: Outbox::new(&mut self.icons),
                };
                let _ = MemoView::new(id, props, icons_view).show(ui);
            }
            ThemePanel::AppIcons => {
                let props = AppIconsProps {
                    theme: session.draft(),
                    set: session.app_icons(),
                    id: session.id(),
                    read_only: ReadOnly::of(session.source()),
                    library,
                    app_icon_sets,
                    apps,
                    running: app,
                    selection,
                    edits: Outbox::new(&mut self.edits),
                    actions: Outbox::new(&mut self.app_icons),
                };
                let _ = MemoView::new(id, props, app_icons_view).show(ui);
            }
        }
        // A scope the Inspector asked for runs through the workspace's one scope command.
        for command in std::mem::take(&mut self.scope) {
            self.workspace.run(&command, &self.document, self.appearance.contrast);
        }
    }

    /// Shows the icon sheet of the document's session: the theme workspace's Icons preview, which the host shows
    /// inside the draft's scope so the samples draw what the draft draws.
    pub fn icon_sheet(&mut self, ui: &mut Ui) {
        let ThemeWorkspace { sessions, icon_packs, .. } = &*self.workspace;
        let Some(session) = sessions.get(&self.document) else { return };
        let props = SheetProps { theme: session.draft(), pack: session.pack(), icon_packs, app_names: app_icon_names() };
        let _ = MemoView::new("craft-theme-editor.icon-sheet", props, sheet_view).show(ui);
    }

    /// The apps the host lists, which the App icons sheet and the launcher scene show.
    pub fn apps(&self) -> &[SuiteApp] {
        self.workspace.apps.as_slice()
    }

    /// Shows the app icon sheet of the document's session: the theme workspace's App icons preview, which the host
    /// shows inside the draft's scope so the samples draw what the draft draws.
    pub fn app_icon_sheet(&mut self, ui: &mut Ui) {
        let ThemeWorkspace { sessions, selection, app, apps, .. } = &*self.workspace;
        let Some(session) = sessions.get(&self.document) else { return };
        let props = AppSheetProps { set: session.app_icons(), apps, running: app, selection };
        let _ = MemoView::new("craft-theme-editor.app-icon-sheet", props, app_sheet_view).show(ui);
    }

    /// What the panels sent in this pass.
    pub fn into_output(self) -> PanelsOutput {
        PanelsOutput {
            sizes: self.sizes.into_iter().last(),
            edits: self.edits,
            issue: self.issues.into_iter().last(),
            library: self.library,
            icons: self.icons,
            app_icons: self.app_icons,
            show_uses: self.show_uses.into_iter().last(),
        }
    }
}

/// What the Roles panel reads and edits.
#[derive(MemoProps)]
struct TokensProps<'a> {
    subject: ThemeSubject<'a>,
    /// The saved theme, which the edited marks differ from.
    saved: &'a Tracked<Arc<ThemeDef>>,
    link: &'a Tracked<ModeLink>,
    selection: &'a mut Tracked<Selected>,
    reveal: &'a mut Tracked<Option<Selection>>,
    find: &'a mut Tracked<bool>,
    edits: Outbox<'a, SessionEdit>,
    show_uses: Outbox<'a, ShowUses>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    /// The apps whose icons mark the values an app sets.
    apps: &'a Tracked<Vec<SuiteApp>>,
}

fn tokens_view(props: &mut TokensProps<'_>, ui: &mut Ui) {
    let TokensProps { subject, saved, link, selection, reveal, find, edits, show_uses, read_only, apps } = props;
    let modes = mode_views(ui.ctx(), subject);
    let changed = changed_tokens(&changes(ui.ctx(), &ChangesSubject { draft: subject.theme, saved: *saved }));
    let revealed = (***reveal).clone();
    let scope = scope_of(subject);
    let mut picked = selection.get().clone();
    let saved_def: &ThemeDef = saved;
    let app =
        subject.app.map(|id| (***apps).iter().find(|app| &app.id == id).cloned().unwrap_or_else(|| SuiteApp::new(id.clone(), id.as_str(), None)));
    let asked = std::cell::RefCell::new(Vec::new());
    let mut panel =
        RolesPanel::new(&modes, subject.theme(), saved_def, &scope, subject.appearance.mode, ***link, Bind::bound(&mut picked)).changed(&changed);
    if let Some(read_only) = *read_only {
        panel = panel.read_only(read_only);
    }
    if let Some(app) = &app {
        panel = panel.app(app);
    }
    if let Some(row) = &revealed {
        panel = panel.reveal(row);
    }
    let finding = ***find;
    panel = panel.find(finding);
    panel = panel.show_uses(&asked);
    for edit in panel.show(ui) {
        edits.send(edit);
    }
    for asked in asked.into_inner() {
        show_uses.send(asked);
    }
    select(selection, picked);
    if revealed.is_some() {
        reveal.edit(|reveal| *reveal = None);
    }
    if finding {
        find.edit(|find| *find = false);
    }
}

/// What the Inspector reads and writes: the selection and its history, the ☀☾ link and the draft's edits.
#[derive(MemoProps)]
struct DetailProps<'a> {
    subject: ThemeSubject<'a>,
    selection: &'a mut Tracked<Selected>,
    link: &'a mut Tracked<ModeLink>,
    edits: Outbox<'a, SessionEdit>,
    live: Option<&'a Tracked<Option<Arc<ThemeDef>>>>,
    saved: &'a Tracked<Arc<ThemeDef>>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
    apps: &'a Tracked<Vec<SuiteApp>>,
    /// The scope command a theme value's link sends.
    scope: Outbox<'a, CommandRef>,
    /// The draft an undo would return to: every write of the draft is a step of the history, so the subject's draft
    /// revision stands for it.
    #[memo_props(covered_by = "subject", reason = "the undo history moves with every write of the draft")]
    undo: Option<&'a Arc<ThemeDef>>,
    draft: &'a Tracked<Arc<ThemeDef>>,
    pack: &'a Tracked<Option<Arc<IconPackDef>>>,
    pack_saved: &'a Tracked<Option<Arc<IconPackDef>>>,
    icon_packs: &'a Tracked<Arc<IconPacks>>,
    set: &'a Tracked<Option<Arc<AppIconSetDef>>>,
    set_saved: &'a Tracked<Option<Arc<AppIconSetDef>>>,
    app_icon_sets: &'a Tracked<Arc<AppIconSets>>,
    icon_refusal: &'a Tracked<Option<IconRefusal>>,
    app_icon_refusal: &'a Tracked<Option<AppIconRefusal>>,
    icons: Outbox<'a, IconsAction>,
    app_icons: Outbox<'a, AppIconsAction>,
    uses: UsedBy,
    show_uses: Outbox<'a, ShowUses>,
    #[memo_props(hash = "a plain flag")]
    highlighting: bool,
    /// The theme the draft is based on, which the shape view compares with.
    base: &'a Tracked<Option<Arc<ThemeDef>>>,
}

fn detail_view(props: &mut DetailProps<'_>, ui: &mut Ui) {
    let DetailProps {
        subject,
        selection,
        link,
        edits,
        live,
        saved,
        read_only,
        refused,
        apps,
        scope: commands,
        undo,
        draft,
        pack,
        pack_saved,
        icon_packs,
        set,
        set_saved,
        app_icon_sets,
        icon_refusal,
        app_icon_refusal,
        icons,
        app_icons,
        uses,
        show_uses,
        highlighting,
        base,
    } = props;
    let mut modes = mode_views(ui.ctx(), subject);
    // A part picked in one mode, or a role followed from it, shows that mode's column first.
    if let Some(first) = selection.first_mode() {
        modes.sort_by_key(|view| view.mode != first);
    }
    let scope = scope_of(subject);
    let shown = live.and_then(|live| (**live).as_deref()).unwrap_or(subject.theme());
    // The Edit list of a seed compares with the draft before the latest step.
    let before_theme: Option<&ThemeDef> = if matches!(selection.get(), Selection::Seed(_)) { undo.map(|undo| &**undo) } else { None };
    let before_explained = undo.filter(|_| before_theme.is_some()).map(|undo| crate::inspector::seed::before_explained(ui.ctx(), subject, undo));
    let before = match (before_theme, before_explained.as_ref()) {
        (Some(theme), Some((mode, explained))) => Some(Before { theme, mode: *mode, explained }),
        _ => None,
    };
    // In an app scope the columns show the theme's own values under the app's.
    let themed = subject.app.map(|_| mode_views_of(ui.ctx(), subject, None));
    let fallback = subject.app.map(|id| SuiteApp::new(id.clone(), id.as_str(), None));
    let app = subject
        .app
        .zip(themed.as_deref())
        .zip(fallback.as_ref())
        .map(|((id, themed), fallback)| AppScope { app: (***apps).iter().find(|app| &app.id == id).unwrap_or(fallback), themed });
    let mut editing = Editing::new(shown, saved, &scope, ***link)
        .read_only(*read_only)
        .refused((***refused).as_ref())
        .before(before)
        .app(app)
        .uses(&*uses)
        .highlighting(*highlighting)
        .size(subject.appearance.size)
        .base(base.as_deref());
    // The icon views read the companions; the other kinds never touch them.
    let context = matches!(selection.get(), Selection::Icon(_) | Selection::AppIcon(..)).then(|| IconsContext {
        theme: Arc::clone(draft),
        pack: (***pack).as_deref(),
        pack_saved: (***pack_saved).as_deref(),
        packs: library_with_draft(ui.ctx(), pack, icon_packs),
        set: (***set).as_deref(),
        set_saved: (***set_saved).as_deref(),
        sets: library_with_draft(ui.ctx(), set, app_icon_sets),
        apps: app_rows(&***apps, (***set).as_deref(), None, picked_slot(selection.get()).map(|(app, _)| app).as_ref()),
        icon_refusal: (***icon_refusal).as_ref(),
        app_icon_refusal: (***app_icon_refusal).as_ref(),
    });
    if let Some(context) = &context {
        editing = editing.icons(context);
    }
    let output = Inspector::new(&**selection, &modes).editing(editing).show(ui);
    for edit in output.edits {
        edits.send(edit);
    }
    if let Some(asked) = output.show_uses {
        show_uses.send(asked);
    }
    if output.scope_all {
        commands.send(WorkspaceCommands::scope_all());
    }
    for action in output.icons {
        icons.send(action);
    }
    for action in output.app_icons {
        app_icons.send(action);
    }
    if let Some(mode_link) = output.link {
        link.edit(|link| *link = mode_link);
    }
    match output.step {
        Some(Step::Back) => selection.edit(|selected| selected.back()),
        Some(Step::Forward) => selection.edit(|selected| selected.forward()),
        None => false,
    };
    if let Some(next) = output.select {
        select(selection, next);
    }
}

/// What the Problems view reads and edits: a pair it reports becomes the pick, and the browser brings it into view.
#[derive(MemoProps)]
struct ProblemsProps<'a> {
    subject: ThemeSubject<'a>,
    selection: &'a mut Tracked<Selected>,
    reveal: &'a mut Tracked<Option<Selection>>,
    edits: Outbox<'a, SessionEdit>,
    issues: Outbox<'a, ContrastPair>,
    fix_open: &'a mut Tracked<bool>,
    #[memo_props(hash = "counts per role, hashed by role path")]
    places: PlaceCounts,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
}

fn problems_view(props: &mut ProblemsProps<'_>, ui: &mut Ui) {
    let ProblemsProps { subject, selection, reveal, edits, issues, fix_open, places, read_only, refused } = props;
    let views = mode_views(ui.ctx(), subject);
    let out =
        Problems::new(&views, subject).read_only(*read_only).refused((***refused).as_ref()).fix_open(***fix_open).places(places.clone()).show(ui);
    if out.fix_closed {
        fix_open.edit(|open| *open = false);
    }
    if let Some(pair) = out.show {
        issues.send(pair);
    }
    if let Some(picked) = out.picked {
        select(selection, picked.clone());
        reveal.edit(|reveal| *reveal = Some(picked));
    }
    for edit in out.edits {
        edits.send(edit);
    }
}

/// What the app layer editor reads, and where it sends the layer it edited.
#[derive(MemoProps)]
struct SizesProps<'a> {
    subject: ThemeSubject<'a>,
    selection: &'a Tracked<Selected>,
    edited: Outbox<'a, AppSizes>,
}

fn sizes_view(props: &mut SizesProps<'_>, ui: &mut Ui) {
    let SizesProps { subject, selection, edited } = props;
    let explained = explained(ui.ctx(), subject);
    let mut layer = (**subject.sizes).clone();
    let editor = AppLayerEditor::new(Bind::bound(&mut layer), &explained).pick(selection.get());
    if editor.show(ui) {
        edited.send(layer);
    }
}

/// What the Basics panel reads, and where it sends its edits and its selection. It follows the running gesture through
/// `live`; the explanation it counts pins in stays keyed on the committed draft.
#[derive(MemoProps)]
struct BasicsProps<'a> {
    subject: ThemeSubject<'a>,
    live: &'a Tracked<Option<Arc<ThemeDef>>>,
    saved: &'a Tracked<Arc<ThemeDef>>,
    selection: &'a mut Tracked<Selected>,
    link: &'a Tracked<ModeLink>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
    /// The library listing, whose packs and app-icon sets the Icons section offers.
    library: &'a Tracked<crate::library::LibraryState>,
    edits: Outbox<'a, SessionEdit>,
}

fn basics_view(props: &mut BasicsProps<'_>, ui: &mut Ui) {
    let BasicsProps { subject, live, saved, selection, link, read_only, refused, library, edits } = props;
    let explained = explained(ui.ctx(), subject);
    let scope = scope_of(subject);
    let shown = (***live).as_deref().unwrap_or(subject.theme());
    let mut basics = Basics::new(shown, &explained, &scope, subject.appearance.mode, subject.appearance.size)
        .packs(library.packs())
        .app_icon_sets(library.app_icon_sets())
        .saved(&***saved)
        .link(***link)
        .selected(selection.get());
    if let Some(read_only) = *read_only {
        basics = basics.read_only(read_only);
    }
    if let Some(refusal) = &***refused {
        basics = basics.refused(refusal);
    }
    let shown = basics.show(ui);
    for edit in shown.edits {
        edits.send(edit);
    }
    if let Some(picked) = shown.select {
        select(selection, picked);
    }
}

/// What the Changes panel reads, and where it sends its reverts. The diff reads the committed draft and the saved
/// theme, so a running gesture builds nothing.
#[derive(MemoProps)]
struct ChangesProps<'a> {
    subject: ChangesSubject<'a>,
    base: &'a Tracked<Option<Arc<ThemeDef>>>,
    against: &'a mut Tracked<Since>,
    companions: CompanionChangesSubject<'a>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
    edits: Outbox<'a, SessionEdit>,
    selection: &'a mut Tracked<Selected>,
}

fn changes_view(props: &mut ChangesProps<'_>, ui: &mut Ui) {
    let ChangesProps { subject, base, against, companions, read_only, refused, edits, selection } = props;
    // Without a base the saved comparison shows, whatever was picked.
    let since = if base.is_some() { ***against } else { Since::Saved };
    let diff = match since {
        Since::Saved => changes(ui.ctx(), subject),
        Since::Base => base_changes(ui.ctx(), &BaseSubject { draft: subject.draft, base }),
    };
    let companion_diff = companion_changes(ui.ctx(), companions);
    let companion_rows: &[_] = if since == Since::Saved { &companion_diff } else { &[] };
    let mut panel = Changes::new(&diff, since).base_name(base.as_deref().map(|base| base.name.as_str())).companion_changes(companion_rows);
    if let Some(read_only) = *read_only {
        panel = panel.read_only(read_only);
    }
    if let Some(refusal) = &***refused {
        panel = panel.refused(refusal);
    }
    let out = panel.show(ui);
    if let Some(next) = out.since {
        against.edit(|since| *since = next);
    }
    for edit in out.edits {
        edits.send(edit);
    }
    if let Some(next) = out.select {
        select(selection, next);
    }
}

/// What the Library panel reads, and where it sends its actions.
#[derive(MemoProps)]
struct LibraryProps<'a> {
    state: &'a Tracked<crate::library::LibraryState>,
    level: &'a mut Tracked<crate::library::LibraryLevel>,
    actions: Outbox<'a, LibraryAction>,
}

fn library_view(props: &mut LibraryProps<'_>, ui: &mut Ui) {
    let LibraryProps { state, level, actions } = props;
    library::show(ui, state, level, actions);
}

/// What the Icons panel reads: the drafts and the saved pack, the library listing and packs, the registered app icon
/// names, the grid's pick and the last refusal; where it sends its edits and file actions.
#[derive(MemoProps)]
struct IconsProps<'a> {
    theme: &'a Tracked<Arc<ThemeDef>>,
    pack: &'a Tracked<Option<Arc<IconPackDef>>>,
    #[memo_props(hash = "a theme id: a string")]
    id: &'a ThemeId,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    library: &'a Tracked<crate::library::LibraryState>,
    icon_packs: &'a Tracked<Arc<IconPacks>>,
    app_names: AppIconNames,
    selection: &'a mut Tracked<Selected>,
    refusal: &'a Tracked<Option<IconRefusal>>,
    edits: Outbox<'a, SessionEdit>,
    actions: Outbox<'a, IconsAction>,
}

fn icons_view(props: &mut IconsProps<'_>, ui: &mut Ui) {
    let IconsProps { theme, pack, id, read_only, library, icon_packs, app_names, selection, refusal, edits, actions } = props;
    let packs = library_with_draft(ui.ctx(), pack, icon_packs);
    let named = (***pack).as_ref().map(|pack| pack.id.clone());
    let panel = IconsPanel {
        theme: &***theme,
        pack: (***pack).as_deref(),
        packs,
        listed_name: named.as_ref().and_then(|named| library.pack_name(named)),
        used_by: named.as_ref().map_or(0, |named| library.naming(named, id)),
        app_names: &**app_names,
        read_only: *read_only,
        refusal: (***refusal).as_ref(),
    };
    let before = picked_icon(selection.get());
    let mut icon = before.clone();
    let out = panel.show(ui, Bind::bound(&mut icon));
    if icon != before {
        select(selection, icon.map_or(Selection::None, Selection::Icon));
    }
    for edit in out.edits {
        edits.send(edit);
    }
    for action in out.actions {
        actions.send(action);
    }
}

/// What the icon sheet reads: the theme draft, the pack draft and the library packs it draws from, and the registered
/// app icon names.
#[derive(MemoProps)]
struct SheetProps<'a> {
    theme: &'a Tracked<Arc<ThemeDef>>,
    pack: &'a Tracked<Option<Arc<IconPackDef>>>,
    icon_packs: &'a Tracked<Arc<IconPacks>>,
    app_names: AppIconNames,
}

fn sheet_view(props: &mut SheetProps<'_>, ui: &mut Ui) {
    let SheetProps { theme, pack, icon_packs, app_names } = props;
    let packs = library_with_draft(ui.ctx(), pack, icon_packs);
    IconSheet { theme: &****theme, packs: &packs, app_names: &**app_names }.show(ui);
}

/// What the App icons panel reads: the theme draft, the set draft with its saved version, the library's sets and names,
/// the apps the host lists, the running app and the picked one.
#[derive(MemoProps)]
struct AppIconsProps<'a> {
    theme: &'a Tracked<Arc<ThemeDef>>,
    set: &'a Tracked<Option<Arc<AppIconSetDef>>>,
    #[memo_props(hash = "a theme id: a string")]
    id: &'a ThemeId,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    library: &'a Tracked<crate::library::LibraryState>,
    app_icon_sets: &'a Tracked<Arc<AppIconSets>>,
    apps: &'a Tracked<Vec<SuiteApp>>,
    running: &'a Tracked<Option<AppId>>,
    selection: &'a mut Tracked<Selected>,
    edits: Outbox<'a, SessionEdit>,
    actions: Outbox<'a, AppIconsAction>,
}

fn app_icons_view(props: &mut AppIconsProps<'_>, ui: &mut Ui) {
    let AppIconsProps { theme, set, id, read_only, library, app_icon_sets, apps, running, selection, edits, actions } = props;
    let picked = picked_slot(selection.get());
    let sets = library_with_draft(ui.ctx(), set, app_icon_sets);
    let named = (***set).as_ref().map(|set| set.id.clone());
    let panel = AppIconsPanel {
        theme: &***theme,
        set: (***set).as_deref(),
        sets,
        listed_name: named.as_ref().and_then(|named| library.app_icon_set_name(named)),
        used_by: named.as_ref().map_or(0, |named| library.naming_app_icons(named, id)),
        rows: app_rows(&***apps, (***set).as_deref(), (***running).as_ref(), picked.as_ref().map(|(app, _)| app)),
        picked: picked.clone(),
        read_only: *read_only,
    };
    let out = panel.show(ui);
    if let Some((app, slot)) = out.select {
        select(selection, Selection::AppIcon(app, slot));
    }
    for edit in out.edits {
        edits.send(edit);
    }
    for action in out.actions {
        actions.send(action);
    }
}

/// What the app icon sheet reads: the set draft, the apps and the running and picked ones.
#[derive(MemoProps)]
struct AppSheetProps<'a> {
    set: &'a Tracked<Option<Arc<AppIconSetDef>>>,
    apps: &'a Tracked<Vec<SuiteApp>>,
    running: &'a Tracked<Option<AppId>>,
    selection: &'a Tracked<Selected>,
}

fn app_sheet_view(props: &mut AppSheetProps<'_>, ui: &mut Ui) {
    let AppSheetProps { set, apps, running, selection } = props;
    let rows = app_rows(&***apps, (***set).as_deref(), (***running).as_ref(), picked_slot(selection.get()).map(|(app, _)| app).as_ref());
    AppIconSheet { rows: &rows, set: (***set).as_deref() }.show(ui);
}

/// Selects `selection` in `selected`, writing it only when it changes the selection.
fn select(selected: &mut Tracked<Selected>, selection: Selection) {
    if *selected.get() != selection {
        selected.edit(|selected| selected.select(selection));
    }
}

/// Where the panels of `subject` write: its app, in the contrast it shows.
fn scope_of(subject: &ThemeSubject<'_>) -> Scope {
    Scope::new(subject.app.cloned(), subject.appearance.contrast)
}

/// The icon of the pack the selection names.
fn picked_icon(selection: &Selection) -> Option<String> {
    match selection {
        Selection::Icon(name) => Some(name.clone()),
        _ => None,
    }
}

/// The app and slot whose icon the selection names.
fn picked_slot(selection: &Selection) -> Option<(AppId, IconSlot)> {
    match selection {
        Selection::AppIcon(app, slot) => Some((app.clone(), *slot)),
        _ => None,
    }
}
