//! `SectionList`: the "sections beside the shown section" arrangement of the PDF export dialog, the preferences
//! body and the properties dialog's list of tabs.

use crate::contract::{
    ActivateOn, Bind, CollectionEvent, Gap, LeastWidth, Pad, Props as _, RowHeight, Scroll, SelectMode, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing, reset_scroll,
};
use crate::display::Divider;
use crate::layout_components::{Row, Stack};
use crate::list::{List, ListRow};
use crate::runtime::env::{Env, Label};
use crate::runtime::measure;
use crate::runtime::memory::{Remember as _, with_session};
use crate::style::SurfaceKind;
use craft_behavior::{ItemSource, Selection, SelectionChange};
use egui::Ui;
use std::hash::Hash;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// What a section list draws under its list, in the list's column.
type Foot<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// A single-select, click-activated list beside the body of the shown section. The body scrolls vertically without
/// moving the list. Inside a vertically scrolling body, the list takes the full height of its rows. Elsewhere, the
/// list scrolls independently when its rows exceed the available height and reveals the shown section when it changes.
///
/// - Keys: the list's own (arrows move, Enter and click pick); a pick is reported in the pass of the pick only.
/// - Body: the caller draws the shown section; the list is not inside the scrolled stack. The body starts at the top
///   whenever the shown section changes, by a pick or by the caller. Hiding and showing the same section keeps its
///   scroll position.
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
    head: Option<Foot<'a>>,
    tinted: bool,
    fixed_body: bool,
    framed: bool,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> SectionList<'a, K> {
    /// The list labelled `label` over the sections of `source`, with `shown` picked.
    pub fn new(label: impl Into<Label>, source: &'a dyn ItemSource<K>, shown: K) -> Self {
        SectionList {
            label: label.into(),
            source,
            shown,
            id: None,
            body_label: None,
            foot: None,
            head: None,
            tinted: false,
            fixed_body: false,
            framed: false,
        }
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

    /// Content above the list, in the list's column: an app's mark.
    pub fn head(mut self, head: impl FnMut(&mut Ui) + 'a) -> Self {
        self.head = Some(Box::new(head));
        self
    }

    /// Draws the list's column on the softly tinted surface of bars and rails, as tall as the body and, in a
    /// window with room for a wide dialog, at least a popup wide, with no divider beside it. The rows take the column's width.
    pub fn tinted(mut self) -> Self {
        self.tinted = true;
        self
    }

    /// When `on`, the body takes the room as it is and does not scroll as a whole, for a body that has its own
    /// scrolling parts (a table).
    pub fn fixed_body(mut self, on: bool) -> Self {
        self.fixed_body = on;
        self
    }

    /// Draws the list's column in a frame as tall as the body, with no divider beside it: a desktop preferences
    /// window's page list.
    pub fn framed(mut self) -> Self {
        self.framed = true;
        self
    }

    /// Shows the list with a row per section from `row` and `body` beside it; the section picked this pass.
    // PLAN: ty.X70 gives `body: impl FnOnce`; a container runs its body again for a measuring pass, so `body` and
    // `foot` are `FnMut`.
    pub fn show(self, ui: &mut Ui, mut row: impl FnMut(&K) -> ListRow<'static>, mut body: impl FnMut(&mut Ui)) -> Option<K> {
        let SectionList { label, source, shown, id, body_label, mut foot, mut head, tinted, fixed_body, framed } = self;
        let mut picked = None;
        // A framed list stands apart from the body; an unframed one has the divider between them.
        let mut columns = Row::new().fill();
        if framed || tinted {
            columns = columns.gap(Gap::Section);
        }
        columns.show(ui, |ui, cx| {
            let body_id = cx.key("body");
            // A change of the shown section resets the body's scroll before the body is laid out. The last key is kept
            // for the session, as the scroll position is, so hiding and showing the same section does not reset it.
            // It is recorded before the reset, so reruns of this frame see the new key. A measuring run, in which
            // `reset_scroll` does nothing, leaves it alone. The same change reveals the shown section's row when the
            // list owns its scroll. Inside a vertically scrolling body, the list takes its rows' height and a reveal
            // would scroll the enclosing body.
            let mut changed = false;
            if !ui.is_sizing_pass() && !measure::active(ui.ctx()) {
                changed = with_session(ui.ctx(), cx.key("shown"), |last: &mut Option<K>| {
                    if last.as_ref() == Some(&shown) {
                        return false;
                    }
                    *last = Some(shown.clone());
                    true
                });
                if changed {
                    reset_scroll(ui.ctx(), body_id);
                }
            }
            let mut list = |ui: &mut Ui| {
                // A list of sections to go to, as a tree's rows, takes the tree row height (`size.row.tree`, which
                // follows `size.row.item` unless the app sets it).
                let mut sections = List::<K>::new(label.clone())
                    .row_height(RowHeight::Tree)
                    .select(SelectMode::Single)
                    .activate(ActivateOn::Click)
                    .allow_empty(false)
                    .header(false)
                    .sizing(if tinted { Sizing::FillWidth } else { Sizing::Content })
                    .selection(Bind::given(Selection::single(shown.clone())));
                if let Some(id) = id {
                    sections = sections.id(id);
                }
                if changed && !Env::of(ui).in_vertical_scroll() {
                    sections = sections.reveal(shown.clone());
                }
                let listed = sections.show_items(ui, source, &mut |key, _| row(key));
                for event in listed.events {
                    if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                        && let Some(key) = keys.into_iter().last()
                    {
                        picked = Some(key);
                    }
                }
            };
            if framed {
                Stack::new().surface(SurfaceKind::Frame).pad(Pad::Tight).sizing(Sizing::FillHeight).show(ui, |ui, _| {
                    if let Some(head) = head.as_mut() {
                        head(ui);
                    }
                    list(ui);
                    if let Some(foot) = foot.as_mut() {
                        foot(ui);
                    }
                });
            } else {
                let plain = head.is_none() && foot.is_none();
                let mut column = |ui: &mut Ui| {
                    if let Some(head) = head.as_mut() {
                        head(ui);
                    }
                    list(ui);
                    if let Some(foot) = foot.as_mut() {
                        foot(ui);
                    }
                };
                if tinted {
                    let mut panel = Stack::new().surface(SurfaceKind::Chrome).pad(Pad::Regular).gap(Gap::Section).sizing(Sizing::FillHeight);
                    // At least a popup's width, so the strong weight of the shown section does not move the body. A
                    // window narrower than a wide dialog leaves that room to the body.
                    if ui.ctx().content_rect().width() >= Env::of(ui).tokens.size.dialog.wide {
                        panel = panel.least_width(LeastWidth::Popup);
                    }
                    panel.show(ui, |ui, _| column(ui));
                } else if plain {
                    column(ui);
                } else {
                    Stack::new().show(ui, |ui, _| column(ui));
                }
                // A tinted column's fill sets it apart from the body.
                if !tinted {
                    Divider::vertical().show(ui);
                }
            }
            let mut shown_body = Stack::new().id(body_id).fill();
            if !fixed_body {
                shown_body = shown_body.scroll(Scroll::vertical());
            }
            if let Some(label) = &body_label {
                shown_body = shown_body.label(label.clone());
            }
            shown_body.show(ui, |ui, _| body(ui));
        });
        picked
    }
}
