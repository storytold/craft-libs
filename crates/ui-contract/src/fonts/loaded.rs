//! The faces a context lays the interface's text out with, by family and in the order they stand in for each other.

use super::{FontRef, SEMIBOLD, TAB_TITLE};
use crate::runtime::egui::fonts::{self as egui_fonts, FontsAt};
use crate::runtime::egui::memory;
use egui::epaint::text::Blob;
use egui::{Context, FontTweak};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Weak};

/// A face in the fallback order of a family ([`loaded_faces`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LoadedFace {
    /// The family.
    pub family: FontRef,
    /// The name egui has the face under.
    pub name: String,
    /// The SHA-256 of the font file.
    pub digest: [u8; 32],
    /// The face's place in a file of several faces.
    pub index: u32,
    /// How the face is changed to fit the others: its scale and shift, its axes, and whether it stands on the baseline of
    /// the family's first face.
    pub tweak: FontTweak,
}

/// The faces of the interface's families ([`loaded_faces`]).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct LoadedFaces {
    /// Goes up each time the faces have changed since they were read last. It counts for one context only.
    pub revision: u64,
    /// Family by family, each in the order its faces stand in for each other.
    pub faces: Arc<[LoadedFace]>,
}

/// The faces `ctx` lays text of a type role out with, in the proportional, the monospace, the semibold and the tab-title
/// family. Two contexts with the same list lay out alike any text whose characters all have a face in it.
///
/// A list grows while text is laid out: a font provider (the system's fonts, the faces of a stack that are unpacked on
/// demand) adds the face it finds for the first character that no face has. From then on that face also draws the later
/// characters it has, though another might have been found for them. So the list depends on what was laid out before.
/// Faces that a provider given to egui itself has for a family from the start are not in the list: give a provider to
/// [`UiFonts::system_provider`](super::UiFonts::system_provider).
///
/// Call it after the context's first pass has begun, as all that lays text out. The first call for a face reads its whole
/// file.
pub fn loaded_faces(ctx: &Context) -> LoadedFaces {
    let at = egui_fonts::fonts_at(ctx);
    let known = memory::with::<Known, _>(ctx, |known| (known.at.as_ref() == Some(&at)).then(|| known.loaded.clone()));
    if let Some(loaded) = known {
        return loaded;
    }
    let families = [FontRef::proportional(), FontRef::monospace(), FontRef::named(SEMIBOLD), FontRef::named(TAB_TITLE)];
    let mut digests = memory::with::<Known, _>(ctx, |known| std::mem::take(&mut known.digests));
    let mut kept = Vec::new();
    let mut faces = Vec::new();
    for family in families {
        for (name, data) in egui_fonts::chain(ctx, &family) {
            let digest = digest(&data.font, &mut digests);
            kept.push((Arc::downgrade(&data.font), digest));
            faces.push(LoadedFace { family: family.clone(), name, digest, index: data.index, tweak: data.tweak });
        }
    }
    memory::with::<Known, _>(ctx, |known| {
        if known.loaded.revision == 0 || *known.loaded.faces != *faces {
            known.loaded = LoadedFaces { revision: known.loaded.revision + 1, faces: faces.into() };
        }
        known.at = Some(at);
        known.digests = kept;
        known.loaded.clone()
    })
}

type Digests = Vec<(Weak<dyn AsRef<[u8]> + Send + Sync>, [u8; 32])>;

#[derive(Default)]
struct Known {
    /// The fonts of the context when `loaded` was read.
    at: Option<FontsAt>,
    loaded: LoadedFaces,
    /// The digests of the files read. A weak reference keeps the address from being used again, and not the file.
    digests: Digests,
}

fn digest(font: &Blob, known: &mut Digests) -> [u8; 32] {
    let at = Arc::as_ptr(font).cast::<()>();
    if let Some((_, digest)) = known.iter().find(|(blob, _)| std::ptr::eq(blob.as_ptr().cast::<()>(), at)) {
        return *digest;
    }
    let digest = Sha256::digest(font.as_ref().as_ref()).into();
    // The same file under another family is read once.
    known.push((Arc::downgrade(font), digest));
    digest
}
