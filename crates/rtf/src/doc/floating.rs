//! Floating pictures written as picture frames (RTF 1.9.1, "Word 97 Through Word 2007 RTF for
//! Drawing Objects (Shapes)"), which `super::shape` reads back.

use craft_wordmodel::Document;
use craft_wordmodel::para::{Anchor, Float, FloatAlign, InlineObject, Wrap, WrapText};

use super::export::Writer;
use super::model;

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

impl Writer {
    /// A floating picture: its frame, then the picture in line for readers without shapes, unless
    /// it is hidden.
    pub(super) fn floating(&mut self, img: &model::Img, out: &mut String) {
        let mut pict = String::new();
        self.picture(img, &mut pict);
        let Some((f, (h, v))) = img.float.as_deref().and_then(|f| Some((f, from_h(f).zip(from_v(f))?))) else {
            out.push_str(&pict);
            return;
        };
        if pict.is_empty() {
            return;
        }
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
            "{{\\shp{{\\*\\shpinst\\shpleft{l}\\shptop{t}\\shpright{}\\shpbottom{}\\shpbx{}\\shpbxignore\\shpby{}\\shpbyignore\\shpwr{wrap}\\shpfblwtxt{behind}",
            l + units(img.w, 20.0),
            t + units(img.h, 20.0),
            h.0,
            v.0,
        ));
        let mut prop = |name: &str, value: &str| out.push_str(&format!("{{\\sp{{\\sn {name}}}{{\\sv {value}}}}}"));
        prop("shapeType", "75");
        for (name, value, usual) in [
            ("posh", i64::from(align(f.h_align)), 0),
            ("posrelh", i64::from(h.1), -1),
            ("posv", i64::from(align(f.v_align)), 0),
            ("posrelv", i64::from(v.1), -1),
            ("dxWrapDistLeft", units(f.dist, 12_700.0), -1),
            ("dxWrapDistRight", units(f.dist, 12_700.0), -1),
            ("dyWrapDistTop", units(f.dist_top, 12_700.0), 0),
            ("dyWrapDistBottom", units(f.dist_bottom, 12_700.0), 0),
            ("rotation", units(f.rot, 65_536.0), 0),
            ("fFlipH", i64::from(f.flip_h), 0),
            ("fFlipV", i64::from(f.flip_v), 0),
            ("fHidden", i64::from(f.hidden), 0),
            ("fBehindDocument", behind, 0),
        ] {
            if value != usual {
                prop(name, &value.to_string());
            }
        }
        prop("pib", &pict);
        out.push('}');
        // The copy has nothing to hide it.
        if !f.hidden {
            out.push_str(&format!("{{\\shprslt{pict}}}"));
        }
        out.push('}');
    }
}
