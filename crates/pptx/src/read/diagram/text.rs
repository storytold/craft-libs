//! What the layout leaves once every box has its place: the text that fits, the connectors between
//! shapes, and the shapes themselves.

use std::collections::HashMap;

use craft_xml::{El, Local, value};

use super::{Drawn, FONTS, Kind, Layout, MM, Node, TextLook, number};

/// A connector: an arrow with a preset outline, or a path.
#[derive(Clone, Debug)]
pub(super) enum Joint {
    Arrow(&'static str),
    Path(Vec<(f64, f64)>, bool),
}

/// The width of a character, in ems, about as in Calibri.
fn advance(c: char) -> f64 {
    match c {
        'i' | 'j' | 'l' | '\'' | '|' => 0.235,
        'f' | 't' | 'r' | 'I' | '.' | ',' | ';' | ':' | '!' | '(' | ')' | '[' | ']' | '-' | '/' => 0.32,
        ' ' => 0.226,
        'm' | 'w' => 0.76,
        'M' | 'W' => 0.87,
        'A'..='Z' => 0.58,
        '0'..='9' => 0.507,
        _ if (c as u32) >= 0x2E80 => 1.0,
        _ => 0.5,
    }
}

/// A stretch of a paragraph in one size.
struct Piece {
    /// `None` is a line break.
    text: Option<String>,
    /// The size its author set, in points.
    size: Option<f64>,
}

/// The paragraphs of the text of point `p`.
fn text_of(p: &El) -> Vec<Vec<Piece>> {
    let piece = |e: &El| {
        let size = e.find_all(Local("rPr")).filter_map(|r| number(r, "sz")).reduce(f64::max).map(|s| (s / 100.0).clamp(FONTS.0, FONTS.1));
        if e.local() == "br" {
            return Some(Piece { text: None, size });
        }
        let text: String = e.find_all(Local("t")).map(|t| t.text()).collect();
        (!text.is_empty()).then_some(Piece { text: Some(text), size })
    };
    p.child(Local("t")).map(|t| t.children(Local("p")).map(|p| p.elements().filter_map(piece).collect()).collect()).unwrap_or_default()
}

/// Sets words in lines `width` long, each line as high as the largest size in it.
#[derive(Default)]
struct Lines {
    width: f64,
    /// The height of the lines before this one, in font sizes.
    height: f64,
    widest: f64,
    /// This line: how long it is, and its largest size.
    at: f64,
    size: f64,
    /// The word at its end, not yet in it, and the space before it.
    word: f64,
    word_size: f64,
    space: f64,
}

impl Lines {
    fn add(&mut self, text: &str, size: f64) {
        for c in text.chars() {
            if c.is_whitespace() {
                self.end_word();
                self.space = advance(' ') * size;
            } else {
                self.word += advance(c) * size;
                self.word_size = self.word_size.max(size);
            }
        }
    }
    fn end_word(&mut self) {
        if self.word > 0.0 {
            if self.at > 0.0 && self.at + self.space + self.word > self.width {
                self.height += self.size;
                (self.at, self.size) = (0.0, 0.0);
            }
            self.at += self.word + if self.at > 0.0 { self.space } else { 0.0 };
            self.size = self.size.max(self.word_size);
            self.widest = self.widest.max(self.word);
        }
        (self.word, self.word_size, self.space) = (0.0, 0.0, 0.0);
    }
    /// End the line; `size` is its size if it has no text.
    fn end(&mut self, size: f64) {
        self.end_word();
        self.height += if self.size > 0.0 { self.size } else { size };
        (self.at, self.size) = (0.0, 0.0);
    }
}

impl<'a> Layout<'a> {
    fn holds_text(&self, i: usize) -> bool {
        self.nodes.get(i).is_some_and(|n| {
            n.alg == "tx" && n.text.iter().any(|(t, _)| self.points.get(*t).is_some_and(|p| text_of(p.el).iter().flatten().any(|s| s.text.is_some())))
        })
    }

    pub(super) fn shrinks_by_text(&self, i: usize) -> bool {
        self.nodes.get(i).is_some_and(|n| {
            n.rules.iter().any(|r| {
                r.attr_local("type") == Some("primFontSz")
                    && self
                        .targets(i, r.attr_local("for"), r.attr_local("forName"), r.attr_local("ptType"))
                        .iter()
                        .any(|t| *t != i && self.font(*t) > 5.0)
            })
        })
    }

    /// The largest size of text whose author set it, which then doesn't follow the layout.
    fn own_size(&self, i: usize) -> Option<f64> {
        let n = self.nodes.get(i)?;
        let all: Vec<Option<f64>> = n
            .text
            .iter()
            .filter_map(|(t, _)| self.points.get(*t))
            .flat_map(|p| text_of(p.el))
            .flatten()
            .filter(|t| t.text.is_some())
            .map(|t| t.size)
            .collect();
        let set = self.points.get(n.point)?.el.child(Local("prSet"))?.attr_local("custT").and_then(value::to_bool) == Some(true);
        (set || all.iter().all(Option::is_some)).then(|| all.into_iter().flatten().reduce(f64::max))?
    }

    /// Left, top, right and bottom margins, in points.
    fn margins(&self, i: usize) -> [f64; 4] {
        let Some(n) = self.nodes.get(i) else { return [0.0; 4] };
        let font = self.own_size(i).unwrap_or_else(|| self.shown(i));
        ["lMarg", "tMarg", "rMarg", "bMarg"].map(|k| {
            let c = n.constraints.iter().rev().find(|c| c.attr_local("type") == Some(k) && matches!(c.attr_local("for"), None | Some("self")));
            match c {
                Some(c) if c.attr_local("refType") == Some("primFontSz") => font * number(c, "fact").unwrap_or(1.0),
                _ => n.val.get(k).copied().unwrap_or(font * 0.56),
            }
        })
    }

    /// The part of its box a shape leaves for text.
    fn room(&self, i: usize) -> (f64, f64) {
        let Some(n) = self.nodes.get(i) else { return (0.0, 0.0) };
        let (w, h) = (n.w(), n.h());
        let (kind, adj) =
            n.shape.map(|s| (s.attr_local("type").unwrap_or(""), s.find(Local("adj")).and_then(|a| number(a, "val")))).unwrap_or(("", None));
        let m = self.margins(i);
        let (fw, fh) = match kind {
            "ellipse" => (std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2),
            "diamond" | "triangle" => (0.5, 0.5),
            "hexagon" | "octagon" => (0.8, 0.8),
            "chevron" => ((1.0 - h * 2.0 * adj.unwrap_or(0.5) / w.max(1e-6)).max(0.2), 1.0),
            "homePlate" => ((1.0 - h * adj.unwrap_or(0.5) / 2.0 / w.max(1e-6)).max(0.2), 1.0),
            "roundRect" => {
                let r = 0.2929 * w.min(h) * adj.unwrap_or(0.1667) * 2.0;
                (1.0 - r / w.max(1e-6), 1.0 - r / h.max(1e-6))
            }
            _ => (1.0, 1.0),
        };
        (w * fw - m[0] - m[2], h * fh - m[1] - m[3])
    }

    /// The size of the text below the first level.
    fn second(&self, i: usize, font: f64) -> f64 {
        if let Some(s) = self.nodes.get(i).and_then(|n| n.val.get("secFontSz")) {
            return s.min(font);
        }
        (font * 0.78).round().max(5.0).min(font)
    }

    /// The height the text of `i` takes at `font` points in lines `width` long, and the widest word.
    pub(super) fn needs(&self, i: usize, font: f64, width: f64) -> (f64, f64) {
        let Some(n) = self.nodes.get(i) else { return (0.0, 0.0) };
        let mut height = 0.0;
        let mut word = 0.0f64;
        let mut gap = 0.0;
        for (t, level) in &n.text {
            let Some(p) = self.points.get(*t) else { continue };
            let size = if *level > 0 { self.second(i, font) } else { font };
            for pieces in text_of(p.el) {
                // The sizes its author set stay, whatever that of the rest.
                let of = |p: &Piece| p.size.unwrap_or(size);
                let most = pieces.iter().map(of).reduce(f64::max).unwrap_or(size);
                let indent = if *level > 0 { most * 0.6 * f64::from(*level) } else { 0.0 };
                let mut lines = Lines { width: width - indent, ..Default::default() };
                for p in &pieces {
                    match &p.text {
                        Some(t) => lines.add(t, of(p)),
                        None => lines.end(of(p)),
                    }
                }
                lines.end(pieces.last().map_or(size, of));
                word = word.max(lines.widest + indent);
                let size = most;
                height += gap + lines.height * 1.2207 * 0.9;
                gap = size * if *level > 0 { 0.15 } else { 0.35 };
            }
        }
        (height, word)
    }

    /// Make the text of every node fit, once: smaller text, or a taller node where the layout says so.
    pub(super) fn fit_text(&mut self) -> bool {
        let mut changed = false;
        let squeeze = std::mem::take(&mut self.squeeze);
        let mut sizes: HashMap<(usize, usize), f64> = HashMap::new();
        let mut fits_in = sizes.clone();
        for i in 0..self.nodes.len() {
            if !self.holds_text(i) {
                continue;
            }
            let Some(n) = self.nodes.get(i) else { continue };
            let (font, key) = (self.shown(i), n.fonts);
            let mut rules: Vec<(&El, bool)> =
                n.rules.iter().filter(|r| matches!(r.attr_local("for"), None | Some("self"))).map(|r| (*r, true)).collect();
            // A rule further up can be about this node.
            let mut at = n.parent;
            while let Some(p) = at {
                for r in self.nodes.get(p).map(|n| n.rules.as_slice()).unwrap_or_default() {
                    let whom = r.attr_local("for");
                    if !matches!(whom, None | Some("self")) && self.targets(p, whom, r.attr_local("forName"), r.attr_local("ptType")).contains(&i) {
                        rules.push((r, false));
                    }
                }
                at = self.nodes.get(p).and_then(|n| n.parent);
            }
            // Sizes of its own don't pull the rest down.
            let own = self.own_size(i).is_some();
            if own {
                rules.retain(|(r, _)| r.attr_local("type") == Some("h"));
            }
            let grow = n.grow;
            let (rw, rh) = self.room(i);
            let base = if grow > 1.0 && n.raw.is_finite() { n.raw } else { n.h() / n.cut.max(1e-6) / grow.max(1e-6) };
            let spare = n.h() - rh;
            let fits = |l: &Self, f: f64, h: f64| {
                // The margins follow the text.
                let k = f / font.max(1e-6);
                let slack = (n.w() - rw) * (1.0 - k);
                let (need, word) = l.needs(i, f, rw + slack);
                need <= h - spare * k + 0.01 && word <= rw + slack + 0.01
            };
            let mut most = base;
            let mut size = font;
            let mut done = fits(self, size, most);
            // Its own rule makes only its text smaller; one of the whole, the boxes that follow it too.
            let mut inside = true;
            for (r, own) in rules {
                if done {
                    break;
                }
                match r.attr_local("type") {
                    Some("primFontSz") => {
                        inside &= own;
                        let least = number(r, "val").unwrap_or(5.0).max(1.0);
                        while size > least && !done {
                            // By more from a very large size, not to take long.
                            size = (size - (size / 100.0).max(1.0)).max(least);
                            done = fits(self, size, most);
                        }
                    }
                    Some("h") => {
                        let (need, word) = self.needs(i, size, rw);
                        let need = need + spare;
                        most = match (r.attr_local("val"), number(r, "fact")) {
                            (Some("INF"), _) => need.max(most),
                            (_, Some(f)) => need.min(base * f).max(most),
                            _ => most,
                        };
                        // No word is broken, however high the box.
                        done = need <= most + 0.01 && word <= rw + 0.01;
                    }
                    _ => {}
                }
            }
            if size < font {
                let e = if inside { &mut fits_in } else { &mut sizes }.entry(key).or_insert(size);
                *e = e.min(size);
            }
            let to = if base > 0.0 { most / base } else { 1.0 };
            if (to - grow).abs() > 0.005
                && size >= font
                && let Some(n) = self.nodes.get_mut(i)
            {
                n.grow = to;
                changed = true;
            }
        }
        for (k, s) in sizes {
            if self.sizes.get(&k).is_none_or(|o| *o > s) {
                self.sizes.insert(k, s);
                changed = true;
            }
        }
        for (k, s) in fits_in {
            if self.fitted.get(&k).is_none_or(|o| *o > s) {
                self.fitted.insert(k, s);
                changed = true;
            }
        }
        // Whether a list is too long shows only once its nodes have grown to their text.
        if changed {
            return true;
        }
        for (i, over) in squeeze {
            let rules = self.nodes.get(i).map(|n| n.rules.clone()).unwrap_or_default();
            let mut seen = std::collections::HashSet::new();
            for r in rules.iter().filter(|r| r.attr_local("type") == Some("primFontSz")) {
                for t in self.targets(i, r.attr_local("for"), r.attr_local("forName"), r.attr_local("ptType")) {
                    let (font, key) = (self.font(t), self.nodes.get(t).map(|n| n.fonts).unwrap_or_default());
                    if !seen.insert(key) {
                        continue;
                    }
                    let to = (font - 1.0).min((font * over.sqrt().max(0.7)).round()).max(5.0);
                    if to < font && self.sizes.get(&key).is_none_or(|s| *s > to) {
                        self.sizes.insert(key, to);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    // Connectors.

    /// The shape for data point `d` that a connector `i` ends at.
    fn end_node(&self, i: usize, d: usize, name: &str) -> Option<usize> {
        let mut scope = self.nodes.get(i)?.parent;
        while let Some(s) = scope {
            let all = self.descendants(s);
            let of = |k: &&usize| self.nodes.get(**k).is_some_and(|n| n.data == Some(d) && n.alg != "conn" && (name.is_empty() || n.name == name));
            let drawn = |k: &&usize| {
                self.nodes.get(**k).is_some_and(|n| n.shape.and_then(|s| s.attr_local("type")).is_some_and(|t| !t.is_empty()) && n.alg != "sp")
            };
            if let Some(k) = all.iter().filter(of).find(drawn).or_else(|| all.iter().find(of)) {
                return Some(*k);
            }
            scope = self.nodes.get(s).and_then(|n| n.parent);
        }
        None
    }

    fn ends(&self, i: usize) -> Option<(usize, usize)> {
        let n = self.nodes.get(i)?;
        let (from, to) = (n.param("srcNode"), n.param("dstNode"));
        let d = n.data?;
        let p = self.points.get(d)?;
        let parent = p.parent?;
        let (a, b) = match p.kind {
            Kind::SibTrans => {
                let row = &self.points.get(parent)?.children;
                let at = row.iter().position(|c| *c == d)?;
                let is = |c: &&usize| self.is_node(**c);
                (*row.get(..at)?.iter().rfind(is)?, *row.get(at..)?.iter().find(is).or_else(|| row.iter().find(is))?)
            }
            Kind::ParTrans => {
                let row = &self.points.get(parent)?.children;
                let at = row.iter().position(|c| *c == d)?;
                (parent, *row.get(at..)?.iter().find(|c| self.is_node(**c))?)
            }
            _ => (d, d),
        };
        let find = |d: usize, name: &str| {
            self.end_node(i, d, name).or_else(|| {
                let up = self.nodes.get(i)?.parent?;
                self.descendants(up).into_iter().find(|k| !name.is_empty() && self.nodes.get(*k).is_some_and(|n| n.name == name))
            })
        };
        Some((find(a, from)?, find(b, to)?))
    }

    pub(super) fn connect(&mut self) {
        for i in 0..self.nodes.len() {
            if self.nodes.get(i).is_some_and(|n| n.alg == "conn")
                && self.joint(i).is_none()
                && let Some(n) = self.nodes.get_mut(i)
            {
                n.joint = None;
            }
        }
    }

    fn joint(&mut self, i: usize) -> Option<()> {
        let (a, b) = self.ends(i)?;
        let n = self.nodes.get(i)?;
        let (na, nb) = (self.nodes.get(a)?, self.nodes.get(b)?);
        let mid = |n: &Node| (n.x + n.w() / 2.0, n.y + n.h() / 2.0);
        let (ca, cb) = (mid(na), mid(nb));
        let round = |n: &Node| n.shape.and_then(|s| s.attr_local("type")) == Some("ellipse");
        let edge = |n: &Node, to: (f64, f64)| {
            let c = mid(n);
            let (dx, dy) = (to.0 - c.0, to.1 - c.1);
            let len = dx.hypot(dy).max(1e-6);
            let (ux, uy) = (dx / len, dy / len);
            let (rx, ry) = (n.w() / 2.0, n.h() / 2.0);
            let t = if round(n) {
                1.0 / ((ux / rx.max(1e-6)).powi(2) + (uy / ry.max(1e-6)).powi(2)).sqrt()
            } else {
                (rx / ux.abs().max(1e-9)).min(ry / uy.abs().max(1e-9))
            };
            (c.0 + ux * t, c.1 + uy * t)
        };
        let ring = n.parent.and_then(|p| self.nodes.get(p)).filter(|p| p.val.contains_key("radius"));
        let site = |n: &Node, name: &str, other: (f64, f64)| {
            let (x, y, w, h) = (n.x, n.y, n.w(), n.h());
            Some(match name {
                "bCtr" => (x + w / 2.0, y + h),
                "tCtr" => (x + w / 2.0, y),
                "midL" => (x, y + h / 2.0),
                "midR" => (x + w, y + h / 2.0),
                "tL" => (x, y),
                "tR" => (x + w, y),
                "bL" => (x, y + h),
                "bR" => (x + w, y + h),
                "ctr" => (x + w / 2.0, y + h / 2.0),
                _ => edge(n, other),
            })
        };
        let pick = |n: &Node, list: &str, other: (f64, f64)| {
            let far = |p: &(f64, f64)| (p.0 - other.0).hypot(p.1 - other.1);
            list.split([' ', ','])
                .filter(|s| !s.is_empty())
                .filter_map(|s| site(n, s, other))
                .min_by(|a, b| far(a).total_cmp(&far(b)))
                .unwrap_or_else(|| edge(n, other))
        };
        let (from, to) = (pick(na, n.param("begPts"), cb), pick(nb, n.param("endPts"), ca));
        let dist = (to.0 - from.0).hypot(to.1 - from.1);
        let (beg_arrow, end_arrow) = (n.param("begSty") == "arr", n.param("endSty") != "noArr");
        let thin = n.param("dim") == "1D";
        let rout = n.param("connRout").to_string();
        let (bend, at_end) = (n.val.get("bendDist").copied(), n.param("bendPt") == "end");
        let down = matches!(n.param("begPts"), "bCtr" | "tCtr") && (n.param("endPts").contains("Ctr"));
        let corner = (n.param("begPts") == "bCtr" || n.param("begPts") == "tCtr") && n.param("endPts").contains("mid") && (to.0 - from.0).abs() > 0.1;
        let height = n.h();
        let ring = ring.map(|p| {
            (
                self.get(p.children.first().copied().unwrap_or(0), "w"),
                p.val.get("radius").copied(),
                p.val.get("midX").copied(),
                p.val.get("midY").copied(),
            )
        });
        if let Some(m) = self.nodes.get_mut(i) {
            m.val.insert("connDist", dist);
        }
        let pad = |l: &Self, what: &str, d: f64| {
            let c = l.nodes.get(i).and_then(|n| n.constraints.iter().rev().find(|c| c.attr_local("type") == Some(what)).copied());
            match c {
                Some(c) if c.attr_local("refType") == Some("connDist") => dist * number(c, "fact").unwrap_or(1.0),
                Some(c) => number(c, "val").unwrap_or(0.0) * MM,
                None => dist * d,
            }
        };
        let (p0, p1) = (pad(self, "begPad", 0.22), pad(self, "endPad", 0.25));
        let len = (dist - p0 - p1).max(0.0);
        let u = if dist > 1e-6 { ((to.0 - from.0) / dist, (to.1 - from.1) / dist) } else { (1.0, 0.0) };
        let (from, to) = ((from.0 + u.0 * p0, from.1 + u.1 * p0), (to.0 - u.0 * p1, to.1 - u.1 * p1));
        // What is left between the two once padded.
        let chord = (to.0 - from.0).hypot(to.1 - from.1);
        let path = if rout == "curve"
            && let Some((_, Some(r), Some(mx), Some(my))) = ring
        {
            // Along the circle, between the edges of both shapes.
            let ang = |p: (f64, f64)| (p.0 - mx).atan2(my - p.1);
            let (a0, a1) = (ang(ca), ang(cb));
            let span = self.nodes.get(i).and_then(|n| n.parent).and_then(|p| self.nodes.get(p)).map(|p| p.param("spanAng").starts_with('-'));
            let turn = std::f64::consts::TAU;
            let sweep = if span == Some(true) { -turn + (a1 - a0).rem_euclid(turn) } else { turn - (a0 - a1).rem_euclid(turn) };
            let on = |t: f64| (mx + r * (a0 + sweep * t).sin(), my - r * (a0 + sweep * t).cos());
            let inside = |n: &Node, p: (f64, f64)| {
                let c = mid(n);
                let (dx, dy) = ((p.0 - c.0) / (n.w() / 2.0).max(1e-6), (p.1 - c.1) / (n.h() / 2.0).max(1e-6));
                if round(n) { dx.hypot(dy) < 1.0 } else { dx.abs() < 1.0 && dy.abs() < 1.0 }
            };
            let (na, nb) = (self.nodes.get(a)?, self.nodes.get(b)?);
            let steps = 200;
            let t0 = (0..=steps).map(|k| k as f64 / steps as f64).find(|t| !inside(na, on(*t))).unwrap_or(0.0);
            let t1 = (0..=steps).rev().map(|k| k as f64 / steps as f64).find(|t| !inside(nb, on(*t))).unwrap_or(1.0);
            let arc = r * sweep.abs() * (t1 - t0).max(0.0);
            let trim = |d: f64| if arc > 1e-6 { (t1 - t0).max(0.0) * d } else { 0.0 };
            let c = |what: &str| {
                self.nodes
                    .get(i)
                    .is_some_and(|n| n.constraints.iter().any(|c| c.attr_local("type") == Some(what) && c.attr_local("refType").is_none()))
            };
            let (t0, t1) = (t0 + trim(if c("begPad") { 0.0 } else { 0.1 }), t1 - trim(if c("endPad") { 0.0 } else { 0.1 }));
            if thin {
                Some(((0..=24).map(|k| on(t0 + (t1 - t0) * f64::from(k) / 24.0)).collect(), false))
            } else {
                let half = (height * 0.3).min(arc * 0.3).max(0.5);
                let wide = |t: f64, d: f64| {
                    let a = a0 + sweep * t;
                    (mx + (r + d) * a.sin(), my - (r + d) * a.cos())
                };
                let head = t1 - (half * 1.7 / (r * sweep.abs()).max(1e-6)).min((t1 - t0) * 0.6);
                let mut pts: Vec<(f64, f64)> = (0..=16).map(|k| wide(t0 + (head - t0) * f64::from(k) / 16.0, half * 0.6)).collect();
                pts.extend([wide(head, half * 1.2), wide(t1, 0.0), wide(head, -half * 1.2)]);
                pts.extend((0..=16).rev().map(|k| wide(t0 + (head - t0) * f64::from(k) / 16.0, -half * 0.6)));
                Some((pts, true))
            }
        } else if !thin && let Some(diam) = self.nodes.get(i).and_then(|n| n.val.get("diam")).filter(|d| d.abs() > chord) {
            // Part of a circle of that size, bent to one side or the other.
            let (r, side) = (diam.abs() / 2.0, diam.signum());
            let m = (f64::midpoint(from.0, to.0), f64::midpoint(from.1, to.1));
            let away = (r * r - chord * chord / 4.0).max(0.0).sqrt() * side;
            let (cx, cy) = (m.0 - u.1 * away, m.1 + u.0 * away);
            let ang = |p: (f64, f64)| (p.1 - cy).atan2(p.0 - cx);
            let turn = std::f64::consts::TAU;
            // A long way round, as the ends of a connector around a gear are far apart on it.
            let sweep = if side > 0.0 { (ang(to) - ang(from)).rem_euclid(turn) } else { -(ang(from) - ang(to)).rem_euclid(turn) };
            let on = |t: f64, d: f64| {
                let a = ang(from) + sweep * t;
                (cx + (r + d) * a.cos(), cy + (r + d) * a.sin())
            };
            let half = height / 2.0;
            let head = 1.0 - (half * 2.0 / (r * sweep.abs()).max(1e-6)).min(0.6);
            let mut pts: Vec<(f64, f64)> = (0..=24).map(|k| on(head * f64::from(k) / 24.0, half * 0.6)).collect();
            pts.extend([on(head, half * 1.5), on(1.0, 0.0), on(head, -half * 1.5)]);
            pts.extend((0..=24).rev().map(|k| on(head * f64::from(k) / 24.0, -half * 0.6)));
            Some((pts, true))
        } else if !thin {
            None
        } else if rout == "bend" && corner {
            Some((vec![from, (from.0, to.1), to], false))
        } else if rout == "bend" && down {
            let k = bend.map(|b| if at_end { to.1 - b * (to.1 - from.1).signum() } else { from.1 + b * (to.1 - from.1).signum() });
            let m = k.unwrap_or(f64::midpoint(from.1, to.1)).max(from.1.min(to.1)).min(from.1.max(to.1));
            Some((vec![from, (from.0, m), (to.0, m), to], false))
        } else if rout == "bend" {
            let k = bend.map(|b| if at_end { to.0 - b * (to.0 - from.0).signum() } else { from.0 + b * (to.0 - from.0).signum() });
            let m = k.unwrap_or(f64::midpoint(from.0, to.0)).max(from.0.min(to.0)).min(from.0.max(to.0));
            Some((vec![from, (m, from.1), (m, to.1), to], false))
        } else {
            Some((vec![from, to], false))
        };
        let n = self.nodes.get_mut(i)?;
        match path {
            Some((pts, closed)) => {
                let lo = pts.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
                let hi = pts.iter().fold((f64::MIN, f64::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
                (n.x, n.y, n.rot) = (lo.0, lo.1, 0.0);
                n.val.extend([("w", hi.0 - lo.0), ("h", hi.1 - lo.1)]);
                n.joint = Some(Joint::Path(pts.into_iter().map(|p| (p.0 - lo.0, p.1 - lo.1)).collect(), closed));
            }
            None => {
                let m = (f64::midpoint(from.0, to.0), f64::midpoint(from.1, to.1));
                (n.x, n.y) = (m.0 - len / 2.0, m.1 - height / 2.0);
                n.rot = u.1.atan2(u.0).to_degrees();
                n.val.extend([("w", len), ("h", height)]);
                n.joint = Some(Joint::Arrow(match (beg_arrow, end_arrow) {
                    (true, true) => "leftRightArrow",
                    (true, false) => "leftArrow",
                    (false, true) => "rightArrow",
                    _ => "rect",
                }));
            }
        }
        Some(())
    }

    // The shapes.

    fn look(&self, i: usize) -> TextLook {
        let Some(n) = self.nodes.get(i) else { return TextLook::default() };
        let font = self.shown(i);
        let children = n.text.iter().any(|t| t.1 > 0);
        let or = |a: &'static str, v: &str| match v {
            "l" => "l",
            "r" => "r",
            "ctr" => "ctr",
            "t" => "t",
            "b" => "b",
            "mid" => "ctr",
            _ => a,
        };
        let bullets = n.param("stBulletLvl").parse::<u32>().unwrap_or(2);
        let listed = children || bullets == 1;
        TextLook {
            size: font,
            second: self.second(i, font),
            margins: self.margins(i),
            anchor: if listed { or(if bullets == 1 { "t" } else { "ctr" }, n.param("txAnchorVertCh")) } else { or("ctr", n.param("txAnchorVert")) },
            align: if listed { or("l", n.param("shpTxLTRAlignCh")) } else { or("ctr", n.param("parTxLTRAlign")) },
            bullets: if bullets == 0 { u32::MAX } else { bullets - 1 },
            level: matches!(n.param("autoTxRot"), "" | "upr"),
        }
    }

    pub(super) fn emit(&self) -> Vec<Drawn<'a>> {
        let mut out: Vec<(i64, Drawn<'a>)> = vec![];
        for (i, n) in self.nodes.iter().enumerate() {
            let Some(shape) = n.shape else { continue };
            let Some(point) = self.points.get(n.point) else { continue };
            let kind = shape.attr_local("type").unwrap_or("");
            let hidden = shape.attr_local("hideGeom").and_then(value::to_bool).unwrap_or(false);
            let text = if n.alg == "tx" && self.holds_text(i) {
                n.text.iter().filter_map(|(t, l)| Some((self.points.get(*t)?.el, *l))).collect()
            } else {
                vec![]
            };
            let (mut geom, mut path, mut closed) = (String::new(), vec![], false);
            if !hidden {
                match (&n.joint, kind) {
                    (Some(Joint::Arrow(g)), _) => geom = (*g).to_string(),
                    (Some(Joint::Path(p, c)), _) => (path, closed) = (p.clone(), *c),
                    (None, "conn" | "none") => {}
                    (None, k) => geom = k.to_string(),
                }
            }
            if geom.is_empty() && path.is_empty() && text.is_empty() {
                continue;
            }
            if n.w() < 0.0 || n.h() < 0.0 || (n.alg == "sp" && geom.is_empty()) {
                continue;
            }
            let mut adj: Vec<(u32, f64)> =
                shape.find_all(Local("adj")).filter_map(|a| Some((a.attr_local("idx").and_then(value::to_u32_lossy)?, number(a, "val")?))).collect();
            if matches!(n.joint, Some(Joint::Arrow(_))) {
                adj = vec![(1, 0.6), (2, 0.5)];
            }
            if geom == "trapezoid"
                && let Some(a) = n.val.get("stepAdj")
            {
                adj = vec![(1, *a)];
            }
            let style = point
                .el
                .child(Local("prSet"))
                .and_then(|s| s.attr_local("presStyleLbl"))
                .filter(|s| !s.is_empty())
                .or_else(|| n.def.attr_local("styleLbl"))
                .unwrap_or("node1");
            let off = shape.attr_local("zOrderOff").and_then(value::to_f64).unwrap_or(0.0).clamp(-1e6, 1e6) as i64;
            let turn = number(shape, "rot").unwrap_or(0.0);
            // The box in the layout is that of the shape already turned.
            let (mut x, mut y, mut w, mut h) = (n.x, n.y, n.w(), n.h());
            if (turn.rem_euclid(180.0) - 90.0).abs() < 1.0 {
                (x, y, w, h) = (x + (w - h) / 2.0, y + (h - w) / 2.0, h, w);
            }
            out.push((
                out.len() as i64 * 2 + off * 2 + off.signum(),
                Drawn {
                    point: point.el,
                    x,
                    y,
                    w,
                    h,
                    rot: n.rot + turn + number(point.el.child(Local("prSet")).unwrap_or(point.el), "custAng").unwrap_or(0.0) / 60_000.0,
                    geom,
                    adj,
                    path,
                    closed,
                    style: style.to_string(),
                    text,
                    look: self.look(i),
                    heads: (n.param("begSty") == "arr", matches!(n.param("endSty"), "" | "arr")),
                },
            ));
        }
        out.sort_by_key(|o| o.0);
        out.into_iter().map(|o| o.1).collect()
    }
}
