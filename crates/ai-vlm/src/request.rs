//! Bounded image input. Every byte a caller hands the adapter is hostile until this module
//! has checked its length, format and declared media type.

use crate::error::VlmError;

/// The largest image one request may carry (16 MiB). A screenshot or phone photo fits; a
/// document scan is refused before it is encoded into a data URL.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// The longest prompt or schema the adapter sends (16 Ki characters).
pub const MAX_PROMPT_CHARS: usize = 16_384;
/// No side of a decoded image may exceed this many pixels.
pub const MAX_IMAGE_SIDE: u32 = 8192;
/// The most pixels a decoded image may have (64 megapixels).
pub const MAX_IMAGE_PIXELS: u64 = 64_000_000;

/// The image formats the adapter accepts. They are the formats a browser and every desktop
/// shell can show without a plugin, and the ones the OpenAI vision schema accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaType {
    Png,
    Jpeg,
    Webp,
}

impl MediaType {
    /// Parse an exact media type. Parameters (`; charset=…`) and aliases are refused: a
    /// recognizer should send what it means.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "image/png" => Some(MediaType::Png),
            "image/jpeg" => Some(MediaType::Jpeg),
            "image/webp" => Some(MediaType::Webp),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            MediaType::Png => "image/png",
            MediaType::Jpeg => "image/jpeg",
            MediaType::Webp => "image/webp",
        }
    }

    /// The format the bytes actually start with, if any of the accepted formats.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(MediaType::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(MediaType::Jpeg)
        } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(MediaType::Webp)
        } else {
            None
        }
    }
}

/// One image and the instruction that goes with it.
#[derive(Clone, Copy, Debug)]
pub struct VisionRequest<'a> {
    pub image: &'a [u8],
    pub media_type: &'a str,
    pub prompt: &'a str,
}

/// An image whose length, magic and declared media type all agree.
#[derive(Clone, Copy, Debug)]
pub struct ValidatedImage<'a> {
    pub bytes: &'a [u8],
    pub media_type: MediaType,
    pub prompt: &'a str,
}

impl<'a> VisionRequest<'a> {
    /// Check the request before a backend allocates, encodes or sends anything.
    ///
    /// The declared media type must match the bytes: an HTML file named `image/png` is refused,
    /// and so is a PNG claiming to be JPEG. The prompt is trimmed and bounded, and control
    /// characters other than tab and newline are removed by the caller-facing `clean_prompt`.
    pub fn validate(&self) -> Result<ValidatedImage<'a>, VlmError> {
        if self.image.is_empty() {
            return Err(VlmError::InvalidRequest("the image is empty".into()));
        }
        if self.image.len() > MAX_IMAGE_BYTES {
            return Err(VlmError::InvalidRequest(format!("the image is {} bytes; at most {MAX_IMAGE_BYTES} are accepted", self.image.len())));
        }
        let declared = MediaType::parse(self.media_type)
            .ok_or_else(|| VlmError::InvalidRequest(format!("'{}' is not image/png, image/jpeg or image/webp", self.media_type)))?;
        let actual = MediaType::sniff(self.image).ok_or_else(|| VlmError::InvalidRequest("the bytes are not a PNG, JPEG or WebP image".into()))?;
        if declared != actual {
            return Err(VlmError::InvalidRequest(format!("the bytes are {} but the request says {}", actual.as_str(), declared.as_str())));
        }
        let (width, height) =
            dimensions(self.image, actual).ok_or_else(|| VlmError::InvalidRequest("the image header does not state readable dimensions".into()))?;
        if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
            return Err(VlmError::InvalidRequest(format!("the image is {width}x{height} pixels; each side must be at most {MAX_IMAGE_SIDE}")));
        }
        let pixels = u64::from(width) * u64::from(height);
        if pixels > MAX_IMAGE_PIXELS {
            return Err(VlmError::InvalidRequest(format!(
                "the image is {width}x{height} ({pixels} pixels); at most {MAX_IMAGE_PIXELS} pixels are accepted"
            )));
        }
        let prompt = self.prompt.trim();
        if prompt.is_empty() {
            return Err(VlmError::InvalidRequest("the prompt is empty".into()));
        }
        if prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(VlmError::InvalidRequest(format!("the prompt is longer than {MAX_PROMPT_CHARS} characters")));
        }
        Ok(ValidatedImage { bytes: self.image, media_type: actual, prompt })
    }
}

/// The pixel size an image header declares, read without decoding the image. `None` when the
/// header is too short or damaged to state it.
fn dimensions(bytes: &[u8], media_type: MediaType) -> Option<(u32, u32)> {
    match media_type {
        MediaType::Png => png_dimensions(bytes),
        MediaType::Jpeg => jpeg_dimensions(bytes),
        MediaType::Webp => webp_dimensions(bytes),
    }
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // signature (8), chunk length (4), "IHDR" (4), width (4), height (4)
    if bytes.len() < 24 || bytes.get(12..16) != Some(b"IHDR".as_slice()) {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.first() != Some(&0xFF) || bytes.get(1) != Some(&0xD8) {
        return None;
    }
    let mut index = 2usize;
    while index + 4 <= bytes.len() {
        if bytes[index] != 0xFF {
            return None;
        }
        // A marker may be preceded by fill bytes.
        let mut marker_index = index + 1;
        while bytes.get(marker_index) == Some(&0xFF) {
            marker_index += 1;
        }
        let marker = *bytes.get(marker_index)?;
        index = marker_index + 1;
        match marker {
            // Standalone markers carry no length.
            0x01 | 0xD0..=0xD7 | 0xD8 => continue,
            // End of image, or the scan data began before any frame header.
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes([*bytes.get(index)?, *bytes.get(index + 1)?]));
        if length < 2 || index + length > bytes.len() {
            return None;
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            // precision (1), height (2), width (2)
            if length < 7 {
                return None;
            }
            let height = u32::from(u16::from_be_bytes([*bytes.get(index + 3)?, *bytes.get(index + 4)?]));
            let width = u32::from(u16::from_be_bytes([*bytes.get(index + 5)?, *bytes.get(index + 6)?]));
            return (width > 0 && height > 0).then_some((width, height));
        }
        index += length;
    }
    None
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 20 || bytes.get(0..4) != Some(b"RIFF".as_slice()) || bytes.get(8..12) != Some(b"WEBP".as_slice()) {
        return None;
    }
    let mut index = 12usize;
    while index + 8 <= bytes.len() {
        let fourcc = bytes.get(index..index + 4)?;
        let size = usize::try_from(u32::from_le_bytes(bytes.get(index + 4..index + 8)?.try_into().ok()?)).ok()?;
        let data_start = index.checked_add(8)?;
        let data_end = data_start.checked_add(size)?;
        let data = bytes.get(data_start..data_end)?;
        let found = if fourcc == b"VP8X".as_slice() {
            // flags (1), reserved (3), canvas width-1 (3, little-endian), canvas height-1 (3)
            if data.len() < 10 {
                return None;
            }
            let width = 1 + u32::from_le_bytes([*data.get(4)?, *data.get(5)?, *data.get(6)?, 0]);
            let height = 1 + u32::from_le_bytes([*data.get(7)?, *data.get(8)?, *data.get(9)?, 0]);
            Some((width, height))
        } else if fourcc == b"VP8L".as_slice() {
            // signature 0x2F, then 14 bits width-1 and 14 bits height-1, little-endian
            if data.len() < 5 || data[0] != 0x2F {
                return None;
            }
            let bits = u32::from_le_bytes(data.get(1..5)?.try_into().ok()?);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        } else if fourcc == b"VP8 ".as_slice() {
            // frame tag (3), start code 9D 01 2A, 14-bit width, 14-bit height (little-endian)
            if data.len() < 10 || data.get(3..6) != Some(&[0x9D, 0x01, 0x2A][..]) {
                return None;
            }
            let width = u32::from(u16::from_le_bytes([*data.get(6)?, *data.get(7)?]) & 0x3FFF);
            let height = u32::from(u16::from_le_bytes([*data.get(8)?, *data.get(9)?]) & 0x3FFF);
            Some((width, height))
        } else {
            None
        };
        if let Some((width, height)) = found {
            return (width > 0 && height > 0).then_some((width, height));
        }
        index = data_end.checked_add(size & 1)?;
    }
    None
}

/// Replace control characters (except tab, newline and carriage return) with spaces, trim, and
/// bound the result. Model output is untrusted too: callers that place it in a workbook should
/// use this before showing or storing it.
pub fn clean_text(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_chars));
    for (used, ch) in text.chars().enumerate() {
        if used >= max_chars {
            break;
        }
        out.push(if ch.is_control() && ch != '\n' && ch != '\r' && ch != '\t' { ' ' } else { ch });
    }
    out.trim().to_string()
}

/// The most characters a recognizer answer may contain before it is truncated (1 Mi).
pub const MAX_ANSWER_CHARS: usize = 1_048_576;

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        bytes.extend_from_slice(&[0u8; 14]);
        bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&[0u8; 12]);
        bytes
    }

    fn webp(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(b"VP8X");
        bytes.extend_from_slice(&10u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        bytes.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
        bytes.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
        bytes
    }

    fn validate<'a>(bytes: &'a [u8], media_type: &'a str) -> Result<ValidatedImage<'a>, VlmError> {
        VisionRequest { image: bytes, media_type, prompt: "read the table" }.validate()
    }

    #[test]
    fn a_small_image_of_each_format_is_accepted() {
        assert!(validate(&png(100, 50), "image/png").is_ok());
        assert!(validate(&jpeg(100, 50), "image/jpeg").is_ok());
        assert!(validate(&webp(100, 50), "image/webp").is_ok());
    }

    #[test]
    fn the_documented_dimension_limits_are_enforced() {
        // A long, thin image breaks the side limit even though its bytes fit easily.
        let tall = png(9000, 1);
        assert!(validate(&tall, "image/png").is_err());
        // 8192 x 8192 is 67,108,864 pixels, above the 64,000,000 pixel limit.
        let square = png(8192, 8192);
        assert!(validate(&square, "image/png").is_err());
        // Exactly 64,000,000 pixels is accepted, and so is the largest allowed side.
        let boundary = png(8000, 8000);
        assert!(validate(&boundary, "image/png").is_ok());
        let wide = png(8192, 1);
        assert!(validate(&wide, "image/png").is_ok());
    }

    #[test]
    fn an_image_without_a_readable_header_is_refused() {
        let magic_only = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert!(validate(&magic_only, "image/png").is_err());
    }

    #[test]
    fn a_webp_chunk_that_claims_to_run_past_the_end_is_refused() {
        let mut bytes = webp(10, 10);
        bytes[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(validate(&bytes, "image/webp").is_err());
    }
}
