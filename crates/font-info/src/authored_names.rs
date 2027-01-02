//! Authored OpenType names. This is independent of reading names from existing fonts.
//! Tags are canonicalized using ICU locale syntax. Well-formed unregistered subtags are accepted.
//! Private-use extensions on an identified language are accepted. Standalone private-use tags
//! and the unidentified language `und` are refused.
//! <https://learn.microsoft.com/en-us/typography/opentype/spec/name>

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use icu_locale_core::{LanguageIdentifier, Locale};

use crate::windows_lcid::{MAIN_REGION, OTHER_SUBTAG, SCRIPT, UNLISTED_REGION, WINDOWS_LCID};

const US_ENGLISH: u16 = 0x0409;

/// Fields that can have an independently translated value.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u16)]
pub enum NameField {
    Copyright = 0,
    Family = 1,
    Subfamily = 2,
    FullName = 4,
    Trademark = 7,
    Manufacturer = 8,
    Designer = 9,
    Description = 10,
    VendorUrl = 11,
    DesignerUrl = 12,
    License = 13,
    LicenseUrl = 14,
    TypographicFamily = 16,
    TypographicSubfamily = 17,
}

/// A default English record, including font-specific axis and instance names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefaultName {
    pub name_id: u16,
    pub text: String,
}

/// A default record's platform and Unicode encoding. Windows records carry US English;
/// the Unicode platform record carries language ID zero.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DefaultNameEncoding {
    WindowsBmp,
    WindowsFull,
    UnicodeFull,
}

impl DefaultNameEncoding {
    fn key(self, name: u16) -> RecordKey {
        match self {
            Self::WindowsBmp => (3, 1, US_ENGLISH, name),
            Self::WindowsFull => (3, 10, US_ENGLISH, name),
            Self::UnicodeFull => (0, 4, 0, name),
        }
    }

    fn for_windows(text: &str) -> Self {
        if supplementary(text) { Self::WindowsFull } else { Self::WindowsBmp }
    }
}

fn supplementary(text: &str) -> bool {
    text.chars().any(|ch| ch > '\u{ffff}')
}

/// An explicitly encoded default name. Callers can retain a Unicode-platform copy of a
/// name alongside its Windows record, as well as font-specific default name IDs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefaultNameRecord {
    pub encoding: DefaultNameEncoding,
    pub name_id: u16,
    pub text: String,
}

/// Platform, encoding, language and name ID, in OpenType record order.
type RecordKey = (u16, u16, u16, u16);

/// A translation of one supported field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalizedName {
    pub language: String,
    pub field: NameField,
    pub text: String,
}

/// An authored name cannot be represented unambiguously.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NameError {
    MissingDefault,
    InvalidLanguage(String),
    DuplicateName,
    RequiresFullUnicode,
    TableTooLarge,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingDefault => f.write_str("At least one US English name is required"),
            Self::InvalidLanguage(tag) => write!(f, "Unknown or invalid language: {tag}"),
            Self::DuplicateName => f.write_str("The same language and name field occurs twice"),
            Self::RequiresFullUnicode => f.write_str("This name requires the full Unicode encoding"),
            Self::TableTooLarge => f.write_str("The naming table exceeds OpenType's field sizes"),
        }
    }
}

impl std::error::Error for NameError {}

/// Canonical spelling of an ICU locale tag with an identified language.
pub fn canonical_language(tag: &str) -> Result<String, NameError> {
    let locale = Locale::try_from_str(tag).map_err(|_| NameError::InvalidLanguage(tag.to_owned()))?;
    if locale.id.language == Locale::UNKNOWN.id.language {
        return Err(NameError::InvalidLanguage(tag.to_owned()));
    }
    Ok(locale.to_string())
}

/// The numeric Windows ID of `tag` itself, or `None` for an invalid tag and for one without an ID that
/// names a region, such as `ja`. [`record_language_ids`] gives the IDs that a naming table has.
pub fn windows_language_id(tag: &str) -> Option<u16> {
    windows_id(&canonical_language(tag).ok()?)
}

/// The canonical tag of the language with this numeric Windows ID, or `None` for an ID without a
/// published tag. [`windows_language_id`] gives the ID back.
pub fn windows_language(id: u16) -> Option<&'static str> {
    WINDOWS_LCID.iter().find_map(|&(known, tag)| (known == id).then_some(tag))
}

/// The language subtag that the published tags have for the language of `subtag`, which can be in any
/// case: `nb` for `no`, `ku` for `ckb` (Central Kurdish), `quz` for `qu` and `fil` for `tl`. Every
/// other subtag is returned as it is.
pub fn published_language(subtag: &str) -> &str {
    OTHER_SUBTAG.iter().find(|(other, _)| subtag.eq_ignore_ascii_case(other)).map_or(subtag, |&(_, published)| published)
}

/// The published tag of the numeric Windows ID under which the writers store the only name of a field
/// when it is tagged `tag`: `es-ES` for `es`, `zh-TW` for `zh-Hant`, and `sr-Cyrl-RS` for `sr-RS`.
/// `None` for an invalid tag and for one that stays a language tag, as [`record_language_ids`]
/// describes.
pub fn record_language(tag: &str) -> Option<&'static str> {
    let name = (canonical_language(tag).ok()?, NameField::Family as u16);
    record_ids(std::iter::once(&name)).get(&name).and_then(|&id| windows_language(id))
}

/// The numeric Windows ID of each name's record in the tables that [`write_name_table`] and
/// [`write_name_records`] encode, or `None` for a name whose record has a language tag and for a
/// name with an invalid tag.
///
/// Programs that do not read language tags look a name up by the ID of a language in a region. A
/// tag without a region therefore takes the ID of the language's main region: `ja` takes that of
/// `ja-JP`, and `zh-Hant` that of `zh-TW`. A tag that leaves out or adds a script takes the ID of
/// the published tag, as `sr-RS` takes that of `sr-Cyrl-RS`. So does a tag with another language
/// subtag than the published one ([`published_language`]), as `no` takes that of `nb-NO`. `en` keeps
/// its tag, because the default names are in US English. `ku` keeps its tag too: without a region it
/// is in Latin script, and the one ID of Kurdish is for Arabic script.
///
/// Only one name of a field can have a given ID. The name whose tag it is published for comes first,
/// then a tag that names the region, then one that names the script, then the others in the order of
/// their tags. A name whose regional ID is taken keeps the ID of its own tag, as `zh` does beside
/// `zh-Hans`, or its language tag, as `fr` does beside `fr-FR`. The order of `localized` has no
/// effect. Names that the writers refuse as duplicates have the same ID.
pub fn record_language_ids(localized: &[LocalizedName]) -> Vec<Option<u16>> {
    let names: Vec<_> = localized.iter().map(|row| Some((canonical_language(&row.language).ok()?, row.field as u16))).collect();
    let ids = record_ids(names.iter().flatten());
    names.iter().map(|name| ids.get(name.as_ref()?).copied()).collect()
}

/// Encode the complete Windows Unicode naming table. Keep the supplied English
/// names, with full Unicode records for names containing supplementary characters.
/// English translations may be supplied in the default list; conflicting records return an error.
/// [`record_language_ids`] tells which localized names have a numeric language ID.
pub fn write_name_table(defaults: &[DefaultName], localized: &[LocalizedName]) -> Result<Vec<u8>, NameError> {
    let mut names = BTreeSet::new();
    if defaults.iter().any(|row| !names.insert(row.name_id)) {
        return Err(NameError::DuplicateName);
    }
    write_records(defaults.iter().map(|row| (DefaultNameEncoding::for_windows(&row.text), row.name_id, row.text.as_str())), localized)
}

/// Encode explicit default records alongside localized names. Retain the selected platform and
/// encoding for each default, including Unicode-platform copies. Sort by the complete record key
/// and use version 1 only if translations require language-tag records.
pub fn write_name_records(defaults: &[DefaultNameRecord], localized: &[LocalizedName]) -> Result<Vec<u8>, NameError> {
    write_records(defaults.iter().map(|row| (row.encoding, row.name_id, row.text.as_str())), localized)
}

fn write_records<'a>(
    defaults: impl IntoIterator<Item = (DefaultNameEncoding, u16, &'a str)>,
    localized: &'a [LocalizedName],
) -> Result<Vec<u8>, NameError> {
    let mut records = BTreeMap::new();
    let mut names = BTreeSet::new();
    for (encoding, name, text) in defaults {
        if encoding == DefaultNameEncoding::WindowsBmp && supplementary(text) {
            return Err(NameError::RequiresFullUnicode);
        }
        let key = encoding.key(name);
        if key.2 == US_ENGLISH {
            names.insert((US_ENGLISH, name));
        }
        if records.insert(key, text).is_some() {
            return Err(NameError::DuplicateName);
        }
    }
    if names.is_empty() {
        return Err(NameError::MissingDefault);
    }

    let mut translated = BTreeMap::new();
    for row in localized {
        let name = (canonical_language(&row.language)?, row.field as u16);
        if translated.insert(name, row.text.as_str()).is_some() {
            return Err(NameError::DuplicateName);
        }
    }

    let ids = record_ids(translated.keys());
    let tags = translated.keys().filter(|name| !ids.contains_key(name)).map(|(tag, _)| tag.as_str()).collect::<BTreeSet<_>>();
    let tag_ids = tags
        .iter()
        .enumerate()
        .map(|(index, &tag)| {
            let id = narrow(index)?.checked_add(0x8000).ok_or(NameError::TableTooLarge)?;
            Ok((tag, id))
        })
        .collect::<Result<BTreeMap<_, _>, NameError>>()?;

    for (name, text) in &translated {
        let (tag, field) = name;
        let id = ids.get(name).or_else(|| tag_ids.get(tag.as_str())).copied().ok_or_else(|| NameError::InvalidLanguage(tag.clone()))?;
        if !names.insert((id, *field)) {
            return Err(NameError::DuplicateName);
        }
        let (platform, encoding, _, name) = DefaultNameEncoding::for_windows(text).key(*field);
        let _ = records.insert((platform, encoding, id, name), *text);
    }

    encode_table(&records, &tags)
}

/// The numeric IDs of the names that have one, by the rules that [`record_language_ids`] describes. A
/// name is a canonical tag and a field.
fn record_ids<'a>(names: impl Iterator<Item = &'a (String, u16)>) -> BTreeMap<&'a (String, u16), u16> {
    let mut rows: Vec<_> = names
        .map(|name| {
            let own = windows_id(&name.0);
            let parts = language_script_region(&name.0);
            // The ID of US English is that of the default names.
            let regional = parts.as_ref().and_then(regional_id).filter(|&id| id != US_ENGLISH && own != Some(id));
            let priority = match parts {
                _ if regional.is_none() => 0,
                Some(parts) if parts.region.is_some() => 1,
                Some(parts) if parts.script.is_some() => 2,
                _ => 3,
            };
            (priority, name, regional, own)
        })
        .collect();
    rows.sort_unstable();

    let mut taken = BTreeSet::new();
    let mut ids = BTreeMap::new();
    for (_, name, regional, own) in rows {
        let free = regional.filter(|&id| !taken.contains(&(id, name.1)));
        if let Some(id) = free.or(own) {
            taken.insert((id, name.1));
            ids.insert(name, id);
        }
    }
    ids
}

fn windows_id(tag: &str) -> Option<u16> {
    WINDOWS_LCID.iter().find_map(|&(id, language)| (tag == language).then_some(id))
}

/// The ID of the language, script and region that a tag names. When several regions fit, it is that of
/// the first one in [`MAIN_REGION`], or `None`.
fn regional_id(named: &LanguageIdentifier) -> Option<u16> {
    // Kurdish without a script or a region is in Latin script, and the one published region is in Arabic script.
    if named.language.as_str() == "ku" && named.script.is_none() && named.region.is_none() {
        return None;
    }
    let language = published_language(named.language.as_str());
    let fits = |tag: &str| {
        let Some(listed) = language_script_region(tag) else { return false };
        let script = listed.script.as_ref().map_or_else(|| unnamed_script(tag, language), |script| script.as_str());
        listed.language.as_str() == language
            && named.script.is_none_or(|named| named.as_str() == script)
            && listed.region.is_some()
            && (named.region.is_none() || named.region == listed.region)
    };
    let fitting: Vec<_> = WINDOWS_LCID.iter().chain(UNLISTED_REGION).filter(|(_, tag)| tag.starts_with(language) && fits(tag)).collect();
    let main = MAIN_REGION.iter().find_map(|main| fitting.iter().find(|(_, tag)| tag == main));
    main.or_else(|| fitting.first().filter(|_| fitting.len() == 1)).map(|&&(id, _)| id)
}

/// The script of a published tag that names none.
fn unnamed_script(tag: &str, language: &str) -> &'static str {
    SCRIPT.iter().find(|(_, tags)| tags.contains(&tag) || tags.contains(&language)).map_or("Latn", |&(script, _)| script)
}

/// The parts of a tag that has no variant and no extension.
fn language_script_region(tag: &str) -> Option<LanguageIdentifier> {
    LanguageIdentifier::try_from_str(tag).ok().filter(|parts| parts.variants.is_empty())
}

fn narrow(value: usize) -> Result<u16, NameError> {
    u16::try_from(value).map_err(|_| NameError::TableTooLarge)
}

fn append_string(storage: &mut Vec<u8>, value: &str) -> Result<(u16, u16), NameError> {
    let offset = narrow(storage.len())?;
    let byte_len = value.encode_utf16().count().checked_mul(2).ok_or(NameError::TableTooLarge)?;
    let length = narrow(byte_len)?;
    for code in value.encode_utf16() {
        storage.extend_from_slice(&code.to_be_bytes());
    }
    Ok((length, offset))
}

fn append_words(output: &mut Vec<u8>, words: &[u16]) {
    for word in words {
        output.extend_from_slice(&word.to_be_bytes());
    }
}

fn encode_table(records: &BTreeMap<RecordKey, &str>, tags: &BTreeSet<&str>) -> Result<Vec<u8>, NameError> {
    let record_count = narrow(records.len())?;
    let tag_count = narrow(tags.len())?;
    let version = u16::from(tag_count != 0);
    let header_len = 6 + usize::from(record_count) * 12 + if version == 1 { 2 + usize::from(tag_count) * 4 } else { 0 };
    let mut output = Vec::with_capacity(header_len);
    append_words(&mut output, &[version, record_count, narrow(header_len)?]);

    let mut storage = Vec::new();
    for (&(platform, encoding, language, name), text) in records {
        let (length, offset) = append_string(&mut storage, text)?;
        append_words(&mut output, &[platform, encoding, language, name, length, offset]);
    }
    if version == 1 {
        append_words(&mut output, &[tag_count]);
        for tag in tags {
            let (length, offset) = append_string(&mut storage, tag)?;
            append_words(&mut output, &[length, offset]);
        }
    }
    output.extend_from_slice(&storage);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use skrifa::raw::{FontData, FontRead, tables::name::Name};

    fn english() -> [DefaultName; 1] {
        [DefaultName { name_id: 1, text: "A".into() }]
    }

    fn translation(tag: &str) -> LocalizedName {
        LocalizedName { language: tag.into(), field: NameField::Family, text: "B".into() }
    }

    #[test]
    fn windows_language_record() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = write_name_table(&english(), &[translation("FR-fr")])?;
        assert_eq!(bytes, [0, 0, 0, 2, 0, 30, 0, 3, 0, 1, 4, 9, 0, 1, 0, 2, 0, 0, 0, 3, 0, 1, 4, 12, 0, 1, 0, 2, 0, 2, 0, 65, 0, 66,]);
        let name = Name::read(FontData::new(&bytes))?;
        let strings =
            name.name_record().iter().map(|record| record.string(name.string_data()).map(|text| text.to_string())).collect::<Result<Vec<_>, _>>()?;
        assert_eq!(strings, ["A", "B"]);
        Ok(())
    }

    #[test]
    fn language_tag_record() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = write_name_table(&english(), &[translation("EO")])?;
        assert_eq!(
            bytes,
            [
                0, 1, 0, 2, 0, 36, 0, 3, 0, 1, 4, 9, 0, 1, 0, 2, 0, 0, 0, 3, 0, 1, 128, 0, 0, 1, 0, 2, 0, 2, 0, 1, 0, 4, 0, 4, 0, 65, 0, 66, 0, 101,
                0, 111,
            ]
        );
        let name = Name::read(FontData::new(&bytes))?;
        let records = name.name_record();
        assert_eq!(records[1].language_id(), 0x8000);
        assert_eq!(records[1].string(name.string_data())?.to_string(), "B");
        let tags = name.lang_tag_record().ok_or("missing language-tag records")?;
        assert_eq!(tags[0].lang_tag(name.string_data())?.to_string(), "eo");
        Ok(())
    }

    #[test]
    fn explicit_bmp_defaults_preserve_the_convenience_output() -> Result<(), NameError> {
        let defaults = [DefaultNameRecord { encoding: DefaultNameEncoding::WindowsBmp, name_id: 1, text: "A".into() }];
        for tags in [vec![], vec![translation("fr-FR")], vec![translation("eo")]] {
            assert_eq!(write_name_records(&defaults, &tags)?, write_name_table(&english(), &tags)?);
        }
        Ok(())
    }

    #[test]
    fn supplementary_names_roundtrip_with_explicit_default_encodings() -> Result<(), Box<dyn std::error::Error>> {
        let text = "A𐐀";
        let localized_text = "B𐐨";
        let defaults = [
            DefaultNameRecord { encoding: DefaultNameEncoding::WindowsBmp, name_id: 1, text: "A".into() },
            DefaultNameRecord { encoding: DefaultNameEncoding::WindowsFull, name_id: 10, text: text.into() },
            DefaultNameRecord { encoding: DefaultNameEncoding::UnicodeFull, name_id: 10, text: text.into() },
        ];
        let localized = [LocalizedName { language: "eo".into(), field: NameField::Family, text: localized_text.into() }];
        let bytes = write_name_records(&defaults, &localized)?;
        let name = Name::read(FontData::new(&bytes))?;
        let records = name
            .name_record()
            .iter()
            .map(|record| Ok((record.platform_id(), record.encoding_id(), record.language_id(), record.string(name.string_data())?.to_string())))
            .collect::<Result<Vec<_>, skrifa::raw::ReadError>>()?;
        assert_eq!(
            records,
            [
                (0, 4, 0, text.to_owned()),
                (3, 1, US_ENGLISH, "A".to_owned()),
                (3, 10, US_ENGLISH, text.to_owned()),
                (3, 10, 0x8000, localized_text.to_owned()),
            ]
        );
        let tags = name.lang_tag_record().ok_or("missing language-tag record")?;
        assert_eq!(tags[0].lang_tag(name.string_data())?.to_string(), "eo");
        Ok(())
    }

    #[test]
    fn alias_collision_does_not_depend_on_encoding() {
        let defaults = [DefaultName { name_id: 1, text: "A".into() }, DefaultName { name_id: 1, text: "B𐐨".into() }];
        assert_eq!(write_name_table(&defaults, &[]), Err(NameError::DuplicateName));
        let other = LocalizedName { language: "ff-Latn-NG".into(), field: NameField::Family, text: "B𐐨".into() };
        assert_eq!(write_name_table(&english(), &[translation("ff-NG"), other]), Err(NameError::DuplicateName));
        let other = LocalizedName { language: "en-US".into(), field: NameField::Family, text: "B𐐨".into() };
        assert_eq!(write_name_table(&english(), &[other]), Err(NameError::DuplicateName));
    }

    #[test]
    fn published_windows_tags_use_their_numeric_records() -> Result<(), NameError> {
        for &(id, tag) in WINDOWS_LCID {
            assert_eq!(windows_id(&canonical_language(tag)?), Some(id), "{tag}");
        }
        assert_eq!(windows_id(&canonical_language("qps-ploc")?), Some(0x0501));
        assert_eq!(windows_id(&canonical_language("ff-NG")?), Some(0x0467));
        assert_eq!(windows_id(&canonical_language("ff-Latn-NG")?), Some(0x0467));
        assert_eq!(write_name_table(&english(), &[translation("ff-NG"), translation("ff-Latn-NG")]), Err(NameError::DuplicateName));
        Ok(())
    }

    #[test]
    fn windows_ids_and_tags_name_the_same_languages() {
        for (id, tag) in [(0x0455, "my-MM"), (0x0804, "zh-CN"), (0x040d, "he-IL"), (0x0843, "uz-Cyrl-UZ")] {
            assert_eq!(windows_language(id), Some(tag));
            assert_eq!(windows_language_id(tag), Some(id));
        }
        for &(id, _) in WINDOWS_LCID {
            assert_eq!(windows_language(id).and_then(windows_language_id), Some(id), "{id:#06x}");
        }
        assert_eq!(windows_language_id("FR-fr"), Some(0x040c));
        assert_eq!(windows_language(0x8000), None);
        assert_eq!(windows_language_id("eo"), None);
        assert_eq!(windows_language_id("not a language"), None);
    }

    /// The localized records of a written table: the numeric language ID or the language tag, the name ID and the text.
    fn localized_records(localized: &[LocalizedName]) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let bytes = write_name_table(&english(), localized)?;
        let name = Name::read(FontData::new(&bytes))?;
        let tags = name.lang_tag_record().unwrap_or_default();
        let mut records = Vec::new();
        for record in name.name_record().iter().filter(|record| record.language_id() != US_ENGLISH) {
            let language = match record.language_id().checked_sub(0x8000) {
                Some(index) => tags[usize::from(index)].lang_tag(name.string_data())?.to_string(),
                None => format!("{:#06x}", record.language_id()),
            };
            records.push(format!("{language} {} {}", record.name_id().to_u16(), record.string(name.string_data())?));
        }
        Ok(records)
    }

    #[test]
    fn a_tag_without_a_region_is_stored_under_the_id_of_the_main_region() -> Result<(), Box<dyn std::error::Error>> {
        for (tag, id) in [
            ("ja", 0x0411_u16),
            ("ko", 0x0412),
            ("yi", 0x043d),
            // IDs are published for several regions of these languages.
            ("de", 0x0407),
            ("fr", 0x040c),
            ("sv", 0x041d),
            ("es", 0x0c0a),
            ("ar", 0x0401),
            ("zh-Hans", 0x0804),
            // These tags also have an ID without a region.
            ("zh-Hant", 0x0404),
            ("zh", 0x0804),
            ("nb", 0x0414),
            ("sr", 0x281a),
            ("sr-Latn", 0x241a),
            ("bs-Cyrl", 0x201a),
            ("az-Cyrl", 0x082c),
            ("mn-Mong", 0x0850),
            // The published tags have another language subtag: `nb`, `ku`, `quz` and `fil`.
            ("no", 0x0414),
            ("ckb", 0x0492),
            ("qu-BO", 0x046b),
            ("tl", 0x0464),
            // These leave out or add the script of the published tag.
            ("ku-Arab", 0x0492),
            ("ku-IQ", 0x0492),
            ("az", 0x042c),
            ("sr-RS", 0x281a),
            ("sr-BA", 0x1c1a),
            ("sr-CS", 0x0c1a),
            ("sr-ME", 0x2c1a),
            ("pa-PK", 0x0846),
            ("ja-Jpan-JP", 0x0411),
            ("ru-Cyrl", 0x0419),
            ("de-Latn-AT", 0x0c07),
            ("zh-Hant-TW", 0x0404),
            ("zh-hans-cn", 0x0804),
            ("mn-CN", 0x0850),
            // The one ID of Kashmiri in Arabic script has no region.
            ("ks", 0x0460),
            ("ks-Arab-IN", 0x0460),
        ] {
            let names = [translation(tag)];
            assert_eq!(record_language_ids(&names), [Some(id)], "{tag}");
            assert_eq!(localized_records(&names)?, [format!("{id:#06x} 1 B")], "{tag}");
        }
        Ok(())
    }

    #[test]
    fn a_tag_that_no_published_id_fits_keeps_its_language_tag() -> Result<(), Box<dyn std::error::Error>> {
        // The ID of US English is that of the default names. Two scripts are published for `tzm-MA`, and only Arabic script
        // for Kurdish, which is in Latin script without a region.
        for tag in
            ["en", "en-Latn-US", "eo", "de-BE", "de-1996", "fr-x-proof", "ca-valencia", "ja-Latn", "zh-Hans-TW", "tzm-MA", "ku", "ku-Latn", "ku-TR"]
        {
            let names = [translation(tag)];
            assert_eq!(record_language_ids(&names), [None], "{tag}");
            assert_eq!(localized_records(&names)?, [format!("{tag} 1 B")], "{tag}");
        }
        assert_eq!(record_language_ids(&[translation("und"), translation("ja")]), [None, Some(0x0411)]);
        Ok(())
    }

    #[test]
    fn one_name_of_a_field_takes_the_id_of_the_main_region() -> Result<(), Box<dyn std::error::Error>> {
        let named = |tag: &str| LocalizedName { text: tag.into(), ..translation(tag) };
        for (tags, ids, records) in [
            (["fr", "fr-FR"], [None, Some(0x040c_u16)], ["0x040c 1 fr-FR", "fr 1 fr"]),
            (["zh-Hant", "zh-TW"], [Some(0x7c04), Some(0x0404)], ["0x0404 1 zh-TW", "0x7c04 1 zh-Hant"]),
            (["zh-Hant", "zh-Hant-TW"], [Some(0x7c04), Some(0x0404)], ["0x0404 1 zh-Hant-TW", "0x7c04 1 zh-Hant"]),
            (["zh-Hant-TW", "zh-TW"], [None, Some(0x0404)], ["0x0404 1 zh-TW", "zh-Hant-TW 1 zh-Hant-TW"]),
            (["zh-Hans", "zh-Hans-CN"], [None, Some(0x0804)], ["0x0804 1 zh-Hans-CN", "zh-Hans 1 zh-Hans"]),
            (["zh", "zh-Hans"], [Some(0x7804), Some(0x0804)], ["0x0804 1 zh-Hans", "0x7804 1 zh"]),
            (["nb", "no"], [Some(0x0414), None], ["0x0414 1 nb", "no 1 no"]),
            (["mn", "mn-Cyrl"], [None, Some(0x0450)], ["0x0450 1 mn-Cyrl", "mn 1 mn"]),
            (["pt", "pt-PT"], [Some(0x0416), Some(0x0816)], ["0x0416 1 pt", "0x0816 1 pt-PT"]),
        ] {
            let [first, second] = tags.map(named);
            assert_eq!(record_language_ids(&[first.clone(), second.clone()]), ids, "{tags:?}");
            assert_eq!(record_language_ids(&[second.clone(), first.clone()]), [ids[1], ids[0]], "{tags:?}");
            assert_eq!(localized_records(&[second, first])?, records, "{tags:?}");
        }

        let designer = LocalizedName { field: NameField::Designer, ..named("fr") };
        assert_eq!(localized_records(&[named("fr"), designer, named("fr-FR")])?, ["0x040c 1 fr-FR", "0x040c 9 fr", "fr 1 fr"]);
        Ok(())
    }

    #[test]
    fn the_tag_of_a_stored_name_is_that_of_its_numeric_id() {
        for (tag, published) in [
            ("es", "es-ES"),
            ("ES", "es-ES"),
            ("es-MX", "es-MX"),
            ("no", "nb-NO"),
            ("sr-RS", "sr-Cyrl-RS"),
            ("sr-Latn", "sr-Latn-RS"),
            ("zh-Hant", "zh-TW"),
            ("ckb", "ku-Arab-IQ"),
            // The one ID of Kashmiri in Arabic script has no region, and two tags are published for that of `ff-Latn-NG`.
            ("ks", "ks-Arab"),
            ("ff-Latn-NG", "ff-NG"),
        ] {
            assert_eq!(record_language(tag), Some(published), "{tag}");
        }
        for tag in ["en", "ku", "eo", "de-BE", "fr-x-proof", "not a language"] {
            assert_eq!(record_language(tag), None, "{tag}");
        }
    }

    /// A language with several listed regions needs a row in `MAIN_REGION`, also when it has an ID without a region, as
    /// `sma` does. `ku` has no region in its own script.
    #[test]
    fn each_published_language_has_a_main_region() {
        let language = |tag: &'static str| tag.split('-').next();
        for &(_, listed) in WINDOWS_LCID {
            let Some(tag) = language(listed).filter(|tag| !matches!(*tag, "en" | "ku" | "qps")) else { continue };
            let id = record_language_ids(&[translation(tag)])[0];
            assert_eq!(id.and_then(windows_language).and_then(language), Some(tag), "{listed}");
            assert_eq!(language_script_region(tag).as_ref().and_then(regional_id), id, "{listed}");
        }
        for main in MAIN_REGION {
            assert!(WINDOWS_LCID.iter().chain(UNLISTED_REGION).any(|(_, listed)| listed == main), "{main} has no ID");
        }
    }

    #[test]
    fn registered_subtags_are_not_required() -> Result<(), NameError> {
        assert_eq!(canonical_language("ZZ-zz")?, "zz-ZZ");
        assert_eq!(canonical_language("en-x-Proof")?, "en-x-proof");
        assert!(matches!(canonical_language("x-proof"), Err(NameError::InvalidLanguage(_))));
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_or_unknown_names() {
        assert_eq!(write_name_table(&[], &[]), Err(NameError::MissingDefault));
        assert_eq!(write_name_table(&english(), &[translation("fr-FR"), translation("FR-fr")]), Err(NameError::DuplicateName));
        assert_eq!(write_name_table(&english(), &[translation("en-US")]), Err(NameError::DuplicateName));
        assert!(matches!(canonical_language("und"), Err(NameError::InvalidLanguage(_))));
        assert!(matches!(canonical_language("not a language"), Err(NameError::InvalidLanguage(_))));
    }
}
