//! A placed glyph with source mapping, geometry and optional application-owned artwork.

use kurbo::{Affine, BezPath, Point};

/// Application-owned payloads and conversion to document artwork.
pub trait Artwork {
    /// Bitmap glyph data.
    type Image: Clone + std::fmt::Debug;
    /// Colour glyph data.
    type Colour: Clone + std::fmt::Debug;
    /// Curved-baseline metadata.
    type Bend: Clone + std::fmt::Debug;
    /// Application document node.
    type Node;
    /// Transform from image pixels to font space.
    fn image_transform(image: &Self::Image) -> Affine;
    /// Place a bitmap in document space.
    fn image_node(image: &Self::Image, transform: Affine) -> Self::Node;
    /// Place colour artwork in document space.
    fn colour_node(colour: &Self::Colour, transform: Affine) -> Self::Node;
}

/// A glyph after shaping and composition. Coordinates are in the composer's text space;
/// `xf` maps font space to text space; `pivot`, `pair_rise`, `turn_center` and
/// `unturned` refer to font space. Image, colour artwork and bend metadata
/// stay generic so the model does not own an application's document or rendering types.
#[derive(Clone, Debug)]
pub struct PositionedGlyph<A: Artwork> {
    /// Outline in text space. Its contours run the way the font draws them, except in horizontal
    /// type with an underline or strikethrough whose glyphs run both ways (`glyf` and `CFF` fonts
    /// together): there the fewer glyphs are turned round to run as the others do.
    pub outline: BezPath,
    /// Index of the run (`TextObject::runs`) the glyph came from.
    pub run: usize,
    /// Byte offset of the source character (cluster start) in the plain text.
    pub byte: usize,
    /// Pen position on the baseline (leading edge of the glyph).
    pub origin: Point,
    /// Advance along the baseline (includes tracking and justification space).
    pub advance: f64,
    /// Number of source bytes covered by the glyph's cluster.
    pub len: usize,
    /// Baseline direction in radians (0 = horizontal; non-zero for type on a path).
    pub angle: f64,
    /// Index into the composed line list.
    pub line: usize,
    /// Identifier of the face that supplied the glyph.
    pub font_id: u32,
    /// The glyph's id in that face.
    pub gid: u32,
    /// Font units (y down) → text space: where the glyph is
    /// drawn, also for glyphs without an outline (spaces).
    pub xf: Affine,
    /// True when the logical leading edge is the glyph’s right edge.
    pub rtl: bool,
    /// Vertical type: the glyph stands upright in a cell of its own down the column, which its
    /// Vertical Scale measures, its tracking and kerning included.
    /// False for a glyph lying on its side, a tate-chu-yoko glyph, a combining mark in another
    /// glyph's cell and an inline graphic.
    pub upright: bool,
    /// How much wider than its font draws it the glyph is drawn by its paragraph's Glyph Scaling
    /// (Justification…), Desired and justification together: 1 at 100%. Horizontal Scale isn't
    /// included.
    pub scale: f64,
    /// A colour bitmap glyph (emoji), drawn through `xf` instead of an outline: its `outline` is
    /// empty. Also a COLR glyph whose paints documents have no form for, drawn as an image.
    pub image: Option<A::Image>,
    /// A colour glyph's art (COLR layers, an SVG document's art), drawn through `xf` instead of an
    /// outline: a group in font units (y down). Its `outline` is empty.
    pub colour: Option<A::Colour>,
    /// Type on a curved path in a script whose letters join: the glyph's `outline` is bent along
    /// the path (described by its bend metadata) so it meets its neighbours, and `xf` is only
    /// the straight glyph nearest it (for the caret, hit testing and tools). `None`: the glyph is drawn through `xf`.
    pub bend: Option<A::Bend>,
    /// In font units, `xf * unturned` places the glyph without Character Rotation, centered
    /// in its cell. The identity when the glyph has no rotation.
    pub unturned: Affine,
    /// In font units, `xf * pivot` is the drawn pen before the font's glyph offsets.
    /// A horizontal cluster carries that pen around its cell center when it turns.
    pub pivot: Point,
    /// In font units, how far the font's pair kerning lifts the pen of a character that Character
    /// Rotation turns: `xf * unturned` puts the point this far below [`Self::pivot`] on the baseline.
    /// 0 without rotation, where the pen leaves the lift out.
    pub pair_rise: f64,
    /// Character Rotation center in font units, including the prospective center at zero rotation.
    pub turn_center: Point,
    /// A ligature (one glyph that alone stands for several characters, grapheme clusters, of the
    /// text): the caret stop between each two of them, in logical order, as the byte offset of the
    /// later character and how far the caret stands along the glyph's own width ([`Self::width`])
    /// from its logical leading edge, 0 to 1. Use the font's ligature carets (vertical ligature
    /// carets for a glyph standing upright in vertical type) when it lists one for each stop,
    /// else the width divided
    /// equally among the characters. Empty for any other glyph.
    pub carets: Vec<(usize, f64)>,
    /// The glyph's own width along its advance in text space: its font advance at its size,
    /// Horizontal Scale and glyph scaling, without the tracking, kerning, justification space and
    /// kashida that [`Self::advance`] includes after it (to its right in horizontal type). For a
    /// glyph standing upright in vertical type ([`Self::upright`]), the length of its cell down the
    /// column with the Proportional Metrics change to it, and for a tate-chu-yoko glyph its advance.
    /// A turned horizontal glyph takes its share of the rotated cell.
    pub width: f64,
    /// How far right of the left end of its advance the glyph's own width ([`Self::width`]) starts,
    /// in text space: the font's placement of the glyph (`GPOS` x placement), less a leading space
    /// taken off, plus the manual kerning of right-to-left text, which moves the glyph right so that
    /// the space it adds lies on the glyph's left. 0 for a glyph standing upright or set across the
    /// column in vertical type, and for an inline graphic. An upright glyph in vertical type on a
    /// path stands with its top toward the path's start, and its cell starts at its top: 0.12 em
    /// before the pen without the font's vertical metrics.
    pub width_start: f64,
    /// A glyph of a warichu block: the byte offset of the block's first character, which names the
    /// block. The block's lines share its line of text, so hit testing takes the block line nearest
    /// the point before the nearest caret stop along it. `None` for any other glyph.
    pub warichu: Option<usize>,
    /// A glyph of a warichu block: the baseline of its block line across the line, from the
    /// line's baseline before Character Alignment moves the glyph (y down). It names the block
    /// line whatever the alignment of each character on it. 0 for any other glyph.
    pub warichu_line: f64,
    /// Type on an open path that starts before the path: the glyph's middle falls before the
    /// path's start, so it draws nothing (its `outline` is empty and it has no image or colour
    /// art), hit testing and Touch Type skip it while a glyph is drawn, and exports leave it out.
    /// It stays in the layout for the caret, at the path's start with no advance or width, and its
    /// ligature carets stand there too.
    pub off_path: bool,
}

impl<A: Artwork> PositionedGlyph<A> {
    /// Source caret stops as fractions of glyph width.
    pub fn width_stops(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        std::iter::once((self.byte, 0.0)).chain(self.carets.iter().copied()).chain(std::iter::once((self.byte + self.len, 1.0)))
    }

    /// Source caret stops measured from the logical leading edge.
    pub fn stops_along(&self, extent: f64) -> impl Iterator<Item = (usize, f64)> + '_ {
        let (width, start) = if self.width > 0.0 && self.width.is_finite() {
            (self.width, if self.width_start.is_finite() { self.width_start } else { 0.0 })
        } else {
            (extent, 0.0)
        };
        let ends = (self.byte, self.byte + self.len);
        self.width_stops().map(move |(b, f)| {
            if b == ends.0 {
                (b, 0.0)
            } else if b == ends.1 {
                (b, extent)
            } else if self.rtl {
                (b, extent - start - (1.0 - f) * width)
            } else {
                (b, start + f * width)
            }
        })
    }

    /// Distance from the logical leading edge to the source byte's caret.
    pub fn caret_offset(&self, byte: usize, extent: f64) -> f64 {
        if byte <= self.byte || self.len == 0 {
            return 0.0;
        }
        let mut from = (self.byte, 0.0);
        for (b, d) in self.stops_along(extent).skip(1) {
            if byte <= b {
                let span = b.saturating_sub(from.0).max(1) as f64;
                return from.1 + (d - from.1) * (byte - from.0) as f64 / span;
            }
            from = (b, d);
        }
        extent
    }

    /// Bitmap data and its transform into text space.
    pub fn placed_image(&self) -> Option<(&A::Image, Affine)> {
        self.image.as_ref().map(|image| (image, self.xf * A::image_transform(image)))
    }

    /// Bitmap artwork placed in document space.
    pub fn placed_image_node(&self, to_doc: Affine) -> Option<A::Node> {
        let (image, to_text) = self.placed_image()?;
        Some(A::image_node(image, to_doc * to_text))
    }

    /// Colour artwork placed in document space.
    pub fn placed_colour(&self, to_doc: Affine) -> Option<A::Node> {
        Some(A::colour_node(self.colour.as_ref()?, to_doc * self.xf))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[derive(Clone, Debug)]
    struct TestArt;
    impl Artwork for TestArt {
        type Image = Affine;
        type Colour = ();
        type Bend = ();
        type Node = Affine;
        fn image_transform(image: &Affine) -> Affine {
            *image
        }
        fn image_node(_: &Affine, transform: Affine) -> Affine {
            transform
        }
        fn colour_node(_: &(), transform: Affine) -> Affine {
            transform
        }
    }
    fn glyph() -> PositionedGlyph<TestArt> {
        PositionedGlyph {
            outline: BezPath::new(),
            run: 0,
            byte: 3,
            origin: Point::ZERO,
            advance: 12.0,
            len: 4,
            angle: 0.0,
            line: 0,
            font_id: 1,
            gid: 4,
            xf: Affine::translate((3.0, 5.0)),
            rtl: false,
            upright: true,
            scale: 1.0,
            image: Some(Affine::scale(2.0)),
            colour: Some(()),
            bend: None,
            unturned: Affine::IDENTITY,
            pivot: Point::new(2.0, 3.0),
            pair_rise: 4.0,
            turn_center: Point::new(8.0, 9.0),
            carets: vec![(5, 0.5)],
            width: 10.0,
            width_start: 1.0,
            warichu: None,
            warichu_line: 0.0,
            off_path: false,
        }
    }
    #[trial]
    fn feature_config_caret_mapping_tracks_ligatures_rtl_and_kerning() {
        let mut g = glyph();
        assert_eq!((g.caret_offset(3, 12.0), g.caret_offset(5, 12.0), g.caret_offset(7, 12.0)), (0.0, 6.0, 12.0));
        assert_eq!(g.caret_offset(4, 12.0), 3.0);
        g.rtl = true;
        assert_eq!(g.caret_offset(5, 12.0), 6.0);
        assert_eq!(g.caret_offset(5, 8.0), 2.0);
        g.width = f64::NAN;
        assert_eq!(g.caret_offset(5, 8.0), 4.0);
    }
    #[trial]
    fn feature_config_vertical_and_rotated_glyph_geometry_survives_clone() {
        let g = glyph();
        let copy = g.clone();
        assert!(copy.upright);
        assert_eq!(copy.xf * copy.pivot, Point::new(5.0, 8.0));
        assert_eq!(copy.pair_rise, 4.0);
        assert_eq!(copy.xf * copy.turn_center, Point::new(11.0, 14.0));
        assert_ne!(copy.pivot, copy.turn_center);
        assert_eq!(copy.caret_offset(5, 12.0), g.caret_offset(5, 12.0));
    }
    #[trial]
    fn feature_config_artwork_uses_the_same_composition_order() {
        let g = glyph();
        let doc = Affine::translate((10.0, 20.0));
        let (_, image) = g.placed_image().unwrap();
        assert_eq!(image, g.xf * Affine::scale(2.0));
        assert_eq!(g.placed_image_node(doc), Some(doc * image));
        assert_eq!(g.placed_colour(doc), Some(doc * g.xf));
        let mut empty = g;
        empty.image = None;
        empty.colour = None;
        assert!(empty.placed_image_node(doc).is_none());
        assert!(empty.placed_colour(doc).is_none());
    }
}
