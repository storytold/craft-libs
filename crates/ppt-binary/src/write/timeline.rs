//! A slide's PowerPoint 2002 timeline: craft-pptx's `p:timing` markup for the slide's animations,
//! spelled out as [MS-PPT]'s time node records (`ExtTimeNodeContainer`) and build list
//! (`BuildListContainer`), the other direction of [`crate::anim10`].

use craft_xml::{El, Local};

use crate::write::{atom, atom_ver, container};

const EXT_TIME_NODE: u16 = 0xF144;
const TIME_CONDITION_CONTAINER: u16 = 0xF125;
const TIME_NODE: u16 = 0xF127;
const TIME_CONDITION: u16 = 0xF128;
const TIME_MODIFIER: u16 = 0xF129;
const TIME_BEHAVIOR_CONTAINER: u16 = 0xF12A;
const TIME_BEHAVIOR: u16 = 0xF133;
const CLIENT_VISUAL_ELEMENT: u16 = 0xF13C;
const TIME_PROPERTY_LIST: u16 = 0xF13D;
const TIME_VARIANT_LIST: u16 = 0xF13E;
const TIME_ANIMATION_VALUE_LIST: u16 = 0xF13F;
const TIME_SEQUENCE_DATA: u16 = 0xF141;
const TIME_VARIANT: u16 = 0xF142;
const TIME_ANIMATION_VALUE: u16 = 0xF143;
const SUB_EFFECT: u16 = 0xF145;
const VISUAL_SHAPE: u16 = 0x2AFB;
const VISUAL_PAGE: u16 = 0x2B01;
const BUILD_LIST: u16 = 0x2B02;
const BUILD_ATOM: u16 = 0x2B03;
const PARA_BUILD: u16 = 0x2B08;
const PARA_BUILD_ATOM: u16 = 0x2B09;

/// Time nodes written for one slide, and how deep they nest.
const MAX_NODES: usize = 10_000;
const MAX_DEPTH: usize = 64;

/// What the records need to know about the slide.
pub(crate) struct Slide<'a> {
    /// The UTF-16 character range of paragraphs `st..=en` of the shape with id `spid`.
    pub paragraphs: &'a dyn Fn(u32, usize, usize) -> Option<(i32, i32)>,
    /// A colour's RGB on the slide, its scheme and transforms applied.
    pub color: &'a dyn Fn(&craft_pptx::style::ColorRef) -> [u8; 3],
}

/// The records for one slide's `p:timing` markup.
pub(crate) struct Timeline {
    pub tree: Vec<u8>,
    pub builds: Option<Vec<u8>>,
    /// Whether a behaviour lost a target the records can't name.
    pub untargeted: bool,
    /// Whether a behaviour lost a paragraph its shape's text no longer has.
    pub unparagraphed: bool,
    /// Whether time nodes past the limits were left out.
    pub truncated: bool,
}

/// The `ExtTimeNodeContainer` and `BuildListContainer` for `p:timing` markup, `None` when it
/// doesn't parse or holds no time node.
pub(crate) fn records(markup: &str, slide: &Slide) -> Option<Timeline> {
    let timing = craft_xml::parse(markup.as_bytes()).ok()?;
    let root = timing.child(Local("tnLst"))?.elements().next()?;
    let mut w = Records { slide, nodes: 0, untargeted: Default::default(), unparagraphed: Default::default(), truncated: false };
    let tree = w.node(root, 0)?;
    let builds = timing.child(Local("bldLst")).map(|l| {
        let kids: Vec<Vec<u8>> = l.children(Local("bldP")).map(para_build).collect();
        container(BUILD_LIST, 0, &kids)
    });
    Some(Timeline {
        tree,
        builds: builds.filter(|b| b.len() > 8),
        untargeted: w.untargeted.get(),
        unparagraphed: w.unparagraphed.get(),
        truncated: w.truncated,
    })
}

/// A `p:bldP` as a `ParaBuildContainer`.
fn para_build(b: &El) -> Vec<u8> {
    let u = |name: &str| b.attr_u32(name).unwrap_or(0);
    let flag = |name: &str| u8::from(b.attr_bool(name).unwrap_or(false));
    let mut build = le(&[1, u("grpId"), u("spid")]);
    build.extend_from_slice(&[1, flag("uiExpand"), 0, 0]);
    let kind = match b.attr("build") {
        Some("allAtOnce") => 0,
        Some("p") => 1,
        Some("cust") => 2,
        _ => 3,
    };
    let mut para = le(&[kind, b.attr_u32("bldLvl").unwrap_or(1)]);
    para.extend_from_slice(&[flag("animBg"), flag("rev"), 0, u8::from(b.attr("advAuto").is_some())]);
    para.extend_from_slice(&b.attr("advAuto").and_then(ms).unwrap_or(0).max(0).to_le_bytes());
    container(PARA_BUILD, 0, &[atom(BUILD_ATOM, 0, &build), atom_ver(1, PARA_BUILD_ATOM, 0, &para)])
}

fn le(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A time in ms: a number, or `-1` for `indefinite`.
fn ms(v: &str) -> Option<i32> {
    if v == "indefinite" { Some(-1) } else { v.parse::<i64>().ok().map(|v| v.clamp(-1, i64::from(i32::MAX)) as i32) }
}

/// A `TimeVariant` atom of instance `instance`.
fn variant_bool(instance: u16, v: bool) -> Vec<u8> {
    atom(TIME_VARIANT, instance, &[0, u8::from(v)])
}
fn variant_int(instance: u16, v: i32) -> Vec<u8> {
    let mut b = vec![1];
    b.extend_from_slice(&v.to_le_bytes());
    atom(TIME_VARIANT, instance, &b)
}
fn variant_float(instance: u16, v: f32) -> Vec<u8> {
    let mut b = vec![2];
    b.extend_from_slice(&v.to_le_bytes());
    atom(TIME_VARIANT, instance, &b)
}
fn variant_string(instance: u16, v: &str) -> Vec<u8> {
    let mut b = vec![3];
    // The string ends in a NUL, as PowerPoint writes it.
    b.extend(v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    atom(TIME_VARIANT, instance, &b)
}

struct Records<'s, 'a> {
    slide: &'s Slide<'a>,
    nodes: usize,
    /// Set when a target was left out.
    untargeted: std::cell::Cell<bool>,
    /// Set when a paragraph target was left out because the text has no such paragraph.
    unparagraphed: std::cell::Cell<bool>,
    /// Set when a node past the limits was left out.
    truncated: bool,
}

impl Records<'_, '_> {
    /// A time node element (`p:par`, `p:seq`, a behaviour, `p:audio` / `p:video`) as an
    /// `ExtTimeNodeContainer`; `None` past the limits, when it has no `p:cTn`, for a behaviour
    /// whose target the records can't name, and for an effect all of whose behaviours are left out.
    fn node(&mut self, el: &El, depth: usize) -> Option<Vec<u8>> {
        if depth > MAX_DEPTH || self.nodes >= MAX_NODES {
            self.truncated = true;
            return None;
        }
        let name = el.local();
        let (ctn, behaviour) = match name {
            "par" | "seq" | "excl" => (el.child(Local("cTn"))?, None),
            "audio" | "video" => (el.child(Local("cMediaNode"))?.child(Local("cTn"))?, None),
            _ => {
                let b = el.child(Local("cBhvr"))?;
                (b.child(Local("cTn"))?, Some(b))
            }
        };
        self.nodes += 1;
        let ty = match name {
            "par" | "excl" => 0,
            "seq" => 1,
            "audio" | "video" => 4,
            _ => 3,
        };
        let mut kids = vec![atom(TIME_NODE, 0, &time_node(ctn, ty))];
        let props = node_props(ctn);
        if !props.is_empty() {
            kids.push(container(TIME_PROPERTY_LIST, 0, &props));
        }
        if let Some(b) = behaviour {
            kids.push(self.behaviour(el, b)?);
        }
        if ty == 4 {
            kids.extend(el.child(Local("cMediaNode")).and_then(|m| m.child(Local("tgtEl"))).and_then(|t| self.target(t)));
        }
        if name == "seq" {
            let flag = |n: &str| el.has_attr(n);
            let concurrent = u32::from(el.attr_bool("concurrent").unwrap_or(false));
            let action = |n: &str| u32::from(matches!(el.attr(n), Some("seek")));
            let used = u32::from(flag("concurrent")) | u32::from(flag("nextAc")) << 1 | u32::from(flag("prevAc")) << 2;
            kids.push(atom(TIME_SEQUENCE_DATA, 0, &le(&[concurrent, action("nextAc"), action("prevAc"), 0, used])));
        }
        // Begin and next conditions, then end and previous ones, then the end sync.
        for (list, instance) in [(ctn, "stCondLst", 1), (el, "nextCondLst", 3)].map(|(e, l, i)| (e.child(Local(l)), i)) {
            for c in list.into_iter().flat_map(|l| l.children(Local("cond"))) {
                kids.push(self.condition(c, instance));
            }
        }
        for (list, instance) in [(ctn, "endCondLst", 2), (el, "prevCondLst", 4)].map(|(e, l, i)| (e.child(Local(l)), i)) {
            for c in list.into_iter().flat_map(|l| l.children(Local("cond"))) {
                kids.push(self.condition(c, instance));
            }
        }
        if let Some(c) = ctn.child(Local("endSync")) {
            kids.push(self.condition(c, 5));
        }
        kids.extend(modifiers(ctn));
        for s in ctn.child(Local("subTnLst")).into_iter().flat_map(El::elements) {
            kids.extend(self.sub_effect(s));
        }
        let (mut had, mut wrote) = (0, 0);
        for c in ctn.child(Local("childTnLst")).into_iter().flat_map(El::elements) {
            had += 1;
            if let Some(k) = self.node(c, depth + 1) {
                wrote += 1;
                kids.push(k);
            }
        }
        if ctn.has_attr("presetClass") && had > 0 && wrote == 0 {
            return None;
        }
        Some(container(EXT_TIME_NODE, 1, &kids))
    }

    /// A sound in `p:subTnLst` as a `SubEffectContainer` that plays as its master node starts;
    /// `None` for other subordinate nodes.
    fn sub_effect(&mut self, el: &El) -> Option<Vec<u8>> {
        let media = el.child(Local("cMediaNode")).filter(|_| el.local() == "audio")?;
        let target = media.child(Local("tgtEl")).filter(|t| t.child(Local("sndTgt")).is_some()).and_then(|t| self.target(t))?;
        let ctn = media.child(Local("cTn"))?;
        let hidden = i32::from(ctn.attr_bool("display") == Some(false));
        let master = if ctn.attr("masterRel") == Some("sameClick") { 2 } else { 0 };
        // Display, relation to the master node, and the one subordinate type.
        let props = [variant_int(0x2, hidden), variant_int(0x5, master), variant_int(0x6, 1)];
        Some(container(SUB_EFFECT, 1, &[atom(TIME_NODE, 0, &time_node(ctn, 4)), container(TIME_PROPERTY_LIST, 0, &props), target]))
    }

    /// A `p:cond` (or `p:endSync`) as a `TimeConditionContainer` of `instance`.
    fn condition(&mut self, c: &El, instance: u16) -> Vec<u8> {
        let evt = match c.attr("evt") {
            Some("onBegin") => 1,
            Some("begin") => 3,
            Some("end") => 4,
            Some("onClick") => 5,
            Some("onMouseOver") => 7,
            Some("onNext") => 9,
            Some("onPrev") => 10,
            Some("onStopAudio") => 11,
            _ => 0,
        };
        let delay = c.attr("delay").and_then(ms).unwrap_or(0);
        let mut target = None;
        let (object, id) = if let Some(t) = c.child(Local("tgtEl")) {
            target = self.target(t);
            (if target.is_some() { 1 } else { 0 }, 0)
        } else if let Some(tn) = c.child(Local("tn")) {
            (2, tn.attr_u32("val").unwrap_or(0))
        } else if c.child(Local("rtn")).is_some() {
            (3, 2)
        } else {
            (0, 0)
        };
        let mut a = le(&[object, evt, id]);
        a.extend_from_slice(&delay.to_le_bytes());
        let mut kids = vec![atom(TIME_CONDITION, 0, &a)];
        kids.extend(target);
        container(TIME_CONDITION_CONTAINER, instance, &kids)
    }

    /// A `p:tgtEl` as a `ClientVisualElementContainer`; `None` for targets the records can't name.
    fn target(&self, t: &El) -> Option<Vec<u8>> {
        let had = self.unparagraphed.replace(false);
        let r = self.visual(t);
        let missing = self.unparagraphed.get();
        if r.is_none() && !missing {
            self.untargeted.set(true);
        }
        self.unparagraphed.set(had || missing);
        r
    }

    fn visual(&self, t: &El) -> Option<Vec<u8>> {
        if let Some(s) = t.child(Local("sndTgt")) {
            // A `VisualSoundAtom`: the audio of a sound in the document's collection.
            let id: u32 = s.attr("r:embed")?.parse().ok()?;
            let a = le(&[3, 2, id, u32::MAX, u32::MAX]);
            return Some(container(CLIENT_VISUAL_ELEMENT, 0, &[atom(VISUAL_SHAPE, 0, &a)]));
        }
        if t.child(Local("sldTgt")).is_some() {
            return Some(container(CLIENT_VISUAL_ELEMENT, 0, &[atom(VISUAL_PAGE, 0, &1u32.to_le_bytes())]));
        }
        let sp = t.child(Local("spTgt"))?;
        let spid = sp.attr_u32("spid")?;
        let (ty, st, en) = if let Some(tx) = sp.child(Local("txEl")) {
            if let Some(r) = tx.child(Local("pRg")) {
                let range = |n: &str| r.attr_u32(n).map(|v| v as usize);
                let Some((st, en)) = (self.slide.paragraphs)(spid, range("st")?, range("end")?) else {
                    self.unparagraphed.set(true);
                    return None;
                };
                (2, st, en)
            } else {
                let r = tx.child(Local("charRg"))?;
                let at = |n: &str| r.attr_i32(n).unwrap_or(0).max(0);
                (2, at("st"), at("end"))
            }
        } else if sp.child(Local("bg")).is_some() {
            (6, 0, 0)
        } else if sp.elements().next().is_some() {
            // Sub-shapes, chart and ink elements: not targets this writer names.
            return None;
        } else {
            (0, 0, 0)
        };
        let mut a = le(&[ty, 1, spid]);
        a.extend_from_slice(&st.to_le_bytes());
        a.extend_from_slice(&en.to_le_bytes());
        Some(container(CLIENT_VISUAL_ELEMENT, 0, &[atom(VISUAL_SHAPE, 0, &a)]))
    }

    /// A behaviour element and its `p:cBhvr` as the behaviour's container.
    fn behaviour(&self, el: &El, b: &El) -> Option<Vec<u8>> {
        let s = |instance: u16, v: &str| variant_string(instance, v);
        let (kind, mut kids, props) = match el.local() {
            "set" => {
                let to = el.child(Local("to")).and_then(value_string);
                let flags = u32::from(to.is_some());
                let mut kids = vec![atom(0xF13A, 0, &le(&[flags, 1]))];
                kids.extend(to.map(|t| s(1, &t)));
                (0xF131, kids, vec![])
            }
            "animEffect" => {
                let transition = match el.attr("transition") {
                    Some("out") => Some(1),
                    Some("in") => Some(0),
                    _ => None,
                };
                let filter = el.attr("filter").filter(|f| !f.is_empty());
                let flags = u32::from(transition.is_some()) | u32::from(filter.is_some()) << 1;
                let mut kids = vec![atom(0xF136, 0, &le(&[flags, transition.unwrap_or(0)]))];
                kids.extend(filter.map(|f| s(1, f)));
                (0xF12D, kids, vec![])
            }
            "anim" => {
                let calc = match el.attr("calcmode") {
                    Some("discrete") => Some(0),
                    Some("lin") => Some(1),
                    Some("fmla") => Some(2),
                    _ => None,
                };
                let value_type = match el.attr("valueType") {
                    Some("str") => Some(0),
                    Some("num") => Some(1),
                    Some("clr") => Some(2),
                    _ => None,
                };
                let list: Vec<Vec<u8>> =
                    el.child(Local("tavLst")).into_iter().flat_map(|l| l.children(Local("tav"))).flat_map(animation_value).collect();
                let (by, from, to) = (el.attr("by"), el.attr("from"), el.attr("to"));
                let flags = u32::from(by.is_some())
                    | u32::from(from.is_some()) << 1
                    | u32::from(to.is_some()) << 2
                    | u32::from(calc.is_some()) << 3
                    | u32::from(!list.is_empty()) << 4
                    | u32::from(value_type.is_some()) << 5;
                let mut kids = vec![atom(0xF134, 0, &le(&[calc.unwrap_or(1), flags, value_type.unwrap_or(1)]))];
                if !list.is_empty() {
                    kids.push(container(TIME_ANIMATION_VALUE_LIST, 0, &list));
                }
                kids.extend(by.map(|v| s(1, v)));
                kids.extend(from.map(|v| s(2, v)));
                kids.extend(to.map(|v| s(3, v)));
                (0xF12B, kids, vec![])
            }
            "animScale" => {
                let pair = |n: &str| {
                    el.child(Local(n))
                        .map(|p| [p.attr_f64("x").unwrap_or(100_000.0), p.attr_f64("y").unwrap_or(100_000.0)].map(|v| (v / 1000.0) as f32))
                };
                let (by, from, to) = (pair("by"), pair("from"), pair("to"));
                let zoom = el.attr_bool("zoomContents");
                let flags = u32::from(by.is_some()) | u32::from(from.is_some()) << 1 | u32::from(to.is_some()) << 2 | u32::from(zoom.is_some()) << 3;
                let mut a = flags.to_le_bytes().to_vec();
                for v in [by.unwrap_or([0.0; 2]), from.unwrap_or([0.0; 2]), to.unwrap_or([100.0; 2])] {
                    a.extend(v.iter().flat_map(|f| f.to_le_bytes()));
                }
                a.extend_from_slice(&[u8::from(zoom.unwrap_or(true)), 0, 0, 0]);
                (0xF130, vec![atom(0xF139, 0, &a)], vec![])
            }
            "animRot" => {
                let deg = |n: &str| el.attr_f64(n).map(|v| (v / 60_000.0) as f32);
                let (by, from, to) = (deg("by"), deg("from"), deg("to"));
                let flags = u32::from(by.is_some()) | u32::from(from.is_some()) << 1 | u32::from(to.is_some()) << 2;
                let mut a = flags.to_le_bytes().to_vec();
                for v in [by.unwrap_or(0.0), from.unwrap_or(0.0), to.unwrap_or(360.0)] {
                    a.extend_from_slice(&v.to_le_bytes());
                }
                a.extend_from_slice(&0u32.to_le_bytes());
                (0xF12F, vec![atom(0xF138, 0, &a)], vec![])
            }
            "animMotion" => {
                let path = el.attr("path").filter(|p| !p.is_empty());
                let flags = u32::from(path.is_some()) << 4;
                let mut a = flags.to_le_bytes().to_vec();
                a.extend_from_slice(&[0u8; 24]);
                a.extend_from_slice(&2u32.to_le_bytes());
                let mut kids = vec![atom(0xF137, 0, &a)];
                kids.extend(path.map(|p| s(1, p)));
                let mut props = vec![variant_bool(3, el.attr("pathEditMode") != Some("fixed"))];
                if let Some(p) = el.attr("ptsTypes") {
                    props.push(variant_string(0xA, p));
                }
                (0xF12E, kids, props)
            }
            "animClr" => {
                let hsl = el.attr("clrSpc") == Some("hsl");
                let by = el.child(Local("by")).and_then(|b| self.color_by(b));
                let from = el.child(Local("from")).and_then(|c| self.color(c));
                let to = el.child(Local("to")).and_then(|c| self.color(c));
                let flags = u32::from(by.is_some())
                    | u32::from(from.is_some()) << 1
                    | u32::from(to.is_some()) << 2
                    | u32::from(el.has_attr("clrSpc")) << 3
                    | u32::from(el.has_attr("dir")) << 4;
                let mut a = flags.to_le_bytes().to_vec();
                for c in [by, from, to] {
                    a.extend(c.unwrap_or([0; 4]).iter().flat_map(|v| v.to_le_bytes()));
                }
                let props = vec![variant_int(4, i32::from(hsl)), variant_int(5, i32::from(el.attr("dir") == Some("ccw")))];
                (0xF12C, vec![atom(0xF135, 0, &a)], props)
            }
            "cmd" => {
                let ty = match el.attr("type") {
                    Some("evt") => 0,
                    Some("verb") => 2,
                    _ => 1,
                };
                let cmd = el.attr("cmd");
                let flags = 1 | u32::from(cmd.is_some()) << 1;
                let mut kids = vec![atom(0xF13B, 0, &le(&[flags, ty]))];
                kids.extend(cmd.map(|c| s(1, c)));
                (0xF132, kids, vec![])
            }
            _ => return None,
        };
        kids.push(self.common(b, props)?);
        Some(container(kind, 0, &kids))
    }

    /// A `p:cBhvr` as a `TimeBehaviorContainer`, with the behaviour's own `props`; `None` when its
    /// target can't be named.
    fn common(&self, b: &El, mut props: Vec<Vec<u8>>) -> Option<Vec<u8>> {
        let names: Vec<Vec<u8>> = b
            .child(Local("attrNameLst"))
            .into_iter()
            .flat_map(|l| l.children(Local("attrName")))
            .map(|n| variant_string(0, n.text().trim()))
            .collect();
        let additive = match b.attr("additive") {
            Some("sum") => Some(1),
            Some("repl" | "base") => Some(0),
            _ => None,
        };
        let flags = u32::from(additive.is_some()) | u32::from(!names.is_empty()) << 2;
        let mut kids = vec![atom(TIME_BEHAVIOR, 0, &le(&[flags, additive.unwrap_or(0), 0, 0]))];
        if !names.is_empty() {
            kids.push(container(TIME_VARIANT_LIST, 1, &names));
        }
        if b.attr("override") == Some("childStyle") {
            props.push(variant_int(6, 1));
        }
        if !props.is_empty() {
            kids.push(container(TIME_PROPERTY_LIST, 0, &props));
        }
        kids.push(self.target(b.child(Local("tgtEl"))?)?);
        Some(container(TIME_BEHAVIOR_CONTAINER, 0, &kids))
    }

    /// A colour element's child as a `TimeAnimateColor`: RGB, its scheme and transforms applied.
    fn color(&self, c: &El) -> Option<[u32; 4]> {
        let [r, g, b] = (self.slide.color)(&craft_drawingml::read::color_el(c.elements().next()?)?);
        Some([0, u32::from(r), u32::from(g), u32::from(b)])
    }

    /// A `p:by` as a `TimeAnimateColorBy`: an HSL offset (in 255ths) or an RGB one.
    fn color_by(&self, b: &El) -> Option<[u32; 4]> {
        if let Some(h) = b.child(Local("hsl")) {
            let part = |n: &str, unit: f64| (h.attr_f64(n).unwrap_or(0.0) / unit * 255.0).round().clamp(-255.0, 255.0) as i32 as u32;
            return Some([1, part("h", 21_600_000.0), part("s", 100_000.0), part("l", 100_000.0)]);
        }
        let r = b.child(Local("rgb"))?;
        let part = |n: &str| (r.attr_f64(n).unwrap_or(0.0) / 100_000.0 * 255.0).round().clamp(-255.0, 255.0) as i32 as u32;
        Some([0, part("r"), part("g"), part("b")])
    }
}

/// The `TimeNodeAtom` body for a `p:cTn` of node type `ty`.
fn time_node(ctn: &El, ty: u32) -> Vec<u8> {
    let restart = ctn.attr("restart").map(|r| match r {
        "always" => 1,
        "whenNotActive" => 2,
        _ => 0,
    });
    let fill = ctn.attr("fill").map(|f| match f {
        "remove" => 1,
        "transition" => 2,
        "hold" => 3,
        _ => 0,
    });
    let dur = ctn.attr("dur").and_then(ms);
    let flags = u32::from(fill.is_some()) | u32::from(restart.is_some()) << 1 | 1 << 3 | u32::from(dur.is_some()) << 4;
    let mut a = le(&[0, restart.unwrap_or(0), ty, fill.unwrap_or(0), 0, 0]);
    a.extend_from_slice(&dur.unwrap_or(0).to_le_bytes());
    a.extend_from_slice(&flags.to_le_bytes());
    a
}

/// A `p:cTn`'s effect settings as `TimeVariant4TimeNode`s.
fn node_props(ctn: &El) -> Vec<Vec<u8>> {
    let mut out = vec![];
    let int = |n: &str| ctn.attr(n).and_then(|v| v.parse::<i32>().ok());
    if let Some(v) = int("presetID") {
        out.push(variant_int(0x9, v));
    }
    if let Some(v) = int("presetSubtype") {
        out.push(variant_int(0xA, v));
    }
    if let Some(c) = ctn.attr("presetClass") {
        let v = match c {
            "entr" => 1,
            "exit" => 2,
            "emph" => 3,
            "path" => 4,
            "verb" => 5,
            _ => 6,
        };
        out.push(variant_int(0xB, v));
    }
    if let Some(v) = ctn.attr_bool("afterEffect") {
        out.push(variant_bool(0xD, v));
    }
    if let Some(f) = ctn.attr("evtFilter") {
        out.push(variant_string(0x11, f));
    }
    if let Some(v) = int("grpId") {
        out.push(variant_int(0x13, v));
    }
    let kinds = ["clickEffect", "withEffect", "afterEffect", "mainSeq", "interactiveSeq", "clickPar", "withGroup", "afterGroup", "tmRoot"];
    if let Some(i) = ctn.attr("nodeType").and_then(|t| kinds.iter().position(|k| *k == t)) {
        out.push(variant_int(0x14, i as i32 + 1));
    }
    out
}

/// A `p:cTn`'s repeat, acceleration and reversal as `TimeModifierAtom`s.
fn modifiers(ctn: &El) -> Vec<Vec<u8>> {
    let mut out = vec![];
    let m = |ty: u32, v: u32| atom(TIME_MODIFIER, 0, &le(&[ty, v]));
    match ctn.attr("repeatCount") {
        Some("indefinite") => out.push(m(0, f32::INFINITY.to_bits())),
        Some(n) => out.extend(n.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| m(0, ((v / 1000.0) as f32).to_bits()))),
        None => {}
    }
    for (name, ty) in [("accel", 3), ("decel", 4)] {
        out.extend(ctn.attr_f64(name).filter(|v| *v > 0.0).map(|v| m(ty, ((v / 100_000.0).clamp(0.0, 1.0) as f32).to_bits())));
    }
    if ctn.attr_bool("autoRev") == Some(true) {
        out.push(m(5, 1));
    }
    out
}

/// A value element's string (`p:strVal`), for a set behaviour's `p:to`.
fn value_string(v: &El) -> Option<String> {
    let s = v.child(Local("strVal"))?;
    s.attr("val").map(str::to_string)
}

/// A `p:tav` as a `TimeAnimationValueListEntry`: its time, value and formula.
fn animation_value(t: &El) -> Vec<Vec<u8>> {
    // Times are in thousandths of a percent; the atom counts in tenths, -1000 for evenly spaced.
    let time = t.attr("tm").map_or(-1000, |v| v.parse::<i64>().map_or(-1000, |v| (v / 100).clamp(0, 1000) as i32));
    let mut out = vec![atom(TIME_ANIMATION_VALUE, 0, &time.to_le_bytes())];
    if let Some(v) = t.child(Local("val")).and_then(|v| v.elements().next()) {
        let val = v.attr("val").unwrap_or_default();
        out.push(match v.local() {
            "boolVal" => variant_bool(0, val == "1" || val == "true"),
            "intVal" => variant_int(0, val.parse().unwrap_or(0)),
            "fltVal" => variant_float(0, val.parse().unwrap_or(0.0)),
            _ => variant_string(0, val),
        });
    }
    if let Some(f) = t.attr("fmla").filter(|f| !f.is_empty()) {
        out.push(variant_string(1, f));
    }
    out
}
