//! craft-ocr — shared optical character recognition across ArtCraft apps.
//!
//! The caller renders or supplies an RGBA8 raster ([`OcrImage`]) and hands it to a
//! [`Recognizer`]. Multiple engines share one trait:
//! - [`OcrsRecognizer`]: pure-Rust `ocrs` engine with pre-trained ONNX/RTen models (Latin).
//! - `tesseract::TesseractCli` (non-wasm32): external `tesseract` binary supporting multi-script
//!   recognition (German, Arabic, CJK, etc.).
//! - `merge` combines two engines' readings (ROVER), and `preprocess` cleans up scanned rasters
//!   between rendering and recognition.

pub mod confidence;
pub mod languages;
pub mod merge;
mod ocrs;
mod pitch;
pub mod preprocess;
#[cfg(not(target_arch = "wasm32"))]
pub mod tesseract;
mod tiles;
#[cfg(windows)]
pub mod windows_ocr;

pub use confidence::{ConfidenceBand, band_for, is_suspect, low_confidence};
pub use merge::{MergeStrategy, StrategyOutcome, mean_confidence, recognize_with_strategy, rover_merge};
pub use ocrs::{
    ALPHABET, DETECTION_MODEL, DETECTION_MODEL_SHA256, LANGUAGES, MODEL_PAIRS, Models, Ocr, OcrsRecognizer, RECOGNITION_MODEL,
    RECOGNITION_MODEL_SHA256,
};

/// Hard cap on either side of an image any code in this crate will touch, in pixels; larger
/// images are rejected with [`OcrError::ImageTooLarge`] instead of being processed.
pub const MAX_SIDE: u32 = 10_000;

/// Hard cap on an image's TOTAL area, in pixels (64 MP): sides under [`MAX_SIDE`] can still
/// multiply out to a raster no engine should have to read; larger images are rejected with
/// [`OcrError::ImageTooLarge`] instead of being processed.
pub const MAX_PIXELS: u32 = 64_000_000;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OcrError {
    #[error("the text recognition models are not installed (reinstall the app, or set PDFCRAFT_MODELS to the folder that holds them)")]
    NoModels,
    #[error("loading {0}: {1}")]
    Load(String, String),
    #[error("text recognition failed: {0}")]
    Recognize(String),
    #[error("the image is empty")]
    EmptyImage,
    #[error("the image is larger than the {MAX_SIDE}-pixel side or {MAX_PIXELS}-pixel limit")]
    ImageTooLarge,
    #[error("the image buffer holds {got} bytes, expected {want} for {width}x{height} RGBA")]
    ImageSize { got: usize, want: usize, width: u32, height: u32 },
    #[error("the tesseract program is not available: {0}")]
    NoTesseract(String),
    #[error("tesseract did not finish within {0} seconds")]
    Timeout(u64),
    #[error("tesseract produced more than {0} bytes of output")]
    OutputTooLarge(u64),
    #[error("tesseract failed: {0}")]
    Process(String),
}

/// An RGBA8 raster, row-major, top-left origin: what the engines read. The fields are private
/// so the invariants (non-zero, capped, exactly `width * height * 4` bytes) hold by
/// construction: an [`OcrImage`] in hand has always been validated, whatever produced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl OcrImage {
    /// Validate the sides ([`MAX_SIDE`]) and total area ([`MAX_PIXELS`]) and that `rgba` holds
    /// exactly `width * height * 4` bytes (checked arithmetic; the counts come from documents,
    /// so they are untrusted).
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<OcrImage, OcrError> {
        if width == 0 || height == 0 {
            return Err(OcrError::EmptyImage);
        }
        if width > MAX_SIDE || height > MAX_SIDE {
            return Err(OcrError::ImageTooLarge);
        }
        let pixels = (width as usize).checked_mul(height as usize).ok_or(OcrError::ImageTooLarge)?;
        if pixels > MAX_PIXELS as usize {
            return Err(OcrError::ImageTooLarge);
        }
        match pixels.checked_mul(4) {
            Some(want) if rgba.len() == want => Ok(OcrImage { width, height, rgba }),
            Some(want) => Err(OcrError::ImageSize { got: rgba.len(), want, width, height }),
            None => Err(OcrError::ImageTooLarge),
        }
    }

    /// The image's width, in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The image's height, in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The RGBA bytes, row-major, exactly `width * height * 4` of them.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// The smallest side, in pixels.
    pub fn min_side(&self) -> u32 {
        self.width.min(self.height)
    }

    /// One RGBA byte at integer pixel (`x`, `y`); positions outside the image clamp to the
    /// nearest edge (returning `255` only if the image is empty or `ch > 3`). Only whole-pixel
    /// positions and channel 0–3 make sense; anything else reads clamped.
    pub fn byte(&self, x: f64, y: f64, ch: usize) -> u8 {
        let stride = self.width as usize * 4;
        if stride == 0 || self.height == 0 || ch > 3 {
            return 255;
        }
        let xi = (x.round().max(0.0) as usize).min(self.width as usize - 1);
        let yi = (y.round().max(0.0) as usize).min(self.height as usize - 1);
        self.rgba.get(yi * stride + xi * 4 + ch).copied().unwrap_or(255)
    }

    /// The grayscale value of the pixel at (`x`, `y`), 0 (ink) … 255 (paper), with the borders
    /// clamped (edges replicate). `None` only when the image is empty.
    pub fn gray(&self, x: i64, y: i64) -> Option<u8> {
        let x = x.clamp(0, self.width as i64 - 1);
        let y = y.clamp(0, self.height as i64 - 1);
        let row = y as usize * self.width as usize * 4;
        let o = row + x as usize * 4;
        let px = self.rgba.get(o..o + 4)?;
        Some(((299 * px[0] as u32 + 587 * px[1] as u32 + 114 * px[2] as u32) / 1000) as u8)
    }
}

/// How a word's baseline runs inside its box: upright (`Across`), or turned a quarter (`Down`
/// or `Up`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordDirection {
    /// Upright, the letters' tops up: left-to-right text reads left to right along the box's
    /// bottom edge.
    #[default]
    Across,
    /// Turned a quarter clockwise, the letters' tops toward the right: left-to-right text reads
    /// top to bottom along the box's left edge.
    Down,
    /// Turned a quarter counter-clockwise, the letters' tops toward the left: left-to-right
    /// text reads bottom to top along the box's right edge.
    Up,
}

/// A recognised word: its text and its box in image pixels `[left, top, right, bottom]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
    /// How the word is turned inside `rect` (upright unless the engine says otherwise).
    pub direction: WordDirection,
    /// How sure the engine is, 0–100, when it reports a confidence at all (`None`: the ocrs
    /// engine does not).
    pub confidence: Option<f32>,
    /// Which engine read this word: the recogniser's [`Recognizer::id`], or `"ROVER"` when two
    /// engines were merged and the surviving text is the merged choice.
    pub source: String,
}

impl Word {
    pub fn new(text: impl Into<String>, rect: [f32; 4], source: &str) -> Word {
        Word { text: text.into(), rect, direction: WordDirection::Across, confidence: None, source: source.into() }
    }

    /// Set the reading direction (builder style).
    pub fn with_direction(mut self, direction: WordDirection) -> Word {
        self.direction = direction;
        self
    }

    /// Set the confidence (builder style), clamped to the documented 0–100 scale (a negative
    /// value is 0, anything over 100 is 100). NaN means no confidence was reported (`None`),
    /// the same unknown the engines that report nothing carry.
    pub fn with_confidence(mut self, confidence: f32) -> Word {
        self.confidence = if confidence.is_nan() { None } else { Some(confidence.clamp(0.0, 100.0)) };
        self
    }
}

/// A recognised line of words, in reading order.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Line {
    pub words: Vec<Word>,
}

impl Line {
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }
}

/// What a recogniser needs to know beyond the pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecognizeOptions {
    /// Language code (`"en"`, `"de"`, `"ar"`, …). Engines map it to their own codes;
    /// unknown codes fall back to the engine's default.
    pub language: String,
}

impl Default for RecognizeOptions {
    fn default() -> Self {
        RecognizeOptions { language: "en".into() }
    }
}

/// One text-recognition engine. Implementations are shared across threads
/// (`Arc<dyn Recognizer>`); `available` and `recognize` may spawn processes only off the web
/// build (see the `tesseract` module).
pub trait Recognizer: Send + Sync {
    /// The engine's short name (`"ocrs"`, `"tesseract"`, `"windows-ocr"`, …): what
    /// [`Word::source`] carries and what settings and tools name it by.
    fn id(&self) -> &'static str;
    /// Whether this engine can run right now (models installed, binary found, OS support).
    fn available(&self) -> bool;
    /// The languages it reads, as `(code, name)` pairs (`"en"`, `"English"`).
    fn languages(&self) -> Vec<(String, String)>;
    /// Read the words in `image`, in reading order.
    fn recognize(&self, image: &OcrImage, options: &RecognizeOptions) -> Result<Vec<Line>, OcrError>;
}

/// Return the platform's OS-native OCR engine when supported (`Windows.Media.Ocr` on Windows),
/// or `None` on platforms without a built-in OS OCR backend yet.
pub fn os_recognizer() -> Option<Box<dyn Recognizer>> {
    #[cfg(windows)]
    {
        Some(Box::new(windows_ocr::WindowsOcr::new()))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Merge and deduplicate `(code, name)` language lists across `recognizers`, keeping `"en"` first
/// if present and preserving deterministic order.
pub fn all_languages(recognizers: &[&dyn Recognizer]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for rec in recognizers {
        if !rec.available() {
            continue;
        }
        for (code, name) in rec.languages() {
            if !out.iter().any(|(c, _)| c == &code) {
                out.push((code, name));
            }
        }
    }
    if let Some(en_pos) = out.iter().position(|(c, _)| c == "en")
        && en_pos > 0
    {
        let en = out.remove(en_pos);
        out.insert(0, en);
    }
    out
}

/// The recognised lines as JSON, `[[["word", left, top, right, bottom], …], …]`, with the
/// word's confidence as a sixth item when it has one: how the web build's OCR workers send what
/// they found back to the page.
pub fn lines_to_json(lines: &[Line]) -> String {
    let word = |w: &Word| -> Option<serde_json::Value> {
        if !w.rect.iter().all(|v| v.is_finite()) {
            return None;
        }
        let mut items = vec![serde_json::json!(w.text), w.rect[0].into(), w.rect[1].into(), w.rect[2].into(), w.rect[3].into()];
        items.extend(w.confidence.filter(|c| c.is_finite()).map(serde_json::Value::from));
        Some(serde_json::Value::Array(items))
    };
    serde_json::Value::Array(lines.iter().map(|l| serde_json::Value::Array(l.words.iter().filter_map(word).collect())).collect()).to_string()
}

/// At most this many words come back for one page (a dense page has a few thousand).
const MAX_JSON_WORDS: usize = 100_000;

/// [`lines_to_json`] read back, the words credited to `source` (the engine the worker ran).
/// Anything else (a word without its box, a box or confidence that isn't a finite number, too
/// many words) is an error rather than a guess.
pub fn lines_from_json(json: &str, source: &str) -> Result<Vec<Line>, OcrError> {
    let bad = |why: &str| OcrError::Recognize(format!("unreadable result: {why}"));
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| bad(&e.to_string()))?;
    let lines = value.as_array().ok_or_else(|| bad("not a list of lines"))?;
    let number = |v: &serde_json::Value| v.as_f64().map(|v| v as f32).filter(|v| v.is_finite());
    let mut count = 0usize;
    let mut out = Vec::with_capacity(lines.len().min(MAX_JSON_WORDS));
    for line in lines {
        let mut words = Vec::new();
        for word in line.as_array().ok_or_else(|| bad("a line is not a list of words"))? {
            count += 1;
            if count > MAX_JSON_WORDS {
                return Err(bad("too many words"));
            }
            let (text, rect, confidence) = match word.as_array().map(Vec::as_slice) {
                Some([serde_json::Value::String(text), l, t, r, b]) => (text, [l, t, r, b], None),
                Some([serde_json::Value::String(text), l, t, r, b, c]) => (text, [l, t, r, b], Some(c)),
                _ => return Err(bad("a word is not [text, left, top, right, bottom, confidence?]")),
            };
            let mut r = [0f32; 4];
            for (slot, v) in r.iter_mut().zip(rect) {
                *slot = number(v).ok_or_else(|| bad("a word's box is not finite numbers"))?;
            }
            let mut w = Word::new(text.clone(), r, source);
            if let Some(c) = confidence {
                w = w.with_confidence(number(c).ok_or_else(|| bad("a word's confidence is not a finite number"))?);
            }
            words.push(w);
        }
        out.push(Line { words });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_confidence_clamps_and_treats_nan_as_unknown() {
        assert_eq!(Word::new("a", [0.0; 4], "tesseract").with_confidence(88.5).confidence, Some(88.5));
        assert_eq!(Word::new("a", [0.0; 4], "tesseract").with_confidence(-5.0).confidence, Some(0.0));
        assert_eq!(Word::new("a", [0.0; 4], "tesseract").with_confidence(150.0).confidence, Some(100.0));
        assert_eq!(Word::new("a", [0.0; 4], "tesseract").with_confidence(f32::NAN).confidence, None);
    }

    #[test]
    fn all_languages_merges_and_keeps_en_first() {
        struct Stub {
            avail: bool,
            langs: Vec<(&'static str, &'static str)>,
        }
        impl Recognizer for Stub {
            fn id(&self) -> &'static str {
                "stub"
            }
            fn available(&self) -> bool {
                self.avail
            }
            fn languages(&self) -> Vec<(String, String)> {
                self.langs.iter().map(|(c, n)| ((*c).to_string(), (*n).to_string())).collect()
            }
            fn recognize(&self, _: &OcrImage, _: &RecognizeOptions) -> Result<Vec<Line>, OcrError> {
                Ok(Vec::new())
            }
        }
        let a = Stub { avail: true, langs: vec![("ar", "Arabic"), ("de", "German")] };
        let b = Stub { avail: true, langs: vec![("de", "Deutsch"), ("en", "English")] };
        let c = Stub { avail: false, langs: vec![("fr", "French")] };
        let merged = all_languages(&[&a, &b, &c]);
        assert_eq!(
            merged,
            vec![("en".to_string(), "English".to_string()), ("ar".to_string(), "Arabic".to_string()), ("de".to_string(), "German".to_string()),]
        );
    }

    #[test]
    fn finds_the_models_in_every_release_package_layout() {
        let base = std::env::temp_dir().join(format!("craft-ocr-layouts-{}", std::process::id()));
        let layouts = [
            ("windows", "PdfCraft", "PdfCraft/models"),
            ("macos", "PdfCraft.app/Contents/MacOS", "PdfCraft.app/Contents/Resources/models"),
            ("linux-deb-rpm", "usr/bin", "usr/share/pdfcraft/models"),
            ("linux-tar", "pdfcraft-1.0.0-linux-x86_64/bin", "pdfcraft-1.0.0-linux-x86_64/share/pdfcraft/models"),
            ("appimage", "PdfCraft.AppDir/usr/bin", "PdfCraft.AppDir/usr/share/pdfcraft/models"),
            ("flatpak", "app/bin", "app/share/pdfcraft/models"),
            ("freebsd", "usr/local/bin", "usr/local/share/pdfcraft/models"),
        ];
        for (name, exe_dir, models_dir) in layouts {
            let root = base.join(name);
            let (exe_dir, models_dir) = (root.join(exe_dir), root.join(models_dir));
            std::fs::create_dir_all(&exe_dir).unwrap();
            std::fs::create_dir_all(&models_dir).unwrap();
            let found = || Models::dirs_beside_exe(&exe_dir).iter().find_map(|d| Models::in_dir(d));
            assert_eq!(found(), None, "{name}: no models yet");
            for file in [DETECTION_MODEL, RECOGNITION_MODEL] {
                std::fs::write(models_dir.join(file), b"model").unwrap();
            }
            let models = found().unwrap_or_else(|| panic!("{name}: models in {} not found", models_dir.display()));
            assert_eq!(models.detection.canonicalize().unwrap(), models_dir.join(DETECTION_MODEL).canonicalize().unwrap(), "{name}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_alphabet_is_the_trained_one() {
        let chars: Vec<char> = ALPHABET.chars().collect();
        assert_eq!(chars.len(), 96);
        assert_eq!(chars.iter().position(|&c| c == '€'), Some(43));
        assert_eq!(chars.iter().filter(|&&c| c == 'E').count(), 1);
    }

    #[test]
    fn missing_models_message_is_for_end_users() {
        let message = OcrError::NoModels.to_string();
        assert!(!message.contains("cargo") && message.contains("PDFCRAFT_MODELS"), "{message}");
    }

    #[test]
    fn reads_rendered_text() {
        let Some(models) = Models::find() else {
            eprintln!("skipped: OCR models not installed");
            return;
        };
        let ocr = Ocr::load(&models).unwrap();
        let (w, h, px) = test_image::hello();
        let lines = ocr.recognize(&px, w, h).unwrap();
        let text: Vec<String> = lines.iter().map(Line::text).collect();
        assert!(text.iter().any(|t| t.contains("HELL") && t.contains("WOR")), "{text:?}");
        let word = lines.iter().flat_map(|l| &l.words).find(|w| w.text.contains("HELL")).unwrap();
        assert!(word.rect[0] >= 10.0 && word.rect[0] < 60.0, "{word:?}");
    }

    #[test]
    fn finds_small_print_on_a_large_page() {
        let Some(models) = Models::find() else {
            eprintln!("skipped: OCR models not installed");
            return;
        };
        let ocr = Ocr::load(&models).unwrap();
        assert_eq!(ocr.detector_input, Some((600, 800)), "the tiling rule assumes the ocrs detector");
        let (w, h, dot) = (2480u32, 3508u32, DOT);
        let at = [(300, 400), (1170, 1000), (1100, 2500), (300, 1748)];
        let px = test_image::hello_on(w, h, dot, &at);
        let lines = ocr.recognize(&px, w, h).unwrap();
        let words: Vec<&Word> = lines.iter().flat_map(|l| &l.words).collect();
        assert_eq!(words.len(), 2 * at.len(), "{lines:?}");
        for (x, y) in at {
            let near = |w: &&&Word| (w.rect[0] - x as f32).abs() < 4.0 * dot as f32 && (w.rect[1] - y as f32).abs() < 4.0 * dot as f32;
            assert_eq!(words.iter().filter(near).count(), 1, "no first word at ({x}, {y}): {lines:?}");
        }
        assert!(words.iter().any(|w| w.text == "HELLO"), "{lines:?}");
    }

    const DOT: u32 = 2;

    #[test]
    fn ocrs_recognizer_names_its_words() {
        let Ok(rec) = OcrsRecognizer::find() else {
            eprintln!("skipped: OCR models not installed");
            return;
        };
        assert_eq!(rec.id(), "ocrs");
        assert!(rec.languages().iter().any(|(c, n)| c == "en" && n == "English"), "{:?}", rec.languages());
        let (w, h, px) = test_image::hello();
        let image = OcrImage::new(w, h, px).unwrap();
        let lines = rec.recognize(&image, &RecognizeOptions::default()).unwrap();
        let words: Vec<&Word> = lines.iter().flat_map(|l| &l.words).collect();
        assert!(!words.is_empty());
        assert!(words.iter().all(|w| w.source == "ocrs"), "{words:?}");
    }

    #[test]
    fn hostile_image_dimensions_are_rejected_not_panicked_at() {
        assert!(matches!(OcrImage::new(0, 10, vec![]), Err(OcrError::EmptyImage)));
        assert!(matches!(OcrImage::new(10, 0, vec![]), Err(OcrError::EmptyImage)));
        assert!(matches!(OcrImage::new(u32::MAX, u32::MAX, vec![]), Err(OcrError::ImageTooLarge)));
        assert!(matches!(OcrImage::new(MAX_SIDE + 1, 1, vec![0; 4]), Err(OcrError::ImageTooLarge)));
        assert!(matches!(OcrImage::new(MAX_SIDE, 7000, vec![]), Err(OcrError::ImageTooLarge)));
        assert!(matches!(OcrImage::new(8000, 8000, vec![0; 16]), Err(OcrError::ImageSize { .. })));
        assert!(matches!(OcrImage::new(8000, 8001, vec![0; 16]), Err(OcrError::ImageTooLarge)));
        assert!(matches!(OcrImage::new(2, 2, vec![0; 15]), Err(OcrError::ImageSize { .. })));
        let ok = OcrImage::new(2, 2, vec![255; 16]).unwrap();
        assert_eq!((ok.width(), ok.height()), (2, 2));
        assert_eq!(ok.rgba().len(), 16);
        assert_eq!(ok.gray(5, 5), Some(255));
        assert_eq!(ok.gray(-1, -1), Some(255));
    }

    #[test]
    fn reads_rendered_text_with_models_from_bytes() {
        let Some(models) = Models::find().filter(|m| m.detection.ends_with(DETECTION_MODEL)) else {
            eprintln!("skipped: ONNX OCR models not installed");
            return;
        };
        let ocr = Ocr::from_bytes(std::fs::read(&models.detection).unwrap(), std::fs::read(&models.recognition).unwrap()).unwrap();
        let rec = OcrsRecognizer::from_ocr(ocr);
        assert!(rec.available());
        let (w, h, px) = test_image::hello();
        let lines = rec.recognize(&OcrImage::new(w, h, px).unwrap(), &RecognizeOptions::default()).unwrap();
        let text: Vec<String> = lines.iter().map(Line::text).collect();
        assert!(text.iter().any(|t| t.contains("HELL") && t.contains("WOR")), "{text:?}");
    }

    #[test]
    fn lines_survive_json() {
        let lines = vec![
            Line {
                words: vec![
                    Word::new("Total \"€250\"", [1.5, 2.0, 30.25, 12.0], "ocrs"),
                    Word::new("due", [32.0, 2.0, 50.0, 12.0], "ocrs").with_confidence(87.5),
                ],
            },
            Line::default(),
            Line { words: vec![Word::new("日本語", [0.0, 20.0, 9.0, 30.0], "ocrs")] },
        ];
        assert_eq!(lines_from_json(&lines_to_json(&lines), "ocrs").unwrap(), lines);
        assert_eq!(lines_from_json(&lines_to_json(&[]), "ocrs").unwrap(), Vec::<Line>::new());
        let other = lines_from_json(&lines_to_json(&lines), "tesseract").unwrap();
        assert!(other.iter().flat_map(|l| &l.words).all(|w| w.source == "tesseract"));
    }

    #[test]
    fn malformed_json_lines_are_an_error() {
        for json in [
            "",
            "{}",
            "[1]",
            "[[1]]",
            "[[[\"a\", 1, 2, 3]]]",
            "[[[\"a\", 1, 2, 3, 4, 5, 6]]]",
            "[[[1, 1, 2, 3, 4]]]",
            "[[[\"a\", \"1\", 2, 3, 4]]]",
            "[[[\"a\", 1e999, 2, 3, 4]]]",
            "[[[\"a\", null, 2, 3, 4]]]",
            "[[[\"a\", 1, 2, 3, 4, null]]]",
            "[[[\"a\", 1, 2, 3, 4, \"90\"]]]",
        ] {
            assert!(matches!(lines_from_json(json, "ocrs"), Err(OcrError::Recognize(_))), "{json}");
        }
        let many = format!("[[{}]]", vec!["[\"a\",0,0,1,1]"; MAX_JSON_WORDS + 1].join(","));
        assert!(lines_from_json(&many, "ocrs").is_err());
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert!(lines_from_json(&deep, "ocrs").is_err());
    }

    #[test]
    fn models_from_bad_bytes_are_an_error() {
        for (detection, recognition) in [(Vec::new(), Vec::new()), (b"<!doctype html>".to_vec(), b"RTEN".to_vec()), (vec![0xff; 64], vec![0; 64])] {
            assert!(matches!(Ocr::from_bytes(detection, recognition), Err(OcrError::Load(..))));
        }
    }

    mod test_image {
        pub fn hello() -> (u32, u32, Vec<u8>) {
            let (dot, x0, y0) = (4u32, 40u32, 40u32);
            let (w, h) = (x0 * 2 + 11 * 6 * dot, y0 * 2 + 7 * dot);
            (w, h, hello_on(w, h, dot, &[(x0, y0)]))
        }

        pub fn hello_on(w: u32, h: u32, dot: u32, at: &[(u32, u32)]) -> Vec<u8> {
            const GLYPHS: &[(char, [&str; 7])] = &[
                ('H', ["X...X", "X...X", "X...X", "XXXXX", "X...X", "X...X", "X...X"]),
                ('E', ["XXXXX", "X....", "X....", "XXXX.", "X....", "X....", "XXXXX"]),
                ('L', ["X....", "X....", "X....", "X....", "X....", "X....", "XXXXX"]),
                ('O', [".XXX.", "X...X", "X...X", "X...X", "X...X", "X...X", ".XXX."]),
                ('W', ["X...X", "X...X", "X...X", "X.X.X", "X.X.X", "XX.XX", "X...X"]),
                ('R', ["XXXX.", "X...X", "X...X", "XXXX.", "X.X..", "X..X.", "X...X"]),
                ('D', ["XXXX.", "X...X", "X...X", "X...X", "X...X", "X...X", "XXXX."]),
            ];
            let text = "HELLO WORLD";
            let mut px = vec![255u8; (w * h * 4) as usize];
            for ((i, c), &(x0, y0)) in at.iter().flat_map(|p| text.chars().enumerate().map(move |c| (c, p))) {
                let Some((_, rows)) = GLYPHS.iter().find(|g| g.0 == c) else { continue };
                for (ry, row) in rows.iter().enumerate() {
                    for (rx, b) in row.bytes().enumerate() {
                        if b != b'X' {
                            continue;
                        }
                        for dy in 0..dot {
                            for dx in 0..dot {
                                let x = x0 + (i as u32 * 6 + rx as u32) * dot + dx;
                                let y = y0 + ry as u32 * dot + dy;
                                let o = ((y * w + x) * 4) as usize;
                                px[o..o + 3].copy_from_slice(&[0, 0, 0]);
                            }
                        }
                    }
                }
            }
            px
        }
    }
}
