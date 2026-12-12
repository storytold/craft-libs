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
            return Err(VlmError::InvalidRequest(format!(
                "the image is {} bytes; at most {MAX_IMAGE_BYTES} are accepted",
                self.image.len()
            )));
        }
        let declared = MediaType::parse(self.media_type)
            .ok_or_else(|| VlmError::InvalidRequest(format!("'{}' is not image/png, image/jpeg or image/webp", self.media_type)))?;
        let actual = MediaType::sniff(self.image)
            .ok_or_else(|| VlmError::InvalidRequest("the bytes are not a PNG, JPEG or WebP image".into()))?;
        if declared != actual {
            return Err(VlmError::InvalidRequest(format!(
                "the bytes are {} but the request says {}",
                actual.as_str(),
                declared.as_str()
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
