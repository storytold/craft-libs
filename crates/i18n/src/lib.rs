//! Translations for the Craft apps.
//!
//! An app embeds the [craft-i18n](https://github.com/benandez/craft-i18n) catalogs at build time
//! as an [`Embedded`] static, builds one [`I18n`] from it, and looks English source text up in a
//! [`Lang`]. A missing translation is the English itself; nothing here fails.
//!
//! Counts ([`I18n::trn`]), file sizes and measures write their numbers as the formatting
//! [`Region`] does ([`I18n::format`]): grouped (`1.234`, `12,34,567`) and in the region's digits
//! (`١٬٢٣٤`). Text that goes into documents or file names should use [`I18n::trn_plain`], which
//! writes `0`–`9` without grouping.
//!
//! Ordinals ([`I18n::tord`]), messages with typed values ([`I18n::tm`], [`Arg`]) and the selector messages, nouns and
//! forms that choose a translation's words by a number, an ordinal or a gender ([`select`], [`noun`]) read the same catalogs
//! under the caps of [`limits`].
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod age;
pub mod catalog;
#[cfg(feature = "collate")]
mod collate;
#[cfg(feature = "dates")]
mod date;
mod fold;
mod format;
pub mod matcher;
mod message;
mod number;
mod region;
mod scripts;
mod size;
mod words;

mod bidi;
pub mod limits;
mod negotiation;
pub mod noun;
mod ordinal;
mod pseudo;
pub mod select;

use bidi::{FSI, has_bidi_control, has_rtl, is_one_isolate, unwrap_isolate, wrap};
#[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
use negotiation::posix_env_tags;
use negotiation::{bare, candidates, is_region, ordinal_rules, plural_rules};
use pseudo::Pseudo;

pub use bidi::{file_name, isolate, ltr, path, strip_isolates};
pub use message::MessageMatch;
use message::{KEPT_VALUE, MAX_MESSAGE_LEN, MESSAGE_DEPTH, Template, insert_template, sort_templates};
pub use select::Arg;

mod blob;

/// The CLDR number, plural and date data for every CLDR locale, from `data/generate.sh`.
mod data {
    use std::sync::OnceLock;

    use icu_locale_fallback::LocaleFallbacker;
    use icu_provider_adapters::fallback::LocaleFallbackProvider;
    use icu_provider_blob::BlobDataProvider;

    include!("../data/locales.rs");

    /// The number and plural data, read once; `None` if the blob doesn't load.
    pub(crate) fn provider() -> Option<&'static LocaleFallbackProvider<BlobDataProvider>> {
        static PROVIDER: OnceLock<Option<LocaleFallbackProvider<BlobDataProvider>>> = OnceLock::new();
        PROVIDER
            .get_or_init(|| {
                let blob = crate::blob::numbers().ok()?;
                Some(LocaleFallbackProvider::new(blob, LocaleFallbacker::new().static_to_owned()))
            })
            .as_ref()
    }

    /// The date, time, name and week data (with the digits they use), read once; `None` if the
    /// blob doesn't load.
    #[cfg(feature = "dates")]
    pub(crate) fn dates_provider() -> Option<&'static LocaleFallbackProvider<BlobDataProvider>> {
        static PROVIDER: OnceLock<Option<LocaleFallbackProvider<BlobDataProvider>>> = OnceLock::new();
        PROVIDER
            .get_or_init(|| {
                let blob = crate::blob::dates().ok()?;
                Some(LocaleFallbackProvider::new(blob, LocaleFallbacker::new().static_to_owned()))
            })
            .as_ref()
    }
}

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use icu_locale_core::Locale as IcuLocale;
use icu_plurals::{PluralCategory, PluralOperands, PluralRules};

pub use age::{AGE_SHOWN_AS_DATE, AgeStyle, relative_age};
#[cfg(feature = "collate")]
pub use collate::Collator;
#[cfg(feature = "dates")]
pub use date::{
    CalendarDate, CalendarKind, DateFormat, DateLength, DateStyle, DateTime, LocalDate, NameLength, TimePrecision, TimeZone, Weekday, utc_stamp,
};
pub use fold::{Folded, Folder, to_display_upper};
pub use format::{Digits, Format};
pub use number::{DecimalDigit, NumberError, ascii_digits, decimal_digit, parse_number};
pub use region::{HourCycle, Measurement, Paper, Region};
pub use scripts::{Direction, Han, Script, base_direction, direction, han, scripts};
pub use size::{FileSize, SizeUnit};
pub use words::{Count, Counted, Word, WordRows, WordSet, WordTemplate, Words};

/// The catalogs an app embeds, one entry per locale: (locale, shared catalog, the app's catalog).
/// A missing catalog is `""`.
pub type Embedded = [(&'static str, &'static str, &'static str)];

/// Produces one locale's catalog text when the locale is first needed, for [`I18n::from_sources`]:
/// the app's catalog (a compressed one unpacked, a file read), or why it can't be had. It runs at
/// most once and is dropped after it runs. It must not look anything up in the [`I18n`] it belongs
/// to: that lookup waits for the catalog the source is producing.
/// A source reports a failure by returning `Err`. Where panics unwind, a source that panics counts
/// as one that failed; where they abort (the default for `wasm32-unknown-unknown`), it stops the
/// app.
pub type CatalogSource = Box<dyn FnOnce() -> Result<String, String> + Send>;

/// A locale's catalog text: held from the start, or produced by a [`CatalogSource`] on first use.
enum CatalogText {
    Ready { shared: Cow<'static, str>, app: Cow<'static, str> },
    Later { source: Mutex<Option<CatalogSource>>, app: OnceLock<Result<String, String>> },
}

/// A language the interface can be shown in: English, the pseudo locale, or an embedded locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Lang(usize);

impl Lang {
    /// English: the source text itself.
    pub const EN: Lang = Lang(0);
    /// A test-only locale that marks every looked-up string.
    pub const PSEUDO: Lang = Lang(1);
    /// A test-only locale that marks every looked-up string, accents its letters and makes it 40% longer, so a layout that only
    /// just fits English is found.
    pub const PSEUDO_LONG: Lang = Lang(2);

    /// The pseudo locale a language is, if it is one.
    fn pseudo(self) -> Option<Pseudo> {
        match self {
            Lang::PSEUDO => Some(Pseudo::Marked),
            Lang::PSEUDO_LONG => Some(Pseudo::Long),
            _ => None,
        }
    }
}

/// The languages before the embedded locales: English and the two pseudo locales.
const RESERVED: usize = 3;

/// One locale's translations: context → source text → translation, app rows over shared ones.
struct Locale {
    code: String,
    /// The shared and the app's catalog text, parsed on first use.
    text: CatalogText,
    /// Plural forms `@plural` rows must list, for [`catalog::parse`].
    forms: usize,
    /// Ordinal forms `@ordinal` rows must list.
    ordinal_forms: usize,
    parsed: OnceLock<Parsed>,
    /// [`I18n::name`], read from the text on first use.
    name: OnceLock<Option<String>>,
    /// Itself, then its parent without the region if that is embedded too (`pt-br`, `pt`;
    /// `zh-hant-hk`, `zh-hant`). Empty for English and the pseudo locale.
    chain: Vec<usize>,
    /// The app offers it: in [`I18n::languages`], found by code and system tag. An embedded locale
    /// the app doesn't offer still serves as a fallback.
    offered: bool,
    /// Plural rules and the categories `@plural` forms list, in order.
    plural: Option<(PluralRules, Vec<PluralCategory>)>,
    /// Ordinal rules and the categories `@ordinal` forms list, in order.
    ordinal: Option<(PluralRules, Vec<PluralCategory>)>,
}

/// A locale's rows, app over shared, and what was wrong with the catalogs it came from.
struct Parsed {
    rows: HashMap<String, HashMap<String, String>>,
    /// The rows whose translation is a selector message, parsed: context → source text → message. A key is in `rows` or here.
    messages: HashMap<String, HashMap<String, select::Message>>,
    /// The `@noun` rows: English noun → its words in this locale.
    nouns: noun::Nouns,
    /// The `@msg` rows without placeholders: the English message, its `{{` and `}}` read as `{`
    /// and `}`, → its translation as written.
    exact: HashMap<String, String>,
    /// The `@msg` rows with placeholders and each English form of a `@msgplural` row, most
    /// specific first.
    templates: Vec<Template>,
    problems: Vec<String>,
}

/// A message's matched catalog entry: the locale that holds it, the English template, its
/// translation forms and the values captured from the message.
struct Found<'a> {
    locale: &'a Locale,
    english: &'a str,
    forms: &'a [String],
    captures: Vec<(&'a str, &'a str)>,
}

/// A row found along a locale chain: plain text, or a selector message.
enum Row<'a> {
    Text(&'a str),
    Message(&'a select::Message),
}

/// A count as the wording functions take it.
struct Tally<'a> {
    /// What a selector message binds to `n`.
    arg: Arg<'a>,
    /// The plural operands of the number as shown; `None` for the `other` category.
    operands: Option<PluralOperands>,
    /// Whether the English singular reads it.
    english_one: bool,
    /// The number as shown.
    shown: &'a str,
    /// Written for a document or a file name: `0`–`9`, no grouping.
    plain: bool,
}

/// The index of `category` among a locale's plural `categories`. A category whole numbers up to
/// 1000 never reach has no form of its own: Russian and Ukrainian decimals (`other`) take the `few`
/// form (`1,5 файла`); any other (French `many` for a million) takes the last.
fn plural_index(categories: &[PluralCategory], category: PluralCategory) -> usize {
    categories
        .iter()
        .position(|c| *c == category)
        .or_else(|| categories.iter().position(|c| *c == PluralCategory::Few))
        .unwrap_or(categories.len().saturating_sub(1))
}

impl Locale {
    /// The shared and the app's catalog text, and why the app's couldn't be had. A
    /// [`CatalogSource`] runs on the first call; a failed one leaves the app's catalog empty.
    fn texts(&self) -> (&str, &str, Option<&str>) {
        match &self.text {
            CatalogText::Ready { shared, app } => (shared, app, None),
            CatalogText::Later { source, app } => match app.get_or_init(|| {
                let source = source.lock().unwrap_or_else(PoisonError::into_inner).take();
                let source = source.ok_or_else(|| "its source already ran".to_string())?;
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(source)).unwrap_or_else(|payload| {
                    // A payload whose destructor panics would panic here, so it is dropped under a
                    // second guard, and only a payload from that destructor is kept.
                    if let Err(again) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(payload))) {
                        std::mem::forget(again);
                    }
                    Err("its source panicked".to_string())
                })
            }) {
                Ok(app) => ("", app, None),
                Err(e) => ("", "", Some(e)),
            },
        }
    }

    /// The rows; the catalogs are parsed on the first call and any problems logged then.
    fn parsed(&self) -> &Parsed {
        self.parsed.get_or_init(|| {
            let mut problems = Vec::new();
            let mut rows: HashMap<String, HashMap<String, String>> = HashMap::new();
            let mut messages: HashMap<String, HashMap<String, select::Message>> = HashMap::new();
            let mut nouns = noun::Nouns::new();
            let mut exact = HashMap::new();
            let mut templates = Vec::new();
            let (shared, app, failed) = self.texts();
            if let Some(e) = failed {
                problems.push(format!("{}/app: the catalog can't be read ({e})", self.code));
            }
            // The locale's genders and forms come from both its catalogs, whichever row comes first.
            let grammar = catalog::grammar([shared, app]);
            let rules = select::LocaleRules::from_rules(self.plural.as_ref(), self.ordinal.as_ref());
            let shape = catalog::Shape {
                cardinal: self.forms,
                locale: Some(catalog::LocaleShape {
                    ordinal: self.ordinal_forms,
                    rules: select::Locale { rules: rules.as_ref(), grammar: &grammar },
                }),
            };
            for (name, text) in [("common", shared), ("app", app)] {
                let read = catalog::read(text, &shape);
                problems.extend(read.problems.into_iter().map(|e| format!("{}/{name}: {e}", self.code)));
                for e in read.entries {
                    match e.context.as_str() {
                        "@msg" => {
                            if let Some(template) = Template::parse(&e.source, vec![e.translation.clone()], false) {
                                match template.exact_key() {
                                    Some(key) => {
                                        exact.insert(key, e.translation.clone());
                                    }
                                    None => insert_template(&mut templates, template),
                                }
                            }
                        }
                        "@msgplural" => {
                            let forms: Vec<String> = e.translation.split('|').map(str::to_string).collect();
                            for english in e.source.split('|') {
                                if let Some(template) = Template::parse(english, forms.clone(), true) {
                                    insert_template(&mut templates, template);
                                }
                            }
                        }
                        _ => {}
                    }
                    // A row of the app replaces the shared row of the same key, whichever kind each is.
                    if let Some(by_source) = messages.get_mut(&e.context) {
                        by_source.remove(&e.source);
                    }
                    rows.entry(e.context).or_default().insert(e.source, e.translation);
                }
                for (e, message) in read.messages {
                    if let Some(by_source) = rows.get_mut(&e.context) {
                        by_source.remove(&e.source);
                    }
                    messages.entry(e.context).or_default().insert(e.source, message);
                }
                for (english, noun) in read.nouns {
                    if !noun::insert(&mut nouns, english, noun) {
                        problems.push(format!("{}/{name}: more than {} nouns; the rest are skipped", self.code, limits::MAX_NOUNS));
                        break;
                    }
                }
            }
            sort_templates(&mut templates);
            for p in &problems {
                log::warn!("translation catalog: {p}; row skipped");
            }
            Parsed { rows, messages, nouns, exact, templates, problems }
        })
    }

    /// The `@id language.name` row of the app's catalog, else the shared one, found by scanning the
    /// text so the locale needn't be parsed. A name given to [`I18n::from_sources`] is used without
    /// reading the catalog.
    fn language_name(&self) -> Option<&str> {
        self.name
            .get_or_init(|| {
                let (shared, app, _) = self.texts();
                [app, shared].into_iter().find_map(|text| {
                    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
                    text.split('\n')
                        .filter(|line| line.starts_with("@id\tlanguage.name\t"))
                        .find_map(|line| catalog::id_translation(line.strip_suffix('\r').unwrap_or(line)))
                })
            })
            .as_deref()
    }
}

/// The embedded catalogs, ready for lookups. Build it once, at start-up. Each locale is parsed on
/// its first lookup, which is also when its bad rows are logged.
pub struct I18n {
    locales: Vec<Locale>,
    /// Marked strings for the pseudo locales by source text, leaked so lookups can hand out `&str`: `pseudo`'s, then
    /// `pseudo-long`'s. Debug builds only; the keys are what [`I18n::looked_up`] reports.
    // ponytail: grows by one leak per distinct source text, fine for a test run; an arena if the
    // pseudo locale ever ships.
    pseudo: [Mutex<BTreeMap<String, &'static str>>; 2],
    /// [`I18n::system_lang`], read once.
    system: OnceLock<Lang>,
    /// [`I18n::format`]; the system region's until [`I18n::set_format`].
    format: RwLock<Option<Arc<Format>>>,
    /// `I18n::dates`; the system region's until `I18n::set_dates`.
    #[cfg(feature = "dates")]
    dates: RwLock<Option<Arc<DateFormat>>>,
}

impl I18n {
    /// Index `embedded` without parsing it, offering the locales in `offered` (any case; the app's
    /// own language list), so an app never offers a language its interface isn't ready for (right
    /// to left, say). Locales that can't be used are skipped and come back as problems for the app
    /// to log. A locale's bad rows are logged (`log::warn!`) when it is first looked up in, and
    /// [`I18n::check_all`] lists them all.
    pub fn new(embedded: &'static Embedded, offered: &[&str]) -> (I18n, Vec<String>) {
        Self::build(
            embedded.iter().map(|&(code, shared, app)| (code.into(), CatalogText::Ready { shared: shared.into(), app: app.into() }, None)),
            offered,
        )
    }

    /// [`I18n::new`] for catalogs the app holds as owned text (unpacked from a compressed bundle,
    /// read from disk): (locale, shared catalog, the app's catalog), `""` for a missing one.
    pub fn from_owned(catalogs: impl IntoIterator<Item = (String, String, String)>, offered: &[&str]) -> (I18n, Vec<String>) {
        Self::build(
            catalogs.into_iter().map(|(code, shared, app)| (code.into(), CatalogText::Ready { shared: shared.into(), app: app.into() }, None)),
            offered,
        )
    }

    /// [`I18n::new`] for catalogs produced only when a locale is first needed: (locale, its name in
    /// itself if known, the source of the app's catalog). A locale's source runs on its first
    /// lookup, so an app shown in English reads no catalog at all. With the name given,
    /// [`I18n::name`] doesn't run the source; without it, the name is read from the catalog. A
    /// source that fails leaves its catalog empty, so lookups fall back as for a missing row (to
    /// the parent locale of a region, then English), and its error comes back from
    /// [`I18n::check_all`]. An empty name counts as no name.
    pub fn from_sources(catalogs: impl IntoIterator<Item = (String, Option<String>, CatalogSource)>, offered: &[&str]) -> (I18n, Vec<String>) {
        Self::build(
            catalogs
                .into_iter()
                .map(|(code, name, source)| (code.into(), CatalogText::Later { source: Mutex::new(Some(source)), app: OnceLock::new() }, name)),
            offered,
        )
    }

    fn build(catalogs: impl Iterator<Item = (Cow<'static, str>, CatalogText, Option<String>)>, offered: &[&str]) -> (I18n, Vec<String>) {
        let mut problems = Vec::new();
        let mut locales = vec![bare("en"), bare("pseudo"), bare("pseudo-long")];
        for (code, text, known_name) in catalogs {
            if locales.len() - RESERVED >= limits::MAX_LOCALES {
                problems.push(format!("more than {} locales; the rest are ignored", limits::MAX_LOCALES));
                break;
            }
            let code = code.to_ascii_lowercase();
            if locales.iter().any(|l| l.code == code) {
                problems.push(format!("{code}: reserved or embedded twice; skipped"));
                continue;
            }
            let plural = plural_rules(&code);
            if plural.is_none() {
                problems.push(format!("{code}: no plural rules; plurals show in English"));
            }
            let ordinal = ordinal_rules(&code);
            let forms = plural.as_ref().map_or(1, |(_, c)| c.len());
            let ordinal_forms = ordinal.as_ref().map_or(1, |(_, c)| c.len());
            let offered = offered.iter().any(|o| o.eq_ignore_ascii_case(&code));
            let name = OnceLock::new();
            if let Some(known) = known_name.filter(|n| !n.trim().is_empty()) {
                let _ = name.set(Some(known));
            }
            locales.push(Locale { code, text, forms, ordinal_forms, parsed: OnceLock::new(), name, chain: Vec::new(), plural, ordinal, offered });
        }
        for i in RESERVED..locales.len() {
            let mut chain = vec![i];
            // Only a region falls back (`pt-br` → `pt`, `zh-hant-hk` → `zh-hant`); a script
            // doesn't, since `sr-latn` → `sr` would show Cyrillic.
            let code = locales.get(i).map_or("", |l| l.code.as_str());
            let base = match code.rsplit_once('-') {
                Some((parent, region)) if is_region(region) => parent,
                _ => "",
            };
            if let Some(b) = locales.iter().skip(RESERVED).position(|l| l.code == base)
                && b + RESERVED != i
            {
                chain.push(b + RESERVED);
            }
            if let Some(l) = locales.get_mut(i) {
                l.chain = chain;
            }
        }
        let i18n = I18n {
            locales,
            pseudo: [Mutex::default(), Mutex::default()],
            system: OnceLock::new(),
            format: RwLock::default(),
            #[cfg(feature = "dates")]
            dates: RwLock::default(),
        };
        (i18n, problems)
    }

    /// Parse every locale and list every problem, `<locale>/<common|app>: line N: …`, for a test or
    /// an audit; the same ones [`I18n::new`] leaves to lookups to log.
    pub fn check_all(&self) -> Vec<String> {
        self.locales.iter().flat_map(|l| l.parsed().problems.iter().cloned()).collect()
    }

    /// The language with this code (any case): `en`, an offered locale, or in debug builds
    /// `pseudo`.
    pub fn from_code(&self, code: &str) -> Option<Lang> {
        let i = self.locales.iter().position(|l| l.code.eq_ignore_ascii_case(code))?;
        let usable = match Lang(i) {
            Lang::EN => true,
            Lang::PSEUDO | Lang::PSEUDO_LONG => cfg!(debug_assertions),
            _ => self.locales.get(i).is_some_and(|l| l.offered),
        };
        usable.then_some(Lang(i))
    }

    /// The language's code, lowercase BCP 47 (`pt-br`).
    pub fn code(&self, lang: Lang) -> &str {
        self.locale(lang).map_or("en", |l| l.code.as_str())
    }

    /// `source` in `lang`, or `source` itself.
    pub fn t<'a>(&'a self, lang: Lang, source: &'a str) -> &'a str {
        if let Some(pseudo) = lang.pseudo() {
            return self.mark(pseudo, source);
        }
        self.find(lang, &[("", source)]).unwrap_or(source)
    }

    /// `source` with a disambiguating `context` (`menu`, `@msg`); in each locale of the chain the
    /// context row, then the plain one, so `pt-br`'s plain row beats `pt`'s context row.
    pub fn tc<'a>(&'a self, lang: Lang, context: &str, source: &'a str) -> &'a str {
        if let Some(pseudo) = lang.pseudo() {
            return self.mark(pseudo, source);
        }
        self.find(lang, &[(context, source), ("", source)]).unwrap_or(source)
    }

    /// The translation of (`context`, `source`) along `lang`'s chain, with no fallback to the plain
    /// row or the English: for strings that must not borrow another meaning's wording (a key cap's
    /// name under context `key`), or to ask whether a translation exists.
    pub fn get<'a>(&'a self, lang: Lang, context: &str, source: &'a str) -> Option<&'a str> {
        if let Some(pseudo) = lang.pseudo() {
            return Some(self.mark(pseudo, source));
        }
        self.find(lang, &[(context, source)])
    }

    /// A command's label by its `id` (`@id` rows); in each locale of the chain the `@id` row, then
    /// the plain row of the English `label`.
    pub fn tid<'a>(&'a self, lang: Lang, id: &str, label: &'a str) -> &'a str {
        if let Some(pseudo) = lang.pseudo() {
            return self.mark(pseudo, label);
        }
        self.find(lang, &[("@id", id), ("", label)]).unwrap_or(label)
    }

    /// Translates a filled-in English message. An exact `@msg` row wins; otherwise the first matching
    /// template: those that start with text before those that start with a placeholder, then the
    /// longest text before the first placeholder, then the most literal text. The plural form comes
    /// from `{n}`. Captured values are translated in turn to a depth of 5; a value between quotes
    /// at its own place stays, a value that starts with `{` is translated only by an exact row, and
    /// one that starts with `[` only by a template that starts with `[` and an index of digits.
    /// Messages over 2000 bytes are matched by an exact row only. Looks along the locale chain; a
    /// message with no match is returned as it is.
    pub fn message(&self, lang: Lang, s: &str) -> String {
        self.message_with(lang, s, &|_, _, _| None)
    }

    /// As [`I18n::message`], with an app hook that sees each captured value (`key`, `value`) that
    /// is not between quotes at its own place in the message, at every depth, before the default
    /// rule. `Some(text)` replaces the value's translation.
    pub fn message_with(&self, lang: Lang, s: &str, values: &dyn Fn(&MessageMatch<'_>, &str, &str) -> Option<String>) -> String {
        if let Some(pseudo) = lang.pseudo() {
            return self.mark(pseudo, s).to_string();
        }
        self.message_at(lang, s, false, MESSAGE_DEPTH, values)
    }

    /// The exact `@msg` row for a filled-in English message, its `{{` and `}}` shown as `{` and `}`,
    /// or `None` when the catalog has no such row. Templates are not tried.
    pub fn message_exact(&self, lang: Lang, s: &str) -> Option<String> {
        let chain = self.locale(lang)?.chain.as_slice();
        let translation = chain.iter().find_map(|&i| self.locales.get(i)?.parsed().exact.get(s))?;
        Some(fill(translation, &[], false, true))
    }

    /// Translates a message around a kept span (placeholder U+FFFC): `before` and `after` as
    /// [`I18n::message`] translates a message, `kept` (such as text a script threw) shown as it is,
    /// even when it reads like a message that has a translation. The message is shown in English
    /// when `before` or `after` already holds the placeholder, or the translation does not hold it
    /// exactly once.
    pub fn message_keeping(&self, lang: Lang, before: &str, kept: &str, after: &str) -> String {
        let english = || format!("{before}{kept}{after}");
        if before.contains(KEPT_VALUE) || after.contains(KEPT_VALUE) {
            return english();
        }
        let shown = self.message(lang, &format!("{before}{KEPT_VALUE}{after}"));
        match shown.split_once(KEPT_VALUE) {
            Some((head, tail)) if !tail.contains(KEPT_VALUE) => format!("{head}{kept}{tail}"),
            _ => english(),
        }
    }

    /// The exact row or the first template `s` is an instance of, along `lang`'s chain. With
    /// `indexed`, only a template that starts with `[` and an index of digits.
    fn find_message<'a>(&'a self, lang: Lang, s: &'a str, indexed: bool) -> Option<Found<'a>> {
        let chain = self.locale(lang)?.chain.as_slice();
        chain.iter().find_map(|&i| {
            let locale = self.locales.get(i)?;
            let parsed = locale.parsed();
            if let Some(translation) = parsed.exact.get(s) {
                return Some(Found { locale, english: s, forms: std::slice::from_ref(translation), captures: Vec::new() });
            }
            if s.len() > MAX_MESSAGE_LEN {
                return None;
            }
            parsed.templates.iter().find_map(|t| {
                let captures = if indexed { t.indexed_captures(s)? } else { t.captures(s)? };
                Some(Found { locale, english: &t.english, forms: &t.forms, captures })
            })
        })
    }

    /// `s` shown through the catalog entry it matches, its placeholder values translated in turn
    /// while `depth` lasts.
    fn message_at(
        &self,
        lang: Lang,
        s: &str,
        indexed: bool,
        depth: usize,
        values: &dyn Fn(&MessageMatch<'_>, &str, &str) -> Option<String>,
    ) -> String {
        let Some(Found { locale, english, forms, captures }) = self.find_message(lang, s, indexed) else { return s.to_string() };
        let last = forms.len().saturating_sub(1);
        let count = captures.iter().find(|(k, _)| *k == "n").and_then(|(_, v)| v.parse::<u64>().ok());
        let index = match (count, &locale.plural) {
            (Some(n), Some((rules, categories))) => plural_index(categories, rules.category_for(PluralOperands::from(n))).min(last),
            _ => last,
        };
        let Some(template) = forms.get(index) else { return s.to_string() };
        // A value is quoted when quotes surround it at its own place in `s`. The same text quoted at
        // another place in `s` (a property named like the reason given for it) does not count.
        let quoted = |v: &str| {
            let at = (v.as_ptr() as usize).checked_sub(s.as_ptr() as usize);
            let Some((before, after)) = at.and_then(|at| Some((s.get(..at)?, s.get(at + v.len()..)?))) else { return false };
            [('"', '"'), ('“', '”'), ('\'', '\''), ('`', '`')].iter().any(|(a, b)| before.ends_with(*a) && after.starts_with(*b))
        };
        let matched = MessageMatch { english, captures: &captures };
        let nested = |v: &str| {
            if depth <= 1 || v.is_empty() {
                v.to_string()
            } else if v.starts_with('{') {
                self.message_exact(lang, v).unwrap_or_else(|| v.to_string())
            } else {
                self.message_at(lang, v, v.starts_with('['), depth - 1, values)
            }
        };
        let shown: Vec<(&str, String)> = captures
            .iter()
            .map(|&(k, v)| {
                let text = if quoted(v) { v.to_string() } else { values(&matched, k, v).unwrap_or_else(|| nested(v)) };
                (k, text)
            })
            .collect();
        let args: Vec<(&str, &str)> = shown.iter().map(|(k, v)| (*k, v.as_str())).collect();
        fill(template, &args, false, true)
    }

    /// A count's wording in `lang`, `{n}` filled in as [`I18n::format`] writes numbers: grouped and
    /// in the region's digits, as a left-to-right isolate ([`ltr`]) when the wording has a
    /// right-to-left letter. `one` and `other` are the English forms; they are also the key of the
    /// `@plural` row, and the fallback. The row's translation may be a selector message
    /// ([`select`]) that chooses its words by the number, with `$n` the count.
    pub fn trn(&self, lang: Lang, n: u64, one: &str, other: &str) -> String {
        let format = self.format();
        let shown = format.integer(n);
        self.plural(
            lang,
            &Tally { arg: Arg::Count(n), operands: Some(PluralOperands::from(n)), english_one: n == 1, shown: &shown, plain: false },
            one,
            other,
        )
    }

    /// [`I18n::trn`] with `{n}` in `0`–`9` without grouping (`Copy 1234`) and no isolate marks
    /// ([`strip_isolates`]), for text that goes into documents, file names or anything read back
    /// later.
    pub fn trn_plain(&self, lang: Lang, n: u64, one: &str, other: &str) -> String {
        let shown = n.to_string();
        let count = Tally { arg: Arg::Count(n), operands: Some(PluralOperands::from(n)), english_one: n == 1, shown: &shown, plain: true };
        strip_isolates(&self.plural(lang, &count, one, other))
    }

    /// [`I18n::trn`] for a count with `decimals` digits after the decimal separator (`1.5 files`).
    /// The plural form follows the digits shown, so `1.0` takes English `other`; infinities and NaN
    /// (`∞`, `NaN`) take `other` too.
    pub fn trn_decimal(&self, lang: Lang, n: f64, decimals: usize, one: &str, other: &str) -> String {
        // An `f64` holds no more digits than this; a count of more is no count of anything.
        let decimals = decimals.min(select::MAX_DECIMALS);
        let format = self.format();
        let arg = Arg::Number { value: n, decimals };
        let Some(d) = format::to_decimal(n, decimals) else {
            let shown = format.number(n, decimals);
            return self.plural(lang, &Tally { arg, operands: None, english_one: false, shown: &shown, plain: false }, one, other);
        };
        let english_one = d.to_string() == "1";
        let shown = format.write(&d);
        self.plural(lang, &Tally { arg, operands: Some(PluralOperands::from(&d)), english_one, shown: &shown, plain: false }, one, other)
    }

    /// The wording of a count: the row of `@plural` for `one|other` along `lang`'s chain, else the English form.
    fn plural(&self, lang: Lang, count: &Tally<'_>, one: &str, other: &str) -> String {
        let key = format!("{one}|{other}");
        let english = if count.english_one { one } else { other };
        let filled = |text: &str| fmt(text, &[("n", &ltr(count.shown))]);
        if let Some(pseudo) = lang.pseudo() {
            return pseudo.show(&filled(english));
        }
        let chain = self.locale(lang).map_or(&[][..], |l| l.chain.as_slice());
        let text = chain.iter().find_map(|&i| {
            let locale = self.locales.get(i)?;
            let parsed = locale.parsed();
            if let Some(message) = parsed.messages.get("@plural").and_then(|m| m.get(&key)) {
                return self.render_message(locale, message, &[("n", count.arg)], count.plain);
            }
            let forms = parsed.rows.get("@plural")?.get(&key)?;
            let (rules, categories) = locale.plural.as_ref()?;
            let category = count.operands.map_or(PluralCategory::Other, |o| rules.category_for(o));
            forms.split('|').nth(plural_index(categories, category)).map(&filled)
        });
        text.unwrap_or_else(|| filled(english))
    }

    /// How counts, file sizes and measures write numbers: [`Region::system`]'s format with the
    /// locale's digits until [`I18n::set_format`], and again after [`I18n::reset_format`].
    pub fn format(&self) -> Arc<Format> {
        if let Some(f) = self.format.read().unwrap_or_else(PoisonError::into_inner).as_ref() {
            return Arc::clone(f);
        }
        let mut slot = self.format.write().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(slot.get_or_insert_with(|| Arc::new(Format::new(&Region::system(), Digits::Locale))))
    }

    /// Write numbers and dates in `region` with `digits`: the user's region setting, in one call
    /// so the two cannot differ.
    pub fn set_region(&self, region: &Region, digits: Digits) {
        self.set_format(Format::new(region, digits));
        #[cfg(feature = "dates")]
        self.set_dates(DateFormat::new(region).with_digits(digits));
    }

    /// Write numbers as `format` does from now on: the user's region setting, or Latin digits.
    pub fn set_format(&self, format: Format) {
        *self.format.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(format));
    }

    /// Write numbers as the system region does again, undoing [`I18n::set_format`].
    pub fn reset_format(&self) {
        *self.format.write().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The languages to offer: English first, then the offered locales by code. Never the
    /// pseudo locale.
    pub fn languages(&self) -> Vec<Lang> {
        let mut embedded: Vec<usize> = (RESERVED..self.locales.len()).filter(|&i| self.locales.get(i).is_some_and(|l| l.offered)).collect();
        embedded.sort_by_key(|&i| self.locales.get(i).map(|l| l.code.as_str()));
        std::iter::once(Lang::EN).chain(embedded.into_iter().map(Lang)).collect()
    }

    /// The language's name in itself, for a language picker: its `@id language.name` row (the
    /// app's catalog over the shared one), or the code when there is none. Doesn't parse the
    /// locale.
    pub fn name(&self, lang: Lang) -> &str {
        if lang == Lang::EN {
            return "English";
        }
        self.locale(lang).and_then(Locale::language_name).unwrap_or_else(|| self.code(lang))
    }

    /// Whether the language is written right to left ([`direction`]). Putting text into display
    /// order is the app's job.
    pub fn rtl(&self, lang: Lang) -> bool {
        direction(self.code(lang)) == Direction::Rtl
    }

    /// The language for a system locale tag (`fr_CA.UTF-8`, `zh-Hant-MO`); `C` and `POSIX` are
    /// English. `None` when no embedded language fits.
    pub fn match_tag(&self, tag: &str) -> Option<Lang> {
        let candidates = candidates(tag);
        if matches!(candidates.first().map(String::as_str), Some("c" | "posix")) {
            return Some(Lang::EN);
        }
        candidates.iter().filter(|c| *c != "pseudo" && *c != "pseudo-long").find_map(|c| self.from_code(c))
    }

    /// The first of `tags` (most preferred first, at most [`limits::MAX_PREFERRED`] of them) that [`I18n::match_tag`] knows;
    /// English if none.
    pub fn match_tags<'t>(&self, tags: impl IntoIterator<Item = &'t str>) -> Lang {
        tags.into_iter().take(limits::MAX_PREFERRED).find_map(|t| self.match_tag(t)).unwrap_or(Lang::EN)
    }

    /// The language the system asks for (`LANG` and friends, the macOS and Windows preferred
    /// languages, the browser's on the web); English if none fits. Read once, then cached.
    pub fn system_lang(&self) -> Lang {
        *self.system.get_or_init(|| {
            // sys-locale drops glibc's script modifier (`sr_RS@latin` → `sr-RS`), so read its variables raw.
            #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
            let tags = posix_env_tags(|k| std::env::var(k).ok());
            #[cfg(not(all(unix, not(any(target_vendor = "apple", target_os = "android")))))]
            let tags: Vec<String> = sys_locale::get_locales().collect();
            self.match_tags(tags.iter().map(String::as_str))
        })
    }

    /// Every source text looked up in the pseudo locales so far, for an audit to check against a
    /// complete catalog. Counts, ordinals and typed messages aren't recorded.
    pub fn looked_up(&self) -> BTreeSet<String> {
        self.pseudo.iter().flat_map(|cache| cache.lock().unwrap_or_else(PoisonError::into_inner).keys().cloned().collect::<Vec<_>>()).collect()
    }

    /// `source` marked for a pseudo locale, made once per string.
    fn mark(&self, pseudo: Pseudo, source: &str) -> &'static str {
        let [marked, long] = &self.pseudo;
        let cache = match pseudo {
            Pseudo::Marked => marked,
            Pseudo::Long => long,
        };
        let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.entry(source.to_owned()).or_insert_with(|| Box::leak(pseudo.show(source).into_boxed_str()))
    }

    fn locale(&self, lang: Lang) -> Option<&Locale> {
        self.locales.get(lang.0)
    }

    /// [`I18n::find`], except that a row may be a selector message too, and the locale that holds it is returned.
    fn find_row<'a>(&'a self, lang: Lang, keys: &[(&str, &str)]) -> Option<(&'a Locale, Row<'a>)> {
        let chain = self.locale(lang).map(|l| l.chain.as_slice())?;
        chain.iter().find_map(|&i| {
            let locale = self.locales.get(i)?;
            let parsed = locale.parsed();
            keys.iter().find_map(|(context, source)| {
                if let Some(message) = parsed.messages.get(*context).and_then(|m| m.get(*source)) {
                    return Some((locale, Row::Message(message)));
                }
                parsed.rows.get(*context)?.get(*source).map(|text| (locale, Row::Text(text.as_str())))
            })
        })
    }

    /// Along `lang`'s chain, locale by locale, the first of `keys` (context, source text) found.
    fn find(&self, lang: Lang, keys: &[(&str, &str)]) -> Option<&str> {
        let chain = self.locale(lang).map(|l| l.chain.as_slice())?;
        chain.iter().find_map(|&i| {
            let rows = &self.locales.get(i)?.parsed().rows;
            keys.iter().find_map(|(context, source)| rows.get(*context)?.get(*source).map(String::as_str))
        })
    }
}

/// Fill `{name}` placeholders from `args` in one pass. When the template or an inserted value
/// has a right-to-left letter (Hebrew, Arabic and the like), or a value has a bidi control
/// (an embedding, override, isolate or mark), each value goes in as a first-strong isolate
/// (FSI…PDI), so its direction can't reorder the sentence around it: a Latin file name in an
/// Arabic message stays where the translator put it, and an override in a file name ends with
/// the name. Embeddings, overrides and isolates a value opens are closed inside its isolate. A
/// value that already is one isolate keeps it; pass numbers, paths and codes through [`ltr`].
/// Other text gets no marks, and a value's own isolate is taken off. Unknown placeholders stay as written,
/// and inserted values are never read as templates, so a file name containing `{n}` stays intact.
pub fn fmt(template: &str, args: &[(&str, &str)]) -> String {
    fill(template, args, true, false)
}

/// [`fmt`] without isolates, for text that goes where the marks would get in the way: file
/// names, logs, terminals, text compared or parsed later. Every isolate mark is taken off, in
/// the template and in the values.
pub fn fmt_plain(template: &str, args: &[(&str, &str)]) -> String {
    strip_isolates(&fill(template, args, false, false))
}

/// The one filler behind [`fmt`], [`fmt_plain`] and message translation. With `escapes`, `{{` and
/// `}}` are a literal `{` and `}`, as in a message template; without, braces are only placeholders.
fn fill(template: &str, args: &[(&str, &str)], isolated: bool, escapes: bool) -> String {
    let pieces = split(template, escapes, false, &|name| args.iter().find(|(k, _)| *k == name).map(|(_, value)| Cow::Borrowed(*value)));
    assemble(pieces, isolated, template.len())
}

/// `template` as pieces: (text, whether it is an inserted value). A placeholder whose `value` is `None` stays as written. With
/// `typed`, a placeholder is its name up to the first white space (`{n :number}` is `n`).
fn split<'a>(template: &'a str, escapes: bool, typed: bool, value: &dyn Fn(&str) -> Option<Cow<'a, str>>) -> Vec<(Cow<'a, str>, bool)> {
    let mut pieces: Vec<(Cow<'a, str>, bool)> = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find(|c: char| c == '{' || (escapes && c == '}')) {
        let (before, tail) = rest.split_at_checked(open).unwrap_or((rest, ""));
        pieces.push((Cow::Borrowed(before), false));
        let after_open = tail.get(1..).unwrap_or("");
        if tail.starts_with('}') {
            pieces.push((Cow::Borrowed("}"), false));
            rest = after_open.strip_prefix('}').unwrap_or(after_open);
            continue;
        }
        if escapes && let Some(escaped) = after_open.strip_prefix('{') {
            pieces.push((Cow::Borrowed("{"), false));
            rest = escaped;
            continue;
        }
        let Some((inside, after_close)) = after_open.split_once('}') else {
            pieces.push((Cow::Borrowed("{"), false));
            rest = after_open;
            break;
        };
        let name = if typed { inside.split_whitespace().next().unwrap_or(inside) } else { inside };
        match value(name) {
            Some(v) => pieces.push((v, true)),
            None => pieces.extend([(Cow::Borrowed("{"), false), (Cow::Borrowed(inside), false), (Cow::Borrowed("}"), false)]),
        }
        rest = after_close;
    }
    pieces.push((Cow::Borrowed(rest), false));
    pieces
}

/// The pieces of [`split`] joined, with each value isolated when `isolated` and the sentence or a value needs it (see [`fmt`]).
fn assemble(pieces: Vec<(Cow<'_, str>, bool)>, isolated: bool, capacity: usize) -> String {
    let isolated = isolated && pieces.iter().any(|(text, value)| has_rtl(text) || (*value && has_bidi_control(text)));
    let mut out = String::with_capacity(capacity);
    for (text, value) in pieces {
        match (value, isolated) {
            (false, _) => out.push_str(&text),
            (true, false) => out.push_str(unwrap_isolate(&text)),
            (true, true) if text.is_empty() => {}
            // Rebuilt rather than copied, so what it opens inside is closed too.
            (true, true) if is_one_isolate(&text) => {
                let initiator = text.chars().next().unwrap_or(FSI);
                out.push_str(&wrap(initiator, unwrap_isolate(&text)));
            }
            (true, true) => out.push_str(&isolate(&text)),
        }
    }
    out
}

/// The forms an `@plural` row of `locale`'s catalog lists, the `forms` of [`catalog::parse`]: one
/// per category of `locale`'s CLDR plural rules that whole numbers 0 to 1000 reach (2 for `de`, 3
/// for `ru`), or 1 for a language CLDR has no plural rules for. [`I18n`] checks rows with the same
/// count.
pub fn plural_forms(locale: &str) -> usize {
    plural_rules(&locale.to_ascii_lowercase()).map_or(1, |(_, c)| c.len())
}

#[cfg(test)]
mod message_tests;
#[cfg(test)]
mod tests;
