//! The layout algorithms: each puts the children of a node in its box.

use craft_xml::{El, Local, value};

use super::{Layout, MAX_DEPTH, Node, number};

/// A block of a tree: nodes with their place, and how far they reach.
#[derive(Default)]
struct Block {
    items: Vec<(usize, f64, f64)>,
    w: f64,
    h: f64,
    /// The middle of the box at its head.
    head: (f64, f64),
}

impl Block {
    fn add(&mut self, b: Block, dx: f64, dy: f64) {
        self.items.extend(b.items.into_iter().map(|(i, x, y)| (i, x + dx, y + dy)));
    }
}

impl<'a> Layout<'a> {
    /// Lay the diagram out in a frame `w` by `h`.
    pub(super) fn lay(&mut self, w: f64, h: f64) {
        for n in &mut self.nodes {
            n.val.clear();
            n.given.clear();
            n.cut = 1.0;
            n.raw = f64::NAN;
            n.base = None;
            n.done = (f64::NAN, f64::NAN);
            (n.x, n.y, n.rot, n.scaled) = (0.0, 0.0, 0.0, (false, false));
        }
        if let Some(n) = self.nodes.first_mut() {
            n.val.extend([("w", w), ("h", h)]);
        }
        self.frame = (w, h);
        self.place(0, 0);
        self.connect();
    }

    fn set(&mut self, i: usize, what: &'static str, v: f64) {
        if let Some(n) = self.nodes.get_mut(i) {
            n.val.insert(what, v);
        }
    }

    fn custom(&self, i: usize, what: &str) -> Option<f64> {
        let p = self.points.get(self.nodes.get(i)?.point)?;
        let v = p.el.child(Local("prSet"))?.attr_local(what)?;
        match v.strip_suffix('%') {
            Some(v) => value::to_f64(v).map(|v| v / 100.0),
            None => value::to_f64(v).map(|v| v / 100_000.0),
        }
    }

    /// The size of the children of `i` before its algorithm runs.
    fn measure(&mut self, i: usize, scale: (f64, f64)) {
        self.constrain(i, scale, false);
        // A length taken from further down needs what is there first.
        let deep = |c: &&El| c.attr_local("refFor") == Some("des") && !c.attr_local("refType").is_some_and(|r| r.ends_with("FontSz"));
        if self.nodes.get(i).is_some_and(|n| n.constraints.iter().any(deep) && !n.alg.starts_with("hier")) {
            for c in self.kids(i) {
                let (w, h) = self.nodes.get(i).map(|n| (n.w(), n.h())).unwrap_or_default();
                if let Some(n) = self.nodes.get_mut(c) {
                    n.val.entry("w").or_insert(w);
                    n.val.entry("h").or_insert(h);
                }
                if self.nodes.get(c).is_some_and(|n| n.alg == "composite") {
                    self.shape_composite(c);
                } else {
                    self.measure(c, (1.0, 1.0));
                }
            }
            self.constrain(i, scale, false);
        }
        let (w, h) = self.nodes.get(i).map(|n| (n.w(), n.h())).unwrap_or_default();
        for c in self.kids(i) {
            // What it says of itself holds if nothing further up does.
            if let Some(n) = self.nodes.get_mut(c) {
                for (k, v) in [("w", w), ("h", h)] {
                    if !n.given.contains_key(k) {
                        n.val.insert(k, v);
                    }
                }
            }
            self.constrain(c, (1.0, 1.0), true);
            let (sx, sy) = (self.custom(c, "custScaleX").unwrap_or(1.0), self.custom(c, "custScaleY").unwrap_or(1.0));
            if let Some(n) = self.nodes.get_mut(c) {
                let (sx, sy) = (if n.scaled.0 { 1.0 } else { sx }, if n.scaled.1 { 1.0 } else { sy });
                let grow = n.grow;
                let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
                if let Some(w) = n.val.get_mut("w").filter(|w| !same(**w, n.done.0)) {
                    *w *= sx;
                    n.done.0 = *w;
                }
                if let Some(h) = n.val.get_mut("h").filter(|h| !same(**h, n.done.1)) {
                    n.raw = if n.raw.is_nan() { *h * sy } else { n.raw.min(*h * sy) };
                    *h *= sy * grow;
                    n.done.1 = *h;
                }
            }
        }
        // Equal heights without a value: the tallest.
        let equal: Vec<&El> = self.nodes.get(i).map(|n| n.constraints.clone()).unwrap_or_default();
        for c in equal {
            let (Some(what @ ("w" | "h")), Some("equ"), None, None) =
                (c.attr_local("type"), c.attr_local("op"), c.attr_local("refType"), c.attr_local("val"))
            else {
                continue;
            };
            let to = self.targets(i, c.attr_local("for"), c.attr_local("forName"), c.attr_local("ptType"));
            // What its text will make a node grow by counts.
            let grow = |l: &Self, t: usize| {
                let n = l.nodes.get(t);
                n.filter(|n| what == "h" && (n.h() - n.done.1).abs() > 1e-6 || n.done.1.is_nan()).map(|n| n.grow).unwrap_or(1.0)
            };
            let Some(most) = to.iter().filter_map(|t| Some(self.get(*t, what)? * grow(self, *t))).reduce(f64::max) else { continue };
            for t in to {
                let v = most / grow(self, t);
                let old = self.get(t, what);
                if let Some(n) = self.nodes.get_mut(t).filter(|n| what == "h" && (n.h() - n.done.1).abs() > 1e-6 || n.done.1.is_nan()) {
                    n.raw = old.unwrap_or(f64::NAN);
                }
                self.set(t, if what == "w" { "w" } else { "h" }, v);
            }
        }
    }

    fn kids(&self, i: usize) -> Vec<usize> {
        self.nodes.get(i).map(|n| n.children.clone()).unwrap_or_default()
    }

    fn size(&self, i: usize) -> (f64, f64) {
        self.nodes.get(i).map(|n| (n.w(), n.h())).unwrap_or_default()
    }

    fn param(&self, i: usize, p: &str) -> &'a str {
        self.nodes.get(i).map(|n| n.param(p)).unwrap_or("")
    }

    fn is(&self, i: usize, alg: &str) -> bool {
        self.nodes.get(i).is_some_and(|n| n.alg == alg)
    }

    fn put(&mut self, i: usize, x: f64, y: f64) {
        if let Some(n) = self.nodes.get_mut(i) {
            (n.x, n.y) = (x, y);
        }
    }

    fn resize(&mut self, i: usize, w: f64, h: f64) {
        self.set(i, "w", w);
        self.set(i, "h", h);
    }

    fn place(&mut self, i: usize, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let Some(n) = self.nodes.get(i) else { return };
        let (x, y, w, h) = (n.x, n.y, n.w(), n.h());
        // A step of a pyramid has its parts in place.
        if n.parent.is_some_and(|p| self.is(p, "pyra")) {
            for c in self.kids(i) {
                let at = self.nodes.get(c).and_then(|n| Some((*n.val.get("l")?, *n.val.get("t")?))).unwrap_or_default();
                self.put(c, x + at.0, y + at.1);
                self.constrain(c, (1.0, 1.0), false);
            }
            return;
        }
        match n.alg {
            "composite" => self.composite(i, x, y, w, h),
            "lin" => self.linear(i, x, y, w, h),
            "snake" => self.snake(i, x, y, w, h),
            "cycle" => self.cycle(i, x, y, w, h, 0),
            "hierChild" | "hierRoot" => return self.tree(i, x, y, w, h, depth),
            "pyra" => self.pyramid(i, x, y, w, h),
            _ => {
                self.measure(i, (1.0, 1.0));
                for c in self.kids(i) {
                    let (cw, ch) = self.size(c);
                    self.put(c, x + (w - cw) / 2.0, y + (h - ch) / 2.0);
                }
            }
        }
        for c in self.kids(i) {
            self.nudge(c);
            self.place(c, depth + 1);
        }
    }

    /// A shape its author dragged out of its place.
    fn nudge(&mut self, c: usize) {
        let (w, h) = self.size(c);
        // In parts of the size it had before it was scaled by hand.
        let own = (w / self.custom(c, "custScaleX").unwrap_or(1.0).max(1e-3), h / self.custom(c, "custScaleY").unwrap_or(1.0).max(1e-3));
        // In a list, in parts of the gap beside it.
        let parent = self.nodes.get(c).and_then(|n| n.parent);
        let gap = parent.filter(|p| self.is(*p, "lin")).and_then(|p| {
            let row = self.kids(p);
            let at = row.iter().position(|k| *k == c)?;
            let near = row.get(at + 1).or_else(|| row.get(at.checked_sub(1)?)).copied()?;
            self.is(near, "sp").then(|| self.size(near))
        });
        let near = gap.unwrap_or(own);
        let dx = self.custom(c, "custLinFactNeighborX").unwrap_or(0.0) * near.0 + self.custom(c, "custLinFactX").unwrap_or(0.0) * own.0;
        let dy = self.custom(c, "custLinFactNeighborY").unwrap_or(0.0) * near.1 + self.custom(c, "custLinFactY").unwrap_or(0.0) * own.1;
        let (fw, fh) = self.frame;
        let hold = |at: f64, by: f64, size: f64, of: f64| {
            if by == 0.0 || at < -0.01 || at + size > of + 0.01 { at + by } else { (at + by).min(of - size).max(0.0) }
        };
        if let Some(n) = self.nodes.get_mut(c) {
            n.x = hold(n.x, dx, w, fw);
            n.y = hold(n.y, dy, h, fh);
        }
    }

    /// The part of its box a composite uses, for its proportions, with its children measured.
    fn shape_composite(&mut self, i: usize) -> (f64, f64) {
        let (w, h) = self.size(i);
        let (mut iw, mut ih) = (w, h);
        if let Some(ar) = value::to_f64(self.param(i, "ar")).filter(|a| *a > 0.0 && a.is_finite()) {
            if w / h.max(1e-6) > ar { iw = h * ar } else { ih = w / ar }
        }
        self.resize(i, iw, ih);
        self.measure(i, (1.0, 1.0));
        self.resize(i, w, h);
        (iw, ih)
    }

    /// A composite that may grow with its content is as high as that content.
    fn wrap(&mut self, c: usize, down: bool) {
        let grows = |n: &Node| {
            let itself = |r: &&El| {
                matches!(r.attr_local("for"), None | Some("self")) && r.attr_local("type") == Some("h") && r.attr_local("val") == Some("INF")
            };
            n.alg == "composite" && n.rules.iter().any(itself)
        };
        // So is a list in a list that was given no height.
        if self.nodes.get(c).is_some_and(|n| {
            n.alg == "lin" && (n.wraps || ((down || n.param("fallback") == "2D") && !n.given.contains_key("h") && !n.children.is_empty()))
        }) {
            self.measure(c, (1.0, 1.0));
            let down = matches!(self.param(c, "linDir"), "fromT" | "fromB");
            let empty = |k: &usize| self.is(*k, "sp") && !self.nodes.get(*k).is_some_and(|n| n.given.contains_key("h"));
            let sizes = self.kids(c).into_iter().filter(|k| !empty(k)).map(|k| self.size(k).1);
            let h = if down { sizes.sum() } else { sizes.fold(0.0, f64::max) };
            self.set(c, "h", h);
            // One that may not shrink on its own takes the whole down with it.
            if self.param(c, "fallback") == "2D" && !self.nodes.get(c).is_some_and(|n| n.given.contains_key("w")) {
                let sizes = self
                    .kids(c)
                    .into_iter()
                    .filter(|k| !self.is(*k, "sp") || self.nodes.get(*k).is_some_and(|n| n.given.contains_key("w")))
                    .map(|k| self.size(k).0);
                let w = if down { sizes.fold(0.0, f64::max) } else { sizes.sum() };
                self.set(c, "w", w);
            }
            return;
        }
        // A row is as high as what it holds, scaled by hand or not.
        if down && self.is(c, "lin") && self.kids(c).iter().any(|k| self.custom(*k, "custScaleY").is_some()) {
            self.measure(c, (1.0, 1.0));
            let h = self.kids(c).into_iter().filter(|k| !self.is(*k, "sp")).map(|k| self.size(k).1).fold(0.0, f64::max);
            let own = self.size(c).1;
            if let Some(n) = self.nodes.get_mut(c) {
                n.base = Some(own);
            }
            self.set(c, "h", h);
            return;
        }
        if !self.nodes.get(c).is_some_and(grows) {
            return;
        }
        self.shape_composite(c);
        let low = self.kids(c).into_iter().filter_map(|k| Some(self.get(k, "t")? + self.get(k, "h")?)).fold(0.0, f64::max);
        if low > 0.0 {
            self.set(c, "h", low);
        }
    }

    /// Children at the places their constraints give.
    fn composite(&mut self, i: usize, x: f64, y: f64, w: f64, h: f64) {
        let (iw, ih) = self.shape_composite(i);
        let (ox, oy) = (x + (w - iw) / 2.0, y + (h - ih) / 2.0);
        for c in self.kids(i) {
            let Some(n) = self.nodes.get(c) else { continue };
            let g = |k: &str| n.val.get(k).copied();
            let (mut cw, mut ch) = (n.w(), n.h());
            let off = |k: &str| g(k).unwrap_or(0.0);
            if let (Some(l), Some(r)) = (g("l"), g("r")) {
                cw = r - l + off("rOff");
            }
            if let (Some(t), Some(b)) = (g("t"), g("b")) {
                ch = b - t + off("bOff");
            }
            cw = (cw + off("wOff")).max(0.0);
            ch = (ch + off("hOff")).max(0.0);
            let l = g("l").or(g("r").map(|r| r - cw)).or(g("ctrX").map(|m| m - cw / 2.0)).unwrap_or(0.0);
            let t = g("t").or(g("b").map(|b| b - ch)).or(g("ctrY").map(|m| m - ch / 2.0)).unwrap_or(0.0);
            // A size of its own scaled by hand grows from the middle.
            let (l, t) = (l + g("lOff").unwrap_or(0.0) + g("ctrXOff").unwrap_or(0.0), t + g("tOff").unwrap_or(0.0) + g("ctrYOff").unwrap_or(0.0));
            self.resize(c, cw, ch);
            self.put(c, ox + l, oy + t);
        }
        // A whole diagram sits in the middle of its frame, whatever room its design left.
        if i == 0 {
            let of =
                |a: fn(&Node) -> f64| self.kids(i).iter().filter_map(|c| self.nodes.get(*c)).filter(|n| n.alg != "conn").map(a).collect::<Vec<_>>();
            let min = |v: Vec<f64>| v.into_iter().fold(f64::MAX, f64::min);
            let max = |v: Vec<f64>| v.into_iter().fold(f64::MIN, f64::max);
            let (x0, y0, x1, y1) = (min(of(|n| n.x)), min(of(|n| n.y)), max(of(|n| n.x + n.w())), max(of(|n| n.y + n.h())));
            if x0 <= x1 && y0 <= y1 && x1 - x0 <= w && y1 - y0 <= h {
                let (dx, dy) = (x + w / 2.0 - f64::midpoint(x0, x1), y + h / 2.0 - f64::midpoint(y0, y1));
                for c in self.kids(i) {
                    if let Some(n) = self.nodes.get_mut(c) {
                        n.x += dx;
                        n.y += dy;
                    }
                }
            }
        }
    }

    /// Shrink the children of a row or a column until they fit in `main` by `cross`: how much it took.
    fn fit_row(&mut self, i: usize, kids: &[usize], (main, cross): (f64, f64), h: f64) -> f64 {
        let across = !matches!(self.param(i, "linDir"), "fromT" | "fromB");
        let both = self.param(i, "fallback") == "2D";
        let mut f = 1.0f64;
        let mut last = None;
        let before: Vec<_> = self
            .descendants(i)
            .into_iter()
            .filter_map(|d| self.nodes.get(d).map(|n| (d, n.val.clone(), n.given.clone(), n.fonts, n.done, n.raw)))
            .collect();
        for _ in 0..12 {
            let s = if both {
                (f, f)
            } else if across {
                (f, 1.0)
            } else {
                (1.0, f)
            };
            for (d, val, given, fonts, done, raw) in &before {
                if let Some(n) = self.nodes.get_mut(*d) {
                    (n.val, n.given, n.fonts, n.done, n.raw) = (val.clone(), given.clone(), *fonts, *done, *raw);
                }
            }
            if let Some(b) = self.nodes.get(i).and_then(|n| n.base) {
                self.set(i, "h", b);
            }
            self.measure(i, s);
            self.set(i, "h", h);
            let mut total = 0.0;
            let mut widest = 0.0f64;
            for c in kids {
                self.wrap(*c, !across);
                // A gap, or a row with nothing in it, takes no room unless the layout gives it some.
                let along = if across { "w" } else { "h" };
                if let Some(n) = self.nodes.get_mut(*c)
                    && (n.alg == "sp" || (n.children.is_empty() && n.alg != "tx" && n.alg != "conn"))
                    && !n.given.contains_key(along)
                {
                    n.val.insert(along, 0.0);
                }
                let (cw, ch) = self.size(*c);
                let (m, k) = if across { (cw, ch) } else { (ch, cw) };
                total += m;
                if !self.is(*c, "sp") {
                    widest = widest.max(k);
                }
            }
            let over = (main / total.max(1e-9), if widest > cross * 1.0001 { cross / widest } else { 1.0 });
            // Boxes in proportion to the frame get smaller; those that follow their text, by it.
            let stuck = last.is_some_and(|l: f64| total > l * 0.999) || f < 1e-3;
            last = Some(total);
            let by_text = self.shrinks_by_text(i);
            let over = if both && !by_text { (over.0.min(over.1), over.1) } else { over };
            if over.0 < 0.9999 && total > 0.0 && !(stuck && by_text) {
                f *= over.0.max(0.05);
                continue;
            }
            let over = over.0.min(over.1);
            if over > 0.9999 || total <= 0.0 {
                break;
            }
            if by_text {
                self.squeeze.push((i, over));
                break;
            }
            f *= over.max(0.05);
        }
        f
    }

    /// Boxes that may get wider for their text take the room left in the row.
    fn widen_row(&mut self, kids: &[usize], main: f64) {
        let wide: Vec<(usize, f64)> = kids.iter().filter_map(|c| Some((*c, self.wider(*c)?))).collect();
        let (now, rest) = kids.iter().fold((0.0, 0.0), |a, c| {
            let w = self.size(*c).0;
            if wide.iter().any(|k| k.0 == *c) { (a.0 + w, a.1) } else { (a.0, a.1 + w) }
        });
        let by = (main - rest) / f64::max(now, 1e-6);
        if by > 1.0001 {
            for (c, most) in wide {
                let (cw, ch) = self.size(c);
                self.resize(c, cw * by.min(most), ch);
            }
        }
    }

    /// Children in a row or a column.
    fn linear(&mut self, i: usize, x: f64, y: f64, w: f64, h: f64) {
        let dir = self.param(i, "linDir");
        let across = !matches!(dir, "fromT" | "fromB");
        let kids: Vec<usize> = self.kids(i).into_iter().filter(|c| !self.is(*c, "conn") || across || self.size_is_set(*c)).collect();
        let (main, cross) = if across { (w, h) } else { (h, w) };
        if self.fit_row(i, &kids, (main, cross), h) == 1.0 && across {
            self.widen_row(&kids, main);
        }
        let total: f64 = kids.iter().map(|c| if across { self.size(*c).0 } else { self.size(*c).1 }).sum();
        // What no constraint made smaller.
        let hard = if total > main * 1.001 { main / total } else { 1.0 };
        let total = total * hard;
        let lead = if across { self.param(i, "horzAlign") } else { self.param(i, "vertAlign") };
        let free = main - total;
        let mut at = match lead {
            "l" | "t" => 0.0,
            "r" | "b" => free,
            _ => free / 2.0,
        };
        let side = if across { self.param(i, "nodeVertAlign") } else { self.param(i, "nodeHorzAlign") };
        let kids: Vec<usize> = if matches!(dir, "fromR" | "fromB") { kids.into_iter().rev().collect() } else { kids };
        // A column narrower than its box goes to one side as a whole.
        let widest = kids.iter().map(|c| if across { self.size(*c).1 } else { self.size(*c).0 }).fold(0.0, f64::max).min(cross);
        let whole = match if across { self.param(i, "vertAlign") } else { self.param(i, "horzAlign") } {
            "l" | "t" => 0.0,
            "r" | "b" => cross - widest,
            _ => (cross - widest) / 2.0,
        };
        for c in kids {
            let (mut cw, mut ch) = self.size(c);
            if hard < 1.0 {
                if across {
                    cw *= hard;
                } else {
                    ch *= hard;
                    if let Some(n) = self.nodes.get_mut(c) {
                        n.cut = hard;
                    }
                }
                self.resize(c, cw, ch);
            }
            let (m, k) = if across { (cw, ch) } else { (ch, cw) };
            let off = whole
                + match side {
                    "l" | "t" => 0.0,
                    "r" | "b" => widest - k,
                    _ => (widest - k) / 2.0,
                };
            if across {
                self.put(c, x + at, y + off)
            } else {
                self.put(c, x + off, y + at)
            }
            at += m;
        }
    }

    /// How many times wider a rule lets a box with text be.
    fn wider(&self, i: usize) -> Option<f64> {
        let n = self.nodes.get(i).filter(|n| !n.text.is_empty())?;
        let own = |e: &&&El| e.attr_local("type") == Some("w") && matches!(e.attr_local("for"), None | Some("self"));
        let to = number(n.rules.iter().find(own)?, "fact")?;
        let from = number(n.constraints.iter().find(own)?, "fact")?;
        (from > 0.0 && to > from).then_some(to / from)
    }

    fn size_is_set(&self, i: usize) -> bool {
        // A connector between two rows takes room only where the layout gives it some.
        self.nodes.get(i).is_some_and(|n| !n.def.find_all(Local("param")).any(|p| p.attr_local("val") == Some("1D")))
    }

    /// Children in rows, as many in each as leaves them largest.
    fn snake(&mut self, i: usize, x: f64, y: f64, w: f64, h: f64) {
        self.measure(i, (1.0, 1.0));
        let kids = self.kids(i);
        let gap =
            |l: &Self, c: usize| l.is(c, "sp") || l.is(c, "conn") || l.nodes.get(c).and_then(|n| n.data).is_some_and(|d| l.of_type(d, "sibTrans"));
        let items: Vec<usize> = kids.iter().copied().filter(|c| !gap(self, *c)).collect();
        let gaps: Vec<usize> = kids.iter().copied().filter(|c| gap(self, *c)).collect();
        let down = self.param(i, "flowDir") == "col";
        let sp = self.get(i, "sp").unwrap_or(0.0);
        let of = |l: &Self, c: usize| if down { (l.size(c).1, l.size(c).0) } else { l.size(c) };
        let (cw, ch) = items.iter().map(|c| of(self, *c)).fold((0.0f64, 0.0f64), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        let gw = gaps.first().map(|g| of(self, *g).0).unwrap_or(0.0);
        let (main, cross) = if down { (h, w) } else { (w, h) };
        let n = items.len();
        if n == 0 || cw <= 0.0 || ch <= 0.0 {
            return;
        }
        let fit = |c: usize| {
            let rows = n.div_ceil(c) as f64;
            (main / (c as f64 * cw + (c as f64 - 1.0) * gw)).min(cross / (rows * ch + (rows - 1.0) * sp))
        };
        let mut cols = 1;
        for c in 1..=n {
            if fit(c) > fit(cols) * 1.0001 {
                cols = c;
            }
        }
        if self.param(i, "bkpt") == "fixed" {
            cols = value::to_f64(self.param(i, "bkPtFixedVal")).unwrap_or(1.0).max(1.0) as usize;
        }
        let f = fit(cols).min(1.0);
        let rows = n.div_ceil(cols);
        for c in kids.iter().copied() {
            let (a, b) = self.size(c);
            self.shrink_below(c, f);
            self.resize(c, a * f, b * f);
        }
        let (cw, ch, gw, sp) = (cw * f, ch * f, gw * f, sp * f);
        let used = (cols as f64 * cw + (cols as f64 - 1.0) * gw, rows as f64 * ch + (rows as f64 - 1.0) * sp);
        let (mx, my) = ((main - used.0) / 2.0, (cross - used.1) / 2.0);
        let start = self.param(i, "grDir");
        let (from_right, from_bottom) = (start.ends_with('R'), start.starts_with('b'));
        let turn = self.param(i, "contDir") == "revDir";
        for (k, c) in items.iter().enumerate() {
            let (row, col) = (k / cols, k % cols);
            let in_row = if row + 1 == rows { n - row * cols } else { cols };
            let mut a = col as f64 * (cw + gw);
            if self.param(i, "off") == "ctr" && in_row < cols {
                a += (used.0 - (in_row as f64 * cw + (in_row as f64 - 1.0) * gw)) / 2.0;
            }
            if turn && row % 2 == 1 {
                a = used.0 - cw - a;
            }
            let mut b = row as f64 * (ch + sp);
            let (ow, oh) = of(self, *c);
            a += (cw - ow) / 2.0;
            b += (ch - oh) / 2.0;
            let flip_main = if down { from_bottom } else { from_right };
            let flip_cross = if down { from_right } else { from_bottom };
            if flip_main {
                a = used.0 - ow - a;
            }
            if flip_cross {
                b = used.1 - oh - b;
            }
            let (px, py) = (a + mx, b + my);
            if down { self.put(*c, x + py, y + px) } else { self.put(*c, x + px, y + py) }
        }
        for g in gaps {
            self.put(g, x, y);
        }
    }

    /// The lengths ancestors set below `c`, made smaller with it.
    fn shrink_below(&mut self, c: usize, f: f64) {
        let own = self.nodes.get_mut(c).into_iter();
        for n in own {
            for (k, v) in &mut n.val {
                if !k.ends_with("FontSz") && !k.ends_with("Marg") && !matches!(*k, "w" | "h" | "alignOff") {
                    *v *= f;
                }
            }
        }
        for d in self.descendants(c) {
            if let Some(n) = self.nodes.get_mut(d) {
                n.done = (n.done.0 * f, n.done.1 * f);
                for (k, v) in &mut n.val {
                    if !k.ends_with("FontSz") && !k.ends_with("Marg") && *k != "alignOff" {
                        *v *= f;
                    }
                }
            }
        }
    }

    /// Take the next constraint a rule of `i` can make smaller down to what the rule allows.
    fn ease(&mut self, i: usize) -> bool {
        let Some(n) = self.nodes.get(i) else { return false };
        for r in &n.rules {
            let Some(f) = number(r, "fact") else { continue };
            let same = |c: &&&El| ["type", "for", "forName", "ptType"].iter().all(|a| c.attr_local(a).unwrap_or("") == r.attr_local(a).unwrap_or(""));
            if let Some(c) = n.constraints.iter().find(same) {
                let key = std::ptr::from_ref::<El>(c) as usize;
                if number(c, "fact").unwrap_or(1.0) > f && !self.eased.contains_key(&key) {
                    self.eased.insert(key, f);
                    return true;
                }
            }
        }
        false
    }

    /// Children around a circle.
    fn cycle(&mut self, i: usize, x: f64, y: f64, w: f64, h: f64, depth: usize) {
        self.measure(i, (1.0, 1.0));
        let kids = self.kids(i);
        let mut ring: Vec<usize> = kids.iter().copied().filter(|c| !self.is(*c, "conn")).collect();
        let centre = (self.param(i, "ctrShpMap") == "fNode" && !ring.is_empty()).then(|| ring.remove(0));
        let num = |s: &str, d: f64| value::to_f64(s).filter(|v| v.is_finite()).unwrap_or(d);
        let start = num(self.param(i, "stAng"), 0.0);
        let span = num(self.param(i, "spanAng"), 360.0);
        let n = ring.len();
        let step = if n == 0 {
            0.0
        } else if span.abs() >= 359.9 {
            span / n as f64
        } else {
            span / (n.max(2) - 1) as f64
        };
        let gap = self.get(i, "sibSp").unwrap_or(0.0);
        // The circle is that of the shapes before any was scaled by hand.
        for c in &kids {
            let (cw, ch) = self.size(*c);
            let (sx, sy) = (self.custom(*c, "custScaleX").unwrap_or(1.0).max(1e-3), self.custom(*c, "custScaleY").unwrap_or(1.0).max(1e-3));
            self.resize(*c, cw / sx, ch / sy);
        }
        let sizes: Vec<(f64, f64)> = ring.iter().map(|c| self.size(*c)).collect();
        let dir = |k: usize| {
            let a = (start + step * k as f64).to_radians();
            (a.sin(), -a.cos())
        };
        let is_round = |l: &Self, c: usize| l.nodes.get(c).and_then(|n| n.shape).and_then(|s| s.attr_local("type")) == Some("ellipse");
        let round: Vec<bool> = ring.iter().map(|c| is_round(self, *c)).collect();
        let mut r = 0.0f64;
        let pairs = if span.abs() >= 359.9 && n > 2 { n } else { n.saturating_sub(1) };
        for k in 0..pairs {
            let (Some(a), Some(b)) = (sizes.get(k), sizes.get((k + 1) % n)) else { continue };
            let (u, v) = (dir(k), dir(k + 1));
            let (dx, dy) = ((v.0 - u.0).abs(), (v.1 - u.1).abs());
            // How far the middles must be along the line between them.
            let len = dx.hypot(dy).max(1e-6);
            let reach = |s: &(f64, f64), k: usize| {
                if round.get(k % n) == Some(&true) {
                    s.0.min(s.1) / 2.0
                } else {
                    ((s.0 / 2.0) / (dx / len).max(1e-6)).min((s.1 / 2.0) / (dy / len).max(1e-6))
                }
            };
            r = r.max((reach(a, k) + reach(b, k + 1) + gap) / len);
        }
        if let Some(c) = centre {
            let (cw, ch) = self.size(c);
            let sp = self.get(i, "sp").unwrap_or(0.0);
            for (k, s) in sizes.iter().enumerate() {
                let d = dir(k);
                let reach = |s: (f64, f64), round: bool| {
                    if round { s.0.min(s.1) / 2.0 } else { ((s.0 / 2.0) / d.0.abs().max(1e-6)).min((s.1 / 2.0) / d.1.abs().max(1e-6)) }
                };
                r = r.max(reach((cw, ch), is_round(self, c)) + reach(*s, round.get(k) == Some(&true)) + sp);
            }
        }
        // The box everything takes, with the middle of the circle at 0, 0.
        let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let mut reach = |cx: f64, cy: f64, s: (f64, f64)| {
            b = (b.0.min(cx - s.0 / 2.0), b.1.min(cy - s.1 / 2.0), b.2.max(cx + s.0 / 2.0), b.3.max(cy + s.1 / 2.0));
        };
        for (k, s) in sizes.iter().enumerate() {
            let d = dir(k);
            reach(d.0 * r, d.1 * r, *s);
        }
        if let Some(c) = centre {
            reach(0.0, 0.0, self.size(c));
        }
        if b.0 > b.2 {
            return;
        }
        let (bw, bh) = (b.2 - b.0, b.3 - b.1);
        let f = (w / bw.max(1e-6)).min(h / bh.max(1e-6)).min(1.0);
        // The rules say what gives way before the whole is made smaller.
        if f < 0.999 && depth < 4 && self.ease(i) {
            for c in self.kids(i) {
                if let Some(n) = self.nodes.get_mut(c) {
                    n.val.clear();
                }
            }
            return self.cycle(i, x, y, w, h, depth + 1);
        }
        let (ox, oy) = (x + w / 2.0 - f * (b.0 + b.2) / 2.0, y + h / 2.0 - f * (b.1 + b.3) / 2.0);
        for c in &kids {
            let (cw, ch) = self.size(*c);
            let (sx, sy) = (self.custom(*c, "custScaleX").unwrap_or(1.0), self.custom(*c, "custScaleY").unwrap_or(1.0));
            self.shrink_below(*c, f);
            self.resize(*c, cw * f * sx, ch * f * sy);
        }
        self.set(i, "radius", r * f);
        self.set(i, "midX", ox);
        self.set(i, "midY", oy);
        let along = self.param(i, "rotPath") == "alongPath";
        for (k, c) in ring.iter().enumerate() {
            let (cw, ch) = self.size(*c);
            let d = dir(k);
            let extra = self.custom(*c, "custRadScaleRad").unwrap_or(1.0);
            let turned = self.custom(*c, "custRadScaleInc").unwrap_or(0.0);
            let d = if turned != 0.0 {
                let a = (start + step * (k as f64 + turned / 2.0)).to_radians();
                (a.sin(), -a.cos())
            } else {
                d
            };
            self.put(*c, ox + d.0 * r * f * extra - cw / 2.0, oy + d.1 * r * f * extra - ch / 2.0);
            if along && let Some(n) = self.nodes.get_mut(*c) {
                n.rot = start + step * k as f64;
            }
        }
        if let Some(c) = centre {
            let (cw, ch) = self.size(c);
            self.put(c, ox - cw / 2.0, oy - ch / 2.0);
        }
    }

    /// A tree, from the first node of it: every branch has its natural size and the whole is made
    /// to fit.
    fn tree(&mut self, i: usize, x: f64, y: f64, w: f64, h: f64, depth: usize) {
        self.constrain_tree(i, 0);
        let b = self.branch_block(i, 0);
        let f = (w / b.w.max(1e-6)).min(h / b.h.max(1e-6)).min(1.0);
        let (ox, oy) = (x + (w - b.w * f) / 2.0, y + (h - b.h * f) / 2.0);
        self.shrink_below(i, f);
        for (c, cx, cy) in b.items {
            self.put(c, ox + cx * f, oy + cy * f);
            if !self.is(c, "hierChild") && !self.is(c, "hierRoot") {
                self.nudge(c);
                self.place(c, depth + 1);
            }
        }
    }

    fn constrain_tree(&mut self, i: usize, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        self.measure(i, (1.0, 1.0));
        for c in self.kids(i) {
            if self.is(c, "hierChild") || self.is(c, "hierRoot") {
                self.constrain_tree(c, depth + 1);
            } else if self.is(c, "composite") {
                // A box that fills it and was scaled by hand takes the composite with it.
                let (w, h) = self.shape_composite(c);
                let (mut sx, mut sy) = (1.0, 1.0);
                for k in self.kids(c) {
                    let (kw, kh) = self.size(k);
                    let (x, y) = (self.custom(k, "custScaleX").unwrap_or(1.0).max(1e-3), self.custom(k, "custScaleY").unwrap_or(1.0).max(1e-3));
                    let fills = ((kw / x - w).abs() < w * 0.01, (kh / y - h).abs() < h * 0.01);
                    if let Some(n) = self.nodes.get_mut(k) {
                        n.scaled = (fills.0 && x != 1.0, fills.1 && y != 1.0);
                    }
                    if fills.0 && x != 1.0 {
                        sx = x;
                    }
                    if fills.1 && y != 1.0 {
                        sy = y;
                    }
                }
                self.resize(c, w * sx, h * sy);
            }
        }
    }

    fn branch_block(&self, i: usize, depth: usize) -> Block {
        if depth > MAX_DEPTH {
            return Block::default();
        }
        if self.is(i, "hierChild") {
            return self.children_block(i, depth);
        }
        if !self.is(i, "hierRoot") {
            let (w, h) = self.size(i);
            return Block { items: vec![(i, 0.0, 0.0)], w, h, head: (w / 2.0, h / 2.0) };
        }
        let kids: Vec<usize> = self.kids(i).into_iter().filter(|c| !self.is(*c, "conn") && !self.is(*c, "sp")).collect();
        let mut blocks = kids.iter().map(|c| self.branch_block(*c, depth + 1));
        let Some(head) = blocks.next() else { return Block::default() };
        let rest: Vec<Block> = blocks.filter(|b| !b.items.is_empty()).collect();
        let sp = self.get(i, "sp").unwrap_or(0.0);
        let align = self.param(i, "hierAlign");
        let off = self.nodes.get(i).and_then(|n| n.val.get("alignOff")).copied().unwrap_or(0.0);
        let (hw, hh) = (head.w, head.h);
        let mut out = Block::default();
        // Beside the head or below it.
        let beside = align.starts_with('l') || align.starts_with('r');
        // The assistants go first, whatever the order.
        let mut rest = rest;
        if rest.len() > 1 {
            rest.reverse();
        }
        let mut placed = vec![];
        let mut at = if beside { hw } else { hh };
        for b in rest {
            at += sp;
            let main = if beside { b.w } else { b.h };
            let side = if beside {
                hh / 2.0 - b.head.1
            } else {
                match align {
                    "tL" => off * hw,
                    "tR" => hw - off * hw - b.w,
                    _ => hw / 2.0 - b.head.0,
                }
            };
            placed.push((b, at, side));
            at += main;
        }
        let low = placed.iter().map(|p| p.2).fold(0.0, f64::min);
        let high = placed.iter().map(|p| p.2 + if beside { p.0.h } else { p.0.w }).fold(if beside { hh } else { hw }, f64::max);
        let mirror = align.starts_with('r');
        let turn = |pos: f64, size: f64| if mirror { at - pos - size } else { pos };
        let (hx, hy) = if beside { (turn(0.0, hw), -low) } else { (-low, 0.0) };
        out.head = (hx + head.head.0, hy + head.head.1);
        out.add(head, hx, hy);
        for (b, pos, side) in placed {
            let (bw, _) = (b.w, b.h);
            if beside { out.add(b, turn(pos, bw), side - low) } else { out.add(b, side - low, pos) }
        }
        (out.w, out.h) = if beside { (at, high - low) } else { (high - low, at) };
        out
    }

    /// Where `b` can go after what is in `out`: as near as its boxes let it, not after the longest.
    fn close_up(&self, out: &Block, b: &Block, at: f64, gap: f64, across: bool) -> f64 {
        if out.items.is_empty() || out.items.len() * b.items.len() > 40_000 {
            return at;
        }
        let span = |i: usize, x: f64, y: f64| {
            let (w, h) = self.size(i);
            if across { (x, x + w, y, y + h) } else { (y, y + h, x, x + w) }
        };
        let mut least = 0.0f64;
        for (i, x, y) in &out.items {
            let p = span(*i, *x, *y);
            for (j, u, v) in &b.items {
                let q = span(*j, *u, *v);
                if p.2 < q.3 - 0.01 && q.2 < p.3 - 0.01 {
                    least = least.max(p.1 + gap - q.0);
                }
            }
        }
        least.min(at)
    }

    /// The branches under a node, side by side or one below another.
    fn children_block(&self, i: usize, depth: usize) -> Block {
        let kids: Vec<usize> = self.kids(i).into_iter().filter(|c| !self.is(*c, "conn") && !self.is(*c, "sp")).collect();
        let mut blocks: Vec<Block> = kids.iter().map(|c| self.branch_block(*c, depth + 1)).collect();
        let gap = self.get(i, "sibSp").unwrap_or(0.0);
        let dir = self.param(i, "linDir");
        let across = !matches!(dir, "fromT" | "fromB");
        let second = self.param(i, "secLinDir");
        if blocks.is_empty() {
            return Block::default();
        }
        if !second.is_empty() {
            // Two columns that hang from a line between them.
            let gap2 = self.get(i, "secSibSp").unwrap_or(gap);
            let left = blocks.iter().step_by(2).map(|b| b.w).fold(0.0, f64::max);
            let right = blocks.iter().skip(1).step_by(2).map(|b| b.w).fold(0.0, f64::max);
            let mut out = Block { w: left + gap + right, head: (left + gap / 2.0, 0.0), ..Default::default() };
            let mut y = 0.0;
            let mut it = blocks.into_iter();
            while let Some(a) = it.next() {
                let b = it.next();
                let row = a.h.max(b.as_ref().map(|b| b.h).unwrap_or(0.0));
                let aw = a.w;
                out.add(a, left - aw, y);
                if let Some(b) = b {
                    out.add(b, left + gap, y);
                }
                y += row + gap2;
            }
            out.h = (y - gap2).max(0.0);
            return out;
        }
        if matches!(dir, "fromR" | "fromB") {
            blocks.reverse();
        }
        let cross = blocks.iter().map(|b| if across { b.h } else { b.w }).fold(0.0, f64::max);
        let align = self.param(i, "chAlign");
        let mut out = Block::default();
        let mut at = 0.0;
        let mut heads: Vec<f64> = vec![];
        for b in blocks {
            let (bw, bh) = (b.w, b.h);
            let along = if across { bw } else { bh };
            let end = at;
            at = self.close_up(&out, &b, at, gap, across);
            let far = (at + along + gap).max(end);
            if across {
                heads.push(at + b.head.0);
                let dy = if align == "b" { cross - bh } else { 0.0 };
                out.add(b, at, dy);
            } else {
                heads.push(at + b.head.1);
                let dx = if align == "r" { cross - bw } else { 0.0 };
                out.add(b, dx, at);
            }
            at = far;
        }
        let mid = (heads.first().copied().unwrap_or(0.0) + heads.last().copied().unwrap_or(0.0)) / 2.0;
        let main = (at - gap).max(0.0);
        (out.w, out.h, out.head) = if across { (main, cross, (mid, 0.0)) } else { (cross, main, (0.0, mid)) };
        out
    }

    /// Children as the steps of a pyramid. Each step is a composite with the step itself and, beside
    /// it, what its text says further.
    fn pyramid(&mut self, i: usize, x: f64, y: f64, w: f64, h: f64) {
        self.measure(i, (1.0, 1.0));
        let kids = self.kids(i);
        let point_up = self.param(i, "linDir") != "fromT";
        let aside = self.get(i, "pyraAcctRatio").unwrap_or(0.0).clamp(0.0, 0.8);
        let (level, around, words) = (self.param(i, "pyraLvlNode"), self.param(i, "pyraAcctBkgdNode"), self.param(i, "pyraAcctTxNode"));
        let before = self.param(i, "pyraAcctPos") == "bef";
        let whole = w * (1.0 - aside);
        let left = if before { x + w - whole } else { x };
        let share = |l: &Self, c: usize| {
            l.kids(c)
                .iter()
                .find(|k| l.nodes.get(**k).is_some_and(|n| n.name == level))
                .and_then(|k| l.custom(*k, "custScaleY"))
                .unwrap_or(1.0)
                .max(1e-3)
        };
        let sum: f64 = kids.iter().map(|c| share(self, *c)).sum::<f64>().max(1e-6);
        let mut at = 0.0;
        for c in kids {
            let step = h * share(self, c) / sum;
            // How wide the pyramid is at the upper and at the lower edge of the step.
            let (from, to) = (at / h.max(1e-6), (at + step) / h.max(1e-6));
            let (upper, lower) = if point_up { (from * whole, to * whole) } else { ((1.0 - from) * whole, (1.0 - to) * whole) };
            let cw = upper.max(lower);
            self.resize(c, w, step);
            self.put(c, x, y + at);
            at += step;
            let mid = left + whole / 2.0;
            for k in self.kids(c) {
                let name = self.nodes.get(k).map(|n| n.name).unwrap_or("");
                let edge = f64::midpoint(upper, lower) / 2.0;
                let (l, r) = if name == level {
                    (mid - cw / 2.0, mid + cw / 2.0)
                } else if name == around || name == words {
                    if before { (x, mid - edge) } else { (mid + edge, x + w) }
                } else {
                    // The words on the step.
                    (mid - cw / 2.0, mid + cw / 2.0)
                };
                if let Some(n) = self.nodes.get_mut(k) {
                    n.val.extend([
                        ("l", l - x),
                        ("t", 0.0),
                        ("w", r - l),
                        ("h", step),
                        ("stepAdj", (upper - lower).abs() / 2.0 / cw.min(step).max(1e-6)),
                    ]);
                }
            }
        }
    }
}
