//! `SectionList`: the "sections beside the shown section" arrangement of the PDF export dialog, the preferences
//! body and the properties dialog's list of tabs.

use crate::contract::{
    ActivateOn, Bind, BodyCx, CollectionEvent, Entry, Gap, LeastWidth, Pad, Props as _, RowHeight, Scroll, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing, reset_scroll,
};
use crate::display::Divider;
use crate::layout::{fits_one_line, measure_slot};
use crate::layout_components::{Row, Stack};
use crate::list::{List, ListRow};
use crate::pickers::Select;
use crate::runtime::env::{Env, Label};
use crate::runtime::memory::{Remember as _, with_session};
use crate::runtime::{layout_memory, measure};
use crate::style::SurfaceKind;
use craft_behavior::{ItemSource, Selection, SelectionChange};
use egui::Ui;
use std::hash::Hash;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// What a section list draws under its list, in the list's column.
type Foot<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// The room the list's column is measured in while it is not drawn: wider than any window, and the same in every run,
/// so only the rows and the foot change the width it takes.
const UNSEEN_ROOM: f32 = 16_384.0;

/// The label of a section in the select that takes the list's place.
type Title<'a, K> = Box<dyn Fn(&K) -> Label + 'a>;

/// A single-select, click-activated list beside the body of the shown section. The body scrolls vertically without
/// moving the list. Inside a vertically scrolling body, the list takes the full height of its rows. Elsewhere, the
/// list scrolls independently when its rows exceed the available height and reveals the shown section when it changes.
///
/// - Keys: the list's own (arrows move, Enter and click pick); a pick is reported in the pass of the pick only.
/// - Body: the caller draws the shown section; the list is not inside the scrolled stack. The body starts at the top
///   whenever the shown section changes, by a pick or by the caller. Hiding and showing the same section keeps its
///   scroll position.
/// - Narrow rooms: with [`select_when_narrow`](SectionList::select_when_narrow), a select above the body takes the
///   list's place where the list would leave the body too little width.
#[must_use = "show the list with `show`"]
#[derive(crate::contract::Pattern)]
#[pattern(probe(SectionList<'static, usize>))]
pub struct SectionList<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    label: Label,
    source: &'a dyn ItemSource<K>,
    shown: K,
    id: Option<egui::Id>,
    body_label: Option<Label>,
    foot: Option<Foot<'a>>,
    framed: bool,
    select_title: Option<Title<'a, K>>,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> SectionList<'a, K> {
    /// The list labelled `label` over the sections of `source`, with `shown` picked.
    pub fn new(label: impl Into<Label>, source: &'a dyn ItemSource<K>, shown: K) -> Self {
        SectionList { label: label.into(), source, shown, id: None, body_label: None, foot: None, framed: false, select_title: None }
    }

    /// The list's id, for a search field that drives it (`TextField::drives`).
    pub fn id(mut self, id: egui::Id) -> Self {
        self.id = Some(id);
        self
    }

    /// The accessible label of the body, the shown section's title.
    pub fn body_label(mut self, label: impl Into<Label>) -> Self {
        self.body_label = Some(label.into());
        self
    }

    /// Content under the list, in the list's column.
    pub fn foot(mut self, foot: impl FnMut(&mut Ui) + 'a) -> Self {
        self.foot = Some(Box::new(foot));
        self
    }

    /// Draws the list's column in a frame as tall as the body, with no divider beside it: a desktop preferences
    /// window's page list.
    pub fn framed(mut self) -> Self {
        self.framed = true;
        self
    }

    /// Shows the sections as a select above the body, named as the list, where the list leaves the body less than a
    /// dock column's width (`size.dock.column`). `title` labels a section in the select. A section header is a caption
    /// unless the source makes it selectable (`selectable_section`). Disabled entries show dimmed. The foot stands
    /// between the select and the body. Keyboard focus follows the arrangement. The section list draws a container
    /// that measures the layout, including when shown directly in a root `Ui`. Off by default.
    pub fn select_when_narrow(mut self, title: impl Fn(&K) -> Label + 'a) -> Self {
        self.select_title = Some(Box::new(title));
        self
    }

    /// Shows the list with a row per section from `row` beside `body`. With
    /// [`select_when_narrow`](Self::select_when_narrow), a narrow room shows a select above `body`.
    /// Returns the section picked this pass.
    // PLAN: ty.X70 gives `body: impl FnOnce`; a container runs its body again for a measuring pass, so `body` and
    // `foot` are `FnMut`.
    pub fn show(self, ui: &mut Ui, row: impl FnMut(&K) -> ListRow<'static>, body: impl FnMut(&mut Ui)) -> Option<K> {
        let SectionList { label, source, shown, id, body_label, foot, framed, select_title } = self;
        let mut parts = Parts { label, source, shown, id, body_label, foot, framed, row, body, picked: None };
        match select_title {
            None => parts.beside(ui, None),
            Some(title) => {
                // The container gives each section list ids of its own, also beside another one of the same label.
                Stack::new().fill().show(ui, |ui, cx| {
                    // Both arrangements take these ids, so the keyboard focus and the body's scroll stay when the
                    // window narrows or widens past the change.
                    let home = cx.key("arranged");
                    parts.id = Some(id.unwrap_or_else(|| cx.key("nav")));
                    // The width asked for the body is the same for every section, so a pick does not change the
                    // arrangement.
                    let fits = fits_one_line(ui, cx.key("beside"), |ui| {
                        parts.columns().show(ui, |ui, _| {
                            parts.sidebar(ui, false);
                            Stack::new().width(LeastWidth::DockColumn).show(ui, |_, _| {});
                        });
                    });
                    if fits {
                        parts.beside(ui, Some(home));
                    } else {
                        parts.note_sidebar_width(ui, cx.key("sidebar_width"));
                        parts.under_select(ui, home, &title);
                    }
                });
            }
        }
        parts.picked
    }
}

/// What the arrangements of a [`SectionList`] draw, and the section picked in one of them.
struct Parts<'a, K: Clone + Eq + Hash + Send + Sync + 'static, R, B> {
    label: Label,
    source: &'a dyn ItemSource<K>,
    shown: K,
    id: Option<egui::Id>,
    body_label: Option<Label>,
    foot: Option<Foot<'a>>,
    framed: bool,
    row: R,
    body: B,
    picked: Option<K>,
}

impl<K, R, B> Parts<'_, K, R, B>
where
    K: Clone + Eq + Hash + Send + Sync + 'static,
    R: FnMut(&K) -> ListRow<'static>,
    B: FnMut(&mut Ui),
{
    /// The row of the list's column and the body: a framed list stands apart from the body, an unframed one has the
    /// divider between them.
    fn columns(&self) -> Row {
        if self.framed { Row::new().gap(Gap::Section) } else { Row::new() }
    }

    /// The list's column beside the body, in a row with the id `home`.
    fn beside(&mut self, ui: &mut Ui, home: Option<egui::Id>) {
        let mut line = self.columns().fill();
        if let Some(home) = home {
            line = line.id(home);
        }
        line.show(ui, |ui, cx| {
            let body_id = cx.key("body");
            // The list reveals the shown section's row when it owns its scroll. Inside a vertically scrolling body, the
            // list takes its rows' height and a reveal would scroll the enclosing body.
            let reveal = self.section_changed(ui, cx, body_id, true);
            self.sidebar(ui, reveal);
            // A dialog as wide as its content keeps the room the list and the body need beside each other. Without it
            // the dialog settles at a narrow body's width, where the select would take the list's place.
            self.show_body(ui, body_id, home.map(|_| LeastWidth::DockColumn));
        });
    }

    /// Hands forward the width of the list's column under `id` while the select stands in its place. The column is not
    /// drawn then, so nothing else tells the kept arrangement that a row became wider or narrower.
    fn note_sidebar_width(&mut self, ui: &mut Ui, id: egui::Id) {
        let ctx = ui.ctx().clone();
        // A run of its own: no transcript of the bodies around it holds the rows, which the real run does not draw.
        let took = measure::run(&ctx, || {
            measure_slot(ui, UNSEEN_ROOM, |ui| {
                self.columns().show(ui, |ui, _| self.sidebar(ui, false));
            })
        });
        layout_memory::emit_width(&ctx, id, took.x);
    }

    /// The select in the list's place above the body, in a stack with the id `home`.
    fn under_select(&mut self, ui: &mut Ui, home: egui::Id, title: &dyn Fn(&K) -> Label) {
        let source = self.source;
        let entries: Vec<Entry<K>> = (0..source.len())
            .map(|at| {
                let section = source.key(at);
                let label = title(&section);
                if source.is_section(at) && !source.selectable_section(at) {
                    Entry::heading(label)
                } else {
                    Entry::new(section, label).enabled(source.enabled(at))
                }
            })
            .collect();
        Stack::new().fill().id(home).show(ui, |ui, cx| {
            let body_id = cx.key("body");
            self.section_changed(ui, cx, body_id, false);
            let mut select = Select::new(self.label.clone(), Bind::given(self.shown.clone()), &entries).sizing(Sizing::FillWidth).no_wheel_picking();
            if let Some(id) = self.id {
                select = select.id(id);
            }
            // A move through the open menu proposes a value; only a commit picks the section, when the source still
            // offers it.
            let edit = select.show(ui);
            let offered = |key: &K| entries.iter().any(|entry| entry.is_enabled() && entry.value() == Some(key));
            if let Some(key) = edit.events.committed().filter(|key| **key != self.shown && offered(key)) {
                self.picked = Some(key.clone());
            }
            if let Some(foot) = self.foot.as_mut() {
                foot(ui);
            }
            self.show_body(ui, body_id, None);
        });
    }

    /// The list and the content under it, in the frame of a framed list or with the divider after them.
    fn sidebar(&mut self, ui: &mut Ui, reveal: bool) {
        if self.framed {
            Stack::new().surface(SurfaceKind::Frame).pad(Pad::Tight).sizing(Sizing::FillHeight).show(ui, |ui, _| {
                self.list(ui, reveal);
                if let Some(foot) = self.foot.as_mut() {
                    foot(ui);
                }
            });
            return;
        }
        if self.foot.is_some() {
            Stack::new().show(ui, |ui, _| {
                self.list(ui, reveal);
                if let Some(foot) = self.foot.as_mut() {
                    foot(ui);
                }
            });
        } else {
            self.list(ui, reveal);
        }
        Divider::vertical().show(ui);
    }

    fn list(&mut self, ui: &mut Ui, reveal: bool) {
        // A list of sections to go to, as a tree's rows, takes the tree row height (`size.row.tree`, which
        // follows `size.row.item` unless the app sets it).
        let mut sections = List::<K>::new(self.label.clone())
            .row_height(RowHeight::Tree)
            .select(SelectMode::Single)
            .activate(ActivateOn::Click)
            .allow_empty(false)
            .header(false)
            .sizing(Sizing::Content)
            .selection(Bind::given(Selection::single(self.shown.clone())));
        if let Some(id) = self.id {
            sections = sections.id(id);
        }
        if reveal {
            // Inside a vertically scrolling body a reveal would scroll that body, so only the keyboard's row moves.
            sections = if Env::of(ui).in_vertical_scroll() { sections.lead_to(self.shown.clone()) } else { sections.reveal(self.shown.clone()) };
        }
        let row = &mut self.row;
        let listed = sections.show_items(ui, self.source, &mut |key, _| row(key));
        for event in listed.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.into_iter().last()
            {
                self.picked = Some(key);
            }
        }
    }

    /// The body, scrolled on its own under `body_id`, at least `least` wide where it takes its content's width.
    fn show_body(&mut self, ui: &mut Ui, body_id: egui::Id, least: Option<LeastWidth>) {
        let mut shown_body = Stack::new().id(body_id).fill().scroll(Scroll::vertical());
        if let Some(least) = least {
            shown_body = shown_body.least_width(least);
        }
        if let Some(label) = &self.body_label {
            shown_body = shown_body.label(label.clone());
        }
        shown_body.show(ui, |ui, _| (self.body)(ui));
    }

    /// Whether the shown section changed since the last pass, or the list (`listed`) took the select's place, so the
    /// list reveals the section's row and its arrow keys start there. A change resets the scroll of the body `body_id`
    /// before the body is laid out. The last key is kept for the session, as the scroll position is, so hiding and
    /// showing the same section does not reset it. It is recorded before the reset, so reruns of this frame see the new
    /// key. A measuring run, in which `reset_scroll` does nothing, leaves it alone.
    fn section_changed(&self, ui: &Ui, cx: &BodyCx<'_>, body_id: egui::Id, listed: bool) -> bool {
        if ui.is_sizing_pass() || measure::active(ui.ctx()) {
            return false;
        }
        let (changed, returned) = with_session(ui.ctx(), cx.key("shown"), |last: &mut Option<(K, bool)>| {
            let changed = last.as_ref().is_none_or(|(key, _)| *key != self.shown);
            let returned = listed && last.as_ref().is_some_and(|(_, listed)| !listed);
            if changed {
                *last = Some((self.shown.clone(), listed));
            } else if let Some((_, was)) = last {
                *was = listed;
            }
            (changed, returned)
        });
        if changed {
            reset_scroll(ui.ctx(), body_id);
        }
        changed || returned
    }
}
