use crate::cmyk_group::CmykGroup;
use crate::font::Glyph;
use crate::soft_mask::SoftMask;
use crate::{BlendMode, ClipPath, Image};
use crate::{GlyphDrawMode, Paint, PathDrawMode};
use hayro_syntax::object::Dict;
use kurbo::{Affine, BezPath, Rect, Shape};

/// Craft patch (text operators): how one text-showing operator paints its glyphs
/// ([`Device::begin_text_show`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextShow {
    /// The text knockout parameter in force (`TK` in a graphics state parameter dictionary;
    /// ISO 32000-2 §9.3.8): `true` unless the file turns it off.
    pub knockout: bool,
    /// The constant alpha (`ca`) that the operator fills its glyphs with. `None`: it doesn't
    /// fill them. The glyph procedures of a Type 3 font paint themselves, in every text
    /// rendering mode but the invisible one: this is the alpha in force where they begin, and
    /// they may set another one or stroke.
    pub fill: Option<f32>,
    /// The constant alpha (`CA`) that the operator strokes its glyphs with. `None`: it doesn't
    /// stroke them.
    pub stroke: Option<f32>,
}

/// A trait for a device that can be used to process PDF drawing instructions.
pub trait Device<'a> {
    /// Set the properties for future stroking operations.
    /// Set a soft mask to be used for future drawing instructions.
    fn set_soft_mask(&mut self, mask: Option<SoftMask<'a>>);
    /// Set the blend mode that should be used for rendering operations.
    fn set_blend_mode(&mut self, blend_mode: BlendMode);
    /// Draw a path.
    fn draw_path(
        &mut self,
        path: &BezPath,
        transform: Affine,
        paint: &Paint<'a>,
        draw_mode: &PathDrawMode,
    );
    /// Push a new clip path to the clip stack.
    fn push_clip_path(&mut self, clip_path: &ClipPath);
    /// Push a new transparency group to the blend stack.
    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'a>>,
        blend_mode: BlendMode,
    );
    /// Begin the implicit knockout group for a single combined fill-and-stroke operation.
    fn push_fill_stroke_group(&mut self, mask: Option<SoftMask<'a>>, blend_mode: BlendMode) {
        self.push_transparency_group(1.0, mask, blend_mode);
        self.set_knockout();
    }
    /// End the implicit group begun by [`Device::push_fill_stroke_group`].
    fn pop_fill_stroke_group(&mut self) {
        self.pop_transparency_group();
    }
    /// Whether this device collects uncolored Type 3 glyph fills and stroke outlines into text
    /// runs. Such a device receives the shapes directly, without the glyph's implicit
    /// fill-and-stroke group.
    fn collects_type3_glyph_shapes(&self) -> bool {
        false
    }
    /// Draw a glyph.
    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        paint: &Paint<'a>,
        // TODO: Move this into outline glyph.
        draw_mode: &GlyphDrawMode,
    );
    /// Draw an image.
    fn draw_image(&mut self, image: Image<'a, '_>, transform: Affine);
    /// Pop the last clip path from the clip stack.
    fn pop_clip_path(&mut self);
    /// Pop the last transparency group from the blend stack.
    fn pop_transparency_group(&mut self);
    /// Draw a rectangle directly, without going through the general path pipeline.
    fn draw_rect(
        &mut self,
        rect: &Rect,
        transform: Affine,
        paint: &Paint<'a>,
        draw_mode: &PathDrawMode,
    ) {
        self.draw_path(&rect.to_path(0.1), transform, paint, draw_mode);
    }
    /// Craft patch (XObject groups): a form or image XObject whose dictionary has an optional
    /// content group or membership dictionary of its own (`/OC`; ISO 32000-2 §8.11.3.3) is about
    /// to be drawn. `xobject` is that dictionary. What is drawn up to the matching
    /// `end_xobject_optional_content` is the XObject's. Called before the XObject's clip and
    /// transparency group are pushed, and not for an XObject that is hidden or left out. Calls
    /// nest, and there can be nothing drawn between them: only an image whose color space paints
    /// nothing on the plate being read (`InterpreterSettings::plate`) gets no call, while a form
    /// or a stencil mask does whatever it draws there. Also called for an inline image that has the
    /// entry, which hides it as it would an XObject. As for marked content, there is no call for an
    /// XObject in the cell of an uncolored tiling pattern or in an uncolored Type 3 glyph.
    fn begin_xobject_optional_content(&mut self, _xobject: &Dict<'_>) {}
    /// Craft patch (XObject groups): the XObject that `begin_xobject_optional_content` told last
    /// is drawn. Called after its clip and transparency group are popped.
    fn end_xobject_optional_content(&mut self) {}
    /// Called at the beginning of a marked content sequence (BMC/BDC).
    ///
    /// The tag is the marked content tag (e.g. b"P", b"Span"). The mcid is
    /// the marked content identifier from the properties dict, if present.
    fn begin_marked_content(&mut self, _tag: &[u8], _mcid: Option<i32>) {}
    /// PdfCraft patch (25): the `/ActualText` of the marked content sequence that just began
    /// (ISO 32000-2 §14.9.4), as the text string's raw bytes. Called right after
    /// `begin_marked_content`; the text replaces everything drawn up to the matching
    /// `end_marked_content`.
    fn actual_text(&mut self, _text: &[u8]) {}
    /// Craft patch (language): the `/Lang` of the marked content sequence that just began
    /// (ISO 32000-2 §14.9.2), as the text string's raw bytes: the language of the text drawn
    /// up to the matching `end_marked_content`. Called right after `begin_marked_content` (and
    /// `actual_text`, when the sequence has both).
    fn language(&mut self, _lang: &[u8]) {}
    /// Called at the end of a marked content sequence (EMC).
    fn end_marked_content(&mut self) {}
    /// Craft patch (text operators): a text object begins (`BT`; ISO 32000-2 §9.4). Calls nest
    /// where a form or a glyph procedure drawn within a text object has one of its own.
    fn begin_text_object(&mut self) {}
    /// Craft patch (text operators): the text object that began last ends, once for each that
    /// began: at `ET`, or without one at the next `BT` or the end of its content stream. Called
    /// before the clip that its glyphs may make is pushed.
    fn end_text_object(&mut self) {}
    /// Craft patch (text operators): one text-showing operator (`Tj`, `TJ`, `'` or `"`) begins.
    /// The glyphs drawn up to the matching `end_text_show` are its own: all of its fills, then
    /// all of its strokes, when it does both. Called for every such operator, also for one that
    /// draws no glyph. Calls nest where a glyph drawn in between has text in its own content
    /// (a Type 3 glyph procedure) or is painted with a tiling pattern whose cell has text.
    fn begin_text_show(&mut self, _show: TextShow) {}
    /// Craft patch (text operators): the text-showing operator that began last ends.
    fn end_text_show(&mut self) {}
    /// PdfCraft patch (29): the page's annotations are about to be drawn (until
    /// `end_annotations`), as page content finishes. Devices can use this to treat their
    /// paints as annotation colours rather than document colours — the reading-colours
    /// setting replaces document colours only, never the colours a comment was given.
    fn begin_annotations(&mut self) {}
    /// PdfCraft patch (29): the page's annotations are done; what follows is page content.
    fn end_annotations(&mut self) {}
    /// PdfCraft patch (39): the transparency group just pushed is a knockout group (`/K true`):
    /// each of its elements composites with the group's initial backdrop, not with the
    /// elements drawn before it in the group (ISO 32000-2, knockout groups), until the
    /// matching `pop_transparency_group`.
    fn set_knockout(&mut self) {}
    /// PdfCraft patch (39): an element whose shape is `shape` (device space) is about to be
    /// drawn into a transparency group of its own. In a knockout group (`set_knockout`) the
    /// element replaces what the group drew under its shape, so a device clears that first;
    /// the element's layer then composites over the cleared area as usual.
    fn knockout_shape(&mut self, _shape: &BezPath) {}
    /// PdfCraft patch (39): whether `knockout_shape` would clear anything now, that is whether
    /// the innermost transparency group is a knockout group. Lets the interpreter skip work it
    /// only needs for the clear.
    fn in_knockout_group(&mut self) -> bool {
        false
    }
    /// PdfCraft patch (39): `image`, an unmasked raster image, is about to be drawn with
    /// `transform` in a knockout group. A device that will draw it (it isn't skipped and it
    /// decodes) clears what the group drew under its placement rectangle first, so the image
    /// replaces it. Decided by the device, at the size it draws the image, so the draw reuses
    /// that decode. Only the default `knockout_image_shape` calls this.
    fn knockout_image(&mut self, _image: &crate::RasterImage<'_>, _transform: Affine) {}
    /// Craft patch (image masks and the soft mask): as `knockout_image`, for an image that is
    /// unmasked or colour keyed, with the `opacity`, `soft_mask` and `blend_mode` of the
    /// transparency group it is then drawn in. The shape to clear is the placement rectangle,
    /// without what a colour key leaves out ([`crate::RasterImage::is_color_keyed`]). With
    /// [`crate::RasterImage::alpha_is_shape`] the opacity and the soft mask bound it as well.
    ///
    /// The default passes an unmasked image to `knockout_image`.
    fn knockout_image_shape(
        &mut self,
        image: &crate::RasterImage<'_>,
        transform: Affine,
        _opacity: f32,
        _soft_mask: Option<&SoftMask<'_>>,
        _blend_mode: BlendMode,
    ) {
        if !image.is_color_keyed() {
            self.knockout_image(image, transform);
        }
    }
    /// PdfCraft patch (39): whether a transparency group drawn now is an element of a knockout
    /// group that the device wants cleared under the group's shape first. If so the
    /// interpreter draws the group's content once between `begin_knockout_erase` and
    /// `end_knockout_erase`, in which every paint clears what is under its shape instead of
    /// painting, and then draws the group as usual, in a layer of its own.
    fn knockout_erase_wanted(&mut self) -> bool {
        false
    }
    /// PdfCraft patch (39): see `knockout_erase_wanted`.
    fn begin_knockout_erase(&mut self) {}
    /// PdfCraft patch (39): see `knockout_erase_wanted`.
    fn end_knockout_erase(&mut self) {}
    /// PdfCraft patch (67): the knockout group just pushed (`set_knockout`) is drawn once per
    /// blend mode its elements use, each pass into a layer of its own composited with that
    /// mode. In this pass only elements whose blend mode is `mode` paint; every other element
    /// clears what is under its shape, as it would replace it. Each pixel then holds the last
    /// element covering it in exactly one pass, which composites it with the group's backdrop
    /// in that element's own blend mode (#4886).
    fn begin_knockout_pass(&mut self, _mode: BlendMode) {}
    /// PdfCraft patch (67): ends the pass `begin_knockout_pass` started, before the layer is
    /// popped. Returns the other blend modes the pass's elements used, each once. A device
    /// that doesn't track them returns none, and the group is drawn in one Normal pass.
    fn end_knockout_pass(&mut self) -> Vec<BlendMode> {
        Vec::new()
    }
    /// Craft patch (skipped images): a form XObject begins. Also called for a form that is then not
    /// drawn because the page's budget for nested content is spent, so a device that is given a
    /// group's content several times can tell which form it is at.
    fn begin_nested_content(&mut self) {}
    /// Craft patch (skipped images): the form `begin_nested_content` announced ended.
    fn end_nested_content(&mut self) {}
    /// PdfCraft patch (70): draw the contents of an isolated transparency group that blends
    /// in `DeviceCMYK` (ISO 32000-2 §11.3.4), already inside the layer it is composited
    /// through. Return `true` when the device drew them; on `false` (the default) the
    /// interpreter draws the contents into the device as for any other group.
    fn draw_isolated_cmyk_group(&mut self, _group: &CmykGroup<'a, '_>) -> bool {
        false
    }
    /// PdfCraft patch (70): an isolated transparency group that names a blending colour space
    /// other than `DeviceCMYK` is about to be drawn. A device drawing an enclosing group in CMYK
    /// can no longer draw that group right, since this one blends in its own space.
    fn group_blends_outside_device_cmyk(&mut self) {}
    /// Craft patch (flatten): the overprint parameters for the paints that follow, until the
    /// next call: `op` (`fill`, for fills, glyph fills and images), `OP` (`stroke`) and `OPM`
    /// (`mode`, 0 or 1; ISO 32000-2 §8.6.7). Called where `set_blend_mode` is called for a
    /// paint.
    fn set_overprint(&mut self, _fill: bool, _stroke: bool, _mode: u8) {}
    /// Craft patch (flatten): the transparency group just pushed is isolated (`/I true`), until
    /// the matching `pop_transparency_group`.
    fn set_isolated(&mut self) {}
    /// Craft patch (viewport cull): whether this device shows nothing outside the interpreting
    /// context's area (its canvas, narrowed by the clips in force), so an XObject placed wholly
    /// outside that area may be skipped before it is decoded. The default keeps every XObject.
    fn culls_outside_view(&mut self) -> bool {
        false
    }
}

/// A device that discards all drawing operations.
pub struct DummyDevice;

impl Device<'_> for DummyDevice {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(
        &mut self,
        _: &Glyph<'_>,
        _: Affine,
        _: Affine,
        _: &Paint<'_>,
        _: &GlyphDrawMode,
    ) {
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
