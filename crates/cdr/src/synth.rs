//! Synthetic drawings for tests and fuzz seeds, built from the layouts in `PROVENANCE.md`. Not a
//! `.cdr` writer: nothing checks that other programs open these files.

use std::io::Write as _;

/// A chunk or a list, before it is laid out.
#[derive(Clone, Debug)]
pub enum Node {
    Chunk([u8; 4], Vec<u8>),
    List([u8; 4], Vec<Node>),
}

pub fn chunk(id: &[u8; 4], data: Vec<u8>) -> Node {
    Node::Chunk(*id, data)
}

pub fn list(form: &[u8; 4], children: Vec<Node>) -> Node {
    Node::List(*form, children)
}

fn put(out: &mut Vec<u8>, id: &[u8; 4], size: u32, body: &[u8], len: usize) {
    out.extend(id);
    out.extend(size.to_le_bytes());
    out.extend(body);
    if len % 2 == 1 {
        out.push(0);
    }
}

/// `n` laid out with real sizes.
pub fn plain(n: &Node) -> Vec<u8> {
    let mut out = Vec::new();
    match n {
        Node::Chunk(id, data) => put(&mut out, id, data.len() as u32, data, data.len()),
        Node::List(form, kids) => {
            let mut body = form.to_vec();
            body.extend(kids.iter().flat_map(plain));
            put(&mut out, b"LIST", body.len() as u32, &body, body.len());
        }
    }
    out
}

/// `n` laid out for a compressed stream: each size field is an index into `pool`.
fn pooled(n: &Node, pool: &mut Vec<u32>) -> Vec<u8> {
    let mut out = Vec::new();
    let (id, body) = match n {
        Node::Chunk(id, data) => (*id, data.clone()),
        Node::List(form, kids) => {
            let mut body = form.to_vec();
            for k in kids {
                body.extend(pooled(k, pool));
            }
            (*b"LIST", body)
        }
    };
    let index = pool.len() as u32;
    pool.push(body.len() as u32);
    put(&mut out, &id, index, &body, body.len());
    out
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// A `LIST cmpr` holding `children` (R3).
pub fn cmpr(children: &[Node]) -> Node {
    let mut pool = Vec::new();
    let stream: Vec<u8> = children.iter().flat_map(|c| pooled(c, &mut pool)).collect();
    let sizes: Vec<u8> = pool.iter().flat_map(|s| s.to_le_bytes()).collect();
    let block = |raw: &[u8]| {
        let mut b = b"CPng".to_vec();
        b.extend([1, 0, 4, 0]);
        b.extend(zlib(raw));
        b
    };
    let (b1, b2) = (block(&stream), block(&sizes));
    let mut body = Vec::new();
    for (c, u) in [(b1.len(), stream.len()), (b2.len(), sizes.len())] {
        body.extend((c as u32).to_le_bytes());
        body.extend((u as u32).to_le_bytes());
    }
    body.extend(b1);
    body.extend(b2);
    Node::Chunk(*b"LIST", [b"cmpr".to_vec(), body].concat())
}

/// The form type letter of `version` (hundreds) (R1).
pub fn form(version: u16) -> [u8; 4] {
    let n = (version / 100) as u8;
    let c = match n {
        // Version 3 has a space where later versions have their character.
        3 => b' ',
        0..=9 => b'0' + n,
        10..=17 => b'A' + n - 10,
        _ => b'J' + n - 18,
    };
    [b'C', b'D', b'R', c]
}

/// A RIFF file of `version` holding `children`.
pub fn riff(version: u16, children: &[Node]) -> Vec<u8> {
    let mut body = form(version).to_vec();
    for c in children {
        body.extend(match c {
            // A prebuilt `LIST cmpr` carries its own form type.
            Node::Chunk(id, data) if id == b"LIST" => {
                let mut o = Vec::new();
                put(&mut o, id, data.len() as u32, data, data.len());
                o
            }
            _ => plain(c),
        });
    }
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

/// Field writers for one version.
#[derive(Clone, Copy, Debug)]
pub struct V(pub u16);

impl V {
    pub fn short(self) -> bool {
        self.0 < 600
    }

    pub fn word(self, v: usize) -> Vec<u8> {
        if self.short() { (v as u16).to_le_bytes().to_vec() } else { (v as u32).to_le_bytes().to_vec() }
    }

    /// Rectangle coordinates of `w` × `h` points with corners of `radius` points: coordinates
    /// before version 15 (R15), from 15 f64 sizes and radii as shares of half the shorter side
    /// (R29).
    pub fn rect(self, w: f64, h: f64, radius: f64) -> Vec<u8> {
        if self.0 < 1500 {
            let n = if self.0 >= 900 { 4 } else { 1 };
            let mut out = [self.coord(w), self.coord(h)].concat();
            for _ in 0..n {
                out.extend(self.coord(radius));
            }
            return out;
        }
        let units = |pt: f64| pt / 72.0 * 254_000.0;
        let mut out = Vec::new();
        for v in [units(w), units(h), 1.0, 1.0] {
            out.extend(v.to_le_bytes());
        }
        out.extend([0; 8]);
        let share = radius / (w.abs().min(h.abs()) / 2.0);
        for k in 0..4 {
            if k > 0 {
                out.extend([0; 16]);
            }
            out.extend(share.to_le_bytes());
        }
        out
    }

    /// A length in points as a coordinate.
    pub fn coord(self, pt: f64) -> Vec<u8> {
        if self.short() {
            ((pt / 72.0 * 1000.0).round() as i16).to_le_bytes().to_vec()
        } else {
            ((pt / 72.0 * 254_000.0).round() as i32).to_le_bytes().to_vec()
        }
    }

    pub fn angle(self, deg: f64) -> Vec<u8> {
        if self.short() { ((deg * 10.0).round() as i16).to_le_bytes().to_vec() } else { ((deg * 1_000_000.0).round() as i32).to_le_bytes().to_vec() }
    }

    /// A `loda` record of object type `kind` (R6): header, arguments, offsets, then the types in
    /// reverse.
    pub fn loda(self, kind: u32, args: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let w = if self.short() { 2 } else { 4 };
        let head = 5 * w;
        let mut body: Vec<u8> = Vec::new();
        let mut offsets = Vec::new();
        for (_, a) in args {
            offsets.push(head + body.len());
            body.extend(a);
        }
        offsets.push(head + body.len());
        let offsets_at = head + body.len();
        let types_at = offsets_at + offsets.len() * w;
        let total = types_at + args.len() * w;
        let mut out = Vec::new();
        for f in [total, args.len(), offsets_at, types_at, kind as usize] {
            out.extend(self.word(f));
        }
        out.extend(body);
        for o in offsets {
            out.extend(self.word(o));
        }
        for (t, _) in args.iter().rev() {
            out.extend(self.word(*t as usize));
        }
        out
    }

    /// A `trfd` of `matrices` `[a, b, c, d, e, f]` with offsets in points (R8); before version 5
    /// each matrix is in fixed point (R37).
    pub fn trfd(self, matrices: &[[f64; 6]]) -> Vec<u8> {
        let w = if self.short() { 2 } else { 4 };
        let head = 3 * w;
        let table = head;
        let mut entries = Vec::new();
        let mut offsets = Vec::new();
        // The table holds one offset more than the entries: the record's end (R51).
        let first = table + (matrices.len() + 1) * w;
        for m in matrices {
            offsets.push(first + entries.len());
            if self.0 >= 1300 {
                entries.extend([0; 8]);
            }
            entries.extend(8u16.to_le_bytes());
            if !self.short() {
                entries.extend([0; 6]);
            }
            if self.0 < 500 {
                entries.extend(fixed_matrix(m));
                continue;
            }
            let unit = if self.short() { 1000.0 / 72.0 } else { 254_000.0 / 72.0 };
            let [a, b, c, d, e, f] = *m;
            for v in [a, c, e * unit, b, d, f * unit] {
                entries.extend(v.to_le_bytes());
            }
        }
        offsets.push(first + entries.len());
        let mut out = Vec::new();
        for f in [first + entries.len(), matrices.len(), table] {
            out.extend(self.word(f));
        }
        for o in offsets {
            out.extend(self.word(o));
        }
        out.extend(entries);
        out
    }

    /// A `trfd` of `before` matrices, an extrusion entry (R120) holding `record` and `after`
    /// matrices, in that file order. `record` starts at the u32 1300 of the record, as
    /// [`ExtrudeSettings::record`] gives it.
    pub fn trfd_extrusion(self, before: &[[f64; 6]], record: &[u8], after: &[[f64; 6]]) -> Vec<u8> {
        let matrix = |m: &[f64; 6]| -> Vec<u8> {
            let mut out = Vec::new();
            if self.0 >= 1300 {
                out.extend([0; 8]);
            }
            out.extend(8u16.to_le_bytes());
            if !self.short() {
                out.extend([0; 6]);
            }
            if self.0 < 500 {
                out.extend(fixed_matrix(m));
            } else {
                let unit = if self.short() { 1000.0 / 72.0 } else { 254_000.0 / 72.0 };
                let [a, b, c, d, e, f] = *m;
                for v in [a, c, e * unit, b, d, f * unit] {
                    out.extend(v.to_le_bytes());
                }
            }
            out
        };
        let effect = |record: &[u8]| -> Vec<u8> {
            let mut out = Vec::new();
            if self.0 >= 1300 {
                out.extend([0; 8]);
            }
            out.extend(4u16.to_le_bytes());
            if !self.short() {
                out.extend([0; 6]);
            }
            out.extend(record);
            out
        };
        let w = if self.short() { 2 } else { 4 };
        let table = 3 * w;
        let count = before.len() + 1 + after.len();
        let first = table + (count + 1) * w;
        let mut entries = Vec::new();
        let mut offsets = Vec::new();
        for m in before {
            offsets.push(first + entries.len());
            entries.extend(matrix(m));
        }
        offsets.push(first + entries.len());
        entries.extend(effect(record));
        for m in after {
            offsets.push(first + entries.len());
            entries.extend(matrix(m));
        }
        offsets.push(first + entries.len());
        let mut out = Vec::new();
        for f in [first + entries.len(), count, table] {
            out.extend(self.word(f));
        }
        for o in offsets {
            out.extend(self.word(o));
        }
        out.extend(entries);
        out
    }

    /// A curve's point list (R16).
    pub fn points(self, pts: &[(f64, f64, u8)]) -> Vec<u8> {
        let mut out = (pts.len() as u32).to_le_bytes().to_vec();
        for (x, y, _) in pts {
            out.extend(self.coord(*x));
            out.extend(self.coord(*y));
        }
        out.extend(pts.iter().map(|p| p.2));
        out
    }

    /// A uniform fill record (R11) of 12-byte color `color`.
    pub fn fill(self, id: u32, color: &[u8; 12]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        if self.0 >= 1300 {
            let mut props = vec![1];
            props.extend(12u32.to_le_bytes());
            props.extend(color);
            props.extend([0, 0, 0, 0, 0]);
            let mut solid = 1300u32.to_le_bytes().to_vec();
            solid.extend((props.len() as u32).to_le_bytes());
            solid.extend(props);
            let mut body = 1u16.to_le_bytes().to_vec();
            body.extend(solid);
            out.extend(1300u32.to_le_bytes());
            out.extend((body.len() as u32).to_le_bytes());
            out.extend(body);
        } else {
            out.extend(1u16.to_le_bytes());
            out.extend([0, 0]);
            out.extend(color);
        }
        out
    }

    /// A fill record of tiles (R89), of a version from 6: a two-color pattern when `colors` gives
    /// the color of its 0 bits and of its 1 bits, otherwise a texture.
    pub fn tiles(self, id: u32, t: Tile, colors: Option<[[u8; 12]; 2]>) -> Vec<u8> {
        let tagged = self.0 >= 1300;
        let record = |body: Vec<u8>| [&1300u32.to_le_bytes()[..], &(body.len() as u32).to_le_bytes(), &body].concat();
        let tile = t.bytes();
        let (kind, body) = match colors {
            Some(colors) => {
                let mut body = t.picture.to_le_bytes().to_vec();
                body.extend(tile);
                body.push(0);
                for c in &colors {
                    if tagged {
                        body.extend(properties(c, None));
                    } else {
                        body.extend(c);
                    }
                }
                (7u16, if tagged { record(body) } else { [vec![0; 2], body].concat() })
            }
            None => {
                let mut body = if tagged { Vec::new() } else { vec![0, 0, 0xfe, 0xff, 0xff, 0xff] };
                body.extend(tile);
                body.resize(body.len() + if tagged { 17 } else { 21 }, 0);
                body.extend(t.picture.to_le_bytes());
                if tagged {
                    // A record tagged 1600 comes before the one with the tile.
                    let mut inner = 1600u32.to_le_bytes().to_vec();
                    inner.extend(16u32.to_le_bytes());
                    inner.extend([0; 16]);
                    inner.extend(record(body));
                    body = record(inner);
                }
                (11, body)
            }
        };
        let body = [&kind.to_le_bytes()[..], &body].concat();
        let mut out = id.to_le_bytes().to_vec();
        out.extend(if tagged { record(body) } else { body });
        out
    }

    /// A color bitmap's fill record (R89), of a version from 13, whose 36 bytes hold the tile `t`
    /// themselves.
    pub fn bitmap_fill(self, id: u32, t: Tile) -> Vec<u8> {
        let head = |tag: u32, len: usize| [tag.to_le_bytes(), (len as u32).to_le_bytes()].concat();
        let tile = [&t.bytes()[..], &[0; 17], &t.picture.to_le_bytes()].concat();
        let body = [&9u16.to_le_bytes()[..], &head(1600, 16), &[0; 16], &head(1300, tile.len()), &tile, &[0; 6]].concat();
        [&id.to_le_bytes()[..], &head(1300, body.len()), &body].concat()
    }

    /// A vector pattern's fill record (R107), of a version from 6: the tile `t`, whose picture is
    /// the id of a `vpat` chunk, shows `part` of its drawing (left, top, right and bottom as the file
    /// stores them). `late` is the layout with the part and the id 2 bytes later, of versions from
    /// 13, which holds the tile's size alone.
    pub fn vector_pattern(self, id: u32, t: Tile, part: [i32; 4], late: bool) -> Vec<u8> {
        let part = part.map(i32::to_le_bytes).concat();
        let picture = t.picture.to_le_bytes();
        let kind = 10u16.to_le_bytes();
        let mut out = id.to_le_bytes().to_vec();
        if self.0 < 1300 {
            out.extend([&kind[..], &[0; 2 + 4], &t.bytes(), &[0], &part, &[0; 4], &picture].concat());
            return out;
        }
        let head = |tag: u32, len: u32| [tag.to_le_bytes(), len.to_le_bytes()].concat();
        let body = if late {
            let size = t.size.map(i32::to_le_bytes).concat();
            [&kind[..], &head(1600, 16), &[0; 16], &head(1300, 36), &size, &[0; 8], &[4, 0], &part, &picture, &[0; 6]].concat()
        } else {
            [&kind[..], &head(1600, 16), &part, &head(1300, 36), &t.bytes(), &[0], &part, &picture].concat()
        };
        out.extend(head(1300, body.len() as u32));
        out.extend(body);
        out
    }

    /// An outline record (R12) of `pen`, `color` and `dashes`.
    pub fn outline(self, id: u32, pen: Pen, color: &[u8; 12], dashes: &[u16]) -> Vec<u8> {
        let Pen { line_type, width, cap, join } = pen;
        let mut out = id.to_le_bytes().to_vec();
        if self.0 >= 1300 {
            out.extend(1u32.to_le_bytes());
            out.extend(0u32.to_le_bytes());
        }
        for f in [line_type, cap, join] {
            out.extend(f.to_le_bytes());
        }
        let v = self.0;
        out.extend(vec![0; if (600..1300).contains(&v) { 2 } else { 0 }]);
        out.extend(self.coord(width));
        out.extend(100u16.to_le_bytes());
        out.extend(vec![0; if self.short() { 0 } else { 2 }]);
        out.extend(self.angle(0.0));
        out.extend(vec![
            0;
            if v >= 1300 {
                46
            } else if self.short() {
                0
            } else {
                52
            }
        ]);
        out.extend(color);
        out.extend(vec![0; if self.short() { 10 } else { 16 }]);
        out.extend((dashes.len() as u16).to_le_bytes());
        for d in dashes {
            out.extend(d.to_le_bytes());
        }
        out.extend([0; 32]);
        out
    }

    /// The [`V::outline`] record of `dashes` dashes with `ids` as its start and end arrowheads
    /// (R12), from version 4.
    pub fn arrowed(self, mut outline: Vec<u8>, dashes: usize, [start, end]: [u32; 2]) -> Vec<u8> {
        let first_dash = outline.len() - 32 - 2 * dashes;
        let at = first_dash + if (600..1300).contains(&self.0) { 22 } else { 20 };
        outline[at..at + 4].copy_from_slice(&start.to_le_bytes());
        outline[at + 4..at + 8].copy_from_slice(&end.to_le_bytes());
        outline
    }
}

/// An arrowhead record: an `arrw` chunk's (R96), or an `arrx` chunk's (R97) when `later`. `stop`
/// and `points` (each with its type byte) are in outline widths, and `gap` bytes lie between the
/// type bytes and the points.
pub fn arrow(id: u32, later: bool, stop: f64, points: &[(f64, f64, u8)], gap: usize) -> Vec<u8> {
    let units = |v: f64| (v * 127_000.0).round() as i32;
    let mut out = id.to_le_bytes().to_vec();
    out.extend(units(stop).to_le_bytes());
    out.extend(vec![0; if later { 260 } else { 0 }]);
    out.extend((points.len() as u16).to_le_bytes());
    out.extend(((6 + points.len() + gap) as u16).to_le_bytes());
    out.extend([0; 2]);
    out.extend(points.iter().map(|p| p.2));
    out.extend(vec![0; gap]);
    for (x, y, _) in points {
        out.extend(units(*x).to_le_bytes());
        out.extend(units(*y).to_le_bytes());
    }
    out
}

/// The `arrw` record of versions 3 to 5 (R105), of the values [`arrow`] takes.
pub fn arrow_short(id: u32, stop: f64, points: &[(f64, f64, u8)], gap: usize) -> Vec<u8> {
    let units = |v: f64| (v * 500.0).round() as i16;
    let mut out = id.to_le_bytes().to_vec();
    out.extend(units(stop).to_le_bytes());
    out.extend((points.len() as u16).to_le_bytes());
    out.extend(((6 + points.len() + gap) as u16).to_le_bytes());
    out.extend([0; 2]);
    out.extend(points.iter().map(|p| p.2));
    out.extend(vec![0; gap]);
    for (x, y, _) in points {
        out.extend(units(*x).to_le_bytes());
        out.extend(units(*y).to_le_bytes());
    }
    out
}

/// The tile of a fill of tiles (R89): the id of its picture, its width and height as the file
/// stores them, where the first tile starts, how far the next row or column moves, and its flags.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tile {
    pub picture: u32,
    pub size: [i32; 2],
    pub start: [u16; 2],
    pub stagger: u16,
    pub flags: u8,
}

impl Tile {
    /// The tile as a fill record stores it, without the id of its picture (R89).
    fn bytes(self) -> Vec<u8> {
        let mut out = self.size.map(i32::to_le_bytes).concat();
        out.extend([self.start[0], self.start[1], self.stagger].map(u16::to_le_bytes).concat());
        out.push(self.flags);
        out
    }
}

/// A `vpat` chunk (R107) holding the `.cmx` file `drawing` as pattern `id`.
pub fn vpat(id: u32, drawing: &[u8]) -> Node {
    chunk(b"vpat", [&id.to_le_bytes()[..], drawing].concat())
}

/// A `bmpf` chunk (R90) holding pattern `id`, `width` pixels wide, with `rows` of 1-bit pixels
/// from the top.
pub fn bmpf(id: u32, width: u32, rows: &[Vec<u8>]) -> Node {
    let line = (width as usize).div_ceil(32) * 4;
    let mut out = id.to_le_bytes().to_vec();
    for v in [40, width, rows.len() as u32] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1, 0, 1, 0]);
    for v in [0, (line * rows.len()) as u32, 0, 0, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    out.extend([0, 0, 0, 0, 0xff, 0xff, 0xff, 0]);
    for row in rows {
        let mut r = row.clone();
        r.resize(line, 0);
        out.extend(r);
    }
    chunk(b"bmpf", out)
}

/// An outline's line type (bit 0: none), width in points, cap and join.
#[derive(Clone, Copy, Debug)]
pub struct Pen {
    pub line_type: u16,
    pub width: f64,
    pub cap: u16,
    pub join: u16,
}

/// A 12-byte color record (R14) of `model` and its four value bytes.
pub fn color(model: u16, v: [u8; 4]) -> [u8; 12] {
    let mut c = [0; 12];
    c[..2].copy_from_slice(&model.to_le_bytes());
    c[8..].copy_from_slice(&v);
    c
}

/// A version 4 color (R36): `model` and its four values as u16, then 2 bytes.
pub fn color4(model: u16, v: [u16; 4]) -> [u8; 12] {
    let mut c = [0; 12];
    c[..2].copy_from_slice(&model.to_le_bytes());
    for (k, x) in v.into_iter().enumerate() {
        c[2 + 2 * k..4 + 2 * k].copy_from_slice(&x.to_le_bytes());
    }
    c
}

/// A color of versions 1 to 3 (R36): `model` and its four value bytes.
pub fn color3(model: u8, v: [u8; 4]) -> [u8; 5] {
    [model, v[0], v[1], v[2], v[3]]
}

/// A matrix `[a, b, c, d, e, f]` with offsets in points as six i32 `a c tx b d ty`: the factors in
/// 16.16 fixed point, the offsets in 1/1000 inch (R37).
fn fixed_matrix(m: &[f64; 6]) -> Vec<u8> {
    let [a, b, c, d, e, f] = *m;
    let fixed = |v: f64| (v * 65536.0).round() as i32;
    let units = |pt: f64| (pt / 72.0 * 1000.0).round() as i32;
    [fixed(a), fixed(c), units(e), fixed(b), fixed(d), units(f)].iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The transforms argument (100) of a version 3 object or group (R33): one matrix entry for each
/// of `matrices` `[a, b, c, d, e, f]` with offsets in points, applied in the order given.
pub fn transforms3(matrices: &[[f64; 6]]) -> Vec<u8> {
    let first = 4 + 10 * matrices.len();
    let mut out = vec![0, 0];
    out.extend((matrices.len() as u16).to_le_bytes());
    for i in 0..matrices.len() {
        out.extend(0x8cu16.to_le_bytes());
        out.extend([0; 4]);
        out.extend(((first + 24 * i) as u16).to_le_bytes());
        out.extend([0; 2]);
    }
    out.extend(matrices.iter().flat_map(fixed_matrix));
    out
}

/// The fill argument (20) of a version 3 object (R34): the type byte, then `color` for a uniform
/// fill (type 1).
pub fn fill3(kind: u8, color: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend(color);
    out
}

/// The outline argument (10) of a version 3 object (R35) of `pen`, `color` and `dashes`; bit 0 of
/// its flags is set unless the pen's line type says no outline.
pub fn outline3(pen: Pen, color: [u8; 5], dashes: &[u8]) -> Vec<u8> {
    let v = V(300);
    let mut out = vec![u8::from(pen.line_type & 1 == 0)];
    out.extend(v.coord(pen.width));
    out.extend(100u16.to_le_bytes());
    out.extend(v.angle(0.0));
    out.extend(color);
    out.extend([0; 7]);
    out.push(dashes.len() as u8);
    let mut area = dashes.to_vec();
    area.resize(10, 0);
    out.extend(area);
    out.extend(pen.join.to_le_bytes());
    out.extend(pen.cap.to_le_bytes());
    out.extend([0; 8]);
    out
}

/// The [`outline3`] argument with `ids` as its start and end arrowheads.
pub fn arrowed3(mut outline: Vec<u8>, [start, end]: [u32; 2]) -> Vec<u8> {
    outline.truncate(outline.len() - 8);
    outline.extend(start.to_le_bytes());
    outline.extend(end.to_le_bytes());
    outline
}

/// A version 3 group (R33): its own `lobj` with the transforms that place `objects`, then the
/// objects.
pub fn group3(matrices: &[[f64; 6]], objects: Vec<Node>) -> Node {
    let mut kids = vec![chunk(b"flgs", vec![0, 0, 0, 0x10]), chunk(b"lobj", V(300).loda(0, &[(100, transforms3(matrices))]))];
    kids.extend(objects);
    list(b"grp ", kids)
}

/// An object list: flags, then a `lgob` list with the `loda` and an optional transform in a `trfl`
/// list (R22). A version 3 object is a `lobj` whose type counts from 0 (R32) and whose transform is
/// its argument 100 (R33).
pub fn object(v: V, kind: u32, args: &[(u32, Vec<u8>)], matrix: Option<[f64; 6]>) -> Node {
    if v.0 < 400 {
        let kind = if (1..=5).contains(&kind) { kind - 1 } else { kind };
        let mut args = args.to_vec();
        args.extend(matrix.map(|m| (100, transforms3(&[m]))));
        return list(b"obj ", vec![chunk(b"flgs", vec![0, 0, 0, 0x08]), chunk(b"lobj", v.loda(kind, &args))]);
    }
    object_with_trfd(v, kind, args, matrix.map(|m| v.trfd(&[m])))
}

/// An object list of version 4 on with `loda` of `kind` and `args`, and `trfd` when given, in its
/// `lgob` list (R22).
pub fn object_with_trfd(v: V, kind: u32, args: &[(u32, Vec<u8>)], trfd: Option<Vec<u8>>) -> Node {
    let mut own = vec![chunk(b"loda", v.loda(kind, args))];
    if let Some(trfd) = trfd {
        own.push(list(b"trfl", vec![chunk(b"trfd", trfd)]));
    }
    list(b"obj ", vec![chunk(b"flgs", vec![0, 0, 0, 0x08]), list(b"lgob", own)])
}

/// A linked group (R95): the `loda` of type `kind` (7 a blend, 15 a contour, 28 a brush stroke)
/// and its `matrix`, when it has one, in a `lgob` list, a `bbox` of its left, top, right and bottom
/// when `bounds` gives one, then `objects`.
pub fn linked_group(v: V, kind: u32, matrix: Option<[f64; 6]>, bounds: Option<[f64; 4]>, objects: Vec<Node>) -> Node {
    let mut own = vec![chunk(b"loda", v.loda(kind, &[]))];
    if let Some(m) = matrix {
        own.push(list(b"trfl", vec![chunk(b"trfd", v.trfd(&[m]))]));
    }
    let mut kids = vec![chunk(b"flgs", vec![0, 0, 0, 0x08]), list(b"lgob", own)];
    kids.extend(bounds.map(|b| chunk(b"bbox", b.map(|c| v.coord(c)).concat())));
    kids.extend(objects);
    list(b"lnkg", kids)
}

/// The settings of a synthetic blend (R113), from the back object to the front one.
#[derive(Clone, Copy, Debug)]
pub struct BlendSettings {
    pub steps: u16,
    pub flags: u32,
    /// In degrees.
    pub rotation: f64,
    /// The acceleration factors: 1 for even ones, and 0 in files before version 23.
    pub colors: f64,
    pub objects: f64,
}

impl BlendSettings {
    /// `steps` even steps with the flags of the program's default settings and no factors.
    pub fn even(steps: u16) -> BlendSettings {
        BlendSettings { steps, flags: 0x780, rotation: 0.0, colors: 0.0, objects: 0.0 }
    }

    /// Argument 3000 of a blend: the step count, the settings from byte 44 on, and zeros between.
    pub fn record(self) -> Vec<u8> {
        let mut out = self.steps.to_le_bytes().to_vec();
        out.resize(44, 0);
        out.extend(self.flags.to_le_bytes());
        out.extend(V(2300).angle(self.rotation));
        out.extend([0; 4]);
        out.extend(self.colors.to_le_bytes());
        out.extend(self.objects.to_le_bytes());
        out.resize(88, 0);
        out
    }
}

/// The linked group of a blend (R113), numbered `number`, whose `loda` holds `args`.
pub fn blend(v: V, number: u32, args: &[(u32, Vec<u8>)]) -> Node {
    linked_effect(v, 7, number, args)
}

/// The linked group of an extrusion (R120), numbered `number`: type 8 without objects, with its
/// argument 100 (R95, R120).
pub fn extrusion(v: V, number: u32) -> Node {
    linked_effect(v, 8, number, &[(100, 0u32.to_le_bytes().to_vec())])
}

/// A linked group of type `kind` without objects (R95), numbered `number`, whose `loda` holds
/// `args`.
fn linked_effect(v: V, kind: u32, number: u32, args: &[(u32, Vec<u8>)]) -> Node {
    numbered(list(b"lnkg", vec![chunk(b"flgs", vec![1, 0, 0, 0x18]), list(b"lgob", vec![chunk(b"loda", v.loda(kind, args))])]), number)
}

/// The settings of a synthetic drop shadow (R116).
#[derive(Clone, Copy, Debug)]
pub struct ShadowSettings {
    /// The version its record names: 1300, or 2200 for the layout with a depth.
    pub layout: u32,
    /// In points.
    pub offset: [f64; 2],
    /// Out of 250.
    pub opacity: u32,
    pub feather: u32,
    /// 3 a flat shadow; 4 one that falls away from its object.
    pub kind: u32,
    /// The edge a shadow of kind 4 starts from, its turn in degrees and its reach.
    pub falls: (u32, f64, f64),
    pub color: [u8; 12],
    pub merge: u32,
}

/// The settings of a synthetic extrusion record (R120).
#[derive(Clone, Copy, Debug)]
pub struct ExtrudeSettings {
    /// In points, from the page centre, y up, in the space the matrices before the entry make.
    pub vanishing: [f64; 2],
    /// The far face's size in percent of the near one, 1 to 99.
    pub far: u16,
    /// The colours of the faces: the first when they have one; with the shaded flags, the second
    /// at the object and the third at the far face.
    pub colors: [[u8; 12]; 3],
    /// The flag byte: with 0x04 set and 0x02 clear the faces shade from the second colour to the
    /// third; otherwise they take the first colour.
    pub flags: u8,
}

impl ExtrudeSettings {
    /// Faces of one colour `color`, the far face 80 % of the near one.
    pub fn single(vanishing: [f64; 2], color: [u8; 12]) -> ExtrudeSettings {
        ExtrudeSettings { vanishing, far: 80, colors: [color; 3], flags: 0x83 }
    }

    /// Faces shaded from `near` at the object to `far` at the far face, the far face 80 % of the
    /// near one.
    pub fn shaded(vanishing: [f64; 2], near: [u8; 12], far: [u8; 12]) -> ExtrudeSettings {
        ExtrudeSettings { vanishing, far: 80, colors: [near, near, far], flags: 0x85 }
    }

    /// The record from its tag on: a u32 1300, a u32 length of 291, then the fields at their
    /// offsets (R120).
    pub fn record(self) -> Vec<u8> {
        let v = V(1300);
        let mut out = vec![0; 307];
        out[..4].copy_from_slice(&1300u32.to_le_bytes());
        out[4..8].copy_from_slice(&291u32.to_le_bytes());
        out[68..72].copy_from_slice(&v.coord(self.vanishing[0]));
        out[72..76].copy_from_slice(&v.coord(self.vanishing[1]));
        out[80..82].copy_from_slice(&self.far.to_le_bytes());
        for (k, at) in [89usize, 132, 175].into_iter().enumerate() {
            out[at] = 1;
            out[at + 1..at + 5].copy_from_slice(&12u32.to_le_bytes());
            out[at + 5..at + 17].copy_from_slice(&self.colors[k]);
        }
        out[218] = self.flags;
        out
    }
}

impl ShadowSettings {
    /// A black, flat shadow of half opacity that multiplies.
    pub fn flat(layout: u32, offset: [f64; 2]) -> ShadowSettings {
        let black = color(2, [0, 0, 0, 100]);
        ShadowSettings { layout, offset, opacity: 125, feather: 15, kind: 3, falls: (0, 0.0, 0.0), color: black, merge: 9 }
    }

    /// Argument 3000 of a drop shadow.
    pub fn record(self) -> Vec<u8> {
        let v = V(1300);
        let mut body = self.offset.map(|o| v.coord(o)).concat();
        body.extend([self.opacity, self.feather, self.kind].map(u32::to_le_bytes).concat());
        if self.layout == 1300 {
            body.resize(44, 0);
        } else {
            body.resize(28, 0);
            body.extend(self.falls.0.to_le_bytes());
            body.extend(v.angle(self.falls.1));
            body.extend(self.falls.2.to_le_bytes());
            body.resize(48, 0);
        }
        body.extend(properties(&self.color, None));
        body.extend([0, 1, self.merge].map(u32::to_le_bytes).concat());
        body.extend([0; 12]);
        [&self.layout.to_le_bytes()[..], &(body.len() as u32).to_le_bytes(), &body].concat()
    }
}

/// The linked group of a drop shadow (R116), numbered `number`, whose settings are `record`.
pub fn drop_shadow(v: V, number: u32, record: Vec<u8>) -> Node {
    linked_effect(v, 23, number, &[(3000, record)])
}

/// The argument 8000 of a transparency that the color bitmap of fill `fill` grades (R117), from
/// version 13: `white` and `black` are the transparency in percent where the picture is white and
/// where it is black.
pub fn picture_transparency(white: f64, black: f64, merge: u8, fill: u32) -> (u32, Vec<u8>) {
    let (id, mut b) = transparency_of(V(1300), white, merge, fill);
    // The record's body follows its version and length.
    b[8 + 29] = 1;
    b[8 + 37] = 9;
    b[8 + 69..8 + 77].copy_from_slice(&black.to_le_bytes());
    (id, b)
}

/// `n`, an object, group or linked group list, with a `spnd` chunk that gives it `number`, by which
/// the link table names it (R113, R115).
pub fn numbered(n: Node, number: u32) -> Node {
    match n {
        Node::List(form, mut kids) => {
            kids.insert(0, chunk(b"spnd", number.to_le_bytes().to_vec()));
            Node::List(form, kids)
        }
        chunk => chunk,
    }
}

/// The link table `lnkt` (R113, R115): `entries` of a kind and the numbers of the objects it
/// links, up to 8 words together. Each entry has 8, the rest of them zeros.
pub fn link_table<const N: usize>(entries: &[[u32; N]]) -> Node {
    const ENTRY: usize = 32;
    let first = 12 + 4 * (entries.len() + 1);
    let total = first + ENTRY * entries.len();
    let mut out = Vec::new();
    for v in [total, entries.len(), 12] {
        out.extend((v as u32).to_le_bytes());
    }
    for i in 0..=entries.len() {
        out.extend(((first + ENTRY * i) as u32).to_le_bytes());
    }
    for e in entries {
        out.extend(e.iter().chain(&[0; ENTRY / 4]).take(ENTRY / 4).flat_map(|v| v.to_le_bytes()));
    }
    chunk(b"lnkt", out)
}

/// A layer list of `kind` flags named `name` holding `objects`, its `loda` in a `lgob` list (R22),
/// with the object type that layers of such flags have in sample files (R19).
pub fn layer(v: V, flags: [u8; 4], name: &str, objects: Vec<Node>) -> Node {
    let kind = match flags {
        [b0, ..] if (b0 & 0x0f == 0x0a || b0 & 0x0f == 0x02) && b0 & 0x10 != 0 => 11,
        [b0, ..] if b0 & 0x0f == 0x0a || b0 & 0x0f == 0x02 => 12,
        [b0, _, b2, _] if b0 & 0x0f == 0x08 && b2 != 0 => 17,
        [0, 1, 1, _] => 17,
        _ => 0,
    };
    // Version 3 counts its types from 0, one less (R32).
    let kind = if v.0 < 400 && kind > 0 { kind - 1 } else { kind };
    layer_of_type(v, flags, kind, name, objects)
}

/// A layer list as [`layer`] writes it, with the object type `kind` in its `loda`.
pub fn layer_of_type(v: V, flags: [u8; 4], kind: u32, name: &str, objects: Vec<Node>) -> Node {
    let name: Vec<u8> =
        if v.0 >= 1200 { name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect() } else { name.bytes().chain([0]).collect() };
    let mut kids = vec![chunk(b"flgs", flags.to_vec()), list(b"lgob", vec![chunk(b"loda", v.loda(kind, &[(1000, name)]))])];
    kids.extend(objects);
    list(b"layr", kids)
}

/// A page list: flags (byte 2 set for the master page), then its layers in a `gobj` list (R22).
pub fn page(master: bool, layers: Vec<Node>) -> Node {
    list(b"page", vec![chunk(b"flgs", vec![0, 0, u8::from(master), 0x90]), list(b"gobj", layers)])
}

/// The `mcfg` chunk of `version` with a page of `w` × `h` points (R10); in version 3, 2 bytes and
/// the page's top left and bottom right corners (R38).
pub fn mcfg(v: V, w: f64, h: f64) -> Node {
    if v.0 < 400 {
        let mut b = vec![0; 2];
        b.extend([v.coord(-w / 2.0), v.coord(h / 2.0), v.coord(w / 2.0), v.coord(-h / 2.0)].concat());
        b.extend([0; 16]);
        return chunk(b"mcfg", b);
    }
    let skip = if v.0 >= 1300 {
        12
    } else if v.0 >= 900 {
        4
    } else if (600..700).contains(&v.0) {
        28
    } else {
        0
    };
    let mut b = vec![0; skip];
    b.extend(v.coord(w));
    b.extend(v.coord(h));
    b.extend([0; 16]);
    chunk(b"mcfg", b)
}

/// A style of a [`stlt_body`]: its id, its parent's id, its fill and outline table entries, and
/// an optional indent entry's id and left indent in points (R84).
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub id: u32,
    pub parent: u32,
    pub fill: u32,
    pub outline: u32,
    pub indent: Option<(u32, f64)>,
}

/// The body of a `LIST stlt` of `v` (R45): the style count, the fill table (`(entry, fild id)`) and
/// the outline table (`(entry, outl id)`), the text style tables (each with one record when
/// `text`), then `styles` as styles of kind 1 (kind 3 when they name an indent), and when `text`
/// a style of kind 2 and one of kind 3.
pub fn stlt_body(v: V, fills: &[(u32, u32)], outlines: &[(u32, u32)], styles: &[Style], text: bool) -> Vec<u8> {
    let version = v.0;
    let u32s = |vals: &[u32]| -> Vec<u8> { vals.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let count = styles.len() + if text { 2 } else { 0 };
    let mut b = u32s(&[count as u32]);
    // A table without styles holds nothing else.
    if count == 0 {
        return b;
    }
    for (table, size) in [(fills, if version >= 1300 { 60 } else { 12 }), (outlines, 12)] {
        b.extend(u32s(&[table.len() as u32]));
        for (entry, record) in table {
            let mut e = u32s(&[*entry, 0, *record]);
            e.resize(size, 0);
            b.extend(e);
        }
    }
    let n = u32::from(text);
    let fixed = |size: usize| -> Vec<u8> {
        let mut t = n.to_le_bytes().to_vec();
        t.extend(vec![0x5a; size * n as usize]);
        t
    };
    // Fonts, alignments, spacings and two tables of fixed records.
    for size in [if version >= 1000 { 60 } else { 44 }, 12, 52, 152, 784] {
        b.extend(fixed(size));
    }
    // One bullet, whose u32 inside asks for the longer form.
    b.extend(n.to_le_bytes());
    if text {
        b.extend([0x5a; 40]);
        if version >= 1300 {
            if version >= 1400 {
                b.extend([0x5a; 4]);
            }
            b.extend(u32s(&[1]));
            b.extend([0x5a; 68]);
        } else {
            b.extend(vec![0x5a; if version >= 1000 { 28 } else { 20 }]);
            b.extend(u32s(&[1]));
            b.extend([0x5a; 16]);
        }
    }
    // Indents (R84): preserve the existing record when `text`, then add the supplied entries.
    let indents: Vec<_> = styles.iter().filter_map(|s| s.indent).collect();
    b.extend(n.saturating_add(indents.len() as u32).to_le_bytes());
    if text {
        b.extend([0x5a; 28]);
    }
    for (id, left) in indents {
        b.extend(u32s(&[id, 0, 0, 0]));
        b.extend([v.coord(0.0), v.coord(0.0), v.coord(left)].concat());
    }
    // Hyphenation, drop caps, and from version 8.01 one more table.
    for size in [if version >= 1300 { 36 } else { 32 }, 28] {
        b.extend(fixed(size));
    }
    if version >= 801 {
        b.extend(fixed(12));
    }
    let text_styles = [
        (2, Style { id: 0x7f02, parent: 0, fill: 0, outline: 0, indent: None }),
        (3, Style { id: 0x7f03, parent: 0x7f02, fill: 0, outline: 0, indent: None }),
    ];
    let all = styles.iter().map(|s| (if s.indent.is_some() { 3u32 } else { 1 }, *s)).chain(text_styles.into_iter().filter(|_| text));
    for (kind, s) in all {
        b.extend(u32s(&[kind, s.id, s.parent, 1, 1]));
        if version >= 1200 {
            b.extend(u32s(&[7]));
            b.extend("Graphic".encode_utf16().flat_map(u16::to_le_bytes));
        } else {
            b.extend(u32s(&[8]));
            b.extend(b"Graphic\0");
        }
        b.extend(u32s(&[s.fill, s.outline]));
        if kind > 1 {
            b.extend(vec![0; if version >= 801 { 20 } else { 16 }]);
        }
        if kind > 2 {
            b.extend(u32s(&[0, 0, s.indent.map_or(0, |(id, _)| id), 0, 0]));
        }
    }
    b
}

/// A `LIST stlt` of [`stlt_body`].
pub fn stlt(v: V, fills: &[(u32, u32)], outlines: &[(u32, u32)], styles: &[Style], text: bool) -> Node {
    Node::Chunk(*b"LIST", [b"stlt".to_vec(), stlt_body(v, fills, outlines, styles, text)].concat())
}

/// A font entry of a [`stlt_text`] (R84), for the Latin script, or one script's part of an entry of a
/// [`stlt_scripts`]: its table id, `font` record id, character set, size in points and style flags.
#[derive(Clone, Copy, Debug)]
pub struct FontRow {
    pub id: u32,
    pub font: u16,
    pub charset: u16,
    pub size: f64,
    pub style: u32,
}

/// A text style of a [`stlt_text`] (R45, R84): its id, its parent's, and its fill, font and
/// alignment table entries.
#[derive(Clone, Copy, Debug)]
pub struct TextStyle {
    pub id: u32,
    pub parent: u32,
    pub fill: u32,
    pub font: u32,
    pub align: u32,
}

/// A `LIST stlt` of `v` (7 to 15) whose styles are `styles`, all of kind 2: the fill table
/// (`(entry, fild id)`), the font table, the alignment table (`(entry, alignment)`) and empty other
/// tables. The East Asian and other scripts of a font entry name record `font + 100`, character set
/// 0 and heavy italic flags, and from version 10, where the table holds a size for each script, 1
/// point.
pub fn stlt_text(v: V, fills: &[(u32, u32)], fonts: &[FontRow], aligns: &[(u32, u32)], styles: &[TextStyle]) -> Node {
    let fonts: Vec<_> = fonts
        .iter()
        .map(|&latin| {
            let other = FontRow { id: latin.id, font: latin.font.saturating_add(100), charset: 0, size: 1.0, style: 0x2_0000 };
            [latin, other, other]
        })
        .collect();
    stlt_scripts(v, fills, &fonts, aligns, styles)
}

/// A [`stlt_text`] whose font entries give the Latin, East Asian and other scripts in turn a font of
/// their own. An entry takes the table id of its Latin row and, before version 10, its size.
pub fn stlt_scripts(v: V, fills: &[(u32, u32)], fonts: &[[FontRow; 3]], aligns: &[(u32, u32)], styles: &[TextStyle]) -> Node {
    let version = v.0;
    let u32s = |vals: &[u32]| -> Vec<u8> { vals.iter().flat_map(|x| x.to_le_bytes()).collect() };
    // A table without styles is its style count alone.
    if styles.is_empty() {
        return Node::Chunk(*b"LIST", [b"stlt".to_vec(), u32s(&[0])].concat());
    }
    let mut b = u32s(&[styles.len() as u32, fills.len() as u32]);
    for (entry, record) in fills {
        let mut e = u32s(&[*entry, 0, *record]);
        e.resize(if version >= 1300 { 60 } else { 12 }, 0);
        b.extend(e);
    }
    b.extend(u32s(&[0, fonts.len() as u32]));
    for scripts in fonts {
        b.extend(u32s(&[scripts[0].id, 0, 0xffff, 1]));
        if version >= 1000 {
            b.extend(u32s(&[0, 0]));
        }
        for f in scripts {
            b.extend(f.font.to_le_bytes());
            b.extend(f.charset.to_le_bytes());
        }
        for f in &scripts[..if version >= 1000 { 3 } else { 1 }] {
            b.extend(v.coord(f.size));
        }
        b.extend(u32s(&scripts.map(|f| f.style)));
    }
    b.extend(u32s(&[aligns.len() as u32]));
    for (entry, align) in aligns {
        b.extend(u32s(&[*entry, 0, *align]));
    }
    // Spacings, two tables of fixed records, bullets, indents, hyphenation and drop caps, and from
    // version 8.01 one more table: none.
    b.extend(u32s(&[0; 7]));
    if version >= 801 {
        b.extend(u32s(&[0]));
    }
    for s in styles {
        b.extend(u32s(&[2, s.id, s.parent, 0, 0, 0, s.fill, 0, s.font, s.align]));
        b.extend(vec![0; if version >= 801 { 12 } else { 8 }]);
    }
    Node::Chunk(*b"LIST", [b"stlt".to_vec(), b].concat())
}

/// A `font` record of `v` (R85): `id`, `charset`, regular style flags, 10 bytes, then `name` with
/// a NUL, in UTF-16LE from version 12 and before it one byte a character in the code page of
/// `charset`. A character that code page lacks is written as `?`.
pub fn font_record(v: V, id: u16, charset: u16, name: &str) -> Node {
    let mut b = id.to_le_bytes().to_vec();
    b.extend(charset.to_le_bytes());
    b.extend(0x40u32.to_le_bytes());
    b.extend([0; 10]);
    if v.0 >= 1200 {
        b.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    } else {
        let byte = |c: char| (1..=u8::MAX).find(|&x| crate::text::byte_char(charset, x) == c).unwrap_or(b'?');
        b.extend(name.chars().map(byte).chain([0]));
    }
    chunk(b"font", b)
}

/// What a character style of a [`TxPara`] sets (R82).
#[derive(Clone, Copy, Debug, Default)]
pub struct CharStyle {
    /// A `font` record id and character set.
    pub font: Option<(u16, u16)>,
    pub style: Option<u32>,
    /// Points.
    pub size: Option<f64>,
    /// The shifts across and up.
    pub shift: Option<(i32, i32)>,
    /// A `fild` record id.
    pub fill: Option<u32>,
    /// An `outl` record id.
    pub outline: Option<u32>,
}

/// A character of a [`TxPara`]: a byte, or a UTF-16 unit (from version 12).
#[derive(Clone, Copy, Debug)]
pub enum TxChar {
    Byte(u8),
    Wide(u16),
}

/// A paragraph of a [`TxText`]: its style id, its character styles, and each character with the
/// number of its character style.
#[derive(Clone, Debug)]
pub struct TxPara {
    pub style: u32,
    pub styles: Vec<CharStyle>,
    pub chars: Vec<(u8, TxChar)>,
}

/// The text of a [`txsm`] chunk: its frame's id, artistic text (the frame flag set) or paragraph
/// text, whether its paragraphs are set along a path, whether a version 8 paragraph frame holds
/// 34 bytes after its fields (as version 8.01 lays it out) rather than 32, and its paragraphs.
#[derive(Clone, Debug)]
pub struct TxText {
    pub frame: u32,
    pub artistic: bool,
    pub on_path: bool,
    pub frame_34: bool,
    pub paras: Vec<TxPara>,
}

impl TxPara {
    /// A paragraph of style `style` with no character styles of its own, holding `text` as bytes.
    pub fn plain(style: u32, text: &str) -> TxPara {
        TxPara { style, styles: vec![CharStyle::default()], chars: text.bytes().map(|b| (0, TxChar::Byte(b))).collect() }
    }
}

/// The body of a `txsm` chunk of `v` (7 to 15) holding `t` (R81, R82, R83). The frame of paragraph
/// text holds zeros.
pub fn txsm(v: V, t: &TxText) -> Vec<u8> {
    txsm_columns(v, t, &[])
}

/// [`txsm`], with the frame of paragraph text counting `columns`, each a width and the gap after it
/// in coordinate units (R5). Without any the frame is that of one column and holds zeros.
pub fn txsm_columns(v: V, t: &TxText, columns: &[(i32, i32)]) -> Vec<u8> {
    let version = v.0;
    let u32s = |vals: &[u32]| -> Vec<u8> { vals.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let mut b = u32s(&[if t.artistic { u32::MAX } else { 0 }]);
    b.extend([0; 32]);
    if version >= 1500 {
        b.push(0);
    }
    if version < 800 {
        b.extend(u32s(&[0]));
    }
    b.extend(u32s(&[1, t.frame]));
    b.extend([0; 48]);
    if version >= 800 {
        b.extend(u32s(&[0]));
        if version >= 1500 {
            b.extend([0; 8]);
        }
    }
    if !t.artistic {
        let size = match version {
            1500.. => 40,
            1400.. => 36,
            801.. => 34,
            800 if t.frame_34 => 34,
            800 => 32,
            _ => 36,
        };
        let mut block = Vec::new();
        if !columns.is_empty() {
            block.extend(vec![0; if version >= 1500 { 8 } else { 4 }]);
            block.extend(u32s(&[columns.len() as u32]));
            if version >= 800 {
                block.extend([0; 2]);
            }
            block.extend(columns.iter().flat_map(|(width, gap)| [*width, *gap]).flat_map(i32::to_le_bytes));
        }
        block.resize(size + 8 * columns.len().saturating_sub(1), 0);
        b.extend(block);
    } else if version >= 1500 {
        b.extend([0; 4]);
    }
    b.extend(u32s(&[t.paras.len() as u32]));
    for p in &t.paras {
        b.extend(u32s(&[p.style]));
        b.push(0);
        if version >= 1300 && t.artistic {
            b.push(0);
        }
        b.extend(u32s(&[p.styles.len() as u32]));
        for (n, s) in p.styles.iter().enumerate() {
            let count = p.chars.iter().filter(|c| usize::from(c.0) == n).count();
            b.extend((count as u16).to_le_bytes());
            let shifted = s.shift.is_some();
            let flags = [s.font.is_some(), s.style.is_some(), s.size.is_some(), false, shifted, shifted, s.fill.is_some(), s.outline.is_some()]
                .iter()
                .enumerate()
                .fold(0u8, |f, (bit, on)| f | (u8::from(*on) << bit));
            b.push(flags);
            if version >= 800 {
                b.push(0);
            }
            if let Some((font, charset)) = s.font {
                b.extend(font.to_le_bytes());
                b.extend(charset.to_le_bytes());
            }
            if let Some(style) = s.style {
                b.extend(style.to_le_bytes());
            }
            if let Some(size) = s.size {
                b.extend(v.coord(size));
            }
            if let Some((x, y)) = s.shift {
                b.extend(x.to_le_bytes());
                b.extend(y.to_le_bytes());
            }
            if let Some(fill) = s.fill {
                b.extend(fill.to_le_bytes());
                if version >= 1300 {
                    b.extend([0; 48]);
                }
            }
            if let Some(outline) = s.outline {
                b.extend(outline.to_le_bytes());
            }
        }
        b.extend(u32s(&[p.chars.len() as u32]));
        let mut text = Vec::new();
        for (style, c) in &p.chars {
            let wide = matches!(c, TxChar::Wide(_));
            b.extend(u16::from(wide).to_le_bytes());
            b.extend([style << 1, 0]);
            if version >= 1200 {
                b.extend([0; 4]);
            }
            match c {
                TxChar::Byte(x) => text.push(*x),
                TxChar::Wide(u) => text.extend(u.to_le_bytes()),
            }
        }
        if version >= 1200 {
            b.extend(u32s(&[text.len() as u32]));
        }
        b.extend(text);
        b.push(u8::from(t.on_path));
        if t.on_path {
            b.extend(vec![0; 24 * p.chars.len()]);
        }
    }
    b
}

/// A text object list of `v` (R6, R22, R81): an object of `kind` (4 artistic, 6 paragraph) with
/// `args` and `matrix`, and its `txsm` chunk holding `t`.
pub fn text_object(v: V, kind: u32, args: &[(u32, Vec<u8>)], matrix: Option<[f64; 6]>, t: &TxText) -> Node {
    match object(v, kind, args, matrix) {
        Node::List(form, mut kids) => {
            kids.push(chunk(b"txsm", txsm(v, t)));
            Node::List(form, kids)
        }
        other => other,
    }
}

/// What a character style entry of a [`Tx16Para`] sets as `character` members (R110 to R111).
#[derive(Clone, Debug, Default)]
pub struct Tx16Look {
    pub font: Option<String>,
    /// Points.
    pub size: Option<f64>,
    /// In the file's own weights: 64 regular, 4096 bold.
    pub weight: Option<u32>,
    pub italic: Option<bool>,
    pub charset: Option<u16>,
    pub underline: bool,
    /// The members of the East Asian and the right-to-left font, as `"name":"value"` text separated
    /// by commas; empty writes none.
    pub far_east: String,
    pub rtl: String,
    /// The language of the entry's characters, such as `JPN`. Without one the first entry of a
    /// paragraph is written with `ENU` and the others with none.
    pub locale: Option<String>,
    /// A horizontal shift, which the reader does not read.
    pub shift: bool,
    /// The fill's `primaryColor` text, such as `RGB255,USER,255,0,0,100,id`; `Some("")` writes a
    /// fill of type 0 (none). A `type:` prefix writes just the fill type, such as `type:2`.
    pub fill: Option<String>,
    /// The outline's width in points and its `color` text.
    pub outline: Option<(f64, String)>,
}

impl Tx16Look {
    fn json(&self, paragraph: &str) -> String {
        let q = |s: &str| {
            let mut out = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' | '\\' => out.extend(['\\', c]),
                    '\0'..='\u{1f}' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
                    _ => out.push(c),
                }
            }
            out.push('"');
            out
        };
        let mut latin = Vec::new();
        if let Some(f) = &self.font {
            latin.push(format!("\"font\":{}", q(f)));
        }
        if let Some(c) = self.charset {
            latin.push(format!("\"charset\":\"{c}\""));
        }
        if let Some(s) = self.size {
            latin.push(format!("\"size\":\"{}\"", (s * 254_000.0 / 72.0).round()));
        }
        if let Some(w) = self.weight {
            latin.push(format!("\"weight\":\"{w}\""));
        }
        if let Some(i) = self.italic {
            latin.push(format!("\"italic\":\"{}\"", u8::from(i)));
        }
        if self.underline {
            latin.push("\"underline\":\"1\"".to_string());
        }
        let mut character = Vec::new();
        if !latin.is_empty() {
            character.push(format!("\"latin\":{{{}}}", latin.join(",")));
        }
        for (script, members) in [("farEast", &self.far_east), ("RTL", &self.rtl)] {
            if !members.is_empty() {
                character.push(format!("\"{script}\":{{{members}}}"));
            }
        }
        match self.fill.as_deref() {
            Some("") => character.push("\"fill\":{\"type\":\"0\"}".to_string()),
            Some(c) => match c.strip_prefix("type:") {
                Some(kind) => character.push(format!("\"fill\":{{\"type\":{}}}", q(kind))),
                None => character.push(format!("\"fill\":{{\"type\":\"1\",\"primaryColor\":{}}}", q(c))),
            },
            None => {}
        }
        if let Some((w, c)) = &self.outline {
            character.push(format!("\"outline\":{{\"width\":\"{}\",\"color\":{}}}", (w * 254_000.0 / 72.0).round(), q(c)));
        }
        if self.shift {
            character.push("\"h_shift\":\"59\"".to_string());
        }
        let mut members = vec![format!("\"character\":{{{}}}", character.join(","))];
        if !paragraph.is_empty() {
            members.push(format!("\"paragraph\":{{{paragraph}}}"));
        }
        format!("{{{}}}", members.join(","))
    }
}

/// A paragraph of a [`Tx16Text`]: its own style, its character style entries (the first is the
/// paragraph's own) and each character with the number of its entry.
#[derive(Clone, Debug, Default)]
pub struct Tx16Para {
    pub base: Tx16Look,
    /// The `justify` member.
    pub justify: Option<u32>,
    /// The `interLineSpacing` member, in millionths.
    pub line_spacing: Option<u32>,
    /// Further `paragraph` members, as `"name":"value"` text separated by commas.
    pub extra: String,
    pub entries: Vec<Tx16Look>,
    pub chars: Vec<(u8, TxChar)>,
}

/// The text of a [`txsm16`] chunk.
#[derive(Clone, Debug, Default)]
pub struct Tx16Text {
    pub artistic: bool,
    pub paras: Vec<Tx16Para>,
    /// The byte after each paragraph that puts text on a path.
    pub on_path: bool,
}

impl Tx16Text {
    /// One paragraph holding `text` as bytes, in one entry that sets nothing.
    pub fn plain(text: &str, artistic: bool) -> Tx16Text {
        let para =
            Tx16Para { entries: vec![Tx16Look::default()], chars: text.bytes().map(|b| (0, TxChar::Byte(b))).collect(), ..Tx16Para::default() };
        Tx16Text { artistic, paras: vec![para], on_path: false }
    }
}

/// The body of a `txsm` chunk of `v` (16 and later) holding `t` (R108, R109): JSON texts in UTF-16
/// in version 16 and in UTF-8 after it. The frame of paragraph text has one column.
pub fn txsm16(v: V, t: &Tx16Text) -> Vec<u8> {
    txsm16_framed(v, t, "\"columns\":\"1000,0\"")
}

/// [`txsm16`], with `frame` as the members of the frame's own style in paragraph text (R118):
/// `"name":"value"` text separated by commas.
pub fn txsm16_framed(v: V, t: &Tx16Text, frame: &str) -> Vec<u8> {
    let u32s = |vals: &[u32]| -> Vec<u8> { vals.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let format = match v.0 {
        ..1700 => 12,
        1700..2200 => 13,
        _ => 14,
    };
    let doc = |json: &str| -> Vec<u8> {
        if v.0 < 1700 {
            let units: Vec<u16> = json.encode_utf16().collect();
            let mut b = (units.len() as u32).to_le_bytes().to_vec();
            b.extend(units.iter().flat_map(|u| u.to_le_bytes()));
            b
        } else {
            let mut b = (json.len() as u32).to_le_bytes().to_vec();
            b.extend(json.as_bytes());
            b
        }
    };
    let mut b = u32s(&[if t.artistic { u32::MAX } else { 0 }, 1, 0, 1, 8, format, 0, 3, 0, 1800, 256, 256]);
    b.push(0);
    for m in [1.0f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
        b.extend(m.to_le_bytes());
    }
    let count = t.paras.len() as u32;
    if t.artistic {
        b.extend([0; 12]);
        b.extend(u32s(&[count, 1]));
        b.extend([0; 2]);
    } else {
        b.extend([0; 28]);
        b.extend(doc(&format!("{{\"frame\":{{{frame}}}}}")));
        b.extend(u32s(&[count, 1]));
        b.push(0);
    }
    for (n, p) in t.paras.iter().enumerate() {
        let mut paragraph = Vec::new();
        if let Some(j) = p.justify {
            paragraph.push(format!("\"justify\":\"{j}\""));
        }
        if let Some(s) = p.line_spacing {
            paragraph.push(format!("\"interLineSpacing\":\"{s}\""));
        }
        if !p.extra.is_empty() {
            paragraph.push(p.extra.clone());
        }
        b.extend(doc(&p.base.json(&paragraph.join(","))));
        b.extend(u32s(&[p.entries.len() as u32]));
        for (i, e) in p.entries.iter().enumerate() {
            let chars = p.chars.iter().filter(|c| usize::from(c.0) == i).count() + usize::from(i == 0);
            b.extend((chars as u16).to_le_bytes());
            let locale = e.locale.as_deref().or((i == 0).then_some("ENU"));
            let members = if i == 0 { [0, 0] } else { [0xff, 0x3f] };
            b.extend(members);
            b.extend([if i == 0 { 0 } else { 0x10 } | if locale.is_some() { 4 } else { 0 }, 0]);
            if let Some(locale) = locale {
                b.extend(u32s(&[locale.encode_utf16().count() as u32]));
                b.extend(locale.encode_utf16().flat_map(u16::to_le_bytes));
            }
            b.extend(doc(&e.json("")));
        }
        b.extend(u32s(&[p.chars.len() as u32]));
        let mut text = Vec::new();
        for (style, c) in &p.chars {
            b.extend([u8::from(matches!(c, TxChar::Wide(_))), 0, style << 1, 0, 0, 0, 0, 0]);
            match c {
                TxChar::Byte(x) => text.push(*x),
                TxChar::Wide(u) => text.extend(u.to_le_bytes()),
            }
        }
        b.extend(u32s(&[text.len() as u32]));
        b.extend(text);
        b.push(u8::from(t.on_path));
        if t.on_path {
            b.extend(vec![0; 24 * p.chars.len()]);
        }
        if n + 1 < t.paras.len() {
            b.extend(u32s(&[n as u32 + 2]));
            b.push(0);
        }
    }
    if format >= 14 {
        b.extend(u32s(&[0]));
    }
    b
}

/// A text object list of `v` (16 and later) like [`text_object`], whose `txsm` chunk holds `t`.
pub fn text_object16(v: V, kind: u32, args: &[(u32, Vec<u8>)], matrix: Option<[f64; 6]>, t: &Tx16Text) -> Node {
    match object(v, kind, args, matrix) {
        Node::List(form, mut kids) => {
            kids.push(chunk(b"txsm", txsm16(v, t)));
            Node::List(form, kids)
        }
        other => other,
    }
}

/// The text object `text` of `v` (as [`text_object`] and [`text_object16`] build it) set along a
/// path `offset` points along it and `distance` points to its left (R114).
pub fn on_path(v: V, text: Node, offset: f64, distance: f64) -> Node {
    let flag = match v.0 {
        1600.. => 0x61,
        1500.. => 36 + 1 + 4 + 52,
        800.. => 36 + 4 + 52,
        _ => 36,
    };
    let words = match v.0 {
        1500.. => 12,
        1300.. => 10,
        _ => 8,
    };
    // The bytes a clear flag has after it, which a set one has not.
    let clear = if v.0 >= 1500 { 8 } else { 0 };
    let units = |pt: f64| (pt / 72.0 * 254_000.0).round() as i32;
    let mut record = [0i32; 12];
    (record[3], record[4], record[6], record[7]) = (755, units(offset), units(distance), 1);
    let record = std::iter::once(1).chain(record.into_iter().take(words)).flat_map(i32::to_le_bytes);
    map_chunk(text, b"txsm", |mut b| {
        b.splice(flag..flag + 4 + clear, record);
        b
    })
}

/// `n` with the data of the first `id` chunk among its own chunks changed by `change`.
pub fn map_chunk(n: Node, id: &[u8; 4], change: impl FnOnce(Vec<u8>) -> Vec<u8>) -> Node {
    let Node::List(form, mut kids) = n else { return n };
    if let Some(Node::Chunk(_, data)) = kids.iter_mut().find(|k| matches!(k, Node::Chunk(c, _) if c == id)) {
        *data = change(std::mem::take(data));
    }
    Node::List(form, kids)
}

/// The coordinates argument (30) of a paragraph text's frame of `w` × `h` points (R81): 4 bytes,
/// then the width and height.
pub fn frame_arg(v: V, w: f64, h: f64) -> (u32, Vec<u8>) {
    (30, [vec![0; 4], v.coord(w), v.coord(h)].concat())
}

/// A `LIST clpt` of clipped groups (R46): each a `LIST grp ` with its `spnd` id, then its objects.
pub fn clpt(groups: Vec<(u32, Vec<Node>)>) -> Node {
    let groups = groups
        .into_iter()
        .map(|(id, objects)| {
            let mut kids = vec![chunk(b"spnd", id.to_le_bytes().to_vec())];
            kids.extend(objects);
            list(b"grp ", kids)
        })
        .collect();
    list(b"clpt", groups)
}

/// The container argument (8005) naming clipped group `id` (R46), laid out as sample files lay it
/// out.
pub fn container(id: u32) -> (u32, Vec<u8>) {
    (8005, [id, 1, 0, 1].iter().flat_map(|v| v.to_le_bytes()).collect())
}

/// The argument 8000 of a uniform transparency from version 13 (R47): one record of version 1300
/// whose 117-byte body holds `percent` at byte 61 and `merge` at byte 77.
pub fn transparency(percent: f64, merge: u8) -> (u32, Vec<u8>) {
    transparency_of(V(1300), percent, merge, 0)
}

/// The argument 8000 of a transparency of version `v` (7 on) made of fill `fill` (R47, R69).
/// Before version 13 it is 120 bytes that start with 5, with `percent` at byte 64, `merge` at 80
/// and `fill` at 112; from 13 a record of version 1300 whose 117-byte body starts with 5, with
/// `percent` at byte 61, `merge` at 77 and `fill` at 105.
pub fn transparency_of(v: V, percent: f64, merge: u8, fill: u32) -> (u32, Vec<u8>) {
    let (len, percent_at, merge_at, fill_at) = if v.0 >= 1300 { (117, 61, 77, 105) } else { (120, 64, 80, 112) };
    let mut body = vec![0; len];
    body[0] = 5;
    body[percent_at..percent_at + 8].copy_from_slice(&percent.to_le_bytes());
    body[merge_at] = merge;
    body[fill_at..fill_at + 4].copy_from_slice(&fill.to_le_bytes());
    if v.0 < 1300 {
        return (8000, body);
    }
    let mut out = 1300u32.to_le_bytes().to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    (8000, out)
}

/// One record of a `bmp ` chunk: its color model, bits a pixel, size and palette (blue, green and
/// red each), and its rows of pixels from the top, without padding.
#[derive(Clone, Debug)]
pub struct Bitmap {
    pub model: u32,
    pub bpp: u32,
    pub width: u32,
    pub height: u32,
    pub palette: Vec<[u8; 3]>,
    pub rows: Vec<Vec<u8>>,
}

impl Bitmap {
    /// The record (R78): its rows stored from the bottom up, each padded to 4 bytes (R80).
    pub fn record(&self) -> Vec<u8> {
        let line = (self.width as usize * self.bpp as usize).div_ceil(8).div_ceil(4) * 4;
        let mut pixels = Vec::new();
        for row in self.rows.iter().rev() {
            let mut r = row.clone();
            r.resize(line, 0);
            pixels.extend(r);
        }
        let mut palette = Vec::new();
        if !self.palette.is_empty() {
            palette.extend([0, 0]);
            palette.extend((self.palette.len() as u16).to_le_bytes());
            palette.extend(self.palette.iter().flatten());
        }
        let head = 78 + palette.len();
        let mut out = 0x4952u16.to_le_bytes().to_vec();
        let len = head + pixels.len();
        for v in [len, 0, head, self.model as usize, 1, self.width as usize, self.height as usize, 1, self.bpp as usize, line, pixels.len()] {
            out.extend((v as u32).to_le_bytes());
        }
        out.extend([0; 32]);
        out.extend(palette);
        out.extend(pixels);
        out
    }
}

/// A `bmp ` chunk of version 6 on (R78) holding bitmap `id`: the id, 4 bytes from version 7, the
/// header with the offsets of the color record and of the alpha record when there is one, then
/// the records.
pub fn bmp(v: V, id: u32, color: &Bitmap, alpha: Option<&Bitmap>) -> Node {
    let color = color.record();
    let alpha = alpha.map(Bitmap::record).unwrap_or_default();
    let mut out = id.to_le_bytes().to_vec();
    if v.0 >= 700 {
        out.extend(1u32.to_le_bytes());
    }
    let alpha_at = if alpha.is_empty() { 0 } else { 32 + color.len() };
    out.extend(0x4955u16.to_le_bytes());
    out.extend([0, 0]);
    for f in [32 + color.len() + alpha.len(), 0, 32, alpha_at, 0, 2, 0xff] {
        out.extend((f as u32).to_le_bytes());
    }
    out.extend(color);
    out.extend(alpha);
    chunk(b"bmp ", out)
}

/// A bitmap object (object type 5) showing bitmap `id` in the box from `top_left` to
/// `bottom_right` (points), placed by `matrix` (R79).
pub fn bitmap_object(v: V, id: u32, top_left: (f64, f64), bottom_right: (f64, f64), matrix: Option<[f64; 6]>) -> Node {
    bitmap_object_with(v, id, top_left, bottom_right, matrix, &[])
}

/// A bitmap object as [`bitmap_object`] builds it, with the arguments `extra` after argument 30.
pub fn bitmap_object_with(v: V, id: u32, top_left: (f64, f64), bottom_right: (f64, f64), matrix: Option<[f64; 6]>, extra: &[(u32, Vec<u8>)]) -> Node {
    let arg = bitmap_coordinates(v, id, top_left, bottom_right);
    let args: Vec<(u32, Vec<u8>)> = std::iter::once((30, arg)).chain(extra.iter().cloned()).collect();
    object(v, 5, &args, matrix)
}

/// A bitmap object as [`bitmap_object`] builds it, cropped to `outline` (R100): points in the
/// object's own space, each with its type byte (R16).
pub fn cropped_bitmap(v: V, id: u32, top_left: (f64, f64), bottom_right: (f64, f64), matrix: Option<[f64; 6]>, outline: &[(f64, f64, u8)]) -> Node {
    let mut arg = bitmap_coordinates(v, id, top_left, bottom_right);
    arg.extend(v.points(outline));
    arg.extend([0; 4]);
    object(v, 5, &[(30, arg)], matrix)
}

fn bitmap_coordinates(v: V, id: u32, top_left: (f64, f64), bottom_right: (f64, f64)) -> Vec<u8> {
    let mut arg = Vec::new();
    for c in [top_left.0, top_left.1, bottom_right.0, bottom_right.1] {
        arg.extend(v.coord(c));
    }
    arg.extend([0; 32]);
    arg.extend(id.to_le_bytes());
    arg.extend([0; 20]);
    arg
}

/// A property list (R11, R12) of 12-byte color `color` and, when `name` is given, a type 8
/// property with that library name.
pub fn properties(color: &[u8; 12], name: Option<&str>) -> Vec<u8> {
    let mut out = vec![1];
    out.extend(12u32.to_le_bytes());
    out.extend(color);
    if let Some(name) = name {
        let mut body = vec![0; 16];
        body.extend((name.encode_utf16().count() as u32).to_le_bytes());
        body.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
        out.push(8);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
    }
    out.extend([0, 0, 0, 0, 0]);
    out
}

/// `n` (an object, group or layer list) with its `flgs` chunk replaced by `flags` (R19).
pub fn flagged(n: Node, flags: [u8; 4]) -> Node {
    match n {
        Node::List(form, kids) => {
            let kids = kids
                .into_iter()
                .map(|k| if matches!(&k, Node::Chunk(id, _) if id == b"flgs") { chunk(b"flgs", flags.to_vec()) } else { k })
                .collect();
            Node::List(form, kids)
        }
        chunk => chunk,
    }
}

/// A RIFF drawing of `version` (7 to 13) with a style table, a clipping container and a lens: a rectangle
/// that takes its fill and outline from its style, a container that clips two rectangles, one
/// with an outline behind the fill, a rectangle with a lens, a hidden and locked rectangle with a
/// winding flag and a uniform transparency, and a hidden group whose rectangle's outline names a
/// library color from version 13; compressed when `compress`. Before version 7, the [`sample`].
pub fn feature_sample(version: u16, compress: bool) -> Vec<u8> {
    if version < 700 {
        return sample(version, false);
    }
    let v = V(version);
    let black = color(2, [0, 0, 0, 100]);
    let rect = |w: f64, extra: Vec<(u32, Vec<u8>)>, at: f64| {
        let mut args = vec![(30, v.rect(w, w, 0.0))];
        args.extend(extra);
        object(v, 1, &args, Some([1.0, 0.0, 0.0, 1.0, at, at]))
    };
    let style = (200, 0x10u32.to_le_bytes().to_vec());
    let clipped =
        vec![rect(30.0, vec![style.clone()], 10.0), rect(30.0, vec![(10, 3u32.to_le_bytes().to_vec()), (20, 1u32.to_le_bytes().to_vec())], -10.0)];
    // From version 13 outline 4 names a library color in a record of type 2 (R12).
    let mut named = v.outline(4, Pen { line_type: 0, width: 1.0, cap: 0, join: 0 }, &color(25, [7, 0, 100, 0]), &[]);
    if version >= 1300 {
        let props = properties(&color(5, [0, 0, 255, 0]), Some("Sky Blue"));
        let mut record = 2u32.to_le_bytes().to_vec();
        record.extend((props.len() as u32).to_le_bytes());
        record.extend(props);
        named.splice(4..4, record);
    }
    let doc = list(
        b"doc ",
        vec![
            mcfg(v, 612.0, 792.0),
            list(b"filt", vec![chunk(b"fild", v.fill(1, &color(5, [0, 0, 255, 0])))]),
            list(
                b"otlt",
                vec![
                    chunk(b"outl", v.outline(2, Pen { line_type: 4, width: 2.0, cap: 1, join: 1 }, &black, &[3, 1])),
                    chunk(b"outl", v.outline(3, Pen { line_type: 0x12, width: 4.0, cap: 0, join: 0 }, &black, &[])),
                    chunk(b"outl", named),
                ],
            ),
            stlt(v, &[(0x100, 1)], &[(0x200, 2)], &[Style { id: 0x10, parent: 0, fill: 0x100, outline: 0x200, indent: None }], true),
            clpt(vec![(7, clipped)]),
        ],
    );
    let objects = vec![
        rect(20.0, vec![style.clone()], 0.0),
        rect(40.0, vec![style.clone(), container(7)], 50.0),
        rect(20.0, vec![style.clone(), (8000, vec![1, 0, 0, 0])], -50.0),
        // Hidden and locked, filled nonzero, 25% transparent with merge mode 9 (R19, R47, R52).
        flagged(rect(10.0, vec![style.clone(), (14001, vec![1, 0, 0, 0]), transparency(25.0, 9)], 80.0), [0x10, 1, 0, 0x08]),
        list(b"grp ", vec![chunk(b"flgs", vec![0, 1, 0, 0x10]), rect(10.0, vec![(10, 4u32.to_le_bytes().to_vec())], -80.0)]),
    ];
    let page = page(false, vec![layer(v, [0, 0, 0, 0x98], "Art", objects)]);
    let mut body = vec![chunk(b"vrsn", version.to_le_bytes().to_vec())];
    if compress {
        body.push(cmpr(&[doc, page]));
    } else {
        body.extend([doc, page]);
    }
    riff(version, &body)
}

/// A file of `version` holding `content` as the program of that version saves it: a RIFF file
/// before 14, then a package (R25, R26).
pub fn file_of(version: u16, content: Vec<Node>) -> Vec<u8> {
    let mut body = vec![chunk(b"vrsn", version.to_le_bytes().to_vec())];
    body.extend(content);
    match version {
        ..1400 => riff(version, &body),
        1400..1600 => package14(riff(version, &body), false),
        _ => package16(version, &body, false, &[]),
    }
}

/// The document list and pages of the [`sample`] of `version`.
pub fn sample_content(version: u16) -> Vec<Node> {
    let v = V(version);
    // Before version 5 the sample's colors are CMYK in percent, model 1 (R36).
    let (red, black) =
        if version < 500 { (color4(1, [0, 100, 100, 0]), color4(1, [0, 0, 0, 100])) } else { (color(5, [0, 0, 255, 0]), color(2, [0, 0, 0, 100])) };
    let (round, none) = (Pen { line_type: 0, width: 2.0, cap: 1, join: 1 }, Pen { line_type: 1, width: 1.0, cap: 0, join: 0 });
    let mut settings = vec![mcfg(v, 612.0, 792.0)];
    // Version 3 keeps fills and outlines in the objects (R34, R35).
    if version >= 400 {
        settings.push(list(b"filt", vec![chunk(if version >= 700 { b"fild" } else { b"fill" }, v.fill(1, &red))]));
        settings.push(list(b"otlt", vec![chunk(b"outl", v.outline(2, round, &black, &[])), chunk(b"outl", v.outline(3, none, &black, &[]))]));
    }
    let doc = list(b"doc ", settings);
    // Fill 1 is red and 0 none; outline 2 is 2 pt with round caps and joins, 3 none.
    let style = |fill: u32, outline: u32| {
        if version >= 400 {
            return vec![(20, fill.to_le_bytes().to_vec()), (10, outline.to_le_bytes().to_vec())];
        }
        let fill = if fill == 1 { fill3(1, &color3(1, [0, 100, 100, 0])) } else { fill3(0, &[]) };
        vec![(20, fill), (10, outline3(if outline == 2 { round } else { none }, color3(1, [0, 0, 0, 100]), &[]))]
    };
    let mut rect_args = style(1, 2);
    rect_args.push((30, v.rect(100.0, 50.0, 5.0)));
    let mut ellipse_args = style(1, 3);
    ellipse_args.push((30, [v.coord(40.0), v.coord(-40.0), v.angle(0.0), v.angle(0.0), v.word(0)].concat()));
    let mut curve_args = style(0, 2);
    curve_args.push((30, v.points(&[(0.0, 0.0, 0x08), (50.0, 0.0, 0x40), (50.0, 20.0, 0xC0), (20.0, 50.0, 0xC0), (0.0, 50.0, 0x88)])));
    let mut arc_args = style(0, 2);
    arc_args.push((30, [v.coord(30.0), v.coord(30.0), v.angle(0.0), v.angle(90.0), v.word(1)].concat()));
    let side = POLYGON_SIDE;
    let mut poly_args = style(1, 2);
    poly_args.push((30, v.points(&[(0.0, side, 0x0C), (side * 0.587, side * 0.809, 0x44), (side * 0.951, side * 0.309, 0x44)])));
    let mut poly = if version >= 1300 { vec![] } else { vec![0; 4] };
    poly.extend(5u32.to_le_bytes());
    poly.extend([0; 8]);
    if version >= 1300 {
        poly.extend([0; 4]);
    }
    poly.extend(0.05f64.to_le_bytes());
    poly.extend(0.05f64.to_le_bytes());
    poly.extend([v.coord(0.0), v.coord(0.0)].concat());
    poly_args.push((11000, poly));
    let art = layer(
        v,
        [0, 0, 0, 0x98],
        "Art",
        vec![
            object(v, 1, &rect_args, Some([1.0, 0.0, 0.0, 1.0, -100.0, 100.0])),
            object(v, 2, &ellipse_args, Some([1.0, 0.0, 0.0, 1.0, 50.0, -50.0])),
            object(v, 3, &curve_args, None),
            list(b"grp ", vec![chunk(b"flgs", vec![0, 0, 0, 0x10]), object(v, 0x14, &poly_args, None), object(v, 2, &arc_args, None)]),
            object(v, 4, &[(30, [v.coord(0.0), v.coord(0.0)].concat())], None),
        ],
    );
    let mut guide = vec![0; 12];
    guide.extend((90_000_000i32).to_le_bytes());
    guide.extend([v.coord(36.0), v.coord(0.0), v.coord(36.0), v.coord(100.0), v.coord(36.0), v.coord(0.0)].concat());
    let guides = layer(v, [0x0a, 0, 1, 0x98], "Guides", vec![object(v, 0x16, &[(16000, guide)], None)]);
    let desktop =
        layer(v, [0x08, 0, 1, 0x98], "Desktop", vec![object(v, 1, &[(30, v.rect(10.0, 10.0, 0.0))], Some([1.0, 0.0, 0.0, 1.0, 400.0, 0.0]))]);
    let pages = vec![page(true, vec![guides, desktop]), page(false, vec![art])];
    std::iter::once(doc).chain(pages).collect()
}

/// A drawing of `version` with one page of each kind of object this reader reads, a text object
/// it doesn't, a master page with a guideline and a desktop object; compressed (version 7 on)
/// when `compress`.
pub fn sample(version: u16, compress: bool) -> Vec<u8> {
    let content = sample_content(version);
    let mut body = vec![chunk(b"vrsn", version.to_le_bytes().to_vec())];
    if compress {
        body.push(cmpr(&content));
    } else {
        body.extend(content);
    }
    riff(version, &body)
}

/// The sample of `version` as the program of that version saves it: a RIFF file before 14, then
/// a package (R25, R26); `compress` compresses the RIFF stream before 16 and deflates the package
/// members.
pub fn sample_file(version: u16, compress: bool) -> Vec<u8> {
    match version {
        ..1400 => sample(version, compress),
        1400..1600 => package14(sample(version, compress), compress),
        _ => {
            // The full version chunk comes first from 16; the reader doesn't use it.
            let fver: Vec<u8> = [u32::from(version), 1, 0, u32::from(version / 100)].iter().flat_map(|v| v.to_le_bytes()).collect();
            let mut body = vec![chunk(b"fver", fver), chunk(b"vrsn", version.to_le_bytes().to_vec())];
            body.extend(sample_content(version));
            package16(version, &body, compress, &[])
        }
    }
}

/// One member of a synthetic ZIP archive.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub data: Vec<u8>,
    pub deflate: bool,
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// A ZIP archive of `members`, stored or deflated, with `comment` after the end record (R24).
pub fn zip(members: &[Member], comment: &[u8]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for m in members {
        let packed = if m.deflate { deflate(&m.data) } else { m.data.clone() };
        let method: u16 = if m.deflate { 8 } else { 0 };
        // Version needed, flags, method, time, date, CRC-32, packed and full sizes, name length.
        let mut common = Vec::new();
        common.extend(20u16.to_le_bytes());
        common.extend(0u16.to_le_bytes());
        common.extend(method.to_le_bytes());
        common.extend([0; 4]);
        common.extend(crc32fast::hash(&m.data).to_le_bytes());
        common.extend((packed.len() as u32).to_le_bytes());
        common.extend((m.data.len() as u32).to_le_bytes());
        common.extend((m.name.len() as u16).to_le_bytes());
        let at = out.len() as u32;
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(&common);
        out.extend(0u16.to_le_bytes());
        out.extend(m.name.as_bytes());
        out.extend(&packed);
        dir.extend(0x0201_4b50u32.to_le_bytes());
        dir.extend(20u16.to_le_bytes());
        dir.extend(&common);
        // Extra and comment lengths, disk, internal and external attributes, header offset.
        dir.extend([0; 12]);
        dir.extend(at.to_le_bytes());
        dir.extend(m.name.as_bytes());
    }
    let dir_at = out.len() as u32;
    let n = members.len() as u16;
    out.extend(&dir);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(dir_at.to_le_bytes());
    out.extend((comment.len() as u16).to_le_bytes());
    out.extend(comment);
    out
}

/// A version 14 or 15 package: the RIFF file `riff` as `content/riffData.cdr` (R25).
pub fn package14(riff: Vec<u8>, deflate: bool) -> Vec<u8> {
    zip(&[Member { name: "content/riffData.cdr".into(), data: riff, deflate }], b"")
}

/// A version 16+ package of a drawing of `version` holding `children` (R26, R27): the chunk tree
/// in `content/root.dat`, each chunk body of more than 8 bytes moved to a data stream (the
/// document's and other chunks' to `data1.dat`, each page's to `page<n>.dat`, each other list's
/// to a stream named after its form type) behind a redirect record, and shorter bodies kept in
/// theirs. Lists stay in the tree. `extra` members are added to the archive.
pub fn package16(version: u16, children: &[Node], deflate: bool, extra: &[Member]) -> Vec<u8> {
    package16_with(version, children, deflate, extra, &[])
}

/// [`package16`], moving the lists whose form types are in `moved_lists` whole into their stream.
pub fn package16_with(version: u16, children: &[Node], deflate: bool, extra: &[Member], moved_lists: &[[u8; 4]]) -> Vec<u8> {
    let mut members = package16_members(version, children, deflate, moved_lists);
    members.extend(extra.iter().cloned());
    zip(&members, b"")
}

/// The members of a [`package16_with`] archive.
pub fn package16_members(version: u16, children: &[Node], deflate: bool, moved_lists: &[[u8; 4]]) -> Vec<Member> {
    let mut streams: Vec<(String, Vec<u8>)> = vec![("data1.dat".into(), Vec::new())];
    let mut body = form(version).to_vec();
    for c in children {
        let s = match c {
            Node::List(f, _) if *f != *b"doc " => {
                let name = if *f == *b"page" { format!("page{}", streams.len()) } else { String::from_utf8_lossy(f).trim().to_string() };
                streams.push((format!("{name}.dat"), Vec::new()));
                streams.len() - 1
            }
            _ => 0,
        };
        body.extend(redirected(c, s, &mut streams, moved_lists));
    }
    let mut root = b"RIFF".to_vec();
    root.extend((body.len() as u32).to_le_bytes());
    root.extend(body);
    let list: Vec<String> = streams.iter().map(|(n, _)| n.clone()).collect();
    let mut members = vec![
        Member { name: "content/root.dat".into(), data: root, deflate },
        Member { name: "content/dataFileList.dat".into(), data: list.join("\n").into_bytes(), deflate },
    ];
    members.extend(streams.into_iter().map(|(n, data)| Member { name: format!("content/data/{n}"), data, deflate }));
    members
}

/// `n` laid out for `root.dat`, its bodies moved into stream `s`.
fn redirected(n: &Node, s: usize, streams: &mut [(String, Vec<u8>)], moved_lists: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::new();
    match n {
        Node::List(f, kids) if !moved_lists.contains(f) => {
            let mut body = f.to_vec();
            body.extend(kids.iter().flat_map(|k| redirected(k, s, streams, moved_lists)));
            put(&mut out, b"LIST", body.len() as u32, &body, body.len());
        }
        _ => {
            // A moved list's children are laid out in the stream by the same rule.
            let (id, data) = match n {
                Node::Chunk(id, data) => (*id, data.clone()),
                Node::List(f, kids) => {
                    let mut body = f.to_vec();
                    for k in kids {
                        body.extend(redirected(k, s, streams, moved_lists));
                    }
                    (*b"LIST", body)
                }
            };
            let mut rec = Vec::new();
            if data.len() <= 8 && id != *b"LIST" {
                rec.extend(u32::MAX.to_le_bytes());
                rec.extend((data.len() as u32).to_le_bytes());
                rec.extend(&data);
                rec.resize(16, 0);
            } else {
                let Some((_, stream)) = streams.get_mut(s) else { return out };
                rec.extend((s as u32).to_le_bytes());
                rec.extend((data.len() as u32).to_le_bytes());
                rec.extend((stream.len() as u32).to_le_bytes());
                rec.extend(0u32.to_le_bytes());
                stream.extend(&data);
            }
            put(&mut out, &id, 16, &rec, 16);
        }
    }
    out
}

/// The radius the base curve of a polygon lies on, 1000 mm, in points (R18).
pub const POLYGON_SIDE: f64 = 1000.0 / 25.4 * 72.0;

/// The shape of a drawn object in a file of version 1 or 2 (R43, R44), sizes in points.
#[derive(Clone, Debug)]
pub enum WlShape {
    Rect {
        w: f64,
        h: f64,
        radius: f64,
    },
    /// The two angle fields are written as given.
    Ellipse {
        w: f64,
        h: f64,
        angles: (i16, i16),
    },
    /// Points with their type bytes, as [`V::points`] takes them.
    Curve(Vec<(f64, f64, u8)>),
    Text,
}

/// A drawn object's record of a version 1 file (R42, R43, R44): `shape` placed by `matrix`
/// `[a, b, c, d, e, f]` with offsets in points, a uniform fill of `fill` and an outline of a width
/// in points and a color. The record's point holds the matrix's x offset and its `ty` the y
/// offset. [`wl_file`] moves the fill and the shape to their places in a version 2 file.
pub fn wl_object(shape: WlShape, matrix: [f64; 6], fill: Option<[u8; 5]>, outline: Option<(f64, [u8; 5])>) -> Vec<u8> {
    let v = V(300);
    let (kind, body): (u8, Vec<u8>) = match shape {
        WlShape::Rect { w, h, radius } => (0, [v.coord(w), v.coord(h), v.coord(radius), vec![0; 2]].concat()),
        WlShape::Ellipse { w, h, angles } => (1, [v.coord(w), v.coord(h), angles.0.to_le_bytes().to_vec(), angles.1.to_le_bytes().to_vec()].concat()),
        WlShape::Curve(points) => (2, v.points(&points)),
        WlShape::Text => (3, vec![0; 30]),
    };
    let mut r = vec![0u8; (114 + body.len()).max(118)];
    r[..4].copy_from_slice(&WL_RECORD_START);
    r[26] = 0x40;
    r[27] = 0x20;
    let size = (r.len() - 32) as u16;
    r[28..30].copy_from_slice(&size.to_le_bytes());
    let [a, b, c, d, e, f] = matrix;
    r[32..34].copy_from_slice(&v.coord(e));
    let fixed = |x: f64| ((x * 65536.0).round() as i32).to_le_bytes();
    // a, b, tx, c, d, ty: x' = a x + b y + tx, y' = c x + d y + ty.
    for (k, x) in [a, c, 0.0, b, d, f / 72.0 * 1000.0].into_iter().enumerate() {
        r[36 + 4 * k..40 + 4 * k].copy_from_slice(&fixed(x));
    }
    r[60] = kind;
    if let Some((width, color)) = outline {
        r[67] = 1;
        r[68..70].copy_from_slice(&v.coord(width));
        r[74..79].copy_from_slice(&color);
    }
    if let Some(color) = fill {
        r[94] = 1;
        r[95..100].copy_from_slice(&color);
    }
    r[114..114 + body.len()].copy_from_slice(&body);
    r
}

/// The u32 that starts every record of a version 1 or 2 file (R42).
const WL_RECORD_START: [u8; 4] = 24u32.to_le_bytes();

/// A group or layer record of a version 1 or 2 file (R42): 28 bytes.
pub fn wl_group() -> Vec<u8> {
    let mut r = vec![0u8; 28];
    r[..4].copy_from_slice(&WL_RECORD_START);
    r[26] = 1;
    r[27] = 0x60;
    r
}

/// A drawn object's record of a version 1 file laid out as in a version 2 file (R43): 11 more bytes
/// before the fill and 11 more before the shape. Group records stay as they are.
fn wl_v2_record(rec: &[u8]) -> Vec<u8> {
    if rec.get(26).is_none_or(|flags| flags & 0x40 == 0) || rec.len() < 114 {
        return rec.to_vec();
    }
    let mut out = [&rec[..94], &[0; 11], &rec[94..114], &[0; 11], &rec[114..]].concat();
    let size = (out.len() - 32) as u16;
    out[28..30].copy_from_slice(&size.to_le_bytes());
    out
}

/// A file of version 1 or 2 (R40, R41): the header with `marker` (`e` for version 1, `l` or `m`
/// for version 2), a page of `page` points, the `records` and an empty font table. A version 1
/// file's settings start after the header; a version 2 file's start further on, where a picture
/// lies in the files of that version, and its drawn objects are laid out as [`wl_v2_record`] says.
pub fn wl_file(marker: u8, page: (f64, f64), records: &[Vec<u8>]) -> Vec<u8> {
    let v = V(300);
    let settings = if marker == b'e' { 28u32 } else { 40 };
    let start = 64u32;
    let mut out = vec![0u8; start as usize];
    out[..4].copy_from_slice(&[b'W', b'L', marker, 0]);
    let (w, h) = page;
    let page_box = settings as usize + 2;
    out[page_box..page_box + 8].copy_from_slice(&[v.coord(-w / 2.0), v.coord(h / 2.0), v.coord(w / 2.0), v.coord(-h / 2.0)].concat());
    for r in records {
        if marker == b'e' {
            out.extend(r);
        } else {
            out.extend(wl_v2_record(r));
        }
    }
    let end = out.len() as u32;
    out.extend([0; 2]);
    let trailer = out.len() as u32;
    for (k, offset) in [settings, start, end, trailer, trailer - 2].into_iter().enumerate() {
        out[4 + 4 * k..8 + 4 * k].copy_from_slice(&offset.to_le_bytes());
    }
    out
}

/// A drawing of version 1 or 2 with a group record and one of each kind of object: a rounded
/// rectangle with a fill and an outline, an ellipse, a closed curve and a text object, front to
/// back.
pub fn wl_sample(marker: u8) -> Vec<u8> {
    let (red, black) = (color3(1, [0, 100, 100, 0]), color3(1, [0, 0, 0, 100]));
    let curve = vec![(0.0, 0.0, 0x08), (50.0, 0.0, 0x40), (50.0, 20.0, 0xC0), (20.0, 50.0, 0xC0), (0.0, 50.0, 0x88)];
    let records = [
        wl_object(WlShape::Rect { w: 100.0, h: 50.0, radius: 5.0 }, [1.0, 0.0, 0.0, 1.0, -100.0, 100.0], Some(red), Some((2.0, black))),
        wl_group(),
        wl_object(WlShape::Ellipse { w: 40.0, h: -40.0, angles: (0, 0) }, [1.0, 0.0, 0.0, 1.0, 50.0, -50.0], Some(red), None),
        wl_object(WlShape::Curve(curve), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0], None, Some((2.0, black))),
        wl_object(WlShape::Text, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], Some(black), None),
    ];
    wl_file(marker, (612.0, 792.0), &records)
}
