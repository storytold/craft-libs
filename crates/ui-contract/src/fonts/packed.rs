//! Craft faces the build stores deflated ([`UiFonts::packed_faces`](super::UiFonts::packed_faces)): ordered like
//! embedded ones, and unpacked when the stack needs their glyphs.
//!
//! The stack unpacks the faces that lead a family, whose metrics set its rows, and the UI language's own faces when it
//! is built. egui asks for any other one through [`PackedProvider`], the first time text has a character that the
//! unpacked faces lack; the face's uncompressed character map answers whether it has the character.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use craft_fonts_build::PackedFace;
use egui::{FallbackRequest, FontData, FontFamily, FontInsert, FontPriority, FontProvider, InsertFontFamily};
use skrifa::MetadataProvider as _;

use super::digest::named;
use super::faces::{baseline_fallback, draws};
use super::stack::fit_cjk;
use super::{CjkRows, FontRef, Stack};

/// A packed face in the stack's chains that has not been unpacked.
#[derive(Clone)]
pub(in crate::fonts) struct Packed {
    face: &'static PackedFace,
    /// The face's data with its metadata font as bytes, which has no glyphs, and the tweak it draws with.
    described: FontData,
}

impl Packed {
    pub(in crate::fonts) fn new(face: &'static PackedFace, described: FontData) -> Self {
        Self { face, described }
    }

    /// The face as egui draws it, with its bytes unpacked; `None` with a log line when they are damaged.
    pub(in crate::fonts) fn unpack(&self) -> Option<FontData> {
        match self.face.font.bytes() {
            Ok(bytes) => Some(FontData { index: self.described.index, tweak: self.described.tweak.clone(), ..FontData::from_static(bytes) }),
            Err(error) => {
                log::error!("UI font {} is unavailable: {error}", self.face.described().name());
                None
            }
        }
    }

    /// All that decides how the face `name` draws. The metadata stands for the whole font: it has the checksums of every
    /// table. It unpacks nothing.
    pub(in crate::fonts) fn named(&self, name: &str) -> Vec<u8> {
        named(name, &self.described)
    }

    /// Whether both stand for one stored font.
    pub(in crate::fonts) fn same_font(&self, other: &Self) -> bool {
        std::ptr::eq(self.face, other.face)
    }

    /// Whether the font has a glyph for `c`; false for one that was found damaged. It unpacks nothing.
    fn maps(&self, c: char) -> bool {
        let damaged = self.face.font.is_unpacked() && self.face.font.bytes().is_err();
        !damaged && skrifa::FontRef::from_index(self.described.bytes(), self.described.index).is_ok_and(|font| font.charmap().map(c).is_some())
    }
}

/// `face` as [`Packed::new`] takes it before a weight is set.
pub(in crate::fonts) fn described(face: &'static PackedFace) -> FontData {
    baseline_fallback(FontData { index: face.index, ..FontData::from_static(face.font.metadata()) })
}

/// Unpacks the stack's packed faces when egui asks for their characters.
struct PackedProvider {
    faces: BTreeMap<String, Packed>,
    chains: BTreeMap<FontFamily, Vec<String>>,
    /// The CJK faces to fit into the rows of `row`.
    cjk: Vec<String>,
    row: Option<Arc<FontData>>,
    /// Those that were fitted. egui asks for each new cluster.
    fitted: Mutex<BTreeMap<String, FontData>>,
}

impl FontProvider for PackedProvider {
    /// The first face of the family's chain that maps the cluster's first character, preferring one that also maps its
    /// other visible characters.
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let mut chars = request.cluster.chars();
        let first = chars.next()?;
        let rest: Vec<char> = chars.filter(|&c| draws(c)).collect();
        let own_chain = self.chains.get(request.family);
        let chain = own_chain.or_else(|| self.chains.get(&FontFamily::Proportional))?;
        let faces: Vec<(&String, &Packed)> =
            chain.iter().filter_map(|name| Some((name, self.faces.get(name)?))).filter(|(_, face)| face.maps(first)).collect();
        let whole = faces.iter().filter(|(_, face)| rest.iter().all(|&c| face.maps(c)));
        let partial = faces.iter().filter(|(_, face)| !rest.iter().all(|&c| face.maps(c)));
        let (name, mut data) = whole.chain(partial).find_map(|(name, face)| Some(((*name).clone(), face.unpack()?)))?;
        // egui keeps one placement per face name, so a family outside the stack, whose rows are its own, gets a copy.
        let name = match (own_chain, &self.row) {
            (None, _) => format!("{name} (baseline)"),
            (Some(_), Some(row)) if self.cjk.contains(&name) => {
                let mut fitted = self.fitted.lock().unwrap_or_else(PoisonError::into_inner);
                let fit = || {
                    fit_cjk(row, &mut data);
                    data
                };
                data = fitted.entry(name.clone()).or_insert_with(fit).clone();
                name
            }
            _ => name,
        };
        Some(FontInsert::new(&name, data, vec![InsertFontFamily { family: request.family.clone(), priority: FontPriority::Lowest }]))
    }
}

impl Stack {
    /// The provider of the faces not unpacked yet, which goes ahead of the others; `None` when there are none.
    pub(in crate::fonts) fn packed_provider(&self) -> Option<Arc<dyn FontProvider>> {
        if self.packed.is_empty() {
            return None;
        }
        let cjk = if self.cjk_rows == CjkRows::Fit { self.cjk_faces.clone() } else { Vec::new() };
        let chains = self.definitions.families.clone();
        Some(Arc::new(PackedProvider { faces: self.packed.clone(), chains, cjk, row: self.row_primary(), fitted: Mutex::default() }))
    }

    /// Whether a packed face of `family` maps `c`. It unpacks nothing.
    pub(in crate::fonts) fn packed_maps(&self, family: &FontRef, c: char) -> bool {
        self.chain(family).iter().filter_map(|name| self.packed.get(name)).any(|face| face.maps(c))
    }

    /// Unpacks the faces called `names`, and the packed faces that lead a family. A damaged face leaves the stack. The
    /// CJK faces are fitted into the rows of a new lead.
    pub(in crate::fonts) fn unpack(&mut self, names: &[String]) {
        let mut unpacked = Vec::new();
        let mut new_lead = false;
        let mut names = names.iter().cloned();
        while let Some(name) = names.next().or_else(|| {
            let lead = self.packed_lead();
            new_lead |= lead.is_some();
            lead
        }) {
            let Some(face) = self.packed.remove(&name) else { continue };
            match face.unpack() {
                Some(data) => {
                    self.definitions.font_data.insert(name.clone(), Arc::new(data));
                    unpacked.push(name);
                }
                None => {
                    for chain in self.definitions.families.values_mut() {
                        chain.retain(|entry| *entry != name);
                    }
                }
            }
        }
        if new_lead {
            unpacked.clone_from(&self.cjk_faces);
        } else {
            unpacked.retain(|name| self.cjk_faces.contains(name));
        }
        self.fit_into_rows(&unpacked);
    }

    /// Unpacks every packed face.
    pub(in crate::fonts) fn unpack_all(&mut self) {
        let names: Vec<String> = self.packed.keys().cloned().collect();
        self.unpack(&names);
    }

    /// A packed face that comes first in some family. A face without data doesn't count until it has some: the slot of
    /// the OS's interface face, and a served face that has not been fetched.
    fn packed_lead(&self) -> Option<String> {
        let available = |name: &&String| self.definitions.font_data.contains_key(*name) || self.packed.contains_key(*name);
        let mut leads = self.definitions.families.values().filter_map(|chain| chain.iter().find(available));
        leads.find(|name| self.packed.contains_key(*name)).cloned()
    }
}
