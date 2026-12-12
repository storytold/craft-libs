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

    /// Normalize a BCP-47 tag (e.g. `"de-DE"`, `"ar-SA"`, `"nb-NO"`, `"zh-Hans-CN"`, `"zh-Hant-TW"`)
    /// to the crate's language code, preserving Chinese script distinctions (`"zh"` vs `"zh-hant"`)
    /// and mapping Norwegian Bokmål/Nynorsk (`"nb"`/`"nn"`) to `"no"`.
    fn canonical_code(tag: &str) -> String {
        let lower = tag.trim().to_ascii_lowercase();
        let mut parts = lower.split('-');
        let primary = parts.next().unwrap_or(&lower);
        if primary == "zh" {
            for sub in parts {
                if matches!(sub, "hant" | "tw" | "hk" | "mo") {
                    return "zh-hant".to_string();
                }
                if matches!(sub, "hans" | "cn" | "sg") {
                    return "zh".to_string();
                }
            }
        }
        if matches!(primary, "nb" | "nn") {
            return "no".to_string();
        }
        primary.to_string()
    }

    /// Find an installed Windows OCR `Language` matching `requested` (exact BCP-47 tag first,
    /// then canonical code such as `"zh-hant"` / `"de"` / `"ar"` / `"no"`, then non-Chinese
    /// primary subtag), falling back to an installed English pack or `Language::CreateLanguage`.
    fn resolve_language(requested: &str) -> Result<Language, OcrError> {
        let req = requested.trim().to_ascii_lowercase();
        let req_canon = Self::canonical_code(&req);
        let req_primary = req.split('-').next().unwrap_or(&req);
        let available = OcrEngine::AvailableRecognizerLanguages()
            .map_err(|e| OcrError::Recognize(format!("listing Windows OCR languages failed: {e}")))?;

        let mut canon_match: Option<Language> = None;
        let mut primary_match: Option<Language> = None;
        let mut fallback: Option<Language> = None;
        for lang in &available {
            let Ok(tag) = lang.LanguageTag() else { continue };
            let tag_str = tag.to_string().to_ascii_lowercase();
            if tag_str == req {
                return Ok(lang);
            }
            if canon_match.is_none() && Self::canonical_code(&tag_str) == req_canon {
                canon_match = Some(lang.clone());
            }
            let tag_primary = tag_str.split('-').next().unwrap_or(&tag_str);
            // Never cross-match Chinese scripts (Simplified vs Traditional) by primary subtag.
            if primary_match.is_none() && req_primary != "zh" && tag_primary == req_primary {
                primary_match = Some(lang.clone());
            }
            if fallback.is_none() && tag_primary == "en" {
                fallback = Some(lang);
            }
        }
        if let Some(lang) = canon_match.or(primary_match).or(fallback) {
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
            let code = Self::canonical_code(&tag.to_string());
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

        let mut bgra = Vec::with_capacity(image.rgba().len());
        for px in image.rgba().as_chunks::<4>().0 {
            bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        let buffer = CryptographicBuffer::CreateFromByteArray(&bgra)
            .map_err(|e| OcrError::Recognize(format!("creating WinRT pixel buffer failed: {e}")))?;
        let width = i32::try_from(image.width()).map_err(|_| OcrError::ImageTooLarge)?;
        let height = i32::try_from(image.height()).map_err(|_| OcrError::ImageTooLarge)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width, height)
            .map_err(|e| OcrError::Recognize(format!("creating SoftwareBitmap failed: {e}")))?;

        let result = engine
            .RecognizeAsync(&bitmap)
            .and_then(|op| op.join())
            .map_err(|e| OcrError::Recognize(format!("Windows OCR failed: {e}")))?;

        let win_lines = result
            .Lines()
            .map_err(|e| OcrError::Recognize(format!("reading Windows OCR lines failed: {e}")))?;
        let mut lines = Vec::new();
        for win_line in &win_lines {
            let win_words = win_line
                .Words()
                .map_err(|e| OcrError::Recognize(format!("reading Windows OCR words failed: {e}")))?;
            let mut words = Vec::new();
            for win_word in &win_words {
                let text = win_word
                    .Text()
                    .map_err(|e| OcrError::Recognize(format!("reading Windows OCR word text failed: {e}")))?
                    .to_string();
                let rect = win_word
                    .BoundingRect()
                    .map_err(|e| OcrError::Recognize(format!("reading Windows OCR word bounds failed: {e}")))?;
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
    fn canonical_code_preserves_chinese_script() {
        assert_eq!(WindowsOcr::canonical_code("zh-Hans-CN"), "zh");
        assert_eq!(WindowsOcr::canonical_code("zh-Hant-TW"), "zh-hant");
        assert_eq!(WindowsOcr::canonical_code("zh-HK"), "zh-hant");
        assert_eq!(WindowsOcr::canonical_code("nb-NO"), "no");
        assert_eq!(WindowsOcr::canonical_code("nn-NO"), "no");
        assert_eq!(WindowsOcr::canonical_code("de-DE"), "de");
        assert_eq!(WindowsOcr::canonical_code("ar-SA"), "ar");
    }

    #[test]
    fn windows_ocr_lists_languages_and_reads_english() {
        let engine = WindowsOcr::new();
        let langs = engine.languages();
        if langs.is_empty() {
            eprintln!("skipped: no Windows OCR language packs installed");
            return;
        }
        assert!(engine.available());
        if !langs.iter().any(|(c, _)| c == "en") {
            eprintln!("skipped: English Windows OCR language pack not installed (langs={langs:?})");
            return;
        }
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
