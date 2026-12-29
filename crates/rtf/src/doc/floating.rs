//! Text boxes, drawing shapes and floating pictures, written as shapes (RTF 1.9.1, "Word 97
//! Through Word 2007 RTF for Drawing Objects (Shapes)"), which `super::shape` reads back.

use craft_wordmodel::Document;
use craft_wordmodel::fill::Fill;
use craft_wordmodel::para::{Anchor, Float, FloatAlign, InlineObject, ShapeKind, Wrap, WrapText};

use super::export::Writer;
use super::{FBlock, Rgb, model};

/// The words for what a frame's place is measured from: the older one and, for `posrelh` or
/// `posrelv`, the number of the newer property, which has kinds the word has not.
type From = (&'static str, u8);

fn from_h(f: &Float) -> Option<From> {
    match f.h_rel {
        Anchor::Margin => Some(("margin", 0)),
        Anchor::Page => Some(("page", 1)),
        // An offset in the left margin starts at the page's edge.
        Anchor::LeftMargin if f.h_align.is_none() => Some(("page", 1)),
        Anchor::Column => Some(("column", 2)),
        Anchor::Character => Some(("column", 3)),
        _ => None,
    }
}

fn from_v(f: &Float) -> Option<From> {
    match f.v_rel {
        Anchor::Margin => Some(("margin", 0)),
        Anchor::Page => Some(("page", 1)),
        Anchor::TopMargin if f.v_align.is_none() => Some(("page", 1)),
        Anchor::Paragraph => Some(("para", 2)),
        Anchor::Line => Some(("para", 3)),
        _ => None,
    }
}

/// Whether a frame can say where `f` is. A picture placed by a margin area RTF has no name for
/// stays in line.
fn can_place(f: &Float) -> bool {
    f.wrap != Wrap::Inline && from_h(f).is_some() && from_v(f).is_some()
}

/// Whether `o` is a floating picture that a frame can place.
pub(super) fn is_floating(o: &InlineObject) -> bool {
    matches!(o, InlineObject::Image { float, .. } if can_place(float))
}

/// The picture of `o`, when it [`is_floating`].
pub(super) fn picture(doc: &Document, o: &InlineObject) -> Option<model::Img> {
    let InlineObject::Image { media, w, h, float, crop, .. } = o else { return None };
    let data = doc.media.get(media).filter(|_| can_place(float))?;
    // A metafile isn't known by its bytes: its key's extension says what it is.
    let ext = model::sniff_image(data).map(str::to_string).unwrap_or_else(|| media.rsplit('.').next().unwrap_or_default().to_ascii_lowercase());
    let mut img = model::sized_img(data.clone(), &ext, None, Some(*w), Some(*h), "");
    (img.w, img.h, img.crop) = (*w, *h, *crop);
    img.float = Some(Box::new(float.clone()));
    Some(img)
}

fn align(a: Option<FloatAlign>) -> u8 {
    match a {
        None => 0,
        Some(FloatAlign::Start) => 1,
        Some(FloatAlign::Center) => 2,
        Some(FloatAlign::End) => 3,
        Some(FloatAlign::Inside) => 4,
        Some(FloatAlign::Outside) => 5,
    }
}

/// `v` points in `per` units to the point.
fn units(v: f32, per: f32) -> i64 {
    if v.is_finite() { (v.clamp(-1584.0, 1584.0) * per).round() as i64 } else { 0 }
}

/// A property of a frame or shape.
fn prop(out: &mut String, name: &str, value: impl std::fmt::Display) {
    out.push_str(&format!("{{\\sp{{\\sn {name}}}{{\\sv {value}}}}}"));
}

/// The start of a `\shpinst` group: its place, wrapping and type. One without a place that a
/// frame can say is in line.
fn open_frame(shape_type: u8, (w, h): (f32, f32), float: Option<&Float>, out: &mut String) {
    let float = float.and_then(|f| Some((f, from_h(f).zip(from_v(f))?))).filter(|(f, _)| can_place(f));
    let Some((f, (from_x, from_y))) = float else {
        // Readers that don't know shapes in line keep the text clear of it.
        out.push_str(&format!(
            "{{\\*\\shpinst\\shpleft0\\shptop0\\shpright{}\\shpbottom{}\\shpbxcolumn\\shpbypara\\shpwr1",
            units(w, 20.0),
            units(h, 20.0)
        ));
        prop(out, "shapeType", shape_type);
        prop(out, "fPseudoInline", 1);
        return;
    };
    let (l, t) = (units(f.x, 20.0), units(f.y, 20.0));
    let behind = i64::from(f.wrap == Wrap::BehindText);
    let sides = match f.wrap_text {
        WrapText::BothSides => 0,
        WrapText::Left => 1,
        WrapText::Right => 2,
        WrapText::Largest => 3,
    };
    // The sides only where text has any: LibreOffice takes them for square wrapping.
    let wrap = match f.wrap {
        Wrap::TopAndBottom => "1".to_string(),
        Wrap::Square => format!("2\\shpwrk{sides}"),
        Wrap::Tight => format!("4\\shpwrk{sides}"),
        Wrap::Through => format!("5\\shpwrk{sides}"),
        Wrap::BehindText | Wrap::InFrontOfText | Wrap::Inline => "3".to_string(),
    };
    out.push_str(&format!(
        "{{\\*\\shpinst\\shpleft{l}\\shptop{t}\\shpright{}\\shpbottom{}\\shpbx{}\\shpbxignore\\shpby{}\\shpbyignore\\shpwr{wrap}\\shpfblwtxt{behind}",
        l + units(w, 20.0),
        t + units(h, 20.0),
        from_x.0,
        from_y.0,
    ));
    prop(out, "shapeType", shape_type);
    for (name, value, usual) in [
        ("posh", i64::from(align(f.h_align)), 0),
        ("posrelh", i64::from(from_x.1), -1),
        ("posv", i64::from(align(f.v_align)), 0),
        ("posrelv", i64::from(from_y.1), -1),
        ("dxWrapDistLeft", units(f.dist, 12_700.0), -1),
        ("dxWrapDistRight", units(f.dist, 12_700.0), -1),
        ("dyWrapDistTop", units(f.dist_top, 12_700.0), 0),
        ("dyWrapDistBottom", units(f.dist_bottom, 12_700.0), 0),
        ("fHidden", i64::from(f.hidden), 0),
        ("fBehindDocument", behind, 0),
    ] {
        if value != usual {
            prop(out, name, value);
        }
    }
}

/// How a picture or shape is turned and mirrored.
fn turned(f: &Float, out: &mut String) {
    for (name, value) in [("rotation", units(f.rot, 65_536.0)), ("fFlipH", i64::from(f.flip_h)), ("fFlipV", i64::from(f.flip_v))] {
        if value != 0 {
            prop(out, name, value);
        }
    }
}

/// The `shapeType` a shape is written as, which `super::shape` reads back. One with a type of
/// its own that RTF or this crate has no number for is a text box when it has text (`text`), and
/// not written otherwise.
fn shape_type(kind: ShapeKind, text: bool) -> Option<u8> {
    Some(match kind {
        ShapeKind::Rectangle => 1,
        ShapeKind::RoundedRectangle => 2,
        ShapeKind::Ellipse => 3,
        ShapeKind::Diamond => 4,
        ShapeKind::Triangle => 5,
        ShapeKind::RightTriangle => 6,
        ShapeKind::Star => 12,
        ShapeKind::Arrow => 13,
        ShapeKind::ArrowLeft => 66,
        ShapeKind::ArrowDown => 67,
        ShapeKind::ArrowUp => 68,
        ShapeKind::Heart => 74,
        ShapeKind::FlowchartOr => 124,
        ShapeKind::TextBox => 202,
        _ if text => 202,
        _ => return None,
    })
}

/// A colour as a COLORREF.
fn colorref(c: Rgb) -> u32 {
    u32::from_le_bytes([c.0, c.1, c.2, 0])
}

impl Writer {
    /// A floating picture: its frame, then the picture in line for readers without shapes, unless
    /// it is hidden.
    pub(super) fn floating(&mut self, img: &model::Img, out: &mut String) {
        let mut pict = String::new();
        self.picture(img, &mut pict);
        let Some(f) = img.float.as_deref().filter(|f| can_place(f) && !pict.is_empty()) else {
            out.push_str(&pict);
            return;
        };
        out.push_str("{\\shp");
        open_frame(75, (img.w, img.h), Some(f), out);
        turned(f, out);
        prop(out, "pib", &pict);
        out.push('}');
        // The copy has nothing to hide it.
        if !f.hidden {
            out.push_str(&format!("{{\\shprslt{pict}}}"));
        }
        out.push('}');
    }

    /// A text box or drawing shape.
    pub(super) fn shape(
        &mut self,
        kind: ShapeKind,
        size: (f32, f32),
        float: Option<&Float>,
        text: &[FBlock],
        look: &model::BoxLook,
        out: &mut String,
    ) {
        let Some(shape_type) = shape_type(kind, !text.is_empty()) else { return };
        // Word writes a shape in line as the result of a SHAPE field.
        let in_line = !float.is_some_and(can_place);
        if in_line {
            out.push_str("{\\field\\fldlock{\\*\\fldinst SHAPE  \\\\* MERGEFORMAT }{\\fldrslt");
        }
        out.push_str("{\\shp");
        open_frame(shape_type, size, float, out);
        if let Some(f) = float {
            turned(f, out);
        }
        match &look.fill {
            Some(fill) => {
                prop(out, "fillColor", colorref(fill.main_color()));
                // Percent; a gradient is written as one colour.
                if let Fill::Solid { transparency, .. } = fill
                    && *transparency > 0.0
                {
                    prop(out, "fillOpacity", units(1.0 - (*transparency / 100.0).min(1.0), 65_536.0));
                }
            }
            None => prop(out, "fFilled", 0),
        }
        match look.line {
            Some((color, width)) => {
                prop(out, "lineColor", colorref(color));
                prop(out, "lineWidth", units(width, 12_700.0));
            }
            None => prop(out, "fLine", 0),
        }
        for (name, inset) in ["dxTextLeft", "dyTextTop", "dxTextRight", "dyTextBottom"].iter().zip(look.inset.into_iter().flatten()) {
            prop(out, name, units(inset, 12_700.0));
        }
        if look.auto_fit {
            prop(out, "fFitShapeToText", 1);
        }
        if !text.is_empty() {
            out.push_str("{\\shptxt ");
            // The paragraph the shape is in goes on with its own style.
            let base = std::mem::take(&mut self.base);
            self.blocks(text, false, "\\par", out, 0);
            self.base = base;
            out.push('}');
        }
        out.push_str(if in_line { "}}}}" } else { "}}" });
    }
}
