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

    /// Target `(width, height)` within `max_dim` and the `(scale_x, scale_y)` factors that map
    /// recognized coordinates back to `(src_w, src_h)`.
    fn fit_dimensions(src_w: u32, src_h: u32, max_dim: u32) -> Result<(u32, u32, f32, f32), OcrError> {
        if max_dim == 0 {
            return Err(OcrError::Recognize("Windows OCR reported MaxImageDimension == 0".into()));
        }
        if src_w <= max_dim && src_h <= max_dim {
            return Ok((src_w, src_h, 1.0, 1.0));
        }
        let scale = (f64::from(max_dim) / f64::from(src_w)).min(f64::from(max_dim) / f64::from(src_h));
        let dst_w = ((f64::from(src_w) * scale).floor() as u32).clamp(1, max_dim);
        let dst_h = ((f64::from(src_h) * scale).floor() as u32).clamp(1, max_dim);
        Ok((dst_w, dst_h, src_w as f32 / dst_w as f32, src_h as f32 / dst_h as f32))
    }

    /// Convert `image` to BGRA8, downsampling via box-averaging into `(dst_w, dst_h)` when scaled
    /// so oversized images never allocate a full-size BGRA buffer.
    fn to_bgra(image: &OcrImage, dst_w: u32, dst_h: u32) -> Vec<u8> {
        let (src_w, src_h) = (image.width(), image.height());
        let src = image.rgba();
        let mut bgra = Vec::with_capacity((dst_w as usize) * (dst_h as usize) * 4);
        if dst_w == src_w && dst_h == src_h {
            for px in src.as_chunks::<4>().0 {
                bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            return bgra;
        }
        for dy in 0..dst_h {
            let y0 = ((u64::from(dy) * u64::from(src_h)) / u64::from(dst_h)) as u32;
            let y1 = (((u64::from(dy + 1) * u64::from(src_h)) / u64::from(dst_h)) as u32).max(y0 + 1).min(src_h);
            for dx in 0..dst_w {
                let x0 = ((u64::from(dx) * u64::from(src_w)) / u64::from(dst_w)) as u32;
                let x1 = (((u64::from(dx + 1) * u64::from(src_w)) / u64::from(dst_w)) as u32).max(x0 + 1).min(src_w);
                let (mut r, mut g, mut b, mut a, mut count) = (0u32, 0u32, 0u32, 0u32, 0u32);
                for sy in y0..y1 {
                    let row = (sy as usize) * (src_w as usize) * 4;
                    for sx in x0..x1 {
                        let off = row + (sx as usize) * 4;
                        r += u32::from(src[off]);
                        g += u32::from(src[off + 1]);
                        b += u32::from(src[off + 2]);
                        a += u32::from(src[off + 3]);
                        count += 1;
                    }
                }
                bgra.extend_from_slice(&[(b / count) as u8, (g / count) as u8, (r / count) as u8, (a / count) as u8]);
            }
        }
        bgra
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
        let available =
            OcrEngine::AvailableRecognizerLanguages().map_err(|e| OcrError::Recognize(format!("listing Windows OCR languages failed: {e}")))?;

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
    /// Recognize text while enforcing `max_dim` (WinRT's `OcrEngine::MaxImageDimension`) before
    /// allocating any BGRA buffer.
    fn recognize_with_limit(&self, image: &OcrImage, options: &RecognizeOptions, max_dim: u32) -> Result<Vec<Line>, OcrError> {
        let (dst_w, dst_h, scale_x, scale_y) = Self::fit_dimensions(image.width(), image.height(), max_dim)?;
        let width = i32::try_from(dst_w).map_err(|_| OcrError::ImageTooLarge)?;
        let height = i32::try_from(dst_h).map_err(|_| OcrError::ImageTooLarge)?;

        let lang = Self::resolve_language(&options.language)?;
        let engine = OcrEngine::TryCreateFromLanguage(&lang).map_err(|e| OcrError::Recognize(format!("creating Windows OCR engine failed: {e}")))?;

        let bgra = Self::to_bgra(image, dst_w, dst_h);
        let buffer =
            CryptographicBuffer::CreateFromByteArray(&bgra).map_err(|e| OcrError::Recognize(format!("creating WinRT pixel buffer failed: {e}")))?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width, height)
            .map_err(|e| OcrError::Recognize(format!("creating SoftwareBitmap failed: {e}")))?;

        let result = engine.RecognizeAsync(&bitmap).and_then(|op| op.join()).map_err(|e| OcrError::Recognize(format!("Windows OCR failed: {e}")))?;

        let win_lines = result.Lines().map_err(|e| OcrError::Recognize(format!("reading Windows OCR lines failed: {e}")))?;
        let mut lines = Vec::new();
        for win_line in &win_lines {
            let win_words = win_line.Words().map_err(|e| OcrError::Recognize(format!("reading Windows OCR words failed: {e}")))?;
            let mut words = Vec::new();
            for win_word in &win_words {
                let text = win_word.Text().map_err(|e| OcrError::Recognize(format!("reading Windows OCR word text failed: {e}")))?.to_string();
                let rect = win_word.BoundingRect().map_err(|e| OcrError::Recognize(format!("reading Windows OCR word bounds failed: {e}")))?;
                if text.is_empty() {
                    continue;
                }
                let x0 = rect.X * scale_x;
                let y0 = rect.Y * scale_y;
                let x1 = (rect.X + rect.Width) * scale_x;
                let y1 = (rect.Y + rect.Height) * scale_y;
                words.push(Word::new(text, [x0, y0, x1, y1], self.id()));
            }
            if !words.is_empty() {
                lines.push(Line { words });
            }
        }
        Ok(lines)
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
        let max_dim =
            OcrEngine::MaxImageDimension().map_err(|e| OcrError::Recognize(format!("querying Windows OCR MaxImageDimension failed: {e}")))?;
        self.recognize_with_limit(image, options, max_dim)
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
        eprintln!("windows_ocr_lists_languages_and_reads_english: langs={langs:?}, text={text:?}");
        assert!(!text.is_empty(), "Windows OCR returned no text; langs={langs:?}");
    }

    #[test]
    fn fit_dimensions_respects_max_dimension_boundary() {
        assert_eq!(WindowsOcr::fit_dimensions(2600, 1200, 2600).unwrap(), (2600, 1200, 1.0, 1.0));
        let (dw, dh, sx, sy) = WindowsOcr::fit_dimensions(2601, 1300, 2600).unwrap();
        assert!(dw <= 2600 && dh <= 2600, "scaled ({dw}x{dh}) must fit max_dim");
        assert!((dw as f32 * sx - 2601.0).abs() < 1e-3);
        assert!((dh as f32 * sy - 1300.0).abs() < 1e-3);
        assert!(WindowsOcr::fit_dimensions(100, 100, 0).is_err());
    }

    #[test]
    fn windows_ocr_handles_image_at_and_above_max_dimension() {
        let engine = WindowsOcr::new();
        let langs = engine.languages();
        if !langs.iter().any(|(c, _)| c == "en") {
            eprintln!("skipped: English Windows OCR language pack not installed (langs={langs:?})");
            return;
        }
        let max_dim = OcrEngine::MaxImageDimension().unwrap();
        assert!(max_dim > 0, "expected positive Windows OCR MaxImageDimension");

        let render_text = |w: u32, h: u32, origin_x: u32, origin_y: u32, dot: u32, phrase: &str| -> OcrImage {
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
            for (i, c) in phrase.chars().enumerate() {
                let Some((_, rows)) = glyphs.iter().find(|g| g.0 == c) else { continue };
                for (ry, row) in rows.iter().enumerate() {
                    for (rx, b) in row.bytes().enumerate() {
                        if b != b'X' {
                            continue;
                        }
                        for dy in 0..dot {
                            for dx in 0..dot {
                                let x = origin_x + (i as u32 * 6 + rx as u32) * dot + dx;
                                let y = origin_y + ry as u32 * dot + dy;
                                let o = ((y * w + x) * 4) as usize;
                                rgba[o..o + 3].copy_from_slice(&[0, 0, 0]);
                            }
                        }
                    }
                }
            }
            OcrImage::new(w, h, rgba).unwrap()
        };

        // Exact boundary: width == limit (unscaled)
        let limit = 500u32.min(max_dim);
        let at_limit = render_text(limit, 160, 20, 40, 4, "HELLO WORLD");
        let at_lines = engine.recognize_with_limit(&at_limit, &RecognizeOptions::default(), limit).unwrap();
        assert!(!at_lines.is_empty(), "expected OCR text at limit={limit}");

        // Above boundary: width == limit * 2, text placed past `limit` to verify coordinate rescaling
        let over_w = limit * 2;
        let origin_x = limit + 20;
        let over_limit = render_text(over_w, 240, origin_x, 60, 7, "HELLO WORLD");
        let over_lines = engine.recognize_with_limit(&over_limit, &RecognizeOptions::default(), limit).unwrap();
        assert!(!over_lines.is_empty(), "expected OCR text above limit={limit} (w={over_w})");
        let first_word = &over_lines[0].words[0];
        assert!(
            first_word.rect[0] >= (origin_x as f32) * 0.85 && first_word.rect[2] <= over_w as f32,
            "expected rescaled word box near x={origin_x}..{over_w}, got {:?}",
            first_word.rect
        );
        eprintln!(
            "windows_ocr_handles_image_at_and_above_max_dimension: engine_max_dim={max_dim}, limit={limit}, over_w={over_w}, text={:?} rect={:?}",
            over_lines.iter().map(Line::text).collect::<Vec<_>>(),
            first_word.rect
        );

        // Public recognize() at the 10,000-pixel MAX_SIDE boundary with text near the far right edge,
        // and OcrImage::new rejecting 10,001 pixels with ImageTooLarge.
        let over_cap = crate::MAX_SIDE + 1;
        assert!(matches!(OcrImage::new(over_cap, 64, vec![255u8; (over_cap as usize) * 64 * 4]), Err(OcrError::ImageTooLarge)));
        let wide_origin_x = crate::MAX_SIDE - 1000;
        let wide = render_text(crate::MAX_SIDE, 200, wide_origin_x, 50, 12, "HELLO WORLD");
        let wide_lines = engine.recognize(&wide, &RecognizeOptions::default()).unwrap();
        assert!(!wide_lines.is_empty(), "expected public recognize() OCR text at width={}", crate::MAX_SIDE);
        let wide_word = &wide_lines[0].words[0];
        assert!(
            wide_word.rect[0] >= (wide_origin_x as f32) * 0.9 && wide_word.rect[2] <= crate::MAX_SIDE as f32,
            "expected far-edge word box near x={wide_origin_x}..{}, got {:?}",
            crate::MAX_SIDE,
            wide_word.rect
        );
        eprintln!(
            "windows_ocr_public_recognize_at_10000px: width={}, text={:?} rect={:?}",
            crate::MAX_SIDE,
            wide_lines.iter().map(Line::text).collect::<Vec<_>>(),
            wide_word.rect
        );
    }
}
