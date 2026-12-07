//! The theme panels as memoized views over a [`ThemeWorkspace`]: each reads the subject (the open session's draft, the
//! appearance, the app and the app layer) and the pick, and runs only when one of them changes. They share one
//! explanation per subject ([`explained`]). The editing panels send their edits out and the App sizes panel the layer
//! it edited ([`PanelsOutput`]); the host applies them.

use crate::app_icon_sheet::AppIconSheet;
use crate::app_icons::{AppIconRefusal, AppIconsAction, AppIconsPanel, app_rows};
use crate::apps::Apps;
use crate::basics::Basics;
use crate::changes::{Changes, ChangesSubject, CompanionChangesSubject, changed_tokens, changes, companion_changes};
use crate::detail::Editing;
use crate::editing::{EditLayer, ReadOnly, Refusal};
use crate::icon_sheet::IconSheet;
use crate::icons::{IconRefusal, IconsAction, IconsPanel};
use crate::library::{self, LibraryAction};
use crate::session::{SessionEdit, SessionKey};
use crate::subject::{Pick, SuiteApp, ThemeSubject, ThemeWorkspace, explained, library_with_draft};
use crate::{AppLayerEditor, Problems, ShownAppearance, TokenBrowser, TokenDetail};
use craft_theme::app_icons::AppIconSetDef;
use craft_theme::icon_pack::IconPackDef;
use craft_theme::{AppId, AppSizes, Appearance, ThemeDef, ThemeId};
use craft_ui::contract::{Bind, MemoProps, MemoView, Outbox, Tracked, bind_tracked};
use craft_ui::primitives::{AppIconNames, app_icon_names};
use craft_ui::style::{AppIconSets, IconPacks};
use egui::Ui;
use std::sync::Arc;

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
    /// The theme's name, variants, seeds, shape and icons.
    Basics,
    /// The apps the theme has a section for: control derivation and own shape.
    Apps,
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
    /// The appearance the Problems table last asked for: the host shows it.
    pub appearance: Option<ShownAppearance>,
    /// What the Library panel asked for, in order.
    pub library: Vec<LibraryAction>,
    /// What the Icons panel asked for, in order.
    pub icons: Vec<IconsAction>,
    /// What the App icons panel asked for, in order.
    pub app_icons: Vec<AppIconsAction>,
}

/// The theme panels of one pass: the workspace they read and edit, the document whose session they show, the
/// appearance and the app.
pub struct ThemePanels<'a> {
    workspace: &'a mut ThemeWorkspace,
    document: SessionKey,
    appearance: Appearance,
    app: Option<&'a AppId>,
    /// The layers the App sizes panel sent in this pass.
    sizes: Vec<AppSizes>,
    /// The edits the editing panels sent in this pass.
    edits: Vec<SessionEdit>,
    /// The appearances the Problems table asked for in this pass.
    shown: Vec<ShownAppearance>,
    /// The actions the Library panel sent in this pass.
    library: Vec<LibraryAction>,
    /// The actions the Icons panel sent in this pass.
    icons: Vec<IconsAction>,
    /// The actions the App icons panel sent in this pass.
    app_icons: Vec<AppIconsAction>,
}

impl<'a> ThemePanels<'a> {
    /// The panels of `workspace` over the session of `document` in `appearance`. A document without a session shows
    /// nothing.
    pub fn new(workspace: &'a mut ThemeWorkspace, document: impl Into<SessionKey>, appearance: Appearance) -> Self {
        ThemePanels {
            workspace,
            document: document.into(),
            appearance,
            app: None,
            sizes: Vec::new(),
            edits: Vec::new(),
            shown: Vec::new(),
            library: Vec::new(),
            icons: Vec::new(),
            app_icons: Vec::new(),
        }
    }

    /// The pins of `app` apply.
    #[must_use]
    pub fn app(mut self, app: &'a AppId) -> Self {
        self.app = Some(app);
        self
    }

    /// Shows the body of `panel`. A body may show more than once in a pass.
    pub fn show(&mut self, ui: &mut Ui, panel: ThemePanel) {
        let ThemeWorkspace {
            sessions,
            pick,
            reveal,
            sizes,
            library,
            icon_packs,
            icon,
            icon_refusal,
            app_icon_sets,
            app_icon,
            app_icon_refusal,
            apps,
            ..
        } = &mut *self.workspace;
        if panel == ThemePanel::Library {
            let props = LibraryProps { state: library, actions: Outbox::new(&mut self.library) };
            let _ = MemoView::new(("craft-theme-editor.panel", panel), props, library_view).show(ui);
            return;
        }
        let Some(session) = sessions.get(&self.document) else { return };
        let refused = session.refused();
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
                // Only a picked colour has an editor to follow a gesture; without one the detail keys on the draft alone.
                let live = matches!(&**pick, Some(Pick::Token(_))).then(|| session.live());
                let props =
                    DetailProps { subject, pick, live, read_only: ReadOnly::of(session.source()), refused, edits: Outbox::new(&mut self.edits) };
                let _ = MemoView::new(id, props, detail_view).show(ui);
            }
            ThemePanel::Problems => {
                let (edits, shown) = (Outbox::new(&mut self.edits), Outbox::new(&mut self.shown));
                let read_only = ReadOnly::of(session.source());
                let _ = MemoView::new(id, ProblemsProps { subject, pick, reveal, edits, shown, read_only, refused }, problems_view).show(ui);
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
                let props = ChangesProps { subject, companions, read_only, refused, edits };
                let _ = MemoView::new(id, props, changes_view).show(ui);
            }
            ThemePanel::AppSizes => {
                let edited = Outbox::new(&mut self.sizes);
                let _ = MemoView::new(id, SizesProps { subject, pick, edited }, sizes_view).show(ui);
            }
            ThemePanel::Basics => {
                let props = BasicsProps {
                    subject,
                    live: session.live(),
                    read_only: ReadOnly::of(session.source()),
                    refused,
                    library: Some(&*library),
                    edits: Outbox::new(&mut self.edits),
                };
                let _ = MemoView::new(id, props, basics_view).show(ui);
            }
            ThemePanel::Library => {}
            ThemePanel::Icons => {
                let props = IconsProps {
                    theme: session.draft(),
                    pack: session.pack(),
                    saved: session.pack_saved(),
                    id: session.id(),
                    read_only: ReadOnly::of(session.source()),
                    library,
                    icon_packs,
                    app_names: app_icon_names(),
                    icon,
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
                    saved: session.app_icons_saved(),
                    id: session.id(),
                    read_only: ReadOnly::of(session.source()),
                    library,
                    app_icon_sets,
                    apps,
                    running: self.app,
                    picked: app_icon,
                    refusal: app_icon_refusal,
                    edits: Outbox::new(&mut self.edits),
                    actions: Outbox::new(&mut self.app_icons),
                };
                let _ = MemoView::new(id, props, app_icons_view).show(ui);
            }
            ThemePanel::Apps => {
                let props = BasicsProps {
                    subject,
                    live: session.live(),
                    read_only: ReadOnly::of(session.source()),
                    refused,
                    library: None,
                    edits: Outbox::new(&mut self.edits),
                };
                let _ = MemoView::new(id, props, apps_view).show(ui);
            }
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

    /// Shows the app icon sheet of the document's session: the theme workspace's App icons preview, which the host
    /// shows inside the draft's scope so the samples draw what the draft draws.
    pub fn app_icon_sheet(&mut self, ui: &mut Ui) {
        let ThemeWorkspace { sessions, app_icon, apps, .. } = &*self.workspace;
        let Some(session) = sessions.get(&self.document) else { return };
        let props = AppSheetProps { set: session.app_icons(), apps, running: self.app, picked: app_icon };
        let _ = MemoView::new("craft-theme-editor.app-icon-sheet", props, app_sheet_view).show(ui);
    }

    /// What the panels sent in this pass.
    pub fn into_output(self) -> PanelsOutput {
        PanelsOutput {
            sizes: self.sizes.into_iter().last(),
            edits: self.edits,
            appearance: self.shown.into_iter().last(),
            library: self.library,
            icons: self.icons,
            app_icons: self.app_icons,
        }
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
    edits: Outbox<'a, SessionEdit>,
    live: Option<&'a Tracked<Option<Arc<ThemeDef>>>>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
}

fn detail_view(props: &mut DetailProps<'_>, ui: &mut Ui) {
    let DetailProps { subject, pick, edits, live, read_only, refused } = props;
    let explained = explained(ui.ctx(), subject);
    let layer = EditLayer::of(subject.theme(), subject.appearance, subject.app);
    let mut detail = TokenDetail::new(&explained);
    // Only a picked colour has an editor to follow a gesture; a detail without one does not read `live`.
    if let Some(pick) = &***pick {
        detail = detail.pick(pick);
        if let (Pick::Token(_), Some(live)) = (pick, live) {
            let shown = (**live).as_deref().unwrap_or(subject.theme());
            detail = detail.editing(Editing { theme: shown, layer: &layer, read_only: *read_only, refused: (***refused).as_ref() });
        }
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
    edits: Outbox<'a, SessionEdit>,
    shown: Outbox<'a, ShownAppearance>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
}

fn problems_view(props: &mut ProblemsProps<'_>, ui: &mut Ui) {
    let ProblemsProps { subject, pick, reveal, edits, shown, read_only, refused } = props;
    let explained = explained(ui.ctx(), subject);
    let out = Problems::new(&explained, subject).read_only(*read_only).refused((***refused).as_ref()).show(ui);
    if let Some(picked) = out.picked {
        pick.edit(|pick| *pick = Some(picked.clone()));
        reveal.edit(|reveal| *reveal = Some(picked));
    }
    if let Some(appearance) = out.appearance {
        shown.send(appearance);
    }
    for edit in out.edits {
        edits.send(edit);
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

/// What the Basics panel reads, and where it sends its edits. It follows the running gesture through `live`; the
/// explanation it counts pins in stays keyed on the committed draft.
#[derive(MemoProps)]
struct BasicsProps<'a> {
    subject: ThemeSubject<'a>,
    live: &'a Tracked<Option<Arc<ThemeDef>>>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
    /// The library listing, whose packs and app-icon sets the Icons section offers; none for the Apps panel, which has
    /// no Icons section.
    library: Option<&'a Tracked<crate::library::LibraryState>>,
    edits: Outbox<'a, SessionEdit>,
}

fn basics_view(props: &mut BasicsProps<'_>, ui: &mut Ui) {
    let BasicsProps { subject, live, read_only, refused, library, edits } = props;
    let explained = explained(ui.ctx(), subject);
    let layer = EditLayer::of(subject.theme(), subject.appearance, subject.app);
    let shown = (***live).as_deref().unwrap_or(subject.theme());
    let mut basics = Basics::new(shown, &explained, &layer, subject.appearance.size);
    if let Some(library) = library {
        basics = basics.packs(library.packs()).app_icon_sets(library.app_icon_sets());
    }
    if let Some(read_only) = *read_only {
        basics = basics.read_only(read_only);
    }
    if let Some(refusal) = &***refused {
        basics = basics.refused(refusal);
    }
    for edit in basics.show(ui) {
        edits.send(edit);
    }
}

fn apps_view(props: &mut BasicsProps<'_>, ui: &mut Ui) {
    let BasicsProps { subject, live, read_only, refused, edits, .. } = props;
    let explained = explained(ui.ctx(), subject);
    let layer = EditLayer::of(subject.theme(), subject.appearance, subject.app);
    let shown = (***live).as_deref().unwrap_or(subject.theme());
    let mut apps = Apps::new(shown, &explained, &layer, subject.appearance.size);
    if let Some(read_only) = *read_only {
        apps = apps.read_only(read_only);
    }
    if let Some(refusal) = &***refused {
        apps = apps.refused(refusal);
    }
    for edit in apps.show(ui) {
        edits.send(edit);
    }
}

/// What the Changes panel reads, and where it sends its reverts. The diff reads the committed draft and the saved
/// theme, so a running gesture builds nothing.
#[derive(MemoProps)]
struct ChangesProps<'a> {
    subject: ChangesSubject<'a>,
    companions: CompanionChangesSubject<'a>,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    refused: &'a Tracked<Option<Refusal>>,
    edits: Outbox<'a, SessionEdit>,
}

fn changes_view(props: &mut ChangesProps<'_>, ui: &mut Ui) {
    let ChangesProps { subject, companions, read_only, refused, edits } = props;
    let diff = changes(ui.ctx(), subject);
    let companion_diff = companion_changes(ui.ctx(), companions);
    let mut panel = Changes::new(&diff).companion_changes(&companion_diff);
    if let Some(read_only) = *read_only {
        panel = panel.read_only(read_only);
    }
    if let Some(refusal) = &***refused {
        panel = panel.refused(refusal);
    }
    for edit in panel.show(ui) {
        edits.send(edit);
    }
}

/// What the Library panel reads, and where it sends its actions.
#[derive(MemoProps)]
struct LibraryProps<'a> {
    state: &'a Tracked<crate::library::LibraryState>,
    actions: Outbox<'a, LibraryAction>,
}

fn library_view(props: &mut LibraryProps<'_>, ui: &mut Ui) {
    let LibraryProps { state, actions } = props;
    library::show(ui, state, actions);
}

/// What the Icons panel reads: the drafts and the saved pack, the library listing and packs, the registered app icon
/// names, the grid's pick and the last refusal; where it sends its edits and file actions.
#[derive(MemoProps)]
struct IconsProps<'a> {
    theme: &'a Tracked<Arc<ThemeDef>>,
    pack: &'a Tracked<Option<Arc<IconPackDef>>>,
    saved: &'a Tracked<Option<Arc<IconPackDef>>>,
    #[memo_props(hash = "a theme id: a string")]
    id: &'a ThemeId,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    library: &'a Tracked<crate::library::LibraryState>,
    icon_packs: &'a Tracked<Arc<IconPacks>>,
    app_names: AppIconNames,
    icon: &'a mut Tracked<Option<String>>,
    refusal: &'a Tracked<Option<IconRefusal>>,
    edits: Outbox<'a, SessionEdit>,
    actions: Outbox<'a, IconsAction>,
}

fn icons_view(props: &mut IconsProps<'_>, ui: &mut Ui) {
    let IconsProps { theme, pack, saved, id, read_only, library, icon_packs, app_names, icon, refusal, edits, actions } = props;
    let packs = library_with_draft(ui.ctx(), pack, icon_packs);
    let named = (***pack).as_ref().map(|pack| pack.id.clone());
    let panel = IconsPanel {
        theme: &***theme,
        pack: (***pack).as_deref(),
        saved: (***saved).as_deref(),
        packs,
        listed_name: named.as_ref().and_then(|named| library.pack_name(named)),
        used_by: named.as_ref().map_or(0, |named| library.naming(named, id)),
        app_names: &**app_names,
        read_only: *read_only,
        refusal: (***refusal).as_ref(),
    };
    let out = panel.show(ui, bind_tracked!(icon));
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
    saved: &'a Tracked<Option<Arc<AppIconSetDef>>>,
    #[memo_props(hash = "a theme id: a string")]
    id: &'a ThemeId,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
    library: &'a Tracked<crate::library::LibraryState>,
    app_icon_sets: &'a Tracked<Arc<AppIconSets>>,
    apps: &'a Tracked<Vec<SuiteApp>>,
    #[memo_props(hash = "an app id: a string")]
    running: Option<&'a AppId>,
    picked: &'a mut Tracked<Option<AppId>>,
    refusal: &'a Tracked<Option<AppIconRefusal>>,
    edits: Outbox<'a, SessionEdit>,
    actions: Outbox<'a, AppIconsAction>,
}

fn app_icons_view(props: &mut AppIconsProps<'_>, ui: &mut Ui) {
    let AppIconsProps { theme, set, saved, id, read_only, library, app_icon_sets, apps, running, picked, refusal, edits, actions } = props;
    let sets = library_with_draft(ui.ctx(), set, app_icon_sets);
    let named = (***set).as_ref().map(|set| set.id.clone());
    let panel = AppIconsPanel {
        theme: &***theme,
        set: (***set).as_deref(),
        saved: (***saved).as_deref(),
        sets,
        listed_name: named.as_ref().and_then(|named| library.app_icon_set_name(named)),
        used_by: named.as_ref().map_or(0, |named| library.naming_app_icons(named, id)),
        rows: app_rows(&***apps, (***set).as_deref(), *running, (***picked).as_ref()),
        picked: (***picked).clone(),
        read_only: *read_only,
        refusal: (***refusal).as_ref(),
    };
    let out = panel.show(ui);
    if let Some(app) = out.picked {
        ***picked = Some(app);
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
    #[memo_props(hash = "an app id: a string")]
    running: Option<&'a AppId>,
    picked: &'a Tracked<Option<AppId>>,
}

fn app_sheet_view(props: &mut AppSheetProps<'_>, ui: &mut Ui) {
    let AppSheetProps { set, apps, running, picked } = props;
    let rows = app_rows(&***apps, (***set).as_deref(), *running, (***picked).as_ref());
    AppIconSheet { rows: &rows, set: (***set).as_deref() }.show(ui);
}
