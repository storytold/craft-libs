// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! Writing layer properties. Every dictionary and array on the way may be direct or indirect;
//! [`Slot`] edits either in place and writes an indirect one back only when it changed, and not at
//! all when another entry of the configuration shares it.

use std::collections::HashSet;
use std::rc::Rc;

use crate::cos::{Dict, Document, ObjRef, Object, PdfString};

use super::auto;
use super::outputs::set_applied;
use super::owners::RefCounts;
use super::slot::{DictSlot, Shared, Slot};
use super::work::{Reader, Work};
use super::{
    LayerEdit, LayerError, OutputState, as_group, base_state_off, listed_layers, output_state, plain_dict, require_group, with_default_config,
};

/// Change `layer`'s properties. Refused when `layer` is not listed in the catalog's
/// `/OCProperties /OCGs`, a new name is empty, or a print or export state would land past the
/// usage applications readers read (the document is then unchanged). Also refused, even when the
/// property is already as asked, when the edit has to open a stream where a dictionary belongs (see
/// the [module](super) docs).
///
/// A visibility, lock or name already as asked writes nothing. A print or export state does: it
/// is written again, the layer is taken out of any usage application that recommends another
/// category as well and listed in one of its own, and a state of [`OutputState::WhenVisible`]
/// takes it out of every application for that event. A `/D` that is no dictionary may become an
/// empty one.
///
/// A visibility change also writes the layer's `/ViewState` when it has one and a View application
/// of the default configuration lists the layer. An export state that would change when the layer
/// prints, because a Print application reads it, is refused unless the edit sets the print state too.
pub fn set_properties(doc: &mut Document, layer: ObjRef, edit: &LayerEdit) -> Result<(), LayerError> {
    set_properties_all(doc, &[layer], edit)
}

/// [`set_properties`] for all of `layers` at once: each list they share is read and written once,
/// so the time grows with the size of the file's layer data and not with its product with the number
/// of layers. An error leaves the document as it was, whichever layer it is about. For every layer
/// of a file, pass what [`layers`](super::layers) returns.
pub fn set_properties_all(doc: &mut Document, layers: &[ObjRef], edit: &LayerEdit) -> Result<(), LayerError> {
    if edit.name.as_deref().is_some_and(str::is_empty) {
        return Err(LayerError::EmptyName);
    }
    if layers.is_empty() {
        return Ok(());
    }
    // Built on a copy and kept only when the whole edit succeeds; the copy is charged first.
    let work = Rc::new(Work::of(doc));
    work.charge_dict(doc.trailer())?;
    let mut staged = doc.clone();
    // Only an edit of the configuration asks who holds an object, and counting reads the whole file.
    let counts = if edit.touches_config() { RefCounts::of(doc) } else { RefCounts::uncounted() };
    work.finish(edit_layers(&mut staged, layers, edit, &counts, &work))?;
    *doc = staged;
    Ok(())
}

/// Edits `layers` in `doc`, which is left half edited by an error. `counts` were read from `doc`.
pub(super) fn edit_layers(doc: &mut Document, layers: &[ObjRef], edit: &LayerEdit, counts: &RefCounts, work: &Rc<Work>) -> Result<(), LayerError> {
    let mut seen = HashSet::new();
    let layers: Vec<ObjRef> = layers.iter().copied().filter(|l| seen.insert(*l)).collect();
    let mut reader = work.reader(doc);
    let listed = listed_layers(&mut reader)?;
    for layer in &layers {
        require_group(&mut reader, &listed, *layer)?;
    }
    let switched = edit.visible.map(|visible| shown_otherwise(&mut reader, &layers, visible)).unwrap_or_default();
    let before = if edit.sets_outputs() {
        work.charge_dict(doc.trailer())?;
        Some(doc.clone())
    } else {
        None
    };
    apply(doc, &layers, edit, &switched, counts, work)?;
    if let Some(before) = before {
        if let Some(visible) = edit.visible {
            follow_view_state(doc, &layers, visible, work)?;
        }
        within_reach(&mut work.reader(doc), &layers, edit)?;
        keeps_others(work.reader(&before), work.reader(doc), &seen, edit)?;
        keeps_printing(work.reader(&before), work.reader(doc), &layers, edit)?;
    }
    Ok(())
}

/// Writes the view state of those of `layers` that the edit's print and export states left showing
/// otherwise than `visible`: dropping an emptied application can move a View application, and with
/// it a view state that did not count before, into reach.
fn follow_view_state(doc: &mut Document, layers: &[ObjRef], visible: bool, work: &Rc<Work>) -> Result<(), LayerError> {
    let moved = shown_otherwise(&mut work.reader(doc), layers, visible);
    if moved.is_empty() {
        return Ok(());
    }
    let edit = LayerEdit { visible: Some(visible), ..LayerEdit::default() };
    for layer in layers.iter().filter(|l| moved.contains(l)) {
        let mut group = DictSlot::indirect(doc, *layer, work)?;
        edit_group(doc, &mut group.dict, &edit, true, work)?;
        group.close(doc)?;
    }
    let left = shown_otherwise(&mut work.reader(doc), layers, visible);
    if left.is_empty() { Ok(()) } else { Err(LayerError::ViewBeyondReaders) }
}

/// Those of `layers` that do not show by default as `visible` says, by the rules of
/// [`properties`](super::properties); each list is read once. The others keep their entries.
fn shown_otherwise(reader: &mut Reader, layers: &[ObjRef], visible: bool) -> HashSet<ObjRef> {
    let by_state = applied(reader, "View", b"View", &auto::VIEW);
    let (on, off, base_off) = with_default_config(reader, |reader, config| {
        let Some(config) = config else { return Default::default() };
        let mut list = |key: &[u8]| -> HashSet<ObjRef> {
            let list = reader.entry(config, key);
            list.as_array().into_iter().flatten().filter_map(Object::as_ref).collect()
        };
        let (on, off) = (list(b"ON"), list(b"OFF"));
        (on, off, base_state_off(reader, config))
    });
    let mut shows = |layer: &ObjRef| {
        let state = if by_state.contains(layer) { view_state(reader, *layer) } else { OutputState::WhenVisible };
        match state {
            OutputState::Always => true,
            OutputState::Never => false,
            OutputState::WhenVisible => !off.contains(layer) && (on.contains(layer) || !base_off),
        }
    };
    layers.iter().copied().filter(|l| shows(l) != visible).collect()
}

/// The `/ViewState` of `layer`'s `/Usage`.
fn view_state(reader: &mut Reader, layer: ObjRef) -> OutputState {
    usage_state(reader, layer, b"View", b"ViewState")
}

/// The state at `key` in the `category` of `layer`'s `/Usage`.
fn usage_state(reader: &mut Reader, layer: ObjRef, category: &[u8], key: &[u8]) -> OutputState {
    let layer = Object::Ref(layer);
    let group = reader.look(&layer);
    let Some(group) = group.as_dict() else { return OutputState::WhenVisible };
    let usage = reader.entry(group, b"Usage");
    output_state(reader, usage.as_dict(), category, key)
}

/// Those of `layers` that have a `/ViewState` and are listed by a View application of the default
/// configuration with View in its `/Category` array. An application past the limits of
/// [`auto::VIEW`] counts, and so does a category name written as a reference, since a reader with
/// other limits applies them. Each list searched is charged, so a search that is too long is refused.
/// Applications whose category cannot include View are skipped before reading their groups. An
/// indirect category array or name is resolved only when a listed layer has a view state.
fn viewed(reader: &mut Reader, layers: impl Iterator<Item = ObjRef>, work: &Work) -> Result<HashSet<ObjRef>, LayerError> {
    let mut wanted: HashSet<ObjRef> = layers.collect();
    let (mut stated, mut found) = (HashSet::new(), HashSet::new());
    if wanted.is_empty() {
        return Ok(found);
    }
    with_default_config(reader, |reader, config| -> Result<(), LayerError> {
        let Some(config) = config else { return Ok(()) };
        let list = reader.entry(config, b"AS");
        for application in list.as_array().into_iter().flatten() {
            let application = reader.look(application);
            if !auto::is_for(reader, &application, b"View") {
                continue;
            }
            let Some(application) = application.as_dict() else { continue };
            let Some(category) = application.get(b"Category") else { continue };
            work.charge(category)?;
            let may_apply = match category {
                Object::Ref(_) => true,
                Object::Array(names) => names.iter().any(|name| matches!(name, Object::Ref(_)) || name.as_name() == Some(b"View")),
                _ => false,
            };
            if !may_apply {
                continue;
            }
            let groups = reader.entry(application, b"OCGs");
            work.charge(&groups)?;
            let mut listed = Vec::new();
            for group in groups.as_array().into_iter().flatten().filter_map(Object::as_ref) {
                if !wanted.contains(&group) {
                    continue;
                }
                if stated.contains(&group) || has_view_state(reader, group) {
                    stated.insert(group);
                    listed.push(group);
                } else {
                    wanted.remove(&group);
                }
            }
            if !listed.is_empty() {
                let names = reader.look(category);
                if matches!(category, Object::Ref(_)) {
                    work.charge(&names)?;
                }
                if names.as_array().into_iter().flatten().any(|name| reader.name(name).as_deref() == Some(b"View")) {
                    found.extend(listed.into_iter().filter(|group| wanted.remove(group)));
                }
            }
            if wanted.is_empty() {
                break;
            }
        }
        Ok(())
    })?;
    Ok(found)
}

/// Whether the print and export states `edit` lists are applied to every one of `layers` in the
/// document of `reader`, as the readers read the usage applications.
fn within_reach(reader: &mut Reader, layers: &[ObjRef], edit: &LayerEdit) -> Result<(), LayerError> {
    for (state, event) in [(edit.print, "Print"), (edit.export, "Export")] {
        if state.is_none_or(|s| s.state_name().is_none()) {
            continue;
        }
        let read = applied(reader, event, event.as_bytes(), &auto::OUTPUT);
        if !layers.iter().all(|l| read.contains(l)) {
            return Err(LayerError::OutputBeyondReaders(event));
        }
    }
    Ok(())
}

/// The groups that readers apply `category` to for `event`, none without a default configuration.
fn applied(reader: &mut Reader, event: &str, category: &[u8], caps: &auto::Caps) -> HashSet<ObjRef> {
    with_default_config(reader, |reader, config| {
        config.map(|c| auto::applied_groups(reader, c, event.as_bytes(), category, caps)).unwrap_or_default()
    })
}

/// Whether every layer but those `edited` keeps the recommendations readers read for it: listing or
/// unlisting a layer can push another's usage application past the budget, or free budget for one
/// that was out of reach. Print reads the Print, View and Export categories of a Print application.
/// The edited layers are held to the same except for the states `edit` asks to change. `old` reads
/// the document before the edit and `new` the one after it.
fn keeps_others(mut old: Reader, mut new: Reader, edited: &HashSet<ObjRef>, edit: &LayerEdit) -> Result<(), LayerError> {
    if !with_default_config(&mut old, |_, c| c.is_some()) || !with_default_config(&mut new, |_, c| c.is_some()) {
        return Ok(());
    }
    let reads: [(&'static str, bool, &[&[u8]]); 2] =
        [("Print", edit.print.is_some(), &[b"Print", b"View", b"Export"]), ("Export", edit.export.is_some(), &[b"Export"])];
    for (event, asked, categories) in reads {
        for category in categories {
            let was = applied(&mut old, event, category, &auto::OUTPUT);
            let now = applied(&mut new, event, category, &auto::OUTPUT);
            if was.symmetric_difference(&now).any(|g| !(asked && edited.contains(g))) {
                return Err(LayerError::OutputBeyondReaders(event));
            }
        }
    }
    let was = applied(&mut old, "View", b"View", &auto::VIEW);
    let now = applied(&mut new, "View", b"View", &auto::VIEW);
    // Dropping an emptied application moves the ones after it up, into or out of the few View reads.
    // The edited layers count too unless the edit sets their visibility.
    let mut changed = was.symmetric_difference(&now).filter(|g| edit.visible.is_none() || !edited.contains(g));
    let shows_by_state = |g: &ObjRef| view_state(&mut old, *g) != OutputState::WhenVisible;
    if changed.any(shows_by_state) { Err(LayerError::ViewBeyondReaders) } else { Ok(()) }
}

/// Whether the export state `edit` writes leaves the printing of `layers` as it was. A Print
/// application with Export among its categories prints a layer by its export state as well. `old`
/// reads the document before the edit and `new` the one after it, whose Print applications list the
/// same layers ([`keeps_others`]). The print and view states are those after the edit.
fn keeps_printing(mut old: Reader, mut new: Reader, layers: &[ObjRef], edit: &LayerEdit) -> Result<(), LayerError> {
    if edit.export.is_none() || edit.print.is_some() {
        return Ok(());
    }
    let by_export = applied(&mut new, "Print", b"Export", &auto::OUTPUT);
    if !layers.iter().any(|l| by_export.contains(l)) {
        return Ok(());
    }
    let by_print = applied(&mut new, "Print", b"Print", &auto::OUTPUT);
    let by_view = applied(&mut new, "Print", b"View", &auto::OUTPUT);
    for layer in layers.iter().filter(|l| by_export.contains(l)) {
        let before = usage_state(&mut old, *layer, b"Export", b"ExportState");
        let after = usage_state(&mut new, *layer, b"Export", b"ExportState");
        if before == after {
            continue;
        }
        let print = if by_print.contains(layer) { usage_state(&mut new, *layer, b"Print", b"PrintState") } else { OutputState::WhenVisible };
        let view = if by_view.contains(layer) { view_state(&mut new, *layer) } else { OutputState::WhenVisible };
        if combined([print, view, before]) != combined([print, view, after]) {
            return Err(LayerError::PrintFollowsExport);
        }
    }
    Ok(())
}

/// What the recommendations `states` come to: off when one is off, on when one is on and none is
/// off. [`OutputState::WhenVisible`] recommends nothing.
fn combined(states: [OutputState; 3]) -> OutputState {
    [OutputState::Never, OutputState::Always].into_iter().find(|s| states.contains(s)).unwrap_or(OutputState::WhenVisible)
}

/// Makes the edit: each layer's own group first, then the lists of the default configuration, each
/// opened once. The visibility of the layers not in `switched` is as asked already and not written.
fn apply(
    doc: &mut Document,
    layers: &[ObjRef],
    edit: &LayerEdit,
    switched: &HashSet<ObjRef>,
    counts: &RefCounts,
    work: &Rc<Work>,
) -> Result<(), LayerError> {
    let viewed = viewed(&mut work.reader(doc), layers.iter().copied().filter(|l| switched.contains(l)), work)?;
    for layer in layers {
        let mut group = DictSlot::indirect(doc, *layer, work)?;
        edit_group(doc, &mut group.dict, edit, viewed.contains(layer), work)?;
        group.close(doc)?;
    }
    if !edit.touches_config() {
        return Ok(());
    }
    let root = doc.root().ok_or(LayerError::NoCatalog)?;
    let mut catalog = DictSlot::indirect(doc, root, work)?;
    let shared = Shared::of_catalog(doc, &catalog.dict, counts, work);
    let mut ocp = DictSlot::take(doc, &mut catalog.dict, b"OCProperties", &shared)?;
    let mut config = DictSlot::take(doc, &mut ocp.dict, b"D", &shared)?;
    edit_default_config(doc, &mut config.dict, layers, edit, switched, &shared)?;
    if config.empty_direct() && ocp.dict.get(b"D").is_none() {
        return Ok(());
    }
    let config = config.close(doc)?;
    ocp.dict.set("D", config);
    let ocp = ocp.close(doc)?;
    catalog.dict.set("OCProperties", ocp);
    catalog.close(doc)?;
    Ok(())
}

/// Add an empty layer named `name` with the properties `edit` gives (its name is ignored); it
/// shows by default unless `edit` says otherwise. It is listed in `/OCGs` and at the end of the
/// default configuration's `/Order`. A file whose `/Order` is missing gets one listing every
/// layer (see [`layers`](super::layers)), since readers that build their list from `/Order` would
/// otherwise show only the new one.
pub fn add_layer(doc: &mut Document, name: &str, edit: &LayerEdit) -> Result<ObjRef, LayerError> {
    if name.is_empty() {
        return Err(LayerError::EmptyName);
    }
    let root = doc.root().ok_or(LayerError::NoCatalog)?;
    if plain_dict(&doc.get(root)).is_none() {
        return Err(LayerError::NoCatalog);
    }
    let mut group = Dict::new();
    group.set("Type", Object::name("OCG"));
    group.set("Name", Object::String(PdfString::text(name)));
    let group = Object::Dict(group);
    let work = Rc::new(Work::of(doc));
    // The new group is a value this call makes, charged like a copied one.
    work.charge(&group)?;
    // Built on a copy and kept only when the whole addition succeeds; the copy is charged first.
    work.charge_dict(doc.trailer())?;
    let mut staged = doc.clone();
    let layer = staged.add(group);
    let mut counts = RefCounts::of(doc);
    work.finish(register(&mut staged, root, layer, &mut counts, &work))?;
    let rest = LayerEdit { name: None, visible: Some(edit.visible.unwrap_or(true)), ..edit.clone() };
    work.finish(edit_layers(&mut staged, &[layer], &rest, &counts, &work))?;
    *doc = staged;
    Ok(layer)
}

/// List `layer` in the catalog's `/OCProperties /OCGs` and its default configuration's `/Order`,
/// creating either where missing.
fn register(doc: &mut Document, root: ObjRef, layer: ObjRef, counts: &mut RefCounts, work: &Rc<Work>) -> Result<(), LayerError> {
    let me = Object::Ref(layer);
    let mut catalog = DictSlot::indirect(doc, root, work)?;
    let shared = Shared::of_catalog(doc, &catalog.dict, counts, work);
    let mut ocp = DictSlot::take(doc, &mut catalog.dict, b"OCProperties", &shared)?;
    let mut config = DictSlot::take(doc, &mut ocp.dict, b"D", &shared)?;
    let mut ocgs = Slot::take(doc, &mut ocp.dict, b"OCGs", &shared)?;
    let earlier = earlier_layers(&mut work.reader(doc), &ocgs.value);
    push(&mut ocgs.value, me.clone());
    let ocgs = ocgs.close(doc)?;
    ocp.dict.set("OCGs", ocgs);
    // An `/Order` that is missing, empty or not an array lists no layer, so one is made listing
    // them all; otherwise the new layer is the only one a reader building its list from it shows.
    let mut order = Slot::take(doc, &mut config.dict, b"Order", &shared)?;
    if matches!(&order.value, Object::Array(a) if !a.is_empty()) {
        push(&mut order.value, me);
    } else {
        order.value = Object::Array(earlier.into_iter().chain([me]).collect());
    }
    let order = order.close(doc)?;
    config.dict.set("Order", order);
    let config = config.close(doc)?;
    ocp.dict.set("D", config);
    let ocp = ocp.close(doc)?;
    catalog.dict.set("OCProperties", ocp);
    catalog.close(doc)?;
    counts.absorb(shared.take_copied());
    Ok(())
}

/// The groups `/OCGs` lists, each once: the entries [`layers`](super::layers) keeps, so a new
/// `/Order` names no layer that call leaves out.
fn earlier_layers(reader: &mut Reader, ocgs: &Object) -> Vec<Object> {
    let mut seen = HashSet::new();
    let listed = ocgs.as_array().into_iter().flatten().filter(|o| o.as_ref().is_some_and(|r| seen.insert(r)));
    listed.filter(|o| o.as_ref().is_some_and(|r| as_group(reader, r).is_some())).cloned().collect()
}

/// Append to an array, replacing anything that is not one.
fn push(list: &mut Object, item: Object) {
    match list {
        Object::Array(a) => a.push(item),
        other => *other = Object::Array(vec![item]),
    }
}

/// The edit's part in the layer's own `group`. `by_view_state` is whether the visibility changes,
/// the group has a view state and a View application applies it.
fn edit_group(doc: &mut Document, group: &mut Dict, edit: &LayerEdit, by_view_state: bool, work: &Rc<Work>) -> Result<(), LayerError> {
    if let Some(name) = edit.name.as_deref().filter(|name| !has_name(&mut work.reader(doc), group, name)) {
        let name = Object::String(PdfString::text(name));
        work.charge(&name)?;
        group.set("Name", name);
    }
    let mut states: Vec<UsageState> = Vec::new();
    states.extend(edit.print.map(|state| ("Print", "PrintState", state.state_name())));
    states.extend(edit.export.map(|state| ("Export", "ExportState", state.state_name())));
    // A view auto state would override the default configuration as the file opens, so a
    // `/ViewState` the layer already has follows the new visibility; none is added. One that only
    // a Print or Export application or an alternate configuration reads stays as it is.
    if let Some(visible) = edit.visible
        && by_view_state
    {
        states.push(("View", "ViewState", Some(if visible { "ON" } else { "OFF" })));
    }
    set_usage(doc, group, &states, work)
}

/// Whether `group`'s `/Name`, followed through references, is a string that decodes to `name`.
fn has_name(reader: &mut Reader, group: &Dict, name: &str) -> bool {
    matches!(&*reader.entry(group, b"Name"), Object::String(s) if s.text_eq(name))
}

fn has_view_state(reader: &mut Reader, layer: ObjRef) -> bool {
    let layer = Object::Ref(layer);
    let group = reader.look(&layer);
    let Some(group) = group.as_dict() else { return false };
    let usage = reader.entry(group, b"Usage");
    let Some(usage) = usage.as_dict() else { return false };
    reader.entry(usage, b"View").as_dict().is_some_and(|v| v.get(b"ViewState").is_some())
}

/// A category of `/Usage`, its key, and the name to write there, or `None` to remove it.
type UsageState = (&'static str, &'static str, Option<&'static str>);

/// Write or remove `/Usage /<category> /<key>` for each of `states`. Removing keeps the category's
/// other entries (such as a print `/Subtype`) and drops only what ends up empty.
fn set_usage(doc: &mut Document, group: &mut Dict, states: &[UsageState], work: &Rc<Work>) -> Result<(), LayerError> {
    let nothing_to_do = states.is_empty() || (group.get(b"Usage").is_none() && states.iter().all(|(_, _, name)| name.is_none()));
    if nothing_to_do {
        return Ok(());
    }
    // The group's own copy: a usage dictionary another layer points at is not changed with it.
    let own = Shared::everything(work);
    let mut usage = DictSlot::take(doc, group, b"Usage", &own)?;
    for (category, key, name) in states {
        let mut sub = DictSlot::take(doc, &mut usage.dict, category.as_bytes(), &own)?;
        match name {
            Some(name) => sub.dict.set(*key, Object::name(name)),
            None => {
                sub.dict.remove(key.as_bytes());
            }
        }
        let drop_sub = sub.empty_direct();
        let sub = sub.close(doc)?;
        if drop_sub {
            usage.dict.remove(category.as_bytes());
        } else {
            usage.dict.set(*category, sub);
        }
    }
    let drop_usage = usage.empty_direct();
    let usage = usage.close(doc)?;
    if drop_usage {
        group.remove(b"Usage");
    } else {
        group.set("Usage", usage);
    }
    Ok(())
}

/// The default configuration's part of an edit: `/ON`, `/OFF`, `/Locked` and the print and
/// export usage applications in `/AS`.
fn edit_default_config(
    doc: &mut Document,
    config: &mut Dict,
    layers: &[ObjRef],
    edit: &LayerEdit,
    switched: &HashSet<ObjRef>,
    shared: &Shared,
) -> Result<(), LayerError> {
    if let Some(visible) = edit.visible
        && !switched.is_empty()
    {
        let base_off = base_state_off(&mut shared.work().reader(doc), config);
        let layers: Vec<ObjRef> = layers.iter().copied().filter(|l| switched.contains(l)).collect();
        set_members(doc, config, "ON", &layers, visible && base_off, shared)?;
        set_members(doc, config, "OFF", &layers, !visible && !base_off, shared)?;
    }
    if let Some(locked) = edit.locked {
        set_members(doc, config, "Locked", layers, locked, shared)?;
    }
    for (state, event) in [(edit.print, "Print"), (edit.export, "Export")] {
        if let Some(state) = state {
            set_applied(doc, config, event, layers, state.state_name().is_some(), shared)?;
        }
    }
    Ok(())
}

/// Put `layers` in the array at `key`, each once, or take them out; an absent array is created only
/// to add to it, and an array already as asked is left as it is.
fn set_members(doc: &mut Document, config: &mut Dict, key: &str, layers: &[ObjRef], member: bool, shared: &Shared) -> Result<(), LayerError> {
    let all = || Object::Array(layers.iter().copied().map(Object::Ref).collect());
    if config.get(key.as_bytes()).is_none() {
        if member {
            config.set(key, all());
        }
        return Ok(());
    }
    let mut list = Slot::take(doc, config, key.as_bytes(), shared)?;
    match &mut list.value {
        Object::Array(a) if member => {
            let present: HashSet<ObjRef> = a.iter().filter_map(Object::as_ref).collect();
            a.extend(layers.iter().copied().filter(|l| !present.contains(l)).map(Object::Ref));
        }
        Object::Array(a) => {
            let removed: HashSet<ObjRef> = layers.iter().copied().collect();
            a.retain(|o| o.as_ref().is_none_or(|r| !removed.contains(&r)));
        }
        other if member => *other = all(),
        Object::Null => return Ok(()),
        _ => {}
    }
    let list = list.close(doc)?;
    config.set(key, list);
    Ok(())
}
