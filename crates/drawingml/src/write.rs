//! DrawingML writing: colours, fills, lines, effects, transforms and text.

use crate::style::{
    ColorBase, ColorRef, Compound, Dash, Effects, Fill, GradientFlip, GradientShape, Line, LineAlign, LineCap, LineJoin, PictureFill, PictureMode,
};
use crate::text::{
    Action, AutoFit, BodyProps, Bullet, Caps, Hyperlink, ListStyle, ParaProps, Paragraph, RunKind, RunProps, Spacing, Strike, TextBody,
};
use crate::{Xfrm, pt_to_emu};

use craft_xml::Writer;

use crate::part::Sink;
use crate::xmlx::{A, TagExt};

pub fn emu(pt: f64) -> i64 {
    pt_to_emu(pt).clamp(-27_273_042_316_900, 27_273_042_316_900)
}

/// Positive coordinate extent (ST_PositiveCoordinate).
pub fn emu_pos(pt: f64) -> i64 {
    emu(pt).max(0)
}

/// Fraction → 1/100 000.
pub fn pct(v: f64) -> i64 {
    if v.is_finite() { (v * 100_000.0).round().clamp(-2.0e9, 2.0e9) as i64 } else { 0 }
}

/// Degrees → 1/60 000 degree, normalised to 0..360.
pub fn ang(deg: f64) -> i64 {
    if !deg.is_finite() {
        return 0;
    }
    let d = deg.rem_euclid(360.0);
    ((d * 60_000.0).round() as i64).clamp(0, 21_599_999)
}

pub fn color(w: &mut Writer, c: &ColorRef) {
    let (tag, a) = match &c.base {
        ColorBase::Rgb { rgb } => ("a:srgbClr", A::new().a("val", rgb.hex())),
        ColorBase::Scheme { slot } => ("a:schemeClr", A::new().a("val", slot.xml_name())),
        // The reader keeps any name a file has; only names the schema allows are written.
        ColorBase::Preset { name } => ("a:prstClr", A::new().a("val", if crate::color::is_preset_name(name) { name } else { "black" })),
        ColorBase::System { name, last } => {
            ("a:sysClr", A::new().a("val", if crate::color::is_system_name(name) { name } else { "windowText" }).a("lastClr", last.hex()))
        }
    };
    let rgb_alpha = match &c.base {
        ColorBase::Rgb { rgb } if rgb.a < 255 && !c.mods.iter().any(|m| matches!(m, crate::color::ColorTransform::Alpha(_))) => {
            Some((rgb.a as i64 * 100_000 / 255) as i32)
        }
        _ => None,
    };
    if c.mods.is_empty() && rgb_alpha.is_none() {
        w.tag(tag).list(a).empty();
        return;
    }
    w.tag(tag).list(a).open();
    for m in &c.mods {
        let name = format!("a:{}", m.xml_name());
        match m.value() {
            Some(v) => w.tag(&name).attr("val", v).empty(),
            None => w.empty(&name, &[]),
        }
    }
    if let Some(al) = rgb_alpha {
        w.tag("a:alpha").attr("val", al).empty();
    }
    w.close();
}

pub fn solid(w: &mut Writer, c: &ColorRef) {
    w.open("a:solidFill", &[]);
    color(w, c);
    w.close();
}

/// Write a fill. `Fill::Background` (only meaningful on `p:sp`) writes nothing.
pub fn fill(w: &mut Writer, out: &mut dyn Sink, f: &Fill) {
    match f {
        Fill::None => w.empty("a:noFill", &[]),
        Fill::Solid { color: c } => solid(w, c),
        Fill::Gradient(g) => gradient(w, g),
        Fill::Picture(pf) => blip_fill(w, out, "a:blipFill", pf),
        Fill::Pattern(p) => {
            w.tag("a:pattFill").attr("prst", if p.preset.is_empty() { "pct5" } else { &p.preset }).open();
            w.open("a:fgClr", &[]);
            color(w, &p.fg);
            w.close();
            w.open("a:bgClr", &[]);
            color(w, &p.bg);
            w.close();
            w.close();
        }
        Fill::Group => w.empty("a:grpFill", &[]),
        Fill::Background => {}
    }
}

/// `a:blipFill` / `p:blipFill`.
pub fn blip_fill(w: &mut Writer, out: &mut dyn Sink, tag: &str, pf: &PictureFill) {
    // An image that lives outside the package is a linked picture: `a:blip` names it through
    // `r:link`; `r:embed` may only reference a part inside the package.
    let linked = out.media_linked(pf.media);
    let rid = out.media_rel(pf.media, "image").unwrap_or_else(|| out.placeholder_rel());
    w.tag(tag).attr("rotWithShape", if pf.upright { "0" } else { "1" }).open();
    let adj = &pf.adjust;
    let has_kids = pf.alpha.is_some()
        || pf.svg.is_some()
        || adj.brightness != 0.0
        || adj.contrast != 0.0
        || adj.grayscale
        || adj.duotone.is_some()
        || adj.clear_color.is_some()
        || adj.bilevel.is_some()
        || adj.alpha_inv
        || pf.artistic.is_some()
        || pf.layer.is_some();
    let a = if linked { A::new().a("r:link", &rid) } else { A::new().a("r:embed", &rid) };
    if has_kids {
        w.tag("a:blip").list(a).open();
        if let Some(c) = adj.clear_color {
            w.open("a:clrChange", &[]);
            w.open("a:clrFrom", &[]);
            color(w, &ColorRef::rgb(c));
            w.close();
            w.open("a:clrTo", &[]);
            color(w, &ColorRef::rgb(c).with(crate::color::ColorTransform::Alpha(0)));
            w.close();
            w.close();
        }
        if let Some(al) = pf.alpha {
            w.tag("a:alphaModFix").attr("amt", pct(al.clamp(0.0, 1.0))).empty();
        }
        if adj.alpha_inv {
            w.empty("a:alphaInv", &[]);
        }
        if let Some(t) = adj.bilevel {
            w.tag("a:biLevel").attr("thresh", pct(t.clamp(0.0, 1.0))).empty();
        }
        if let Some((d, l)) = &adj.duotone {
            w.open("a:duotone", &[]);
            color(w, d);
            color(w, l);
            w.close();
        }
        if adj.grayscale {
            w.empty("a:grayscl", &[]);
        }
        if adj.brightness != 0.0 || adj.contrast != 0.0 {
            w.tag("a:lum").attr("bright", pct(adj.brightness.clamp(-1.0, 1.0))).attr("contrast", pct(adj.contrast.clamp(-1.0, 1.0))).empty();
        }
        // The blip is the processed picture; the original rides in an `a14:imgLayer` with the
        // effects, as PowerPoint writes it.
        let art = pf.artistic.as_ref().filter(|a| a.effect.starts_with("artistic") && a.effect.chars().all(|c| c.is_ascii_alphanumeric()));
        // The effects as they came, while they are still what made this picture.
        let kept = pf.layer.as_deref().filter(|l| l.made == pf.media && art.is_none_or(|a| a.original == l.original));
        let kept = kept.and_then(|l| valid_effects(&l.effects).map(|(xml, artistic)| (l.original, xml, artistic)));
        let layer = match (art, kept) {
            (art, Some((original, xml, artistic))) if artistic.as_deref() == art.map(|a| a.effect.as_str()) => Some((original, xml.to_string())),
            (Some(a), _) => Some((a.original, format!("<a14:imgEffect><a14:{}/></a14:imgEffect>", a.effect))),
            _ => None,
        };
        let layer = layer.and_then(|(original, xml)| {
            let photo = out.media_name(original).is_some_and(|n| n.to_ascii_lowercase().ends_with(".wdp"));
            Some((out.media_rel(original, if photo { RT_HD_PHOTO } else { "image" })?, xml))
        });
        let svg = pf.svg.and_then(|id| out.media_rel(id, "image"));
        let extended = layer.is_some() || svg.is_some();
        if extended {
            w.open("a:extLst", &[]);
        }
        if let Some((orig, xml)) = layer {
            w.tag("a:ext").attr("uri", "{BEBA8EAE-BF5A-486C-A8C5-ECC9F3942E4B}").open();
            w.tag("a14:imgProps").attr("xmlns:a14", crate::ns::NS_A14).open();
            w.tag("a14:imgLayer").attr("r:embed", &orig).open();
            w.raw(&xml);
            w.close();
            w.close();
            w.close();
        }
        if let Some(svg) = svg {
            w.tag("a:ext").attr("uri", "{96DAC541-7B7A-43D3-8B79-37D633B846F1}").open();
            w.tag("asvg:svgBlip").attr("xmlns:asvg", "http://schemas.microsoft.com/office/drawing/2016/SVG/main").attr("r:embed", &svg).empty();
            w.close();
        }
        if extended {
            w.close();
        }
        w.close();
    } else {
        w.tag("a:blip").list(a).empty();
    }
    let c = pf.crop;
    if c.iter().any(|v| *v != 0.0) {
        w.tag("a:srcRect").attr("l", pct(c[0])).attr("t", pct(c[1])).attr("r", pct(c[2])).attr("b", pct(c[3])).empty();
    }
    match &pf.mode {
        PictureMode::Stretch { fill_rect: r } => {
            w.open("a:stretch", &[]);
            if r.iter().any(|v| *v != 0.0) {
                w.tag("a:fillRect").attr("l", pct(r[0])).attr("t", pct(r[1])).attr("r", pct(r[2])).attr("b", pct(r[3])).empty();
            } else {
                w.empty("a:fillRect", &[]);
            }
            w.close();
        }
        PictureMode::Tile { tx, ty, sx, sy, flip, align } => {
            let flip = match flip.as_str() {
                "x" | "y" | "xy" => flip.as_str(),
                _ => "none",
            };
            let algn = match align.as_str() {
                "tl" | "t" | "tr" | "l" | "ctr" | "r" | "bl" | "b" | "br" => align.as_str(),
                _ => "tl",
            };
            w.tag("a:tile")
                .attr("tx", emu(*tx))
                .attr("ty", emu(*ty))
                .attr("sx", pct(*sx))
                .attr("sy", pct(*sy))
                .attr("flip", flip)
                .attr("algn", algn)
                .empty();
        }
    }
    w.close();
}

pub fn line(w: &mut Writer, out: &mut dyn Sink, tag: &str, l: &Line) {
    let a = A::new()
        .o("w", l.width.map(|v| emu(v.clamp(0.0, 1584.0))))
        .o(
            "cap",
            l.cap.map(|c| match c {
                LineCap::Round => "rnd",
                LineCap::Square => "sq",
                LineCap::Flat => "flat",
            }),
        )
        .o("algn", l.align.map(LineAlign::xml))
        .o("cmpd", l.compound.map(Compound::xml));
    w.tag(tag).list(a).open();
    if let Some(f) = &l.fill {
        match f {
            Fill::None | Fill::Solid { .. } | Fill::Gradient(_) | Fill::Pattern(_) => fill(w, out, f),
            _ => {}
        }
    }
    match &l.dash {
        Some(Dash::Preset { name }) => {
            let n = if Dash::PRESETS.contains(&name.as_str()) { name.as_str() } else { "solid" };
            w.tag("a:prstDash").attr("val", n).empty();
        }
        Some(Dash::Custom { pattern }) if !pattern.is_empty() => {
            w.open("a:custDash", &[]);
            for (d, s) in pattern.iter().take(64) {
                w.tag("a:ds").attr("d", pct(*d).max(0)).attr("sp", pct(*s).max(0)).empty();
            }
            w.close();
        }
        _ => {}
    }
    match l.join {
        Some(LineJoin::Round) => w.empty("a:round", &[]),
        Some(LineJoin::Bevel) => w.empty("a:bevel", &[]),
        Some(LineJoin::Miter) => {
            let limit = l.miter_limit.filter(|limit| *limit <= i32::MAX as u32);
            w.tag("a:miter").attr_opt("lim", limit).empty();
        }
        None => {}
    }
    for (t, e) in [("a:headEnd", &l.head), ("a:tailEnd", &l.tail)] {
        if let Some(e) = e {
            let kind = match e.kind.as_str() {
                "triangle" | "stealth" | "diamond" | "oval" | "arrow" => e.kind.as_str(),
                _ => "none",
            };
            let sz = |s: &str| match s {
                "sm" | "lg" => s.to_string(),
                _ => "med".to_string(),
            };
            w.tag(t).attr("type", kind).attr("w", sz(&e.w)).attr("len", sz(&e.len)).empty();
        }
    }
    w.close();
}

fn shadow(w: &mut Writer, tag: &str, s: &crate::style::Shadow) {
    let mut a = A::new().a("blurRad", emu(s.blur).max(0)).a("dist", emu(s.dist).max(0)).a("dir", ang(s.dir));
    if tag == "a:outerShdw" {
        if s.sx != 1.0 {
            a = a.a("sx", pct(s.sx));
        }
        if s.sy != 1.0 {
            a = a.a("sy", pct(s.sy));
        }
        if s.kx != 0.0 {
            a = a.a("kx", (s.kx.clamp(-89.0, 89.0) * 60_000.0).round() as i64);
        }
        if s.ky != 0.0 {
            a = a.a("ky", (s.ky.clamp(-89.0, 89.0) * 60_000.0).round() as i64);
        }
        let algn = match s.align.as_str() {
            "tl" | "t" | "tr" | "l" | "ctr" | "r" | "bl" | "b" | "br" => s.align.as_str(),
            _ => "b",
        };
        a = a.a("algn", algn).a("rotWithShape", if s.rotate_with_shape { "1" } else { "0" });
    }
    w.tag(tag).list(a).open();
    color(w, &s.color);
    w.close();
}

fn gradient(w: &mut Writer, g: &crate::style::Gradient) {
    w.tag("a:gradFill")
        .attr_opt("flip", g.flip.map(GradientFlip::xml))
        .attr_opt("rotWithShape", g.rotate_with_shape.map(|r| if r { "1" } else { "0" }))
        .open();
    // No stops: no `a:gsLst`, so the gradient keeps taking them from its style's fill.
    let mut stops = g.stops.clone();
    if stops.len() == 1 {
        let mut s = stops[0].clone();
        s.pos = 1.0;
        stops.push(s);
    }
    if !stops.is_empty() {
        w.open("a:gsLst", &[]);
        for s in &stops {
            w.tag("a:gs").attr("pos", pct(s.pos.clamp(0.0, 1.0))).open();
            color(w, &s.color);
            w.close();
        }
        w.close();
    }
    match &g.shape {
        None => {}
        Some(GradientShape::Linear { angle, scaled }) => {
            w.tag("a:lin").attr("ang", ang(*angle)).attr("scaled", if *scaled { "1" } else { "0" }).empty()
        }
        Some(GradientShape::Path { path, focus }) => {
            let p = match path.as_str() {
                "rect" | "shape" | "circle" => path.as_str(),
                _ => "circle",
            };
            w.tag("a:path").attr("path", p).open();
            w.tag("a:fillToRect").attr("l", pct(focus[0])).attr("t", pct(focus[1])).attr("r", pct(focus[2])).attr("b", pct(focus[3])).empty();
            w.close();
        }
    }
    if g.tile.iter().any(|v| *v != 0.0) {
        let [l, t, r, b] = g.tile;
        w.tag("a:tileRect").attr("l", pct(l)).attr("t", pct(t)).attr("r", pct(r)).attr("b", pct(b)).empty();
    }
    w.close();
}

pub fn effects(w: &mut Writer, fx: &Effects) {
    w.open("a:effectLst", &[]);
    // Schema order: blur, fillOverlay, glow, innerShdw, outerShdw, prstShdw, reflection, softEdge.
    if let Some(ov) = &fx.fill_overlay {
        let blend = match ov.blend.as_str() {
            b @ ("over" | "mult" | "screen" | "darken" | "lighten") => b,
            _ => "over",
        };
        w.tag("a:fillOverlay").attr("blend", blend).open();
        match &ov.fill {
            Fill::Solid { color: c } => solid(w, c),
            Fill::Gradient(g) => gradient(w, g),
            _ => w.empty("a:noFill", &[]),
        }
        w.close();
    }
    if let Some(g) = &fx.glow {
        w.tag("a:glow").attr("rad", emu(g.radius).max(0)).open();
        color(w, &g.color);
        w.close();
    }
    if let Some(s) = &fx.inner_shadow {
        shadow(w, "a:innerShdw", s);
    }
    if let Some(s) = &fx.outer_shadow {
        shadow(w, "a:outerShdw", s);
    }
    if let Some(r) = &fx.reflection {
        w.tag("a:reflection")
            .list(
                A::new()
                    .a("blurRad", emu(r.blur).max(0))
                    .a("stA", pct(r.start_alpha.clamp(0.0, 1.0)))
                    .a("endA", pct(r.end_alpha.clamp(0.0, 1.0)))
                    .a("endPos", pct(r.end_pos.clamp(0.0, 1.0)))
                    .a("dist", emu(r.dist).max(0))
                    // Kept from a file as read: held to the schema's ranges so a stray value can't
                    // make PowerPoint repair the file (ST_PositiveFixedAngle, ST_FixedAngle,
                    // ST_PositiveFixedPercentage).
                    .o("stPos", r.st_pos.map(|v| v.clamp(0, 100_000)))
                    .o("dir", r.dir.map(|v| v.rem_euclid(21_600_000)))
                    .o("fadeDir", r.fade_dir.map(|v| v.rem_euclid(21_600_000)))
                    .o("sx", r.sx)
                    .o("sy", r.sy)
                    .o("kx", r.kx.map(|v| v.clamp(-5_399_999, 5_399_999)))
                    .o("ky", r.ky.map(|v| v.clamp(-5_399_999, 5_399_999)))
                    .o("algn", r.align.as_deref())
                    .b("rotWithShape", r.rotate_with_shape),
            )
            .empty();
    }
    if let Some(r) = fx.soft_edge {
        w.tag("a:softEdge").attr("rad", emu(r).max(0)).empty();
    }
    w.close();
}

/// `a:sp3d` for a bevel preset when the shape or theme style has no kept 3-D XML.
/// The preset name is limited to ASCII letters and digits so it cannot break the markup.
pub fn bevel_sp3d(preset: &str) -> Option<String> {
    if preset.is_empty() || preset.len() > 32 || !preset.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("<a:sp3d><a:bevelT prst=\"{preset}\"/></a:sp3d>"))
}

pub fn xfrm(w: &mut Writer, tag: &str, x: &Xfrm, child: Option<&Xfrm>) {
    let x = if x.is_finite() { *x } else { Xfrm::default() };
    let rot = ang(x.rot);
    w.tag(tag)
        .attr_opt("rot", (rot != 0).then_some(rot))
        .attr_opt("flipH", (x.flip_h).then_some(1))
        .attr_opt("flipV", (x.flip_v).then_some(1))
        .open();
    w.tag("a:off").attr("x", emu(x.x)).attr("y", emu(x.y)).empty();
    w.tag("a:ext").attr("cx", emu_pos(x.w)).attr("cy", emu_pos(x.h)).empty();
    if let Some(c) = child {
        let c = if c.is_finite() { *c } else { Xfrm::default() };
        w.tag("a:chOff").attr("x", emu(c.x)).attr("y", emu(c.y)).empty();
        w.tag("a:chExt").attr("cx", emu_pos(c.w)).attr("cy", emu_pos(c.h)).empty();
    }
    w.close();
}

// ---------------------------------------------------------------------------------------------
// Text

pub fn hyperlink(w: &mut Writer, out: &mut dyn Sink, tag: &str, h: &Hyperlink) {
    let (rid, action) = match &h.action {
        Action::Url { url } => {
            if url.is_empty() {
                return;
            }
            // A bare fragment (`#_ftn1`) points into the package, so it is not external.
            (out.rel("hyperlink", url, !url.starts_with('#')), None)
        }
        Action::Slide { slide } => match out.slide_rel(*slide) {
            Some(rid) => (rid, Some("ppaction://hlinksldjump".to_string())),
            None => return,
        },
        Action::NextSlide => (String::new(), Some("ppaction://hlinkshowjump?jump=nextslide".into())),
        Action::PreviousSlide => (String::new(), Some("ppaction://hlinkshowjump?jump=previousslide".into())),
        Action::FirstSlide => (String::new(), Some("ppaction://hlinkshowjump?jump=firstslide".into())),
        Action::LastSlide => (String::new(), Some("ppaction://hlinkshowjump?jump=lastslide".into())),
        Action::EndShow => (String::new(), Some("ppaction://hlinkshowjump?jump=endshow".into())),
        Action::LastViewed => (String::new(), Some("ppaction://hlinkshowjump?jump=lastslideviewed".into())),
        Action::CustomShow { name, returns } => {
            let id = out.custom_show_index(name).unwrap_or(0);
            let ret = if *returns { "true" } else { "false" };
            (String::new(), Some(format!("ppaction://customshow?id={id}&return={ret}")))
        }
        Action::Program { path } => {
            if path.is_empty() {
                return;
            }
            (out.rel("hyperlink", path, true), Some("ppaction://program".into()))
        }
        Action::PlayMedia => (String::new(), Some("ppaction://media".into())),
    };
    let attrs = A::new()
        .a("r:id", rid)
        .o("action", action)
        .o("tooltip", (!h.tooltip.is_empty()).then_some(h.tooltip.as_str()))
        .t("highlightClick", h.highlight_click)
        .t("endSnd", h.stop_sound);
    let sound = h.sound.and_then(|id| out.media_rel(id, "audio").map(|rid| (rid, id)));
    let Some((sound_rid, sound_id)) = sound else {
        w.tag(tag).list(attrs).empty();
        return;
    };
    w.tag(tag).list(attrs).open();
    let name = out.media_name(sound_id).map(|n| sound_label(&n)).unwrap_or_else(|| "sound.wav".into());
    w.tag("a:snd").attr("r:embed", sound_rid).attr("name", name).empty();
    w.close();
}

/// Display name PowerPoint stores on `a:snd`.
fn sound_label(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let label: String = file.chars().filter(|c| c.is_ascii() && !c.is_control() && *c != '"' && *c != '<' && *c != '>').take(80).collect();
    if label.is_empty() { "sound.wav".into() } else { label }
}

/// The relationship to a picture's original in the format PowerPoint keeps it.
const RT_HD_PHOTO: &str = "http://schemas.microsoft.com/office/2007/relationships/hdphoto";

/// The `a14:imgEffect` elements in `raw` if they can go in another part as they are, and the name of
/// the artistic effect among them.
pub(crate) fn valid_effects(raw: &str) -> Option<(&str, Option<String>)> {
    if raw.is_empty() || raw.len() > 64 * 1024 {
        return None;
    }
    let wrap = format!("<r xmlns:a14=\"{}\">{raw}</r>", crate::ns::NS_A14);
    // It is written as it is, so nothing in it may need repairing.
    let strict = crate::xmlx::options().strict();
    if crate::xmlx::has_rel_refs(&strict.parse(wrap.as_bytes()).ok()?) {
        return None;
    }
    // Whatever prefix the file has for the namespace.
    let names = craft_xml::Canonical::new(&[("a14", crate::ns::NS_A14)]);
    let doc = craft_xml::Options { names: craft_xml::Names::Canonical(&names), ns_decls: false, ..strict }.parse(wrap.as_bytes()).ok()?;
    let ours = |e: &craft_xml::El| e.prefix() == "a14";
    let whole = doc.elements().count() == doc.children.len() && doc.elements().all(|e| e.local() == "imgEffect" && ours(e) && e.elements().all(ours));
    let artistic = doc.elements().flat_map(|e| e.elements()).map(|e| e.local().to_string()).find(|n| n.starts_with("artistic"));
    whole.then_some((raw, artistic))
}

/// Validate an unmodelled 3-D fragment (`a:scene3d`, `a:sp3d`, `a:flatTx`) before writing raw XML.
pub fn valid_raw3d<'a>(raw: &'a str, allowed: &[&str]) -> Option<&'a str> {
    if raw.is_empty() || raw.len() > 64 * 1024 {
        return None;
    }
    let wrap = format!("<r xmlns:a=\"{}\">{raw}</r>", crate::ns::NS_A);
    let doc = crate::xmlx::parse(wrap.as_bytes()).ok()?;
    let els: Vec<_> = doc.elements().collect();
    (!els.is_empty()
        && els.len() <= allowed.len()
        && doc.children.len() == els.len()
        && els.iter().all(|e| e.prefix() == "a" && allowed.contains(&e.local()) && !crate::xmlx::has_rel_refs(e)))
    .then_some(raw)
}

pub fn body_pr(w: &mut Writer, b: &BodyProps) {
    let a = A::new()
        .o("rot", b.rot.map(|r| (r * 60_000.0).round().clamp(-21_600_000.0, 21_600_000.0) as i64))
        .o("vert", b.vert.map(|v| v.xml()))
        .o("wrap", b.wrap.map(|v| if v { "square" } else { "none" }))
        .o("lIns", b.inset_l.map(emu))
        .o("tIns", b.inset_t.map(emu))
        .o("rIns", b.inset_r.map(emu))
        .o("bIns", b.inset_b.map(emu))
        .o("numCol", b.columns.map(|c| c.clamp(1, 16)))
        .o("spcCol", b.col_spacing.map(|v| emu(v).max(0)))
        .b("rtlCol", b.rtl_col)
        .o("anchor", b.anchor.map(|a| a.xml()))
        .b("anchorCtr", b.anchor_ctr)
        .b("upright", b.upright)
        .b("spcFirstLastPara", b.space_first_last)
        .b("compatLnSpc", b.compat_ln_spc)
        .o("vertOverflow", b.vert_overflow.map(|v| v.xml()))
        .o("horzOverflow", crate::text::TextOverflow::horz_xml(b.horz_overflow));
    let warp = b.warp.as_deref().filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()));
    let raw3d = b.raw3d.as_deref().and_then(|s| valid_raw3d(s, &["scene3d", "sp3d", "flatTx"]));
    if warp.is_none() && b.autofit.is_none() && raw3d.is_none() {
        w.tag("a:bodyPr").list(a).empty();
        return;
    }
    w.tag("a:bodyPr").list(a).open();
    if let Some(p) = warp {
        w.tag("a:prstTxWarp").attr("prst", p).open();
        let adj: Vec<(usize, i64)> =
            b.warp_adj.iter().take(8).enumerate().filter(|(_, v)| v.is_finite()).map(|(i, v)| (i, v.round().clamp(-2.0e9, 2.0e9) as i64)).collect();
        if adj.is_empty() {
            w.empty("a:avLst", &[]);
        } else {
            let single = crate::warp::adjust_count(p) <= 1 && b.warp_adj.len() == 1;
            w.open("a:avLst", &[]);
            for (i, v) in adj {
                let n = if single { "adj".to_string() } else { format!("adj{}", i + 1) };
                w.tag("a:gd").attr("name", n).attr("fmla", format!("val {v}")).empty();
            }
            w.close();
        }
        w.close();
    }
    match b.autofit {
        Some(AutoFit::None) => w.empty("a:noAutofit", &[]),
        Some(AutoFit::Shape) => w.empty("a:spAutoFit", &[]),
        Some(AutoFit::Shrink { font_scale, line_reduction }) => {
            // A scale the model holds is written, 100 % included: reopening then keeps the same
            // "draw the saved scale" state instead of becoming a bare `<a:normAutofit/>` (#724).
            let fs = font_scale.map(|s| pct(s.clamp(0.01, 1.0)));
            let lr = pct(line_reduction.clamp(0.0, 1.0));
            w.tag("a:normAutofit").attr_opt("fontScale", fs).attr_opt("lnSpcReduction", (lr != 0).then_some(lr)).empty();
        }
        None => {}
    }
    if let Some(raw) = raw3d {
        w.raw(raw);
    }
    w.close();
}

fn spacing(w: &mut Writer, tag: &str, s: &Spacing) {
    w.open(tag, &[]);
    match s {
        Spacing::Pct(v) => w.tag("a:spcPct").attr("val", pct(v.clamp(0.0, 132.0))).empty(),
        Spacing::Pts(v) => w.tag("a:spcPts").attr("val", (v.clamp(0.0, 1584.0) * 100.0).round() as i64).empty(),
    }
    w.close();
}

pub fn is_default_ppr(p: &ParaProps) -> bool {
    *p == ParaProps::default()
}

/// `a:pPr` / `a:lvlNpPr`.
pub fn ppr(w: &mut Writer, out: &mut dyn Sink, tag: &str, level: Option<u8>, p: &ParaProps, def: Option<&RunProps>) {
    let a = A::new()
        .o("marL", p.margin_left.map(|v| emu(v.clamp(0.0, 4032.0))))
        .o("marR", p.margin_right.map(|v| emu(v.clamp(0.0, 4032.0))))
        .o("lvl", level.filter(|l| *l > 0).map(|l| l.min(8)))
        .o("indent", p.indent.map(|v| emu(v.clamp(-4032.0, 4032.0))))
        .o("algn", p.align.map(|a| a.xml()))
        .o("defTabSz", p.default_tab.map(|v| emu(v).max(0)))
        .b("rtl", p.rtl)
        .b("eaLnBrk", p.east_asian_line_break)
        .b("latinLnBrk", p.latin_line_break)
        .b("hangingPunct", p.hanging_punct)
        .o("fontAlgn", p.font_align.as_deref().filter(|f| matches!(*f, "auto" | "t" | "ctr" | "base" | "b")));
    let has_kids = p.line_spacing.is_some()
        || p.space_before.is_some()
        || p.space_after.is_some()
        || p.bullet.is_some()
        || p.bullet_font.is_some()
        || p.bullet_font_follow_text.is_some()
        || p.bullet_color.is_some()
        || p.bullet_color_follow_text.is_some()
        || p.bullet_size.is_some()
        || p.bullet_size_points.is_some()
        || p.bullet_size_follow_text.is_some()
        || p.tabs.is_some()
        || def.is_some();
    if !has_kids {
        w.tag(tag).list(a).empty();
        return;
    }
    w.tag(tag).list(a).open();
    if let Some(s) = &p.line_spacing {
        spacing(w, "a:lnSpc", s);
    }
    if let Some(s) = &p.space_before {
        spacing(w, "a:spcBef", s);
    }
    if let Some(s) = &p.space_after {
        spacing(w, "a:spcAft", s);
    }
    if p.bullet_color.is_none() && p.bullet_color_follow_text == Some(true) {
        w.empty("a:buClrTx", &[]);
    } else if let Some(c) = &p.bullet_color {
        w.open("a:buClr", &[]);
        color(w, c);
        w.close();
    }
    if p.bullet_size.is_none() && p.bullet_size_points.is_none() && p.bullet_size_follow_text == Some(true) {
        w.empty("a:buSzTx", &[]);
    } else if let Some(s) = p.bullet_size_points.filter(|s| s.is_finite() && (1.0..=4000.0).contains(s)) {
        w.tag("a:buSzPts").attr("val", ((s * 100.0).round() as u32).to_string()).empty();
    } else if let Some(s) = p.bullet_size {
        w.tag("a:buSzPct").attr("val", pct(s.clamp(0.25, 4.0))).empty();
    }
    if p.bullet_font.is_none() && p.bullet_font_follow_text == Some(true) {
        w.empty("a:buFontTx", &[]);
    } else if let Some(f) = &p.bullet_font {
        w.tag("a:buFont").attr("typeface", f).empty();
    }
    match &p.bullet {
        Some(Bullet::None) => w.empty("a:buNone", &[]),
        Some(Bullet::Char { char }) => w.tag("a:buChar").attr("char", if char.is_empty() { "•" } else { char }).empty(),
        Some(Bullet::AutoNum { scheme, start_at }) => {
            let s = if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric()) { "arabicPeriod" } else { scheme };
            w.tag("a:buAutoNum").attr("type", s).attr_opt("startAt", (*start_at != 1).then_some((*start_at).clamp(1, 32767))).empty();
        }
        Some(Bullet::Picture { media }) => match out.media_rel(*media, "image") {
            Some(rid) => {
                w.open("a:buBlip", &[]);
                let a = if out.media_linked(*media) { A::new().a("r:link", &rid) } else { A::new().a("r:embed", &rid) };
                w.tag("a:blip").list(a).empty();
                w.close();
            }
            None => w.tag("a:buChar").attr("char", "•").empty(),
        },
        None => {}
    }
    if let Some(t) = &p.tabs {
        w.open("a:tabLst", &[]);
        for tab in t.iter().take(32) {
            let al = match tab.align.as_str() {
                "ctr" | "r" | "dec" => tab.align.as_str(),
                _ => "l",
            };
            w.tag("a:tab").attr("pos", emu(tab.pos)).attr("algn", al).empty();
        }
        w.close();
    }
    if let Some(d) = def {
        rpr(w, out, "a:defRPr", d);
    }
    w.close();
}

fn typeface(w: &mut Writer, tag: &str, f: &Option<String>) {
    if let Some(f) = f {
        w.tag(tag).attr("typeface", f).empty();
    }
}

/// `a:rPr`, `a:defRPr`, `a:endParaRPr`.
pub fn rpr(w: &mut Writer, out: &mut dyn Sink, tag: &str, r: &RunProps) {
    let a = A::new()
        .o("lang", r.lang.as_deref().filter(|l| !l.is_empty()))
        .o("altLang", r.alt_lang.as_deref().filter(|l| !l.is_empty()))
        .o("sz", r.size.map(|s| (s.clamp(1.0, 4000.0) * 100.0).round() as i64))
        .b("b", r.bold)
        .b("i", r.italic)
        .o("u", r.underline.as_deref().filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_alphanumeric())))
        .o(
            "strike",
            r.strike.map(|s| match s {
                Strike::None => "noStrike",
                Strike::Single => "sngStrike",
                Strike::Double => "dblStrike",
            }),
        )
        .o("kern", r.kern.map(|k| (k.clamp(0.0, 4000.0) * 100.0).round() as i64))
        .o(
            "cap",
            r.caps.map(|c| match c {
                Caps::None => "none",
                Caps::Small => "small",
                Caps::All => "all",
            }),
        )
        .o("spc", r.spacing.map(|s| (s.clamp(-4000.0, 4000.0) * 100.0).round() as i64))
        .o("baseline", r.baseline.map(|b| pct(b.clamp(-10.0, 10.0))))
        .b("noProof", r.no_proof)
        .b("normalizeH", r.normalize_height);
    // A run with its own list writes it even when empty: that empty list turns inherited effects off.
    let has_fx = r.shadow.is_some()
        || r.inner_shadow.is_some()
        || r.glow.is_some()
        || r.reflection.is_some()
        || r.soft_edge.is_some()
        || r.own_effects == Some(true);
    let has_kids = r.outline.is_some()
        || r.fill.is_some()
        || has_fx
        || r.highlight.is_some()
        || r.underline_color.is_some()
        || r.font.is_some()
        || r.font_ea.is_some()
        || r.font_cs.is_some()
        || r.font_sym.is_some()
        || r.link.is_some()
        || r.hover.is_some();
    if !has_kids {
        w.tag(tag).list(a).empty();
        return;
    }
    w.tag(tag).list(a).open();
    if let Some(l) = &r.outline {
        line(w, out, "a:ln", l);
    }
    if let Some(f) = &r.fill {
        match f {
            Fill::Background => {}
            f => fill(w, out, f),
        }
    }
    if has_fx {
        // Same child order as a shape's effect list: glow, inner shadow, outer shadow, reflection, soft edge.
        effects(
            w,
            &Effects {
                outer_shadow: r.shadow.clone(),
                inner_shadow: r.inner_shadow.clone(),
                glow: r.glow.clone(),
                reflection: r.reflection.clone(),
                soft_edge: r.soft_edge,
                ..Default::default()
            },
        );
    }
    if let Some(h) = &r.highlight {
        w.open("a:highlight", &[]);
        color(w, h);
        w.close();
    }
    if let Some(c) = &r.underline_color {
        w.open("a:uFill", &[]);
        solid(w, c);
        w.close();
    }
    typeface(w, "a:latin", &r.font);
    typeface(w, "a:ea", &r.font_ea);
    typeface(w, "a:cs", &r.font_cs);
    typeface(w, "a:sym", &r.font_sym);
    if let Some(h) = &r.link {
        hyperlink(w, out, "a:hlinkClick", h);
    }
    // Schema order: hlinkClick, hlinkMouseOver.
    if let Some(h) = &r.hover {
        hyperlink(w, out, "a:hlinkMouseOver", h);
    }
    w.close();
}

/// `a:lstStyle`-like element (`a:lstStyle`, `p:titleStyle`, `p:defaultTextStyle`…).
pub fn list_style(w: &mut Writer, out: &mut dyn Sink, tag: &str, ls: &ListStyle) {
    if ls.is_empty() {
        w.empty(tag, &[]);
        return;
    }
    w.open(tag, &[]);
    if let Some(l) = &ls.default_level {
        let def = (l.run != RunProps::default()).then_some(&l.run);
        ppr(w, out, "a:defPPr", None, &l.para, def);
    }
    for (i, l) in ls.levels.iter().enumerate().take(9) {
        if let Some(l) = l {
            let t = format!("a:lvl{}pPr", i + 1);
            let def = (l.run != RunProps::default()).then_some(&l.run);
            ppr(w, out, &t, None, &l.para, def);
        }
    }
    w.close();
}

/// Write `<tag>` text body (`p:txBody`, `a:txBody`). `math` selects the OMML form of equations.
pub fn text_body(w: &mut Writer, out: &mut dyn Sink, tag: &str, tb: &TextBody, math: bool) {
    w.open(tag, &[]);
    body_pr(w, &tb.body);
    list_style(w, out, "a:lstStyle", &tb.list_style);
    if tb.paragraphs.is_empty() {
        w.empty("a:p", &[]);
    }
    for (pi, p) in tb.paragraphs.iter().enumerate() {
        paragraph(w, out, p, math, pi);
    }
    w.close();
}

fn run_text(w: &mut Writer, out: &mut dyn Sink, text: &str, props: &RunProps) {
    // The run's properties are the same for every piece and line break: serialize them once.
    let mut rpr_xml: Option<String> = None;
    let mut put_rpr = |w: &mut Writer| match &rpr_xml {
        Some(xml) => w.raw(xml),
        None => {
            let start = w.as_str().len();
            rpr(w, out, "a:rPr", props);
            rpr_xml = Some(w.as_str().get(start..).unwrap_or_default().to_string());
        }
    };
    for (i, piece) in text.split(['\n', '\u{b}']).enumerate() {
        if i > 0 {
            w.open("a:br", &[]);
            put_rpr(w);
            w.close();
        }
        if piece.is_empty() && i > 0 {
            continue;
        }
        w.open("a:r", &[]);
        put_rpr(w);
        w.leaf("a:t", &[], piece);
        w.close();
    }
}

pub fn paragraph(w: &mut Writer, out: &mut dyn Sink, p: &Paragraph, math: bool, index: usize) {
    w.open("a:p", &[]);
    let def = (p.def_props != RunProps::default()).then_some(&p.def_props);
    if p.level > 0 || !is_default_ppr(&p.props) || def.is_some() {
        ppr(w, out, "a:pPr", Some(p.level), &p.props, def);
    }
    for (ri, r) in p.runs.iter().enumerate() {
        match &r.kind {
            RunKind::Text => run_text(w, out, &r.text, &r.props),
            RunKind::Break => {
                w.open("a:br", &[]);
                rpr(w, out, "a:rPr", &r.props);
                w.close();
            }
            RunKind::Field { field } => {
                let id = crate::table::styles::guid(&format!("{}:{index}:{ri}:{field}", out.part_name()));
                let ty = (!field.is_empty() && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some(field.as_str());
                w.tag("a:fld").attr("id", id).attr_opt("type", ty).open();
                rpr(w, out, "a:rPr", &r.props);
                w.leaf("a:t", &[], &r.text);
                w.close();
            }
            RunKind::Math { omml } => {
                if math && !omml.is_empty() {
                    w.tag("a14:m").attr("xmlns:a14", crate::ns::NS_A14).open();
                    w.raw(omml);
                    w.close();
                } else {
                    run_text(w, out, &r.text, &r.props);
                }
            }
        }
    }
    if p.end_props != RunProps::default() {
        rpr(w, out, "a:endParaRPr", &p.end_props);
    }
    w.close();
}

pub fn has_math(tb: &TextBody) -> bool {
    tb.paragraphs.iter().flat_map(|p| &p.runs).any(|r| matches!(&r.kind, RunKind::Math { omml } if !omml.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;

    #[test]
    fn effects_are_kept_only_when_they_can_be_written_as_they_are() {
        let fx = format!(r#"<fx:imgEffect xmlns:fx="{}"><fx:artisticBlur radius="7"/></fx:imgEffect>"#, crate::ns::NS_A14);
        for raw in [r#"<a14:imgEffect><a14:artisticBlur radius="7"/></a14:imgEffect>"#, &fx] {
            assert_eq!(valid_effects(raw), Some((raw, Some("artisticBlur".into()))));
        }
        let other = fx.replace(crate::ns::NS_A14, "urn:x");
        for raw in ["</r>", "<a14:imgEffect/></r>", "</r><r>", "<a14:imgEffect>", "<a14:imgEffect/>&x;", "<fx:imgEffect/>", &other] {
            assert_eq!(valid_effects(raw), None, "{raw}");
        }
    }

    #[test]
    fn unknown_preset_and_system_names_save_as_black_and_window_text() {
        let write = |base: ColorBase| {
            let mut w = Writer::new();
            color(&mut w, &ColorRef { base, mods: vec![] });
            w.finish()
        };
        assert_eq!(write(ColorBase::Preset { name: "notAColor".into() }), r#"<a:prstClr val="black"/>"#);
        assert_eq!(write(ColorBase::Preset { name: "darkBlue".into() }), r#"<a:prstClr val="darkBlue"/>"#);
        let last = Rgba::rgb(0x12, 0x34, 0x56);
        assert_eq!(write(ColorBase::System { name: "notAColor".into(), last }), r#"<a:sysClr val="windowText" lastClr="123456"/>"#);
        assert_eq!(write(ColorBase::System { name: "3dLight".into(), last }), r#"<a:sysClr val="3dLight" lastClr="123456"/>"#);
    }

    /// A gradient is written as it was read: its stops in file order, and no `a:lin`, `a:path` or
    /// `rotWithShape` where the file had none (each app has its own default for them).
    #[test]
    fn a_gradient_writes_back_what_it_read() {
        let src = br#"<a:gradFill xmlns:a="x"><a:gsLst><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs></a:gsLst></a:gradFill>"#;
        let g = crate::read::gradient(&crate::xmlx::parse(src).unwrap());
        assert_eq!((g.shape.clone(), g.rotate_with_shape), (None, None));
        assert_eq!(g.stops.iter().map(|s| s.pos).collect::<Vec<_>>(), [1.0, 0.0], "file order");
        assert_eq!(g.sorted_stops().iter().map(|s| s.pos).collect::<Vec<_>>(), [0.0, 1.0]);
        let mut w = Writer::new();
        gradient(&mut w, &g);
        let out = w.finish();
        assert!(out.starts_with("<a:gradFill>"), "{out}");
        assert!(!out.contains("a:lin") && !out.contains("a:path"), "{out}");
        assert!(out.find("0000FF") < out.find("FF0000"), "{out}");
        let back = crate::read::gradient(&crate::xmlx::parse(out.replace("<a:gradFill>", r#"<a:gradFill xmlns:a="x">"#).as_bytes()).unwrap());
        assert_eq!(back, g);
        // Stated ones are kept.
        let src = br#"<a:gradFill xmlns:a="x" rotWithShape="0"><a:lin ang="0" scaled="1"/></a:gradFill>"#;
        let g = crate::read::gradient(&crate::xmlx::parse(src).unwrap());
        assert_eq!((g.shape, g.rotate_with_shape), (Some(GradientShape::Linear { angle: 0.0, scaled: true }), Some(false)));
    }

    /// A model saved before `shape` and `rotateWithShape` were optional reads as it did.
    #[test]
    fn a_gradient_saved_before_reads_the_same() {
        let old = r#"{"stops":[],"shape":{"kind":"linear","angle":90.0}}"#;
        let g: crate::style::Gradient = serde_json::from_str(old).unwrap();
        assert_eq!((g.shape, g.rotate_with_shape), (Some(GradientShape::Linear { angle: 90.0, scaled: false }), Some(true)));
        let none = crate::style::Gradient { stops: vec![], shape: None, flip: None, rotate_with_shape: None, tile: [0.0; 4] };
        let back: crate::style::Gradient = serde_json::from_str(&serde_json::to_string(&none).unwrap()).unwrap();
        assert_eq!(back, none);
    }
}
