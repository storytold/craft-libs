// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! The Form XObject for a whole picture, and what every item shares: clips and alpha.

use std::collections::HashMap;
use std::sync::Arc;

use crate::cos::{Dict, ObjRef, Object};
use craft_metafile::{Picture, PlacedClip, PlacedItem};
use kurbo::{BezPath, Rect};

use super::notes::MetafileNotes;
use super::objects::{Canvas, ObjectTable, Res, name, real, reals, too_complex};
use super::{MAX_CONTENT_BYTES, MetafileError, MetafilePdf};

/// The largest side of a drawing, in points; past it the frame is not a drawing anyone placed.
const MAX_SIDE_PT: f64 = 1.0e6;

/// Everything one conversion builds while walking the placed items.
pub(crate) struct Emitter<'a> {
    pub(crate) pic: &'a Picture,
    pub(crate) table: ObjectTable,
    pub(crate) canvas: Canvas,
    pub(crate) notes: MetafileNotes,
    alphas: HashMap<u8, ObjRef>,
    pub(crate) fonts: HashMap<usize, ObjRef>,
    pub(crate) patterns: HashMap<usize, ObjRef>,
    /// The image of each sampled tile (by `Arc` address), written once however many shapes it fills.
    pub(crate) sampled: HashMap<usize, ObjRef>,
    /// The region and clip paths of the `q` left open for the items that share them.
    open_clip: Option<OpenClip>,
}

struct OpenClip {
    region: Option<Arc<BezPath>>,
    clips: Vec<Arc<PlacedClip>>,
}

impl OpenClip {
    /// Whether an item with this region and these clips is limited by the same objects.
    fn matches(&self, region: Option<&Arc<BezPath>>, clips: &[Arc<PlacedClip>]) -> bool {
        let same_region = match (&self.region, region) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same_region && self.clips.len() == clips.len() && self.clips.iter().zip(clips).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

pub(crate) fn emit_document(pic: &Picture) -> Result<MetafilePdf, MetafileError> {
    let (w, h) = (f64::from(pic.width), f64::from(pic.height));
    if !pic.has_size() || w > MAX_SIDE_PT || h > MAX_SIDE_PT {
        return Err(MetafileError::BadSize(w, h));
    }
    // The picture is in points, y down: placed at the identity, then flipped by the form's /Matrix.
    let placed = pic.place(Rect::new(0.0, 0.0, w, h), [0.0; 4]);
    let mut e = Emitter {
        pic,
        table: ObjectTable::default(),
        canvas: Canvas::default(),
        notes: MetafileNotes::default(),
        alphas: HashMap::new(),
        fonts: HashMap::new(),
        patterns: HashMap::new(),
        sampled: HashMap::new(),
        open_clip: None,
    };
    e.notes.skipped_records = pic.skipped_records;
    e.notes.truncated = pic.truncated;
    e.notes.dropped_images = pic.dropped_images;
    e.notes.ignored_clips = pic.ignored_clips;
    e.notes.unplayed_raster_ops = pic.unplayed_raster_ops;
    e.notes.dropped_items = pic.items.len().saturating_sub(placed.len());
    e.prologue(placed.iter().any(|i| matches!(i, PlacedItem::Text { .. })))?;
    for item in &placed {
        e.canvas.charged = e.table.used();
        e.item(item)?;
        if e.canvas.out.len().saturating_add(e.table.used()) > MAX_CONTENT_BYTES {
            return Err(too_complex());
        }
    }
    e.close_clip();
    e.finish(w, h)
}

impl Emitter<'_> {
    fn item(&mut self, item: &PlacedItem) -> Result<(), MetafileError> {
        match item {
            PlacedItem::Path { .. } => self.path_item(item),
            PlacedItem::Bitmap { .. } => self.bitmap_item(item),
            PlacedItem::Pattern { .. } => self.pattern_item(item),
            PlacedItem::Text { .. } => self.text_item(item),
        }
    }

    /// Settle every graphics-state parameter the items rely on but do not always write, so the
    /// drawing looks the same wherever the form is placed: constant alpha, blend mode, soft mask,
    /// overprint, miter limit and dash in one `ExtGState`, and the text state when text follows.
    fn prologue(&mut self, text: bool) -> Result<(), MetafileError> {
        let mut d = Dict::new();
        d.set(b"Type".to_vec(), name(b"ExtGState"));
        for key in [&b"CA"[..], b"ca"] {
            d.set(key.to_vec(), Object::Int(1));
        }
        d.set(b"BM".to_vec(), name(b"Normal"));
        d.set(b"SMask".to_vec(), name(b"None"));
        for key in [&b"OP"[..], b"op"] {
            d.set(key.to_vec(), Object::Bool(false));
        }
        d.set(b"ML".to_vec(), Object::Int(10));
        d.set(b"D".to_vec(), Object::Array(vec![Object::Array(Vec::new()), Object::Int(0)]));
        let id = self.table.push(Object::Dict(d))?;
        let n = self.canvas.name(Res::ExtGState, id);
        self.canvas.name_op(&n, "gs");
        if text {
            self.canvas.op("0 Tc 0 Tw 100 Tz 0 Tr 0 Ts");
        }
        Ok(())
    }

    fn finish(mut self, w: f64, h: f64) -> Result<MetafilePdf, MetafileError> {
        let mut d = Dict::new();
        d.set(b"Type".to_vec(), name(b"XObject"));
        d.set(b"Subtype".to_vec(), name(b"Form"));
        d.set(b"BBox".to_vec(), reals(&[0.0, 0.0, w, h]));
        // The picture's y axis points down; the form turns it up.
        d.set(b"Matrix".to_vec(), reals(&[1.0, 0.0, 0.0, -1.0, 0.0, h]));
        d.set(b"Resources".to_vec(), Object::Dict(self.canvas.resources()));
        let root = self.table.push_stream(d, &self.canvas.out)?;
        Ok(MetafilePdf { width: w, height: h, objects: self.table.objects, root, notes: self.notes })
    }

    /// Limit the next item to its region and clip paths, written once for consecutive items
    /// that share them, then open the item's own `q`.
    pub(crate) fn begin(&mut self, region: Option<&Arc<BezPath>>, clips: &[Arc<PlacedClip>]) -> Result<(), MetafileError> {
        let same = match &self.open_clip {
            Some(open) => open.matches(region, clips),
            None => region.is_none() && clips.is_empty(),
        };
        if !same {
            self.close_clip();
            if region.is_some() || !clips.is_empty() {
                self.canvas.op("q");
                if let Some(r) = region {
                    self.clip_path(r, false)?;
                }
                for c in clips {
                    self.clip_path(&c.path, c.even_odd)?;
                }
                self.open_clip = Some(OpenClip { region: region.cloned(), clips: clips.to_vec() });
            }
        }
        self.canvas.op("q");
        Ok(())
    }

    /// Close the `q` that holds the clips, if one is open.
    fn close_clip(&mut self) {
        if self.open_clip.take().is_some() {
            self.canvas.op("Q");
        }
    }

    pub(crate) fn end(&mut self) {
        self.canvas.op("Q");
    }

    pub(crate) fn clip_path(&mut self, path: &BezPath, even_odd: bool) -> Result<(), MetafileError> {
        self.canvas.path(path)?;
        self.canvas.op(if even_odd { "W*" } else { "W" });
        self.canvas.op("n");
        Ok(())
    }

    /// Select constant alpha `a` (0..=254) for the fill and the stroke that follow; opaque
    /// needs nothing.
    pub(crate) fn alpha(&mut self, a: u8) -> Result<(), MetafileError> {
        if a == u8::MAX {
            return Ok(());
        }
        let id = match self.alphas.get(&a) {
            Some(id) => *id,
            None => {
                let mut d = Dict::new();
                d.set(b"Type".to_vec(), name(b"ExtGState"));
                d.set(b"CA".to_vec(), real(f64::from(a) / 255.0));
                d.set(b"ca".to_vec(), real(f64::from(a) / 255.0));
                let id = self.table.push(Object::Dict(d))?;
                self.alphas.insert(a, id);
                id
            }
        };
        let n = self.canvas.name(Res::ExtGState, id);
        self.canvas.name_op(&n, "gs");
        Ok(())
    }
}
