//! PowerPoint 2002+ animations: the slide's time node tree and build list ([MS-PPT]
//! `ExtTimeNodeContainer`, `BuildListContainer`, in the slide's `___PPT10` binary tag). The tree is
//! PresentationML's `p:timing` in records, so it is spelled out as that markup and read by
//! craft-pptx's timing reader.

use std::fmt::Write;

use craft_pptx::{Animation, Shape, ShapeId};

use crate::doc::rt;
use crate::record::{Rec, Records};

pub(crate) const EXT_TIME_NODE: u16 = 0xF144;
const TIME_CONDITION_CONTAINER: u16 = 0xF125;
const TIME_NODE: u16 = 0xF127;
const TIME_CONDITION: u16 = 0xF128;
const TIME_MODIFIER: u16 = 0xF129;
const TIME_BEHAVIOR_CONTAINER: u16 = 0xF12A;
const CLIENT_VISUAL_ELEMENT: u16 = 0xF13C;
const TIME_PROPERTY_LIST: u16 = 0xF13D;
const TIME_VARIANT: u16 = 0xF142;
const SUB_EFFECT: u16 = 0xF145;
const VISUAL_SHAPE: u16 = 0x2AFB;
const VISUAL_PAGE: u16 = 0x2B01;
const BUILD_LIST: u16 = 0x2B02;
const BUILD_ATOM: u16 = 0x2B03;
const PARA_BUILD: u16 = 0x2B08;
const PARA_BUILD_ATOM: u16 = 0x2B09;

/// Behaviour containers and their atoms, by the element they stand for.
const BEHAVIOURS: [(u16, u16, &str); 8] = [
    (0xF12B, 0xF134, "anim"),
    (0xF12C, 0xF135, "animClr"),
    (0xF12D, 0xF136, "animEffect"),
    (0xF12E, 0xF137, "animMotion"),
    (0xF12F, 0xF138, "animRot"),
    (0xF130, 0xF139, "animScale"),
    (0xF131, 0xF13A, "set"),
    (0xF132, 0xF13B, "cmd"),
];

/// Time nodes read from one slide, and how deep they may nest.
const MAX_NODES: usize = 10_000;
const MAX_DEPTH: usize = 64;

/// The records of the slide's `___PPT10` tag, when it has one.
fn ppt10<'a>(slide: &Rec<'a>) -> Option<Records<'a>> {
    let tag = slide
        .child(rt::PROG_TAGS)?
        .children_of(rt::PROG_BINARY_TAG)
        .find(|t| t.child(rt::CSTRING).is_some_and(|n| crate::doc::cstring_units(n.data).eq("___PPT10".encode_utf16())))?;
    Some(Records::new(tag.child(rt::BINARY_TAG_DATA)?.data))
}

/// The file shape ids the slide's time node tree animates.
pub(crate) fn targets(slide: &Rec) -> std::collections::HashSet<u32> {
    fn walk(r: &Rec, depth: usize, seen: &mut usize, out: &mut std::collections::HashSet<u32>) {
        for c in r.children() {
            *seen += 1;
            if depth > MAX_DEPTH || *seen > MAX_NODES * 16 {
                return;
            }
            if c.kind == VISUAL_SHAPE {
                out.extend(c.u32(8));
            }
            walk(&c, depth + 1, seen, out);
        }
    }
    let mut out = std::collections::HashSet::new();
    let mut seen = 0;
    for r in ppt10(slide).into_iter().flatten().filter(|r| r.kind == EXT_TIME_NODE) {
        walk(&r, 0, &mut seen, &mut out);
    }
    out
}

/// The slide's animations from its time node tree; `None` when it has none, so the PowerPoint 97
/// build settings apply. `lookup` maps a shape id in the file to the slide's.
/// The slide's animations, with `sound` giving the media of a sound in the document's collection.
pub(crate) fn read(
    slide: &Rec,
    shapes: &[Shape],
    lookup: &dyn Fn(u32) -> Option<ShapeId>,
    sound: &mut dyn FnMut(u32) -> Option<craft_pptx::MediaId>,
) -> Option<Vec<Animation>> {
    let xml = timing_xml(slide, shapes, lookup)?;
    Some(craft_pptx::anim::animations_from_timing(xml.as_bytes(), lookup, shapes, &mut |r| r.parse().ok().and_then(&mut *sound)))
}

/// The slide's time node tree and build list as `p:timing` markup.
pub(crate) fn timing_xml(slide: &Rec, shapes: &[Shape], lookup: &dyn Fn(u32) -> Option<ShapeId>) -> Option<String> {
    let records: Vec<Rec> = ppt10(slide)?.collect();
    let root = records.iter().find(|r| r.kind == EXT_TIME_NODE)?;
    let mut w = Markup { out: String::new(), nodes: 0, shapes, lookup };
    w.out.push_str(r#"<p:timing xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:tnLst>"#);
    w.node(root, 0);
    w.out.push_str("</p:tnLst>");
    if let Some(list) = records.iter().find(|r| r.kind == BUILD_LIST) {
        w.out.push_str("<p:bldLst>");
        for b in list.children_of(PARA_BUILD) {
            let (Some(atom), Some(para)) = (b.child(BUILD_ATOM), b.child(PARA_BUILD_ATOM)) else { continue };
            let build = match para.u32(0) {
                Some(0) => "allAtOnce",
                Some(1) => "p",
                Some(2) => "cust",
                _ => "whole",
            };
            let _ = write!(w.out, r#"<p:bldP spid="{}" grpId="{}" build="{build}"/>"#, atom.u32(8).unwrap_or(0), atom.u32(4).unwrap_or(0));
        }
        w.out.push_str("</p:bldLst>");
    }
    w.out.push_str("</p:timing>");
    Some(w.out)
}

/// A `TimeVariant`'s value as markup text: bool, int, float or string.
fn variant(r: &Rec) -> Option<String> {
    Some(match r.u8(0)? {
        0 => (r.u8(1)? != 0).to_string(),
        1 => r.i32(1)?.to_string(),
        2 => f32::from_le_bytes(r.data.get(1..5)?.try_into().ok()?).to_string(),
        3 => String::from_utf16_lossy(&crate::doc::cstring_units(r.data.get(1..)?).collect::<Vec<u16>>()),
        _ => return None,
    })
}

fn f32_at(r: &Rec, at: usize) -> Option<f32> {
    r.u32(at).map(f32::from_bits).filter(|v| v.is_finite())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

struct Markup<'s> {
    out: String,
    nodes: usize,
    shapes: &'s [Shape],
    lookup: &'s dyn Fn(u32) -> Option<ShapeId>,
}

impl Markup<'_> {
    fn node(&mut self, r: &Rec, depth: usize) {
        if depth > MAX_DEPTH || self.nodes >= MAX_NODES {
            return;
        }
        self.nodes += 1;
        let atom = r.child(TIME_NODE);
        let flags = atom.and_then(|a| a.u32(28)).unwrap_or(0);
        let ty = if flags & 0x8 != 0 { atom.and_then(|a| a.u32(8)).unwrap_or(0) } else { 0 };
        match ty {
            1 => {
                self.out.push_str("<p:seq>");
                self.ctn(r, depth);
                self.conds(r, 3, "nextCondLst");
                self.conds(r, 4, "prevCondLst");
                self.out.push_str("</p:seq>");
            }
            3 => self.behaviour(r, depth),
            4 => {
                self.out.push_str("<p:audio><p:cMediaNode>");
                self.ctn(r, depth);
                self.target(r.child(CLIENT_VISUAL_ELEMENT));
                self.out.push_str("</p:cMediaNode></p:audio>");
            }
            _ => {
                self.out.push_str("<p:par>");
                self.ctn(r, depth);
                self.out.push_str("</p:par>");
            }
        }
    }

    /// The node's `p:cTn`: its timing, its effect settings and its children.
    fn ctn(&mut self, r: &Rec, depth: usize) {
        self.out.push_str("<p:cTn");
        if let Some(a) = r.child(TIME_NODE) {
            let flags = a.u32(28).unwrap_or(0);
            if flags & 0x10 != 0 {
                match a.i32(24) {
                    Some(d) if d < 0 => self.out.push_str(r#" dur="indefinite""#),
                    Some(d) => {
                        let _ = write!(self.out, r#" dur="{d}""#);
                    }
                    None => {}
                }
            }
            if flags & 0x1 != 0 {
                let fill = match a.u32(12) {
                    Some(1 | 4) => "remove",
                    Some(2) => "transition",
                    Some(3) => "hold",
                    _ => "freeze",
                };
                let _ = write!(self.out, r#" fill="{fill}""#);
            }
            if flags & 0x2 != 0 {
                let restart = match a.u32(4) {
                    Some(1) => "always",
                    Some(2) => "whenNotActive",
                    _ => "never",
                };
                let _ = write!(self.out, r#" restart="{restart}""#);
            }
        }
        if let Some(list) = r.child(TIME_PROPERTY_LIST) {
            for p in list.children_of(TIME_VARIANT) {
                let Some(v) = variant(&p) else { continue };
                let (name, value) = match p.instance {
                    0x9 => ("presetID", v),
                    0xA => ("presetSubtype", v),
                    0xB => (
                        "presetClass",
                        match v.as_str() {
                            "1" => "entr",
                            "2" => "exit",
                            "3" => "emph",
                            "4" => "path",
                            "5" => "verb",
                            _ => "mediacall",
                        }
                        .into(),
                    ),
                    0xD => ("afterEffect", if v == "true" || v == "1" { "1" } else { "0" }.into()),
                    0x13 => ("grpId", v),
                    0x14 => {
                        let kinds = [
                            "clickEffect",
                            "withEffect",
                            "afterEffect",
                            "mainSeq",
                            "interactiveSeq",
                            "clickPar",
                            "withGroup",
                            "afterGroup",
                            "tmRoot",
                        ];
                        match v.parse::<usize>().ok().and_then(|n| kinds.get(n.wrapping_sub(1))) {
                            Some(k) => ("nodeType", (*k).into()),
                            None => continue,
                        }
                    }
                    _ => continue,
                };
                let _ = write!(self.out, r#" {name}="{}""#, escape(&value));
            }
        }
        for m in r.children_of(TIME_MODIFIER) {
            let value = m.u32(4).unwrap_or(0);
            let frac = |v: u32| (f32::from_bits(v).clamp(0.0, 1.0) * 100_000.0).round() as i64;
            match m.u32(0) {
                Some(0) => {
                    let n = f32::from_bits(value);
                    if n.is_infinite() || n < 0.0 {
                        self.out.push_str(r#" repeatCount="indefinite""#);
                    } else if n.is_finite() {
                        let _ = write!(self.out, r#" repeatCount="{}""#, (n * 1000.0).round() as i64);
                    }
                }
                Some(3) => {
                    let _ = write!(self.out, r#" accel="{}""#, frac(value));
                }
                Some(4) => {
                    let _ = write!(self.out, r#" decel="{}""#, frac(value));
                }
                Some(5) if value != 0 => self.out.push_str(r#" autoRev="1""#),
                _ => {}
            }
        }
        self.out.push('>');
        self.conds(r, 1, "stCondLst");
        self.conds(r, 2, "endCondLst");
        let children: Vec<Rec> = r.children_of(EXT_TIME_NODE).collect();
        if !children.is_empty() {
            self.out.push_str("<p:childTnLst>");
            for c in &children {
                self.node(c, depth + 1);
            }
            self.out.push_str("</p:childTnLst>");
        }
        // Sounds the node plays as it starts; other subordinate nodes aren't read.
        let sounds: Vec<Rec> = r
            .children_of(SUB_EFFECT)
            .filter(|s| s.child(CLIENT_VISUAL_ELEMENT).and_then(|c| c.child(VISUAL_SHAPE)).and_then(|v| v.u32(4)) == Some(2))
            .collect();
        if !sounds.is_empty() {
            self.out.push_str("<p:subTnLst>");
            for s in sounds {
                self.out.push_str(r#"<p:audio><p:cMediaNode><p:cTn display="0" masterRel="sameClick"/>"#);
                self.target(s.child(CLIENT_VISUAL_ELEMENT));
                self.out.push_str("</p:cMediaNode></p:audio>");
            }
            self.out.push_str("</p:subTnLst>");
        }
        self.out.push_str("</p:cTn>");
    }

    /// The node's conditions of one kind (`ConditionEnum`) as the list `list`.
    fn conds(&mut self, r: &Rec, kind: u16, list: &str) {
        let conds: Vec<Rec> = r.children_of(TIME_CONDITION_CONTAINER).filter(|c| c.instance == kind).collect();
        if conds.is_empty() {
            return;
        }
        let _ = write!(self.out, "<p:{list}>");
        for c in conds {
            let Some(a) = c.child(TIME_CONDITION) else { continue };
            self.out.push_str("<p:cond");
            let evt = match a.u32(4) {
                Some(1) => "onBegin",
                Some(3) => "begin",
                Some(4) => "end",
                Some(5) => "onClick",
                Some(7) => "onMouseOver",
                Some(9) => "onNext",
                Some(10) => "onPrev",
                Some(11) => "onStopAudio",
                _ => "",
            };
            if !evt.is_empty() {
                let _ = write!(self.out, r#" evt="{evt}""#);
            }
            match a.i32(12) {
                Some(d) if d < 0 => self.out.push_str(r#" delay="indefinite""#),
                Some(d) => {
                    let _ = write!(self.out, r#" delay="{d}""#);
                }
                None => {}
            }
            self.out.push('>');
            match a.u32(0) {
                Some(1) => self.target(c.child(CLIENT_VISUAL_ELEMENT)),
                Some(2) => {
                    let _ = write!(self.out, r#"<p:tn val="{}"/>"#, a.u32(8).unwrap_or(0));
                }
                Some(3) => self.out.push_str(r#"<p:rtn val="all"/>"#),
                _ => {}
            }
            self.out.push_str("</p:cond>");
        }
        let _ = write!(self.out, "</p:{list}>");
    }

    /// A behaviour node: `p:cBhvr` with the node's timing and the behaviour's target, then its
    /// values.
    fn behaviour(&mut self, r: &Rec, depth: usize) {
        let Some((c, (_, atom_kind, name))) = r.children().find_map(|c| BEHAVIOURS.iter().find(|b| b.0 == c.kind).map(|b| (c, *b))) else {
            self.out.push_str("<p:par>");
            self.ctn(r, depth);
            self.out.push_str("</p:par>");
            return;
        };
        let atom = c.child(atom_kind);
        let _ = write!(self.out, "<p:{name}");
        match (name, &atom) {
            ("animMotion", _) => {
                if let Some(path) = c.children_of(TIME_VARIANT).find(|v| v.instance == 1).and_then(|v| variant(&v)) {
                    let _ = write!(self.out, r#" path="{}""#, escape(&path));
                }
            }
            ("animRot", Some(a)) if a.u32(0).is_some_and(|f| f & 0x1 != 0) => {
                if let Some(by) = f32_at(a, 4) {
                    let _ = write!(self.out, r#" by="{}""#, (by * 60_000.0).round() as i64);
                }
            }
            _ => {}
        }
        self.out.push_str("><p:cBhvr>");
        self.ctn(r, depth);
        self.target(c.child(TIME_BEHAVIOR_CONTAINER).and_then(|b| b.child(CLIENT_VISUAL_ELEMENT)));
        self.out.push_str("</p:cBhvr>");
        match (name, &atom) {
            ("animScale", Some(a)) if a.u32(0).is_some_and(|f| f & 0x1 != 0) => {
                if let (Some(x), Some(y)) = (f32_at(a, 4), f32_at(a, 8)) {
                    let _ = write!(self.out, r#"<p:by x="{}" y="{}"/>"#, (x * 1000.0).round() as i64, (y * 1000.0).round() as i64);
                }
            }
            // An RGB end colour (model 0); scheme colours aren't resolved here.
            ("animClr", Some(a)) if a.u32(0).is_some_and(|f| f & 0x4 != 0) && a.u32(36) == Some(0) => {
                let ch = |at: usize| a.u32(at).unwrap_or(0).min(255);
                let _ = write!(self.out, r#"<p:to><a:srgbClr val="{:02X}{:02X}{:02X}"/></p:to>"#, ch(40), ch(44), ch(48));
            }
            _ => {}
        }
        let _ = write!(self.out, "</p:{name}>");
    }

    /// A `ClientVisualElementContainer` as `p:tgtEl`.
    fn target(&mut self, cve: Option<Rec>) {
        let Some(cve) = cve else { return };
        if cve.child(VISUAL_PAGE).is_some() {
            self.out.push_str("<p:tgtEl><p:sldTgt/></p:tgtEl>");
            return;
        }
        let Some(v) = cve.child(VISUAL_SHAPE) else { return };
        // A sound of the document's collection (`VisualSoundAtom`), by its id.
        if v.u32(4) == Some(2) {
            let _ = write!(self.out, r#"<p:tgtEl><p:sndTgt r:embed="{}"/></p:tgtEl>"#, v.u32(8).unwrap_or(0));
            return;
        }
        let spid = v.u32(8).unwrap_or(0);
        let _ = write!(self.out, r#"<p:tgtEl><p:spTgt spid="{spid}">"#);
        match v.u32(0) {
            // A text range, by character: the paragraphs it covers.
            Some(2) => {
                let (st, en) = (v.i32(12).unwrap_or(0).max(0) as usize, v.i32(16).unwrap_or(0).max(0) as usize);
                match (self.paragraph_at(spid, st), self.paragraph_at(spid, en.saturating_sub(1).max(st))) {
                    // Every paragraph: the whole text, which the model holds as the shape.
                    (Some(0), Some(b)) if b > 0 && Some(b + 1) == self.paragraphs(spid) => {}
                    (Some(a), Some(b)) => {
                        let _ = write!(self.out, r#"<p:txEl><p:pRg st="{a}" end="{b}"/></p:txEl>"#);
                    }
                    _ => {
                        let _ = write!(self.out, r#"<p:txEl><p:charRg st="{st}" end="{en}"/></p:txEl>"#);
                    }
                }
            }
            Some(6) => self.out.push_str("<p:bg/>"),
            _ => {}
        }
        self.out.push_str("</p:spTgt></p:tgtEl>");
    }

    fn paragraphs(&self, spid: u32) -> Option<usize> {
        let id = (self.lookup)(spid)?;
        Some(craft_pptx::find_shape(self.shapes, id)?.text.as_ref()?.paragraphs.len())
    }

    /// The paragraph holding character `at` (as the file counts them, a paragraph end counting one)
    /// of the text of the shape with file id `spid`.
    fn paragraph_at(&self, spid: u32, at: usize) -> Option<usize> {
        let id = (self.lookup)(spid)?;
        let text = craft_pptx::find_shape(self.shapes, id)?.text.as_ref()?;
        let mut end = 0usize;
        for (i, p) in text.paragraphs.iter().enumerate() {
            let len: usize = p.runs.iter().map(crate::text::run_len).sum();
            end = end.saturating_add(len + 1);
            if at < end {
                return Some(i);
            }
        }
        None
    }
}
