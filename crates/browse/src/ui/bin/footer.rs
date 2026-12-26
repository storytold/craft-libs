//! The bin footer: the view switch, the zoom slider, Sort Icons, the host's actions and their drops.

use craft_behavior::{ColumnKey, IconId};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, ColumnSort, ColumnSpec, Entry, ListDrag, PopupKind, Props as _, Show as _, Trigger};
use craft_ui::menu::Menu;
use craft_ui::primitives::textures::TextureKey;
use craft_ui::sections::{FooterAction, FooterBar};
use craft_ui::tile_grid::{ThumbnailSlider, TileZoom};
use egui::{Response, Ui};

use super::list::NAME;
use super::{BinEvent, BinState, BinView, BinWords};

/// A pick in the Sort Icons menu.
#[derive(Clone, Debug, PartialEq)]
enum SortPick {
    UserOrder,
    By(ColumnKey),
    Descending,
}

/// The columns the Sort Icons menu offers: the host's, or the name alone.
fn sortable(columns: &[ColumnSpec], words: &BinWords) -> Vec<ColumnSpec> {
    if columns.is_empty() { vec![ColumnSpec::new(NAME, words.name.clone(), craft_behavior::ColumnWidth::fill(1.0))] } else { columns.to_vec() }
}

/// Draws the footer: the view `Segmented` (List, Icon, Freeform), a `ThumbnailSlider`, then the actions, from the end
/// edge: the host's end actions, New Bin, the host's actions, Sort Icons (Icon and Freeform views). Returns the
/// footer's events and the responses of the host's actions, by their place among the end actions and then the actions
/// (none when the footer row did not show).
pub(super) fn footer<K: TextureKey>(
    ui: &mut Ui,
    state: &BinState<K>,
    columns: &[ColumnSpec],
    (end_actions, actions): (&[FooterAction], &[FooterAction]),
    words: &BinWords,
    zoom: (TileZoom, bool),
    prefix: Option<&str>,
) -> (Vec<BinEvent<K>>, Vec<Response>) {
    let (zoom, list_thumb_zoom) = zoom;
    let mut events = Vec::new();
    let mut view = state.settings.view;
    // New Bin's place among the footer's actions: after the end actions, which stand between it and the end edge.
    let new_bin = end_actions.len();
    let hosts = end_actions.len() + actions.len();
    let mut all = end_actions.to_vec();
    all.push(FooterAction::new(IconId::new("new_folder"), words.new_bin.clone()).key("button.file.newBin"));
    all.extend_from_slice(actions);
    let sort_at = (view != BinView::List).then(|| {
        all.push(FooterAction::new(IconId::new("sort"), words.sort_icons.clone()).key("sortIcons").popup(PopupKind::Menu));
        all.len() - 1
    });
    // A footer place to its host action's index: New Bin is not one, and the places after it count one less.
    let host = |at: usize| match at {
        at if at < new_bin => Some(at),
        at if at == new_bin => None,
        at => Some(at - 1).filter(|action| *action < hosts),
    };

    let modes = [
        Entry::new(BinView::List, words.list_view.clone()).icon(IconId::new("list")).key("List"),
        Entry::new(BinView::Icon, words.icon_view.clone()).icon(IconId::new("grid")).key("Icon"),
        Entry::new(BinView::Freeform, words.freeform_view.clone()).icon(IconId::new("layout_grid")).key("Freeform"),
    ];
    // One bar under one rule: the view switch and the slider lead at the start edge, the actions sit at the end.
    let bar = FooterBar::actions(all.clone());
    let bar = if let Some(prefix) = prefix { bar.automation_key(prefix.to_owned()) } else { bar };
    let (bar, edit) = bar.show_footer_leading(ui, |ui, _| {
        let segmented = Segmented::new(words.views.clone(), Bind::bound(&mut view), &modes);
        let segmented = if let Some(key) = super::key(prefix, "view") { segmented.automation_key(key) } else { segmented };
        segmented.show(ui);
        // The zoom reaches the bin's state only through the slider's events, so the slider is given it: a host that
        // keeps its own zoom until the drag commits does not change it under the drag. The track stands alone: the zoom
        // keys step the size.
        let slider =
            ThumbnailSlider::bare(words.thumb_size.clone(), Bind::given(state.settings.zoom), zoom).enabled(view != BinView::List || list_thumb_zoom);
        let slider = match super::key(prefix, "iconSize") {
            Some(key) => slider.track_key(craft_ui::runtime::access::part_key(&key, "track")).automation_key(key),
            None => slider,
        };
        slider.show(ui)
    });
    let Some(edit) = edit else { return (events, Vec::new()) };
    let hosted = bar.responses.iter().enumerate().filter(|(at, _)| host(*at).is_some()).map(|(_, response)| response.clone()).collect();
    if view != state.settings.view {
        events.push(BinEvent::View(view));
    }
    for event in edit.events {
        events.push(BinEvent::Zoom(event));
    }
    if let Some(drop) = &bar.dropped {
        if let (Some(drag), Some(action)) = (drop.payload::<ListDrag<K>>(), host(drop.index)) {
            events.push(BinEvent::FooterDrop { action, keys: drag.keys.clone() });
        }
    } else if let Some(at) = bar.picked {
        if at == new_bin {
            events.push(BinEvent::NewBin);
        } else if let Some(action) = host(at) {
            events.push(BinEvent::Footer { action });
        }
    }
    if let Some(response) = sort_at.and_then(|at| bar.responses.get(at)) {
        let current = state.settings.icon_sort.as_ref();
        let mut entries = vec![Entry::new(SortPick::UserOrder, words.user_order.clone()).key("userOrder").checked(current.is_none())];
        entries.extend(sortable(columns, words).into_iter().map(|spec| {
            let key = spec.key.as_str().map(str::to_owned).unwrap_or_else(|| spec.key.position().unwrap_or_default().to_string());
            Entry::new(SortPick::By(spec.key.clone()), spec.header.clone()).key(key).checked(current.is_some_and(|sort| sort.key == spec.key))
        }));
        // The direction is its own toggle under the columns; User Order has none.
        entries.push(Entry::separator());
        entries.push(
            Entry::new(SortPick::Descending, words.descending.clone())
                .key("descending")
                .checked(current.is_some_and(|sort| sort.descending))
                .enabled(current.is_some()),
        );
        let menu = Menu::new(words.sort_icons.clone()).values().opened_by(response, Trigger::Press);
        let menu = menu.rows_key(super::key(prefix, "sortIcons"));
        match menu.pick(ui, &entries).picked {
            Some(SortPick::UserOrder) => events.push(BinEvent::IconSort(None)),
            Some(SortPick::By(key)) => events.push(BinEvent::IconSort(Some(ColumnSort::new(key, false)))),
            Some(SortPick::Descending) => {
                if let Some(sort) = current {
                    events.push(BinEvent::IconSort(Some(ColumnSort::new(sort.key.clone(), !sort.descending))));
                }
            }
            None => {}
        }
    }
    (events, hosted)
}
