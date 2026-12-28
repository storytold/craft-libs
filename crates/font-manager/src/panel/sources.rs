//! The font sources, for a host's settings page: the built-in ones, the index URLs the user
//! added (never curated, and flagged when their file changed since it was added), adding one,
//! changing its address in place, and downloading them all again.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::sync::Arc;

use craft_host::{Host, Wake};
use craft_keymap::{Chord, Key};
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::buttons::{Button, Link};
use craft_ui::contract::{Bind, NoValue, Outcome, Politeness, Props as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::{Badge, Elide, Shade, Spinner, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{Notice, NoticeAction};
use craft_ui::primitives::Wrap;
use craft_ui::runtime::access::announce;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::keys;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::sections::Section;
use craft_ui::style::{TypeRole, Variant};
use craft_ui::text::{TextField, rename_field};
use egui::{Response, Ui};

use crate::index::FontSource;
use crate::panel::app::{FontsPanel, FontsPanelWords};
use crate::panel::browse::{FontsBrowseWords, issued_date, problem_text};
use crate::store::UserSource;

/// The address shown in the empty add-source field.
const ADDRESS_EXAMPLE: &str = "https://example.org/fonts/index.json";
/// What the store reports for a user source whose index has not been fetched yet: shown quietly, not as a failure.
const NOT_DOWNLOADED: &str = "not downloaded yet";
/// The most characters of an address that the store's errors repeat.
const ERROR_ADDRESS_CHARS: usize = 200;
/// An address of at most this many characters stays in an error as it is.
const SHORT_ADDRESS_CHARS: usize = 20;
/// The key that ends the change of an address without saving it.
const ESCAPE: Chord = Chord::plain(Key::Escape);

craft_ui::words! {
    /// The font sources' words, English by default.
    #[non_exhaustive]
    pub struct FontSourcesWords {
        title: "fontSources.title" = "Font sources";
        /// `{date}`: when the font list in use was issued.
        list_date: template "fontSources.listDate" = "Font list from {date}";
        /// `{n}` families.
        families: count "fontSources.families" = "{n} family" | "{n} families";
        remove: "fontSources.remove" = "Remove";
        /// `{source}`.
        remove_source: template "fontSources.removeSource" = "Remove {source}";
        /// `{source}`, `{address}`.
        remove_named_source: template "fontSources.removeNamedSource" = "Remove {source} at {address}";
        /// The accessible name of the address of a source without a name, which edits it. `{address}`.
        edit_address: template "fontSources.editAddress" = "{address}, edit address";
        /// The accessible name of a source's address, which edits it. `{address}`, `{source}`.
        edit_address_of: template "fontSources.editAddressOf" = "{address}, edit address of {source}";
        /// The tooltip of a source's address. `{address}`: the whole address.
        edit_address_tip: template "fontSources.editAddressTip" = "{address} (click to edit)";
        /// The name of the field a source's address is changed in. `{source}`.
        address_of: template "fontSources.addressOf" = "Address of {source}";
        /// A source's index is being read or downloaded for the first time.
        reading: "fontSources.reading" = "Reading the index…";
        not_curated: "fontSources.notCurated" = "Not curated";
        changed: "fontSources.changed" = "Changed since added";
        changed_note: "fontSources.changedNote" = "The index at this address isn't the one first downloaded from it. Check the source before installing from it.";
        add_a_source: "fontSources.addASource" = "Add a source";
        add: "fontSources.add" = "Add";
        index_address: "fontSources.indexAddress" = "Index address";
        add_warning: "fontSources.addWarning" = "A source you add isn't reviewed: add only indexes you trust. Every font is still checked against its index before it is used.";
        downloading: "fontSources.downloading" = "Downloading the sources…";
        update: "fontSources.update" = "Update sources";
        allow_to_update: "fontSources.allowToUpdate" = "Allow downloads to update";
        added: "fontSources.added" = "Added. It downloads once downloads are allowed.";
        /// Stands for a source's address in an error.
        this_address: "fontSources.thisAddress" = "this address";
        /// `{error}`.
        couldnt_add: template "fontSources.couldntAdd" = "The source couldn't be added: {error}";
        /// `{error}`.
        couldnt_change: template "fontSources.couldntChange" = "The address couldn't be changed: {error}";
        /// `{error}`.
        couldnt_remove: template "fontSources.couldntRemove" = "The source couldn't be removed: {error}";
    }
}

/// What the font sources report.
#[derive(Debug)]
#[non_exhaustive]
pub struct FontSourcesOutput {
    /// The section's response.
    pub response: Response,
}

impl Outcome for FontSourcesOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The rows of the user's sources, in the list's order.
#[derive(Default)]
pub(crate) struct SourceRows {
    rows: Vec<SourceRow>,
    /// The key the last row or edit got.
    last_key: u64,
}

/// The row of a source the user added.
struct SourceRow {
    url: String,
    /// Names the row's controls. It stays when the address changes, so a press that ends an edit reaches the button it
    /// began on.
    key: u64,
    edit: Option<AddressEdit>,
    /// The address takes the focus back from the field it was changed in.
    refocus: bool,
    /// Whether the address stood in the name's place in the last pass, and had the focus: it keeps the focus when an
    /// index gives the source a name.
    stood: Option<(bool, bool)>,
}

/// A source's address being changed.
struct AddressEdit {
    /// Names the field: each edit has a field of its own, without the typing of an earlier one.
    key: u64,
    draft: String,
    /// Why the store refused the draft.
    error: Option<String>,
    /// The field takes the focus: it just opened.
    focus: bool,
    /// Whether the field opened in the name's place. It stays there while the user types, also when an index gives the
    /// source a name.
    heads: Option<bool>,
}

impl SourceRows {
    fn new_key(&mut self) -> u64 {
        self.last_key += 1;
        self.last_key
    }

    /// Makes the rows those of `sources`, each source with the row it had.
    fn follow(&mut self, sources: &[UserSource]) {
        let mut old = std::mem::take(&mut self.rows);
        for source in sources {
            let row = match old.iter().position(|row| row.url == source.url) {
                Some(at) => old.swap_remove(at),
                None => SourceRow { url: source.url.clone(), key: self.new_key(), edit: None, refocus: false, stood: None },
            };
            self.rows.push(row);
        }
    }

    fn row(&mut self, key: u64) -> Option<&mut SourceRow> {
        self.rows.iter_mut().find(|row| row.key == key)
    }

    /// Opens the field for the address of the row `key`.
    fn open(&mut self, key: u64) {
        let edit = self.new_key();
        if let Some(row) = self.row(key) {
            row.edit = Some(AddressEdit { key: edit, draft: row.url.clone(), error: None, focus: true, heads: None });
        }
    }
}

/// What the user asked of a source's row, in the order a pass acts on them: leaving a field saves it before the press
/// that left it acts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RowAct {
    /// Put the address back; `refused` when injected input typed in the field.
    Cancel { refused: bool },
    /// Save the typed address; `keyed` when Enter asked, which keeps the focus in the row.
    Save { keyed: bool },
    /// Change the address in a field.
    Edit,
    /// Remove the source.
    Remove,
}

/// The font sources of `panel`: the built-in ones and the user's, whose addresses can be changed in place, a field to add
/// one, and Update. A host shows it in its settings.
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct FontSources<'a> {
    panel: &'a mut FontsPanel,
}

impl<'a> FontSources<'a> {
    /// The sources of `panel`.
    pub fn new(panel: &'a mut FontsPanel) -> Self {
        FontSources { panel }
    }

    /// Shows the sources; adding, changing, removing and updating act on the panel in this pass.
    pub fn show(self, ui: &mut Ui) -> FontSourcesOutput {
        let FontSources { panel } = self;
        let env = Env::of(ui);
        let words = env.words::<FontSourcesWords>();
        let browse = env.words::<FontsBrowseWords>();
        let host: Option<Arc<Host>> = env.view().host().cloned();
        panel.note_injected(ui.ctx());
        let ctx = ui.ctx().clone();
        panel.jobs.wake_with(|| Wake::new(move || ctx.request_repaint()));
        panel.poll_sources();
        let index = panel.index();
        let unreadable = panel.catalogue.as_ref().err().cloned();
        panel.source_rows.follow(&panel.installer.user_sources());
        let mut rows = std::mem::take(&mut panel.source_rows.rows);
        let allowed = panel.allowed();
        let fetching = panel.fetching_sources();
        let reading = panel.reading_sources();
        let (message, unread) = (panel.source_message.clone(), panel.sources_unread && !reading);
        let mut url = std::mem::take(&mut panel.source_url);
        let (mut add, mut update, mut read) = (false, false, false);
        let mut acts: Vec<(RowAct, u64)> = Vec::new();
        let families = |n: usize| words.families.text(n as u64, &env.format().integer(n as u64));
        let sources = || index.iter().flat_map(|i| i.sources().iter());

        let shown = Section::new(words.title.clone()).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                if let Some(error) = &unreadable {
                    let text = Label::from(browse.indexes_unreadable.fill(&[("error", error.as_str())]));
                    let notice = Notice::new(Tone::Bad, text).id_salt("unreadable").action(NoticeAction::new(browse.try_again.clone()));
                    read = notice.announce(Politeness::Polite).show(ui).action == Some(0);
                }
                if let Some(issued) = index.as_ref().and_then(|i| i.issued()) {
                    Text::new(words.list_date.fill(&[("date", &issued_date(issued))])).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
                }
                for src in sources().filter(|src| src.user_url.is_none()) {
                    Row::new().show(ui, |ui, _| {
                        Text::new(src.name.clone()).elide(Elide::End).show(ui);
                        Text::new(families(src.families)).shade(Shade::Faint).show(ui);
                    });
                }
                for row in &mut rows {
                    let source = sources().find(|src| src.user_url.as_deref() == Some(row.url.as_str()));
                    let problem = index.iter().flat_map(|i| i.problems().iter()).find(|p| p.source == row.url).map(|p| p.error.as_str());
                    Stack::new().id_salt(("user-source", row.key)).show(ui, |ui, _| {
                        source_row(ui, &words, row, source, &mut acts);
                        // A source without an index and without a failure is one whose index is on its way.
                        let on_its_way = source.is_none() && (reading && problem.is_none() || fetching && problem == Some(NOT_DOWNLOADED));
                        match (source, problem) {
                            _ if on_its_way => {
                                Text::new(words.reading.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
                            }
                            (_, Some(NOT_DOWNLOADED)) => {
                                Text::new(NOT_DOWNLOADED).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
                            }
                            (_, Some(error)) => {
                                Text::new(without_address(ui, &words, error, &row.url)).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
                            }
                            (Some(src), None) => {
                                Text::new(families(src.families)).shade(Shade::Faint).show(ui);
                            }
                            (None, None) => {}
                        }
                    });
                }

                Text::new(words.add_a_source.clone()).shade(Shade::Faint).show(ui);
                Row::new().show(ui, |ui, _| {
                    let field = TextField::new(words.index_address.clone(), Bind::bound(&mut url))
                        .limit(None)
                        .placeholder(ADDRESS_EXAMPLE)
                        .submits()
                        .show(ui);
                    let ready = !url.trim().is_empty();
                    let button = Button::new(words.add.clone()).enabled(ready).show(ui);
                    add = ready && (field.submitted || clicked(&button));
                });
                Text::new(words.add_warning.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);

                Row::new().wrap(true).show(ui, |ui, _| {
                    if fetching {
                        Spinner::new().show(ui);
                        Text::new(words.downloading.clone()).shade(Shade::Muted).show(ui);
                    } else {
                        update = clicked(&Button::new(words.update.clone()).enabled(allowed).show(ui));
                        if !allowed {
                            Text::new(words.allow_to_update.clone()).shade(Shade::Faint).show(ui);
                        }
                    }
                });
                if !fetching && let Some(index) = &index {
                    // The rows of the user's sources show their own problems.
                    let of_the_list = index.problems().iter().filter(|p| !rows.iter().any(|row| row.url == p.source));
                    let mut lines = of_the_list.map(|problem| problem_text(&browse, index, problem));
                    if let Some(first) = lines.next() {
                        Notice::new(Tone::Warn, first).id_salt("built-in").lines(lines).announce(Politeness::Polite).show(ui);
                    }
                }
                if panel.refused() {
                    Notice::new(Tone::Bad, env.words::<FontsPanelWords>().only_the_user.clone()).announce(Politeness::Assertive).show(ui);
                } else if let Some((error, text)) = &message {
                    let mut notice = Notice::new(if *error { Tone::Bad } else { Tone::Info }, text.clone()).id_salt("message");
                    if unread {
                        notice = notice.action(NoticeAction::new(browse.try_again.clone()));
                    }
                    read |= notice.show(ui).action == Some(0);
                }
            });
        });

        panel.source_url = url;
        panel.source_rows.rows = rows;
        if add || update || read || !acts.is_empty() {
            ui.ctx().request_repaint();
        }
        if read {
            panel.read_sources(host.as_ref());
        }
        acts.sort_unstable();
        // Putting an address back changes no source, so injected input may do that.
        for (act, key) in &acts {
            if matches!(act, RowAct::Cancel { .. })
                && let Some(row) = panel.source_rows.row(*key)
            {
                row.edit = None;
                row.refocus = true;
            }
        }
        acts.retain(|(act, _)| *act != RowAct::Cancel { refused: false });
        // A source is the user's own choice, and updating them writes to the font store.
        if ((add || !acts.is_empty()) && panel.refuses_injected(true)) || (update && panel.refuses_injected(false)) {
            return FontSourcesOutput { response: shown.output.response };
        }
        for (act, key) in acts {
            match act {
                RowAct::Cancel { .. } => {}
                RowAct::Save { keyed } => save_address(panel, ui, &words, host.as_ref(), (key, keyed)),
                RowAct::Edit => panel.source_rows.open(key),
                RowAct::Remove => remove_source(panel, ui, &words, host.as_ref(), key),
            }
        }
        if add {
            let url = panel.source_url.trim().to_owned();
            panel.sources_unread = false;
            match panel.installer.add_user_source(&url) {
                Ok(()) => {
                    panel.source_url.clear();
                    panel.source_message = (!allowed).then(|| (false, env.view().resolve(&words.added).as_str().to_owned()));
                    panel.sources_changed(host.as_ref(), true);
                }
                Err(e) => panel.source_message = Some((true, words.couldnt_add.fill(&[("error", &without_address(ui, &words, &e.0, &url))]))),
            }
        }
        if update {
            panel.fetch_sources(host.as_ref());
        }
        FontSourcesOutput { response: shown.output.response }
    }
}

/// The name, Remove, the badges and the address of a source the user added; what the user asks of it goes to `acts`. The
/// address stands in the name's place for a source without a name. The texts give way to Remove, which keeps its label.
fn source_row(ui: &mut Ui, words: &FontSourcesWords, row: &mut SourceRow, source: Option<&FontSource>, acts: &mut Vec<(RowAct, u64)>) {
    let name = source.map(|src| src.name.as_str()).filter(|name| !name.trim().is_empty() && *name != row.url);
    let url = row.url.clone();
    let remove = match name {
        Some(name) => words.remove_named_source.fill(&[("source", name), ("address", &url)]),
        None => words.remove_source.fill(&[("source", &url)]),
    };
    let name = match row.edit.as_mut().map(|edit| *edit.heads.get_or_insert(name.is_none())) {
        Some(true) => None,
        Some(false) => Some(name.unwrap_or(&url)),
        None => name,
    };
    let called = name.unwrap_or(&url).to_owned();
    // The text fills what the button leaves. A `SpaceBetween` row would cut the button's label to its least beside it.
    Row::new().fill_width().show(ui, |ui, _| {
        match name {
            Some(name) => {
                Text::new(name.to_owned()).elide(Elide::End).sizing(Sizing::FillWidth).show(ui);
            }
            None => address(ui, words, row, &called, true, acts),
        }
        let button = Button::new(words.remove.clone()).description(remove.clone()).variant(Variant::DANGER).show(ui);
        if clicked(&button) {
            acts.push((RowAct::Remove, row.key));
        }
    });
    if name.is_some() {
        address(ui, words, row, &called, false, acts);
    }
    if let Some(error) = row.edit.as_ref().and_then(|edit| edit.error.clone()) {
        Text::new(error).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        Badge::new(words.not_curated.clone()).variant(Variant::look(Emphasis::Soft, Tone::Warn)).show(ui);
        if source.is_some_and(|src| src.changed) {
            Badge::new(words.changed.clone()).variant(Variant::look(Emphasis::Soft, Tone::Bad)).tooltip(words.changed_note.clone()).show(ui);
        }
    });
}

/// The address of `row`: a link that a click, Enter or Space turns into a field, or that field. `heads`: it stands in the
/// name's place, beside Remove.
fn address(ui: &mut Ui, words: &FontSourcesWords, row: &mut SourceRow, called: &str, heads: bool, acts: &mut Vec<(RowAct, u64)>) {
    let ctx = ui.ctx().clone();
    let (role, sizing) = if heads { (TypeRole::Body, Sizing::FillWidth) } else { (TypeRole::Caption, Sizing::Content) };
    let Some(edit) = &mut row.edit else {
        row.refocus |= row.stood.is_some_and(|(at, focused)| focused && at != heads);
        let spoken = if heads {
            words.edit_address.fill(&[("address", &row.url)])
        } else {
            words.edit_address_of.fill(&[("address", &row.url), ("source", called)])
        };
        let link = Link::new(row.url.clone())
            .sizing(sizing)
            .id_salt("address")
            .role(role)
            .shade(Shade::Muted)
            .wrap(Wrap::ElideMiddle)
            .spoken(spoken)
            .tooltip(words.edit_address_tip.fill(&[("address", &row.url)]))
            .show(ui);
        if row.refocus {
            row.refocus = !focus::request(&ctx, FocusTarget::Id(link.response.id));
        }
        row.stood = Some((heads, link.response.has_focus()));
        if clicked(&link) {
            acts.push((RowAct::Edit, row.key));
        }
        return;
    };
    row.stood = None;
    let before = edit.draft.clone();
    let field = rename_field(Bind::bound(&mut edit.draft), &words.address_of.fill(&[("source", called)]))
        .id_salt(("address-field", edit.key))
        .sizing(Sizing::FillWidth)
        .submits();
    let field = match &edit.error {
        Some(error) => field.description(error.clone()),
        None => field,
    };
    let out = field.show(ui);
    let id = out.response.id;
    if edit.focus {
        edit.focus = !focus::request(&ctx, FocusTarget::Id(id));
    }
    // The field takes every Escape while it has the focus, so a dialog around it stays open.
    let escaped = keys::take_first_claimed(&ctx, id, &[ESCAPE]).is_some() || out.escaped;
    keys::claim(&ctx, id, ESCAPE);
    // Text an automation client types would be saved as the user's own when they leave the field, so it ends the edit.
    let injected = edit.draft != before && WindowHost::of(&ctx).injected_pass();
    if escaped || injected {
        acts.push((RowAct::Cancel { refused: injected }, row.key));
    } else if out.submitted || out.text_lost_focus {
        acts.push((RowAct::Save { keyed: out.submitted }, row.key));
    }
}

/// Saves the address typed in the row `key`; `keyed` gives the focus back to the address. One that the store refuses
/// stays in its field with the reason under it.
fn save_address(panel: &mut FontsPanel, ui: &Ui, words: &FontSourcesWords, host: Option<&Arc<Host>>, (key, keyed): (u64, bool)) {
    let Some(row) = panel.source_rows.row(key) else { return };
    let Some(edit) = &mut row.edit else { return };
    let address = edit.draft.trim().to_owned();
    let changed = address != row.url;
    if changed {
        if let Err(e) = panel.installer.replace_user_source(&row.url, &address) {
            let error = words.couldnt_change.fill(&[("error", &without_address(ui, words, &e.0, &address))]);
            announce(ui.ctx(), error.clone(), Politeness::Assertive);
            edit.error = Some(error);
            return;
        }
        row.url = address;
    }
    row.edit = None;
    row.refocus = keyed;
    if changed {
        panel.sources_unread = false;
        panel.source_message = None;
        panel.sources_changed(host, true);
    }
}

fn remove_source(panel: &mut FontsPanel, ui: &Ui, words: &FontSourcesWords, host: Option<&Arc<Host>>, key: u64) {
    let Some(url) = panel.source_rows.row(key).map(|row| row.url.clone()) else { return };
    panel.sources_unread = false;
    match panel.installer.remove_user_source(&url) {
        Ok(()) => {
            panel.source_message = None;
            panel.sources_changed(host, false);
        }
        Err(e) => panel.source_message = Some((true, words.couldnt_remove.fill(&[("error", &without_address(ui, words, &e.0, &url))]))),
    }
}

/// Replaces a long address in an error with the translated text for "this address".
fn without_address(ui: &Ui, words: &FontSourcesWords, error: &str, url: &str) -> String {
    // A short draft such as "a" can also occur in the error's own words.
    if url.chars().count() <= SHORT_ADDRESS_CHARS {
        return error.to_owned();
    }
    let address = Env::of(ui).view().resolve(&words.this_address);
    let error = error.replace(url, address.as_str());
    match url.char_indices().nth(ERROR_ADDRESS_CHARS).and_then(|(end, _)| url.get(..end)) {
        Some(start) => error.replace(start, address.as_str()),
        None => error,
    }
}
