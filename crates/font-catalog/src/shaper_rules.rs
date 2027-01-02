//! How the shaper takes letters apart and composes them with their marks in a font. A few Bengali,
//! Devanagari, Hebrew and Tamil letters depend on the script and features the font's layout tables name.

use icu_normalizer::properties::{CanonicalCombiningClassMap, CanonicalComposition};
use skrifa::raw::tables::layout::{FeatureList, ScriptList, ScriptTags};
use skrifa::raw::{ReadError, TableProvider};
use skrifa::{FontRef, Tag};

/// What the shaper does with the letters of a cluster in a font beyond plain canonical composition.
/// The default does the least of it, so that a font whose tables aren't known is never taken as able
/// to draw a letter that it can't.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaperRules {
    /// Takes apart U+0931, U+09DC, U+09DD and U+0B94, which the Indic rules keep whole.
    pub(crate) splits_indic: bool,
    /// Composes U+09AF and U+09BC into U+09DF, as the Indic rules do.
    joins_yya: bool,
    /// Composes Hebrew letters and points into presentation forms, as in a font that doesn't place
    /// marks.
    hebrew_forms: bool,
}

impl ShaperRules {
    /// Each composition and decomposition that the shaper makes in some font.
    pub(crate) const ANY_FONT: Self = Self { splits_indic: true, joins_yya: true, hebrew_forms: true };

    /// The rules the shaper follows for the grapheme cluster `cluster` in the face `index` of the
    /// font file `data`. The default when the face can't be read.
    /// The file is read only for a cluster with a letter that depends on the font.
    pub fn in_face(data: &[u8], index: u32, cluster: &str) -> Self {
        let Some(script) = cluster.chars().find_map(script_with_rules) else { return Self::default() };
        FontRef::from_index(data, index).map_or_else(|_| Self::default(), |font| Self::in_font(&font, script))
    }

    /// The rules for the letters of `script` in `font`.
    fn in_font(font: &FontRef<'_>, script: Tag) -> Self {
        let tags = ScriptTags::from_unicode(script);
        // A font with these tables is shaped with them and without the rules of a script. With a GSUB
        // table too, that holds for horizontal type only.
        let morx = || font.morx().is_ok_and(|t| is_used(t.chains().iter().flatten().map(|chain| chain.n_subtables())));
        let mort = || font.mort().is_ok_and(|t| is_used(t.chains().iter().flatten().map(|chain| u32::from(chain.n_subtables()))));
        let state_tables = morx() || mort();
        if script == HEBREW {
            let gsub = || font.gsub().is_ok_and(|t| names_mark(t.script_list(), t.feature_list(), &tags));
            let gpos = || font.gpos().is_ok_and(|t| names_mark(t.script_list(), t.feature_list(), &tags));
            // The shaper places Hebrew marks by a GPOS table that names the Hebrew script itself. A kerx
            // table is used instead of it in a font without a GSUB table.
            let chosen = font.gpos().ok().and_then(|t| t.script_list().ok()?.select(&tags)).map(|s| s.tag.to_be_bytes());
            let kerx = || font.kerx().is_ok_and(|t| is_used([t.n_tables()]));
            let is_placed = chosen.is_some_and(|tag| &tag == b"hebr") && (font.gsub().is_ok() || !kerx());
            return Self { hebrew_forms: !state_tables && !(is_placed && (gsub() || gpos())), ..Self::default() };
        }
        let gsub = font.gsub().ok();
        let chosen = gsub.as_ref().and_then(|t| t.script_list().ok()?.select(&tags)).map(|s| s.tag.to_be_bytes());
        let indic = !chosen.is_some_and(|tag| &tag == b"DFLT" || &tag == b"latn" || tag.ends_with(b"3"));
        Self { splits_indic: !indic || (state_tables && gsub.is_none()), joins_yya: indic && !state_tables, hebrew_forms: false }
    }

    /// The character that `letter` and the mark `mark` after it compose into.
    pub(crate) fn compose(self, letter: char, mark: char) -> Option<char> {
        CanonicalComposition::new().compose(letter, mark).or_else(|| match (letter, mark) {
            ('\u{09AF}', '\u{09BC}') => self.joins_yya.then_some('\u{09DF}'),
            _ => self.hebrew_forms.then(|| hebrew_form(letter, mark)).flatten(),
        })
    }
}

const HEBREW: Tag = Tag::new(b"Hebr");

/// The script of a letter that [`ShaperRules`] tells apart by font.
fn script_with_rules(c: char) -> Option<Tag> {
    match c {
        '\u{0931}' => Some(Tag::new(b"Deva")),
        '\u{09AF}' | '\u{09DC}' | '\u{09DD}' | '\u{09DF}' => Some(Tag::new(b"Beng")),
        '\u{0B94}' => Some(Tag::new(b"Taml")),
        '\u{05D0}'..='\u{05EA}' | '\u{FB1D}'..='\u{FB4E}' => Some(HEBREW),
        _ => None,
    }
}

/// Does the shaper use a morx, mort or kerx table with these numbers of subtables? It ignores a table with more than
/// 1024 of them.
fn is_used(subtables: impl IntoIterator<Item = u32>) -> bool {
    subtables.into_iter().try_fold(0u32, |sum, count| sum.checked_add(count).filter(|&sum| sum <= 1024)).is_some()
}

/// Does a language of the script chosen for `tags` have the `mark` feature?
fn names_mark(scripts: Result<ScriptList<'_>, ReadError>, features: Result<FeatureList<'_>, ReadError>, tags: &[Tag]) -> bool {
    let (Ok(scripts), Ok(features)) = (scripts, features) else { return false };
    let Some(script) = scripts.select(tags).and_then(|chosen| scripts.get(chosen.index).ok()) else { return false };
    let named = script.lang_sys_records().iter().map(|record| record.lang_sys(script.offset_data()));
    script.default_lang_sys().into_iter().chain(named).flatten().any(|l| l.feature_index_for_tag(&features, Tag::new(b"mark")).is_some())
}

/// The Hebrew presentation form of `letter` with the point `mark`. U+FB1F is left out: the shaper
/// makes it of U+05D9, another letter, and not of U+05F2.
fn hebrew_form(letter: char, mark: char) -> Option<char> {
    let form = match (letter, mark) {
        ('\u{05D9}', '\u{05B4}') => '\u{FB1D}',
        ('\u{05D0}', '\u{05B7}') => '\u{FB2E}',
        ('\u{05D0}', '\u{05B8}') => '\u{FB2F}',
        ('\u{05D5}', '\u{05B9}') => '\u{FB4B}',
        ('\u{05D1}', '\u{05BF}') => '\u{FB4C}',
        ('\u{05DB}', '\u{05BF}') => '\u{FB4D}',
        ('\u{05E4}', '\u{05BF}') => '\u{FB4E}',
        ('\u{05E9}', '\u{05C1}') => '\u{FB2A}',
        ('\u{05E9}', '\u{05C2}') => '\u{FB2B}',
        ('\u{FB49}', '\u{05C1}') | ('\u{FB2A}', '\u{05BC}') => '\u{FB2C}',
        ('\u{FB49}', '\u{05C2}') | ('\u{FB2B}', '\u{05BC}') => '\u{FB2D}',
        // These letters have no form with a dagesh.
        ('\u{05D7}' | '\u{05DD}' | '\u{05DF}' | '\u{05E2}' | '\u{05E5}', '\u{05BC}') => return None,
        ('\u{05D0}'..='\u{05EA}', '\u{05BC}') => char::from_u32(u32::from(letter) - 0x05D0 + 0xFB30)?,
        _ => return None,
    };
    Some(form)
}

fn canonical_class(c: char) -> u8 {
    CanonicalCombiningClassMap::new().get_u8(c)
}

/// Puts a meteg, or another mark below, before the sheva or hiriq that it follows after a patah or
/// qamats, once in `marks`, as the shaper does with the marks of a letter in order of their classes.
pub(crate) fn move_meteg(marks: &mut [char]) {
    let class = |i: usize| marks.get(i).map(|&c| canonical_class(c));
    let found = (0..marks.len()).find(|&i| matches!((class(i), class(i + 1), class(i + 2)), (Some(17 | 18), Some(10 | 14), Some(22 | 220))));
    if let Some(i) = found {
        marks.swap(i + 1, i + 2);
    }
}

/// The combining class that the shaper orders the mark `c` by. Hebrew points have an order of their
/// own: the shin and sin dots first, then the dagesh, the rafe and the vowels. The Arabic shadda comes
/// before the vowels, the Telugu length marks stay in place, and a Thai or Tibetan vowel sign u comes
/// before the marks with lower classes.
pub(crate) fn mark_class(c: char) -> u8 {
    match canonical_class(c) {
        10 => 22,
        11 => 15,
        12 => 16,
        13 => 17,
        14 => 23,
        15 => 18,
        16 => 19,
        17 => 20,
        18 => 21,
        19 => 14,
        20 => 24,
        21 => 12,
        22 => 25,
        23 => 13,
        24 => 10,
        25 => 11,
        33 => 27,
        class @ 27..=32 => class + 1,
        84 | 91 => 0,
        103 => 3,
        130 => 132,
        132 => 131,
        class => class,
    }
}
