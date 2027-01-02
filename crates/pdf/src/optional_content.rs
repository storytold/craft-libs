//! Layer properties: read and write optional content groups (ISO 32000-2 §8.11).
//!
//! Reads and changes what a layer's Properties dialog shows: its name, its default state
//! (shown or hidden when the file opens), whether it is locked, and when it prints and exports.
//! Also adds a new, empty layer. Viewing choices (the eye icon) are not here: they live in the
//! session and never change the file.
//!
//! Where each property lives:
//! - name: the group's `/Name` (§8.11.2.1);
//! - default state and lock: membership in the default configuration's `/ON`, `/OFF` and
//!   `/Locked` arrays, with `/BaseState` deciding which of `/ON` and `/OFF` speaks (§8.11.4.3);
//! - print and export: the group's `/Usage` `/Print /PrintState` and `/Export /ExportState`,
//!   which apply only to groups listed in a matching `/AS` usage application of the default
//!   configuration (§8.11.4.4), so both are written together.
//!
//! # Against the renderer's reading
//!
//! The interpreter that draws a page (`interpret`, `raster`) reads the same default
//! configuration, with its own code. Where both read it they agree on the rows that
//! `tests/optional_content/renderer.rs` draws and compares (70 rows, each read by [`properties`] and
//! drawn; the rules, the limits and the open differences are in
//! `docs/pdf-layer-interpretation-contract.md`):
//! - no `/D`: every group shows (a file with no `/OCProperties` has no layers here, so
//!   [`properties`] refuses every group);
//! - `/BaseState /OFF` hides every group, `/ON` then shows the ones it lists, and `/OFF` is read
//!   last so it wins; `/Unchanged` and unknown values act as `/ON`;
//! - a usage application (`/AS`) with `/Event /View` and a direct `/View` name in `/Category`
//!   makes a listed group follow its `/Usage /View /ViewState`, over the lists; at most 256
//!   applications, 16 categories per application and 4,096 groups are read.
//!
//! An edit leaves the file as it was for a name, lock or visibility that is already as asked. A
//! print or export state is applied again instead: the layer leaves any usage application that
//! also recommends another category and joins one of its own, and a state of
//! [`OutputState::WhenVisible`] takes it out of every application for that event.
//!
//! Where they differ, by design (each has a test):
//! - The renderer evaluates content membership (`/OC`, `/OCMD`, `/P`); this module reads and
//!   writes groups, and an `/OCMD` is never one, even when `/OCGs` lists it.
//! - Only groups listed in `/OCProperties /OCGs` whose object is a plain dictionary are layers
//!   here. The renderer also reads a stream's dictionary as a group, so a stream that `/OCGs`
//!   lists is no layer here; likewise a catalog that is a stream. The renderer takes any reference
//!   in `/ON` and `/OFF`, so it hides a group that `/OCGs` does not list, or lists as a null or a
//!   reference to the group.
//! - Everything else is read as the renderer reads it, which takes a stream's dictionary where it
//!   wants a dictionary: `/OCProperties`, `/D`, a usage application, `/Usage` and its categories. An
//!   edit never writes a stream back as a dictionary: it returns [`LayerError::Damaged`] and leaves
//!   the document as it was. When `/OCProperties` or `/D` is a stream, every edit but a rename is
//!   refused. When `/Usage` or the category in it is a stream, so is one that writes a state there:
//!   the print or export state, or the visibility of a layer that has a view state. Both hold even
//!   if the property is already as asked, except that a layer that shows as asked already has no
//!   view state to write, so its visibility is not refused. A usage application that is a stream
//!   refuses only an edit that would change the stream. When its `/OCGs` is a reference, the list is
//!   an object of its own: an edit changes that list and leaves the stream alone, unless the list,
//!   or what leads to it, has another holder or that can't be ruled out, where the change would need
//!   a copy of the list in the stream.
//! - A stream where an array belongs is no list to either. An edit that adds to one writes an array
//!   in its place and leaves the stream object as it was.
//! - The renderer applies the View state only when its `view_auto_state` setting is on (the
//!   default); here it always applies.
//! - `/Locked` and the Print and Export states are read here only: the renderer draws for the
//!   screen.
//!
//! Not drawn, so not compared: the larger limits for Print and Export (1,024 applications, 65,536
//! items), which printing reads and the renderer does not, and `/VE`, which only the renderer
//! evaluates.
//!
//! The rules are written twice. The interpreter reads its own vendored object model
//! (`hayro_syntax`) and `craft-pdf` depends on it, so the interpreter cannot call this module; the
//! comparison table is what keeps the two together.
//!
//! # Limits on the work of one call
//!
//! A file's size does not bound the size of its objects: in a compressed object stream a few
//! kilobytes can hold a list of a million entries, and many object numbers can name one place in
//! it, each a list of its own. So every limit here is on what is read, kept and copied.
//!
//! Loaded: at most 8 MiB of objects are kept at hand, and one larger object. A call loads at most
//! 512 MiB in all, and 16 bytes more for each byte of the file. An edit, [`layers`] and
//! [`all_properties`] may load 16 KiB more for each layer the file lists, up to 65,536 layers. An
//! object counts each time it is loaded, at its size in memory or at the reading it took, whichever
//! is more: 8 for each byte of its text, 1 for each byte of an object stream decoded for it, and an
//! eighth of the file's size for a search of the file. An object that cannot be read counts for its reading too. In
//! [`all_properties`] the text of each layer's name counts once more, as each layer gets a copy; beside the objects it keeps
//! which layers each list of the configuration names.
//!
//! Copied: an edit copies the objects it changes, at every depth. It may copy 1,048,576 values, and
//! 128 more for each layer the file lists, up to 8,388,608; and one more for each byte of the file,
//! up to 8,388,608 again. A number, a reference or a dictionary key is one value. The text of a
//! name, a string or a key is one more for every 32 bytes or part of them. An object is counted
//! each time it is copied: several usage applications may name one shared object, and each gets its
//! own copy. A value inside an object is counted once, with that object.
//! A name an edit writes counts the same, once for each layer it is written to, as does the new group of
//! [`add_layer`].
//!
//! References are followed as far as the reader follows them (32 hops). An edit that has to open a
//! value behind a longer chain, or one that is a reference cycle, returns [`LayerError::Damaged`]
//! and does not take its end for absent. A value the edit only reads (`/AS` entries, `/BaseState`,
//! `/Event`, `/Category`) behind a longer chain is skipped as the renderer skips it, and a
//! `/OCProperties` or `/OCGs` behind one lists no layers.
//!
//! An edit also scans the file once for shared references. That scan has its own limits, and when
//! it reaches one every object counts as shared. Not counted: what opening the file took, and the
//! one search of the file for where its streams end, which a damaged stream starts.
//!
//! A call past a limit returns [`LayerError::TooMuchWork`], and an edit leaves the document
//! unchanged. Small files made for it can reach either limit; ordinary files of tens of thousands
//! of layers stay below both.

mod auto;
mod outputs;
mod owners;
mod slot;
#[cfg(test)]
mod stacked;
mod work;
mod write;

use std::collections::HashSet;
use std::sync::Arc;

use crate::cos::{Dict, Document, ObjRef, Object};

use work::{Reader, Work};

pub use write::{add_layer, set_properties, set_properties_all};

/// When a layer prints or exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputState {
    /// As it shows on screen: no usage entry for the event.
    WhenVisible,
    /// Always, even while hidden.
    Always,
    /// Never, even while shown.
    Never,
}

impl OutputState {
    /// The `/PrintState` or `/ExportState` value, `None` for [`Self::WhenVisible`].
    fn state_name(self) -> Option<&'static str> {
        match self {
            Self::WhenVisible => None,
            Self::Always => Some("ON"),
            Self::Never => Some("OFF"),
        }
    }
}

/// Changes to one layer; `None` leaves that property as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerEdit {
    pub name: Option<String>,
    /// Shown when the file opens (the default configuration's state).
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub print: Option<OutputState>,
    pub export: Option<OutputState>,
}

impl LayerEdit {
    /// Whether the edit changes a print or export state, listing it or taking it out.
    fn sets_outputs(&self) -> bool {
        self.print.is_some() || self.export.is_some()
    }

    fn touches_config(&self) -> bool {
        self.visible.is_some() || self.locked.is_some() || self.print.is_some() || self.export.is_some()
    }
}

/// A layer's properties as the file states them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayerProperties {
    pub name: String,
    /// Shown when the file opens: the layer's `/Usage /View /ViewState` when a View application
    /// lists it, otherwise the default configuration's `/BaseState`, `/ON` and `/OFF`.
    pub visible: bool,
    pub locked: bool,
    pub print: OutputState,
    pub export: OutputState,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LayerError {
    #[error("the document has no catalog")]
    NoCatalog,
    #[error("object {0} {1} is not one of the document's layers")]
    NotALayer(u32, u16),
    #[error("a layer's name can't be empty")]
    EmptyName,
    #[error("the document's usage applications are past what readers read, so the {0} state would not apply")]
    OutputBeyondReaders(&'static str),
    #[error("the edit would move another layer's view state past the usage applications readers read, which may change whether it shows")]
    ViewBeyondReaders,
    #[error("the document's layer data takes more reading or copying than one call may do")]
    TooMuchWork,
    #[error("the document's objects are damaged: {0}")]
    Damaged(String),
}

/// The layers of `doc` that [`properties`] reads and [`set_properties`] edits, in the order of the
/// catalog's `/OCProperties /OCGs` and each once. An entry whose object is not a plain dictionary (a
/// stream is left out, though the renderer reads its dictionary), or is a membership dictionary
/// (`/OCMD`), is no layer and is left out. Empty for a file without layers;
/// the one error is [`LayerError::TooMuchWork`].
pub fn layers(doc: &Document) -> Result<Vec<ObjRef>, LayerError> {
    let work = Work::reading_all(doc);
    let layers = layers_with(&mut work.reader(doc));
    work.finish(Ok(layers))
}

fn layers_with(reader: &mut Reader) -> Vec<ObjRef> {
    listed_in_order(reader).into_iter().filter(|r| as_group(reader, *r).is_some()).collect()
}

/// What the catalog's `/OCProperties /OCGs` lists, in its order and each once.
fn listed_in_order(reader: &mut Reader) -> Vec<ObjRef> {
    let mut seen = HashSet::new();
    with_properties(reader, |reader, ocp| {
        let groups = ocp.map(|ocp| reader.entry(ocp, b"OCGs"));
        let groups = groups.as_deref().and_then(Object::as_array).into_iter().flatten();
        groups.filter_map(Object::as_ref).filter(|r| seen.insert(*r)).collect()
    })
}

/// Every layer of `doc` with its properties: the layers [`layers`] lists, in its order, each with
/// what [`properties`] reads for it. The configuration's lists are read once however many layers
/// there are, so this is the way to fill a layer list. Empty for a file without layers; the one error
/// is [`LayerError::TooMuchWork`]. The limit is for the call as a whole, so a file can be refused here
/// though [`properties`] reads each of its layers alone.
pub fn all_properties(doc: &Document) -> Result<Vec<(ObjRef, LayerProperties)>, LayerError> {
    let work = Work::reading_all(doc);
    let all = all_properties_with(&mut work.reader(doc));
    work.finish(all)
}

fn all_properties_with(reader: &mut Reader) -> Result<Vec<(ObjRef, LayerProperties)>, LayerError> {
    let listed = listed_in_order(reader);
    if listed.is_empty() {
        return Ok(Vec::new());
    }
    let config = with_default_config(reader, |reader, config| Config::read(reader, config.unwrap_or(&Dict::new())));
    let mut all = Vec::new();
    for layer in listed {
        let Some(group) = as_group(reader, layer) else { continue };
        let Some(group) = group.as_dict() else { continue };
        let name = reader.entry(group, b"Name");
        // Many layers may name one string, and each gets a copy of it.
        if let Object::String(s) = &*name
            && !reader.spend_text(s.bytes.len())
        {
            return Err(LayerError::TooMuchWork);
        }
        let name = layer_name(&name);
        let usage = reader.entry(group, b"Usage");
        let listing = config.of(reader, usage.as_dict(), layer);
        all.push((layer, properties_under(name, &listing)));
    }
    Ok(all)
}

/// The properties of `layer`, which must be listed in the catalog's `/OCProperties /OCGs`.
pub fn properties(doc: &Document, layer: ObjRef) -> Result<LayerProperties, LayerError> {
    let work = Work::reading(doc);
    work.finish(properties_with(&mut work.reader(doc), layer))
}

fn properties_with(reader: &mut Reader, layer: ObjRef) -> Result<LayerProperties, LayerError> {
    let listed = listed_layers(reader)?;
    let group = require_group(reader, &listed, layer)?;
    let empty = Dict::new();
    let group = group.as_dict().unwrap_or(&empty);
    let name = layer_name(&reader.entry(group, b"Name"));
    let usage = reader.entry(group, b"Usage");
    Ok(with_default_config(reader, |reader, config| {
        let listing = Listing::read(reader, config.unwrap_or(&empty), usage.as_dict(), layer);
        properties_under(name, &listing)
    }))
}

/// A group with no usable name is listed as "Layer", as a viewer lists it.
fn layer_name(name: &Object) -> String {
    match name {
        Object::String(s) => s.to_text(),
        _ => "Layer".to_string(),
    }
}

/// What the default configuration says of one layer.
struct Listing {
    base_off: bool,
    on: bool,
    off: bool,
    locked: bool,
    /// The layer's own view state, where a usage application for the View event applies to it.
    view: Option<bool>,
    /// The same for the Print and Export events.
    print: OutputState,
    export: OutputState,
}

impl Listing {
    /// Reads `config` for `layer` alone, whose `/Usage` is `usage`.
    fn read(reader: &mut Reader, config: &Dict, usage: Option<&Dict>, layer: ObjRef) -> Self {
        let listed = |reader: &mut Reader, key: &[u8]| {
            let list = reader.entry(config, key);
            list.as_array().is_some_and(|a| a.iter().any(|o| o.as_ref() == Some(layer)))
        };
        let base_off = base_state_off(reader, config);
        let off = listed(reader, b"OFF");
        let on = !off && listed(reader, b"ON");
        let view = view_state(reader, usage).filter(|_| auto::applies(reader, config, b"View", b"View", layer, &auto::VIEW));
        let mut output = |event: &[u8], key: &[u8]| {
            let applies = auto::applies(reader, config, event, event, layer, &auto::OUTPUT);
            output_state_if(applies, reader, usage, event, key)
        };
        let (print, export) = (output(b"Print", b"PrintState"), output(b"Export", b"ExportState"));
        Self { base_off, on, off, locked: listed(reader, b"Locked"), view, print, export }
    }
}

/// What the default configuration says of every layer.
struct Config {
    base_off: bool,
    on: HashSet<ObjRef>,
    off: HashSet<ObjRef>,
    locked: HashSet<ObjRef>,
    view: HashSet<ObjRef>,
    print: HashSet<ObjRef>,
    export: HashSet<ObjRef>,
}

impl Config {
    fn read(reader: &mut Reader, config: &Dict) -> Self {
        let listed = |reader: &mut Reader, key: &[u8]| -> HashSet<ObjRef> {
            let list = reader.entry(config, key);
            list.as_array().into_iter().flatten().filter_map(Object::as_ref).collect()
        };
        let base_off = base_state_off(reader, config);
        let applications = reader.entry(config, b"AS");
        let applications = applications.as_array().map_or(&[][..], Vec::as_slice);
        Self {
            base_off,
            on: listed(reader, b"ON"),
            off: listed(reader, b"OFF"),
            locked: listed(reader, b"Locked"),
            view: auto::groups_of(reader, applications, b"View", b"View", &auto::VIEW),
            print: auto::groups_of(reader, applications, b"Print", b"Print", &auto::OUTPUT),
            export: auto::groups_of(reader, applications, b"Export", b"Export", &auto::OUTPUT),
        }
    }

    /// What it says of `layer`, whose `/Usage` is `usage`.
    fn of(&self, reader: &mut Reader, usage: Option<&Dict>, layer: ObjRef) -> Listing {
        Listing {
            base_off: self.base_off,
            on: self.on.contains(&layer),
            off: self.off.contains(&layer),
            locked: self.locked.contains(&layer),
            view: if self.view.contains(&layer) { view_state(reader, usage) } else { None },
            print: output_state_if(self.print.contains(&layer), reader, usage, b"Print", b"PrintState"),
            export: output_state_if(self.export.contains(&layer), reader, usage, b"Export", b"ExportState"),
        }
    }
}

/// The properties of a layer called `name`, which the default configuration lists as `listing` says.
fn properties_under(name: String, listing: &Listing) -> LayerProperties {
    // `/OFF` wins over `/ON`, as in the renderer (see the module docs); `/BaseState` speaks only for a
    // layer in neither.
    let by_lists = !listing.off && (listing.on || !listing.base_off);
    // The view state overrides the lists (§8.11.4.4).
    let visible = listing.view.unwrap_or(by_lists);
    LayerProperties { name, visible, locked: listing.locked, print: listing.print, export: listing.export }
}

/// Whether `config` hides the layers its lists do not name.
fn base_state_off(reader: &mut Reader, config: &Dict) -> bool {
    reader.name_at(config, b"BaseState").as_deref() == Some(b"OFF")
}

/// Whether `usage` asks for the layer to show or to be hidden as the file opens: its `/View
/// /ViewState`, which speaks only where a usage application for the View event lists the layer.
fn view_state(reader: &mut Reader, usage: Option<&Dict>) -> Option<bool> {
    match output_state(reader, usage, b"View", b"ViewState") {
        OutputState::Always => Some(true),
        OutputState::Never => Some(false),
        OutputState::WhenVisible => None,
    }
}

/// Runs `read` on the catalog's `/OCProperties` dictionary, if the file has one.
fn with_properties<T>(reader: &mut Reader, read: impl FnOnce(&mut Reader, Option<&Dict>) -> T) -> T {
    let catalog = reader.doc().root().map(|root| reader.get(root));
    let ocp = catalog.as_deref().and_then(plain_dict).map(|catalog| reader.entry(catalog, b"OCProperties"));
    read(reader, ocp.as_deref().and_then(Object::as_dict))
}

/// Runs `read` on the default configuration, `/D` of `/OCProperties`, if the file has one.
fn with_default_config<T>(reader: &mut Reader, read: impl FnOnce(&mut Reader, Option<&Dict>) -> T) -> T {
    with_properties(reader, |reader, ocp| {
        let config = ocp.map(|ocp| reader.entry(ocp, b"D"));
        read(reader, config.as_deref().and_then(Object::as_dict))
    })
}

/// The layer's own state for an event, where a usage application for that event `applies` to it.
fn output_state_if(applies: bool, reader: &mut Reader, usage: Option<&Dict>, category: &[u8], key: &[u8]) -> OutputState {
    if applies { output_state(reader, usage, category, key) } else { OutputState::WhenVisible }
}

fn output_state(reader: &mut Reader, usage: Option<&Dict>, category: &[u8], key: &[u8]) -> OutputState {
    let Some(usage) = usage else { return OutputState::WhenVisible };
    let sub = reader.entry(usage, category);
    let Some(sub) = sub.as_dict() else { return OutputState::WhenVisible };
    match reader.name_at(sub, key).as_deref() {
        Some(b"ON") => OutputState::Always,
        Some(b"OFF") => OutputState::Never,
        _ => OutputState::WhenVisible,
    }
}

/// What the catalog's `/OCProperties /OCGs` lists.
fn listed_layers(reader: &mut Reader) -> Result<HashSet<ObjRef>, LayerError> {
    let root = reader.doc().root().ok_or(LayerError::NoCatalog)?;
    if plain_dict(&reader.get(root)).is_none() {
        return Err(LayerError::NoCatalog);
    }
    Ok(with_properties(reader, |reader, ocp| {
        let groups = ocp.map(|ocp| reader.entry(ocp, b"OCGs"));
        groups.as_deref().and_then(Object::as_array).into_iter().flatten().filter_map(Object::as_ref).collect()
    }))
}

/// The object of `layer`, a group dictionary; refused unless it is among those `listed`.
fn require_group(reader: &mut Reader, listed: &HashSet<ObjRef>, layer: ObjRef) -> Result<Arc<Object>, LayerError> {
    match as_group(reader, layer) {
        Some(group) if listed.contains(&layer) => Ok(group),
        _ => Err(LayerError::NotALayer(layer.num, layer.generation)),
    }
}

/// The object at `at` when it is a group: a plain dictionary that is no `/OCMD`. Every place that
/// lists, reads or edits layers decides by this, and an alias of a group is none.
fn as_group(reader: &mut Reader, at: ObjRef) -> Option<Arc<Object>> {
    let group = reader.get(at);
    plain_dict(&group).is_some_and(|d| !is_membership(reader, d)).then_some(group)
}

/// A dictionary that is not a stream's. Used only for the catalog and for a group in `/OCGs`,
/// where this module is stricter than the renderer, which reads a stream's dictionary there too;
/// everywhere else an object is read through [`Object::as_dict`] as the renderer does.
fn plain_dict(object: &Object) -> Option<&Dict> {
    match object {
        Object::Dict(d) => Some(d),
        _ => None,
    }
}

/// Whether `dict` is a visibility membership dictionary, which is not a group even where `/OCGs`
/// lists it.
fn is_membership(reader: &mut Reader, dict: &Dict) -> bool {
    reader.name_at(dict, b"Type").as_deref() == Some(b"OCMD")
}
