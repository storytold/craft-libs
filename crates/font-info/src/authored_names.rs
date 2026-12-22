//! Authored OpenType names. This is independent of reading names from existing fonts.
//! Tags are canonicalized using ICU locale syntax. Well-formed unregistered subtags are accepted.
//! Private-use extensions on an identified language are accepted. Standalone private-use tags
//! and the unidentified language `und` are refused.
//! <https://learn.microsoft.com/en-us/typography/opentype/spec/name>

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use icu_locale_core::Locale;

use crate::windows_lcid::WINDOWS_LCID;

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
    TableTooLarge,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingDefault => f.write_str("At least one US English name is required"),
            Self::InvalidLanguage(tag) => write!(f, "Unknown or invalid language: {tag}"),
            Self::DuplicateName => f.write_str("The same language and name field occurs twice"),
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

/// Encode the complete Windows Unicode naming table. Keep the supplied English
/// names, sort records by language and name ID, and use version 1 only when a
/// translation requires a BCP 47 language-tag record. English translations may
/// be supplied in the default list; conflicting records return an error.
pub fn write_name_table(defaults: &[DefaultName], localized: &[LocalizedName]) -> Result<Vec<u8>, NameError> {
    if defaults.is_empty() {
        return Err(NameError::MissingDefault);
    }

    let mut translated = BTreeMap::new();
    let mut tags = BTreeSet::new();
    for row in localized {
        let tag = canonical_language(&row.language)?;
        if windows_id(&tag).is_none() {
            tags.insert(tag.clone());
        }
        if translated.insert((tag, row.field as u16), row.text.as_str()).is_some() {
            return Err(NameError::DuplicateName);
        }
    }

    let tag_ids = tags
        .iter()
        .enumerate()
        .map(|(index, tag)| {
            let id = narrow(index)?.checked_add(0x8000).ok_or(NameError::TableTooLarge)?;
            Ok((tag.as_str(), id))
        })
        .collect::<Result<BTreeMap<_, _>, NameError>>()?;

    let mut records = BTreeMap::new();
    for row in defaults {
        if records.insert((US_ENGLISH, row.name_id), row.text.as_str()).is_some() {
            return Err(NameError::DuplicateName);
        }
    }
    for ((tag, field), text) in &translated {
        let id = windows_id(tag).or_else(|| tag_ids.get(tag.as_str()).copied()).ok_or_else(|| NameError::InvalidLanguage(tag.clone()))?;
        if records.insert((id, *field), *text).is_some() {
            return Err(NameError::DuplicateName);
        }
    }

    encode_table(&records, &tags)
}

fn windows_id(tag: &str) -> Option<u16> {
    WINDOWS_LCID.iter().find_map(|&(id, language)| (tag == language).then_some(id))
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

fn encode_table(records: &BTreeMap<(u16, u16), &str>, tags: &BTreeSet<String>) -> Result<Vec<u8>, NameError> {
    let record_count = narrow(records.len())?;
    let tag_count = narrow(tags.len())?;
    let version = u16::from(tag_count != 0);
    let header_len = 6 + usize::from(record_count) * 12 + if version == 1 { 2 + usize::from(tag_count) * 4 } else { 0 };
    let mut output = Vec::with_capacity(header_len);
    append_words(&mut output, &[version, record_count, narrow(header_len)?]);

    let mut storage = Vec::new();
    for (&(language, name), text) in records {
        let (length, offset) = append_string(&mut storage, text)?;
        append_words(&mut output, &[3, 1, language, name, length, offset]);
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
