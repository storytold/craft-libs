//! Exchange a single embedded PNG without flattening richer clipboard artwork.

use kurbo::{Affine, Rect, Size};

use crate::model::{BlendMode, Generator, Image, Node, NodeId, NodeKind};
use crate::{Decoded, Payload};

/// A PNG image and its placement in source-page points.
#[derive(Debug, PartialEq)]
pub struct PngImage<'a> {
    /// Encoded PNG, including any embedded color profile.
    pub bytes: &'a [u8],
    /// Pixel dimensions declared by the source. Check them when decoding the PNG.
    pub pixels: [u32; 2],
    /// Maps image pixels into source-page points.
    pub transform: Affine,
    /// Its name in the source document.
    pub name: &'a str,
}

fn pixel_rect([width, height]: [u32; 2]) -> Rect {
    Rect::from_origin_size((0.0, 0.0), Size::new(f64::from(width), f64::from(height)))
}

/// Build the clipboard payload for a PNG encoded by the caller. The image's transform preserves
/// the source's position and scale. Pass the payload to [`crate::bundle::encode`] with clipboard limits.
pub fn payload(generator: Generator, name: String, png: Vec<u8>, pixels: [u32; 2], transform: Affine) -> Payload {
    let [width, height] = pixels;
    let mut payload = Payload::new(generator);
    payload.bounds = Some(transform.transform_rect_bbox(pixel_rect(pixels)));
    let asset = payload.assets.add("image/png", png);
    let mut node = Node::new(NodeId(1), NodeKind::Image(Image::new(asset, width, height)));
    node.name = name;
    node.transform = Some(transform);
    payload.nodes.push(node);
    payload
}

/// Return the PNG when the payload can be represented by one unmodified image. The caller
/// can use another clipboard flavour for artwork with effects, masks, links or other objects.
pub fn exact_png(decoded: &Decoded) -> Option<PngImage<'_>> {
    if !decoded.report.is_empty() || !decoded.payload.inline_tables.is_empty() {
        return None;
    }
    let [node] = decoded.payload.nodes.as_slice() else { return None };
    let NodeKind::Image(image) = &node.kind else { return None };
    if !node.visible
        || node.locked
        || node.opacity != 1.0
        || node.blend != BlendMode::Normal
        || node.fallback.is_some()
        || image.clip.is_some()
        || image.link.is_some()
    {
        return None;
    }
    let png = decoded.payload.assets.get(image.asset)?;
    let transform = node.transform.unwrap_or(Affine::IDENTITY);
    if png.mime != "image/png" || image.width == 0 || image.height == 0 || !transform.determinant().is_normal() {
        return None;
    }
    Some(PngImage { bytes: &png.bytes, pixels: [image.width, image.height], transform, name: &node.name })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, bundle};

    #[test]
    fn png_bytes_and_pixel_placement_survive_a_clipboard_round_trip() -> Result<(), crate::Error> {
        let bytes = crate::fixtures::PNG_1X1;
        let transform = Affine::translate((12.0, 24.0)) * Affine::scale(0.5);
        let payload = payload(Generator { app: "PhotoCraft".into(), version: "1".into() }, "Artwork".into(), bytes.to_vec(), [1, 1], transform);
        assert_eq!(payload.bounds, Some(Rect::new(12.0, 24.0, 12.5, 24.5)));
        let wire = bundle::encode(&payload, &Limits::DEFAULT)?;
        let decoded = bundle::decode(&wire, &Limits::DEFAULT)?;
        assert_eq!(exact_png(&decoded), Some(PngImage { bytes, pixels: [1, 1], transform, name: "Artwork" }));

        let mut faded = decoded;
        faded.payload.nodes[0].opacity = 0.5;
        assert!(exact_png(&faded).is_none());
        Ok(())
    }
}
