//! FilmCraft `.fcproj` JSON envelope, version detection, historical migrations, and project thumbnails.
//! Project and editor-view types are supplied by the caller.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
pub mod records;
pub mod thumbnail;

pub use thumbnail::{
    MAX_THUMBNAIL_BYTES, MAX_THUMBNAIL_SIDE, READ_LIMIT, THUMBNAIL_KEY, THUMBNAIL_SIDE, Thumbnail, ThumbnailError, ThumbnailFormat, ThumbnailImage,
    find_thumbnail, read_thumbnail, scan_thumbnail,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
/// The `format` tag written in every envelope.
pub const FORMAT_ID: &str = "filmcraft.project";

/// A migration upgrades a whole document from schema `n` to `n + 1`.
pub type Migration = fn(Value) -> Result<Value, String>;

/// `MIGRATIONS[i]` upgrades schema `i + 1` to `i + 2`. Append one function per schema bump; never
/// edit a shipped one.
pub const MIGRATIONS: &[Migration] = &[
    v1_to_v2, v2_to_v3, v3_to_v4, v4_to_v5, v5_to_v6, v6_to_v7, v7_to_v8, v8_to_v9, v9_to_v10, v10_to_v11, v11_to_v12, v12_to_v13, v13_to_v14,
    v14_to_v15, v15_to_v16, v16_to_v17, v17_to_v18, v18_to_v19, v19_to_v20, v20_to_v21, v21_to_v22, v22_to_v23,
];

/// The schema version this build writes (and the newest it reads).
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32 + 1;

/// Oldest schema this build can still upgrade.
pub const OLDEST_SCHEMA: u32 = 1;
/// The oldest version an envelope can be stamped with: a schema 1 file is the bare project, without one.
const OLDEST_ENVELOPE: u32 = 2;

/// Documents from this schema on have the current shape and only lack what was added since, so
/// they are read as they are.
const SAME_SHAPE_FROM: u32 = 22;

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("not a FilmCraft project: {0}")]
    NotAProject(String),
    #[error(
        "this project was saved by a newer version of FilmCraft (project schema v{found}); this build reads up to v{supported}. Update FilmCraft to open it."
    )]
    TooNew { found: u32, supported: u32 },
    #[error("project schema v{found} is too old for this build (oldest supported: v{oldest})")]
    TooOld { found: u32, oldest: u32 },
    #[error("upgrading project from schema v{from} to v{}: {msg}", from + 1)]
    Migration { from: u32, msg: String },
    #[error("project file is damaged: {0}")]
    Corrupt(String),
}

/// Serialized current-schema envelope.
#[derive(Serialize)]
pub struct EnvelopeOut<'a, P, V> {
    pub format: &'static str,
    pub schema_version: u32,
    pub generator: String,
    pub project: &'a P,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<&'a V>,
}

/// Serialized current-schema envelope with an optional thumbnail placed before `generator` and `project`.
#[derive(Serialize)]
struct EnvelopeWithThumbnail<'a, P, V> {
    format: &'static str,
    schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    thumbnail: Option<thumbnail::ThumbnailJson>,
    generator: String,
    project: &'a P,
    #[serde(skip_serializing_if = "Option::is_none")]
    view: Option<&'a V>,
}

/// Parsed envelope. View and thumbnail parsing remain optional to preserve forward compatibility;
/// through [`decode`], an unreadable or out-of-limits thumbnail (including out-of-range numbers
/// or deeply nested values) is dropped (`None`) rather than failing a load.
pub struct EnvelopeIn<P> {
    pub generator: Option<String>,
    pub project: P,
    pub view: Option<Value>,
    pub thumbnail: Option<Thumbnail>,
}

impl<'de, P: Deserialize<'de>> Deserialize<'de> for EnvelopeIn<P> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        enum Field {
            Generator,
            Project,
            View,
            Thumbnail,
            Unknown,
        }

        impl<'de> Deserialize<'de> for Field {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct FieldVisitor;
                impl serde::de::Visitor<'_> for FieldVisitor {
                    type Value = Field;
                    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                        f.write_str("an envelope field name")
                    }
                    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                        Ok(match v {
                            "generator" => Field::Generator,
                            "project" => Field::Project,
                            "view" => Field::View,
                            THUMBNAIL_KEY => Field::Thumbnail,
                            _ => Field::Unknown,
                        })
                    }
                    fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E> {
                        Ok(match v {
                            b"generator" => Field::Generator,
                            b"project" => Field::Project,
                            b"view" => Field::View,
                            b"thumbnail" => Field::Thumbnail,
                            _ => Field::Unknown,
                        })
                    }
                }
                deserializer.deserialize_identifier(FieldVisitor)
            }
        }

        struct EnvelopeVisitor<P>(std::marker::PhantomData<P>);
        impl<'de, P: Deserialize<'de>> serde::de::Visitor<'de> for EnvelopeVisitor<P> {
            type Value = EnvelopeIn<P>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a FilmCraft project envelope")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut generator: Option<Option<String>> = None;
                let mut project: Option<P> = None;
                let mut view: Option<Option<Value>> = None;
                let mut thumbnail: Option<Thumbnail> = None;
                let mut thumbnail_seen = false;

                while let Some(key) = map.next_key::<Field>()? {
                    match key {
                        Field::Generator => {
                            if generator.is_some() {
                                return Err(serde::de::Error::duplicate_field("generator"));
                            }
                            generator = Some(map.next_value()?);
                        }
                        Field::Project => {
                            if project.is_some() {
                                return Err(serde::de::Error::duplicate_field("project"));
                            }
                            project = Some(map.next_value()?);
                        }
                        Field::View => {
                            if view.is_some() {
                                return Err(serde::de::Error::duplicate_field("view"));
                            }
                            view = Some(map.next_value()?);
                        }
                        Field::Thumbnail => {
                            if thumbnail_seen {
                                map.next_value::<serde::de::IgnoredAny>()?;
                                thumbnail = None;
                            } else {
                                thumbnail_seen = true;
                                thumbnail = map.next_value_seed(thumbnail::OptionalThumbnailSeed)?;
                            }
                        }
                        Field::Unknown => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }

                let project = project.ok_or_else(|| serde::de::Error::missing_field("project"))?;
                Ok(EnvelopeIn { generator: generator.flatten(), project, view: view.flatten(), thumbnail })
            }
        }

        deserializer.deserialize_map(EnvelopeVisitor(std::marker::PhantomData))
    }
}

/// Fallback current-schema envelope that ignores `thumbnail` via `IgnoredAny`, preserving
/// duplicate-key checks on `generator`, `project`, and `view`.
#[derive(Deserialize)]
struct EnvelopeIgnoringThumbnail<P> {
    #[serde(default)]
    generator: Option<String>,
    project: P,
    #[serde(default)]
    view: Option<Value>,
}
/// Serialize the current envelope, with optional editor view and caller-provided generator.
pub fn encode<P: Serialize, V: Serialize>(project: &P, view: Option<&V>, generator: String, pretty: bool) -> Vec<u8> {
    encode_at(project, view, generator, pretty, SCHEMA_VERSION)
}

/// [`encode`], stamped `schema_version` (at least 2, at most [`SCHEMA_VERSION`]). For a project that uses
/// nothing a later schema added: builds that read up to that version still open its file. The
/// caller says so; the project is not looked at.
pub fn encode_at<P: Serialize, V: Serialize>(project: &P, view: Option<&V>, generator: String, pretty: bool, schema_version: u32) -> Vec<u8> {
    let schema_version = schema_version.clamp(OLDEST_ENVELOPE, SCHEMA_VERSION);
    let envelope = EnvelopeOut { format: FORMAT_ID, schema_version, generator, project, view };
    let result = if pretty { serde_json::to_vec_pretty(&envelope) } else { serde_json::to_vec(&envelope) };
    result.unwrap_or_default()
}

/// Serialize the current envelope with optional editor view and optional thumbnail.
///
/// When a thumbnail is present it is written under [`THUMBNAIL_KEY`] before `generator` and
/// `project`, so [`read_thumbnail`] and [`scan_thumbnail`] find it by reading only the start of the
/// file. When `thumbnail` is `None`, the output matches [`encode`].
pub fn encode_with_thumbnail<P: Serialize, V: Serialize>(
    project: &P,
    view: Option<&V>,
    thumbnail: Option<&Thumbnail>,
    generator: String,
    pretty: bool,
) -> Vec<u8> {
    encode_with_thumbnail_at(project, view, thumbnail, generator, pretty, SCHEMA_VERSION)
}

/// [`encode_with_thumbnail`], stamped `schema_version` as [`encode_at`] stamps it.
pub fn encode_with_thumbnail_at<P: Serialize, V: Serialize>(
    project: &P,
    view: Option<&V>,
    thumbnail: Option<&Thumbnail>,
    generator: String,
    pretty: bool,
    schema_version: u32,
) -> Vec<u8> {
    let schema_version = schema_version.clamp(OLDEST_ENVELOPE, SCHEMA_VERSION);
    let envelope =
        EnvelopeWithThumbnail { format: FORMAT_ID, schema_version, thumbnail: thumbnail.map(Thumbnail::to_json), generator, project, view };
    let result = if pretty { serde_json::to_vec_pretty(&envelope) } else { serde_json::to_vec(&envelope) };
    result.unwrap_or_default()
}

/// Parse a JSON object as [`Value`] while skipping any top-level `thumbnail` key via `IgnoredAny`.
fn parse_value_ignoring_thumbnail(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    struct RootIgnoringThumbnail;
    impl<'de> serde::de::Visitor<'de> for RootIgnoringThumbnail {
        type Value = Value;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut obj = serde_json::Map::new();
            while let Some(key) = map.next_key::<String>()? {
                if key == THUMBNAIL_KEY {
                    map.next_value::<serde::de::IgnoredAny>()?;
                } else {
                    obj.insert(key, map.next_value::<Value>()?);
                }
            }
            Ok(Value::Object(obj))
        }
    }
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = serde::Deserializer::deserialize_map(&mut de, RootIgnoringThumbnail)?;
    de.end()?;
    Ok(value)
}

/// Decode an envelope, migrating older documents while retaining the current-version fast path.
pub fn decode<P: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<(EnvelopeIn<P>, u32), FormatError> {
    let found = detect_bytes(bytes)?;
    if found >= SAME_SHAPE_FROM {
        match serde_json::from_slice::<EnvelopeIn<P>>(bytes) {
            Ok(env) => return Ok((env, found)),
            Err(first_err) => {
                // If parsing failed only because `thumbnail` held a token (such as an out-of-range
                // number like `1e400`) that `deserialize_any` rejects before the visitor runs,
                // re-parse while skipping `thumbnail` via `IgnoredAny` and drop the thumbnail.
                if let Ok(env) = serde_json::from_slice::<EnvelopeIgnoringThumbnail<P>>(bytes) {
                    return Ok((EnvelopeIn { generator: env.generator, project: env.project, view: env.view, thumbnail: None }, found));
                }
                return Err(FormatError::Corrupt(first_err.to_string()));
            }
        }
    }
    let doc: Value = match serde_json::from_slice(bytes) {
        Ok(doc) => doc,
        Err(first_err) => parse_value_ignoring_thumbnail(bytes).map_err(|_| FormatError::Corrupt(first_err.to_string()))?,
    };
    let doc = migrate_with(MIGRATIONS, doc, found)?;
    let env = serde_json::from_value(doc).map_err(|e| FormatError::Corrupt(format!("after upgrading from schema v{found}: {e}")))?;
    Ok((env, found))
}

/// Probe and validate the schema directly from bytes without building a JSON tree.
pub fn detect_bytes(bytes: &[u8]) -> Result<u32, FormatError> {
    let probe: Probe = serde_json::from_slice(bytes)
        .map_err(|e| if e.is_syntax() || e.is_eof() { FormatError::Corrupt(e.to_string()) } else { FormatError::NotAProject(e.to_string()) })?;
    let found = probe_version(&probe)?;
    check_supported(found)?;
    Ok(found)
}
/// Just enough of a document to know which schema it is.
#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    schema_version: Option<u32>,
    /// Bare (pre-envelope) project: its `version` field.
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    items: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    root: Option<serde::de::IgnoredAny>,
}

/// Detect the schema version of a parsed document.
pub fn detect_version(doc: &Value) -> Result<u32, FormatError> {
    let probe: Probe = serde_json::from_value(doc.clone()).map_err(|e| FormatError::NotAProject(e.to_string()))?;
    probe_version(&probe)
}

fn probe_version(p: &Probe) -> Result<u32, FormatError> {
    if let Some(v) = p.schema_version {
        if let Some(f) = &p.format
            && f != FORMAT_ID
        {
            return Err(FormatError::NotAProject(format!("format is `{f}`, expected `{FORMAT_ID}`")));
        }
        return Ok(v);
    }
    // Before the envelope (v1) a file was the bare Project object with `version`.
    // Its `version` was 1, or 2 on builds that briefly bumped it when caption tracks were added
    // (same shape; the new field loads with its default). Anything higher is from the future.
    if p.items.is_some() && p.root.is_some() {
        return Ok(match p.version.unwrap_or(1) {
            0..=2 => 1,
            v => v,
        });
    }
    Err(FormatError::NotAProject("no `schema_version` and not a legacy project".into()))
}

pub fn check_supported(found: u32) -> Result<(), FormatError> {
    if found > SCHEMA_VERSION {
        return Err(FormatError::TooNew { found, supported: SCHEMA_VERSION });
    }
    if found < OLDEST_SCHEMA {
        return Err(FormatError::TooOld { found, oldest: OLDEST_SCHEMA });
    }
    Ok(())
}

/// Run `table` from schema `from` up to `table.len() + 1`, stamping `schema_version` after each step.
pub fn migrate_with(table: &[Migration], mut doc: Value, from: u32) -> Result<Value, FormatError> {
    let target = table.len() as u32 + 1;
    if from > target {
        return Err(FormatError::TooNew { found: from, supported: target });
    }
    if from == 0 {
        return Err(FormatError::TooOld { found: 0, oldest: 1 });
    }
    for v in from..target {
        let step = table[(v - 1) as usize];
        doc = step(doc).map_err(|msg| FormatError::Migration { from: v, msg })?;
        match doc.as_object_mut() {
            Some(o) => {
                o.insert("schema_version".into(), Value::from(v + 1));
            }
            None => return Err(FormatError::Migration { from: v, msg: "migration produced a non-object document".into() }),
        }
    }
    Ok(doc)
}

/// v1 → v2: wrap the bare project in the envelope and drop the per-project `version` field.
fn v1_to_v2(doc: Value) -> Result<Value, String> {
    let Value::Object(mut project) = doc else { return Err("expected a JSON object".into()) };
    project.remove("version");
    Ok(serde_json::json!({
        "format": FORMAT_ID,
        "schema_version": 2,
        "generator": "FilmCraft (schema v1)",
        "project": Value::Object(project),
    }))
}

/// v2 → v3: graphic clips added; existing data needs no change.
fn v2_to_v3(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v3 → v4: Essential Sound fields added; existing data needs no change.
fn v3_to_v4(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v4 → v5: colour-management fields added; existing data needs no change.
fn v4_to_v5(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v5 → v6: media identity and ingest settings added; existing data needs no change.
fn v5_to_v6(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v6 → v7: effect masks (Bézier mask paths as keyframable parameters); existing data needs no change.
fn v6_to_v7(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v7 → v8: multi-camera source sequences / clips and merged clips added; existing data needs no
/// change.
fn v7_to_v8(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v8 → v9: per-media-item transcripts (`project.transcripts`) added; existing data needs no change.
fn v8_to_v9(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v9 → v10: clip time interpolation, Hold Filters, Field Options and audio source channels; the
/// Modify ▸ Audio Channels map; subclips' Restrict Trims flag. Existing data needs no change.
fn v9_to_v10(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v10 → v11: search bins (`project.search_bins`), Flash Cue markers, Project Settings safe areas,
/// capture format and scratch disks. Existing data needs no change.
fn v10_to_v11(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v11 → v12: graphics templates, rolls / crawls, responsive design and per-character text styles
/// on graphic clips, and source graphics. Existing data needs no change.
fn v11_to_v12(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v12 → v13: container audio streams and per-clip stream selection. `MediaInfo` reads the old
/// `audio` field as stream zero; `TrackItem::audio_stream` defaults to zero.
fn v12_to_v13(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v13 → v14: narrations (Text to Speech). Existing data needs no change.
fn v13_to_v14(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v14 → v15: project notes. Existing data needs no change.
fn v14_to_v15(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v15 → v16: existing colors remain presets; authors and the named custom palette default empty.
fn v15_to_v16(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v16 → v17: marker URLs default empty. Older builds must not silently drop saved URLs.
fn v16_to_v17(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v17 → v18: camera raw Source Settings on media items (`Interpretation::raw`: white balance,
/// exposure, highlights, demosaic quality and output colour space of DNG / CinemaDNG footage;
/// absent = as the file says). Existing data needs no change; older builds must refuse such
/// projects instead of silently dropping the settings when saving.
fn v17_to_v18(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v18 → v19: Script Project items (`ItemKind::Script`: script lines, slates with linked takes,
/// marks and independently positioned thumbnails). Existing data needs no change; older builds
/// must refuse such projects instead of failing on or dropping the Script items when saving.
fn v18_to_v19(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v19 → v20: effect masks may carry a colour range. Existing masks have none; older builds must
/// refuse such projects instead of silently dropping saved colour ranges.
fn v19_to_v20(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v20 → v21: MXF audio and picture components may have independent identities and paths.
/// Earlier media references, Script items, RAW settings and mask colour ranges keep their representation.
fn v20_to_v21(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v21 → v22: audio tracks, clip channel formats and a sequence's `audio_master` may be discrete 7.1 (`"Surround71"`, WAVE
/// order L, R, C, LFE, Lrs, Rrs, Ls, Rs). Existing layouts are unchanged; older builds must refuse
/// such projects instead of failing on, or dropping, the new layout when saving.
fn v21_to_v22(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

/// v22 → v23: a keyframe may keep the slope of the limbs of its curve (`in_slope`, `out_slope`,
/// `split`). Without them nothing changes, so a project that has none can still be written as v22;
/// older builds must refuse one that has them instead of dropping the slopes when saving.
fn v22_to_v23(doc: Value) -> Result<Value, String> {
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_stamped_with_an_older_schema_reads_and_says_that_version() {
        let project = json!({"items": {}, "root": {}});
        let write = |version| encode_at(&project, None::<&Value>, "test".into(), false, version);
        let older = write(SCHEMA_VERSION - 1);
        let (env, found) = decode::<Value>(&older).unwrap();
        assert_eq!((found, detect_bytes(&older).unwrap()), (SCHEMA_VERSION - 1, SCHEMA_VERSION - 1));
        assert_eq!(env.project, project);
        // never a version this build could not read back
        assert_eq!(detect_bytes(&write(SCHEMA_VERSION + 5)).unwrap(), SCHEMA_VERSION);
        assert_eq!(write(SCHEMA_VERSION), encode(&project, None::<&Value>, "test".into(), false));
        // the same with a thumbnail beside the project
        let thumb = Thumbnail::from_rgba8(2, 2, &[200u8; 2 * 2 * 4]).unwrap();
        let with = |version| encode_with_thumbnail_at(&project, None::<&Value>, Some(&thumb), "test".into(), false, version);
        let (env, found) = decode::<Value>(&with(SCHEMA_VERSION - 1)).unwrap();
        assert_eq!((found, env.thumbnail), (SCHEMA_VERSION - 1, Some(thumb.clone())));
        assert_eq!(detect_bytes(&with(SCHEMA_VERSION + 5)).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn a_file_is_never_stamped_older_than_the_envelope() {
        // schema 1 is the bare project: an envelope stamped 1 would be wrapped a second time on reading
        let project = json!({"items": {}, "root": {}});
        let thumb = Thumbnail::from_rgba8(2, 2, &[200u8; 2 * 2 * 4]).unwrap();
        for version in [0, 1, 2] {
            let plain = encode_at(&project, None::<&Value>, "test".into(), false, version);
            let with = encode_with_thumbnail_at(&project, None::<&Value>, Some(&thumb), "test".into(), false, version);
            for bytes in [plain, with] {
                let (env, found) = decode::<Value>(&bytes).unwrap();
                assert_eq!((found, env.project), (2, project.clone()), "asked for {version}");
            }
        }
    }

    #[test]
    fn legacy_and_current_envelopes_preserve_values() {
        let bare = json!({"version": 2, "items": {}, "root": {}, "extra": [1, 2]});
        assert_eq!(detect_version(&bare).unwrap(), 1);
        let migrated = migrate_with(MIGRATIONS, bare, 1).unwrap();
        assert_eq!(migrated["schema_version"], SCHEMA_VERSION);
        assert_eq!(migrated["project"]["extra"], json!([1, 2]));
        assert_eq!(migrated["generator"], "FilmCraft (schema v1)");
        assert_eq!(detect_bytes(serde_json::to_string(&migrated).unwrap().as_bytes()).unwrap(), SCHEMA_VERSION);
        let parsed: EnvelopeIn<Value> = serde_json::from_value(migrated).unwrap();
        assert!(parsed.view.is_none());
        assert_eq!(parsed.project["extra"], json!([1, 2]));
    }
    #[test]
    fn typed_encode_and_decode_current_and_legacy() {
        let project = json!({"items": {}, "root": {}, "name": "Cut"});
        let view = json!({"active": 3});
        for pretty in [false, true] {
            let bytes = encode(&project, Some(&view), "FilmCraft test".into(), pretty);
            let (file, version): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            assert_eq!(file.project, project);
            assert_eq!(file.view, Some(view.clone()));
        }
        let old = br#"{"version":1,"items":{},"root":{},"name":"Cut"}"#;
        let (file, version): (EnvelopeIn<Value>, _) = decode(old).unwrap();
        assert_eq!(version, 1);
        assert_eq!(file.project["name"], "Cut");
    }
    /// Schema 18 (camera raw Source Settings): a v17 project upgrades with its data untouched, and a
    /// v18 project with `interpret.raw` settings is read rather than refused as too new.
    #[test]
    fn v17_upgrades_and_v18_raw_settings_are_read() {
        let item = json!({"Media": {"interpret": {"par": [1, 1]}}});
        let v17 = json!({"format": FORMAT_ID, "schema_version": 17, "project": {"items": {"1": {"kind": item}}, "root": {}}});
        let up = migrate_with(MIGRATIONS, v17.clone(), 17).unwrap();
        assert_eq!(up["schema_version"], SCHEMA_VERSION);
        assert_eq!(up["project"], v17["project"]);
        let raw = json!({"white_balance": {"Custom": {"temperature": 3200.0, "tint": 12.5}}, "exposure": -0.75});
        let mut v18 = up;
        v18["schema_version"] = json!(18);
        v18["project"]["items"]["1"]["kind"]["Media"]["interpret"]["raw"] = raw.clone();
        let bytes = serde_json::to_vec(&v18).unwrap();
        let (file, version): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap();
        assert_eq!(version, 18);
        assert_eq!(file.project["items"]["1"]["kind"]["Media"]["interpret"]["raw"], raw);
    }
    /// Schema 19 (Script items): a v18 project upgrades with its data untouched, and a v19 project
    /// with a Script item is read rather than refused as too new.
    #[test]
    fn v18_upgrades_and_v19_script_items_are_read() {
        let media = json!({"Media": {"interpret": {"par": [1, 1]}}});
        let v18 = json!({"format": FORMAT_ID, "schema_version": 18, "project": {"items": {"1": {"kind": media}}, "root": {}}});
        let up = migrate_with(MIGRATIONS, v18.clone(), 18).unwrap();
        assert!(up["schema_version"].as_u64().unwrap() > 18);
        assert_eq!(up["project"], v18["project"]);
        let script = json!({"Script": {"lines": [{"id": 1, "text": "one"}], "slates": [{"id": 2, "takes": [{"id": 3, "source": 1}]}], "next_id": 4}});
        let mut v19 = up;
        v19["schema_version"] = json!(19);
        v19["project"]["items"]["2"] = json!({"kind": script.clone()});
        let bytes = serde_json::to_vec(&v19).unwrap();
        let (file, version): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap();
        assert_eq!(version, 19);
        assert_eq!(file.project["items"]["2"]["kind"], script);
        assert_eq!(file.project["items"]["1"]["kind"], media);
    }
    /// Schema 20 (mask colour ranges): a v19 project upgrades with its data untouched, and a v20
    /// project with a colour range on a mask is read rather than refused as too new.
    #[test]
    fn v19_upgrades_and_v20_mask_colour_ranges_are_read() {
        let mask = json!({"mode": "add"});
        let v19 = json!({"format": FORMAT_ID, "schema_version": 19, "project": {"items": {}, "root": {}, "effects": [{"masks": [mask]}]}});
        let up = migrate_with(MIGRATIONS, v19.clone(), 19).unwrap();
        assert!(up["schema_version"].as_u64().unwrap() > 19);
        assert_eq!(up["project"], v19["project"]);
        let range = json!({"hue": [0.1, 0.2], "luma": [0.0, 0.2]});
        let mut v20 = up;
        v20["schema_version"] = json!(20);
        v20["project"]["effects"][0]["masks"][0]["color"] = range.clone();
        let bytes = serde_json::to_vec(&v20).unwrap();
        let (file, version): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap();
        assert_eq!(version, 20);
        assert_eq!(file.project["effects"][0]["masks"][0]["color"], range);
    }
    #[test]
    fn saving_component_media_preserves_script_and_raw_data_from_v19() {
        let project = json!({"items": {
            "1": {"kind": {"Script": {"lines":[{"id":1,"text":"Scene one"}]}}},
            "2": {"kind": {"Media": {"media":{"File":{"path":"original.mxf"}}, "interpret":{"raw":{"exposure":-0.75}}}}}
        }});
        let old = json!({"format":FORMAT_ID,"schema_version":19,"project":project,"view":{"active":1}});
        let (mut file, _): (EnvelopeIn<Value>, _) = decode(&serde_json::to_vec(&old).unwrap()).unwrap();
        assert_eq!(file.project, project);
        let components = json!({"Components":{
            "picture":{"track":1,"file_package":vec![1;32],"path":"picture.mxf","source_start":0,"length":100},
            "channels":[{"track":2,"file_package":vec![2;32],"path":null,"stream":0,"channel":0,"source_start":0,"length":100}]
        }});
        file.project["items"]["2"]["kind"]["Media"]["media"] = components;
        let saved = encode(&file.project, file.view.as_ref(), "FilmCraft test".into(), false);
        let (reopened, version): (EnvelopeIn<Value>, _) = decode(&saved).unwrap();
        assert!(version > 20);
        assert_eq!(reopened.project, file.project);
        assert_eq!(reopened.view, Some(old["view"].clone()));
    }

    /// Schema 22 (discrete 7.1): a v21 project upgrades with its data untouched, and a v22 project
    /// with a 7.1 track and master is read rather than refused as too new.
    #[test]
    fn v21_upgrades_and_v22_surround_7_1_layouts_are_read() {
        let sequence = json!({"audio_master": "Surround51", "tracks": [{"channels": "Surround51"}]});
        let v21 = json!({"format": FORMAT_ID, "schema_version": 21, "project": {"items": {"1": {"kind": {"Sequence": sequence}}}, "root": {}}});
        let up = migrate_with(MIGRATIONS, v21.clone(), 21).unwrap();
        assert_eq!(up["schema_version"], SCHEMA_VERSION);
        assert_eq!(up["project"], v21["project"]);
        let mut v22 = up;
        v22["schema_version"] = json!(22);
        let seq = &mut v22["project"]["items"]["1"]["kind"]["Sequence"];
        seq["audio_master"] = json!("Surround71");
        seq["tracks"][0]["channels"] = json!("Surround71");
        let bytes = serde_json::to_vec(&v22).unwrap();
        let (file, version): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap();
        assert_eq!(version, 22);
        assert_eq!(file.project["items"]["1"]["kind"]["Sequence"]["tracks"][0]["channels"], "Surround71");
    }
    #[test]
    fn rejects_wrong_future_and_damaged_envelopes() {
        assert!(matches!(detect_bytes(br#"{"format":"other","schema_version":1}"#), Err(FormatError::NotAProject(_))));
        let future = SCHEMA_VERSION + 1;
        let bytes = serde_json::to_vec(&json!({"schema_version": future})).unwrap();
        assert!(matches!(detect_bytes(&bytes), Err(FormatError::TooNew { found, supported: SCHEMA_VERSION }) if found == future));
        assert!(matches!(detect_bytes(br#"{"schema_version":0}"#), Err(FormatError::TooOld { found: 0, oldest: 1 })));
        assert!(matches!(detect_bytes(b"{"), Err(FormatError::Corrupt(_))));
        assert!(matches!(migrate_with(MIGRATIONS, json!([]), 1), Err(FormatError::Migration { from: 1, .. })));
    }

    #[test]
    fn thumbnail_round_trips_beside_project_and_bad_thumbnails_never_block_decode() {
        let project = json!({"items": {}, "root": {}, "name": "Thumb"});
        let view = json!({"active": 1});
        let px: Vec<u8> = (0..640 * 360).flat_map(|i| [(i % 251) as u8, 40, 200, 255]).collect();
        let thumb = Thumbnail::from_rgba8(640, 360, &px).unwrap();
        for pretty in [false, true] {
            let plain = encode(&project, Some(&view), "FilmCraft test".into(), pretty);
            assert_eq!(encode_with_thumbnail(&project, Some(&view), None, "FilmCraft test".into(), pretty), plain);
            let (plain_env, _): (EnvelopeIn<Value>, _) = decode(&plain).unwrap();
            assert_eq!(plain_env.thumbnail, None);
            assert_eq!(scan_thumbnail(&plain), None);

            let bytes = encode_with_thumbnail(&project, Some(&view), Some(&thumb), "FilmCraft test".into(), pretty);
            let (env, version): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            assert_eq!(env.project, project);
            assert_eq!(env.view, Some(view.clone()));
            assert_eq!(env.thumbnail.as_ref(), Some(&thumb));

            // Written before `project` so streaming scan works from a prefix alone.
            let text = String::from_utf8(bytes.clone()).unwrap();
            let cut = text.find("\"project\"").unwrap();
            assert_eq!(scan_thumbnail(&bytes[..cut + 12]).as_ref(), Some(&thumb));
        }

        let mut doc: Value =
            serde_json::from_slice(&encode_with_thumbnail(&project, None::<&Value>, Some(&thumb), "FilmCraft test".into(), false)).unwrap();
        let data = doc[THUMBNAIL_KEY]["data"].clone();
        let huge = "A".repeat(4 * 1024 * 1024);
        for junk in [
            json!(7),
            Value::Null,
            json!([1, 2, 3]),
            json!({"format": "jpeg", "width": 320, "height": 180, "data": "%%%"}),
            json!({"format": "jpeg", "width": -1, "height": 180, "data": data}),
            json!({"format": "jpeg", "width": 99999, "height": 99999, "data": data}),
            json!({"format": "jpeg", "width": 320, "height": 180, "data": huge}),
            json!({"format": "webp", "width": 320, "height": 180, "data": data}),
        ] {
            doc[THUMBNAIL_KEY] = junk.clone();
            let bytes = serde_json::to_vec(&doc).unwrap();
            let (env, _): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap_or_else(|e| panic!("{junk}: a bad thumbnail stopped decode: {e}"));
            assert_eq!((env.thumbnail, &env.project), (None, &project), "{junk}");
            assert_eq!(scan_thumbnail(&bytes), None);
        }

        // Older schema with a thumbnail beside it migrates and preserves the thumbnail.
        doc[THUMBNAIL_KEY] = thumb.to_value();
        doc["schema_version"] = Value::from(SAME_SHAPE_FROM - 1);
        let (env, version): (EnvelopeIn<Value>, _) = decode(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(version, SAME_SHAPE_FROM - 1);
        assert_eq!(env.thumbnail, Some(thumb));
    }

    #[test]
    fn long_generator_does_not_push_thumbnail_past_read_limit() {
        let project = json!({"items": {}, "root": {}});
        let px = vec![128u8; 4 * 4 * 4];
        let thumb = Thumbnail::from_rgba8(4, 4, &px).unwrap();
        let long_generator = "g".repeat(READ_LIMIT as usize);
        for pretty in [false, true] {
            let plain = encode(&project, None::<&Value>, long_generator.clone(), pretty);
            assert_eq!(encode_with_thumbnail(&project, None::<&Value>, None, long_generator.clone(), pretty), plain);

            let bytes = encode_with_thumbnail(&project, None::<&Value>, Some(&thumb), long_generator.clone(), pretty);
            let prefix = &bytes[..bytes.len().min(READ_LIMIT as usize)];
            assert_eq!(scan_thumbnail(prefix).as_ref(), Some(&thumb));
        }
    }

    #[test]
    fn mismatched_thumbnail_dimensions_and_deeply_nested_thumbnail_drop_to_none() {
        let project = json!({"items": {}, "root": {}});
        let thumb_2x2 = Thumbnail::from_rgba8(2, 2, &[200u8; 2 * 2 * 4]).unwrap();
        let mut wrong_width = thumb_2x2.to_value();
        wrong_width["width"] = json!(1);
        assert_eq!(Thumbnail::from_value(wrong_width.clone()), None);

        let mismatched = json!({
            "format": FORMAT_ID,
            "schema_version": SCHEMA_VERSION,
            "thumbnail": wrong_width,
            "project": project,
        });
        let mismatched_bytes = serde_json::to_vec(&mismatched).unwrap();
        let (env, version): (EnvelopeIn<Value>, _) = decode(&mismatched_bytes).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(env.thumbnail, None);
        assert_eq!(env.project, project);
        assert_eq!(scan_thumbnail(&mismatched_bytes), None);
        assert_eq!(find_thumbnail(&mismatched_bytes), None);

        let nested = format!("{}null{}", "[".repeat(130), "]".repeat(130));
        let nested_obj = format!("{}null{}", r#"{"a":"#.repeat(130), "}".repeat(130));
        let thumb_b64 = thumb_2x2.to_value()["data"].as_str().unwrap().to_owned();
        for bad_thumb in [
            nested.clone(),
            format!(r#"{{"format":"jpeg","width":{nested},"height":2,"data":"{thumb_b64}"}}"#),
            format!(r#"{{"format":"jpeg","width":{nested_obj},"height":2,"data":"{thumb_b64}"}}"#),
            format!(r#"{{"format":"jpeg","width":2,"height":2,"data":{nested}}}"#),
            format!(r#"{{"format":{nested},"width":2,"height":2,"data":"{thumb_b64}"}}"#),
            format!(r#"{{"format":"jpeg","format":"jpeg","width":2,"height":2,"data":"{thumb_b64}"}}"#),
        ] {
            let deep_bytes = format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"thumbnail":{bad_thumb},"project":{{"items":{{}},"root":{{}}}}}}"#
            )
            .into_bytes();
            assert_eq!(detect_bytes(&deep_bytes).unwrap(), SCHEMA_VERSION);
            let (env, version): (EnvelopeIn<Value>, _) = decode(&deep_bytes).unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            assert_eq!(env.thumbnail, None);
            assert_eq!(env.project, project);
            assert_eq!(scan_thumbnail(&deep_bytes), None);
        }

        // Unknown keys (even deeply nested) beside valid thumbnail fields are ignored cleanly.
        let with_deep_extra = format!(
            r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"thumbnail":{{"format":"jpeg","width":2,"height":2,"extra":{nested},"data":"{thumb_b64}"}},"project":{{"items":{{}},"root":{{}}}}}}"#
        )
        .into_bytes();
        let (env, version): (EnvelopeIn<Value>, _) = decode(&with_deep_extra).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(env.thumbnail, Some(thumb_2x2));
        assert_eq!(env.project, project);
    }

    #[test]
    fn raw_value_sentinel_object_survives_decode_unchanged() {
        let sentinel = json!({"$serde_json::private::RawValue": "null"});
        let project = json!({
            "items": {"1": {"id": 1, "meta": sentinel.clone()}},
            "root": {"id": 0, "children": [{"Item": 1}]},
            "sentinel": sentinel.clone(),
        });
        let bytes = encode(&project, None::<&Value>, "FilmCraft test".into(), false);
        let (env, version): (EnvelopeIn<Value>, _) = decode(&bytes).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(env.project, project);
        assert!(env.project["sentinel"].is_object());
        assert_eq!(env.project["sentinel"], sentinel);
        assert_eq!(env.project["items"]["1"]["meta"], sentinel);

        // Older schema path (parsed through serde_json::Value + migrations) also preserves it.
        let legacy = json!({
            "format": FORMAT_ID,
            "schema_version": SAME_SHAPE_FROM - 1,
            "project": project,
        });
        let (env, version): (EnvelopeIn<Value>, _) = decode(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(version, SAME_SHAPE_FROM - 1);
        assert_eq!(env.project["sentinel"], sentinel);
        assert_eq!(env.project["items"]["1"]["meta"], sentinel);
    }

    #[test]
    fn duplicate_envelope_thumbnail_keys_and_out_of_range_thumbnail_numbers_drop_to_none() {
        let project = json!({"items": {}, "root": {}});
        let thumb = Thumbnail::from_rgba8(2, 2, &[200u8; 2 * 2 * 4]).unwrap();
        let thumb_json = serde_json::to_string(&thumb.to_json()).unwrap();
        let thumb_b64 = thumb.to_value()["data"].as_str().unwrap().to_owned();

        // Repeated envelope-level `thumbnail` keys discard the thumbnail without failing decode.
        for dup_doc in [
            format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"thumbnail":null,"thumbnail":null,"project":{{"items":{{}},"root":{{}}}}}}"#
            ),
            format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"thumbnail":{thumb_json},"thumbnail":{thumb_json},"project":{{"items":{{}},"root":{{}}}}}}"#
            ),
            format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"thumbnail":{thumb_json},"thumbnail":null,"project":{{"items":{{}},"root":{{}}}}}}"#
            ),
        ] {
            let (env, version): (EnvelopeIn<Value>, _) = decode(dup_doc.as_bytes()).unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            assert_eq!(env.thumbnail, None, "{dup_doc}");
            assert_eq!(env.project, project);
        }

        // Duplicate `project`, `generator`, and `view` keys remain rejected.
        for bad_dup in [
            format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"project":{{"items":{{}},"root":{{}}}},"project":{{"items":{{}},"root":{{}}}}}}"#
            ),
            format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"generator":"a","generator":"b","project":{{"items":{{}},"root":{{}}}}}}"#
            ),
            format!(r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"view":null,"view":null,"project":{{"items":{{}},"root":{{}}}}}}"#),
        ] {
            assert!(matches!(decode::<Value>(bad_dup.as_bytes()), Err(FormatError::Corrupt(_))), "{bad_dup}");
        }

        // Out-of-range numbers as the whole thumbnail or a recognized field are dropped without failing decode.
        for overflow_thumb in ["1e400".to_owned(), format!(r#"{{"format":"jpeg","width":1e400,"height":2,"data":"{thumb_b64}"}}"#)] {
            let doc = format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"thumbnail":{overflow_thumb},"project":{{"items":{{}},"root":{{}}}}}}"#
            );
            let (env, version): (EnvelopeIn<Value>, _) = decode(doc.as_bytes()).unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            assert_eq!(env.thumbnail, None, "{overflow_thumb}");
            assert_eq!(env.project, project);
            assert_eq!(scan_thumbnail(doc.as_bytes()), None);
        }

        // Out-of-range numbers in `project` still fail decode.
        let overflow_project =
            format!(r#"{{"format":"{FORMAT_ID}","schema_version":{SCHEMA_VERSION},"project":{{"items":{{}},"root":{{}},"bad":1e400}}}}"#);
        assert!(matches!(decode::<Value>(overflow_project.as_bytes()), Err(FormatError::Corrupt(_))));

        // Older schema migration path also drops `1e400` and deeply nested thumbnails without failing.
        let prev_schema = SAME_SHAPE_FROM - 1;
        let nested = format!("{}null{}", "[".repeat(130), "]".repeat(130));
        for bad_thumb in ["1e400".to_owned(), format!(r#"{{"format":"jpeg","width":1e400,"height":2,"data":"{thumb_b64}"}}"#), nested] {
            let legacy = format!(
                r#"{{"format":"{FORMAT_ID}","schema_version":{prev_schema},"thumbnail":{bad_thumb},"project":{{"items":{{}},"root":{{}}}}}}"#
            );
            let (env, version): (EnvelopeIn<Value>, _) = decode(legacy.as_bytes()).unwrap();
            assert_eq!(version, prev_schema);
            assert_eq!(env.thumbnail, None, "{bad_thumb}");
            assert_eq!(env.project, project);
        }

        // Out-of-range numbers in `project` still fail decode on older schemas.
        let legacy_bad_project =
            format!(r#"{{"format":"{FORMAT_ID}","schema_version":{prev_schema},"project":{{"items":{{}},"root":{{}},"bad":1e400}}}}"#);
        assert!(matches!(decode::<Value>(legacy_bad_project.as_bytes()), Err(FormatError::Corrupt(_))));
    }
}
