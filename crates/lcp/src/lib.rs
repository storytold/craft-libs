//! Lens profile XML (`.lcp`, a `CameraProfiles` document). The perspective camera model uses
//! focal-length coordinates: focal lengths use the longest image dimension, while image centers
//! use each axis independently. See Adobe's *Camera Model* technical report (2010), geometric,
//! lateral CA and vignette models.
//!
//! Only a single calibration is accepted. Choosing/interpolating multiple focal lengths,
//! apertures or focus distances has no measured contract yet (storytold/photocraft#13987).
//! FocalLengthX/Y must be explicit: deriving omitted normalized intrinsics needs sensor metadata
//! this parser lacks.
//!
//! Moved from PhotoCraft's `crates/algo/src/lcp.rs` (storytold/photocraft#19028). Applying a
//! profile to pixels, where profiles come from and how they are stored stay in the app.

use craft_xml::{Doctype, El, Limits, Options, UnknownEntity};
use serde::{Deserialize, Serialize};

/// A profile is small data, never an unbounded XML document or file read.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_DEPTH: usize = 32;

/// One rectilinear camera model, in units of the focal length.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub focal: [f64; 2],
    pub center: [f64; 2],
    pub radial: [f64; 3],
    pub tangential: [f64; 2],
    pub scale: f64,
}

/// The calibration and optional correction models of one LCP entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub distortion: Model,
    pub green: Option<Model>,
    pub red: Option<Model>,
    pub blue: Option<Model>,
    pub vignette: Option<Model>,
}

impl Profile {
    /// Validate a calibration restored from serialized data rather than read by [`parse`].
    pub fn validate(&self) -> Result<(), String> {
        if self.name.len() > MAX_BYTES {
            return Err("lens profile name is too large".into());
        }
        for m in std::iter::once(&self.distortion).chain(self.green.iter()).chain(self.red.iter()).chain(self.blue.iter()).chain(self.vignette.iter())
        {
            if m.focal.iter().any(|v| !v.is_finite() || *v < 1e-6 || *v > 1e6)
                || !m.scale.is_finite()
                || m.scale <= 0.0
                || m.scale > 1e6
                || m.center.iter().chain(&m.radial).chain(&m.tangential).any(|v| !v.is_finite() || v.abs() > 1e6)
            {
                return Err("invalid LCP camera model".into());
            }
        }
        Ok(())
    }
}

fn description(el: &El) -> &El {
    el.child("Description").unwrap_or(el)
}

fn field(el: &El, key: &str) -> Option<String> {
    let el = description(el);
    el.attr(key).map(str::to_owned).or_else(|| el.child_text(key).map(|v| v.into_owned()))
}

fn number(el: &El, key: &str, default: f64) -> Result<f64, String> {
    let Some(value) = field(el, key) else { return Ok(default) };
    value.trim().parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() <= 1e6).ok_or_else(|| format!("invalid LCP {key}"))
}

fn model(el: &El) -> Result<Model, String> {
    // EXIF FocalLength is millimetres, not a normalized intrinsic. Without sensor-format
    // metadata this bounded subset cannot derive it; reject rather than under-correct silently.
    if field(el, "FocalLengthX").is_none() || field(el, "FocalLengthY").is_none() {
        return Err("LCP models require explicit normalized FocalLengthX and FocalLengthY".into());
    }
    let out = Model {
        focal: [number(el, "FocalLengthX", 0.0)?, number(el, "FocalLengthY", 0.0)?],
        center: [number(el, "ImageXCenter", 0.5)?, number(el, "ImageYCenter", 0.5)?],
        radial: [number(el, "RadialDistortParam1", 0.0)?, number(el, "RadialDistortParam2", 0.0)?, number(el, "RadialDistortParam3", 0.0)?],
        tangential: [number(el, "TangentialDistortParam1", 0.0)?, number(el, "TangentialDistortParam2", 0.0)?],
        scale: number(el, "ScaleFactor", 1.0)?,
    };
    if out.focal.iter().any(|v| *v < 1e-6) || out.scale <= 0.0 {
        return Err("LCP focal lengths and scale must be positive".into());
    }
    Ok(out)
}

fn unique<'a>(root: &'a El, key: &str) -> Result<Option<&'a El>, String> {
    let mut found = root.descendants().filter(|e| e.name == key);
    let first = found.next();
    if found.next().is_some() {
        return Err(format!("multiple LCP {key} calibrations are unsupported"));
    }
    Ok(first)
}

fn correction_model(el: &El) -> bool {
    matches!(el.name.as_str(), "PerspectiveModel" | "VignetteModel" | "ChromaticGreenModel" | "ChromaticRedGreenModel" | "ChromaticBlueGreenModel")
}

fn calibration_entry(root: &El, depth: usize) -> Result<Option<&El>, String> {
    // Match the XML parser's depth bound even if this private walk gains another caller.
    if depth > MAX_DEPTH {
        return Err("LCP calibration nesting is too deep".into());
    }
    let mut entry = root.elements().any(correction_model).then_some(root);
    // Optional models inside a correction model belong to its enclosing calibration, not a new
    // entry. Other branches must still be visited to reject separate optional-only entries.
    for child in root.elements().filter(|el| !correction_model(el)) {
        if let Some(nested) = calibration_entry(child, depth + 1)? {
            if entry.is_some() {
                return Err("multiple LCP calibration entries are unsupported".into());
            }
            entry = Some(nested);
        }
    }
    Ok(entry)
}

/// Parse bounded XML without DTDs or external entities. Both RDF attributes and child
/// elements are accepted, independently of the namespace prefix chosen by the writer.
pub fn parse(bytes: &[u8]) -> Result<Profile, String> {
    let options = Options {
        limits: Limits { max_input: MAX_BYTES, max_depth: MAX_DEPTH, max_nodes: 16_384, max_elements: 8192, max_attrs: 64, max_attrs_total: 32_768 },
        strict: true,
        doctype: Doctype::Reject,
        unknown_entity: UnknownEntity::Error,
        ..Options::local()
    };
    let root = options.parse(bytes).map_err(|e| format!("invalid LCP XML: {e}"))?;
    if root.name != "CameraProfiles" || root.descendants().any(|e| e.name == "FisheyeModel") {
        return Err("expected a rectilinear LCP CameraProfiles document".into());
    }
    let entry = calibration_entry(&root, 0)?.ok_or("LCP has no calibration entry")?;
    let geometry = unique(entry, "PerspectiveModel")?.ok_or("LCP has no PerspectiveModel")?;
    let mut focal = 0.0;
    let mut name = "Lens profile".to_owned();
    // The calibration's EXIF focal length can be an attribute of an enclosing RDF description.
    for el in std::iter::once(&root).chain(root.descendants()) {
        if let Some(value) = field(el, "FocalLength") {
            let value = value.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0 && *v <= 1e6).ok_or("invalid LCP FocalLength")?;
            if focal != 0.0 && focal != value {
                return Err("multiple LCP focal lengths are unsupported".into());
            }
            focal = value;
        }
        if let Some(value) = field(el, "LensPrettyName") {
            name = value;
        }
    }
    let optional = |key| unique(entry, key)?.map(model).transpose();
    let vignette = unique(entry, "VignetteModel")?
        .map(|el| {
            let mut m = model(el)?;
            m.radial = [number(el, "VignetteModelParam1", 0.0)?, number(el, "VignetteModelParam2", 0.0)?, number(el, "VignetteModelParam3", 0.0)?];
            Ok::<_, String>(m)
        })
        .transpose()?;
    Ok(Profile {
        name,
        distortion: model(geometry)?,
        green: optional("ChromaticGreenModel")?,
        red: optional("ChromaticRedGreenModel")?,
        blue: optional("ChromaticBlueGreenModel")?,
        vignette,
    })
}

#[cfg(test)]
mod tests;
