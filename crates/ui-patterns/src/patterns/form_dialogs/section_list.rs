//! `SectionList`: the "sections beside the shown section" arrangement of the PDF export dialog, the preferences
//! body and the properties dialog's list of tabs.

use crate::contract::{
    ActivateOn, Bind, CollectionEvent, Gap, LeastWidth, Pad, Props as _, RowHeight, Scroll, SelectMode, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing, reset_scroll,
};
use crate::display::Divider;
use crate::layout_components::{Row, Stack};
use crate::list::{List, ListRow};
use crate::runtime::env::Label;
use crate::runtime::measure;
use crate::runtime::memory::{Remember as _, with_session};
use crate::style::SurfaceKind;
use craft_behavior::{ItemSource, Selection, SelectionChange};
use egui::Ui;
use std::hash::Hash;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// Optional content above or below the list in its column.
type Extra<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// A single-select, click-activated list beside the body of the shown section. The body scrolls vertically without
/// moving the list. The list takes its natural height by default. Framed lists and scrolling page navigation
/// scroll independently when the rows exceed the available height.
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
    search: Option<Extra<'a>>,
    scroll_list: bool,
    foot: Option<Extra<'a>>,
    framed: bool,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> SectionList<'a, K> {
    /// The list labelled `label` over the sections of `source`, with `shown` picked.
    pub fn new(label: impl Into<Label>, source: &'a dyn ItemSource<K>, shown: K) -> Self {
        SectionList { label: label.into(), source, shown, id: None, body_label: None, search: None, scroll_list: false, foot: None, framed: false }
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

    /// Give the list its own scroll when there is no outer scrolling page to reveal the last section.
    pub(crate) fn scroll_list(mut self) -> Self {
        self.scroll_list = true;
        self
    }

    /// A wider navigation column with a fixed search field above a scrolling list.
    pub(crate) fn spacious(mut self, search: impl FnMut(&mut Ui) + 'a) -> Self {
        self.search = Some(Box::new(search));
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

    /// Shows the list with a row per section from `row` and `body` beside it; the section picked this pass.
    // PLAN: ty.X70 gives `body: impl FnOnce`; a container runs its body again for a measuring pass, so `body` and
    // `foot` are `FnMut`.
    pub fn show(self, ui: &mut Ui, mut row: impl FnMut(&K) -> ListRow<'static>, mut body: impl FnMut(&mut Ui)) -> Option<K> {
        let SectionList { label, source, shown, id, body_label, mut search, scroll_list, mut foot, framed } = self;
        let mut picked = None;
        let spacious = search.is_some();
        // A framed list stands apart from the body; an unframed one has the divider between them.
        let mut columns = Row::new().fill();
        if framed || spacious {
            columns = columns.gap(Gap::Section);
        }
        columns.show(ui, |ui, cx| {
            let body_id = cx.key("body");
            // A change of the shown section resets the body's scroll before the body is laid out. The last key is kept
            // for the session, as the scroll position is, so hiding and showing the same section does not reset it.
            // It is recorded before the reset, so reruns of this frame see the new key. A measuring run, in which
            // `reset_scroll` does nothing, leaves it alone.
            if !ui.is_sizing_pass() && !measure::active(ui.ctx()) {
                let changed = with_session(ui.ctx(), cx.key("shown"), |last: &mut Option<K>| {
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
                    .sizing(if spacious {
                        Sizing::Fill
                    } else if scroll_list {
                        Sizing::FillHeight
                    } else {
                        Sizing::Content
                    })
                    .natural_height(!framed && !spacious && !scroll_list)
                    .selection(Bind::given(Selection::single(shown.clone())));
                if let Some(id) = id {
                    sections = sections.id(id);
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
            if let Some(search) = search.as_mut() {
                Stack::new().sizing(Sizing::RoleWidthAtMost(LeastWidth::SideMenu)).gap(Gap::Section).show(ui, |ui, _| {
                    search(ui);
                    if !source.is_empty() {
                        list(ui);
                    }
                });
                Divider::vertical().show(ui);
            } else if framed {
                Stack::new().surface(SurfaceKind::Frame).pad(Pad::Tight).sizing(Sizing::FillHeight).show(ui, |ui, _| {
                    list(ui);
                    if let Some(foot) = foot.as_mut() {
                        foot(ui);
                    }
                });
            } else {
                match foot.as_mut() {
                    Some(foot) => {
                        Stack::new().show(ui, |ui, _| {
                            list(ui);
                            foot(ui);
                        });
                    }
                    None => list(ui),
                }
                Divider::vertical().show(ui);
            }
            let mut shown_body = Stack::new().id(body_id).fill().scroll(Scroll::vertical());
            if spacious {
                shown_body = shown_body.gap(Gap::Section);
            }
            if let Some(label) = &body_label {
                shown_body = shown_body.label(label.clone());
            }
            shown_body.show(ui, |ui, _| body(ui));
        });
        picked
    }
}
