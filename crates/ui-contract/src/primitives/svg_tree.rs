//! The one SVG parser, craft-svg's bounded entry point. Icon files come from the build and from icon themes on the
//! user's disk, so parsing is bounded: no gzip, no DTD (entity expansion), a node limit, a nesting limit, and no
//! `<image>` loaded, which keeps a document from making the renderer read another file or nest an SVG.

use super::svg_set::Class;
use craft_svg::{
    svgz,
    tree::{self, Limits, usvg},
};

/// Admission checks shared by parsing and text rewriting; compressed icons never reach the decoder.
fn admit_icon(svg: &[u8]) -> Result<(), String> {
    if svg.starts_with(&GZIP_MAGIC) {
        return Err("compressed SVG".to_owned());
    }
    let limit = icon_limits().bytes;
    if svg.len() > limit {
        return Err(svgz::Error::TooLarge(limit).to_string());
    }
    Ok(())
}

/// Bounded, checked UTF-8 text for rewriting without retaining an obsolete encoding declaration.
fn icon_text(svg: &[u8]) -> Result<String, String> {
    let limits = icon_limits();
    admit_icon(svg)?;
    let text = svgz::decode(svg).map_err(|e| e.to_string())?;
    if text.len() > limits.bytes {
        return Err(svgz::Error::TooLarge(limits.bytes).to_string());
    }
    tree::preflight(&text, &limits).map_err(|e| e.to_string())?;
    let text = if text.strip_prefix("<?xml").is_some_and(|rest| rest.starts_with(char::is_whitespace)) {
        let end = text.find("?>").ok_or_else(|| "unterminated XML declaration".to_owned())?;
        &text[end + 2..]
    } else {
        &text
    };
    Ok(text.to_owned())
}

/// Splits complete run documents while retaining the class chosen during grouping.
pub(super) fn classified_runs(svg: &[u8]) -> Result<Vec<(Class, String)>, String> {
    let text = icon_text(svg)?;
    let checked = tree::preflight(&text, &icon_limits()).map_err(|e| e.to_string())?;
    let parts = checked.top_level_parts();
    let mut runs: Vec<(Class, Vec<std::ops::Range<usize>>)> = Vec::new();
    for part in parts.iter().filter(|part| !part.shared) {
        let class = Class::root(part.class)?;
        for descendant in &part.descendant_classes {
            if Class::of(Some(descendant))?.is_some_and(|nested| nested != class) {
                return Err("an icon root part contains differing colour classes".to_owned());
            }
        }
        if let Some((_, spans)) = runs.last_mut().filter(|(last, _)| *last == class) {
            spans.push(part.span.clone());
        } else {
            runs.push((class, vec![part.span.clone()]));
        }
    }
    // Registration refuses rendering errors too, including invalid SVG roots with no parts.
    parse_styled(text.as_bytes(), None)?;
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else { return Ok(Vec::new()) };
    let mut documents = Vec::with_capacity(runs.len());
    for (class, spans) in runs {
        let mut document = text[..first.span.start].to_owned();
        for part in parts.iter().filter(|part| part.shared) {
            document.push_str(&text[part.span.clone()]);
        }
        for span in spans {
            document.push_str(&text[span]);
        }
        document.push_str(&text[last.span.end..]);
        parse_styled(document.as_bytes(), None)?;
        documents.push((class, document));
    }
    Ok(documents)
}

/// Checks that an added icon has a square view box and canvas and uses only allowed elements and attributes.
/// Rejects state classes and limits the run count and the bytes repeated for each run.
pub(super) fn check_added(text: &str) -> Result<(), String> {
    let text = icon_text(text.as_bytes())?;
    let checked = tree::preflight(&text, &icon_limits()).map_err(|e| e.to_string())?;
    for (index, element) in checked.elements().enumerate() {
        let root = index == 0;
        let name = element.tag_name().name();
        let allowed =
            if root { name == "svg" } else { matches!(name, "g" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon") };
        if !allowed {
            return Err(format!("an added icon does not allow the element <{name}> here"));
        }
        for attribute in element.attributes() {
            if attribute.namespace().is_some() || !added_attribute(attribute.name(), root) {
                let attribute = text.get(attribute.range_qname()).unwrap_or(attribute.name());
                let location = if root { "the root " } else { "" };
                return Err(format!("an added icon does not allow the attribute `{attribute}` on {location}<{name}>"));
            }
        }
        if root && !element.attribute("viewBox").is_some_and(square_added_view_box) {
            return Err(ADDED_VIEW_BOX_ERROR.to_owned());
        }
    }
    let parts = checked.top_level_parts();
    let (mut runs, mut last) = (0, None);
    for part in &parts {
        let classes = part.class.into_iter().chain(part.descendant_classes.iter().copied());
        // The style sheet of a color run splits class names at spaces only.
        if classes.clone().any(|names| names.contains(|c: char| c.is_ascii_whitespace() && c != ' ')) {
            return Err("an added icon separates class names with spaces".to_owned());
        }
        if classes.flat_map(str::split_ascii_whitespace).any(|class| matches!(class, "on" | "off")) {
            return Err("an added icon cannot use the classes `on` or `off`".to_owned());
        }
        let class = Class::root(part.class)?;
        runs += usize::from(last.replace(class) != Some(class));
    }
    if runs > MAX_ADDED_RUNS {
        return Err(format!("an added icon can have at most {MAX_ADDED_RUNS} color runs"));
    }
    if let (Some(first), Some(last_part)) = (parts.first(), parts.last())
        && (first.span.start + (text.len() - last_part.span.end)).saturating_mul(runs) > MAX_REPEATED_BYTES
    {
        return Err(format!("text repeated for each color run exceeds {MAX_REPEATED_BYTES} bytes"));
    }
    let size = checked.parse(&icon_options(None)).map_err(|e| e.to_string())?.size();
    if size.width() != size.height() {
        return Err(ADDED_VIEW_BOX_ERROR.to_owned());
    }
    Ok(())
}

/// Whether an unqualified attribute is allowed on the root or one of its descendants.
fn added_attribute(name: &str, root: bool) -> bool {
    match name {
        "viewBox" | "version" | "preserveAspectRatio" => root,
        "class" | "opacity" | "d" | "points" | "x" | "y" | "rx" | "ry" | "cx" | "cy" | "r" | "x1" | "y1" | "x2" | "y2" | "pathLength" => !root,
        "id" | "role" | "width" | "height" | "transform" | "color" | "fill" | "fill-opacity" | "fill-rule" | "stroke" | "stroke-width"
        | "stroke-opacity" | "stroke-linecap" | "stroke-linejoin" | "stroke-miterlimit" | "stroke-dasharray" | "stroke-dashoffset" => true,
        _ => name.starts_with("aria-") || name.starts_with("data-"),
    }
}

/// Checks that the view box has four SVG numbers and forms a positive square at the renderer's precision.
fn square_added_view_box(value: &str) -> bool {
    let comma_parts = value.split(',');
    if comma_parts.clone().any(|part| part.trim().is_empty()) {
        return false;
    }
    let mut numbers = comma_parts.flat_map(str::split_ascii_whitespace).map(str::parse::<f32>);
    let (Some(Ok(x)), Some(Ok(y)), Some(Ok(width)), Some(Ok(height)), None) =
        (numbers.next(), numbers.next(), numbers.next(), numbers.next(), numbers.next())
    else {
        return false;
    };
    width == height && usvg::NonZeroRect::from_xywh(x, y, width, height).is_some()
}

/// The error for an invalid view box or a canvas that would stretch to fill the texture.
const ADDED_VIEW_BOX_ERROR: &str = "an added icon needs a square view box (viewBox) and a square canvas with finite, positive dimensions";
/// The maximum number of color runs in an added icon. Each run gets its own texture.
const MAX_ADDED_RUNS: usize = 256;
/// The total byte limit for the text before and after the parts, counted once per color run.
const MAX_REPEATED_BYTES: usize = 4 << 20;
/// Elements and text nodes an icon SVG may have; a glyph has a handful.
const MAX_NODES: u32 = 10_000;
/// The first bytes of a gzip stream.
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// What an icon may use. Icons parse on the UI thread, whose stack may be 1 MB (Windows' main thread): craft-svg
/// gives about 34 levels for that, so nesting stops at 32.
fn icon_limits() -> Limits {
    Limits {
        bytes: 1 << 20,
        depth: 32,
        tree_depth: 32,
        xml_nodes: MAX_NODES,
        allow_dtd: false,
        refuse_entity_markup: true,
        embedded_bytes: 0,
        embedded_depth: 0,
        embedded_raster_pixels: 0,
        ..Limits::default()
    }
}

/// The render tree of `svg`, or why it was refused: the suite's one bounded SVG entry point, for icons and for
/// pictures alike. A gzip stream, a DTD and entity markup are refused; the input is capped at 1 MiB, the XML at
/// 10,000 nodes and the nesting at 32 levels; an `<image>` resolves to nothing, so a document reads no other file and
/// embeds no raster or nested SVG.
pub fn parse(svg: &[u8]) -> Result<usvg::Tree, String> {
    parse_styled(svg, None)
}

/// The render tree of `svg` under the injected style sheet `style_sheet`, or why it was refused: the one bounded
/// parser, so a layer by class is read by the SVG engine's own selectors.
#[doc(hidden)]
pub fn parse_styled(svg: &[u8], style_sheet: Option<&str>) -> Result<usvg::Tree, String> {
    admit_icon(svg)?;
    tree::parse(svg, &icon_limits(), &icon_options(style_sheet)).map_err(|e| e.to_string())
}

/// [`parse_styled`] with the `stroke-width` attributes multiplied by `factor`.
pub(super) fn parse_scaled(svg: &[u8], style_sheet: Option<&str>, factor: f32) -> Result<usvg::Tree, String> {
    admit_icon(svg)?;
    let limits = icon_limits();
    let text = svgz::text(svg, limits.bytes).map_err(|e| e.to_string())?;
    let checked = tree::preflight(&text, &limits).map_err(|e| e.to_string())?;
    checked.parse_with_scaled_strokes(&icon_options(style_sheet), factor).map_err(|e| e.to_string())
}

/// The parser's options for an icon under `style_sheet`: no `<image>` is loaded.
fn icon_options(style_sheet: Option<&str>) -> usvg::Options<'static> {
    usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _| None), resolve_string: Box::new(|_, _| None) },
        style_sheet: style_sheet.map(str::to_owned),
        ..usvg::Options::default()
    }
}

/// The longest side, in physical pixels, a full-colour picture rasterises at; past it nothing is drawn.
pub const MAX_RASTER_SIDE: u32 = 4096;
/// Bytes drawing one full-colour picture may allocate, its target included.
const RASTER_BUDGET: u64 = 96 << 20;

/// `svg` at `width` x `height` physical pixels in its own colours, fitted by its larger side and centred: the one
/// full-colour SVG raster, for pictures and app icons. `None` for a side outside `1..=MAX_RASTER_SIDE` or an SVG the
/// bounded parser refuses or the renderer cannot draw.
pub fn rasterise(svg: &[u8], width: u32, height: u32) -> Option<egui::ColorImage> {
    use craft_svg::tree::draw::{self, tiny_skia};
    if !(1..=MAX_RASTER_SIDE).contains(&width) || !(1..=MAX_RASTER_SIDE).contains(&height) {
        return None;
    }
    // usvg and resvg panic on some malformed drawings (a filter offset past the pixmap): such a drawing draws
    // nothing, it does not crash the app.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<egui::ColorImage> {
        let tree = parse(svg).ok()?;
        let view = tree.size();
        let (w, h) = (width as f32, height as f32);
        let scale = (w / view.width()).min(h / view.height());
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let (dx, dy) = ((w - view.width() * scale) / 2.0, (h - view.height() * scale) / 2.0);
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
        let pixmap = draw::render(&tree, transform, width, height, 0, RASTER_BUDGET).ok()?;
        let pixels = pixmap.pixels().iter().map(|p| egui::Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha())).collect();
        Some(egui::ColorImage::new([width as usize, height as usize], pixels))
    }))
    .ok()
    .flatten()
}
