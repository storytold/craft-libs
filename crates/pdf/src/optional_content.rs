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
//! `tests/optional_content/renderer.rs` draws and compares (29, each read by [`properties`] and
//! drawn):
//! - no `/D`: every group shows (a file with no `/OCProperties` has no layers here, so
//!   [`properties`] refuses every group);
//! - `/BaseState /OFF` hides every group, `/ON` then shows the ones it lists, and `/OFF` is read
//!   last so it wins; `/Unchanged` and unknown values act as `/ON`;
//! - a usage application (`/AS`) with `/Event /View` and a direct `/View` name in `/Category`
//!   makes a listed group follow its `/Usage /View /ViewState`, over the lists; at most 256
//!   applications, 16 categories per application and 4,096 groups are read.
//!
//! Where they differ, by design (each has a test in the same file):
//! - The renderer evaluates content membership (`/OC`, `/OCMD`, `/P`); this module reads and
//!   writes groups, and an `/OCMD` is never one, even when `/OCGs` lists it.
//! - Only groups listed in `/OCProperties /OCGs` whose object is a dictionary are layers here;
//!   the renderer takes any reference in `/ON` and `/OFF`, so it hides a group that `/OCGs` does
//!   not list, or lists as a null or a reference to the group.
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
//! One edit also stops at a limit on the work it does (`LayerError::TooMuchWork`): the entries it
//! reads and copies while it edits usage applications, over all the layers of one call, are held
//! to 2,097,152. Several applications may name one shared array and each edit makes a private
//! copy of it, so what is copied grows with the product of the two.

mod auto;
mod outputs;
mod owners;
mod slot;
mod write;

use crate::cos::{Dict, Document, ObjRef, Object};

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
    #[error("the edit would read and copy more of the document's usage applications than one edit may")]
    TooMuchWork,
    #[error("the document's objects are damaged: {0}")]
    Damaged(String),
}

/// The properties of `layer`, which must be listed in the catalog's `/OCProperties /OCGs`.
pub fn properties(doc: &Document, layer: ObjRef) -> Result<LayerProperties, LayerError> {
    let group = require_layer(doc, layer)?;
    // A group with no usable name is listed as "Layer", as a viewer lists it.
    let name = match &*doc.resolve(group.get(b"Name").unwrap_or(&Object::Null)) {
        Object::String(s) => s.to_text(),
        _ => "Layer".to_string(),
    };
    let config = default_config(doc);
    let listed = |key: &[u8]| config.as_ref().is_some_and(|d| lists(doc, d.get(key), layer));
    let base_off = config.as_ref().is_some_and(|d| doc.resolve(d.get(b"BaseState").unwrap_or(&Object::Null)).as_name() == Some(b"OFF"));
    let usage = doc.resolve(group.get(b"Usage").unwrap_or(&Object::Null));
    let usage = usage.as_dict();
    // `/OFF` wins over `/ON`, as in the renderer (see the module docs); `/BaseState` speaks only for a
    // layer in neither.
    let by_lists = if listed(b"OFF") { false } else { listed(b"ON") || !base_off };
    let visible = config.as_ref().and_then(|d| view_auto_state(doc, d, usage, layer)).unwrap_or(by_lists);
    let output = |event: &[u8], key: &[u8]| match &config {
        Some(d) if auto::applies(doc, d, event, event, layer, &auto::OUTPUT) => output_state(doc, usage, event, key),
        _ => OutputState::WhenVisible,
    };
    Ok(LayerProperties {
        name,
        visible,
        locked: listed(b"Locked"),
        print: output(b"Print", b"PrintState"),
        export: output(b"Export", b"ExportState"),
    })
}

/// The state the view auto state gives `layer` as the file opens, overriding `/BaseState`, `/ON`
/// and `/OFF` (§8.11.4.4): its `/Usage /View /ViewState`, when a usage application in `/AS` with
/// `/Event /View` and `/View` in its `/Category` lists it. Read as the renderer reads it, with the
/// same caps.
fn view_auto_state(doc: &Document, config: &Dict, usage: Option<&Dict>, layer: ObjRef) -> Option<bool> {
    let state = match output_state(doc, usage, b"View", b"ViewState") {
        OutputState::Always => true,
        OutputState::Never => false,
        OutputState::WhenVisible => return None,
    };
    auto::applies(doc, config, b"View", b"View", layer, &auto::VIEW).then_some(state)
}

/// The catalog's `/OCProperties` dictionary, if the file has one.
fn oc_properties(doc: &Document) -> Option<Dict> {
    let catalog = doc.get(doc.root()?);
    let ocp = doc.resolve(catalog.as_dict()?.get(b"OCProperties")?);
    ocp.as_dict().cloned()
}

fn default_config(doc: &Document) -> Option<Dict> {
    let ocp = oc_properties(doc)?;
    let d = doc.resolve(ocp.get(b"D")?);
    d.as_dict().cloned()
}

/// Whether the array in `slot` (direct or referenced) holds a reference to `layer`.
fn lists(doc: &Document, slot: Option<&Object>, layer: ObjRef) -> bool {
    slot.is_some_and(|s| doc.resolve(s).as_array().is_some_and(|a| a.iter().any(|o| o.as_ref() == Some(layer))))
}

fn output_state(doc: &Document, usage: Option<&Dict>, category: &[u8], key: &[u8]) -> OutputState {
    let Some(sub) = usage.and_then(|u| u.get(category)) else { return OutputState::WhenVisible };
    match doc.resolve(sub).as_dict().and_then(|s| s.get(key)).map(|v| doc.resolve(v)).as_deref().and_then(Object::as_name) {
        Some(b"ON") => OutputState::Always,
        Some(b"OFF") => OutputState::Never,
        _ => OutputState::WhenVisible,
    }
}

/// The group dictionary of `layer`, refused unless the catalog's `/OCProperties /OCGs` lists it.
fn require_layer(doc: &Document, layer: ObjRef) -> Result<Dict, LayerError> {
    let root = doc.root().ok_or(LayerError::NoCatalog)?;
    if doc.get(root).as_dict().is_none() {
        return Err(LayerError::NoCatalog);
    }
    let not_a_layer = || LayerError::NotALayer(layer.num, layer.generation);
    let registered = oc_properties(doc).is_some_and(|ocp| lists(doc, ocp.get(b"OCGs"), layer));
    if !registered {
        return Err(not_a_layer());
    }
    let group = doc.get(layer).as_dict().cloned().ok_or_else(not_a_layer)?;
    // A visibility membership dictionary is not a group, even where `/OCGs` lists it.
    let kind = doc.resolve(group.get(b"Type").unwrap_or(&Object::Null));
    if kind.as_name() == Some(b"OCMD") {
        return Err(not_a_layer());
    }
    Ok(group)
}
