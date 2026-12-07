//! The view of a picked part: the elements under the pick, the states its style has, and one colour row per slot with
//! the role it takes. Parts are read-only: a part's look changes through its roles.

use super::{Editing, InspectorOutput};
use crate::basics::field_words;
use crate::chip::chip;
use crate::role_menu::{RoleFacts, RoleMenu, copy, role_rows, show_menu};
use crate::selection::{PickedPart, Selection, ShapeKey};
use craft_behavior::{IconId, keyed};
use craft_theme::{Mode, Rgba};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, CollectionEvent, Entry, Gap, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow, RowEvent, ThumbSize, TrailingFace, TrailingPart};
use craft_ui::menu::MenuRow;
use craft_ui::runtime::inspect::{self, Recorded};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use craft_ui::style::{SlotSource, SlotState, State, StyleColor, StyleTrace};
use egui::{Context, Ui};
use std::sync::Arc;

const LINK: TrailingPart = TrailingPart::new(1);

/// A picked part found in its side's record.
#[non_exhaustive]
pub struct Resolved {
    /// The record of the side's region.
    pub recorded: Arc<Recorded>,
    /// The component's place in it.
    pub at: usize,
}

impl Resolved {
    /// The style trace of the component; `None` when its region does not trace.
    pub fn trace(&self) -> Option<&Arc<StyleTrace>> {
        self.recorded.elements[self.at].trace.as_ref()
    }

    /// The colour each slot of the trace shows, in its order.
    pub fn colors(&self) -> Option<&Arc<[StyleColor]>> {
        self.recorded.elements[self.at].colors.as_ref()
    }
}

/// Finds `part` in the record its region holds now, read as a value.
pub fn resolve(ctx: &Context, part: &PickedPart) -> Option<Resolved> {
    let recorded = inspect::recorded(ctx, part.region)?;
    let at = recorded.elements.iter().position(|element| element.id == part.element && element.part.is_none())?;
    Some(Resolved { recorded, at })
}

/// The roles a picked part's style takes in any state, read from its region's traces: a value edit leaves them.
pub fn roles_of(ctx: &Context, part: &PickedPart) -> Vec<craft_theme::ColorToken> {
    let Some(traces) = inspect::traces(ctx, part.region) else { return Vec::new() };
    let Some(traced) = traces.element(part.element) else { return Vec::new() };
    craft_theme::ColorToken::ALL.iter().copied().filter(|token| traced.trace.names(*token)).collect()
}

/// The component type of a picked part, read from its region's traces.
pub fn component_of(ctx: &Context, part: &PickedPart) -> Option<&'static str> {
    inspect::traces(ctx, part.region)?.element(part.element).map(|traced| traced.trace.component)
}

/// The state the strip shows, kept while the part view is open.
#[derive(Clone, Default)]
struct Chosen(Option<SlotState>);

fn state_label(state: SlotState) -> String {
    match state {
        SlotState::Off(state) => state.name().to_owned(),
        SlotState::On(State::Rest) => "on".to_owned(),
        SlotState::On(state) => format!("on {}", state.name()),
        _ => "flag".to_owned(),
    }
}

/// The states the trace has, in the order its slots list them.
fn states_of(trace: &StyleTrace) -> Vec<SlotState> {
    let mut states: Vec<SlotState> = Vec::new();
    for slot in &trace.slots {
        if slot.state != SlotState::Any && !states.contains(&slot.state) {
            states.push(slot.state);
        }
    }
    states
}

fn rgba_of(color: craft_ui::style::StyleColor) -> Rgba {
    Rgba(color.egui().to_srgba_unmultiplied())
}

/// The part view of `part`.
pub(super) fn part_view(ui: &mut Ui, part: &PickedPart, editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let Some(resolved) = resolve(ui.ctx(), part) else {
        Text::new("Not in the preview").shade(Shade::Muted).show(ui);
        return;
    };
    elements_section(ui, part, &resolved, out);
    let (Some(trace), Some(colors)) = (resolved.trace().cloned(), resolved.colors().cloned()) else {
        shape_section(ui, editing, out);
        sizes_section(ui, &resolved);
        return;
    };
    Stack::new().gap(Gap::Section).show(ui, |ui, cx| {
        let states = states_of(&trace);
        let chosen = cx.memory::<Chosen>();
        let state = chosen
            .0
            .filter(|state| states.contains(state))
            .or_else(|| states.iter().copied().find(|s| *s == SlotState::Off(State::Rest)))
            .or(states.first().copied());
        let mut now = state;
        if let Some(shown) = state {
            let entries: Vec<Entry<SlotState>> = states.iter().map(|state| Entry::new(*state, state_label(*state))).collect();
            let mut bound = shown;
            Section::fixed("State").show(ui, |ui, _| {
                Segmented::new("State", Bind::bound(&mut bound), &entries).sizing(Sizing::Content).show(ui);
            });
            now = Some(bound);
        }
        chosen.0 = now;
        colours_section(ui, &trace, &colors, now, editing, out);
        shape_section(ui, editing, out);
        sizes_section(ui, &resolved);
    });
}

/// The elements around the pick: the component and its parts, then what it sits in, innermost first.
fn elements_section(ui: &mut Ui, part: &PickedPart, resolved: &Resolved, out: &mut InspectorOutput) {
    let elements = &resolved.recorded.elements;
    let mut rows: Vec<(u64, String, usize)> = Vec::new();
    let this = &elements[resolved.at];
    rows.push((resolved.at as u64, this.component.to_owned(), 0));
    for (at, element) in elements.iter().enumerate().skip(resolved.at + 1).take_while(|(_, element)| element.id == this.id) {
        rows.push((at as u64, format!("{:?}", element.part), 1));
    }
    let mut depth = this.depth;
    for (at, element) in elements[..resolved.at].iter().enumerate().rev() {
        if element.part.is_none() && element.depth < depth {
            depth = element.depth;
            rows.push((at as u64, element.component.to_owned(), 0));
        }
    }
    let source = keyed(&rows, |row| row.0);
    let chosen = resolved.at as u64;
    Section::fixed(this.component.to_string()).controls(|ui, _| crate::code::Mark::of_mode(part.mode).show(ui)).show(ui, |ui, _| {
        let mut selection = craft_behavior::Selection::single(chosen);
        let list = List::<u64>::new("Elements")
            .select(SelectMode::Single)
            .natural_height(true)
            .sizing(Sizing::Content)
            .selection(Bind::bound(&mut selection));
        let shown = list.show_items(ui, &source, &mut |key, _| match rows.iter().find(|row| row.0 == *key) {
            Some((_, label, depth)) => ListRow::new(label.clone()).depth(*depth),
            None => ListRow::spacer(),
        });
        for event in shown.events {
            if let CollectionEvent::Selection { change: craft_behavior::SelectionChange::Set(keys), .. } = event {
                if let Some(at) = keys.last().map(|key| *key as usize).filter(|at| *at != resolved.at) {
                    if let Some(element) = elements.get(at).filter(|element| element.id != this.id) {
                        out.select = Some(Selection::Part(PickedPart::new(part.region, part.mode, element.id)));
                    }
                }
            }
        }
    });
}

/// One colour row per slot in `state`: the colour, and the role it takes with the link to it.
fn colours_section(
    ui: &mut Ui,
    trace: &StyleTrace,
    colors: &[StyleColor],
    state: Option<SlotState>,
    editing: Option<&Editing<'_>>,
    out: &mut InspectorOutput,
) {
    let mut rows: Vec<(u64, &craft_ui::style::TraceSlot, StyleColor)> = Vec::new();
    for (slot, &color) in trace.slots.iter().zip(colors) {
        let shown = Some(slot.state) == state
            || (slot.state == SlotState::Any && !trace.slots.iter().any(|other| other.slot == slot.slot && Some(other.state) == state));
        if shown && !rows.iter().any(|(_, row, _)| row.slot == slot.slot) {
            rows.push((rows.len() as u64, slot, color));
        }
    }
    Section::fixed("Colours").show(ui, |ui, _| {
        let source = keyed(&rows, |row| row.0);
        let mut none = craft_behavior::Selection::default();
        let list = List::<u64>::new("Part colours")
            .select(SelectMode::Single)
            .natural_height(true)
            .sizing(Sizing::Content)
            .selection(Bind::bound(&mut none));
        let shown = list.show_items(ui, &source, &mut |key, _| {
            let Some(&(_, slot, color)) = rows.iter().find(|row| row.0 == *key) else { return ListRow::spacer() };
            let color = rgba_of(color);
            let row = ListRow::new(slot.slot.clone()).thumb(ThumbSize::Small, chip(color));
            match slot.source {
                SlotSource::Role(token) => {
                    row.trailing_named(token.path(), "role").trailing_part(LINK, TrailingFace::Icon(IconId::new("link").into()), "Select the role")
                }
                SlotSource::Faded(token, _) => row.trailing_named(format!("{} faded", token.path()), "role at another alpha").trailing_part(
                    LINK,
                    TrailingFace::Icon(IconId::new("link").into()),
                    "Select the role",
                ),
                _ => row.trailing_named(color.to_hex(), "set by the component, from no single role"),
            }
        });
        if let Some(request) = &shown.menu {
            if let Some(&(_, slot, shown_color)) = rows.iter().find(|row| row.0 == request.key) {
                let role = match slot.source {
                    SlotSource::Role(token) | SlotSource::Faded(token, _) => Some(token),
                    _ => None,
                };
                let color = rgba_of(shown_color);
                let menu: Vec<MenuRow<RoleMenu>> = match role {
                    Some(_) => {
                        let facts = RoleFacts {
                            app: editing.and_then(|editing| editing.app).map(|app| app.app.name.as_str()),
                            by_hand: None,
                            app_set: false,
                            editable: editing.is_some_and(|editing| editing.read_only.is_none()),
                        };
                        role_rows(facts)
                    }
                    None => vec![craft_ui::contract::Entry::new(RoleMenu::CopyHex, "Copy Hex").into()],
                };
                match show_menu(ui, "Part colour", &shown.response, &menu) {
                    Some(RoleMenu::Highlight) => {
                        out.select = role.map(Selection::Role).or(out.select.take());
                        out.highlight = Some(true);
                    }
                    Some(RoleMenu::ShowUses | RoleMenu::SetForApp | RoleMenu::Toggle | RoleMenu::RemoveAppValue) => {
                        out.select = role.map(Selection::Role).or(out.select.take());
                    }
                    Some(item) => copy(ui.ctx(), item, color, role.map_or("", |token| token.path())),
                    None => {}
                }
            }
        }
        for event in shown.events {
            if let CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) = event {
                if part != LINK {
                    continue;
                }
                if let Some((_, slot, _)) = rows.iter().find(|row| row.0 == key) {
                    if let SlotSource::Role(token) | SlotSource::Faded(token, _) = slot.source {
                        out.select = Some(Selection::Role(token));
                    }
                }
            }
        }
    });
}

/// The theme's shape fields in force, each linking to its field view. The style trace records colours only, so which
/// field a part draws with is not shown.
fn shape_section(ui: &mut Ui, editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let Some(editing) = editing else { return };
    const FIELDS: [(ShapeKey, &str); 6] = [
        (ShapeKey::Controls, "Controls"),
        (ShapeKey::Popups, "Popups"),
        (ShapeKey::Windows, "Windows"),
        (ShapeKey::Panels, "Panels"),
        (ShapeKey::Buttons, "Buttons"),
        (ShapeKey::Edge, "Edge"),
    ];
    let app = editing.scope.app.as_ref();
    let rows: Vec<(u64, ShapeKey, &str, String)> =
        FIELDS.iter().enumerate().map(|(at, (key, label))| (at as u64, *key, *label, field_words(editing.theme, app, *key))).collect();
    Section::fixed("Shape").show(ui, |ui, _| {
        let source = keyed(&rows, |row| row.0);
        let mut none = craft_behavior::Selection::default();
        let list =
            List::<u64>::new("Part shape").select(SelectMode::Single).natural_height(true).sizing(Sizing::Content).selection(Bind::bound(&mut none));
        let shown =
            list.show_items(ui, &source, &mut |key, _| match rows.iter().find(|row| row.0 == *key) {
                Some((_, _, label, value)) => ListRow::new(*label)
                    .trailing_named(value.clone(), "set by the theme or the density preset")
                    .trailing_part(LINK, TrailingFace::Icon(IconId::new("link").into()), "Show the field"),
                None => ListRow::spacer(),
            });
        for event in shown.events {
            if let CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) = event {
                if let (true, Some((_, field, _, _))) = (part == LINK, rows.iter().find(|row| row.0 == key)) {
                    out.select = Some(Selection::Shape(*field));
                }
            }
        }
    });
}

/// The measured box of the part: its height and padding in the preview, read-only (the density and the app set them).
fn sizes_section(ui: &mut Ui, resolved: &Resolved) {
    let element = &resolved.recorded.elements[resolved.at];
    let (rect, content) = (element.rect, element.content);
    let pad = |outer: f32, inner: f32| ((outer - inner) / 2.0).max(0.0);
    let rows = [
        ("height", format!("{:.0} pt", rect.height())),
        ("padding", format!("{:.0} pt", pad(rect.width(), content.width()).max(pad(rect.height(), content.height())))),
    ];
    Section::fixed("Sizes").show(ui, |ui, _| {
        let source = keyed(&rows, |row| row.0);
        List::<&str>::new("Part sizes").select(SelectMode::None).natural_height(true).sizing(Sizing::Content).show_items(
            ui,
            &source,
            &mut |key, _| match rows.iter().find(|row| row.0 == *key) {
                Some((name, value)) => ListRow::new(*name).trailing(value.clone()),
                None => ListRow::spacer(),
            },
        );
    });
}
