use std::borrow::Cow;
use std::fmt::Write;

use super::{GlbWriteOptions, Image, KIND, Limits, Map, Resolver, Result, Scene, Value, Writer, image_format, json, uri_decode_strict};
use crate::{Error, malformed, too_large};

/// A glTF JSON document and the sidecars it references. The caller owns filesystem writes.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GltfFiles {
    /// The UTF-8 JSON to write to the `.gltf` document.
    pub json: Vec<u8>,
    /// The files referenced by the JSON's own buffers and images.
    pub sidecars: Vec<GltfSidecar>,
}

/// One generated file next to the glTF document.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GltfSidecar {
    /// The decoded, portable leaf filename, with no directory component.
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Encode the same scene contents as [`super::write_glb`] as glTF JSON and separate files.
///
/// Pass the intended document's UTF-8 file stem (without the `.gltf` suffix). The binary
/// buffer is named `<stem>.bin` if present. PNG, JPEG and WebP images use numbered filenames
/// derived from the stem, so duplicate or untrusted source names cannot alias generated files.
/// Keep all sidecars next to the JSON and retain their names.
///
/// Image bytes already in the scene take precedence. For a referenced image, the resolver is
/// passed its relative name as stored in the scene. This function performs no I/O. The resolver
/// is responsible for confining any lookup to the intended source. An unresolved image returns
/// [`Error::Missing`]. [`Limits::max_data_bytes`] covers the combined binary buffer and images.
pub fn write_gltf(scene: &Scene, limits: &Limits, file_stem: &str, resolve: Resolver<'_>) -> Result<GltfFiles> {
    write_gltf_with_options(scene, limits, file_stem, resolve, &GlbWriteOptions::default())
}

/// Write separate glTF files with explicit sampler filtering options.
pub fn write_gltf_with_options(
    scene: &Scene,
    limits: &Limits,
    file_stem: &str,
    resolve: Resolver<'_>,
    options: &GlbWriteOptions,
) -> Result<GltfFiles> {
    if !portable_component(file_stem) {
        return Err(malformed(KIND, "the document stem is not a portable filename component"));
    }
    let mut files = ExternalFiles { stem: file_stem, resolve, sidecars: Vec::new() };
    let (json, bin) = super::write_document(scene, limits, options, Some(&mut files))?;
    if !bin.is_empty() {
        let buffer_name = files.buffer_name();
        files.sidecars.push(GltfSidecar { name: buffer_name, bytes: bin });
    }
    Ok(GltfFiles { json, sidecars: files.sidecars })
}

pub(super) struct ExternalFiles<'stem, 'resolve> {
    stem: &'stem str,
    resolve: Resolver<'resolve>,
    sidecars: Vec<GltfSidecar>,
}

impl ExternalFiles<'_, '_> {
    fn buffer_name(&self) -> String {
        format!("{}.bin", self.stem)
    }

    pub(super) fn buffer_uri(&self) -> Result<String> {
        file_uri(&self.buffer_name())
    }

    pub(super) fn image(&mut self, image: &Image, writer: &mut Writer, out: &mut Map<String, Value>) -> Result<Option<String>> {
        let bytes: Cow<'_, [u8]> = match (&image.data, &image.uri) {
            (Some(bytes), _) => Cow::Borrowed(bytes),
            (None, Some(uri)) => {
                if !relative_image_name(uri) || (uri.contains('%') && !uri_decode_strict(uri).is_some_and(|name| relative_image_name(&name))) {
                    return Err(malformed(KIND, "an image reference is not a portable relative path"));
                }
                Cow::Owned((self.resolve)(uri).ok_or_else(|| Error::Missing(uri.clone()))?)
            }
            (None, None) => return Ok(None),
        };
        let remaining = writer
            .max_bytes
            .checked_sub(bytes.len())
            .filter(|remaining| *remaining >= writer.bin.len())
            .ok_or_else(|| too_large(KIND, "the binary buffer and images exceed the data limit"))?;
        let Some((mime, extension)) = image_format(&bytes) else {
            return Err(Error::Unsupported("glTF image data is not PNG, JPEG or WebP".into()));
        };
        let name = format!("{}-image-{}.{extension}", self.stem, self.sidecars.len() + 1);
        out.insert("uri".into(), json!(file_uri(&name)?));
        self.sidecars.push(GltfSidecar { name, bytes: bytes.into_owned() });
        writer.max_bytes = remaining;
        Ok(Some(mime.into()))
    }
}

fn relative_image_name(name: &str) -> bool {
    name.split('/').all(|component| component == "." || portable_component(component)) && name.rsplit('/').next().is_some_and(portable_component)
}

fn portable_component(name: &str) -> bool {
    if name.is_empty() || name.ends_with(['.', ' ']) || name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) {
        return false;
    }
    let device = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    !matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        && !matches!(
            device.strip_prefix("COM").or_else(|| device.strip_prefix("LPT")),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
}

/// RFC 3986 §2.3 unreserved bytes may appear verbatim in a relative URI.
fn file_uri(name: &str) -> Result<String> {
    if name.len() > 255 {
        return Err(too_large(KIND, "a generated filename is longer than 255 bytes"));
    }
    let mut uri = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}").map_err(|e| malformed(KIND, e))?;
        }
    }
    Ok(uri)
}

#[cfg(test)]
mod tests;
