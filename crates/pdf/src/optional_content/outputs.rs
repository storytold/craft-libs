// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! The `/AS` usage applications that make a layer's print or export state apply (§8.11.4.4).
//!
//! Printing combines every recommendation a Print-event application makes for a group, one per
//! category it names, and the group is on only if all are. So an application that is for the layer's
//! output state alone, naming only that state's category, is the one place the state is applied;
//! the layer is kept out of applications that also recommend something else (such as a view state).

use std::collections::HashSet;

use crate::cos::{Dict, Document, ObjRef, Object};

use super::LayerError;
use super::auto::{self, OUTPUT};
use super::slot::{Shared, Slot};
use super::work::Reader;

/// List `layers` in the usage application for `event` that applies their own state (creating one
/// if there is none), or take them out of every application for `event`, dropping a direct one left
/// with no groups and an `/AS` left empty. Applications for other events, and other groups, are
/// kept. Each application is opened once, whatever the number of layers.
pub(crate) fn set_applied(
    doc: &mut Document,
    config: &mut Dict,
    event: &str,
    layers: &[ObjRef],
    listed: bool,
    shared: &Shared,
) -> Result<(), LayerError> {
    if config.get(b"AS").is_none() {
        if listed {
            config.set("AS", Object::Array(vec![usage_application(event, layers)]));
        }
        return Ok(());
    }
    let mut list = Slot::take(doc, config, b"AS", shared)?;
    let Object::Array(entries) = &mut list.value else {
        if listed {
            list.value = Object::Array(vec![usage_application(event, layers)]);
            let list = list.close(doc)?;
            config.set("AS", list);
        } else {
            list.put_back(config, b"AS");
        }
        return Ok(());
    };
    let (for_event, own) = read_applications(&mut shared.work().reader(doc), entries, event, listed);
    let mut change = Change {
        event,
        layers: layers.iter().copied().collect(),
        listed,
        // A layer that an application of its own lists is not given to another as well.
        pending: layers.iter().copied().filter(|l| listed && !own.contains(l)).collect(),
    };
    let mut kept = Vec::with_capacity(entries.len().saturating_add(1));
    for (entry, for_event) in std::mem::take(entries).into_iter().zip(for_event) {
        if !for_event {
            kept.push(entry);
            continue;
        }
        let mut app = Slot::of(doc, entry, shared)?;
        let emptied = match &mut app.value {
            Object::Dict(d) => edit_application(doc, d, &mut change, shared)?,
            Object::Stream(s) => keep_stream(doc, &mut s.dict, &mut change, shared)?,
            _ => false,
        };
        let indirect = app.is_indirect();
        let app = app.close(doc)?;
        if !emptied || indirect {
            kept.push(app);
        }
    }
    if !change.pending.is_empty() {
        kept.push(usage_application(event, &change.pending));
    }
    *entries = kept;
    let drop_list = matches!(&list.value, Object::Array(a) if a.is_empty()) && !list.is_indirect();
    let list = list.close(doc)?;
    if drop_list {
        config.remove(b"AS");
    } else {
        config.set("AS", list);
    }
    Ok(())
}

/// Which of `entries` are applications for `event`, and, when `listed`, the groups that readers
/// find in one that is for the event's category alone (one past their budget does not count).
fn read_applications(reader: &mut Reader, entries: &[Object], event: &str, listed: bool) -> (Vec<bool>, HashSet<ObjRef>) {
    let name = event.as_bytes();
    let for_event = entries
        .iter()
        .map(|entry| {
            let application = reader.look(entry);
            auto::is_for(reader, &application, name)
        })
        .collect();
    let mut own = HashSet::new();
    if listed {
        auto::walk_applied(reader, entries, name, name, &OUTPUT, &mut |recommends, group| {
            if recommends.only(name) {
                own.insert(group);
            }
            true
        });
    }
    (for_event, own)
}

/// What an edit asks of the applications for one event.
#[derive(Clone)]
struct Change<'a> {
    event: &'a str,
    layers: HashSet<ObjRef>,
    /// Whether the layers are to be listed.
    listed: bool,
    /// The layers still to be listed: the first application of the event's own gains them.
    pending: Vec<ObjRef>,
}

/// Apply `change` to one application for its event. Whether it listed a layer and now lists
/// nothing.
fn edit_application(doc: &mut Document, app: &mut Dict, change: &mut Change, shared: &Shared) -> Result<bool, LayerError> {
    let mut reader = shared.work().reader(doc);
    shared.work().charge(&reader.entry(app, b"Category"))?;
    let mut left = usize::MAX;
    let recommends = auto::categories(&mut reader, app, &OUTPUT, &mut left);
    let own = recommends.only(change.event.as_bytes());
    let mixed = recommends.any() && !own;
    let mut groups = Slot::take(doc, app, b"OCGs", shared)?;
    let mut emptied = false;
    match &mut groups.value {
        Object::Array(a) if !change.listed || mixed => {
            let before = a.len();
            a.retain(|o| o.as_ref().is_none_or(|r| !change.layers.contains(&r)));
            emptied = a.is_empty() && a.len() != before;
        }
        Object::Array(a) if own => {
            let present: HashSet<ObjRef> = a.iter().filter_map(Object::as_ref).collect();
            a.extend(change.pending.drain(..).filter(|l| !present.contains(l)).map(Object::Ref));
        }
        Object::Array(_) => {}
        other if own && !change.pending.is_empty() => {
            *other = Object::Array(change.pending.drain(..).map(Object::Ref).collect());
        }
        _ => {
            groups.put_back(app, b"OCGs");
            return Ok(false);
        }
    }
    let groups = groups.close(doc)?;
    app.set("OCGs", groups);
    Ok(emptied)
}

/// Checks that `change` leaves the application `dict`, a stream's dictionary, as it is: the renderer
/// reads it, but an edit can't write a stream as a dictionary. Refused when it would change it.
fn keep_stream(doc: &mut Document, dict: &mut Dict, change: &mut Change, shared: &Shared) -> Result<bool, LayerError> {
    let before = dict.clone();
    let mut trial = change.clone();
    let emptied = edit_application(doc, dict, &mut trial, shared)?;
    if emptied || *dict != before {
        return Err(LayerError::Damaged("a usage application that is a stream would have to change".into()));
    }
    *change = trial;
    Ok(false)
}

/// A usage application (§8.11.4.4) applying `event`'s usage entry to `layers`.
fn usage_application(event: &str, layers: &[ObjRef]) -> Object {
    let mut d = Dict::new();
    d.set("Event", Object::name(event));
    d.set("OCGs", Object::Array(layers.iter().copied().map(Object::Ref).collect()));
    d.set("Category", Object::Array(vec![Object::name(event)]));
    Object::Dict(d)
}
