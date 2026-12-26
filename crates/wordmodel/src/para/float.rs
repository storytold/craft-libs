use super::{Deserialize, Serialize};

/// How a floating object is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Wrap {
    /// In line with text (not floating).
    #[default]
    Inline,
    Square,
    Tight,
    Through,
    TopAndBottom,
    BehindText,
    InFrontOfText,
}

/// Which sides of a Square, Tight or Through object text may flow on (`@wrapText`, ECMA-376
/// Part 1, §20.4.3.7 `ST_WrapText`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WrapText {
    /// Both sides of the object.
    #[default]
    BothSides,
    /// Only the left side: the band to the object's right stays empty.
    Left,
    /// Only the right side.
    Right,
    /// Only whichever side has more room, decided per line.
    Largest,
}

impl WrapText {
    /// From the OOXML value (`bothSides`, `left`, `right`, `largest`).
    pub fn from_ooxml(v: &str) -> Option<WrapText> {
        let v = v.trim();
        if v.eq_ignore_ascii_case("bothSides") || v.eq_ignore_ascii_case("both") {
            Some(WrapText::BothSides)
        } else if v.eq_ignore_ascii_case("left") {
            Some(WrapText::Left)
        } else if v.eq_ignore_ascii_case("right") {
            Some(WrapText::Right)
        } else if v.eq_ignore_ascii_case("largest") {
            Some(WrapText::Largest)
        } else {
            None
        }
    }

    /// The OOXML value.
    pub fn ooxml(self) -> &'static str {
        match self {
            WrapText::BothSides => "bothSides",
            WrapText::Left => "left",
            WrapText::Right => "right",
            WrapText::Largest => "largest",
        }
    }

    pub fn is_both(&self) -> bool {
        *self == WrapText::BothSides
    }
}

/// What a floating object's offset is relative to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Anchor {
    #[default]
    Column,
    Margin,
    Page,
    Paragraph,
    /// The page's left margin area (from the page's left edge to the text).
    LeftMargin,
    /// The page's right margin area (from the text to the page's right edge).
    RightMargin,
    /// The page's top margin area (from the page's top edge to the text).
    TopMargin,
    /// The page's bottom margin area (from the text to the page's bottom edge).
    BottomMargin,
    /// The inside margin (left on odd pages, right on even pages when mirrored).
    InsideMargin,
    /// The outside margin.
    OutsideMargin,
    /// The anchor character (horizontal only).
    Character,
    /// The anchor line (vertical only).
    Line,
}

/// Alignment of a floating object within its [`Anchor`] area, instead of an offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FloatAlign {
    /// Left or top.
    Start,
    Center,
    /// Right or bottom.
    End,
    Inside,
    Outside,
}

/// What an anchored object's relative width or height is a share of (`relativeFrom` of
/// `wp14:sizeRelH` and `wp14:sizeRelV`, [MS-ODRAWXML]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SizeFrom {
    /// The page's text area (the page less its margins).
    Margin,
    Page,
    LeftMargin,
    RightMargin,
    TopMargin,
    BottomMargin,
    InsideMargin,
    OutsideMargin,
}

impl SizeFrom {
    /// From a `relativeFrom` for a width (`horizontal`) or a height.
    pub fn from_ooxml(v: &str, horizontal: bool) -> Option<SizeFrom> {
        Some(match (v, horizontal) {
            ("margin", _) => SizeFrom::Margin,
            ("page", _) => SizeFrom::Page,
            ("leftMargin", true) => SizeFrom::LeftMargin,
            ("rightMargin", true) => SizeFrom::RightMargin,
            ("topMargin", false) => SizeFrom::TopMargin,
            ("bottomMargin", false) => SizeFrom::BottomMargin,
            ("insideMargin", _) => SizeFrom::InsideMargin,
            ("outsideMargin", _) => SizeFrom::OutsideMargin,
            _ => return None,
        })
    }

    pub fn ooxml(self) -> &'static str {
        match self {
            SizeFrom::Margin => "margin",
            SizeFrom::Page => "page",
            SizeFrom::LeftMargin => "leftMargin",
            SizeFrom::RightMargin => "rightMargin",
            SizeFrom::TopMargin => "topMargin",
            SizeFrom::BottomMargin => "bottomMargin",
            SizeFrom::InsideMargin => "insideMargin",
            SizeFrom::OutsideMargin => "outsideMargin",
        }
    }
}

/// An anchored object's width or height as a share of the page or a margin (`wp14:sizeRelH` with
/// `wp14:pctWidth`, `wp14:sizeRelV` with `wp14:pctHeight`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelSize {
    pub from: SizeFrom,
    /// Thousandths of a percent: 100000 is the whole length. 0 leaves the object its own size, as
    /// Word does.
    pub pct: u32,
}

impl RelSize {
    /// The most a file's share is read as (ten times the length); Word draws a larger share at
    /// that size too, past the page.
    pub const MAX_PCT: u32 = 1_000_000;

    /// The length this share gives of `base` (points), `None` for a share of 0.
    pub fn of(self, base: f32) -> Option<f32> {
        (self.pct > 0).then(|| base.max(0.0) * self.pct as f32 / 100_000.0)
    }
}

impl FloatAlign {
    /// From an OOXML alignment (`wp:align`, `w:tblpXSpec`, `w:tblpYSpec`).
    pub fn from_ooxml(v: &str) -> Option<FloatAlign> {
        match v {
            "left" | "top" => Some(FloatAlign::Start),
            "center" => Some(FloatAlign::Center),
            "right" | "bottom" => Some(FloatAlign::End),
            "inside" => Some(FloatAlign::Inside),
            "outside" => Some(FloatAlign::Outside),
            _ => None,
        }
    }

    /// The OOXML name on the horizontal (`left`, `right`) or vertical (`top`, `bottom`) axis.
    pub fn ooxml(self, horizontal: bool) -> &'static str {
        match (self, horizontal) {
            (FloatAlign::Start, true) => "left",
            (FloatAlign::Start, false) => "top",
            (FloatAlign::Center, _) => "center",
            (FloatAlign::End, true) => "right",
            (FloatAlign::End, false) => "bottom",
            (FloatAlign::Inside, _) => "inside",
            (FloatAlign::Outside, _) => "outside",
        }
    }
}

/// Floating placement (ignored when `wrap` is `Inline`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", from = "FloatDe", into = "FloatSer")]
pub struct Float {
    pub wrap: Wrap,
    /// The sides text wraps on (Square, Tight and Through).
    #[serde(skip_serializing_if = "WrapText::is_both")]
    pub wrap_text: WrapText,
    pub h_rel: Anchor,
    pub v_rel: Anchor,
    /// Offsets, points (used when the matching alignment is `None`).
    pub x: f32,
    pub y: f32,
    /// Alignments within the anchor area; they take precedence over the offsets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h_align: Option<FloatAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v_align: Option<FloatAlign>,
    /// Distance from surrounding text at the left and right (points).
    pub dist_left: f32,
    pub dist_right: f32,
    /// Distance from surrounding text above and below (points).
    pub dist_top: f32,
    pub dist_bottom: f32,
    /// Room around the object for effects such as shadows (left, top, right, bottom, points),
    /// inline or floating: lines and surrounding text keep clear of it. Rotation's own overhang
    /// is not in here: it follows from [`Float::rot`] (see [`Float::spin_pad`]).
    pub effect: [f32; 4],
    /// Rotation clockwise about the object's centre, degrees (DrawingML `a:xfrm/@rot`). Offsets
    /// and the size stay those of the unrotated frame, as in Word; see [`Float::spin`].
    #[serde(skip_serializing_if = "is_zero")]
    pub rot: f32,
    /// Mirrored left to right / top to bottom (`a:xfrm/@flipH`, `@flipV`).
    #[serde(skip_serializing_if = "is_false")]
    pub flip_h: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub flip_v: bool,
    /// The outline Tight and Through wrapping follow (`wp:wrapPolygon`), in the object's own
    /// (unrotated) frame; `None` = derived from the object (see [`crate::wrap`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap_polygon: Option<std::sync::Arc<crate::wrap::WrapPolygon>>,
    /// What the drawing is, for screen readers and exports (`wp:docPr` `@descr`, `@title` and the
    /// decorative mark). See `InlineObject::alt_text`.
    #[serde(skip_serializing_if = "AltText::is_empty")]
    pub alt: AltText,
    /// Hidden (`wp:docPr/@hidden`, VML `visibility:hidden`): kept and saved, but neither drawn nor
    /// laid out, as Word for Windows does (Word for Mac draws hidden VML shapes).
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// Anchored in a table cell but placed on the page, not in the cell (`wp:anchor/@layoutInCell`
    /// off, any VML shape in a header or footer): a picture watermark in a header that starts with a table.
    #[serde(skip_serializing_if = "is_false")]
    pub outside_cell: bool,
    /// Stacking order among the floating objects of its layer, one more than the file's
    /// (`wp:anchor/@relativeHeight`, ODF's `draw:z-index`), so a file's lowest, 0, is 1: a higher
    /// one is drawn over a lower one, whatever their order in the text, as Word does. 0 = none
    /// (objects inserted by the app, or from other formats): stacks above every object that has
    /// one, in text order.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub z: u32,
    /// The page a drawing anchored to a page is on, from 1 (ODF's `text:anchor-page-number`,
    /// §19.872); 0 = anchored to its paragraph or not said. Kept for saving: the layout places a
    /// drawing on its anchor paragraph's page.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub page: u32,
    /// The width and the height as a share of the page or a margin (`wp14:sizeRelH`,
    /// `wp14:sizeRelV`), which Word sizes the object by instead of its own size: a cover page's
    /// sidebar is as tall as any page. See [`RelSize`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rel_w: Option<RelSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rel_h: Option<RelSize>,
    /// Turned, but the file keeps no room for the turn (`wp:effectExtent` missing or zero, as
    /// files from other tools have): Word then keeps an inline one's line to its frame and lets
    /// the turned object overhang it (see [`Float::line_pad`]). Cleared by [`Float::set_spin`].
    #[serde(skip_serializing_if = "is_false")]
    pub bare_turn: bool,
}

/// Deserialization shadow for [`Float`] accepting the legacy single `"dist"` key alongside
/// `"distLeft"` and `"distRight"`.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FloatDe {
    wrap: Wrap,
    wrap_text: WrapText,
    h_rel: Anchor,
    v_rel: Anchor,
    x: f32,
    y: f32,
    h_align: Option<FloatAlign>,
    v_align: Option<FloatAlign>,
    dist: Option<f32>,
    dist_left: Option<f32>,
    dist_right: Option<f32>,
    dist_top: f32,
    dist_bottom: f32,
    effect: [f32; 4],
    rot: f32,
    flip_h: bool,
    flip_v: bool,
    wrap_polygon: Option<std::sync::Arc<crate::wrap::WrapPolygon>>,
    alt: AltText,
    hidden: bool,
    outside_cell: bool,
    z: u32,
    page: u32,
    rel_w: Option<RelSize>,
    rel_h: Option<RelSize>,
    bare_turn: bool,
}

impl From<FloatDe> for Float {
    /// Converts a deserialized [`FloatDe`] into a [`Float`], populating any omitted horizontal
    /// side (`dist_left` or `dist_right`) from the legacy `"dist"` field.
    ///
    /// An explicit `"distLeft"` or `"distRight"` — including `0.0` — overrides `"dist"` on that
    /// side, so mixed legacy/new JSON never replaces an explicit zero with the legacy fallback.
    fn from(raw: FloatDe) -> Self {
        Float {
            wrap: raw.wrap,
            wrap_text: raw.wrap_text,
            h_rel: raw.h_rel,
            v_rel: raw.v_rel,
            x: raw.x,
            y: raw.y,
            h_align: raw.h_align,
            v_align: raw.v_align,
            dist_left: raw.dist_left.or(raw.dist).unwrap_or(0.0),
            dist_right: raw.dist_right.or(raw.dist).unwrap_or(0.0),
            dist_top: raw.dist_top,
            dist_bottom: raw.dist_bottom,
            effect: raw.effect,
            rot: raw.rot,
            flip_h: raw.flip_h,
            flip_v: raw.flip_v,
            wrap_polygon: raw.wrap_polygon,
            alt: raw.alt,
            hidden: raw.hidden,
            outside_cell: raw.outside_cell,
            z: raw.z,
            page: raw.page,
            rel_w: raw.rel_w,
            rel_h: raw.rel_h,
            bare_turn: raw.bare_turn,
        }
    }
}

/// Serialization shadow for [`Float`] that also emits the legacy single `"dist"` key,
/// holding the larger of the two horizontal distances, so a reader that predates the
/// `dist_left`/`dist_right` split still reopens the wrap gap instead of dropping it to zero.
///
/// New readers ignore `"dist"` whenever a per-side key is present (see [`FloatDe`]), so the
/// extra key only ever serves the legacy fallback.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FloatSer {
    wrap: Wrap,
    #[serde(skip_serializing_if = "WrapText::is_both")]
    wrap_text: WrapText,
    h_rel: Anchor,
    v_rel: Anchor,
    x: f32,
    y: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    h_align: Option<FloatAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    v_align: Option<FloatAlign>,
    /// The legacy single horizontal distance: the pre-split readers collapsed `distL` and
    /// `distR` into it with `max`, so the larger side is the conservative value to keep.
    dist: f32,
    dist_left: f32,
    dist_right: f32,
    dist_top: f32,
    dist_bottom: f32,
    effect: [f32; 4],
    #[serde(skip_serializing_if = "is_zero")]
    rot: f32,
    #[serde(skip_serializing_if = "is_false")]
    flip_h: bool,
    #[serde(skip_serializing_if = "is_false")]
    flip_v: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    wrap_polygon: Option<std::sync::Arc<crate::wrap::WrapPolygon>>,
    #[serde(skip_serializing_if = "AltText::is_empty")]
    alt: AltText,
    #[serde(skip_serializing_if = "is_false")]
    hidden: bool,
    #[serde(skip_serializing_if = "is_false")]
    outside_cell: bool,
    #[serde(skip_serializing_if = "is_zero_u32")]
    z: u32,
    #[serde(skip_serializing_if = "is_zero_u32")]
    page: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    rel_w: Option<RelSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rel_h: Option<RelSize>,
    #[serde(skip_serializing_if = "is_false")]
    bare_turn: bool,
}

impl From<Float> for FloatSer {
    /// Converts a [`Float`] into its serialization shadow, deriving the legacy `"dist"` from
    /// the two horizontal sides.
    fn from(f: Float) -> Self {
        FloatSer {
            wrap: f.wrap,
            wrap_text: f.wrap_text,
            h_rel: f.h_rel,
            v_rel: f.v_rel,
            x: f.x,
            y: f.y,
            h_align: f.h_align,
            v_align: f.v_align,
            dist: f.dist_left.max(f.dist_right),
            dist_left: f.dist_left,
            dist_right: f.dist_right,
            dist_top: f.dist_top,
            dist_bottom: f.dist_bottom,
            effect: f.effect,
            rot: f.rot,
            flip_h: f.flip_h,
            flip_v: f.flip_v,
            wrap_polygon: f.wrap_polygon,
            alt: f.alt,
            hidden: f.hidden,
            outside_cell: f.outside_cell,
            z: f.z,
            page: f.page,
            rel_w: f.rel_w,
            rel_h: f.rel_h,
            bare_turn: f.bare_turn,
        }
    }
}

/// Longest alternative text kept (characters): hostile files and commands are capped.
pub const MAX_ALT_TEXT: usize = 10_000;

/// A drawing's alternative text (Picture/Shape Format › Accessibility › Alt Text).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct AltText {
    /// The description of a shape, text box or group. Pictures and charts keep theirs in their
    /// own `alt`; read it with `InlineObject::alt_text`, which knows where it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The short title (`wp:docPr/@title`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Decorative: it adds nothing to the content, so screen readers skip it and the
    /// accessibility checker doesn't ask for a description.
    #[serde(skip_serializing_if = "is_false")]
    pub decorative: bool,
}

impl AltText {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.title.is_empty() && !self.decorative
    }
}

/// `s` cut to [`MAX_ALT_TEXT`] characters.
pub fn cap_alt(s: &str) -> String {
    s.chars().take(MAX_ALT_TEXT).collect()
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

impl Float {
    /// Where it stacks among the floating objects of its layer: see [`Float::z`]. None (0) is
    /// past every stored order, `u32::MAX` included.
    pub fn stack(&self) -> u64 {
        if self.z > 0 { u64::from(self.z) } else { u64::from(u32::MAX) + 1 }
    }

    /// The rotation and flips, the angle normalised to `0..360` (a NaN angle is no rotation).
    pub fn spin(&self) -> crate::geom::Spin {
        crate::geom::Spin::new(self.rot, self.flip_h, self.flip_v)
    }
    /// Set the rotation and flips (the angle normalised).
    pub fn set_spin(&mut self, s: crate::geom::Spin) {
        self.rot = crate::geom::normalize_degrees(s.deg);
        self.flip_h = s.flip_h;
        self.flip_v = s.flip_v;
        self.bare_turn = false;
    }
    /// How far a `w` × `h` frame's rotated bounds reach past it on each side (x, y): the room a
    /// rotated object takes beyond its frame (zero unrotated; negative where the turned object
    /// is narrower than its frame, as a wide picture turned 90° is).
    pub fn spin_pad(&self, w: f32, h: f32) -> (f32, f32) {
        let (w, h) = (crate::geom::finite(w).clamp(0.0, 4000.0), crate::geom::finite(h).clamp(0.0, 4000.0));
        let (bw, bh) = self.spin().extent(w, h);
        ((bw - w) / 2.0, (bh - h) / 2.0)
    }
    /// A [`Float::bare_turn`] still inline and without effects room: made floating, or given room
    /// for a shadow or glow since, it saves, and so lays out, with the turn's room again.
    pub fn is_bare_turn(&self) -> bool {
        self.bare_turn && self.wrap == Wrap::Inline && self.effect_extent() == [0.0; 4]
    }
    /// The room an inline `w` × `h` object's line keeps past its frame on each side (x, y) for its
    /// turn: its rotated bounds ([`Float::spin_pad`]) — or, for a [`Float::is_bare_turn`], none, except
    /// that Word 2013+ layout (`modern`) exchanges the frame's width and height from 45° up to 135°
    /// and from 225° up to 315°.
    pub fn line_pad(&self, w: f32, h: f32, modern: bool) -> (f32, f32) {
        if !self.is_bare_turn() {
            return self.spin_pad(w, h);
        }
        let (w, h) = (crate::geom::finite(w).clamp(0.0, 4000.0), crate::geom::finite(h).clamp(0.0, 4000.0));
        let deg = crate::geom::normalize_degrees(self.rot);
        if modern && ((45.0..135.0).contains(&deg) || (225.0..315.0).contains(&deg)) { ((h - w) / 2.0, (w - h) / 2.0) } else { (0.0, 0.0) }
    }
    /// The rotation overhang `wp:effectExtent` records (x, y). From 45° up to 135° and from 225°
    /// up to 315° Word measures the rotated bounds against the frame with width and height
    /// exchanged, so a quarter turn records nothing; elsewhere this is [`Float::spin_pad`]. The
    /// frame is chosen from the angle as a file stores it (60000ths of a degree, ECMA-376
    /// §20.1.7.6), so an angle that rounds to 45° is measured as Word will read it back.
    pub fn effect_spin_pad(&self, w: f32, h: f32) -> (f32, f32) {
        let (w, h) = (crate::geom::finite(w).clamp(0.0, 4000.0), crate::geom::finite(h).clamp(0.0, 4000.0));
        let spin = self.spin();
        let (bw, bh) = spin.extent(w, h);
        let stored = (crate::geom::normalize_degrees(spin.deg) as f64 * 60_000.0).round() as i64 % 21_600_000;
        let deg = stored as f32 / 60_000.0;
        let (fw, fh) = if (45.0..135.0).contains(&deg) || (225.0..315.0).contains(&deg) { (h, w) } else { (w, h) };
        ((bw - fw) / 2.0, (bh - fh) / 2.0)
    }
    /// The effect extents, finite and clamped (left, top, right, bottom).
    pub fn effect_extent(&self) -> [f32; 4] {
        self.effect.map(|v| if v.is_finite() { v.clamp(0.0, 1584.0) } else { 0.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::{Deserialize, Float, RelSize, SizeFrom, Wrap};

    /// Verifies legacy `"dist"`, mixed legacy/new, and empty JSON payloads deserialize into
    /// separate `dist_left` and `dist_right` fields.
    ///
    /// Mixed payloads must let an explicit zero on either new side override `"dist"` rather than
    /// falling back to the legacy horizontal distance.
    #[test]
    fn legacy_dist_deserializes_to_both_horizontal_sides() {
        let legacy: Float = serde_json::from_str(r#"{"dist":9.0,"distTop":2.5,"distBottom":4.0}"#).expect("legacy float");
        assert_eq!((legacy.dist_left, legacy.dist_right, legacy.dist_top, legacy.dist_bottom), (9.0, 9.0, 2.5, 4.0));

        let mixed_right: Float = serde_json::from_str(r#"{"dist":9.0,"distRight":0.0}"#).expect("mixed right float");
        assert_eq!((mixed_right.dist_left, mixed_right.dist_right), (9.0, 0.0));

        let mixed_left: Float = serde_json::from_str(r#"{"dist":9.0,"distLeft":0.0}"#).expect("mixed left float");
        assert_eq!((mixed_left.dist_left, mixed_left.dist_right), (0.0, 9.0));

        let empty: Float = serde_json::from_str("{}").expect("empty float");
        assert_eq!(empty, Float::default());
        assert_eq!((empty.dist_left, empty.dist_right, empty.dist_top, empty.dist_bottom), (0.0, 0.0, 0.0, 0.0));
    }

    /// Verifies asymmetric and one-side-zero `Float` distances round-trip through JSON using
    /// `"distLeft"` and `"distRight"`.
    ///
    /// Serialization must emit both new keys even when one side is `0.0`, alongside the legacy
    /// `"dist"` key holding the larger side for pre-split readers.
    #[test]
    fn separate_horizontal_distances_round_trip_json() {
        for (dl, dr, dt, db) in [(12.0, 7.0, 8.0, 5.0), (12.0, 0.0, 8.0, 5.0)] {
            let orig = Float { wrap: Wrap::Square, dist_left: dl, dist_right: dr, dist_top: dt, dist_bottom: db, ..Float::default() };
            let json = serde_json::to_string(&orig).expect("serialize float");
            assert!(json.contains("\"distLeft\":"), "{json}");
            assert!(json.contains("\"distRight\":"), "{json}");
            assert!(json.contains("\"dist\":12.0"), "{json}");
            let back: Float = serde_json::from_str(&json).expect("deserialize float");
            assert_eq!(back, orig, "{json}");
        }
    }

    /// Verifies relative sizes (`rel_w`/`rel_h`) round-trip through JSON alongside
    /// asymmetric wrap distances.
    ///
    /// The relative sizes are real values the DOCX reader fills from `wp14:sizeRelH` /
    /// `wp14:sizeRelV`; dropping them in the JSON shadow would silently lose a cover
    /// page's full-height sidebar on save. The legacy `"dist"` key must still hold the
    /// larger horizontal side.
    #[test]
    fn relative_sizes_round_trip_json() {
        let orig = Float {
            wrap: Wrap::Square,
            dist_left: 12.0,
            dist_right: 7.0,
            dist_top: 8.0,
            dist_bottom: 5.0,
            rel_w: Some(RelSize { from: SizeFrom::Page, pct: 50_000 }),
            rel_h: Some(RelSize { from: SizeFrom::Margin, pct: 100_000 }),
            ..Float::default()
        };
        let json = serde_json::to_string(&orig).expect("serialize float");
        assert!(json.contains("\"relW\":"), "{json}");
        assert!(json.contains("\"relH\":"), "{json}");
        assert!(json.contains("\"dist\":12.0"), "{json}");
        let back: Float = serde_json::from_str(&json).expect("deserialize float");
        assert_eq!(back, orig, "{json}");
        assert_eq!((back.rel_w, back.rel_h), (orig.rel_w, orig.rel_h));
    }

    /// Verifies a `Float` written by the new serializer still opens under the pre-split
    /// reader, which knows only the single `"dist"` key and ignores the per-side keys.
    ///
    /// The legacy value must be the larger horizontal side — the value the old readers
    /// collapsed `distL`/`distR` into — so a symmetric gap reopens unchanged and an
    /// asymmetric or one-side-zero gap reopens with that clearance on both sides.
    #[test]
    fn new_json_reopens_under_the_legacy_reader() {
        /// The pre-split `Float` shape: one horizontal distance; the per-side keys are
        /// unknown to it and ignored.
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct LegacyFloat {
            dist: f32,
            dist_top: f32,
            dist_bottom: f32,
        }

        for (dl, dr, dt, db, want) in [(9.0, 9.0, 2.5, 4.0, 9.0), (12.0, 7.0, 8.0, 5.0, 12.0), (12.0, 0.0, 8.0, 5.0, 12.0)] {
            let orig = Float { wrap: Wrap::Square, dist_left: dl, dist_right: dr, dist_top: dt, dist_bottom: db, ..Float::default() };
            let json = serde_json::to_string(&orig).expect("serialize float");
            let legacy: LegacyFloat = serde_json::from_str(&json).expect("legacy float");
            assert_eq!((legacy.dist, legacy.dist_top, legacy.dist_bottom), (want, dt, db), "{json}");
        }
    }
}
