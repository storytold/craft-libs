//! Draws a diagram (SmartArt) from its layout definition. PowerPoint 2007, and some other programs,
//! save a diagram without a drawing of it: only the data, the layout and the colours.
//!
//! The data model already has the *presentation points*: the tree of layout nodes PowerPoint made
//! from the definition. So this needs no expansion of its own: it takes that tree, looks up the node
//! each point was made from, works out its constraints and runs its algorithm.

mod algorithm;
mod shape;
mod text;

#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use craft_xml::{El, Local, value};

/// Points in a millimetre, the unit lengths have in a layout definition.
const MM: f64 = 72.0 / 25.4;
/// Most presentation points drawn.
const MAX_NODES: usize = 2000;
const MAX_DEPTH: usize = 40;
/// Most elements of the layouts looked at to find the nodes the points were made from.
const MAX_LOOKED_AT: usize = 20_000_000;
/// Most XML in the drawings, as [`weigh`] counts it.
const MAX_COPIED: usize = 32 << 20;
/// Most text shown, in bytes. Whoever draws it lays out every letter, which takes hundreds of
/// times that memory.
const MAX_SHOWN: usize = 2 << 20;
/// Font sizes, in points, as DrawingML allows them.
const FONTS: (f64, f64) = (1.0, 4000.0);

/// What is left for what a presentation only shows, all of it together: many points can show the
/// same text, and many frames the same diagram.
pub struct Room {
    looks: Cell<usize>,
    copied: Cell<usize>,
    text: Cell<usize>,
    cut: Cell<bool>,
}

impl Default for Room {
    fn default() -> Self {
        Room { looks: Cell::new(MAX_LOOKED_AT), copied: Cell::new(MAX_COPIED), text: Cell::new(MAX_SHOWN), cut: Cell::new(false) }
    }
}

impl Room {
    /// Has something been left out for want of room?
    pub fn cut(&self) -> bool {
        self.cut.get()
    }
    /// Take from `left` what `count` needs; when it needs more, nothing is left after it.
    fn take(&self, left: &Cell<usize>, count: impl FnOnce(usize) -> Option<usize>) -> bool {
        let rest = count(left.get());
        left.set(rest.unwrap_or(0));
        self.cut.set(self.cut.get() || rest.is_none());
        rest.is_some()
    }
    /// Is there room to copy `e` into a drawing?
    fn copy(&self, e: &El) -> bool {
        self.take(&self.copied, |left| weigh(e, left))
    }
    /// Is there room to show the text in `e`?
    pub fn show(&self, e: &El) -> bool {
        self.take(&self.text, |left| spell(e, left))
    }
}

/// One shape of the drawing, in points from the corner of the frame.
#[derive(Clone, Debug)]
struct Drawn<'a> {
    /// The presentation point it is for.
    pub point: &'a El,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rot: f64,
    /// The preset outline and its adjustments; "" draws no outline.
    pub geom: String,
    pub adj: Vec<(u32, f64)>,
    /// A line or an outline of its own, in points from the corner of the shape, and whether it is closed.
    pub path: Vec<(f64, f64)>,
    pub closed: bool,
    /// Arrowheads at the start and at the end of an open path.
    pub heads: (bool, bool),
    pub style: String,
    /// Paragraphs: the data point with the text and its level, from 0.
    pub text: Vec<(&'a El, u32)>,
    pub look: TextLook,
}

/// How the text of a node is set.
#[derive(Clone, Debug, Default, PartialEq)]
struct TextLook {
    pub size: f64,
    pub second: f64,
    /// Left, top, right, bottom, in points.
    pub margins: [f64; 4],
    pub anchor: &'static str,
    pub align: &'static str,
    /// The first level with bullets, from 0.
    pub bullets: u32,
    /// It stays level when the shape is turned.
    pub level: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Doc,
    Node,
    Assistant,
    ParTrans,
    SibTrans,
    Pres,
}

struct Point<'a> {
    el: &'a El,
    kind: Kind,
    parent: Option<usize>,
    /// What hangs from it, in order: for each child its transition, itself and the gap after it.
    children: Vec<usize>,
    /// How many levels of nodes hang from it.
    height: usize,
}

/// A layout node of the tree PowerPoint made.
struct Node<'a> {
    point: usize,
    data: Option<usize>,
    def: &'a El,
    name: &'a str,
    parent: Option<usize>,
    children: Vec<usize>,
    alg: &'a str,
    params: HashMap<&'a str, &'a str>,
    shape: Option<&'a El>,
    constraints: Vec<&'a El>,
    rules: Vec<&'a El>,
    text: Vec<(usize, u32)>,
    val: HashMap<&'a str, f64>,
    /// How far up the node that gave each value is: what an ancestor says goes before what a node
    /// says of itself.
    given: HashMap<&'a str, usize>,
    /// Which nodes have the same font size: the constraint that made them equal.
    fonts: (usize, usize),
    /// How much a list that didn't fit made it smaller.
    cut: f64,
    /// How much its text needs the height to grow.
    grow: f64,
    /// Its box already has the size its author scaled it to.
    scaled: (bool, bool),
    /// Its height before its text made it grow.
    raw: f64,
    /// The height its children are measured against, if not its own.
    base: Option<f64>,
    /// The size it had once scaled and grown, not to do it twice.
    done: (f64, f64),
    /// As high as what it holds.
    wraps: bool,
    /// What a connector looks like.
    joint: Option<text::Joint>,
    x: f64,
    y: f64,
    rot: f64,
}

impl<'a> Node<'a> {
    fn param(&self, name: &str) -> &'a str {
        self.params.get(name).copied().unwrap_or("")
    }
    fn w(&self) -> f64 {
        self.val.get("w").copied().unwrap_or(0.0)
    }
    fn h(&self) -> f64 {
        self.val.get("h").copied().unwrap_or(0.0)
    }
}

struct Layout<'a> {
    /// The loops of the layout that others refer to.
    loops: HashMap<&'a str, &'a El>,
    room: &'a Room,
    points: Vec<Point<'a>>,
    nodes: Vec<Node<'a>>,
    /// The size of the whole.
    frame: (f64, f64),
    /// The size each group of equal fonts has come down to.
    sizes: HashMap<(usize, usize), f64>,
    /// The size the text of each group fits in, where that doesn't change the boxes.
    fitted: HashMap<(usize, usize), f64>,
    /// The nodes whose content is too long at the present size of their text, and by how much.
    squeeze: Vec<(usize, f64)>,
    /// Shares a rule has taken a constraint down to.
    eased: HashMap<usize, f64>,
}

/// The search for the layout node a presentation point was made from.
struct Search<'b> {
    /// The node whose child it is.
    i: usize,
    name: &'b str,
    /// The data point it is for.
    ctx: Option<usize>,
    /// Only by the branches that hold.
    choose: bool,
    /// The loops already looked in, which can refer to each other.
    seen: HashSet<*const El>,
}

pub(super) use shape::tree;

/// The shapes of a diagram `w` by `h` points; `None` if it has no presentation points to draw.
fn draw<'a>(data: &'a El, layout: &'a El, w: f64, h: f64, room: &'a Room) -> Option<Vec<Drawn<'a>>> {
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return None;
    }
    let mut l = Layout::open(data, layout, room)?;
    // The text and the boxes depend on each other: lay out, fit the text, and again.
    // Fewer for a very large diagram.
    for _ in 0..(20_000 / l.nodes.len().max(1)).clamp(2, 80) {
        l.lay(w, h);
        if !l.fit_text() {
            break;
        }
    }
    l.lay(w, h);
    Some(l.emit())
}

/// What is left of `room`, in bytes, after a copy of `e`; `None` if it doesn't fit.
fn weigh(e: &El, room: usize) -> Option<usize> {
    let own = 64 + e.name.len() + e.attrs.iter().map(|a| 48 + a.0.len() + a.1.len()).sum::<usize>();
    e.children.iter().try_fold(room.checked_sub(own)?, |left, c| match c {
        craft_xml::Node::El(c) => weigh(c, left),
        craft_xml::Node::Text(t) | craft_xml::Node::CData(t) => left.checked_sub(t.len()),
        _ => Some(left),
    })
}

/// What is left of `room`, in bytes, after the text of `e`. Each element counts a little too, as a
/// line break or an empty paragraph takes room without a letter.
fn spell(e: &El, room: usize) -> Option<usize> {
    e.children.iter().try_fold(room.checked_sub(8)?, |left, c| match c {
        craft_xml::Node::El(c) => spell(c, left),
        craft_xml::Node::Text(t) | craft_xml::Node::CData(t) => left.checked_sub(t.len()),
        _ => Some(left),
    })
}

/// Leave no point under itself, and list them all, each after its parent.
fn top_down(parent: &mut [Option<usize>]) -> Vec<usize> {
    let mut kids: Vec<Vec<usize>> = vec![vec![]; parent.len()];
    for (c, p) in parent.iter().enumerate() {
        if let Some(k) = p.and_then(|p| kids.get_mut(p)) {
            k.push(c);
        }
    }
    let mut seen = vec![false; parent.len()];
    let mut out = Vec::with_capacity(parent.len());
    let tops: Vec<usize> = parent.iter().enumerate().filter(|p| p.1.is_none()).map(|p| p.0).collect();
    for start in tops.into_iter().chain(0..parent.len()) {
        if seen.get(start) != Some(&false) {
            continue;
        }
        // With no top above it there is a circle: open it where it closes.
        let mut at = start;
        let mut here = HashSet::new();
        while let Some(Some(up)) = parent.get(at).copied() {
            if !here.insert(at) {
                if let Some(p) = parent.get_mut(at) {
                    *p = None;
                }
                break;
            }
            at = up;
        }
        let mut stack = vec![at];
        while let Some(p) = stack.pop() {
            if let Some(s) = seen.get_mut(p).filter(|s| !**s) {
                *s = true;
                out.push(p);
                stack.extend(kids.get(p).into_iter().flatten());
            }
        }
    }
    out
}

fn number(e: &El, attr: &str) -> Option<f64> {
    e.attr_local(attr).and_then(value::to_f64).filter(|v| v.is_finite())
}

impl<'a> Layout<'a> {
    fn open(data: &'a El, layout: &'a El, room: &'a Room) -> Option<Layout<'a>> {
        let mut points = vec![];
        let mut by_id = HashMap::new();
        for el in data.child(Local("ptLst"))?.children(Local("pt")) {
            let kind = match el.attr_local("type").unwrap_or("node") {
                "doc" => Kind::Doc,
                "asst" => Kind::Assistant,
                "parTrans" => Kind::ParTrans,
                "sibTrans" => Kind::SibTrans,
                "pres" => Kind::Pres,
                _ => Kind::Node,
            };
            by_id.insert(el.attr_local("modelId")?, points.len());
            points.push(Point { el, kind, parent: None, children: vec![], height: 0 });
        }
        let mut links: Vec<(&str, usize, usize, u32, &El)> = vec![];
        for c in data.child(Local("cxnLst"))?.children(Local("cxn")) {
            let id = |a: &str| c.attr_local(a).and_then(|i| by_id.get(i)).copied();
            if let (Some(from), Some(to)) = (id("srcId"), id("destId")) {
                let ord = c.attr_local("srcOrd").and_then(value::to_u32_lossy).unwrap_or(0);
                links.push((c.attr_local("type").unwrap_or("parOf"), from, to, ord, c));
            }
        }
        links.sort_by_key(|l| (l.1, l.3));
        let mut pres_children: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut shows: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut under = HashSet::new();
        // Each point hangs from one other, the first that claims it.
        let mut parent: Vec<Option<usize>> = vec![None; points.len()];
        let mut hang: Vec<(usize, usize)> = vec![];
        for (kind, from, to, _, c) in &links {
            match *kind {
                "parOf" => {
                    let id = |a: &str| c.attr_local(a).and_then(|i| by_id.get(i)).copied();
                    for p in [id("parTransId"), Some(*to), id("sibTransId")].into_iter().flatten() {
                        if let Some(up) = parent.get_mut(p).filter(|up| up.is_none() && p != *from) {
                            *up = Some(*from);
                            hang.push((p, *from));
                        }
                    }
                }
                "presParOf" => {
                    if from != to && under.insert(*to) {
                        pres_children.entry(*from).or_default().push(*to);
                    }
                }
                "presOf" => shows.entry(*to).or_default().push(*from),
                _ => {}
            }
        }
        let order = top_down(&mut parent);
        for (p, from) in hang {
            if parent.get(p) == Some(&Some(from)) {
                points.get_mut(p)?.parent = Some(from);
                points.get_mut(from)?.children.push(p);
            }
        }
        for p in order.into_iter().rev() {
            let Point { kind, parent, height, .. } = *points.get(p)?;
            if let Some(up) = parent.filter(|_| matches!(kind, Kind::Node | Kind::Assistant)).and_then(|q| points.get_mut(q)) {
                up.height = up.height.max(height + 1);
            }
        }
        let data_of = |p: &Point| p.el.child(Local("prSet")).and_then(|s| s.attr_local("presAssocID")).and_then(|i| by_id.get(i)).copied();
        let top = (0..points.len()).find(|i| {
            points.get(*i).is_some_and(|p| p.kind == Kind::Pres && data_of(p).and_then(|d| points.get(d)).is_some_and(|d| d.kind == Kind::Doc))
                && !under.contains(i)
        })?;
        let def = layout.child(Local("layoutNode"))?;
        let mut loops = HashMap::new();
        for f in layout.find_all(Local("forEach")) {
            if let Some(name) = f.attr_local("name") {
                loops.entry(name).or_insert(f);
            }
        }
        let mut l = Layout {
            loops,
            room,
            points,
            nodes: vec![],
            frame: (0.0, 0.0),
            sizes: HashMap::new(),
            fitted: HashMap::new(),
            squeeze: vec![],
            eased: HashMap::new(),
        };
        l.add(top, def, None, &pres_children, &shows, &data_of, 0);
        Some(l)
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        point: usize,
        def: &'a El,
        parent: Option<usize>,
        pres: &HashMap<usize, Vec<usize>>,
        shows: &HashMap<usize, Vec<usize>>,
        data_of: &dyn Fn(&Point) -> Option<usize>,
        depth: usize,
    ) {
        if self.nodes.len() >= MAX_NODES || depth > MAX_DEPTH {
            self.room.cut.set(true);
            return;
        }
        let Some(p) = self.points.get(point) else { return };
        let data = data_of(p);
        let mut text: Vec<(usize, u32)> = vec![];
        let mut shown = HashSet::new();
        for t in shows.get(&point).into_iter().flatten().filter(|t| shown.insert(**t)) {
            let Some(p) = self.points.get(*t) else { continue };
            if p.el.child(Local("t")).is_some_and(|t| !self.room.show(t)) {
                break;
            }
            text.push((*t, self.depth(*t) as u32));
        }
        // In the order of the outline, whatever the order of the links.
        text.sort_by_cached_key(|(t, _)| self.outline_order(*t));
        let least = text.iter().map(|t| t.1).min().unwrap_or(0);
        text.iter_mut().for_each(|t| t.1 -= least);
        let i = self.nodes.len();
        self.nodes.push(Node {
            point,
            data,
            def,
            name: def.attr_local("name").unwrap_or(""),
            parent,
            children: vec![],
            alg: "",
            params: HashMap::new(),
            shape: None,
            constraints: vec![],
            rules: vec![],
            text,
            val: HashMap::new(),
            given: HashMap::new(),
            fonts: (0, i),
            cut: 1.0,
            grow: 1.0,
            scaled: (false, false),
            raw: f64::NAN,
            base: None,
            done: (f64::NAN, f64::NAN),
            wraps: false,
            joint: None,
            x: 0.0,
            y: 0.0,
            rot: 0.0,
        });
        if let Some(n) = parent.and_then(|p| self.nodes.get_mut(p)) {
            n.children.push(i);
        }
        self.read_def(i, def, 0);
        for c in pres.get(&point).cloned().unwrap_or_default() {
            let Some(p) = self.points.get(c) else { continue };
            let Some(name) = p.el.child(Local("prSet")).and_then(|s| s.attr_local("presName")) else { continue };
            let ctx = data_of(p);
            let find = |choose| self.find_def(def, &mut Search { i, name, ctx, choose, seen: HashSet::new() }, 0);
            let found = find(true).or_else(|| find(false));
            if let Some(d) = found {
                self.add(c, d, Some(i), pres, shows, data_of, depth + 1);
            }
        }
    }

    fn depth(&self, mut p: usize) -> usize {
        let mut n = 0;
        while let Some(q) = self.points.get(p).and_then(|x| x.parent) {
            n += 1;
            p = q;
            if n > MAX_DEPTH {
                break;
            }
        }
        n
    }

    fn outline_order(&self, p: usize) -> Vec<usize> {
        let mut out = vec![];
        let mut at = p;
        while let Some(q) = self.points.get(at).and_then(|x| x.parent) {
            out.push(self.points.get(q).and_then(|x| x.children.iter().position(|c| *c == at)).unwrap_or(0));
            at = q;
            if out.len() > MAX_DEPTH {
                break;
            }
        }
        out.reverse();
        out
    }

    /// What `def` says of node `i` itself, by the branches that hold for it.
    fn read_def(&mut self, i: usize, def: &'a El, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for e in def.elements() {
            match e.local() {
                "alg" => {
                    if let Some(n) = self.nodes.get_mut(i) {
                        n.alg = e.attr_local("type").unwrap_or("");
                        n.params = e.children(Local("param")).filter_map(|p| Some((p.attr_local("type")?, p.attr_local("val")?))).collect();
                    }
                }
                "shape" => {
                    if let Some(n) = self.nodes.get_mut(i) {
                        n.shape = Some(e);
                    }
                }
                "constrLst" => {
                    if let Some(n) = self.nodes.get_mut(i) {
                        n.constraints.extend(e.children(Local("constr")));
                    }
                }
                "ruleLst" => {
                    if let Some(n) = self.nodes.get_mut(i) {
                        n.rules.extend(e.children(Local("rule")));
                    }
                }
                "choose" => {
                    let ctx = self.nodes.get(i).and_then(|n| n.data);
                    if let Some(b) = self.branch(i, e, ctx) {
                        self.read_def(i, b, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    /// The layout node called `name` that a child of node `i` is made from.
    fn find_def(&self, body: &'a El, s: &mut Search, depth: usize) -> Option<&'a El> {
        if depth > 12 {
            return None;
        }
        for e in body.elements() {
            if !self.room.take(&self.room.looks, |left| left.checked_sub(1)) {
                return None;
            }
            let found = match e.local() {
                "layoutNode" => (e.attr_local("name") == Some(s.name)).then_some(e),
                "forEach" => {
                    let to = e.attr_local("ref").filter(|r| !r.is_empty());
                    let e = to.and_then(|r| self.loops.get(r)).copied().unwrap_or(e);
                    if s.seen.insert(std::ptr::from_ref(e)) { self.find_def(e, s, depth + 1) } else { None }
                }
                "choose" if s.choose => {
                    // Outside a loop a choice is about the node; inside, about what it goes over.
                    let at = if depth == 0 { self.nodes.get(s.i).and_then(|n| n.data) } else { s.ctx };
                    self.branch(s.i, e, at).and_then(|b| self.find_def(b, s, depth + 1))
                }
                "choose" => e.elements().find_map(|b| self.find_def(b, s, depth + 1)),
                _ => None,
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    fn branch(&self, i: usize, choose: &'a El, ctx: Option<usize>) -> Option<&'a El> {
        choose.elements().find(|b| match b.local() {
            "if" => self.holds(i, b, ctx),
            "else" => true,
            _ => false,
        })
    }

    fn holds(&self, i: usize, cond: &El, ctx: Option<usize>) -> bool {
        let func = cond.attr_local("func").unwrap_or("");
        let (op, val) = (cond.attr_local("op").unwrap_or("equ"), cond.attr_local("val").unwrap_or(""));
        if func == "var" {
            let is = self.var(i, cond.attr_local("arg").unwrap_or(""));
            return (is == val) == (op != "neq");
        }
        let set = ctx.map(|c| self.axis(c, cond)).unwrap_or_default();
        let first = set.first().copied().or(ctx).unwrap_or(0);
        let place = |rev: bool| {
            let same: Vec<usize> = match self.points.get(first).and_then(|p| p.parent).and_then(|q| self.points.get(q)) {
                Some(q) => q.children.iter().copied().filter(|c| self.is_node(*c)).collect(),
                None => vec![first],
            };
            let at = same.iter().position(|c| *c == first).unwrap_or(0);
            if rev { same.len() - at } else { at + 1 }
        };
        let n = match func {
            "cnt" => set.len(),
            "pos" => place(false),
            "revPos" => place(true),
            "posEven" => usize::from(place(false).is_multiple_of(2)),
            "posOdd" => place(false) % 2,
            "depth" => self.depth(first),
            "maxDepth" => set.iter().chain(ctx.iter()).filter_map(|p| self.points.get(*p)).map(|p| p.height).max().unwrap_or(0),
            _ => return false,
        } as f64;
        let v = value::to_f64(val).unwrap_or(0.0);
        match op {
            "equ" => n == v,
            "neq" => n != v,
            "gt" => n > v,
            "lt" => n < v,
            "gte" => n >= v,
            "lte" => n <= v,
            _ => false,
        }
    }

    fn is_node(&self, p: usize) -> bool {
        self.points.get(p).is_some_and(|p| matches!(p.kind, Kind::Node | Kind::Assistant))
    }

    /// A variable of the layout (its direction, the branch style), as the nearest node has it.
    fn var(&self, i: usize, name: &str) -> &'a str {
        let mut at = Some(i);
        while let Some(n) = at.and_then(|k| self.nodes.get(k)) {
            let set = self.points.get(n.point).and_then(|p| p.el.child(Local("prSet"))).and_then(|s| s.child(Local("presLayoutVars")));
            if let Some(v) = set.and_then(|s| s.child(Local(name))) {
                return v.attr_local("val").unwrap_or(match name {
                    "dir" => "norm",
                    "hierBranch" => "std",
                    _ => "",
                });
            }
            // A branch is of its own node.
            if name == "hierBranch" && self.points.get(n.point).is_some_and(|_| n.alg == "hierRoot") {
                break;
            }
            at = n.parent;
        }
        match name {
            "dir" => "norm",
            "hierBranch" => "std",
            _ => "",
        }
    }

    /// The points a condition goes over, from `from`.
    fn axis(&self, from: usize, cond: &El) -> Vec<usize> {
        let list = |a: &str| cond.attr_local(a).unwrap_or("").split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let (axes, kinds, st, cnt) = (list("axis"), list("ptType"), list("st"), list("cnt"));
        let int = |v: &[String], k: usize, d: i64| v.get(k).and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
        let mut set = vec![from];
        for (k, axis) in axes.iter().enumerate() {
            let kind = kinds.get(k).map(String::as_str).unwrap_or("all");
            let mut next = vec![];
            for p in set {
                let mut got: Vec<usize> = self.step(p, axis).into_iter().filter(|q| self.of_type(*q, kind)).collect();
                let start = int(&st, k, 1).saturating_sub(1).max(0) as usize;
                got = got.split_off(start.min(got.len()));
                let n = int(&cnt, k, 0);
                if n > 0 {
                    got.truncate(n as usize);
                }
                next.extend(got.into_iter().take(MAX_NODES.saturating_sub(next.len())));
                if next.len() >= MAX_NODES {
                    break;
                }
            }
            set = next;
        }
        set
    }

    fn step(&self, p: usize, axis: &str) -> Vec<usize> {
        let kids = |p: usize| self.points.get(p).map(|x| x.children.clone()).unwrap_or_default();
        let parent = self.points.get(p).and_then(|x| x.parent);
        let des = |p: usize| {
            let mut out = vec![];
            let mut stack: Vec<usize> = kids(p).into_iter().take(MAX_NODES).rev().collect();
            while let Some(q) = stack.pop() {
                out.push(q);
                if out.len() >= MAX_NODES {
                    break;
                }
                stack.extend(kids(q).into_iter().take(MAX_NODES).rev());
            }
            out
        };
        let sibs = |after: bool| {
            let all = parent.map(kids).unwrap_or_default();
            let at = all.iter().position(|c| *c == p).unwrap_or(0);
            if after { all.into_iter().skip(at + 1).collect() } else { all.into_iter().take(at).rev().collect::<Vec<_>>() }
        };
        let ancestors = || {
            let mut out = vec![];
            let mut at = parent;
            while let Some(q) = at {
                out.push(q);
                if out.len() > MAX_DEPTH {
                    break;
                }
                at = self.points.get(q).and_then(|x| x.parent);
            }
            out
        };
        match axis {
            "self" => vec![p],
            "ch" => kids(p),
            "des" => des(p),
            "desOrSelf" => std::iter::once(p).chain(des(p)).collect(),
            "par" => parent.into_iter().collect(),
            "ancst" => ancestors(),
            "ancstOrSelf" => std::iter::once(p).chain(ancestors()).collect(),
            "followSib" | "follow" => sibs(true),
            "precedSib" | "preced" => sibs(false),
            "root" => ancestors().last().copied().or(Some(p)).into_iter().collect(),
            _ => vec![],
        }
    }

    fn of_type(&self, p: usize, kind: &str) -> bool {
        let Some(k) = self.points.get(p).map(|p| p.kind) else { return false };
        match kind {
            "all" | "" => true,
            "doc" => k == Kind::Doc,
            "node" => matches!(k, Kind::Node | Kind::Assistant),
            "norm" => k == Kind::Node,
            "nonNorm" => k != Kind::Node,
            "asst" => k == Kind::Assistant,
            "nonAsst" => k != Kind::Assistant,
            "parTrans" => k == Kind::ParTrans,
            "sibTrans" => k == Kind::SibTrans,
            "pres" => k == Kind::Pres,
            _ => false,
        }
    }

    // Constraints.

    fn descendants(&self, i: usize) -> Vec<usize> {
        let kids = |k: usize| self.nodes.get(k).map(|n| n.children.clone()).unwrap_or_default();
        let mut out = vec![];
        let mut stack: Vec<usize> = kids(i).into_iter().rev().collect();
        while let Some(k) = stack.pop() {
            out.push(k);
            stack.extend(kids(k).into_iter().rev());
        }
        out
    }

    fn targets(&self, i: usize, whom: Option<&str>, name: Option<&str>, kind: Option<&str>) -> Vec<usize> {
        let all = match whom.unwrap_or("self") {
            "ch" => self.nodes.get(i).map(|n| n.children.clone()).unwrap_or_default(),
            "des" => self.descendants(i),
            _ => return vec![i],
        };
        let name = name.filter(|n| !n.is_empty());
        let kind = kind.filter(|k| !matches!(*k, "" | "all"));
        all.into_iter()
            .filter(|k| {
                self.nodes
                    .get(*k)
                    .is_some_and(|n| name.is_none_or(|x| x == n.name) && kind.is_none_or(|x| n.data.is_some_and(|d| self.of_type(d, x))))
            })
            .collect()
    }

    /// A value of a node: one it was given, or one that follows from those.
    fn get(&self, i: usize, what: &str) -> Option<f64> {
        let n = self.nodes.get(i)?;
        if what == "primFontSz" || (what == "secFontSz" && !n.val.contains_key(what)) {
            return Some(self.font(i));
        }
        if let Some(v) = n.val.get(what) {
            return Some(*v);
        }
        let g = |k: &str| n.val.get(k).copied();
        let or_parent = |k: &str| g(k).or_else(|| n.parent.and_then(|p| self.get(p, k)));
        match what {
            "w" | "h" => {
                let (from, to) = if what == "w" { (g("l"), g("r")) } else { (g("t"), g("b")) };
                from.zip(to).map(|(a, b)| b - a).or_else(|| or_parent(what))
            }
            "l" => g("r").map(|r| r - g("w").unwrap_or(0.0)).or_else(|| g("ctrX").map(|c| c - g("w").unwrap_or(0.0) / 2.0)).or(Some(0.0)),
            "t" => g("b").map(|r| r - g("h").unwrap_or(0.0)).or_else(|| g("ctrY").map(|c| c - g("h").unwrap_or(0.0) / 2.0)).or(Some(0.0)),
            "r" => Some(self.get(i, "l")? + or_parent("w")?),
            "b" => Some(self.get(i, "t")? + or_parent("h")?),
            "ctrX" => Some(self.get(i, "l")? + or_parent("w")? / 2.0),
            "ctrY" => Some(self.get(i, "t")? + or_parent("h")? / 2.0),
            _ => Some(0.0),
        }
    }

    /// Make the other side of `t` smaller with the side `what`, where the layout says they are equal.
    fn tie(&mut self, i: usize, t: usize, what: &str, most: f64) {
        let other = if what == "w" { "h" } else { "w" };
        let Some(name) = self.nodes.get(t).map(|n| n.name) else { return };
        let same = |c: &El| {
            c.attr_local("type") == Some(what)
                && c.attr_local("refType") == Some(other)
                && c.attr_local("op") == Some("equ")
                && number(c, "fact").unwrap_or(1.0) == 1.0
                && c.attr_local("forName") == Some(name)
                && c.attr_local("refForName") == Some(name)
        };
        if self.nodes.get(i).is_some_and(|n| n.constraints.iter().any(|c| same(c)))
            && let Some(v) = self.nodes.get_mut(t).and_then(|n| n.val.get_mut(other))
        {
            *v = v.min(most);
        }
    }

    fn level(&self, i: usize) -> usize {
        std::iter::successors(self.nodes.get(i), |n| n.parent.and_then(|p| self.nodes.get(p))).count()
    }

    /// The font size of a node, in points.
    fn font(&self, i: usize) -> f64 {
        let Some(n) = self.nodes.get(i) else { return 0.0 };
        let most = n.val.get("primFontSz").copied().unwrap_or(65.0).clamp(FONTS.0, FONTS.1);
        most.min(self.sizes.get(&n.fonts).copied().unwrap_or(f64::MAX))
    }

    /// The size its text is set in.
    fn shown(&self, i: usize) -> f64 {
        let fit = self.nodes.get(i).and_then(|n| self.fitted.get(&n.fonts)).copied().unwrap_or(f64::MAX);
        self.font(i).min(fit)
    }

    /// Work out the constraints of node `i`. `scale` shrinks the lengths taken from its own width
    /// and its own height, `own` allows only the size of the node itself.
    fn constrain(&mut self, i: usize, scale: (f64, f64), own: bool) {
        let list = self.nodes.get(i).map(|n| n.constraints.clone()).unwrap_or_default();
        let level = self.level(i);
        for c in &list {
            let Some(what) = c.attr_local("type") else { continue };
            let whom = c.attr_local("for");
            let itself = matches!(whom, None | Some("" | "self"));
            let font = itself && what.ends_with("FontSz");
            if own != (itself && matches!(what, "w" | "h")) && !font {
                continue;
            }
            let op = c.attr_local("op").unwrap_or("none");
            let to = self.targets(i, whom, c.attr_local("forName"), c.attr_local("ptType"));
            // Two limits that say the same only repeat what the value is, where it is that already.
            let twin = |o: &str| {
                let alike = ["type", "for", "forName", "ptType", "refType", "refFor", "refForName", "refPtType", "fact", "val"];
                list.iter().any(|d| d.attr_local("op") == Some(o) && alike.iter().all(|a| c.attr_local(a) == d.attr_local(a)))
            };
            let twin = (op == "lte" && twin("gte")) || (op == "gte" && twin("lte"));
            let from = c.attr_local("refType").filter(|r| !matches!(*r, "" | "none"));
            let val = c.attr_local("val");
            if from.is_none() && val == Some("INF") {
                for t in to {
                    if let Some(n) = self.nodes.get_mut(t) {
                        n.wraps |= what == "h";
                    }
                }
                continue;
            }
            // Without a value it says that they are equal, not how large.
            if from.is_none() && op == "equ" && val.is_none() && what != "primFontSz" {
                continue;
            }
            let v = match from {
                Some(r) => self.referred(i, c, what, r, if itself { (1.0, 1.0) } else { scale }),
                None => Some(stated(c, what)),
            };
            let Some(v) = v else { continue };
            if !v.is_finite() {
                continue;
            }
            for t in to {
                if twin && self.get(t, what).is_some_and(|x| (x - v).abs() <= 1e-6 * v.abs().max(1.0)) {
                    continue;
                }
                self.apply(i, t, c, v, level);
            }
        }
    }

    /// The value of constraint `c` of node `i` for `what`, taken from the `r` of another node.
    fn referred(&self, i: usize, c: &El, what: &str, r: &str, scale: (f64, f64)) -> Option<f64> {
        let fact = self.eased.get(&(std::ptr::from_ref::<El>(c) as usize)).copied().or_else(|| number(c, "fact")).unwrap_or(1.0);
        let whom = c.attr_local("refFor");
        let first = self.targets(i, whom, c.attr_local("refForName"), c.attr_local("refPtType")).first().copied()?;
        let v = if r == "primFontSz" && what.ends_with("FontSz") { self.shown(first) } else { self.get(first, r)? };
        let f = match r {
            "w" if first == i => scale.0,
            "h" if first == i => scale.1,
            _ => 1.0,
        };
        let unit = match (r.ends_with("FontSz"), what.ends_with("Marg")) {
            // A length from a font size: so many millimetres for each point.
            (true, false) if !what.ends_with("FontSz") => MM,
            // And a margin, in points, from a length in millimetres.
            (false, true) if !r.ends_with("Marg") => 1.0 / MM,
            _ => 1.0,
        };
        Some(v * fact * f * unit)
    }

    /// Give node `t` the value `v` of constraint `c`, which node `i` at `level` states.
    fn apply(&mut self, i: usize, t: usize, c: &'a El, v: f64, level: usize) {
        let Some(what) = c.attr_local("type") else { return };
        let op = c.attr_local("op").unwrap_or("none");
        let free = c.attr_local("refType").is_none_or(|r| matches!(r, "" | "none"));
        // One side tied to the other stays so: a limit on one is on both.
        if op == "lte" && matches!(what, "w" | "h") {
            self.tie(i, t, what, v);
        }
        // A limit holds for what the node has without a value of its own, too.
        let had = if matches!(op, "lte" | "gte") && matches!(what, "w" | "h") { self.get(t, what) } else { None };
        let Some(n) = self.nodes.get_mut(t) else { return };
        match op {
            "lte" => {
                let e = n.val.entry(what).or_insert(had.unwrap_or(v));
                *e = e.min(v);
            }
            "gte" => {
                let e = n.val.entry(what).or_insert(had.unwrap_or(v));
                *e = e.max(v);
            }
            _ if n.given.get(what).is_some_and(|g| *g < level) => {}
            _ => {
                // A size with no value is only a start.
                let start = free && c.attr_local("val").is_none() && matches!(what, "w" | "h");
                n.given.insert(what, if start { usize::MAX } else { level });
                n.val.insert(what, v);
                if what == "primFontSz" && free {
                    n.fonts = if op == "equ" { (std::ptr::from_ref::<El>(c) as usize, i) } else { (0, t) };
                }
            }
        }
    }
}

/// The value constraint `c` states itself for `what`: a length in millimetres, or a plain number.
fn stated(c: &El, what: &str) -> f64 {
    let v = number(c, "val");
    match what {
        "w" | "h" | "l" | "t" | "r" | "b" | "ctrX" | "ctrY" | "sp" | "sibSp" | "diam" | "connDist" | "begPad" | "endPad" => v.unwrap_or(0.0) * MM,
        "primFontSz" if c.attr_local("val").is_none() => 65.0,
        _ => v.unwrap_or(0.0),
    }
}
