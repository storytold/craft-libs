//! Proofing languages: which dictionary, grammar rules and hyphenation patterns apply to a run of
//! text. A run's language is its BCP 47 tag (`w:lang` in .docx, `CharProps::lang` in the model),
//! resolved with [`ProofLang::from_tag`].

/// A language WordCraft can proof, or [`ProofLang::Other`] for one it can't.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProofLang {
    /// American English (`en`, `en-US`, and every region not listed for [`ProofLang::EnGb`], [`ProofLang::EnAu`] or
    /// [`ProofLang::EnCa`]): SCOWL's en-US dictionary ([`crate::scowl`]), the English grammar rules and the
    /// English hyphenation dictionary and patterns. British spellings (`colour`, `centre`,
    /// `organise`) are flagged, with the American form suggested ([`crate::en_variants`]). Also
    /// text with no language at all (WordCraft's default editing language is US English, like
    /// Word's).
    #[default]
    En,
    /// English with British spelling (`en-GB`, `en-NZ`, `en-IE`, `en-ZA`, `en-IN`…):
    /// [`ProofLang::En`]'s tools, but American spellings (`color`, `center`, `analyze`) are
    /// flagged and `-ize` and `-ise` are both right, as in Oxford spelling.
    EnGb,
    /// Australian English (`en-AU`): [`ProofLang::EnGb`]'s spelling policy, against SCOWL's own
    /// en-AU dictionary, which knows Australian words (`billabong`, `brumby`, `larrikin`) and
    /// spells some words the Australian way (`program`, `inquiry`).
    EnAu,
    /// Canadian English (`en-CA`): British `-our`, `-re` and `-ence` (`colour`, `centre`,
    /// `defence`) with American `-ize` (`organize`), `tire` and `program`.
    EnCa,
    /// Polish (`pl`, `pl-PL`): the installed Hunspell dictionary (when there is one), the Polish grammar rules and the Polish
    /// hyphenation patterns.
    Pl,
    /// Bulgarian (`bg`, `bg-BG`): hyphenation by the Bulgarian syllable rules ([`crate::bg`]), and
    /// spelling when a Bulgarian Hunspell dictionary or `bg` pack is found. No grammar rules yet.
    Bg,
    /// Portuguese (`pt`, `pt-BR`; `pt-PT` and the regions that write like Portugal, `pt-AO`,
    /// `pt-MZ`…, are [`ProofLang::Pack`] `pt-pt`, with its own dictionary and these grammar rules
    /// and patterns): the installed Hunspell dictionary (VERO and
    /// friends, when there is one), the Portuguese grammar rules and the Portuguese hyphenation
    /// patterns.
    Pt,
    /// Italian (`it`, `it-IT`, `it-CH`): the installed Hunspell dictionary (`it_IT`, when there
    /// is one), the Italian grammar rules and the Italian hyphenation patterns.
    It,
    /// Croatian (`hr`, `hr-HR`)
    Hr,
    /// Turkish (`tr`, `tr-TR`, `tr-CY`): the installed Hunspell dictionary (when there is one),
    /// Turkish grammar rules, spelling suggestions and Turkish syllable hyphenation rules.
    Tr,
    /// Russian (`ru`, `ru-RU`): the installed Hunspell dictionary (when there is one), the Russian
    /// grammar rules and the Russian word-division rules.
    Ru,
    /// Czech (`cs`, `cs-CZ`): the installed Hunspell dictionary, dictionary-driven suggestions
    /// and generic punctuation checks. Hyphenation keeps the fallback English patterns.
    Cs,
    /// Indonesian (`id`, `id-ID`; also the old `in` and ISO 639-2 `ind`): the installed Hunspell
    /// `id_ID` dictionary, dictionary-driven suggestions and generic checks with Indonesian
    /// messages. Hyphenation keeps the fallback English patterns.
    Id,
    /// Spanish of Spain (`es`, `es-ES`, and every region not listed for [`ProofLang::EsMx`],
    /// [`ProofLang::Es419`] or [`ProofLang::EsUy`]; also ISO 639-2 `spa`): the installed
    /// Hunspell `es_ES` dictionary (or a generic Spanish one), dictionary-driven suggestions and
    /// generic checks with Spanish messages ([`crate::es`]). Hyphenation keeps the fallback
    /// English patterns.
    Es,
    /// Mexican Spanish (`es-MX`): [`ProofLang::Es`]'s tools with the installed `es_MX`
    /// dictionary, else a Latin American or generic Spanish one.
    EsMx,
    /// Latin American Spanish (`es-419`, and the Spanish of the Americas other than Mexico and
    /// Uruguay: `es-AR`, `es-CO`, `es-US`…): [`ProofLang::Es`]'s tools with the installed `es_419`
    /// dictionary, else a generic or another Latin American Spanish one.
    Es419,
    /// Uruguayan Spanish (`es-UY`): [`ProofLang::Es`]'s tools with the installed `es_UY`
    /// dictionary (else the neighbouring Rioplatense `es_AR`, a Latin American or a generic one),
    /// and the `vos` forms of verbs (`tenés`, `vení`, `decime`) accepted ([`crate::es::voseo`]).
    EsUy,
    /// Gujarati (`gu`, `gu-IN`, `guj`): the installed Hunspell dictionary (`gu_IN`, when there is
    /// one), dictionary-driven suggestions and generic checks with Gujarati messages.
    /// Hyphenation breaks between aksharas ([`crate::indic`]), or follows a `gu` pack's patterns.
    Gu,
    /// Hindi (`hi`, `hi-IN`, `hin`): the installed Hunspell dictionary (`hi_IN`, when there is
    /// one), dictionary-driven suggestions and generic checks with Hindi messages
    /// ([`crate::hi`]). Hyphenation breaks between aksharas ([`crate::indic`]), or follows a `hi`
    /// pack's patterns.
    Hi,
    /// Hebrew (`he`, `he-IL`, `iw`, `iw-IL`): installed Hunspell he_IL dictionary.
    He,
    /// German (`de`, `de-DE`, `de-AT`…; `de-CH` and `de-LI` are [`ProofLang::Pack`] `de-ch`, with
    /// their own dictionary and these patterns): hyphenation by the German patterns (reformed
    /// spelling), and spelling when a German Hunspell dictionary or `de` pack is found. No grammar
    /// rules yet.
    De,
    /// Any other language, by its tag (`nl`, `fr-FR`, `sr-Latn`): spelling and suggestions from
    /// its Hunspell dictionary (the dictionaries folder, an installed Language pack, the system's)
    /// through the shared affix engine with default tuning, and hyphenation from its Language
    /// pack. No grammar rules. Without a dictionary or pack it behaves exactly as
    /// [`ProofLang::Other`]: no marks, English hyphenation fallback.
    Pack(PackLocale),
    /// A language without proofing tools here (`x-none`, `zxx`, `und`, a malformed tag). Like Word without
    /// the language's proofing tools: no spelling or grammar marks, so its words are never
    /// flagged as English misspellings. Hyphenation keeps using the English patterns, as before
    /// languages were told apart.
    Other,
}

impl ProofLang {
    /// Every language with a spelling dictionary, in display order.
    pub const PROOFED: [ProofLang; 19] = [
        ProofLang::En,
        ProofLang::EnGb,
        ProofLang::EnAu,
        ProofLang::EnCa,
        ProofLang::Pl,
        ProofLang::Pt,
        ProofLang::It,
        ProofLang::Hr,
        ProofLang::Tr,
        ProofLang::Ru,
        ProofLang::Cs,
        ProofLang::Id,
        ProofLang::Es,
        ProofLang::EsMx,
        ProofLang::Es419,
        ProofLang::EsUy,
        ProofLang::Gu,
        ProofLang::Hi,
        ProofLang::He,
    ];

    /// The proofing language of a BCP 47 tag (`pl-PL`, `en_GB`, `PL`…). The primary subtag
    /// counts, and for English and Spanish the region too (`ProofLang::english`,
    /// `ProofLang::spanish`), for Portuguese (Portugal and the regions CLDR gives `pt_PT` as
    /// parent) and for German (`CH`, `LI`). No tag (or an empty one) is English, WordCraft's
    /// default editing language. Any other valid language tag is [`ProofLang::Pack`] with its
    /// [`PackLocale`] (liturgical Latin, `la-x-liturgic`, is its own; other `la-x-…` tags are
    /// `la`); `x-none`, `und`, `zxx`, `mul`, `mis` and malformed tags are [`ProofLang::Other`].
    pub fn from_tag(tag: Option<&str>) -> ProofLang {
        let Some(tag) = tag.map(str::trim).filter(|t| !t.is_empty()) else { return ProofLang::En };
        let primary = tag.split(['-', '_', '.', '@']).next().unwrap_or("");
        if primary.eq_ignore_ascii_case("en") || primary.eq_ignore_ascii_case("eng") {
            ProofLang::english(tag)
        } else if primary.eq_ignore_ascii_case("he") || primary.eq_ignore_ascii_case("heb") || primary.eq_ignore_ascii_case("iw") {
            ProofLang::He
        } else if primary.eq_ignore_ascii_case("pl") || primary.eq_ignore_ascii_case("pol") {
            ProofLang::Pl
        } else if primary.eq_ignore_ascii_case("bg") || primary.eq_ignore_ascii_case("bul") {
            ProofLang::Bg
        } else if primary.eq_ignore_ascii_case("pt") || primary.eq_ignore_ascii_case("por") {
            // European Portuguese spells differently: its own dictionary (`pt_PT`, a `pt-pt` pack).
            if region(tag).is_some_and(|r| EUROPEAN_PORTUGUESE.iter().any(|e| e.eq_ignore_ascii_case(r))) {
                PackLocale::new("pt-PT").map_or(ProofLang::Pt, ProofLang::Pack)
            } else {
                ProofLang::Pt
            }
        } else if primary.eq_ignore_ascii_case("it") || primary.eq_ignore_ascii_case("ita") {
            ProofLang::It
        } else if primary.eq_ignore_ascii_case("hr") || primary.eq_ignore_ascii_case("hrv") {
            ProofLang::Hr
        } else if primary.eq_ignore_ascii_case("tr") || primary.eq_ignore_ascii_case("tur") {
            ProofLang::Tr
        } else if primary.eq_ignore_ascii_case("ru") || primary.eq_ignore_ascii_case("rus") {
            ProofLang::Ru
        } else if primary.eq_ignore_ascii_case("cs") || primary.eq_ignore_ascii_case("ces") || primary.eq_ignore_ascii_case("cze") {
            ProofLang::Cs
        } else if primary.eq_ignore_ascii_case("id") || primary.eq_ignore_ascii_case("ind") || primary.eq_ignore_ascii_case("in") {
            ProofLang::Id
        } else if primary.eq_ignore_ascii_case("gu") || primary.eq_ignore_ascii_case("guj") {
            ProofLang::Gu
        } else if primary.eq_ignore_ascii_case("hi") || primary.eq_ignore_ascii_case("hin") {
            ProofLang::Hi
        } else if primary.eq_ignore_ascii_case("es") || primary.eq_ignore_ascii_case("spa") {
            ProofLang::spanish(tag)
        } else if ["de", "deu", "ger"].iter().any(|c| primary.eq_ignore_ascii_case(c)) {
            // Swiss (and Liechtenstein) German spells without ß: its own dictionary (`de_CH`, a
            // `de-ch` pack).
            if region(tag).is_some_and(|r| r.eq_ignore_ascii_case("CH") || r.eq_ignore_ascii_case("LI")) {
                PackLocale::new("de-CH").map_or(ProofLang::De, ProofLang::Pack)
            } else {
                ProofLang::De
            }
        } else {
            document_pack_locale(tag, primary).map_or(ProofLang::Other, ProofLang::Pack)
        }
    }

    /// The English of an English tag, by its [`region`]: Canada is [`ProofLang::EnCa`], Australia
    /// [`ProofLang::EnAu`], other regions that spell the British way are [`ProofLang::EnGb`], and the United States, any other
    /// region and no region are [`ProofLang::En`].
    fn english(tag: &str) -> ProofLang {
        match region(tag) {
            Some(r) if r.eq_ignore_ascii_case("CA") => ProofLang::EnCa,
            Some(r) if r.eq_ignore_ascii_case("AU") => ProofLang::EnAu,
            Some(r) if BRITISH_SPELLING.iter().any(|b| b.eq_ignore_ascii_case(r)) => ProofLang::EnGb,
            _ => ProofLang::En,
        }
    }

    /// The Spanish of a Spanish tag, by its [`region`]: Mexico is [`ProofLang::EsMx`], Uruguay
    /// [`ProofLang::EsUy`], Latin America (`419`) and the other countries of the Americas are
    /// [`ProofLang::Es419`], and Spain, any other region and no region are [`ProofLang::Es`].
    fn spanish(tag: &str) -> ProofLang {
        match region(tag) {
            Some(r) if r.eq_ignore_ascii_case("MX") => ProofLang::EsMx,
            Some(r) if r.eq_ignore_ascii_case("UY") => ProofLang::EsUy,
            Some(r) if LATIN_AMERICA.iter().any(|l| l.eq_ignore_ascii_case(r)) => ProofLang::Es419,
            _ => ProofLang::Es,
        }
    }

    /// The built-in language whose hyphenation, grammar and messages a regional
    /// [`ProofLang::Pack`] language shares: German for `de-ch`, Portuguese for `pt-pt` (their
    /// spelling is their own). Any other language is itself.
    pub(crate) fn built_in(self) -> ProofLang {
        match self {
            ProofLang::Pack(l) if l.primary() == "de" => ProofLang::De,
            ProofLang::Pack(l) if l.primary() == "pt" => ProofLang::Pt,
            other => other,
        }
    }

    /// Is this one of the Englishes ([`ProofLang::En`], [`ProofLang::EnGb`], [`ProofLang::EnAu`],
    /// [`ProofLang::EnCa`])?
    pub fn is_english(self) -> bool {
        matches!(self, ProofLang::En | ProofLang::EnGb | ProofLang::EnAu | ProofLang::EnCa)
    }

    /// Is this one of the Spanishes ([`ProofLang::Es`], [`ProofLang::EsMx`], [`ProofLang::Es419`],
    /// [`ProofLang::EsUy`])?
    pub fn is_spanish(self) -> bool {
        matches!(self, ProofLang::Es | ProofLang::EsMx | ProofLang::Es419 | ProofLang::EsUy)
    }

    /// The primary language subtag (`en`, `pl`, `bg`, `tr`, `ru`, `cs`, `id`, `de`, `es`); empty for
    /// [`ProofLang::Other`] and for a [`ProofLang::Pack`] language, whose locale isn't `'static`:
    /// use [`ProofLang::tag`] wherever the code names the language (keys, settings, saved or
    /// reported values), or every pack language would read the same. Kept `'static` so existing
    /// callers (`PROOFED.map(ProofLang::code)`) don't break.
    pub fn code(self) -> &'static str {
        match self {
            ProofLang::Pack(_) => "",
            ProofLang::En | ProofLang::EnGb | ProofLang::EnAu | ProofLang::EnCa => "en",
            ProofLang::Pl => "pl",
            ProofLang::Bg => "bg",
            ProofLang::Pt => "pt",
            ProofLang::It => "it",
            ProofLang::Hr => "hr",
            ProofLang::Tr => "tr",
            ProofLang::Ru => "ru",
            ProofLang::Cs => "cs",
            ProofLang::Id => "id",
            ProofLang::Gu => "gu",
            ProofLang::Hi => "hi",
            ProofLang::Es | ProofLang::EsMx | ProofLang::Es419 | ProofLang::EsUy => "es",
            ProofLang::De => "de",
            ProofLang::He => "he",
            ProofLang::Other => "",
        }
    }

    /// The locale whose Hunspell dictionary (dictionaries folder, Language pack, system) spells
    /// this language through the shared affix engine: a [`ProofLang::Pack`] language's own, and
    /// German's and Bulgarian's, which have hyphenation (and Bulgarian rules) of their own but no
    /// dictionary slot. `None` for the languages with a slot of their own, English and `Other`.
    pub(crate) fn spelling_locale(self) -> Option<PackLocale> {
        match self {
            ProofLang::Pack(l) => Some(l),
            ProofLang::De => PackLocale::new("de-DE"),
            ProofLang::Bg => PackLocale::new("bg-BG"),
            _ => None,
        }
    }

    /// The code that names this language, for keys, settings and reported values: [`code`] for
    /// the built-in languages (`en`, `es`, …), the locale for a [`ProofLang::Pack`] one (`nl`,
    /// `sr-latn`), so no two pack languages share one; empty for [`ProofLang::Other`].
    ///
    /// [`code`]: ProofLang::code
    pub fn tag(self) -> std::borrow::Cow<'static, str> {
        match self {
            ProofLang::Pack(l) => std::borrow::Cow::Owned(l.as_str().to_string()),
            other => std::borrow::Cow::Borrowed(other.code()),
        }
    }

    /// The locale of a [`ProofLang::Pack`] language.
    pub fn pack_locale(self) -> Option<PackLocale> {
        if let ProofLang::Pack(l) = self { Some(l) } else { None }
    }

    /// Does WordCraft check spelling in this language? For a [`ProofLang::Pack`] language, German
    /// and Bulgarian: is a dictionary for it available now (read on first use, cached until the dictionaries folder or
    /// the packs change)?
    pub fn is_proofed(self) -> bool {
        match self.spelling_locale() {
            Some(l) => crate::pack_lang::has_dictionary(l),
            None => Self::PROOFED.contains(&self),
        }
    }
}

/// The locale of a [`ProofLang::Pack`] language: a lowercase BCP 47 tag (`nl`, `fr-fr`,
/// `sr-latn`) of at most [`PackLocale::MAX_LEN`] bytes, stored inline so [`ProofLang`] stays `Copy`.
/// It holds no private-use or extension subtags, except liturgical Latin's `la-x-liturgic`
/// ([`PackLocale::new`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackLocale {
    len: u8,
    bytes: [u8; PackLocale::MAX_LEN],
}

pub(crate) const LITURGICAL_LATIN: &str = "la-x-liturgic";

impl PackLocale {
    /// Longest locale kept; a longer tag is cut at the subtag that would pass it (whatever the
    /// subtag is: `sr-Cyrl-RS-ijekavsk` loses its variant, `sr-RS-ijekavsk` keeps it).
    pub const MAX_LEN: usize = 15;

    /// The locale of a language tag (`nl-NL`, `sr_Latn`, `fr-FR.UTF-8`): lowercased, `_` as `-`,
    /// without a POSIX `.…`/`@…` tail or anything from a singleton on (`-x-…`, `-u-…`). `None` for
    /// a tag that isn't a language (`x-none`, `i-…`, `und`, `zxx`, `mul`, `mis`, malformed ones).
    ///
    /// One private-use tag is kept whole: liturgical Latin, `la-x-liturgic` (or `la_x_liturgic`,
    /// in any case), whose hyphenation patterns are their own. Any other `la-x-…` tag is `la`.
    pub fn new(tag: &str) -> Option<PackLocale> {
        let tag = tag.trim().split(['.', '@']).next().unwrap_or("");
        if tag.replace('_', "-").eq_ignore_ascii_case(LITURGICAL_LATIN) {
            let mut bytes = [0u8; Self::MAX_LEN];
            for (b, c) in bytes.iter_mut().zip(LITURGICAL_LATIN.bytes()) {
                *b = c;
            }
            return Some(PackLocale { len: u8::try_from(LITURGICAL_LATIN.len()).ok()?, bytes });
        }
        let mut parts = tag.split(['-', '_']);
        let primary = parts.next()?.to_ascii_lowercase();
        if !(2..=8).contains(&primary.len())
            || !primary.bytes().all(|b| b.is_ascii_lowercase())
            || ["und", "zxx", "mul", "mis"].contains(&primary.as_str())
        {
            return None;
        }
        let mut out = primary;
        for p in parts {
            if p.len() <= 1 || p.len() > 8 || !p.bytes().all(|b| b.is_ascii_alphanumeric()) || out.len() + 1 + p.len() > Self::MAX_LEN {
                break;
            }
            out.push('-');
            out.push_str(&p.to_ascii_lowercase());
        }
        let mut bytes = [0u8; Self::MAX_LEN];
        for (b, c) in bytes.iter_mut().zip(out.bytes()) {
            *b = c;
        }
        Some(PackLocale { len: u8::try_from(out.len()).ok()?, bytes })
    }

    /// The locale (`nl`, `fr-fr`).
    pub fn as_str(&self) -> &str {
        self.bytes.get(..usize::from(self.len)).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or_default()
    }

    /// The primary language subtag (`fr`).
    pub fn primary(&self) -> &str {
        self.as_str().split('-').next().unwrap_or_default()
    }
}

impl std::fmt::Debug for PackLocale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PackLocale({:?})", self.as_str())
    }
}

impl std::fmt::Display for PackLocale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Is a subtag a script (four ASCII letters: `Latn`, `cyrl`)?
pub(crate) fn is_script(subtag: &str) -> bool {
    subtag.len() == 4 && subtag.bytes().all(|b| b.is_ascii_alphabetic())
}

/// The script a language is written in when its tag names none, lowercase, for the languages
/// written in more than one (or whose packs may name it): Serbian is Cyrillic, Bosnian and
/// Croatian Latin… `None`: the language doesn't say, and a pack naming a script never serves it.
pub(crate) fn default_script(primary: &str) -> Option<&'static str> {
    Some(match primary {
        "sr" | "ru" | "uk" | "be" | "bg" | "mk" | "kk" | "ky" | "tg" | "mn" | "tt" | "ba" | "cv" | "os" | "ce" => "cyrl",
        "bs" | "hr" | "sh" | "az" | "uz" | "tk" | "ms" | "ha" | "ro" | "sq" | "tr" | "ku" | "so" => "latn",
        "zh" => "hans",
        "pa" | "pan" => "guru",
        "bn" | "ben" | "as" | "asm" => "beng",
        "gu" | "guj" => "gujr",
        "hi" | "hin" | "mr" | "mar" | "ne" | "npi" | "sa" | "san" | "mai" | "bho" | "kok" | "gom" => "deva",
        "ks" | "kas" => "arab",
        "or" | "ori" | "ory" => "orya",
        "ta" | "tam" => "taml",
        "te" | "tel" => "telu",
        "kn" | "kan" => "knda",
        "ml" | "mal" => "mlym",
        _ => return None,
    })
}

/// The script of a tag (`sr-latn`, `sr_Latn`): the one it names, else its language's default.
pub(crate) fn effective_script(tag: &str) -> Option<String> {
    let mut parts = tag.split(['-', '_']);
    let primary = parts.next().unwrap_or_default().to_ascii_lowercase();
    parts.find(|p| is_script(p)).map(str::to_ascii_lowercase).or_else(|| default_script(&primary).map(str::to_string))
}

/// The position of the region among a tag's subtags: the first two-letter or three-digit one
/// after the language (so a four-letter script is never one), before any singleton.
pub(crate) fn region_index<S: AsRef<str>>(parts: &[S]) -> Option<usize> {
    parts.iter().enumerate().skip(1).take_while(|(_, p)| p.as_ref().len() != 1).find_map(|(i, p)| {
        let p = p.as_ref();
        ((p.len() == 2 && p.bytes().all(|b| b.is_ascii_alphabetic())) || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))).then_some(i)
    })
}

/// `items` without the one at `index`.
pub(crate) fn without_index<T: Clone>(items: &[T], index: usize) -> Vec<T> {
    items.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, p)| p.clone()).collect()
}

const PACK_PRIMARY_ALIASES: &[(&str, &[&str])] = &[
    ("nb", &["no", "nor", "nob"]),
    ("nn", &["nno"]),
    ("he", &["iw", "heb"]),
    ("ro", &["mo", "mol", "ron", "rum"]),
    ("nl", &["dut", "nld"]),
    ("fr", &["fra", "fre"]),
    ("sv", &["swe"]),
];

pub(crate) const NORWEGIAN_PACK_PREFIX_ALIASES: &[(&str, &str)] = &[("no-bok", "nb"), ("no-nyn", "nn")];
pub(crate) const NORWEGIAN_PACK_TAG_ALIASES: &[(&str, &str)] = &[("no-NO-NY", "nn-no"), ("no-NO-x-lvariant-NY", "nn-no")];

pub(crate) fn legacy_pack_primaries(primary: &str) -> &'static [&'static str] {
    PACK_PRIMARY_ALIASES.iter().find_map(|&(canonical, aliases)| (primary == canonical).then_some(aliases)).unwrap_or_default()
}

fn canonical_pack_primary(primary: &str) -> Option<&'static str> {
    PACK_PRIMARY_ALIASES.iter().find_map(|&(canonical, aliases)| aliases.iter().any(|alias| primary.eq_ignore_ascii_case(alias)).then_some(canonical))
}

/// The canonical written form and the suffix to keep, for a tag with dash separators.
fn norwegian_pack_alias_parts(tag: &str) -> Option<(&'static str, &str)> {
    if let Some(&(_, canonical)) = NORWEGIAN_PACK_TAG_ALIASES.iter().find(|(legacy, _)| legacy.eq_ignore_ascii_case(tag)) {
        return Some((canonical, ""));
    }
    NORWEGIAN_PACK_PREFIX_ALIASES.iter().find_map(|&(legacy, canonical)| {
        let prefix = tag.get(..legacy.len())?;
        let suffix = &tag[legacy.len()..];
        (legacy.eq_ignore_ascii_case(prefix) && (suffix.is_empty() || suffix.starts_with('-'))).then_some((canonical, suffix))
    })
}

pub(crate) fn norwegian_pack_alias(tag: &str) -> Option<String> {
    norwegian_pack_alias_parts(tag).map(|(canonical, suffix)| format!("{canonical}{suffix}"))
}

/// The primary language of a normalized resource name, distinguishing Norwegian written forms.
pub(crate) fn pack_written_primary(tag: &str) -> &str {
    let primary = tag.split('-').next().unwrap_or_default();
    if primary == "no" { norwegian_pack_alias_parts(tag).and_then(|(canonical, _)| canonical.split('-').next()).unwrap_or("nb") } else { primary }
}

/// An installed dictionary's matching name, including its written form and region.
pub(crate) fn resource_locale(name: &str) -> String {
    let name = name.to_ascii_lowercase().replace('_', "-");
    if let Some(canonical) = norwegian_pack_alias(&name) {
        return canonical;
    }
    let primary = name.split('-').next().unwrap_or_default();
    if let Some(canonical) = canonical_pack_primary(primary) {
        return format!("{canonical}{}", &name[primary.len()..]);
    }
    name
}

/// Resolves aliases used in document tags to the names of the corresponding proof packs.
fn document_pack_locale(tag: &str, primary: &str) -> Option<PackLocale> {
    if primary.eq_ignore_ascii_case("no") {
        let base = tag.split(['.', '@']).next().unwrap_or(tag).replace('_', "-");
        if let Some(canonical) = norwegian_pack_alias(&base) {
            return PackLocale::new(&canonical);
        }
    }
    let canonical = canonical_pack_primary(primary).unwrap_or(primary);
    // POSIX `sr_RS@latin`: the Latin-script language (`sr-latn`).
    if tag.split_once('@').is_some_and(|(_, modifier)| modifier.eq_ignore_ascii_case("latin")) {
        return PackLocale::new(&format!("{canonical}-latn"));
    }
    if canonical == primary {
        PackLocale::new(tag)
    } else {
        let suffix = tag.strip_prefix(primary)?;
        PackLocale::new(&format!("{canonical}{suffix}"))
    }
}

/// The region of a tag: the first two-letter or three-digit subtag after the language and
/// script, before any singleton; a POSIX `.UTF-8` or `@…` tail is ignored.
pub(crate) fn region(tag: &str) -> Option<&str> {
    let tag = tag.split(['.', '@']).next().unwrap_or("");
    // Subtags after a singleton (`x-…` private use, `u-…` extensions) aren't regions.
    let parts: Vec<&str> = tag.split(['-', '_']).collect();
    region_index(&parts).and_then(|i| parts.get(i).copied())
}

/// Regions whose Spanish is Latin American ([`ProofLang::Es419`]): Latin America and the
/// Caribbean (`419`) and its parts (South America `005`, Central America `013`, the Caribbean
/// `029`), the Spanish-speaking countries of the Americas other than Mexico and Uruguay, and the
/// United States.
const LATIN_AMERICA: [&str; 22] =
    ["419", "005", "013", "029", "AR", "BO", "CL", "CO", "CR", "CU", "DO", "EC", "GT", "HN", "NI", "PA", "PE", "PR", "PY", "SV", "US", "VE"];

/// Regions whose Portuguese is Portugal's (the `pt-pt` [`ProofLang::Pack`]): Portugal and the
/// regions CLDR gives `pt_PT` as their parent locale: Angola, Cape Verde, Equatorial Guinea,
/// Guinea-Bissau, Macao, Mozambique, São Tomé and Príncipe and Timor-Leste, and Portuguese
/// written in Switzerland, France and Luxembourg.
const EUROPEAN_PORTUGUESE: [&str; 12] = ["PT", "AO", "CH", "CV", "FR", "GQ", "GW", "LU", "MO", "MZ", "ST", "TL"];

/// Regions whose English uses British spelling ([`ProofLang::EnGb`]; Australia has its own,
/// [`ProofLang::EnAu`]): the United Kingdom (and the non-standard `UK`), Ireland, New Zealand, South Africa, India and other
/// Commonwealth countries, the Crown dependencies and Europe (`150`).
const BRITISH_SPELLING: [&str; 25] = [
    "GB", "UK", "IE", "NZ", "ZA", "IN", "SG", "HK", "MY", "MT", "CY", "GI", "IM", "JE", "GG", "JM", "TT", "BS", "BB", "BZ", "KE", "NG", "GH", "PK",
    "150",
];

/// A BCP 47 tag in canonical case (`pl-PL`, `en-GB`, `zh-Hant-TW`, `x-none`), or `None` when
/// `tag` isn't shaped like one: 1–35 ASCII letters, digits and `-`/`_` separators, starting with
/// a 2–8 letter language (or `x`/`i` for private and grandfathered tags). `_` becomes `-`.
pub fn normalize_tag(tag: &str) -> Option<String> {
    let tag = tag.trim();
    if tag.is_empty() || tag.len() > 35 || !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let parts: Vec<&str> = tag.split(['-', '_']).collect();
    if parts.iter().any(|p| p.is_empty() || p.len() > 8) {
        return None;
    }
    let first = parts.first()?;
    let language = (2..=8).contains(&first.len()) && first.chars().all(|c| c.is_ascii_alphabetic());
    if !language && !first.eq_ignore_ascii_case("x") && !first.eq_ignore_ascii_case("i") {
        return None;
    }
    let letters = |p: &str| p.chars().all(|c| c.is_ascii_alphabetic());
    // After a singleton (`x-…` private use, `u-…` extensions) subtags are lower case.
    let singleton = parts.iter().position(|p| p.len() == 1).unwrap_or(usize::MAX);
    let out: Vec<String> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i >= singleton {
                p.to_ascii_lowercase()
            } else if i > 0 && p.len() == 2 && letters(p) {
                p.to_ascii_uppercase() // region
            } else if i > 0 && p.len() == 4 && letters(p) {
                let lower = p.to_ascii_lowercase();
                let mut c = lower.chars();
                c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default() // script
            } else {
                p.to_ascii_lowercase()
            }
        })
        .collect();
    Some(out.join("-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_document_tags_resolve_to_the_proof_pack() {
        for (legacy, canonical) in [
            ("no", "nb"),
            ("NOR_no", "nb-NO"),
            ("no-bok", "nb"),
            ("no-nyn", "nn"),
            ("NO_BOK_Latn_NO", "nb-Latn-NO"),
            ("no-nyn-u-co-phonebk", "nn"),
            ("NOB", "nb"),
            ("nno", "nn"),
            ("no_NO_NY.UTF-8", "nn-NO"),
            ("no-NO-x-lvariant-NY", "nn-NO"),
            ("IW_il.UTF-8", "he-IL"),
            ("heb", "he"),
            ("mo-MD", "ro-MD"),
            ("mol", "ro"),
            ("ron", "ro"),
            ("rum", "ro"),
            ("nld_Latn_BE", "nl-Latn-BE"),
            ("dut", "nl"),
            ("fra-CA-u-co-phonebk", "fr-CA"),
            ("fre", "fr"),
            ("swe-FI", "sv-FI"),
        ] {
            assert_eq!(ProofLang::from_tag(Some(legacy)), ProofLang::Pack(PackLocale::new(canonical).unwrap()), "{legacy}");
        }
    }

    /// The regions CLDR gives `pt_PT` as parent write like Portugal: they read the `pt-pt` pack,
    /// however the tag is written; other regions, no region and private use stay Brazilian.
    #[test]
    fn european_portuguese_regions_read_the_pt_pt_pack() {
        let pt_pt = ProofLang::Pack(PackLocale::new("pt-pt").unwrap());
        for tag in [" pt-PT ", "pt_PT.UTF-8", "por-PT", "pt_PT@euro", "pt-Latn-PT", "pt-AO", "pt_MZ", "PT-cv", "pt-GW", "pt-ST", "pt-TL"] {
            assert_eq!(ProofLang::from_tag(Some(tag)), pt_pt, "{tag}");
        }
        for tag in ["pt-MO", "pt-GQ", "pt-CH", "pt-FR", "pt-LU", "pt_AO.UTF-8"] {
            assert_eq!(ProofLang::from_tag(Some(tag)), pt_pt, "{tag}");
        }
        for tag in ["pt", "pt-BR", "PT_br", "pt-BR.UTF-8", "por", "pt-Latn-BR", "pt-US", "pt-x-ao"] {
            assert_eq!(ProofLang::from_tag(Some(tag)), ProofLang::Pt, "{tag}");
        }
        assert_eq!((pt_pt.built_in(), ProofLang::Pt.built_in()), (ProofLang::Pt, ProofLang::Pt));
    }

    #[test]
    fn tags_normalize() {
        assert_eq!(normalize_tag("PL-pl").as_deref(), Some("pl-PL"));
        assert_eq!(normalize_tag(" pl_pl ").as_deref(), Some("pl-PL"));
        assert_eq!(normalize_tag("pl").as_deref(), Some("pl"));
        assert_eq!(normalize_tag("zh-hant-tw").as_deref(), Some("zh-Hant-TW"));
        assert_eq!(normalize_tag("es-419").as_deref(), Some("es-419"));
        assert_eq!(normalize_tag("x-none").as_deref(), Some("x-none"));
        assert_eq!(normalize_tag("de-DE-u-co-PHONEBK").as_deref(), Some("de-DE-u-co-phonebk"));
        for bad in ["", " ", "p", "1pl", "pl--PL", "pl PL", "pl-PL;", "polski język", "-pl", "pl-", "abcdefghi", &"a".repeat(40)] {
            assert_eq!(normalize_tag(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn indic_language_tags_have_default_scripts() {
        for tag in
            ["ne", "npi", "sa", "san", "mai", "bho", "kok", "gom", "ks", "kas", "mr", "mar", "bn", "as", "pa", "pan", "or", "ta", "te", "kn", "ml"]
        {
            assert!(effective_script(tag).is_some(), "{tag}");
        }
        assert_eq!(effective_script("ne-NP").as_deref(), Some("deva"));
        assert_eq!(effective_script("kok-Latn").as_deref(), Some("latn"));
        assert_eq!(effective_script("pa-Arab").as_deref(), Some("arab"));
        assert_eq!(effective_script("ks").as_deref(), Some("arab"));
        assert_eq!(effective_script("ks-Deva").as_deref(), Some("deva"));
        assert_eq!(effective_script("pan").as_deref(), Some("guru"));
    }
}
