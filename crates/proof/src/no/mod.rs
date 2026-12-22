//! Norwegian proofing (Bokmål `nb`, Nynorsk `nn`) through the shared Language pack cache.
//!
//! A Norwegian locale stays a [`ProofLang::Pack`] language: dictionary selection, installation,
//! reloads, compounding and hyphenation use the same paths as every other pack (the `nb` and
//! `nn` packs). This module adds Norwegian grammar and orthography checks ([`grammar`]), with
//! messages in the variety of the text, tunes the shared suggestion engine for Norwegian
//! spelling slips ([`suggest`]), and offers an optional, off-by-default style tier
//! ([`style`], reached through [`crate::check_style_in`], never through [`grammar::check_in`] or
//! [`crate::check_text`]). No dictionary or hyphenation data is bundled here.
//!
//! The older tags `no`, `nor` and `nob` are Bokmål and `nno` is Nynorsk
//! ([`ProofLang::from_tag`]), so documents tagged that way reach the `nb` and `nn` packs.
//!
//! The rules are written from our own knowledge of Norwegian orthography (the public rules the
//! Language Council of Norway publishes). The list of categories worth covering was checked
//! against Microsoft's public description of what its Bokmål checker covers ("Editor guidance
//! details", Norwegian, linked from support.microsoft.com's "Editor's spelling, grammar, and
//! refinement availability by language"); no wording or examples come from it.

pub mod grammar;
pub mod style;
mod suggest;

pub use suggest::suggest_in;

use crate::ProofLang;

/// The written standard of a Norwegian text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variety {
    /// Bokmål (`nb`).
    Bokmal,
    /// Nynorsk (`nn`).
    Nynorsk,
}

/// The Norwegian variety of `lang`, or `None` for any other language.
pub fn variety(lang: ProofLang) -> Option<Variety> {
    match lang.pack_locale()?.primary() {
        "nb" => Some(Variety::Bokmal),
        "nn" => Some(Variety::Nynorsk),
        _ => None,
    }
}
