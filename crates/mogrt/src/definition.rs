use serde_json::Value as Json;
use std::sync::Arc;

use crate::{Context, Frame, IssueCode, Kind, Ratio, ReadError, Template, archive::Parts, controls};

// Fields seen in T1–T4. Several are ancillary records retained only in the package.
const ROOT: &str = "aelibCompliantVersion apiVersion authorApp authorID capsuleID capsuleName capsuleNameLocalized capsuleTags clientControls description internalEffectsOnlyVersion licenseID mobileCompatibilityVersion platformSupport responsiveDesignVersion sourceInfoLocalized typekitOnlyVersion usedCompRenderers usedEffects usedFileTypes usedFontsLocalized";
const SOURCE: &str = "alphachanneltype alphamattecolorb alphamattecolorg alphamattecolorr anywhereassetrequestinfo anywhereproductionrequestinfo appspecificsourceinfo audiochannellayout audiosamplerate capsuleparams colorAwareEffectsEnabled colorSpace contentcredentialsinfo currenttime duration enableLogColorManagement fieldtype framerate framesize graphicsWhiteLuminance hasaudio hasFrozenUnstretchableRegions hasvideo id initialcontentstate inpoint isdropframe ismedia isxmpwritable mediaproducerdescription missingassets name nativefieldtype outpoint parentprojectfile pixelaspectratio pixelformatlist sourceBitrate starttime supportsvideorenderingsessions teamProjectName workinpoint workoutpoint";

pub(super) fn required(v: &Json) -> Result<&str, ReadError> {
    v.as_str().filter(|s| !s.trim().is_empty()).ok_or(ReadError::InvalidDefinition)
}

pub(super) fn strings(v: &Json) -> Option<Vec<String>> {
    v.as_array()?.iter().map(|v| required(v).ok().map(str::to_owned)).collect()
}

fn dependencies(v: &Json, ctx: &mut Context, field: &'static str) -> Vec<String> {
    match strings(v) {
        Some(list) => list,
        None => {
            ctx.issue(IssueCode::MissingMetadata, None, field);
            Vec::new()
        }
    }
}

fn choose_locale<'a>(all: &'a Json, requested: Option<&str>, ctx: &mut Context) -> Option<&'a str> {
    let wanted = requested.unwrap_or("en_US");
    let map = all.as_object()?;
    let select = |key: &str| map.get_key_value(key).map(|(k, _)| k.as_str());
    if let Some(found) = select(wanted) {
        return Some(found);
    }
    ctx.issue(IssueCode::LocaleFallback, None, "sourceInfoLocalized");
    select("en_US").or_else(|| map.keys().min().map(String::as_str))
}

pub(super) fn localized<'a>(v: &'a Json, locale: &str, index: Option<u32>, ctx: &mut Context) -> Option<&'a str> {
    let records = v["strDB"].as_array()?;
    ctx.fields(v, "strDB", index, "localized");
    let mut chosen = None;
    let mut seen = std::collections::HashSet::new();
    for record in records {
        ctx.fields(record, "localeString str", index, "strDB");
        let key = required(&record["localeString"]).ok()?;
        if !seen.insert(key) {
            return None;
        }
        let rank = (key != locale, key != "en_US", key);
        if chosen.is_none_or(|(current, _)| rank < current) {
            chosen = Some((rank, record["str"].as_str()?));
        }
    }
    let ((fallback, _, _), value) = chosen?;
    if fallback {
        ctx.issue(IssueCode::LocaleFallback, index, "strDB");
    }
    Some(value)
}

fn positive(v: &Json) -> Result<u64, ReadError> {
    v.as_u64().filter(|n| *n > 0).ok_or(ReadError::InvalidDefinition)
}

fn ratio(v: &Json, keys: (&str, &str), field: &'static str, ctx: &mut Context) -> Result<Option<Ratio>, ReadError> {
    if v.is_null() {
        ctx.issue(IssueCode::MissingMetadata, None, field);
        return Ok(None);
    }
    Ok(Some(Ratio { numerator: positive(&v[keys.0])?, denominator: positive(&v[keys.1])? }))
}

fn dimension(v: &Json) -> Result<u32, ReadError> {
    u32::try_from(positive(v)?).map_err(|_| ReadError::InvalidDefinition)
}

// All four preview rates match this convention. T2 also supplies a project end tick.
fn fps(ticks: u64) -> Ratio {
    const SECOND: u64 = 254_016_000_000;
    let (mut a, mut b) = (SECOND, ticks);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Ratio { numerator: SECOND / a, denominator: ticks / a }
}

fn frame(s: &Json, ctx: &mut Context) -> Result<Option<Frame>, ReadError> {
    let size = &s["framesize"]["size"];
    ctx.fields(&s["duration"], "scale value", None, "duration");
    ctx.fields(&s["framesize"], "size topleft", None, "framesize");
    ctx.fields(size, "x y", None, "size");
    ctx.fields(&s["pixelaspectratio"], "numerator denominator", None, "pixelaspectratio");
    ctx.fields(&s["framerate"], "ticksperframe", None, "framerate");
    ctx.fields(&s["capsuleparams"], "capParams", None, "capsuleparams");
    let pixel_aspect = ratio(&s["pixelaspectratio"], ("numerator", "denominator"), "pixelaspectratio", ctx)?;
    let ticks_per_frame = s["framerate"].get("ticksperframe").map(positive).transpose()?;
    if ticks_per_frame.is_none() {
        ctx.issue(IssueCode::MissingMetadata, None, "framerate");
    }
    if size.is_null() {
        ctx.issue(IssueCode::MissingMetadata, None, "framesize");
        return Ok(None);
    }
    Ok(Some(Frame { width: dimension(&size["x"])?, height: dimension(&size["y"])?, pixel_aspect, ticks_per_frame, fps: ticks_per_frame.map(fps) }))
}

pub(super) fn decode(root: &Json, package: Arc<[u8]>, mut parts: Parts, requested: Option<&str>, ctx: &mut Context) -> Result<Template, ReadError> {
    ctx.fields(root, ROOT, None, "definition");
    let capsule_id = required(&root["capsuleID"])?.to_owned();
    let api_version = required(&root["apiVersion"])?.to_owned();
    if legacy(&api_version) {
        ctx.issue(IssueCode::LegacyVersion, None, "apiVersion");
    } else if api_version != "2.3" {
        ctx.issue(IssueCode::UnknownVersion, None, "apiVersion");
    }
    let kind = match required(&root["authorApp"])? {
        "aefx" => Kind::AfterEffects,
        "ppro" => Kind::Premiere,
        value => {
            ctx.issue(IssueCode::UnknownAuthor, None, "authorApp");
            Kind::Unknown(value.to_owned())
        }
    };
    let sources = &root["sourceInfoLocalized"];
    let locale = choose_locale(sources, requested, ctx);
    let key = locale.unwrap_or("en_US");
    let source = &sources[key];
    if !source.is_object() {
        ctx.issue(IssueCode::MissingMetadata, None, "sourceInfoLocalized");
    }
    ctx.fields(source, SOURCE, None, "sourceInfoLocalized");
    let name = match localized(&root["capsuleNameLocalized"], key, None, ctx).filter(|s| !s.trim().is_empty()) {
        Some(s) => s,
        None => {
            ctx.issue(IssueCode::MissingMetadata, None, "capsuleNameLocalized");
            required(&root["capsuleName"])?
        }
    }
    .to_owned();
    let duration = ratio(&source["duration"], ("value", "scale"), "duration", ctx)?;
    let frame = frame(source, ctx)?;
    let fonts = dependencies(&root["usedFontsLocalized"][key], ctx, "usedFontsLocalized");
    if fonts.iter().any(|name| !parts.fonts.accepted.iter().any(|face| face.postscript_name == *name)) {
        ctx.issue(IssueCode::ExternalFont, None, "usedFontsLocalized");
    }
    let effects = dependencies(&root["usedEffects"], ctx, "usedEffects");
    if !effects.is_empty() {
        ctx.issue(IssueCode::EffectDependency, None, "usedEffects");
    }
    let hint = required(&source["name"]).ok().map(str::to_owned);
    let project = parts.project(&kind, hint, ctx);
    let items = controls::items(&root["clientControls"], &source["capsuleparams"]["capParams"], &kind, key, ctx)?;
    Ok(Template {
        package,
        capsule_id,
        api_version,
        name,
        locale: locale.map(str::to_owned),
        kind,
        duration,
        frame,
        items,
        fonts,
        embedded_fonts: parts.fonts.accepted,
        effects,
        thumbnail_png: parts.png,
        preview_mp4: parts.mp4,
        project,
    })
}

// Recognise older version numbers only. Every payload still has to pass
// the independent archive, composition and binding checks.
pub(crate) fn legacy(s: &str) -> bool {
    let mut parts = s.split('.');
    let major = parts.next();
    let minor = parts.next().unwrap_or("0");
    let patch = parts.next().unwrap_or("0");
    if parts.next().is_some() || [minor, patch].iter().any(|x| x.len() > 2 || x.is_empty() || !x.bytes().all(|c| c.is_ascii_digit())) {
        return false;
    }
    matches!(major, Some("1")) || (major == Some("2") && matches!(minor, "0" | "1" | "2"))
}
