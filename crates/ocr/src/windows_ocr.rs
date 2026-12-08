//! Windows OS-native OCR via `Windows.Media.Ocr` (WinRT).
//!
//! Available on Windows 10/11 with zero external binaries or bundled models; supports every
//! language pack installed in Windows Settings (including German, Arabic, CJK, etc.).

use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::core::HSTRING;

use super::{Line, OcrError, OcrImage, RecognizeOptions, Recognizer, Word};

/// Windows built-in `Windows.Media.Ocr` engine.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsOcr;

impl WindowsOcr {
    /// Create a handle to the Windows OCR engine.
    pub fn new() -> Self {
        Self
    }

    /// Normalize a BCP-47 tag (e.g. `"de-DE"`, `"ar-SA"`, `"zh-Hans-CN"`) to a short language
    /// code (`"de"`, `"ar"`, `"zh"`), matching the rest of `craft-ocr`.
    fn short_code(tag: &str) -> String {
        let lower = tag.trim().to_ascii_lowercase();
        lower.split('-').next().unwrap_or(&lower).to_string()
    }

    /// Find an installed Windows OCR `Language` matching `requested` (exact BCP-47 tag first,
    /// then primary subtag like `"de"` or `"ar"`), or fall back to English / user profile.
    fn resolve_language(requested: &str) -> Result<Language, OcrError> {
        let req = requested.trim().to_ascii_lowercase();
        let req_short = Self::short_code(&req);
        let available = OcrEngine::AvailableRecognizerLanguages()
            .map_err(|e| OcrError::Recognize(format!("listing Windows OCR languages failed: {e}")))?;

        let mut short_match: Option<Language> = None;
        let mut fallback: Option<Language> = None;
        for lang in &available {
            let Ok(tag) = lang.LanguageTag() else { continue };
            let tag_str = tag.to_string().to_ascii_lowercase();
            if tag_str == req {
                return Ok(lang);
            }
            if short_match.is_none() && Self::short_code(&tag_str) == req_short {
                short_match = Some(lang.clone());
            }
            if fallback.is_none() && Self::short_code(&tag_str) == "en" {
                fallback = Some(lang);
            }
        }
        if let Some(lang) = short_match.or(fallback) {
            return Ok(lang);
        }
        Language::CreateLanguage(&HSTRING::from(requested))
            .map_err(|e| OcrError::Recognize(format!("no Windows OCR language pack for '{requested}': {e}")))
    }
}

impl Recognizer for WindowsOcr {
    fn id(&self) -> &'static str {
        "windows-ocr"
    }

    fn available(&self) -> bool {
        !self.languages().is_empty()
    }

    fn languages(&self) -> Vec<(String, String)> {
        let Ok(langs) = OcrEngine::AvailableRecognizerLanguages() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for lang in &langs {
            let (Ok(tag), Ok(name)) = (lang.LanguageTag(), lang.DisplayName()) else {
                continue;
            };
            let code = Self::short_code(&tag.to_string());
            if !seen.contains(&code) {
                seen.push(code.clone());
                out.push((code, name.to_string()));
            }
        }
        out
    }

    fn recognize(&self, image: &OcrImage, options: &RecognizeOptions) -> Result<Vec<Line>, OcrError> {
        let lang = Self::resolve_language(&options.language)?;
        let engine = OcrEngine::TryCreateFromLanguage(&lang)
            .map_err(|e| OcrError::Recognize(format!("creating Windows OCR engine failed: {e}")))?;

        let buffer = CryptographicBuffer::CreateFromByteArray(image.rgba())
            .map_err(|e| OcrError::Recognize(format!("creating WinRT pixel buffer failed: {e}")))?;
        let width = i32::try_from(image.width()).map_err(|_| OcrError::ImageTooLarge)?;
        let height = i32::try_from(image.height()).map_err(|_| OcrError::ImageTooLarge)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Rgba8, width, height)
            .map_err(|e| OcrError::Recognize(format!("creating SoftwareBitmap failed: {e}")))?;

        let result = engine
            .RecognizeAsync(&bitmap)
            .and_then(|op| op.get())
            .map_err(|e| OcrError::Recognize(format!("Windows OCR failed: {e}")))?;

        let win_lines = result
            .Lines()
            .map_err(|e| OcrError::Recognize(format!("reading Windows OCR lines failed: {e}")))?;
        let mut lines = Vec::new();
        for win_line in &win_lines {
            let Ok(win_words) = win_line.Words() else { continue };
            let mut words = Vec::new();
            for win_word in &win_words {
                let (Ok(text), Ok(rect)) = (win_word.Text(), win_word.BoundingRect()) else {
                    continue;
                };
                let text = text.to_string();
                if text.is_empty() {
                    continue;
                }
                words.push(Word::new(
                    text,
                    [rect.X, rect.Y, rect.X + rect.Width, rect.Y + rect.Height],
                    self.id(),
                ));
            }
            if !words.is_empty() {
                lines.push(Line { words });
            }
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_ocr_lists_languages_and_reads_english() {
        let engine = WindowsOcr::new();
        let langs = engine.languages();
        if langs.is_empty() {
            eprintln!("skipped: no Windows OCR language packs installed");
            return;
        }
        assert!(engine.available());
        // Draw "HELLO WORLD" on a white canvas using the same helper pattern.
        let (w, h) = (320u32, 120u32);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        let glyphs: &[(char, [&str; 7])] = &[
            ('H', ["X...X", "X...X", "X...X", "XXXXX", "X...X", "X...X", "X...X"]),
            ('E', ["XXXXX", "X....", "X....", "XXXX.", "X....", "X....", "XXXXX"]),
            ('L', ["X....", "X....", "X....", "X....", "X....", "X....", "XXXXX"]),
            ('O', [".XXX.", "X...X", "X...X", "X...X", "X...X", "X...X", ".XXX."]),
            ('W', ["X...X", "X...X", "X...X", "X.X.X", "X.X.X", "XX.XX", "X...X"]),
            ('R', ["XXXX.", "X...X", "X...X", "XXXX.", "X.X..", "X..X.", "X...X"]),
            ('D', ["XXXX.", "X...X", "X...X", "X...X", "X...X", "X...X", "XXXX."]),
        ];
        let dot = 4u32;
        for (i, c) in "HELLO WORLD".chars().enumerate() {
            let Some((_, rows)) = glyphs.iter().find(|g| g.0 == c) else { continue };
            for (ry, row) in rows.iter().enumerate() {
                for (rx, b) in row.bytes().enumerate() {
                    if b != b'X' {
                        continue;
                    }
                    for dy in 0..dot {
                        for dx in 0..dot {
                            let x = 20 + (i as u32 * 6 + rx as u32) * dot + dx;
                            let y = 40 + ry as u32 * dot + dy;
                            let o = ((y * w + x) * 4) as usize;
                            rgba[o..o + 3].copy_from_slice(&[0, 0, 0]);
                        }
                    }
                }
            }
        }
        let img = OcrImage::new(w, h, rgba).unwrap();
        let lines = engine.recognize(&img, &RecognizeOptions::default()).unwrap();
        let text: Vec<String> = lines.iter().map(Line::text).collect();
        assert!(!text.is_empty(), "Windows OCR returned no text; langs={langs:?}");
    }
}
