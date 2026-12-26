//! `AboutDialog`: Help > About in one window for every app, with the app's own data. Tabs About, Contributors and
//! Models, then Licenses when the app gives license texts, then the app's own tabs.

mod contributors;
mod credits;
pub(crate) mod featured;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use contributors::{CommitShare, ContributorSort, NameMode};
pub use credits::{AboutFact, AboutFeatured, AboutImage, AboutInfo, AboutLicense, AboutLink, Contributor, Credits, ModelCredit};

use super::section_list::SectionList;
use crate::buttons::{Button, IconButton, Link};
use crate::choice::Segmented;
use crate::contract::Gap;
use crate::contract::{
    Bind, CollectionEvent, ColumnEvent, ColumnSort, ColumnSpec, Entry, LeastHeight, LeastWidth, NoValue, Outcome, Props as _, Remember as _, Scroll,
    SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked,
};
use crate::dialog::{Dialog, DialogId, DialogOutput, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id};
use crate::display::{Divider, Picture, PictureSize, Shade, Text};
use crate::layout::RowAlign;
use crate::layout_components::Grid;
use crate::layout_components::{Row, Stack};
use crate::list::{ListRow, ThumbSize};
use crate::pickers::Select;
use crate::primitives::HAlign;
use crate::runtime::access::{Politeness, announce};
use crate::runtime::commands::{ClipItem, ClipboardHandle};
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::runtime::words::CommonWords;
use crate::sections::{DialogRole, FooterButton};
use crate::style::TypeRole;
use crate::table::Table;
use crate::tabs::{DialogTabLook, Tab, TabKind, TabStrip};
use crate::text::SelectableText;
use contributors::{Writer, sorted_indices};
use craft_behavior::{ColumnKey, ColumnWidth, EditEvent, IconId, Mixed, SelectionChange, keyed};
use craft_platform::clipboard::Written;
use craft_theme::{ControlSize, Mode, Variant};
use egui::{Response, Ui};
use featured::FeaturedRow;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

craft_ui::words! {
    /// The words of the About dialog. `{app}` is the application's name. The counted words give "1 PR" and "3 PRs".
    pub struct AboutWords {
        title: template "aboutDialog.title" = "About {app}";
        about_tab: "aboutDialog.tab" = "About";
        contributors_tab: "aboutDialog.contributors" = "Contributors";
        models_tab: "aboutDialog.models" = "Models";
        licenses_tab: "aboutDialog.licenses" = "Licenses";
        /// The hints of the four built-in tabs, shown under the pointer.
        about_hint: "aboutDialog.tabHint" = "Show the version and the links";
        contributors_hint: "aboutDialog.contributorsHint" = "Show the people who built this app";
        models_hint: "aboutDialog.modelsHint" = "Show the models that helped build this app";
        licenses_hint: "aboutDialog.licensesHint" = "Show the licenses of the code this app uses";
        /// The name of the Licenses tab's picker, which lists the licenses by name.
        license: "aboutDialog.license" = "License";
        /// The footer button of the listed layout ([`AboutLayout::Listed`]).
        close: "aboutDialog.close" = "Close";
        /// The small button beside the version line of the sidebar layout ([`AboutLayout::Sidebar`]).
        copy: "aboutDialog.copy" = "Copy";
        /// The tooltip of that button, and what it copies.
        copy_tip: "aboutDialog.copyTip" = "Copy the app name and version";
        /// Said to assistive technology after the copy.
        copied: "aboutDialog.copied" = "Version copied";
        /// Said to assistive technology when the fallback clipboard only queued the copy.
        copy_queued: "aboutDialog.copyQueued" = "Version copy requested";
        /// Said to assistive technology when the clipboard refuses the copy.
        copy_failed: "aboutDialog.copyFailed" = "Couldn't copy the version";
        /// The name of the sidebar layout's list of tabs.
        sections: "aboutDialog.sections" = "Sections";
        version: template "aboutDialog.version" = "Version {version}";
        show: "aboutDialog.show" = "Show";
        username: "aboutDialog.username" = "Username";
        display_name: "aboutDialog.displayName" = "Display name";
        real_name: "aboutDialog.realName" = "Real name";
        sort: "aboutDialog.sort" = "Sort";
        reverse: "aboutDialog.reverse" = "Reverse the order";
        view: "aboutDialog.view" = "View";
        part_of: "aboutDialog.partOf" = "Part of";
        grab_bag: "aboutDialog.grabBag" = "Grab bag";
        table: "aboutDialog.table" = "Table";
        /// `{contributors}` and `{commits}` are the counted phrases ("10 contributors", "41 commits").
        counts: template "aboutDialog.countLine" = "{contributors} · {commits}";
        contributor_count: count "aboutDialog.contributorCount" = "{n} contributor" | "{n} contributors";
        no_contributors: "aboutDialog.noContributors" = "No contributor data was built into this copy.";
        no_models: "aboutDialog.noModels" = "No model credits were built into this copy.";
        sort_name: "aboutDialog.sortName" = "Name (A–Z)";
        sort_prs: "aboutDialog.sortPrs" = "Merged PRs";
        sort_commits: "aboutDialog.sortCommits" = "Commits";
        sort_lines_added: "aboutDialog.sortLinesAdded" = "Lines added";
        sort_lines_deleted: "aboutDialog.sortLinesDeleted" = "Lines deleted";
        sort_line_delta: "aboutDialog.sortLineDelta" = "Line delta";
        sort_binary_added: "aboutDialog.sortBinaryAdded" = "Binary assets added";
        sort_binary_deleted: "aboutDialog.sortBinaryDeleted" = "Binary assets removed";
        sort_first: "aboutDialog.sortFirst" = "First commit";
        sort_last: "aboutDialog.sortLast" = "Last commit";
        head_name: "aboutDialog.headName" = "Name";
        head_prs: "aboutDialog.headPrs" = "PRs";
        head_lines_added: "aboutDialog.headLinesAdded" = "+LOC";
        head_lines_deleted: "aboutDialog.headLinesDeleted" = "−LOC";
        head_line_delta: "aboutDialog.headLineDelta" = "ΔLOC";
        head_binary_added: "aboutDialog.headBinaryAdded" = "+Bin";
        head_binary_deleted: "aboutDialog.headBinaryDeleted" = "−Bin";
        head_first: "aboutDialog.headFirst" = "First";
        head_last: "aboutDialog.headLast" = "Last";
        company: "aboutDialog.company" = "Company";
        model: "aboutDialog.model" = "Model";
        model_version: "aboutDialog.modelVersion" = "Version";
        commits: "aboutDialog.commits" = "Commits";
        share: "aboutDialog.share" = "% of all commits";
        lines: "aboutDialog.lines" = "Lines +/−";
        plus: template "aboutDialog.plus" = "+{count}";
        minus: template "aboutDialog.minus" = "−{count}";
        lines_range: template "aboutDialog.linesRange" = "+{added} / −{deleted}";
        under_one: template "aboutDialog.underOne" = "<{percent}";
        summary: template "aboutDialog.summary" = "@{login}: {prs}, {commits}, +{added} / −{deleted} lines (Δ {delta}), +{binAdded} / −{binDeleted} binary assets, {first} – {last}";
        prs: count "aboutDialog.prCount" = "{n} PR" | "{n} PRs";
        commit_count: count "aboutDialog.commitCount" = "{n} commit" | "{n} commits";
    }
}

/// The dialog's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AboutTab {
    /// The application's name, blurb and links.
    #[default]
    About,
    /// The contributors, as a grab bag of links or a table.
    Contributors,
    /// The credited AI models.
    Models,
    /// The app's third-party license texts, shown after Models when the app gives any.
    Licenses,
    /// The app's own tab at this position in the app's tabs, shown after Models and Licenses.
    App(u8),
}

/// How the About tab lays out the app's [`AboutInfo`], and the dialog's footer button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AboutLayout {
    /// The mark and the app's name centred, the blurb and the version, then the community button and the link row
    /// centred, then the built-with line faint, the blocks set apart by the section gap; OK closes.
    #[default]
    Centred,
    /// From the start edge, one item to a line: the app's name as a heading, the version, the blurb, the community
    /// link and then the other links in their order, the built-with line as a faint caption, the links set apart from
    /// the lines above and below them by the item gap; Close closes.
    Listed,
    /// A wide dialog from the start edge: the mark beside the app's name as a heading and the muted version, the blurb
    /// with the built-with line as a caption under it, "Part of" with the suite's logo when it has one, then the
    /// community button and the other links as buttons in a row that wraps, every one starting at the same edge;
    /// Close closes.
    Branded,
    /// One column, as DeckCraft's About: the mark large, the app's name as a heading and the version muted under it;
    /// then each line of the blurb; then the community link and the other links, one to a line; then the built-with
    /// line as a faint caption, the four blocks set apart by the item gap; Close closes. [`AboutColumn`] says how the
    /// column's lines stand.
    Column,
    /// Side navigation: a tinted column at the start edge with the app's mark over the tabs as a list (arrow keys
    /// move, the list takes focus), and the shown tab beside it. The About tab reads the name as a heading, the
    /// version with a small Copy button, the blurb, the [featured rows](AboutInfo::featured) as large link rows, then
    /// the community link and the links as label and value rows ([`AboutLink::term`]) and the
    /// [facts](AboutInfo::facts). A wide dialog; Close closes.
    Sidebar,
}

/// How [`AboutLayout::Column`]'s lines stand ([`AboutDialog::column`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AboutColumn {
    /// Every line centred, the mark large, the community link and the other links as links.
    #[default]
    Centred,
    /// From the start edge, one block under another in a dialog as wide as its content: the app's mark, the name as a
    /// heading with the version and the blurb under it, the community button across the body, the links one to a line
    /// with their icons, the built-with line as a faint caption. FilmCraft's About, as production drew it.
    Start,
}

/// Which pages the dialog has ([`AboutDialog::pages`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AboutPages {
    /// About, Contributors and Models, Licenses with licenses, then the app's tabs, under a tab strip; OK or Close
    /// closes.
    #[default]
    Tabbed,
    /// The About page alone, with no tab strip and no closing footer button: the title row's close x and Escape close
    /// it, and the app's button ([`AboutDialog::action`]) is the footer's only one. LoopCraft's About, as production
    /// drew it.
    Single,
}

/// A tab the app adds after Models and Licenses: a name for the hosted dialog's `tab` field, a title and a body.
///
/// The body is `Send` because a [`HostedAbout`] lives on the dialog stack, which needs its dialogs `Send`.
pub struct AboutAppTab {
    name: &'static str,
    title: Label,
    hint: Option<Label>,
    body: Box<dyn FnMut(&mut Ui) + Send>,
}

impl AboutAppTab {
    /// A tab named `name` in the hosted dialog's `tab` field, titled `title`, whose content `body` draws.
    pub fn new(name: &'static str, title: impl Into<Label>, body: impl FnMut(&mut Ui) + Send + 'static) -> Self {
        AboutAppTab { name, title: title.into(), hint: None, body: Box::new(body) }
    }

    /// The hint the tab shows under the pointer in a tab strip; none by default. The list of [`AboutLayout::Sidebar`]
    /// shows no hints.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<Label>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

/// The sidebar About's rows: the term, then its value.
const TERM_COLUMNS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::fill(1.0)];

/// The height of the sidebar layout's body, the same on every tab: just under half the wide dialog's width, or what a
/// short window leaves between the title and the footer.
fn sidebar_height(ui: &Ui) -> f32 {
    let env = Env::of(ui);
    let size = &env.tokens.size;
    let frame = 4.0 * size.dialog.button_height.max(size.control.md);
    (size.dialog.wide * 0.48).min(ui.ctx().content_rect().height() * 0.9 - frame).max(2.0 * size.dialog.button_height)
}

/// What the dialog keeps while it is open, in its container's slot.
#[derive(Clone, Debug, Default, PartialEq)]
struct View {
    tab: AboutTab,
    names: NameMode,
    sort: ContributorSort,
    descending: bool,
    /// The contributors show as a table; the grab bag of name links otherwise.
    table: bool,
    /// The position of the license the Licenses tab shows.
    license: usize,
}

/// The Models table's columns, the first of which holds the row label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModelColumn {
    Company,
    Model,
    Version,
    Commits,
    Share,
    Lines,
}

impl ModelColumn {
    const ALL: [ModelColumn; 6] =
        [ModelColumn::Company, ModelColumn::Model, ModelColumn::Version, ModelColumn::Commits, ModelColumn::Share, ModelColumn::Lines];

    fn key(self) -> ColumnKey {
        ColumnKey::new(match self {
            ModelColumn::Company => "company",
            ModelColumn::Model => "model",
            ModelColumn::Version => "version",
            ModelColumn::Commits => "commits",
            ModelColumn::Share => "share",
            ModelColumn::Lines => "lines",
        })
    }

    fn head(self, words: &AboutWords) -> Label {
        match self {
            ModelColumn::Company => words.company.clone(),
            ModelColumn::Model => words.model.clone(),
            ModelColumn::Version => words.model_version.clone(),
            ModelColumn::Commits => words.commits.clone(),
            ModelColumn::Share => words.share.clone(),
            ModelColumn::Lines => words.lines.clone(),
        }
    }

    fn numeric(self) -> bool {
        matches!(self, ModelColumn::Commits | ModelColumn::Share | ModelColumn::Lines)
    }

    /// The cell text of a column that is not the label column; `total` counts every commit.
    fn cell(self, model: &ModelCredit, total: u64, writer: &Writer<'_>) -> String {
        match self {
            ModelColumn::Company => model.company.to_string(),
            ModelColumn::Model => model.model.to_string(),
            ModelColumn::Version => model.version.to_string(),
            ModelColumn::Commits => writer.count(model.commits),
            ModelColumn::Share => writer.share(model.commits, total),
            ModelColumn::Lines => writer.lines(model),
        }
    }
}

/// What the dialog reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct AboutOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The URL of the link, the community button or the contributor activated in this pass. The dialog opens it
    /// itself only under [`open_links`](AboutDialog::open_links); otherwise the app does.
    pub link: Option<String>,
    /// True in the pass the app's footer button ([`AboutDialog::action`]) was activated.
    pub action: bool,
}

impl Outcome for AboutOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Help > About: tabs About, Contributors and Models over the app's [`AboutInfo`] and [`Credits`], with an OK button.
///
/// - **About.** The app's mark when it has one, the blurb, the version, the community button and the link row
///   centred, then "Part of" with the suite's logo when it has one, the built-with line faint; or, with
///   [`AboutLayout::Listed`], the name, version, blurb and links one to a line, and Close for OK; or, with
///   [`AboutLayout::Column`], the mark, name, version and blurb, the community button and the links one to a line,
///   and Close; or, with [`AboutLayout::Branded`], the mark beside the name and version, the blurb and the built-with
///   line, "Part of" with the suite's logo, and the community button and the links as buttons in a wrapping row,
///   and Close.
/// - **Contributors.** Show (Username, Display name, Real name), Sort (the list, with a button to reverse) and View
///   (Grab bag or Table). The grab bag flows the names as links to contributor profiles, when available, and the
///   link's tooltip is the summary. The table has every figure; a
///   header press sorts by its column, activating a row (Enter or a double click) opens the profile URL, and the
///   row's tooltip is the summary.
/// - **Models.** A table of the credited models with their commits, share of all commits and lines.
/// - **Licenses.** Shown only when the app gives [`AboutLicense`]s ([`licenses`](AboutDialog::licenses)): a License
///   picker that lists them by name when there are several, then the picked license's full text, monospace and
///   selectable, in a vertically scrolling stack.
/// - **App tabs.** The app's own [`AboutAppTab`]s ([`app_tabs`](AboutDialog::app_tabs)) follow Models and Licenses,
///   each body in a vertically scrolling stack.
///
/// The name mode, the sort order, the view and the picked license are kept in the dialog's container while it is open,
/// and so is the tab unless [`tab`](AboutDialog::tab) binds it. Links are reported in [`AboutOutput::link`] and never
/// opened from here, unless [`open_links`](AboutDialog::open_links) has the dialog open them itself. Enter and Escape
/// close the dialog.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct AboutDialog<'a> {
    info: &'a AboutInfo,
    credits: &'a Credits,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Binds the shown tab to `tab`; the dialog opens on it.
    #[prop]
    tab: Option<Bind<'a, AboutTab>>,
    /// The third-party license texts the Licenses tab shows; without any the dialog has no Licenses tab.
    #[prop]
    licenses: Option<&'a [AboutLicense]>,
    /// The app's own tabs, shown after Models and Licenses.
    #[prop]
    app_tabs: Option<&'a mut [AboutAppTab]>,
    /// How the About tab lays out the info, and the footer button that goes with it.
    #[prop]
    layout: AboutLayout,
    /// How the column layout's lines stand ([`AboutLayout::Column`]).
    #[prop]
    column: AboutColumn,
    /// Which pages the dialog has: the tabbed pages by default, or the About page alone ([`AboutPages::Single`]).
    #[prop]
    pages: AboutPages,
    /// Whether the dialog opens an activated link itself (`request_open`); off by default, when the app opens the
    /// link it reads from [`AboutOutput::link`]. A link is reported either way.
    #[prop]
    open_links: bool,
    /// One app button in the footer beside OK or Close, in the platform's order; it does not close the dialog. The app
    /// builds it as a [`DialogRole::Other`] button.
    #[prop(into)]
    action: Option<FooterButton>,
    /// Whether the dialog is a tool window that leaves the app usable behind it (`Dialog::modeless`); modal by default.
    #[prop]
    modeless: bool,
}

impl<'a> AboutDialog<'a> {
    /// The dialog over `info` and `credits`, opening on the About tab.
    pub fn new(info: &'a AboutInfo, credits: &'a Credits) -> Self {
        AboutDialog {
            info,
            credits,
            open: None,
            tab: None,
            licenses: None,
            app_tabs: None,
            layout: AboutLayout::default(),
            column: AboutColumn::default(),
            pages: AboutPages::default(),
            open_links: false,
            action: None,
            modeless: false,
        }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> AboutOutput {
        let AboutDialog { info, credits, open, tab, licenses, mut app_tabs, layout, column, pages, open_links, action, modeless } = self;
        let single = pages == AboutPages::Single;
        // The app's button reports and leaves the dialog open; it stands with the other outcomes in the footer's order.
        let action = action.map(|button| button.stays_open(true));
        let licenses = licenses.unwrap_or_default();
        // The strip shows the titles while the body draws a tab, so it reads its own copy of them.
        let app_titles: Vec<(Label, Option<Label>)> =
            app_tabs.as_deref().unwrap_or_default().iter().map(|app| (app.title.clone(), app.hint.clone())).collect();
        let env = Env::of(ui);
        let words = env.words::<AboutWords>();
        let common = env.words::<CommonWords>();
        let dates = env.dates();
        let writer = Writer { format: env.format(), dates: &dates, words: &words };
        let title = Label::from(words.title.fill(&[("app", info.app_name.as_str())]));
        let link = RefCell::new(None);
        let shown_at = Shown { words: &words, writer: &writer, info, credits, licenses, layout, column, wide: false, open_links, link: &link };

        let mut tab = tab;
        let view = RefCell::new(View::default());
        let button = match layout {
            AboutLayout::Centred => common.ok.clone(),
            AboutLayout::Listed | AboutLayout::Column | AboutLayout::Branded | AboutLayout::Sidebar => words.close.clone(),
        };
        // OK or Close is the first button given, the app's button the second (`DialogOutput::picked` counts in this order);
        // the single page gives no closing button, so the app's is the first.
        let closing = (!single).then(|| FooterButton::new(button, DialogRole::Accept));
        let action_at = usize::from(closing.is_some());
        let buttons = closing.into_iter().chain(action);
        let mut dialog = Dialog::new(title.clone()).automation_key("about").collection_body().close_on_enter(true).buttons(buttons);
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        if modeless {
            dialog = dialog.modeless();
        }
        // The listed layout is a wide dialog, as WordCraft's About, whose tabs hold the credit tables. The column
        // layout is narrow on its About tab and as wide on the tabs that hold a table or a license text, as
        // FilmCraft's production sized it: its body asks for that width in the pass that shows the tab.
        if matches!(layout, AboutLayout::Listed | AboutLayout::Branded | AboutLayout::Sidebar) {
            dialog = dialog.least_width(LeastWidth::WideDialog);
        }
        let shown_dialog = dialog.show(ui, |ui, cx| {
            let mut kept = if cx.appeared() { View::default() } else { cx.memory::<View>().clone() };
            // A bound tab is the caller's each pass, so a tab set from outside shows on the next pass.
            if let Some(bind) = tab.as_mut()
                && let Some(Mixed::Same(held)) = bind.reborrow().read(cx)
            {
                kept.tab = held;
            }
            if single {
                kept.tab = AboutTab::About;
            }
            let before = kept.tab;
            // The column layout is as narrow as its About tab, as DeckCraft's; its credit tables open as wide as the
            // listed layout's, so their toolbars and columns show whole.
            let credits = layout == AboutLayout::Column && matches!(kept.tab, AboutTab::Contributors | AboutTab::Models | AboutTab::Licenses);
            let shown = Shown { wide: matches!(layout, AboutLayout::Listed | AboutLayout::Branded | AboutLayout::Sidebar) || credits, ..shown_at };
            *view.borrow_mut() = kept;
            let mut content = |ui: &mut Ui| {
                let tab = view.borrow().tab;
                let app = match tab {
                    AboutTab::App(at) => app_tabs.as_deref_mut().and_then(|tabs| tabs.get_mut(usize::from(at))),
                    _ => None,
                };
                match (tab, app) {
                    (AboutTab::Contributors, _) => shown.contributors(ui, &view),
                    (AboutTab::Models, _) => shown.models(ui),
                    (AboutTab::Licenses, _) if !shown.licenses.is_empty() => shown.licenses(ui, &view),
                    (AboutTab::App(_), Some(app)) => {
                        Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| (app.body)(ui));
                    }
                    // An app tab past the given ones, and Licenses without licenses, show About.
                    _ => shown.about(ui),
                }
            };
            if layout == AboutLayout::Sidebar && !single {
                // One height for every tab, so the list stays under the pointer while the tabs change.
                let height = sidebar_height(ui);
                Row::new()
                    .fill_width()
                    .room_height(height)
                    .least_height(LeastHeight::Points(height))
                    .show(ui, |ui, _| shown.sidebar(ui, &title, &app_titles, &view, &mut content));
            } else {
                // The section gap sets the tab strip apart from the shown tab's content; the single page has no strip.
                let body = Stack::new().gap(Gap::Section).fill_width();
                let body = if single { body } else { body.header(|ui, _| shown.tabs(ui, &title, &app_titles, &view)) };
                let body = if credits { body.least_width(LeastWidth::WideDialog) } else { body };
                body.show(ui, |ui, _| content(ui));
            }
            let picked = view.borrow().tab;
            if picked != before
                && let Some(bind) = tab.as_mut()
            {
                let name: Arc<str> = Arc::from(title.as_str());
                let _ = bind.reborrow().write(cx, &EditEvent::set(Mixed::Same(before), picked, name, None));
            }
            *cx.memory::<View>() = view.borrow().clone();
        });
        let DialogOutput { response, closed, picked, .. } = shown_dialog.output;
        AboutOutput { response, closed, link: link.into_inner(), action: picked == Some(action_at) }
    }
}

/// A listed tab: its key, its title and the hint it shows under the pointer.
type TabEntry = (AboutTab, Label, Option<Label>);

/// What the tabs read while the dialog shows them.
struct Shown<'s> {
    words: &'s AboutWords,
    writer: &'s Writer<'s>,
    info: &'s AboutInfo,
    credits: &'s Credits,
    licenses: &'s [AboutLicense],
    layout: AboutLayout,
    column: AboutColumn,
    /// The dialog is at its wide size this pass: a table measured at the narrow size measures again.
    wide: bool,
    /// Whether an activated link is opened here as well as reported.
    open_links: bool,
    /// The link activated in this pass, reported in [`AboutOutput::link`].
    link: &'s RefCell<Option<String>>,
}

impl Shown<'_> {
    /// A link, the community button or a contributor was activated: report its URL (`None` for a contributor without a
    /// profile) and, under `open_links`, open it.
    fn activate(&self, ui: &Ui, url: Option<&str>) {
        if self.open_links
            && let Some(url) = url
        {
            craft_ui::runtime::open::request_open(ui.ctx(), craft_ui::runtime::open::OpenRequest::url(url, true));
        }
        *self.link.borrow_mut() = url.map(str::to_owned);
    }

    /// The tabs: the three built in, Licenses when there are licenses, then one per app tab of `app`'s title and hint.
    fn tab_list(&self, app: &[(Label, Option<Label>)]) -> Vec<TabEntry> {
        let words = self.words;
        let mut tabs = vec![
            (AboutTab::About, words.about_tab.clone(), Some(words.about_hint.clone())),
            (AboutTab::Contributors, words.contributors_tab.clone(), Some(words.contributors_hint.clone())),
            (AboutTab::Models, words.models_tab.clone(), Some(words.models_hint.clone())),
        ];
        if !self.licenses.is_empty() {
            tabs.push((AboutTab::Licenses, words.licenses_tab.clone(), Some(words.licenses_hint.clone())));
        }
        tabs.extend(
            app.iter().enumerate().filter_map(|(at, (title, hint))| u8::try_from(at).ok().map(|at| (AboutTab::App(at), title.clone(), hint.clone()))),
        );
        tabs
    }

    /// The tab strip over [`tab_list`](Self::tab_list). Each tab shows its hint under the pointer. A pick of a tab is
    /// kept in `view`.
    fn tabs(&self, ui: &mut Ui, title: &Label, app: &[(Label, Option<Label>)], view: &RefCell<View>) {
        let tabs = self.tab_list(app);
        let source = keyed(&tabs[..], |tab: &TabEntry| tab.0).with_text(|tab| Cow::Borrowed(tab.1.as_str()));
        let shown = view.borrow().tab;
        // The strip sits in the stack's header, which is as tall as what it holds: it takes its tabs' height. The listed
        // layout's tabs are a strip of tab faces over a rule, as WordCraft's About had them; the centred and column
        // layouts' are the app's dialog categories (`DialogTabLook`), as its other tabbed dialogs show them.
        let kind = match self.layout {
            AboutLayout::Listed => TabKind::Panel,
            AboutLayout::Centred | AboutLayout::Column | AboutLayout::Branded | AboutLayout::Sidebar => Env::of(ui).get::<DialogTabLook>().kind(),
        };
        let out = TabStrip::new(title.clone()).kind(kind).shown(shown).natural_height(true).show_items(ui, &source, &mut |key, _| {
            let entry = tabs.iter().find(|tab| tab.0 == *key);
            let mut tab = Tab::new(entry.map_or_else(Label::default, |tab| tab.1.clone()));
            if let Some(hint) = entry.and_then(|tab| tab.2.clone()) {
                tab = tab.tooltip(hint);
            }
            // A built-in tab is keyed `about.tab.<name>` by its name in the hosted dialog's `tab` field.
            match TAB_NAMES.iter().find(|(known, _)| known == key) {
                Some((_, name)) => tab.automation_key(format!("about.tab.{name}")),
                None => tab,
            }
        });
        for event in out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(picked) = keys.last()
            {
                view.borrow_mut().tab = *picked;
            }
        }
    }

    /// The version line, with the app's version in the scope's language.
    fn version_line(&self, ui: &Ui) -> String {
        let version = Env::of(ui).view().resolve(&self.info.version);
        self.words.version.fill(&[("version", version.as_str())])
    }

    /// The version line in `shade`: selectable text, so the whole version (a nightly's build and commit too) can be
    /// selected and copied into a report. It wraps rather than cuts, so none of it is lost on a narrow dialog.
    fn version(&self, ui: &mut Ui, shade: Shade) {
        let line = self.version_line(ui);
        SelectableText::new(line.clone(), &line).multiline().shade(shade).id_salt("version").show(ui);
    }

    /// The sidebar layout: the tinted list of tabs, headed by the app's mark, beside the shown tab.
    fn sidebar(&self, ui: &mut Ui, title: &Label, app: &[(Label, Option<Label>)], view: &RefCell<View>, content: &mut dyn FnMut(&mut Ui)) {
        let tabs = self.tab_list(app);
        let source = keyed(&tabs[..], |tab: &TabEntry| tab.0).with_text(|tab| Cow::Borrowed(tab.1.as_str()));
        // A tab that is not listed (an app tab past the given ones, Licenses without licenses) shows About.
        let shown = Some(view.borrow().tab).filter(|shown| tabs.iter().any(|tab| tab.0 == *shown)).unwrap_or(AboutTab::About);
        let dark = Env::of(ui).view().mode() == Mode::Dark;
        let mark = self.info.mark.clone();
        // The credit, license and app tabs scroll in parts of their own; About scrolls as a whole in a small window.
        let picked = SectionList::new(self.words.sections.clone(), &source, shown)
            .body_label(title.clone())
            .tinted()
            .fixed_body(shown != AboutTab::About)
            .head(|ui| {
                if let Some(mark) = &mark {
                    Picture::svg(mark.label.clone(), mark.source(dark)).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui);
                }
            })
            .show(
                ui,
                |key| {
                    let label = tabs.iter().find(|tab| tab.0 == *key).map_or_else(Label::default, |tab| tab.1.clone());
                    let row = ListRow::new(label).strong(*key == shown);
                    match TAB_NAMES.iter().find(|(known, _)| known == key) {
                        Some((_, name)) => row.automation_key(format!("about.tab.{name}")),
                        None => row,
                    }
                },
                |ui| content(ui),
            );
        if let Some(picked) = picked {
            view.borrow_mut().tab = picked;
        }
    }

    /// The text Copy puts on the clipboard: the app's name and the version line.
    fn version_text(&self, ui: &Ui) -> String {
        format!("{} {}", Env::of(ui).view().resolve(&self.info.app_name).as_str(), self.version_line(ui))
    }

    /// The About tab of the sidebar layout.
    fn about_sidebar(&self, ui: &mut Ui) {
        let (words, info) = (self.words, self.info);
        Stack::new().gap(Gap::Section).fill_width().show(ui, |ui, _| {
            Stack::new().fill_width().show(ui, |ui, _| {
                Text::new(info.app_name.clone()).role(TypeRole::Heading).show(ui);
                Row::new().align(RowAlign::Center).show(ui, |ui, _| {
                    self.version(ui, Shade::Muted);
                    let copy = Button::new(words.copy.clone()).size(ControlSize::Sm).tooltip(words.copy_tip.clone()).id_salt("copy").show(ui);
                    if clicked(&copy) {
                        let text = self.version_text(ui);
                        let clipboard = ClipboardHandle::of(ui.ctx());
                        match clipboard.offer(&[ClipItem::Text(Arc::from(text.as_str()))]) {
                            Ok(Written::Written) if clipboard.is_queued() => {
                                announce(ui.ctx(), words.copy_queued.as_str(), Politeness::Polite);
                            }
                            Ok(Written::Written) => announce(ui.ctx(), words.copied.as_str(), Politeness::Polite),
                            // Synthetic input writes nothing: the clipboard keeps what the user copied, so nothing is said.
                            Ok(Written::Fenced) => {}
                            Err(_) => announce(ui.ctx(), words.copy_failed.as_str(), Politeness::Assertive),
                        }
                    }
                });
                Text::new(info.blurb.clone()).show(ui);
            });
            if !info.featured.is_empty() {
                Stack::new().fill_width().show(ui, |ui, _| {
                    for (at, item) in info.featured.iter().enumerate() {
                        let row = FeaturedRow::new(item.title.clone(), item.description.clone(), item.address.clone(), item.url.clone())
                            .icon(item.icon.clone())
                            .sizing(Sizing::FillWidth)
                            .id_salt(("featured", at))
                            .show(ui);
                        if clicked(&row) {
                            self.activate(ui, Some(&item.url));
                        }
                    }
                });
            }
            let links: Vec<(usize, &AboutLink)> = info.community.iter().chain(info.links.iter()).enumerate().collect();
            if !links.is_empty() || !info.facts.is_empty() {
                Grid::new(&TERM_COLUMNS).gap(Gap::Section).show(ui, |ui, _| {
                    for &(at, item) in &links {
                        let term = item.term.clone().unwrap_or_default();
                        Text::new(term).shade(Shade::Muted).show(ui);
                        if clicked(&Link::new(item.label.clone()).id_salt(("link", at)).show(ui)) {
                            self.activate(ui, Some(&item.url));
                        }
                    }
                    for (at, fact) in info.facts.iter().enumerate() {
                        Text::new(fact.label.clone()).shade(Shade::Muted).show(ui);
                        let value = Env::of(ui).view().resolve(&fact.value);
                        SelectableText::new(value.clone(), value.as_str()).multiline().id_salt(("fact", at)).show(ui);
                    }
                });
            }
        });
    }

    /// The About tab, laid out as [`AboutLayout`] says.
    fn about(&self, ui: &mut Ui) {
        let (words, info) = (self.words, self.info);
        if self.layout == AboutLayout::Sidebar {
            self.about_sidebar(ui);
            return;
        }
        if self.layout == AboutLayout::Listed {
            // Three blocks set apart by the item gap, as WordCraft's About spaced them: the name, version and blurb; the
            // links; the built-with line.
            Stack::new().gap(Gap::Item).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Text::new(info.app_name.clone()).role(TypeRole::Heading).show(ui);
                    self.version(ui, Shade::Normal);
                    Text::new(info.blurb.clone()).show(ui);
                });
                Stack::new().show(ui, |ui, _| {
                    for (at, item) in info.community.iter().chain(info.links.iter()).enumerate() {
                        if clicked(&Link::new(item.label.clone()).id_salt(("link", at)).show(ui)) {
                            self.activate(ui, Some(&item.url));
                        }
                    }
                });
                Text::new(info.built_with.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            });
            return;
        }
        let dark = Env::of(ui).view().mode() == Mode::Dark;
        if self.layout == AboutLayout::Branded {
            self.branded(ui, dark);
            return;
        }
        if self.layout == AboutLayout::Column {
            match self.column {
                AboutColumn::Centred => self.column(ui, dark),
                AboutColumn::Start => self.column_start(ui, dark),
            }
            return;
        }
        // Four blocks set apart by the section gap: the blurb and version at the start edge, the community button and
        // the link row each centred across the body, the built-with line at the start edge. The app's mark, when it has
        // one, is centred above them, and "Part of" with the suite's logo, when it has one, follows the link row.
        Stack::new().gap(Gap::Section).fill_width().show(ui, |ui, _| {
            if let Some(mark) = &info.mark {
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    Picture::svg(mark.label.clone(), mark.source(dark)).extent(PictureSize::Thumb(ThumbSize::Small)).show(ui);
                });
            }
            Stack::new().show(ui, |ui, _| {
                Text::new(info.blurb.clone()).show(ui);
                self.version(ui, Shade::Normal);
            });
            if let Some(community) = &info.community {
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    if clicked(&Button::new(community.label.clone()).variant(Variant::PRIMARY).id_salt("community").show(ui)) {
                        self.activate(ui, Some(&community.url));
                    }
                });
            }
            if !info.links.is_empty() {
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    for (at, item) in info.links.iter().enumerate() {
                        // A dot sets apart two text links; a link with an icon is a button of its own.
                        if at > 0 && item.icon.is_none() && info.links.get(at - 1).is_some_and(|previous| previous.icon.is_none()) {
                            Text::new("·").shade(Shade::Faint).show(ui);
                        }
                        let activated = if let Some(icon) = &item.icon {
                            clicked(&Button::new(item.label.clone()).icon(icon.clone()).variant(Variant::GHOST).id_salt(("link", at)).show(ui))
                        } else {
                            clicked(&Link::new(item.label.clone()).id_salt(("link", at)).show(ui))
                        };
                        if activated {
                            self.activate(ui, Some(&item.url));
                        }
                    }
                });
            }
            if let Some(logo) = &info.part_of {
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    Text::new(words.part_of.clone()).shade(Shade::Muted).show(ui);
                    Picture::svg(logo.label.clone(), logo.source(dark)).show(ui);
                });
            }
            Text::new(info.built_with.clone()).shade(Shade::Faint).show(ui);
        });
    }

    /// The About tab in [`AboutLayout::Column`]: every line centred, the blocks set apart by the item gap.
    fn column(&self, ui: &mut Ui, dark: bool) {
        let info = self.info;
        let centred = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
            Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| add(ui));
        };
        Stack::new().gap(Gap::Item).fill_width().show(ui, |ui, _| {
            Stack::new().fill_width().show(ui, |ui, _| {
                if let Some(mark) = &info.mark {
                    centred(ui, &mut |ui| {
                        Picture::svg(mark.label.clone(), mark.source(dark)).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui);
                    });
                }
                centred(ui, &mut |ui| {
                    Text::new(info.app_name.clone()).role(TypeRole::Heading).show(ui);
                });
                centred(ui, &mut |ui| {
                    self.version(ui, Shade::Muted);
                });
            });
            // Each line of the blurb is centred on its own: wrapped text keeps to the start edge.
            Stack::new().fill_width().show(ui, |ui, _| {
                for line in info.blurb.as_str().lines() {
                    centred(ui, &mut |ui| {
                        Text::new(line.to_owned()).show(ui);
                    });
                }
            });
            Stack::new().fill_width().show(ui, |ui, _| {
                for (at, item) in info.community.iter().chain(info.links.iter()).enumerate() {
                    centred(ui, &mut |ui| {
                        if clicked(&Link::new(item.label.clone()).id_salt(("link", at)).show(ui)) {
                            self.activate(ui, Some(&item.url));
                        }
                    });
                }
            });
            centred(ui, &mut |ui| {
                Text::new(info.built_with.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            });
        });
    }

    /// The About tab in [`AboutLayout::Column`] with [`AboutColumn::Start`]: blocks from the start edge set apart by the
    /// item gap: the mark; the name, version and blurb; the community button; the links; the built-with line.
    fn column_start(&self, ui: &mut Ui, dark: bool) {
        let info = self.info;
        Stack::new().gap(Gap::Item).fill_width().show(ui, |ui, _| {
            if let Some(mark) = &info.mark {
                Picture::svg(mark.label.clone(), mark.source(dark)).extent(PictureSize::Thumb(ThumbSize::Small)).show(ui);
            }
            Stack::new().show(ui, |ui, _| {
                Text::new(info.app_name.clone()).role(TypeRole::Heading).show(ui);
                self.version(ui, Shade::Normal);
                Text::new(info.blurb.clone()).show(ui);
            });
            if let Some(community) = &info.community {
                let mut button = Button::new(community.label.clone()).variant(Variant::PRIMARY).sizing(Sizing::FillWidth).align(HAlign::Start);
                if let Some(icon) = &community.icon {
                    button = button.icon(icon.clone());
                }
                if clicked(&button.id_salt("community").show(ui)) {
                    self.activate(ui, Some(&community.url));
                }
            }
            if !info.links.is_empty() {
                Stack::new().fill_width().show(ui, |ui, _| {
                    for (at, item) in info.links.iter().enumerate() {
                        let mut button = Button::new(item.label.clone()).variant(Variant::GHOST).sizing(Sizing::FillWidth).align(HAlign::Start);
                        if let Some(icon) = &item.icon {
                            button = button.icon(icon.clone());
                        }
                        if clicked(&button.id_salt(("link", at)).show(ui)) {
                            self.activate(ui, Some(&item.url));
                        }
                    }
                });
            }
            Text::new(info.built_with.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
        });
    }

    /// The About tab in [`AboutLayout::Branded`]: blocks from the start edge set apart by the section gap: the mark
    /// beside the name and version; the blurb and the built-with line; "Part of" with the suite's logo; the community
    /// button and the links as buttons in a row that wraps.
    fn branded(&self, ui: &mut Ui, dark: bool) {
        let info = self.info;
        Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                if let Some(mark) = &info.mark {
                    Picture::svg(mark.label.clone(), mark.source(dark)).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui);
                }
                Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                    Text::new(info.app_name.clone()).role(TypeRole::Heading).show(ui);
                    self.version(ui, Shade::Muted);
                });
            });
            Stack::new().fill_width().show(ui, |ui, _| {
                Text::new(info.blurb.clone()).show(ui);
                Text::new(info.built_with.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            });
            if let Some(logo) = &info.part_of {
                Row::new().show(ui, |ui, _| {
                    Text::new(self.words.part_of.clone()).shade(Shade::Muted).show(ui);
                    Picture::svg(logo.label.clone(), logo.source(dark)).show(ui);
                });
            }
            if info.community.is_some() || !info.links.is_empty() {
                Row::new().fill_width().wrap(true).show(ui, |ui, _| {
                    for (at, item) in info.community.iter().chain(info.links.iter()).enumerate() {
                        let variant = if at == 0 && info.community.is_some() { Variant::PRIMARY } else { Variant::SECONDARY };
                        let mut button = Button::new(item.label.clone()).id_salt(("about-action", at)).variant(variant);
                        if let Some(icon) = &item.icon {
                            button = button.icon(icon.clone());
                        }
                        if clicked(&button.show(ui)) {
                            self.activate(ui, Some(&item.url));
                        }
                    }
                });
            }
        });
    }

    /// The Contributors tab: the controls, the counts line and the table.
    fn contributors(&self, ui: &mut Ui, view: &RefCell<View>) {
        let (words, writer) = (self.words, self.writer);
        let list: &[Contributor] = &self.credits.contributors;
        let mut work = view.borrow().clone();
        // The controls are keyed `about.credits.*`, beside the tabs' `about.tab.*`.
        let names = [
            Entry::new(NameMode::Username, words.username.clone()).full_key("about.credits.names.username"),
            Entry::new(NameMode::DisplayName, words.display_name.clone()).full_key("about.credits.names.displayName"),
            Entry::new(NameMode::RealName, words.real_name.clone()).full_key("about.credits.names.realName"),
        ];
        let views = [
            Entry::new(false, words.grab_bag.clone()).full_key("about.credits.grabBag"),
            Entry::new(true, words.table.clone()).full_key("about.credits.table"),
        ];
        let sorts: Vec<Entry<ContributorSort>> = ContributorSort::ALL.iter().map(|key| Entry::new(*key, key.labels(words).0.clone())).collect();
        // The tab takes the dialog's width, so its toolbar and its table spread over a wide dialog.
        Stack::new().fill_width().show(ui, |ui, _| {
            Row::new().wrap(true).show(ui, |ui, _| {
                Text::new(words.show.clone()).show(ui);
                Segmented::new(words.show.clone(), Bind::bound(&mut work.names), &names).show(ui);
                Divider::vertical().show(ui);
                Text::new(words.sort.clone()).show(ui);
                let before = work.sort;
                Select::new(words.sort.clone(), Bind::bound(&mut work.sort), &sorts).automation_key("about.credits.sort").show(ui);
                if work.sort != before {
                    work.descending = !work.sort.default_ascending();
                }
                let icon = IconId::new(if work.descending { "chevron_down" } else { "chevron_up" });
                if clicked(&IconButton::new(icon).label(words.reverse.clone()).automation_key("about.credits.reverse").show(ui)) {
                    work.descending = !work.descending;
                }
                Divider::vertical().show(ui);
                Segmented::new(words.view.clone(), Bind::bound(&mut work.table), &views).show(ui);
            });
            let (people, commits) = (list.len() as u64, self.credits.total_commits);
            let counts = words.counts.fill(&[
                ("contributors", &words.contributor_count.text(people, &writer.count(people))),
                ("commits", &words.commit_count.text(commits, &writer.count(commits))),
            ]);
            Text::new(counts).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            if list.is_empty() {
                Text::new(words.no_contributors.clone()).show(ui);
                return;
            }
            let order = sorted_indices(list, work.names, work.sort, !work.descending);
            let mode = work.names;
            if !work.table {
                // Each name is one link; a link that does not fit moves whole to the next line.
                // The column layout runs the names as one paragraph, a dim dot between each two, as FilmCraft's
                // production did; the others set each name apart.
                let paragraph = self.layout == AboutLayout::Column;
                Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| {
                    Row::new().wrap(true).gap(if paragraph { Gap::Inline } else { Gap::Section }).show(ui, |ui, _| {
                        for (shown, &at) in order.iter().enumerate() {
                            if paragraph && shown > 0 {
                                Text::new("\u{b7}").shade(Shade::Faint).show(ui);
                            }
                            let contributor = &list[at];
                            let name =
                                Link::new(contributor.name(mode).into_owned()).tooltip(writer.summary(contributor)).id_salt(("name", at)).show(ui);
                            if clicked(&name) {
                                self.activate(ui, contributor.profile.as_deref());
                            }
                        }
                    });
                });
                return;
            }
            let columns: Vec<ColumnSpec> = ContributorSort::ALL
                .iter()
                .map(|key| {
                    let width = if *key == ContributorSort::Name { ColumnWidth::fill(1.0) } else { ColumnWidth::Content };
                    let mut column = ColumnSpec::new(key.column(), key.labels(words).1.clone(), width).sortable().resizable();
                    if key.numeric() {
                        column = column.numeric();
                    }
                    if !key.default_ascending() {
                        column = column.first_descending();
                    }
                    column
                })
                .collect();
            let source = keyed(&order[..], |at: &usize| *at).with_text(|at| Cow::Owned(list[*at].name(mode).into_owned()));
            let by = if work.descending { ColumnSort::descending(work.sort.column()) } else { ColumnSort::ascending(work.sort.column()) };
            let out = Table::<usize>::new(words.contributors_tab.clone(), columns.clone())
                .select(SelectMode::Single)
                .sort(Some(by))
                // The rows are the credits named by `mode`: their measure holds while it does, whatever the order.
                .rows_stamp(mode as u64 | u64::from(self.wide) << 8)
                .show_items(ui, &source, &mut |key, icx| {
                    let contributor = &list[*key];
                    let mut row = ListRow::new(contributor.name(mode).into_owned())
                        .cells(icx.cells())
                        .striped(icx.row.striped)
                        .tooltip(writer.summary(contributor));
                    for sort in ContributorSort::ALL.iter().filter(|sort| **sort != ContributorSort::Name) {
                        row = row.cell(sort.column(), writer.cell(*sort, contributor));
                    }
                    row
                });
            for event in out.events {
                match event {
                    CollectionEvent::Column(ColumnEvent::Sort { key, descending, .. }) => {
                        if let Some(sort) = ContributorSort::of_column(&key) {
                            work.sort = sort;
                            work.descending = descending;
                        }
                    }
                    CollectionEvent::Activate(at) => {
                        self.activate(ui, list.get(at).and_then(|contributor| contributor.profile.as_deref()));
                    }
                    _ => {}
                }
            }
        });
        *view.borrow_mut() = work;
    }

    /// The Models tab.
    fn models(&self, ui: &mut Ui) {
        let (words, writer) = (self.words, self.writer);
        let models: &[ModelCredit] = &self.credits.models;
        if models.is_empty() {
            Text::new(words.no_models.clone()).show(ui);
            return;
        }
        let total = self.credits.share_total();
        let columns: Vec<ColumnSpec> = ModelColumn::ALL
            .iter()
            .map(|column| {
                let width = if *column == ModelColumn::Company { ColumnWidth::fill(1.0) } else { ColumnWidth::Content };
                let spec = ColumnSpec::new(column.key(), column.head(words), width).resizable();
                if column.numeric() { spec.numeric() } else { spec }
            })
            .collect();
        let order: Vec<usize> = (0..models.len()).collect();
        let source = keyed(&order[..], |at: &usize| *at).with_text(|at| Cow::Owned(models[*at].company.to_string()));
        let _ = Table::<usize>::new(words.models_tab.clone(), columns.clone()).select(SelectMode::None).rows_stamp(u64::from(self.wide)).show_items(
            ui,
            &source,
            &mut |key, icx| {
                let model = &models[*key];
                let mut row = ListRow::new(model.company.to_string()).cells(icx.cells()).striped(icx.row.striped);
                for column in ModelColumn::ALL.iter().filter(|column| **column != ModelColumn::Company) {
                    row = row.cell(column.key(), column.cell(model, total, writer));
                }
                row
            },
        );
    }

    /// The Licenses tab: the License picker when there are several licenses, then the picked license's text.
    fn licenses(&self, ui: &mut Ui, view: &RefCell<View>) {
        let words = self.words;
        let licenses = self.licenses;
        let mut work = view.borrow().clone();
        // A kept pick past the licenses given in this pass shows the first.
        if work.license >= licenses.len() {
            work.license = 0;
        }
        Stack::new().show(ui, |ui, _| {
            if licenses.len() > 1 {
                let entries: Vec<Entry<usize>> = licenses.iter().enumerate().map(|(at, license)| Entry::new(at, license.name.clone())).collect();
                Row::new().show(ui, |ui, _| {
                    Text::new(words.license.clone()).show(ui);
                    Select::new(words.license.clone(), Bind::bound(&mut work.license), &entries).show(ui);
                });
            }
            if let Some(license) = licenses.get(work.license) {
                Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| {
                    SelectableText::new(license.name.clone(), &license.text).multiline().mono().id_salt(("license", work.license)).show(ui);
                });
            }
        });
        *view.borrow_mut() = work;
    }
}

/// An [`AboutDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns, with the app's info and credits. A link the
/// user activates waits in [`take_link`](HostedAbout::take_link) until the app opens it, unless
/// [`open_links`](HostedAbout::open_links) has the dialog open it; the dialog answers `Ok(())` when it closes.
///
/// ```ignore
/// host.open(HostedAbout::new(info, credits));
/// // each pass: if let Some(url) = host.get_mut::<HostedAbout>().and_then(HostedAbout::take_link) { open_url(url) }
/// ```
pub struct HostedAbout {
    id: DialogId,
    info: AboutInfo,
    credits: Credits,
    tab: AboutTab,
    link: Option<String>,
    open: bool,
    licenses: Vec<AboutLicense>,
    app_tabs: Vec<AboutAppTab>,
    layout: AboutLayout,
    column: AboutColumn,
    pages: AboutPages,
    open_links: bool,
    /// The app's footer button ([`AboutDialog::action`]).
    action: Option<FooterButton>,
    /// The app's button was activated since the last [`take_action`](HostedAbout::take_action).
    acted: bool,
    /// The dialog leaves the app usable behind it ([`modeless`](HostedAbout::modeless)).
    modeless: bool,
    #[cfg(feature = "testing")]
    facts: crate::testing::StoryOutput,
}

impl HostedAbout {
    /// The dialog over `info` and `credits`, opening on the About tab.
    pub fn new(info: AboutInfo, credits: Credits) -> Self {
        HostedAbout {
            id: dialog_id(ABOUT_KEY),
            info,
            credits,
            tab: AboutTab::default(),
            link: None,
            open: true,
            licenses: Vec::new(),
            app_tabs: Vec::new(),
            layout: AboutLayout::default(),
            column: AboutColumn::default(),
            pages: AboutPages::default(),
            open_links: false,
            action: None,
            acted: false,
            modeless: false,
            #[cfg(feature = "testing")]
            facts: crate::testing::StoryOutput::default(),
        }
    }

    /// One app button in the footer beside OK or Close ([`AboutDialog::action`]); it leaves the dialog open, and
    /// [`take_action`](Self::take_action) reports it.
    #[must_use]
    pub fn action(mut self, button: impl Into<FooterButton>) -> Self {
        self.action = Some(button.into());
        self
    }

    /// Shows the dialog modelessly, as a tool window the app stays usable behind ([`AboutDialog::modeless`]); the
    /// default is modal.
    #[must_use]
    pub fn modeless(mut self) -> Self {
        self.modeless = true;
        self
    }

    /// Whether the app's button was activated since the last call, once.
    pub fn take_action(&mut self) -> bool {
        std::mem::take(&mut self.acted)
    }

    /// The license texts of the Licenses tab ([`AboutDialog::licenses`]); without any the dialog has no Licenses tab.
    #[must_use]
    pub fn licenses(mut self, licenses: impl IntoIterator<Item = AboutLicense>) -> Self {
        self.licenses = licenses.into_iter().collect();
        self
    }

    /// Adds an app tab after Models and Licenses.
    #[must_use]
    pub fn app_tab(mut self, tab: AboutAppTab) -> Self {
        self.app_tabs.push(tab);
        self
    }

    /// The tab the dialog opens on.
    #[must_use]
    pub fn tab(mut self, tab: AboutTab) -> Self {
        self.tab = tab;
        self
    }

    /// How the About tab lays out the info ([`AboutDialog::layout`]).
    #[must_use]
    pub fn layout(mut self, layout: AboutLayout) -> Self {
        self.layout = layout;
        self
    }

    /// How the column layout's lines stand ([`AboutDialog::column`]).
    #[must_use]
    pub fn column(mut self, column: AboutColumn) -> Self {
        self.column = column;
        self
    }

    /// Which pages the dialog has ([`AboutDialog::pages`]).
    #[must_use]
    pub fn pages(mut self, pages: AboutPages) -> Self {
        self.pages = pages;
        self
    }

    /// Whether the dialog opens an activated link itself ([`AboutDialog::open_links`]); off by default, when the app
    /// opens what [`take_link`](Self::take_link) gives.
    #[must_use]
    pub fn open_links(mut self, on: bool) -> Self {
        self.open_links = on;
        self
    }

    /// The URL of the link the user activated since the last call, once. The app opens it, unless
    /// [`open_links`](Self::open_links) had the dialog open it.
    pub fn take_link(&mut self) -> Option<String> {
        self.link.take()
    }
}

/// The key of the hosted About dialog.
const ABOUT_KEY: &str = "help.about";

/// The tabs' names in the hosted dialog's `tab` field.
const TAB_NAMES: [(AboutTab, &str); 4] =
    [(AboutTab::About, "about"), (AboutTab::Contributors, "contributors"), (AboutTab::Models, "models"), (AboutTab::Licenses, "licenses")];

impl HostedAbout {
    /// The name of `tab` in the dialog's `tab` field: the app tabs' names as well as the ones built in. An app tab
    /// past the given ones, and Licenses without licenses, show About, so they are named so.
    fn tab_name(&self, tab: AboutTab) -> &str {
        if let AboutTab::App(at) = tab
            && self.pages == AboutPages::Tabbed
            && let Some(app) = self.app_tabs.get(usize::from(at))
        {
            return app.name;
        }
        TAB_NAMES.iter().find(|(known, _)| *known == tab && self.has(*known)).map_or("about", |(_, name)| *name)
    }

    /// The tab named `name` in the dialog's `tab` field; a name built in wins over an app tab's of the same name while
    /// the dialog shows that tab.
    fn tab_named(&self, name: &str) -> Option<AboutTab> {
        if let Some((tab, _)) = TAB_NAMES.iter().find(|(tab, known)| *known == name && self.has(*tab)) {
            return Some(*tab);
        }
        if self.pages == AboutPages::Single {
            return None;
        }
        let at = self.app_tabs.iter().position(|app| app.name == name)?;
        u8::try_from(at).ok().map(AboutTab::App)
    }

    /// Whether the dialog shows the built-in `tab`: the single page only About; else Licenses only with licenses, the
    /// others always.
    fn has(&self, tab: AboutTab) -> bool {
        match self.pages {
            AboutPages::Single => tab == AboutTab::About,
            _ => tab != AboutTab::Licenses || !self.licenses.is_empty(),
        }
    }
}

impl StackDialog for HostedAbout {
    type Result = ();

    fn confirm(&mut self, _: &egui::Context) -> Option<Self::Result> {
        Some(())
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({ "tab": self.tab_name(self.tab) }))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if field != "tab" {
            return Err(FieldRefusal::Unknown.message(field));
        }
        let picked = value.as_str().and_then(|name| self.tab_named(name));
        let Some(picked) = picked else { return Err(FieldRefusal::Rejects(&value).message(field)) };
        self.tab = picked;
        Ok(())
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn modeless(&self) -> bool {
        self.modeless
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = AboutDialog {
            info: &self.info,
            credits: &self.credits,
            open: Some(Bind::bound(&mut self.open)),
            tab: Some(Bind::bound(&mut self.tab)),
            licenses: Some(&self.licenses[..]),
            app_tabs: Some(&mut self.app_tabs[..]),
            layout: self.layout,
            column: self.column,
            pages: self.pages,
            open_links: self.open_links,
            action: self.action.clone(),
            modeless: self.modeless,
        }
        .show(ui);
        self.acted |= shown.action;
        #[cfg(feature = "testing")]
        {
            self.facts = crate::contract::Outcome::story_facts(&shown);
        }
        if let Some(link) = shown.link {
            self.link = Some(link);
        }
        shown.closed.map(|_| DialogResult::Ok(()))
    }

    fn key(&self) -> Option<&str> {
        Some(ABOUT_KEY)
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.facts.clone()
    }
}
