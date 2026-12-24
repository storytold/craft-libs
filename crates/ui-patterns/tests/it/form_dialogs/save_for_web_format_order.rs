//! Save for Web's format list order: the reference application's GIF, JPEG, PNG-8, PNG-24 and WBMP, then WebP; a
//! saved format keeps its name whatever its place in the list.

use craft_ui::patterns::form_dialogs::WebFormat;
use craft_ui::testing::trial;

/// The list reads as the reference application's, with WebP (and AVIF when offered), which it does not offer, last.
#[trial]
fn the_format_list_reads_gif_jpeg_png8_png24_wbmp_then_webp() {
    let standard: Vec<&str> = WebFormat::STANDARD.iter().map(|format| format.name()).collect();
    assert_eq!(standard, ["GIF", "JPEG", "PNG-8", "PNG-24", "WBMP", "WebP"]);
    let all: Vec<&str> = WebFormat::ALL.iter().map(|format| format.name()).collect();
    assert_eq!(all, ["GIF", "JPEG", "PNG-8", "PNG-24", "WBMP", "WebP", "AVIF"]);
}

/// Saved settings and presets name each format as before the order changed, and read back the same format.
#[trial]
fn a_saved_format_keeps_its_name_and_reads_back_the_same() {
    let saved = [
        (WebFormat::Gif, "gif"),
        (WebFormat::Png8, "png8"),
        (WebFormat::Png24, "png24"),
        (WebFormat::Jpeg, "jpeg"),
        (WebFormat::WebP, "webP"),
        (WebFormat::Avif, "avif"),
        (WebFormat::Wbmp, "wbmp"),
    ];
    for (format, name) in saved {
        assert_eq!(serde_json::to_value(format).expect("a format saves"), serde_json::Value::from(name), "{format:?} saves as before");
        let read: WebFormat = serde_json::from_value(serde_json::Value::from(name)).expect("a saved name reads");
        assert_eq!(read, format, "{name} reads back as {format:?}");
    }
}
