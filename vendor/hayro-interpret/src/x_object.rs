use crate::cache::{Cache, DecodedImageCache, DecodedImageKey, Jbig2Key};
use crate::cmyk_group::{CmykGroup, blends_in_device_cmyk, names_a_blending_space};
use crate::color::{
    CmykSimulation, ColorComponents, ColorSpace, DefaultColorSpaces, DeviceFamily, InkSpace,
    InkUse, Plate, ToRgb, unit_lab_to_physical,
};
use crate::context::Context;
use crate::device::Device;
use crate::function::{Function, interpolate};
use crate::interpret::path::{get_paint, set_overprint};
use crate::interpret::state::ActiveTransferFunction;
use crate::{BlendMode, CacheKey, ClipPath, Image, Paint, RasterImage, StencilImage};
use crate::{ExtendedWarning, ExtendedWarningSinkFn, FillRule, InterpreterWarning, WarningSinkFn, interpret};
use crate::{ImageData, InkImage, LumaData, RgbData};
use hayro_syntax::bit_reader::BitReader;
use hayro_syntax::content::TypedIter;
use hayro_syntax::object::Array;
use hayro_syntax::object::Dict;
use hayro_syntax::object::Name;
use hayro_syntax::object::Object;
use hayro_syntax::object::Stream;
use hayro_syntax::object::dict::keys::*;
use hayro_syntax::object::stream::{DecodeCut, FilterResult, ImageColorSpace, ImageDecodeParams};
use hayro_syntax::page::Resources;
use kurbo::{Affine, Rect, Shape};
use smallvec::{SmallVec, smallvec};
use std::borrow::Cow;
use std::collections::HashMap;
use std::iter;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Craft patch (omission reports): what an XObject that can't be built leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lost {
    /// Nothing to show (a zero-sized image, a subtype that paints nothing, a form with no box and
    /// nothing to paint).
    Nothing,
    /// A form's content that can't be decoded within the page's budget. `decode_content` marks the
    /// page, and the end of the stream being interpreted reports it; an annotation appearance has
    /// no such end, so `report_lost_appearance` reports it.
    Cut,
    /// A picture that can't be read: reported as `ImageDecodeFailure`.
    Picture,
    /// A form that can't be read: reported as `ContentTruncated`.
    Content,
}

impl Lost {
    pub(crate) fn warning(self) -> Option<InterpreterWarning> {
        match self {
            Self::Nothing | Self::Cut => None,
            Self::Picture => Some(InterpreterWarning::ImageDecodeFailure),
            Self::Content => Some(InterpreterWarning::ContentTruncated),
        }
    }
}

/// Craft patch (omission reports): report `lost` for the XObject `dict`, drawn by `Do` now, when
/// it would have been seen.
pub(crate) fn report_lost(lost: Lost, dict: &Dict<'_>, context: &mut Context<'_>) {
    if let Some(warning) = lost.warning().filter(|_| !collapsed_picture(lost, context)) {
        report_if_seen(warning, dict, context);
    }
}

/// Craft patch (omission reports): whether `lost` is a picture placed by the current matrix over
/// no area, which the renderer does not draw even when it can be read.
pub(crate) fn collapsed_picture(lost: Lost, context: &Context<'_>) -> bool {
    lost == Lost::Picture && crate::util::is_flat(&context.get().ctm)
}

/// Craft patch (omission reports): report `warning` for the object `dict` unless hidden optional
/// content, its own `/OC` included, keeps it from being seen.
fn report_if_seen(warning: InterpreterWarning, dict: &Dict<'_>, context: &mut Context<'_>) {
    if !context.ocg_state.is_visible() {
        return;
    }
    let has_oc = xobject_oc(dict, context);
    let visible = context.ocg_state.is_visible();
    if has_oc {
        context.ocg_state.end_marked_content();
    }
    if visible {
        if matches!(warning, InterpreterWarning::ContentTruncated) {
            crate::context::note_cut_reported();
        }
        (context.settings.warning_sink)(warning);
    }
}

/// Craft patch (omission reports): a `Do` whose name or object can't be read leaves out a picture
/// or a form, which one is not known: reported as `ContentTruncated` outside hidden content. A name
/// that refers to a form being drawn is a cycle the interpreter skips, not a loss.
pub(crate) fn report_unreadable_do(resources: &Resources<'_>, name: &[u8], context: &Context<'_>) {
    if context.ocg_state.is_visible() && !names_form_being_drawn(resources, name) {
        crate::context::note_cut_reported();
        (context.settings.warning_sink)(InterpreterWarning::ContentTruncated);
    }
}

fn names_form_being_drawn(resources: &Resources<'_>, name: &[u8]) -> bool {
    let drawing = crate::context::forms_drawing();
    let mut level = Some(resources);
    while let Some(r) = level {
        if let Some(id) = r.x_objects.get_ref(name) {
            return drawing.contains(&id.into());
        }
        level = r.parent();
    }
    false
}

/// Craft patch (omission reports): report the appearance `dict` of an annotation at `rect` that
/// can't be built, when it would have been seen: the box has an area on the page and no hidden
/// optional content covers it.
pub(crate) fn report_lost_appearance(lost: Lost, dict: &Dict<'_>, rect: Option<Rect>, context: &mut Context<'_>) {
    let Some(rect) = rect.filter(|r| r.is_finite() && r.width() > 0.0 && r.height() > 0.0) else {
        return;
    };
    let lost = if lost == Lost::Cut { Lost::Content } else { lost };
    if !has_area_in_view(rect, context) {
        return;
    }
    report_lost(lost, dict, context);
}

/// Craft patch (omission reports): whether `rect`, placed by the current matrix, overlaps the
/// area in force over a positive area. Unlike the cull's, no pixel is added; a position that is
/// not finite counts as inside.
fn has_area_in_view(rect: Rect, context: &Context<'_>) -> bool {
    let device = context.get().ctm.transform_rect_bbox(rect);
    let view = context.bbox();
    let finite = [device.x0, device.y0, device.x1, device.y1, view.x0, view.y0, view.x1, view.y1].iter().all(|v| v.is_finite());
    !finite || (device.x1.min(view.x1) > device.x0.max(view.x0) && device.y1.min(view.y1) > device.y0.max(view.y0))
}

/// Craft patch (omission reports): whether a painting operator is in `content`. A stream of
/// blanks, comments, state changes and empty marked content leaves nothing out. Nothing is read
/// once the page has reported a cut (one more says nothing new), and the page reads at most
/// `MAX_PAINT_SCAN` bytes in all: what is not read is assumed to paint, so it is reported. One
/// scan stops at `MAX_SCANNED` operators and assumes the rest paints.
fn paints(content: &[u8]) -> bool {
    const MAX_SCANNED: usize = 4096;
    const PAINTING: [&[u8]; 16] = [
        b"S", b"s", b"f", b"F", b"f*", b"B", b"B*", b"b", b"b*", b"sh", b"Do", b"BI", b"Tj", b"TJ", b"'", b"\"",
    ];
    if crate::context::cut_reported() {
        return true;
    }
    if crate::context::take_paint_scan(content.len()) < content.len() {
        return true;
    }
    let mut iter = hayro_syntax::content::UntypedIter::new(content);
    for _ in 0..MAX_SCANNED {
        match iter.next() {
            None => return false,
            Some(instruction) if PAINTING.contains(&&**instruction.operator) => return true,
            Some(_) => {}
        }
    }
    true
}

pub(crate) enum XObject<'a> {
    FormXObject(FormXObject<'a>),
    ImageXObject(ImageXObject<'a>),
}

impl<'a> XObject<'a> {
    pub(crate) fn try_new(
        stream: &Stream<'a>,
        warning_sink: &WarningSinkFn,
        extended_warning_sink: Option<&ExtendedWarningSinkFn>,
        cache: &Cache,
        decoded_cache: Option<&DecodedImageCache>,
        transfer_function: Option<ActiveTransferFunction>,
        defaults: &DefaultColorSpaces<'_, '_>,
    ) -> Result<Self, Lost> {
        let dict = stream.dict();
        // No `/Subtype` leaves a picture or a form unread.
        match dict.get::<Name<'_>>(SUBTYPE).ok_or(Lost::Content)?.deref() {
            IMAGE => Ok(Self::ImageXObject(ImageXObject::try_new(
                stream,
                |_| None,
                warning_sink,
                extended_warning_sink,
                cache,
                decoded_cache,
                false,
                transfer_function,
                Some(defaults),
            )?)),
            FORM => Ok(Self::FormXObject(FormXObject::try_new(stream)?)),
            _ => Err(Lost::Nothing),
        }
    }
}

pub(crate) struct FormXObject<'a> {
    // PdfCraft patch: counted against the page's content budget while the form is alive.
    pub(crate) decoded: crate::context::DecodedContent<'a>,
    pub(crate) matrix: Affine,
    pub(crate) bbox: [f32; 4],
    is_transparency_group: bool,
    // PdfCraft patch: the group's /I and /K (ISO 32000-2 §11.6.6, both false by default).
    is_isolated: bool,
    is_knockout: bool,
    pub(crate) dict: Dict<'a>,
    resources: Option<Dict<'a>>,
}

impl<'a> FormXObject<'a> {
    pub(crate) fn new(stream: &Stream<'a>) -> Option<Self> {
        Self::try_new(stream).ok()
    }

    /// Craft patch (omission reports): a form with no readable `/BBox` is `Lost::Content` when its
    /// content paints, and `Lost::Nothing` when it holds nothing to draw; one the page's content
    /// budget can't hold is `Lost::Cut`.
    pub(crate) fn try_new(stream: &Stream<'a>) -> Result<Self, Lost> {
        let dict = stream.dict();

        // PdfCraft patch: see `context::MAX_PAGE_CONTENT`.
        let decoded = crate::context::decode_content(stream).ok_or(Lost::Cut)?;
        // PdfCraft patch: retain absence; present malformed dictionaries stay local-empty.
        let resources = dict
            .contains_key(RESOURCES)
            .then(|| dict.get::<Dict<'_>>(RESOURCES).unwrap_or_default());

        let matrix = Affine::new(
            dict.get::<[f64; 6]>(MATRIX)
                .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        );
        let bbox = dict.get::<[f32; 4]>(BBOX).ok_or_else(|| {
            if paints(decoded.as_ref()) { Lost::Content } else { Lost::Nothing }
        })?;
        let group = dict.get::<Dict<'_>>(GROUP);
        let is_transparency_group = group.is_some();
        let is_isolated = group.as_ref().and_then(|g| g.get::<bool>(I)).unwrap_or(false);
        let is_knockout = group.as_ref().and_then(|g| g.get::<bool>(K)).unwrap_or(false);

        Ok(Self {
            decoded,
            matrix,
            is_transparency_group,
            is_isolated,
            is_knockout,
            bbox,
            dict: dict.clone(),
            resources,
        })
    }
}

/// Craft patch (viewport cull): whether `stream`, drawn by `Do` now, paints nothing `context` can show,
/// so it can be skipped before it is decoded. A form paints only inside its `/BBox` under its
/// `/Matrix` (ISO 32000-2 §8.10.1) and an image only inside the unit square (§8.9.5.2); either,
/// mapped to device space and widened by a pixel for anti-aliased edges, must miss the area in
/// force. A box that can't be read or has no finite device position is kept, as is anything
/// that is neither a form nor an image.
pub(crate) fn outside_view(stream: &Stream<'_>, context: &Context<'_>) -> bool {
    let dict = stream.dict();
    let (local, placed) = match dict.get::<Name<'_>>(SUBTYPE).as_deref() {
        Some(IMAGE) => (Rect::new(0.0, 0.0, 1.0, 1.0), Affine::IDENTITY),
        Some(FORM) => {
            // Read as `FormXObject::new` reads it, so both agree on a box past `f32`'s range.
            let Some([x0, y0, x1, y1]) = dict.get::<[f32; 4]>(BBOX).map(|b| b.map(f64::from)) else {
                return false;
            };
            let matrix = dict.get::<[f64; 6]>(MATRIX).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            (Rect::new(x0, y0, x1, y1).abs(), Affine::new(matrix))
        }
        _ => return false,
    };
    misses_view(local, placed, context)
}

/// Craft patch (omission reports): whether an inline image, placed by the current matrix over the
/// unit square, misses the area in force.
pub(crate) fn inline_outside_view(context: &Context<'_>) -> bool {
    misses_view(Rect::new(0.0, 0.0, 1.0, 1.0), Affine::IDENTITY, context)
}

/// Whether `local`, placed by `placed` under the current matrix and widened by a pixel, misses
/// the area in force. A position that is not finite counts as inside.
fn misses_view(local: Rect, placed: Affine, context: &Context<'_>) -> bool {
    let device = (context.get().ctm * placed).transform_rect_bbox(local).inflate(1.0, 1.0);
    let view = context.bbox();
    let finite = [device.x0, device.y0, device.x1, device.y1, view.x0, view.y0, view.x1, view.y1]
        .iter()
        .all(|v| v.is_finite());
    finite
        && (device.x1 < view.x0
            || device.x0 > view.x1
            || device.y1 < view.y0
            || device.y0 > view.y1)
}

pub(crate) fn draw_xobject<'a>(
    x_object: &XObject<'a>,
    resources: &Resources<'a>,
    context: &mut Context<'a>,
    device: &mut impl Device<'a>,
) {
    match x_object {
        XObject::FormXObject(f) => draw_form_xobject(resources, f, context, device),
        XObject::ImageXObject(i) => {
            draw_image_xobject(i, context, device);
        }
    }
}

pub(crate) fn draw_form_xobject<'a, 'b>(
    resources: &Resources<'a>,
    x_object: &'b FormXObject<'a>,
    context: &mut Context<'a>,
    device: &mut impl Device<'a>,
) {
    // PdfCraft patch (89): a form already being drawn is not drawn inside itself. A name its
    // content uses can reach it again (through its own resources, or the page's, which a form
    // with resources of its own still falls back on), and every such level used to run until
    // the page's nested-paint budget was spent.
    let id = x_object.dict.obj_id();
    if !context.enter_form(id) {
        return;
    }
    draw_form_xobject_once(resources, x_object, context, device);
    context.leave_form(id);
}

/// Craft patch (omission reports): a form the nesting or paint limit keeps from being drawn is
/// reported as `ContentTruncated` when it would have painted: its content draws, its clip has an
/// area, its own `/BBox` placed by the current matrix has an area (drawn, it is clipped to that
/// box) and its own `/OC` is visible.
fn report_unentered_form(x_object: &FormXObject<'_>, context: &mut Context<'_>) {
    let clip = context.bbox();
    if clip.x1 > clip.x0
        && clip.y1 > clip.y0
        && !form_box_has_no_area(x_object, context)
        && paints(x_object.decoded.as_ref())
    {
        report_if_seen(InterpreterWarning::ContentTruncated, &x_object.dict, context);
    }
}

/// Craft patch (omission reports): whether the clip a form draws inside, its `/BBox` placed by its
/// `/Matrix` and the current matrix, covers no area.
fn form_box_has_no_area(x_object: &FormXObject<'_>, context: &Context<'_>) -> bool {
    let [x0, y0, x1, y1] = x_object.bbox;
    x0 == x1 || y0 == y1 || crate::util::is_flat(&(context.get().ctm * x_object.matrix))
}

fn draw_form_xobject_once<'a, 'b>(
    resources: &Resources<'a>,
    x_object: &'b FormXObject<'a>,
    context: &mut Context<'a>,
    device: &mut impl Device<'a>,
) {
    if !context.ocg_state.is_visible() {
        return;
    }

    if !context.begin_nested_interpretation() {
        report_unentered_form(x_object, context);
        return;
    }

    // Disjoint inherited clips leave no painted area. Illustrator can reuse a complete
    // artboard in such a clip before drawing the visible copy, including all its nested forms.
    let clip = context.bbox();
    if clip.x1 <= clip.x0 || clip.y1 <= clip.y0 {
        context.end_nested_interpretation();
        return;
    }

    let has_oc = xobject_oc(&x_object.dict, context);
    if !context.ocg_state.is_visible() {
        if has_oc {
            context.ocg_state.end_marked_content();
        }
        context.end_nested_interpretation();
        return;
    }
    // Craft patch (XObject groups): tell the device a form with a group of its own begins.
    if has_oc {
        device.begin_xobject_optional_content(&x_object.dict);
    }

    context.discard_path();
    context.save_state();
    context.pre_concat_affine(x_object.matrix);
    context.push_root_transform();

    // PdfCraft patch: a transparency group that is neither isolated nor knockout composites
    // its elements with the backdrop already on the page (§11.4.7), so when it is entered at
    // full opacity with no soft mask and Normal blending there is nothing for a layer of its
    // own to add, and drawing straight onto the page is the exact result. A layer here was
    // wrong, not just slower: a blend mode inside the group (the `/BM /Multiply` of a highlight
    // appearance written by other editors) saw the layer's transparent backdrop instead of the
    // text, and the layer then covered the page as an opaque block (#1968). An isolated group
    // starts from a blank backdrop by definition, and a knockout group or one entered at partial
    // opacity, under a soft mask or with a blend mode keeps its layer, where the group's
    // elements still composite with a blank backdrop (an approximation of §11.4.7 for them).
    let entered_plainly = {
        let state = &context.get().graphics_state;
        state.non_stroke_alpha >= 1.0
            && state.stroke_alpha >= 1.0
            && state.soft_mask.is_none()
            && state.blend_mode == BlendMode::Normal
    };
    let neutral = !x_object.is_isolated && !x_object.is_knockout && entered_plainly;
    // Knockout patch (pdfcraft #2974): a group drawn as an element of a knockout group replaces
    // what that group drew under its shape, the union of its own elements' shapes (pdfcraft #2971).
    // It gets a layer of its own (also when it would otherwise be drawn straight onto its parent,
    // where its elements would knock each other out).
    let knockout_element = x_object.is_transparency_group && device.knockout_erase_wanted();
    let own_layer = x_object.is_transparency_group && (!neutral || knockout_element);
    // Knockout patch (pdfcraft #4898): a non-isolated knockout group entered the same way
    // composites each element with the backdrop already on the page, in the element's own blend
    // mode (#870). In a layer that starts transparent a blend mode has nothing to blend with.
    let knocks_out_backdrop = own_layer
        && x_object.is_knockout
        && !x_object.is_isolated
        && entered_plainly
        && !knockout_element;
    let over_backdrop = knocks_out_backdrop && device.push_knockout_over_backdrop();

    if own_layer && !over_backdrop {
        device.set_alpha_is_shape(context.get().graphics_state.alpha_is_shape);
        device.push_transparency_group(
            context.get().graphics_state.non_stroke_alpha,
            std::mem::take(&mut context.get_mut().graphics_state.soft_mask),
            std::mem::take(&mut context.get_mut().graphics_state.blend_mode),
        );

        context.get_mut().graphics_state.non_stroke_alpha = 1.0;
        context.get_mut().graphics_state.stroke_alpha = 1.0;
        // Knockout patch (pdfcraft #2974): its elements knock each other out (pdfcraft #2971).
        if x_object.is_knockout {
            device.set_knockout();
        }
        // Craft patch (flatten): tell the device the group is isolated.
        if x_object.is_isolated {
            device.set_isolated();
        }
    }

    let resources = Resources::from_scope(x_object.resources.clone(), resources.clone());

    // PdfCraft patch (70): an isolated group blending in DeviceCMYK starts from a backdrop of
    // its own, so a device able to blend in CMYK computes its interior apart and composites the
    // result through the layer pushed above (see `cmyk_group`). Knockout groups are left out:
    // their elements composite with the group's initial backdrop, not with each other.
    // An isolated group that names another blending space blends in that space (§11.3.4); a
    // device drawing an enclosing group in CMYK is told, so it can decline that group. A
    // non-isolated group's /CS is ignored: it blends in its parent's space (ISO 32000-2
    // Table 145, CS), so it stays in the enclosing group's CMYK.
    if x_object.is_transparency_group
        && x_object.is_isolated
        && names_a_blending_space(&x_object.dict)
        && !blends_in_device_cmyk(&x_object.dict)
    {
        device.group_blends_outside_device_cmyk();
    }

    let blended_in_cmyk = own_layer
        && x_object.is_isolated
        && !x_object.is_knockout
        && blends_in_device_cmyk(&x_object.dict)
        && device.draw_isolated_cmyk_group(&CmykGroup::new(x_object, &resources, context));

    if !blended_in_cmyk {
        interpret_form_contents(&resources, x_object, context, device);
    }

    if own_layer {
        device.pop_transparency_group();
    }

    context.pop_root_transform();
    context.restore_state(device);

    if has_oc {
        context.ocg_state.end_marked_content();
        device.end_xobject_optional_content();
    }

    context.end_nested_interpretation();
}

/// The contents of form `x_object`, in `context` as prepared for them (the form's `/Matrix`
/// applied, its root transform pushed), clipped to its `/BBox`. PdfCraft patch (70): shared by
/// [`draw_form_xobject`] and [`CmykGroup::interpret`].
pub(crate) fn interpret_form_contents<'a>(
    resources: &Resources<'a>,
    x_object: &FormXObject<'a>,
    context: &mut Context<'a>,
    device: &mut impl Device<'a>,
) {
    device.set_soft_mask(context.get().graphics_state.soft_mask.clone());
    device.set_blend_mode(context.get().graphics_state.blend_mode);

    device.push_clip_path(&ClipPath {
        path: context.get().ctm
            * Rect::new(
                x_object.bbox[0] as f64,
                x_object.bbox[1] as f64,
                x_object.bbox[2] as f64,
                x_object.bbox[3] as f64,
            )
            .to_path(0.1),
        fill: FillRule::NonZero,
    });

    interpret(
        TypedIter::new(x_object.decoded.as_ref()),
        &Resources::from_scope(x_object.resources.clone(), resources.clone()),
        context,
        device,
    );

    device.pop_clip_path();
}

pub(crate) fn draw_image_xobject<'a, 'b>(
    x_object: &ImageXObject<'b>,
    context: &mut Context<'a>,
    device: &mut impl Device<'a>,
) {
    if !context.ocg_state.is_visible() {
        return;
    }

    let has_oc = xobject_oc(x_object.stream.dict(), context);
    if !context.ocg_state.is_visible() {
        if has_oc {
            context.ocg_state.end_marked_content();
        }
        return;
    }

    // PdfCraft patch (35): report the image's spot inks, and draw it on a plate. An image
    // without a colour space takes one from its data (JPEG, JPEG 2000): gray, RGB or CMYK,
    // all process colour. Images paint with the non-stroking overprint parameter.
    let raster_cs = if x_object.is_mask {
        None
    } else {
        x_object.color_space.as_ref()
    };
    if let (Some(sink), Some(cs)) = (&context.settings.ink_sink, raster_cs) {
        cs.report_spots(sink);
    }
    let mut on_plate = None;
    if let Some(plate) = &context.settings.plate
        && !x_object.is_mask
    {
        let ink_use = match raster_cs {
            Some(cs) => cs.ink_use(&plate.ink, plate.spots_as_process),
            None if plate.ink.process_index().is_some() => InkUse::Paints,
            None => InkUse::Unspecified,
        };
        let overprint = plate.overprint && context.get().graphics_state.overprint_fill;
        if ink_use == InkUse::Nothing || (ink_use == InkUse::Unspecified && overprint) {
            if has_oc {
                context.ocg_state.end_marked_content();
            }
            return;
        }
        on_plate = Some(x_object.for_plate(plate));
    }
    let x_object = on_plate.as_ref().unwrap_or(x_object);
    // Craft patch (XObject groups): tell the device an image with a group of its own begins.
    if has_oc {
        device.begin_xobject_optional_content(x_object.stream.dict());
    }

    let width = x_object.width as f64;
    let height = x_object.height as f64;

    context.save_state();
    context.pre_concat_affine(Affine::new([
        1.0 / width,
        0.0,
        0.0,
        -1.0 / height,
        0.0,
        1.0,
    ]));
    let transform = context.get().ctm;

    let mut soft_mask = std::mem::take(&mut context.get_mut().graphics_state.soft_mask);
    let blend_mode = std::mem::take(&mut context.get_mut().graphics_state.blend_mode);

    // Craft patch (image masks and the soft mask): a colour key keeps the soft mask of the graphics
    // state; the other masks of an image replace it. It is asked only where it makes a difference, since
    // it can read the image data.
    let replaces_soft_mask = (soft_mask.is_some() || device.in_knockout_group()) && x_object.replaces_soft_mask();
    if replaces_soft_mask {
        soft_mask = None;
    }

    // Craft patch (alpha is shape): this draw's alpha source parameter.
    let alpha_is_shape = context.get().graphics_state.alpha_is_shape;

    // Knockout patch (pdfcraft #2974): an image without a mask covers its whole placement
    // rectangle, so in a knockout group it replaces what the group drew there (pdfcraft #2971). A
    // device that keeps no shapes (`Device::set_alpha_is_shape`) can clear that here. Only an image
    // the device draws clears: one that doesn't decode (over `MAX_IMAGE_PIXELS`, damaged data) or
    // that it skips (a preview's tiny image) replaces nothing. The device decides, at its own draw
    // size (review on #2974: a full-size decode here cost a second decode of every downscaled image).
    // Craft patch (image masks and the soft mask): a colour keyed image, which may be faded by the
    // soft mask, replaces what is under the part its key leaves.
    if !x_object.is_mask && !replaces_soft_mask && device.in_knockout_group() {
        let opacity = context.get().graphics_state.non_stroke_alpha;
        let image = RasterImage(x_object.clone(), alpha_is_shape);
        device.knockout_image_shape(&image, transform, opacity, soft_mask.as_ref(), blend_mode);
    }

    device.set_alpha_is_shape(alpha_is_shape);
    device.push_transparency_group(
        context.get().graphics_state.non_stroke_alpha,
        std::mem::take(&mut soft_mask),
        blend_mode,
    );

    device.set_soft_mask(None);
    device.set_blend_mode(BlendMode::default());
    // Craft patch (flatten): tell the device the overprint parameters.
    set_overprint(context, device);
    // PdfCraft patch (46): the group just pushed applies the fill opacity, so a stencil mask's
    // paint (the fill color) must not carry it again: at `ca 0.5` a mask was drawn at a
    // quarter of its opacity (#2975). The alpha is put back below: `restore_state` doesn't
    // when the saved-state bound skipped the save.
    let fill_alpha = context.get().graphics_state.non_stroke_alpha;
    context.get_mut().graphics_state.non_stroke_alpha = 1.0;

    let image = if x_object.is_mask {
        Image::Stencil(StencilImage {
            // A pattern paint keeps the opacity it was set with: drop it too (patch 46).
            paint: match get_paint(context, false) {
                Paint::Pattern(pattern) => Paint::Pattern(Box::new(pattern.without_opacity())),
                paint => paint,
            },
            image_xobject: x_object.clone(),
        })
    } else {
        Image::Raster(RasterImage(x_object.clone(), alpha_is_shape))
    };

    device.draw_image(image, transform);
    device.pop_transparency_group();

    context.get_mut().graphics_state.non_stroke_alpha = fill_alpha;
    context.restore_state(device);

    if has_oc {
        context.ocg_state.end_marked_content();
        device.end_xobject_optional_content();
    }
}

fn xobject_oc(dict: &Dict<'_>, context: &mut Context<'_>) -> bool {
    let Some(oc_dict) = dict.get::<Dict<'_>>(OC) else {
        return false;
    };

    if let Some(oc_ref) = dict.get_ref(OC) {
        context.ocg_state.begin_ocg(&oc_dict, oc_ref.into());
    } else {
        context.ocg_state.begin_ocmd(&oc_dict);
    }

    true
}

#[derive(Clone)]
pub(crate) struct ImageXObject<'a> {
    width: u32,
    height: u32,
    color_space: Option<ColorSpace>,
    cache: Cache,
    /// PdfCraft patch: decoded pixels shared across renders (see `decoded_raster`); `None`
    /// for an image that is never cached (an inline image).
    decoded_cache: Option<DecodedImageCache>,
    interpolate: bool,
    is_mask: bool,
    is_stencil_mask: bool,
    /// PdfCraft patch (73): whether this is a picture's soft mask or `/Mask`, not an image drawn
    /// on its own, by `Do` or inline, a stencil mask included. Only a picture's mask refused by a
    /// limit takes something out with it, and is reported so. A picture's mask is cached only
    /// averaged down (`shrunk_to`), which an image drawn on its own never is, so the two never
    /// share an entry and its warnings.
    masks_picture: bool,
    stream: Stream<'a>,
    transfer_function: Option<ActiveTransferFunction>,
    warning_sink: WarningSinkFn,
    /// PdfCraft patch (35): the plate the image is drawn on, if any.
    plate: Option<Plate>,
    /// PdfCraft patch (#3018): the cache key of the default color space drawn in place of the
    /// image's device space, if one is.
    default_space: Option<u128>,
}

impl<'a> ImageXObject<'a> {
    /// PdfCraft patch (35): the image drawn on `plate`. Not cached (the cache holds colour
    /// decodes; see `decode_key`), and without a transfer function (see `get_paint`). Craft patch
    /// (JBIG2 samples): it has the cache for its JBIG2 samples and its averaged-down mask, which no
    /// plate changes.
    fn for_plate(&self, plate: &Plate) -> Self {
        Self {
            plate: Some(plate.clone()),
            transfer_function: None,
            ..self.clone()
        }
    }

    /// PdfCraft patch (#3018): an image in a device space is drawn in its default color space
    /// from `defaults`. Masks have none to replace, and `resolve_cs` (an inline image's named
    /// color space) substitutes its own. Craft patch (default spaces): `resolve_cs` also gives the
    /// cache key of the default it substituted, if it did (see `default_color_space`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        stream: &Stream<'a>,
        resolve_cs: impl FnOnce(&Name<'_>) -> Option<(ColorSpace, Option<u128>)>,
        warning_sink: &WarningSinkFn,
        extended_warning_sink: Option<&ExtendedWarningSinkFn>,
        cache: &Cache,
        decoded_cache: Option<&DecodedImageCache>,
        is_mask: bool,
        transfer_function: Option<ActiveTransferFunction>,
        defaults: Option<&DefaultColorSpaces<'_, '_>>,
    ) -> Option<Self> {
        Self::try_new(
            stream,
            resolve_cs,
            warning_sink,
            extended_warning_sink,
            cache,
            decoded_cache,
            is_mask,
            transfer_function,
            defaults,
        )
        .ok()
    }

    /// Craft patch (omission reports): as [`Self::new`], saying what a missing image leaves out.
    /// An image with no readable size, or an Indexed one with no lookup table, is a picture lost;
    /// a zero-sized one paints nothing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_new(
        stream: &Stream<'a>,
        resolve_cs: impl FnOnce(&Name<'_>) -> Option<(ColorSpace, Option<u128>)>,
        warning_sink: &WarningSinkFn,
        extended_warning_sink: Option<&ExtendedWarningSinkFn>,
        cache: &Cache,
        decoded_cache: Option<&DecodedImageCache>,
        mut is_mask: bool,
        transfer_function: Option<ActiveTransferFunction>,
        defaults: Option<&DefaultColorSpaces<'_, '_>>,
    ) -> Result<Self, Lost> {
        let dict = stream.dict();

        let is_stencil_mask = dict
            .get::<bool>(IM)
            .or_else(|| dict.get::<bool>(IMAGE_MASK))
            .unwrap_or(false);
        let masks_picture = is_mask;
        is_mask |= is_stencil_mask;

        let mut default_space = None;
        let mut malformed_indexed = false;
        let image_cs = if is_mask {
            // Masks are always single-channel.
            Some(ColorSpace::device_gray())
        } else {
            let cs_obj = dict
                .get::<Object<'_>>(CS)
                .or_else(|| dict.get::<Object<'_>>(COLORSPACE));

            let default = cs_obj
                .as_ref()
                .and_then(DeviceFamily::of_object)
                .zip(defaults)
                .and_then(|(family, defaults)| defaults.get(family));
            if let Some((space, key)) = default {
                default_space = Some(key);
                Some(space)
            } else {
                // PdfCraft patch (80): an Indexed space given in place whose `hival` has no
                // reading cannot be built and falls back below, as upstream; it is reported.
                malformed_indexed = cs_obj
                    .as_ref()
                    .is_some_and(crate::color::has_unusable_hival);
                cs_obj
                    .clone()
                    .and_then(|c| ColorSpace::new_allowing_tableless(c, cache))
                    // Inline images can also refer to color spaces by name.
                    .or_else(|| {
                        let (space, key) = cs_obj
                            .and_then(|c| c.into_name())
                            .and_then(|n| resolve_cs(&n))?;
                        default_space = key;
                        Some(space)
                    })
            }
        };
        // PdfCraft patch (80): an Indexed space that ISO 32000-2 §8.6.6.3 rules out (a short
        // lookup table, a `hival` past 255 or with a fraction) is drawn recovered (see
        // `Indexed::new`), and reported. The check asks the space that was built, so it reads
        // no lookup table of its own (an inline image naming a resource builds it once, through
        // the resource cache).
        malformed_indexed |= image_cs
            .as_ref()
            .is_some_and(ColorSpace::is_recovered_indexed);
        // PdfCraft patch (80): an Indexed space with no lookup table at all (missing, or not a
        // string or a stream that decodes) leaves nothing to draw: the image is skipped, and
        // reported. Upstream drew it in DeviceGray.
        // Craft patch (omission reports): unless the image has no area, which is never reported.
        let tableless = image_cs.as_ref().is_some_and(ColorSpace::is_tableless_indexed);
        if tableless && let Some(sink) = extended_warning_sink {
            sink(ExtendedWarning::MalformedIndexedImage);
        }

        let interpolate = dict
            .get::<bool>(I)
            .or_else(|| dict.get::<bool>(INTERPOLATE))
            .unwrap_or(false);

        let width = dict.get::<u32>(W).or_else(|| dict.get::<u32>(WIDTH));
        let height = dict.get::<u32>(H).or_else(|| dict.get::<u32>(HEIGHT));
        if width == Some(0) || height == Some(0) {
            return Err(Lost::Nothing);
        }
        let (Some(width), Some(height)) = (width, height) else {
            return Err(Lost::Picture);
        };
        if tableless {
            return Err(Lost::Picture);
        }

        if malformed_indexed && let Some(sink) = extended_warning_sink {
            sink(ExtendedWarning::MalformedIndexedImage);
        }

        Ok(Self {
            width,
            cache: cache.clone(),
            decoded_cache: decoded_cache.cloned(),
            height,
            color_space: image_cs,
            warning_sink: warning_sink.clone(),
            transfer_function,
            interpolate,
            stream: stream.clone(),
            is_mask,
            is_stencil_mask,
            plate: None,
            masks_picture,
            default_space,
        })
    }

    pub(crate) fn decoded_mask(&self, target_dimension: Option<(u32, u32)>) -> Option<DecodedMask> {
        if !self.is_mask {
            return None;
        }

        // PdfCraft patch: decode once per `DecodedImageKey`; tiles and scales share it.
        let Some(cache) = &self.decoded_cache else {
            return decode_mask(self, target_dimension);
        };
        cache.get_or_insert_with(
            self.decode_key(cache, true, target_dimension),
            MAX_DECODED_IMAGE_BYTES,
            decoded_mask_size,
            &self.warning_sink,
            |sink| decode_mask(&self.reporting_to(sink), target_dimension),
        )
    }

    pub(crate) fn decoded_raster(
        &self,
        target_dimension: Option<(u32, u32)>,
    ) -> Option<DecodedRaster> {
        if self.is_mask {
            return None;
        }
        // PdfCraft patch (review on #3884): a colour key is matched against the decoded samples
        // (`resolve_alpha`), and a JPX decode at a reduced resolution has averaged ones, so an
        // image it masks is decoded at full size and resampled with its mask like any other.
        let target_dimension = target_dimension.filter(|_| !self.has_colour_key_mask());

        // PdfCraft patch: decode once per `DecodedImageKey`; tiles and scales share it.
        let Some(cache) = &self.decoded_cache else {
            return decode_raster(self, target_dimension, &mut false);
        };
        cache.get_or_insert_with_retryable_failure(
            self.decode_key(cache, false, target_dimension),
            MAX_DECODED_IMAGE_BYTES,
            decoded_raster_size,
            &self.warning_sink,
            |sink, retryable_failure| {
                decode_raster(&self.reporting_to(sink), target_dimension, retryable_failure)
            },
        )
    }

    /// PdfCraft patch: the cache key of decoding this image (as a mask when `mask_output`) at
    /// `target_dimension`: every input of the decode (see [`DecodedImageKey`]). `None` when one
    /// of them can't be keyed cheaply (a transfer function): such a decode isn't cached.
    pub(crate) fn decode_key(
        &self,
        cache: &DecodedImageCache,
        mask_output: bool,
        target_dimension: Option<(u32, u32)>,
    ) -> Option<DecodedImageKey> {
        // Craft patch (JBIG2 samples): nor is a decode on a plate cached.
        if self.transfer_function.is_some() || self.plate.is_some() {
            return None;
        }
        let dict = self.stream.dict();
        let bytes = dict.data();
        Some(DecodedImageKey {
            mask_output,
            dict_at: bytes.as_ptr() as usize,
            dict_len: bytes.len(),
            dict_hash: self.stream.cache_key(),
            obj: dict.obj_id().map(|id| (id.obj_number, id.gen_number)),
            is_mask: self.is_mask,
            is_stencil_mask: self.is_stencil_mask,
            interpolate: self.interpolate,
            // PdfCraft patch (#3018): the same image drawn in a default color space or without one.
            default_space: self.default_space,
            // PdfCraft patch (32): see `decode_reads_target`.
            target: if self.decode_reads_target() {
                target_dimension
            } else if self.has_larger_mask() {
                target_dimension.map(size_bucket)
            } else {
                None
            },
            preview: cache.preview,
            shrunk_to: None,
        })
    }

    /// Craft patch (JBIG2 samples): the key of the samples this image's JBIG2 stream decodes to.
    fn jbig2_key(&self, params: &ImageDecodeParams) -> Jbig2Key {
        let dict = self.stream.dict();
        let bytes = dict.data();
        Jbig2Key {
            dict_at: bytes.as_ptr() as usize,
            dict_len: bytes.len(),
            dict_hash: self.stream.cache_key(),
            obj: dict.obj_id().map(|id| (id.obj_number, id.gen_number)),
            is_indexed: params.is_indexed,
            num_components: params.num_components,
        }
    }

    /// PdfCraft patch (82): this soft mask (or `/Mask` image) for an image of `parent` samples
    /// drawn at `target_dimension` device pixels. A mask larger than its image and more than
    /// [`SOFT_MASK_SHRINK_FACTOR`] times larger than where it is drawn, on a side, is averaged down
    /// to that size, and the result is cached at that size: drawn
    /// through a form many times (a 2 × 2 image whose mask is 34,862 × 4,332, drawn 40 times on
    /// one slide, pdf.js `issue16263.pdf`), it was decoded, copied and drawn at full size each
    /// time, about 3.6 s apiece, and the page took minutes. Any other mask decodes as before; a mask
    /// no larger than its image keeps its size, so the renderer still samples it onto the image's
    /// grid.
    pub(crate) fn decoded_soft_mask(&self, target_dimension: Option<(u32, u32)>, parent: (u32, u32)) -> Option<DecodedMask> {
        let larger_than_image = self.width > parent.0 || self.height > parent.1;
        let shrink_to = target_dimension.filter(|&(tw, th)| {
            larger_than_image
                && tw > 0
                && th > 0
                && (u64::from(self.width) > u64::from(tw) * SOFT_MASK_SHRINK_FACTOR
                    || u64::from(self.height) > u64::from(th) * SOFT_MASK_SHRINK_FACTOR)
        });
        // Decoded within the image's own decode, as before: the image's cache entry holds it as
        // its alpha, and patch (91) keeps that entry when the mask fails, so a second entry for
        // the mask would only count it twice.
        let Some((tw, th)) = shrink_to else {
            return decode_mask(self, target_dimension);
        };
        // Averaged down to the drawn size rounded up to a power of two (`size_bucket`), so draws a
        // pixel apart share one mask and the renderer filters the rest, and only on the sides that
        // are larger than that.
        let (bw, bh) = size_bucket((tw, th));
        let to = (bw.min(self.width).max(1), bh.min(self.height).max(1));
        // Decoded in full and averaged down to `to`. A truncated stream decodes fewer rows than
        // the dictionary says: never more target samples than decoded ones on a side.
        let from_full = |image: &Self, to: (u32, u32)| {
            let full = decode_mask(image, target_dimension)?;
            Some(DecodedMask { luma: shrink_luma_within(full.luma, to)? })
        };
        let Some(cache) = &self.decoded_cache else {
            return from_full(self, to);
        };
        let key = |to| self.decode_key(cache, true, target_dimension).map(|key| DecodedImageKey { shrunk_to: Some(to), ..key });
        // One image drawn at several sizes (rotated and scaled copies on one slide) needs the
        // mask at several sizes. Each comes from one intermediate averaged-down mask, cached at
        // most `SOFT_MASK_INTERMEDIATE` on a side, so the full mask is decoded once, not once per
        // size; a size larger than the intermediate comes from the full mask.
        let between = (self.width.min(SOFT_MASK_INTERMEDIATE), self.height.min(SOFT_MASK_INTERMEDIATE));
        if to == between || to.0 > between.0 || to.1 > between.1 {
            return cache.get_or_insert_with(key(to), MAX_DECODED_IMAGE_BYTES, decoded_mask_size, &self.warning_sink, |sink| {
                from_full(&self.reporting_to(sink), to)
            });
        }
        cache.get_or_insert_with(key(to), MAX_DECODED_IMAGE_BYTES, decoded_mask_size, &self.warning_sink, |sink| {
            let mid = cache.get_or_insert_with(key(between), MAX_DECODED_IMAGE_BYTES, decoded_mask_size, sink, |sink| {
                from_full(&self.reporting_to(sink), between)
            })?;
            Some(DecodedMask { luma: shrink_luma_within(mid.luma, to)? })
        })
    }

    /// PdfCraft patch (32): whether decoding this image depends on the size it is drawn at.
    /// Only the JPX filter decodes at a reduced resolution for a target size, in the image
    /// itself or in the soft mask or mask decoded with it; every other filter decodes the whole
    /// image whatever the target. Keyed by the target, a scan was decoded again at every zoom
    /// step and kept once per zoom level; without it, one decode serves them all.
    fn decode_reads_target(&self) -> bool {
        let dict = self.stream.dict();
        uses_jpx(&self.stream)
            || dict.get::<Stream<'_>>(SMASK).is_some_and(|s| uses_jpx(&s))
            || dict.get::<Stream<'_>>(MASK).is_some_and(|s| uses_jpx(&s))
    }

    /// PdfCraft patch (82): whether this image has a soft mask (or `/Mask` image) larger than
    /// itself, which may be averaged down to the size the image is drawn at
    /// (`decoded_soft_mask`): the decoded raster holds it as its alpha, so it depends on that size,
    /// to the [`size_bucket`] it is averaged down to.
    fn has_larger_mask(&self) -> bool {
        let dict = self.stream.dict();
        let larger = |s: &Stream<'_>| {
            let d = s.dict();
            // The dimension keys as `ImageXObject::new` reads them, abbreviations first.
            let (w, h) = (d.get::<u32>(W).or_else(|| d.get::<u32>(WIDTH)), d.get::<u32>(H).or_else(|| d.get::<u32>(HEIGHT)));
            w.is_some_and(|w| w > self.width) || h.is_some_and(|h| h > self.height)
        };
        dict.get::<Stream<'_>>(SMASK).is_some_and(|s| larger(&s)) || dict.get::<Stream<'_>>(MASK).is_some_and(|s| larger(&s))
    }

    /// PdfCraft patch (91): this image, reporting its warnings to `sink`.
    fn reporting_to(&self, sink: &WarningSinkFn) -> Self {
        Self {
            warning_sink: sink.clone(),
            ..self.clone()
        }
    }

    pub(crate) fn width(&self) -> u32 {
        self.width
    }

    pub(crate) fn height(&self) -> u32 {
        self.height
    }

    pub(crate) fn stream(&self) -> &Stream<'a> {
        &self.stream
    }

    /// Craft patch (default spaces): the default color space this draw uses in place of the
    /// image's device space (PdfCraft patch #3018), if one is, with the cache key of the object
    /// it was read from.
    pub(crate) fn default_color_space(&self) -> Option<(&ColorSpace, u128)> {
        Some((self.color_space.as_ref()?, self.default_space?))
    }

    /// PdfCraft patch (review on #3884): whether `resolve_alpha` may take this image's alpha from
    /// a colour-key `/Mask` array: no `/SMask` stream before it. With `/SMaskInData` it does when
    /// the data has no opacity, which isn't known before the decode.
    pub(crate) fn has_colour_key_mask(&self) -> bool {
        let dict = self.stream.dict();
        dict.get::<Stream<'_>>(SMASK).is_none() && dict.get::<SmallVec<[u16; 4]>>(MASK).is_some()
    }

    /// Craft patch (image masks and the soft mask): whether `/SMaskInData` selects opacity in the
    /// image data. Its default, 0, says to ignore that opacity, and the key has a meaning for JPEG
    /// 2000 data only (ISO 32000-1 Table 89).
    fn selects_opacity_in_data(&self) -> bool {
        matches!(self.stream.dict().get::<u8>(SMASK_IN_DATA), Some(1 | 2)) && uses_jpx(&self.stream)
    }

    /// Whether the dictionary has an `/SMask` or a stencil `/Mask`.
    fn has_mask_stream(&self) -> bool {
        let dict = self.stream.dict();

        dict.get::<Stream<'_>>(SMASK).is_some() || dict.get::<Stream<'_>>(MASK).is_some()
    }

    /// Craft patch (image masks and the soft mask): whether the image's own mask replaces the soft
    /// mask of the graphics state. An `/SMask`, opacity in the data and a stencil `/Mask` do. ISO
    /// 32000-1 §11.6.4.3 says so of a colour key `/Mask` too, but other readers draw such an image
    /// through both, and so does this one.
    ///
    /// `/SMaskInData` selects nothing in data without an opacity, as in `uses_opacity_in_data`, which
    /// the headers of the data tell. Data that they show to be damaged counts as having one, and so does an
    /// image past the pixel limit: it isn't drawn then, and replaces nothing in a knockout group.
    fn replaces_soft_mask(&self) -> bool {
        self.has_mask_stream() || (self.selects_opacity_in_data() && self.has_opacity_in_data() != Some(false))
    }

    /// Whether the headers of the image data say that it has an opacity, `None` for damaged ones. Read
    /// once for an image drawn many times, unless its decode isn't cached either (`decode_key`). Also
    /// `None` for a size that `decode_context` refuses, before the filters ahead of the headers run.
    fn has_opacity_in_data(&self) -> Option<bool> {
        if !image_size_within(self.width, self.height, self.stream.image_limits().max_image_pixels()) {
            return None;
        }
        let read = || self.stream.image_has_opacity(&self.decode_params(None));
        match self.decoded_cache.as_ref().and_then(|cache| self.decode_key(cache, false, None)) {
            Some(key) => {
                let id = crate::util::hash128(&("opacity in the image data", key));
                self.cache.get_or_insert_with(id, || Some(read()))?
            }
            None => read(),
        }
    }

    /// Whether the image may have a mask of its own, by its dictionary alone.
    fn has_mask(&self) -> bool {
        self.selects_opacity_in_data() || self.has_mask_stream() || self.stream.dict().get::<Array<'_>>(MASK).is_some()
    }

    /// Craft patch (omission reports): whether the dictionary names a mask: an `/SMask` or `/Mask`
    /// stream, a colour key array, or an entry that is not a stream and is not read as one (a
    /// missing object, an array or a name other than `/None` for `/SMask`); the file means a
    /// mask. `/SMask /None` and a `null` entry name none.
    fn declares_mask(&self) -> bool {
        let dict = self.stream.dict();
        let unreadable = |key| {
            dict.contains_key(key)
                && dict.get::<Stream<'_>>(key).is_none()
                && dict.get::<hayro_syntax::object::Null>(key).is_none()
                && dict.get::<Name<'_>>(key).is_none_or(|name| name.as_ref() != b"None")
        };
        self.has_mask_stream() || unreadable(SMASK) || unreadable(MASK)
    }

    /// `/BitsPerComponent`, also by its short name in an inline image.
    fn dict_bpc(&self) -> Option<u8> {
        let dict = self.stream.dict();

        dict.get::<u8>(BPC).or_else(|| dict.get::<u8>(BITS_PER_COMPONENT))
    }

    /// What the filters are told of the image, to decode it for `target_dimension`.
    fn decode_params(&self, target_dimension: Option<(u32, u32)>) -> ImageDecodeParams {
        ImageDecodeParams {
            is_indexed: self.color_space.as_ref().is_some_and(ColorSpace::is_indexed),
            bpc: self.dict_bpc(),
            num_components: self.color_space.as_ref().map(ColorSpace::num_components),
            target_dimension,
            width: self.width,
            height: self.height,
        }
    }
}

/// PdfCraft patch: budget for [`DecodedImageCache`] entries per interpreter cache: decoded
/// image pixels shared across tiles and scales. Past it the cache starts a fresh epoch.
const MAX_DECODED_IMAGE_BYTES: usize = 64 << 20;

/// PdfCraft patch (82): how many times larger than where it is drawn, on a side, a soft mask must be
/// before it is averaged down to that size (`ImageXObject::decoded_soft_mask`). Below it the mask
/// keeps its own resolution, which the renderer filters as it draws.
const SOFT_MASK_SHRINK_FACTOR: u64 = 2;

/// PdfCraft patch (82): the largest side of the intermediate mask that every smaller averaged-down
/// size of one soft mask is made from (`ImageXObject::decoded_soft_mask`): 4096 × 4096 one-byte
/// samples are 16 MiB, a quarter of the decoded-image budget, so it stays cached between draws.
const SOFT_MASK_INTERMEDIATE: u32 = 4096;

/// PdfCraft patch (82): the size a large soft mask is averaged down to for an image drawn at
/// `(w, h)` device pixels: each side rounded up to a power of two. Draws of one image a pixel or so
/// apart (scaled by 0.36 and 0.36167, say) share one averaged mask and one cache entry, and a mask
/// is never averaged below where it is drawn, so the renderer shrinks the rest at most twofold.
fn size_bucket((w, h): (u32, u32)) -> (u32, u32) {
    (w.checked_next_power_of_two().unwrap_or(u32::MAX), h.checked_next_power_of_two().unwrap_or(u32::MAX))
}

/// PdfCraft patch (82): `luma` averaged down to `to` (no larger than it on either side): each
/// target sample is the mean of the source samples whose centres fall in it. Source sample `x`
/// of `sw`, centred at `x + ½`, falls in target sample `⌊(2x + 1)·tw / 2sw⌋`. The only buffers are
/// the target's sums and counts, reserved fallibly; nothing is sized by the source's width.
fn shrink_luma(luma: LumaData, to: (u32, u32)) -> Option<LumaData> {
    let (sw, sh) = (luma.width as usize, luma.height as usize);
    let (tw, th) = (to.0 as usize, to.1 as usize);
    if sw == 0 || sh == 0 || tw == 0 || th == 0 || tw > sw || th > sh || luma.data.len() != sw.checked_mul(sh)? {
        return None;
    }
    let cells = tw.checked_mul(th)?;
    let (mut sums, mut counts): (Vec<u64>, Vec<u32>) = (Vec::new(), Vec::new());
    sums.try_reserve_exact(cells).ok()?;
    counts.try_reserve_exact(cells).ok()?;
    sums.resize(cells, 0);
    counts.resize(cells, 0);
    // The target sample a source sample's centre falls in, along an axis of `src` samples
    // shrunk to `dst`. `2·i + 1 < 2·src` and `dst ≤ src ≤ 2^32`, so the product fits a u64.
    let centre = |i: usize, src: usize, dst: usize| -> usize {
        let at = (2 * i as u64 + 1) * dst as u64 / (2 * src as u64);
        (at as usize).min(dst - 1)
    };
    for (y, row) in luma.data.chunks_exact(sw).enumerate() {
        let base = centre(y, sh, th) * tw;
        for (x, &v) in row.iter().enumerate() {
            let i = base + centre(x, sw, tw);
            if let (Some(sum), Some(count)) = (sums.get_mut(i), counts.get_mut(i)) {
                *sum += u64::from(v);
                *count += 1;
            }
        }
    }
    let data = sums.iter().zip(&counts).map(|(&sum, &count)| if count == 0 { 0 } else { (sum / u64::from(count)) as u8 }).collect();
    Some(LumaData { data, width: to.0, height: to.1, ..luma })
}

/// PdfCraft patch (82): `luma` averaged down to `to`, but never to more samples than it has on a
/// side (a truncated stream decodes fewer rows than its dictionary says), and returned as it is
/// when that is its own size.
fn shrink_luma_within(luma: LumaData, to: (u32, u32)) -> Option<LumaData> {
    let to = (to.0.min(luma.width).max(1), to.1.min(luma.height).max(1));
    if to == (luma.width, luma.height) {
        return Some(luma);
    }
    shrink_luma(luma, to)
}

/// PdfCraft patch: pixel bytes held by a decoded mask.
fn decoded_mask_size(mask: &DecodedMask) -> usize {
    mask.luma.width as usize * mask.luma.height as usize
}

/// PdfCraft patch (32): whether `stream` names the JPX filter, as a name or in an array, under
/// `/Filter` or its inline abbreviation `/F`. Errs towards `true`: a name the decoder would
/// ignore still counts, which only keeps the target in the key as before.
fn uses_jpx(stream: &Stream<'_>) -> bool {
    uses_filter(stream, JPX_DECODE)
}

/// PdfCraft patch (73): whether `stream` is JBIG2, so that what the page has left, which all of it
/// shares, says something about why this stream failed.
fn uses_jbig2(stream: &Stream<'_>) -> bool {
    uses_filter(stream, JBIG2_DECODE)
}

fn uses_filter(stream: &Stream<'_>, filter: &[u8]) -> bool {
    let dict = stream.dict();
    let is_filter = |name: &Name<'_>| name.deref() == filter;
    [F, FILTER].into_iter().any(|key| {
        dict.get::<Name<'_>>(key).is_some_and(|name| is_filter(&name))
            || dict
                .get::<Array<'_>>(key)
                .is_some_and(|filters| filters.iter::<Name<'_>>().any(|name| is_filter(&name)))
    })
}

/// PdfCraft patch: pixel bytes held by a decoded raster image and its mask.
fn decoded_raster_size(raster: &DecodedRaster) -> usize {
    let image = match &raster.image {
        ImageData::Rgb(d) => d.width as usize * d.height as usize * 3,
        ImageData::Luma(d) => d.width as usize * d.height as usize,
    };
    let alpha = raster
        .alpha
        .as_ref()
        .map(|a| a.width as usize * a.height as usize)
        .unwrap_or(0);
    image.saturating_add(alpha)
}

#[derive(Clone)]
pub(crate) struct DecodedMask {
    pub(crate) luma: LumaData,
}

#[derive(Clone)]
pub(crate) struct DecodedRaster {
    pub(crate) image: ImageData,
    pub(crate) alpha: Option<LumaData>,
    /// Craft patch (knockout groups): whether `alpha` is a soft mask: an `/SMask`, or the opacity that
    /// `/SMaskInData` selects when the data has one. An explicit mask and a color key are not.
    pub(crate) soft_mask: bool,
}

struct DecodeContext<'a> {
    decoded: FilterResult<'a>,
    width: u32,
    height: u32,
    scale_factors: (f32, f32),
    color_space: ColorSpace,
    bits_per_component: u8,
    dict_bpc: Option<u8>,
    decode_arr: SmallVec<[(f32, f32); 4]>,
}

fn decode_context<'a>(
    obj: &ImageXObject<'a>,
    target_dimension: Option<(u32, u32)>,
) -> Option<DecodeContext<'a>> {
    // PdfCraft patch: images and masks over `MAX_IMAGE_PIXELS` are not decoded at all (the
    // renderer skips them anyway): a fuzzed `/W 4294967295` stencil mask allocated gigabytes here.
    // The document's decode limits may set another pixel count, which may follow the length of the
    // image's own data.
    let max_pixels = obj.stream.image_limits().max_image_pixels();
    if !image_size_within(obj.width, obj.height, max_pixels) {
        // PdfCraft patch (73): a picture's JBIG2 mask of a size this bound refuses is one a limit
        // refused, as when the decoder refuses it (below), and its size is the stream's own.
        // `ImageXObject::new` refuses a size of 0, so this is past the bound.
        let limited = obj.masks_picture && uses_jbig2(&obj.stream);
        crate::cache::note_stream_limited(limited);
        (obj.warning_sink)(if limited {
            InterpreterWarning::ContentTruncated
        } else {
            InterpreterWarning::ImageDecodeFailure
        });
        return None;
    }
    let dict = obj.stream.dict();
    let color_space = obj.color_space.clone();
    let decode_params = obj.decode_params(target_dimension);
    let dict_bpc = decode_params.bpc;

    // PdfCraft patch (73): what refused an image decoded before this one says nothing about it,
    // whether or not its filters reach JBIG2.
    hayro_syntax::clear_jbig2_limited();
    // Craft patch (JBIG2 samples): a JBIG2 stream that decoded is not decoded again, whether for the
    // image, a mask, a plate or the inks (see `DecodedImageCache::jbig2_samples`).
    let keep = obj.decoded_cache.as_ref().filter(|_| uses_jbig2(&obj.stream)).map(|cache| (cache, obj.jbig2_key(&decode_params)));
    let (decoded, cut) = match keep.as_ref().and_then(|(cache, key)| cache.jbig2_samples(key)) {
        Some((kept, cut)) => (Ok(kept), cut),
        None => {
            let (decoded, cut) = obj.stream.decoded_image_and_cut(&decode_params);
            if let (Some((cache, key)), Ok(decoded)) = (keep, &decoded) {
                cache.keep_jbig2_samples(key, decoded, cut);
            }
            (decoded, cut)
        }
    };
    let decoded = decoded
        .map_err(|_| {
            // PdfCraft patch (73): left out for the page's allowance, it is content the page's
            // budget skipped, which is reported, and no failure of this image. So is a picture's
            // mask one of the decoder's limits refused, which takes the picture with it
            // (`decode_raster`).
            // Reported so, the decoded-image cache (patch 91) keeps the failure only when the
            // limit is one the stream reaches by itself, whatever the page had left.
            let limited = obj.masks_picture && hayro_syntax::jbig2_limited();
            let left_out =
                (hayro_syntax::page_jbig2_work_spent() || limited) && uses_jbig2(&obj.stream);
            // Craft patch (cut images): so is an image that failed on data a decode limit cut, each
            // time it is decoded.
            let cut = cut != DecodeCut::None;
            crate::cache::note_stream_limited(if left_out {
                obj.masks_picture && hayro_syntax::jbig2_limited_by_stream()
            } else {
                cut
            });
            (obj.warning_sink)(if left_out || cut {
                InterpreterWarning::ContentTruncated
            } else {
                InterpreterWarning::ImageDecodeFailure
            });
        })
        .ok()?;

    let (mut scale_x, mut scale_y) = (1.0, 1.0);

    let (width, height) = decoded
        .image_data
        .as_ref()
        .map(|d| {
            scale_x = obj.width as f32 / d.width as f32;
            scale_y = obj.height as f32 / d.height as f32;

            (d.width, d.height)
        })
        .unwrap_or((obj.width, obj.height));
    // Craft patch: the size an image codec decoded to is held to the same limit.
    if !image_size_within(width, height, max_pixels) {
        (obj.warning_sink)(InterpreterWarning::ImageDecodeFailure);
        return None;
    }

    let color_space = color_space
        .or_else(|| {
            decoded
                .image_data
                .as_ref()
                .map(|i| i.color_space)
                .and_then(|c| {
                    c.and_then(|c| match c {
                        ImageColorSpace::Gray => Some(ColorSpace::device_gray()),
                        ImageColorSpace::Rgb => Some(ColorSpace::device_rgb()),
                        ImageColorSpace::Cmyk => Some(ColorSpace::device_cmyk()),
                        ImageColorSpace::Unknown(_) => None,
                    })
                })
        })
        .unwrap_or(ColorSpace::device_gray());
    // PdfCraft patch (35): on a plate, every sample converts to the ink's film.
    let color_space = match &obj.plate {
        Some(plate) => color_space.plate(plate),
        None => color_space,
    };

    let fallback_bpc = if obj.is_stencil_mask { 1 } else { 8 };

    let bits_per_component = decoded
        .image_data
        .as_ref()
        .map(|i| i.bits_per_component)
        .or(dict_bpc)
        .unwrap_or(fallback_bpc);

    // Craft patch (cut images): a decode limit left out samples the stream holds. A filter also
    // stops at twice the image's own bytes, which leaves out none of them.
    let lacks_samples = match cut {
        DecodeCut::None => false,
        DecodeCut::End => {
            let row_bits = u64::from(width) * u64::from(color_space.num_components()) * u64::from(bits_per_component);
            (decoded.data.len() as u64) < row_bits.div_ceil(8).saturating_mul(u64::from(height))
        }
        // `CodecInput`: the length doesn't show what is missing.
        _ => true,
    };
    if lacks_samples {
        crate::cache::note_stream_limited(true);
        (obj.warning_sink)(InterpreterWarning::ContentTruncated);
    }

    let decode_arr = dict
        .get::<Array<'_>>(D)
        .or_else(|| dict.get::<Array<'_>>(DECODE))
        .map(|a| a.iter::<(f32, f32)>().collect::<SmallVec<_>>())
        .unwrap_or(color_space.default_decode_arr(bits_per_component as f32));

    Some(DecodeContext {
        decoded,
        width,
        height,
        scale_factors: (scale_x, scale_y),
        color_space,
        bits_per_component,
        dict_bpc,
        decode_arr,
    })
}

/// Craft patch (omission reports): a decode that returns nothing has left the picture out, so
/// it says so even where the failing step has no warning of its own (a sample count that doesn't
/// fit, a colour space that can't convert). A decode that already reported something, as the
/// limits and the filters do, isn't reported twice. The report goes through `obj`'s sink, so the
/// decoded-image cache keeps it with the failure and replays it on a later draw.
fn reporting_losses<T>(
    obj: &ImageXObject<'_>,
    decode: impl FnOnce(&ImageXObject<'_>) -> Option<T>,
) -> Option<T> {
    let reported = Arc::new(AtomicBool::new(false));
    let sink: WarningSinkFn = {
        let (reported, sink) = (reported.clone(), obj.warning_sink.clone());
        Arc::new(move |warning| {
            reported.store(true, Ordering::Relaxed);
            sink(warning);
        })
    };
    let decoded = decode(&obj.reporting_to(&sink));
    if decoded.is_none() && !reported.load(Ordering::Relaxed) {
        (obj.warning_sink)(InterpreterWarning::ImageDecodeFailure);
    }
    decoded
}

fn decode_mask(
    obj: &ImageXObject<'_>,
    target_dimension: Option<(u32, u32)>,
) -> Option<DecodedMask> {
    reporting_losses(obj, |obj| decode_mask_unreported(obj, target_dimension))
}

fn decode_mask_unreported(
    obj: &ImageXObject<'_>,
    target_dimension: Option<(u32, u32)>,
) -> Option<DecodedMask> {
    let ctx = decode_context(obj, target_dimension)?;
    let mut height = ctx.height;

    let data = decode_mask_bytes(
        ctx.decoded.data,
        ctx.width,
        &mut height,
        &ctx.color_space,
        ctx.bits_per_component,
        &ctx.decode_arr,
        // Note: The semantics between "normal" soft masks (i.e. masks defined in
        // the graphics state or via `Mask`/`SMask` are inverted compared to
        // stencil masks (defined via `ImageMask`). The former match the semantics
        // of normal alpha images, where 0 stands for invisible and MAX stands for
        // fully opaque. For stencil masks, it's the other way around: 1 means the
        // paint is visible, while 0 means it's invisible.
        obj.is_stencil_mask,
    )?;

    Some(DecodedMask {
        luma: LumaData {
            data,
            width: ctx.width,
            height,
            interpolate: obj.interpolate,
            // A stencil mask is 1-bit whatever a filter reports (ISO 32000-2 §8.9.6.2, Table 87:
            // `/BitsPerComponent` shall be 1 when `/ImageMask` is true). A CCITT-encoded stencil
            // expands to 8-bit grey rows but still carries one sample per bit, so it keeps the
            // 1-bit path (its averaging when minified) instead of being picked.
            one_bit: ctx.bits_per_component == 1 || obj.is_stencil_mask || ctx.dict_bpc == Some(1),
            scale_factors: ctx.scale_factors,
        },
    })
}

fn decode_raster(
    obj: &ImageXObject<'_>,
    target_dimension: Option<(u32, u32)>,
    retryable_failure: &mut bool,
) -> Option<DecodedRaster> {
    reporting_losses(obj, |obj| decode_raster_unreported(obj, target_dimension, retryable_failure))
}

fn decode_raster_unreported(
    obj: &ImageXObject<'_>,
    target_dimension: Option<(u32, u32)>,
    retryable_failure: &mut bool,
) -> Option<DecodedRaster> {
    let mut ctx = decode_context(obj, target_dimension)?;
    let mut height = ctx.height;

    let is_default_decode = ctx.decode_arr
        == ctx
            .color_space
            .default_decode_arr(ctx.bits_per_component as f32);
    let is_inverted_default_decode = ctx.decode_arr
        == ctx
            .color_space
            .inverted_default_decode_arr(ctx.bits_per_component as f32);

    let one_bit = ctx.dict_bpc == Some(1) || ctx.bits_per_component == 1;

    let (obj, left_out) = &noting_left_out(obj);

    // JPX opacity patch (pdfcraft #7292): the opacity in the data replaces an `/SMask`, so the
    // `/Matte` of that one isn't removed from the image.
    let opacity_in_data = uses_opacity_in_data(obj, &ctx.decoded);

    // Matte patch (pdfcraft #7291): a `/Matte` is removed from the image's own components, before they
    // are converted, when the conversion isn't the identity: "If a colour conversion is
    // required, inversion of the preblending shall precede the colour conversion" (ISO
    // 32000-1 §11.6.5.3). A nonlinear one (a CalGray gamma, an ICC profile) doesn't commute
    // with it, so removing it from the converted RGB changed the colours (pdfcraft#7251).
    // DeviceGray and DeviceRGB convert to themselves, and an Indexed image's samples are not
    // colours, so those keep the removal from the RGB below.
    let matte_in_source = !opacity_in_data
        && !ctx.color_space.is_device_gray()
        && !ctx.color_space.is_device_rgb()
        && !ctx.color_space.is_indexed()
        && matte_of(obj, &ctx.color_space).is_some();
    // The mask, once the matte was removed from the components with it.
    let mut matte_alpha = None;

    // Craft patch: the alpha from a colour key, once it was matched before the samples changed.
    let mut key_alpha = None;
    let image_data = if ctx.bits_per_component == 1
        && ctx.color_space.is_device_gray()
        && obj.transfer_function.is_none()
        && !obj.has_mask()
        && (is_default_decode || is_inverted_default_decode)
        && let Some(rows) = complete_bilevel_rows(&ctx.decoded.data, ctx.width, height)
    {
        // Craft patch: complete, unmasked DeviceGray rows already have the two output levels.
        // Keep one decoded byte per pixel instead of expanding to components and then RGB.
        let Some(data) = unpack_bilevel_gray(rows, ctx.width, height, is_inverted_default_decode)
        else {
            *retryable_failure = true;
            (obj.warning_sink)(InterpreterWarning::ImageDecodeFailure);
            return None;
        };
        Some(ImageData::Luma(LumaData {
            data,
            width: ctx.width,
            height,
            interpolate: obj.interpolate,
            one_bit,
            scale_factors: ctx.scale_factors,
        }))
    } else if ctx.bits_per_component == 8
        && !matte_in_source
        && ctx.color_space.supports_u8()
        && obj.transfer_function.is_none()
        && (is_default_decode || is_inverted_default_decode)
    {
        // This is actually the most common case, where the PDF is embedded
        // in such a way where we don't need to decode. In this case,
        // we can prevent the round-trip from f32 back to u8 and just return
        // the raw decoded data, which will already be in
        // RGB8/gray-scale with values between 0 and 255.
        fix_image_length(
            ctx.decoded.data.to_mut(),
            ctx.width,
            &mut height,
            0,
            &ctx.color_space,
        )?;

        // Craft patch: a colour key holds sample values before `/Decode` (ISO 32000-2 §8.9.6.4), so
        // it is matched before they are inverted or moved into the image, as in `decode_inks`.
        if !opacity_in_data && obj.has_colour_key_mask() {
            key_alpha = colour_key_alpha(
                obj,
                &ctx.decoded.data,
                &ctx.color_space,
                ctx.bits_per_component,
                ctx.width,
                &mut height,
                ctx.scale_factors,
            );
        }

        if is_inverted_default_decode {
            for b in ctx.decoded.data.to_mut() {
                *b = 255 - *b;
            }
        }

        if ctx.color_space.is_device_gray() {
            Some(ImageData::Luma(LumaData {
                data: core::mem::take(&mut ctx.decoded.data).into_owned(),
                width: ctx.width,
                height,
                interpolate: obj.interpolate,
                one_bit,
                scale_factors: ctx.scale_factors,
            }))
        } else if ctx.color_space.is_device_rgb() {
            // Craft patch: `DeviceRGB` samples are taken as they are, without a second buffer
            // of the image's size (`fix_image_length` made them whole rows).
            Some(ImageData::Rgb(RgbData {
                data: core::mem::take(&mut ctx.decoded.data).into_owned(),
                width: ctx.width,
                height,
                interpolate: obj.interpolate,
                one_bit,
                scale_factors: ctx.scale_factors,
            }))
        } else {
            let mut output_buf = vec![0; ctx.width as usize * height as usize * 3];
            ctx.color_space
                .convert_u8(&ctx.decoded.data, &mut output_buf)?;

            Some(ImageData::Rgb(RgbData {
                data: output_buf,
                width: ctx.width,
                height,
                interpolate: obj.interpolate,
                one_bit,
                scale_factors: ctx.scale_factors,
            }))
        }
    } else {
        let components = get_components(
            &ctx.decoded.data,
            ctx.width,
            height,
            &ctx.color_space,
            ctx.bits_per_component,
        )?;

        // PdfCraft patch (28): an image with few possible pixel values converts each of them once.
        // Matte patch (pdfcraft #7291): not one whose matte is removed per pixel first.
        let mut rgb_data = if !matte_in_source
            && let Some(rgb) = rgb_via_lookup(
                &components,
                ctx.width,
                height,
                ctx.scale_factors,
                &ctx.color_space,
                ctx.bits_per_component,
                &ctx.decode_arr,
                obj.interpolate,
                one_bit,
            ) {
            height = rgb.height;
            Some(rgb)
        } else {
            let mut f32_data = apply_decode_array(
                &components,
                &ctx.color_space,
                ctx.bits_per_component,
                &ctx.decode_arr,
            )?;

            // Matte patch (pdfcraft #7291): the decoded components in the units `convert_f32` takes,
            // and each component's range there: an ICC `/Lab` image's can be the profile's unit
            // encoding while `ICCProfile::convert_f32` takes physical L\*a\*b\*.
            let ranges = ctx.color_space.to_converter_units(
                &mut f32_data,
                ctx.bits_per_component as f32,
                &ctx.decode_arr,
            );

            fix_image_length(&mut f32_data, ctx.width, &mut height, 0.0, &ctx.color_space)?;

            // Matte patch (pdfcraft #7291): the `/Matte`, in the same units, removed from the decoded
            // components.
            if matte_in_source
                && let Some((alpha, mut matte)) =
                    resolve_matte(obj, &ctx.color_space, target_dimension)
                && alpha.width == ctx.width
                && alpha.height == height
            {
                let _ = ctx.color_space.to_converter_units(
                    &mut matte,
                    ctx.bits_per_component as f32,
                    &ctx.decode_arr,
                );
                unpremultiply_components(&mut f32_data, &alpha.data, &matte, &ranges);
                matte_alpha = Some(alpha);
            }

            // Matte patch (pdfcraft #7291): a tint transform that gives the wrong number of components
            // shifts no other pixel, and a colour is converted once however many pixels have
            // it (patch 28), as the lookup table did before the matte took the image off it.
            if matte_in_source && ctx.color_space.is_tinted() {
                get_rgb_data_converted_once(
                    &f32_data,
                    ctx.width,
                    height,
                    ctx.scale_factors,
                    &ctx.color_space,
                    obj.interpolate,
                    one_bit,
                )
            } else {
                get_rgb_data(
                    &f32_data,
                    ctx.width,
                    height,
                    ctx.scale_factors,
                    &ctx.color_space,
                    obj.interpolate,
                    // PdfCraft patch (#1700): 1 bit per component, so a minified draw averages it.
                    one_bit,
                )
            }
        };

        if let Some(transfer_function) = &obj.transfer_function
            && let Some(rgb_data) = &mut rgb_data
        {
            let apply_single = |data: u8, function: &Function| {
                function
                    .eval(smallvec![data as f32 / 255.0])
                    .and_then(|v| v.first().copied())
                    .map(|v| (v * 255.0 + 0.5) as u8)
                    .unwrap_or(data)
            };

            match transfer_function {
                ActiveTransferFunction::Single(s) => {
                    for data in &mut rgb_data.data {
                        *data = apply_single(*data, s);
                    }
                }
                ActiveTransferFunction::Four(f) => {
                    for data in rgb_data.data.chunks_exact_mut(3) {
                        data[0] = apply_single(data[0], &f[0]);
                        data[1] = apply_single(data[1], &f[1]);
                        data[2] = apply_single(data[2], &f[2]);
                    }
                }
            }
        }

        rgb_data.map(ImageData::Rgb)
    };

    let mut image = image_data?;

    let alpha = if let Some(alpha) = matte_alpha.or(key_alpha) {
        Some(alpha)
    } else if !matte_in_source
        && !opacity_in_data
        && let Some((alpha, matte)) = resolve_matte(obj, &ctx.color_space, target_dimension)
        && alpha.width == ctx.width
        && alpha.height == height
    {
        let mut matte_rgb = [0_u8; 3];
        ctx.color_space.convert_f32(&matte, &mut matte_rgb, false);
        unpremultiply(&mut image, &alpha.data, &matte_rgb);

        Some(alpha)
    } else {
        // Use flatten here, so in case the alpha channel is invalid we can still
        // return the main image (see PDFJS-19611).
        resolve_alpha(
            obj,
            &mut ctx.decoded,
            &ctx.color_space,
            ctx.bits_per_component,
            ctx.width,
            &mut height,
            ctx.scale_factors,
            target_dimension,
        )
        .flatten()
    };

    if mask_left_out(obj, alpha.as_ref(), left_out) {
        return None;
    }

    // Craft patch (omission reports): a mask the image declares and that gave no alpha (its own
    // decode failed, or it couldn't be read as a picture) leaves the image drawn opaque, so what
    // it would have hidden shows: that is a loss of the picture's shape.
    if alpha.is_none() && (opacity_in_data || obj.declares_mask()) {
        (obj.warning_sink)(InterpreterWarning::ImageDecodeFailure);
    }

    let soft_mask = opacity_in_data || obj.stream.dict().get::<Stream<'_>>(SMASK).is_some();
    Some(DecodedRaster { image, alpha, soft_mask })
}

/// PdfCraft patch (73): `obj`, and whether its mask, decoded with it or kept failed by the
/// decoded-image cache, was left out for the page's allowance or a decoder's limit: only those
/// report `ContentTruncated` there (`decode_context`).
fn noting_left_out<'a>(obj: &ImageXObject<'a>) -> (ImageXObject<'a>, Arc<AtomicBool>) {
    let left_out = Arc::new(AtomicBool::new(false));
    let sink: WarningSinkFn = {
        let (left_out, sink) = (left_out.clone(), obj.warning_sink.clone());
        Arc::new(move |warning| {
            if matches!(warning, InterpreterWarning::ContentTruncated) {
                left_out.store(true, Ordering::Relaxed);
            }
            sink(warning);
        })
    };
    (obj.reporting_to(&sink), left_out)
}

/// PdfCraft patch (73): a bad mask leaves the image as it is, but one left out for the page's
/// allowance, or refused by one of the decoder's limits, takes the image with it. Both are
/// reported, and only there is the file not to blame for what the mask would have hidden being
/// shown: a scan's colour layer drawn without its JBIG2 mask covers the page in noise (#6722).
/// A size or count the file damaged can read as past a limit, and is taken for one: it can't
/// be told from a hostile one, and leaving the image out is the safe side. `left_out` is the flag
/// of [`noting_left_out`].
fn mask_left_out(obj: &ImageXObject<'_>, alpha: Option<&LumaData>, left_out: &AtomicBool) -> bool {
    let dict = obj.stream.dict();
    let mask = dict.get::<Stream<'_>>(SMASK).or_else(|| dict.get::<Stream<'_>>(MASK));
    alpha.is_none() && left_out.load(Ordering::Relaxed) && mask.is_some_and(|m| uses_jbig2(&m))
}

/// The complete one-bit rows, if present. Short sample streams still take the general decoder's
/// padding path.
fn complete_bilevel_rows(data: &[u8], width: u32, height: u32) -> Option<&[u8]> {
    let width = usize::try_from(width).ok()?;
    let height = usize::try_from(height).ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    data.get(..width.div_ceil(8).checked_mul(height)?)
}

/// Expand complete one-bit gray rows, ignoring each row's padding bits.
fn unpack_bilevel_gray(rows: &[u8], width: u32, height: u32, inverted: bool) -> Option<Vec<u8>> {
    let width = usize::try_from(width).ok()?;
    let height = usize::try_from(height).ok()?;
    let stride = width.div_ceil(8);
    let mut gray = Vec::new();
    let capacity = width.checked_mul(height)?;
    // A capacity overflow produces an allocation error without attempting an allocation.
    #[cfg(test)]
    let capacity = if FAIL_BILEVEL_RESERVATION.with(|fail| fail.replace(false)) {
        usize::MAX
    } else {
        capacity
    };
    gray.try_reserve_exact(capacity).ok()?;
    let invert = u8::from(inverted);
    for row in rows.chunks_exact(stride) {
        for col in 0..width {
            gray.push((((row[col / 8] >> (7 - col % 8)) & 1) ^ invert) * 255);
        }
    }
    Some(gray)
}

#[cfg(test)]
std::thread_local! {
    static FAIL_BILEVEL_RESERVATION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Craft patch (flatten): the image's samples in its own space's inks (see
/// [`RasterImage::with_inks`](crate::RasterImage::with_inks)): `/Decode` and `/Matte` applied,
/// process colour converted as [`ColorSpace::ink_values`] does, transfer functions left out
/// (as on a plate).
pub(crate) fn decode_inks(
    obj: &ImageXObject<'_>,
    simulation: Option<&CmykSimulation>,
) -> Option<InkImage> {
    if obj.is_mask {
        return None;
    }
    let mut ctx = decode_context(obj, None)?;
    let cs = ctx.color_space.clone();
    let n = cs.components();
    if n == 0 {
        return None;
    }
    let space = cs.ink_space(simulation);
    let bpc = ctx.bits_per_component;
    let mut height = ctx.height;
    let is_default = ctx.decode_arr == cs.default_decode_arr(bpc as f32);
    let is_inverted = ctx.decode_arr == cs.inverted_default_decode_arr(bpc as f32);
    let identity = !cs.is_indexed()
        && space.len() == n
        && !matches!(space, InkSpace::Cmyk { converted: true });
    // JPX opacity patch (pdfcraft #7292): as in `decode_raster`.
    let opacity_in_data = uses_opacity_in_data(obj, &ctx.decoded);
    let matte = obj
        .stream
        .dict()
        .get::<Stream<'_>>(SMASK)
        .and_then(|s| s.dict().get::<ColorComponents>(MATTE))
        .filter(|m| m.len() == n && !cs.is_indexed() && !opacity_in_data);

    let mut alpha_height = height;
    let (obj, left_out) = &noting_left_out(obj);
    let alpha = resolve_alpha(
        obj,
        &mut ctx.decoded,
        &cs,
        bpc,
        ctx.width,
        &mut alpha_height,
        ctx.scale_factors,
        None,
    )
    .flatten();
    // As in `decode_raster`: without the mask, the inks would cover what it hides.
    if mask_left_out(obj, alpha.as_ref(), left_out) {
        return None;
    }
    let matte_alpha = alpha
        .as_ref()
        .filter(|a| a.width == ctx.width && a.height == height && matte.is_some());

    let samples = if bpc == 8 && identity && (is_default || is_inverted) && matte_alpha.is_none() {
        let mut data = ctx.decoded.data.into_owned();
        fix_image_length(&mut data, ctx.width, &mut height, 0, &cs)?;
        if is_inverted {
            for b in &mut data {
                *b = 255 - *b;
            }
        }
        data
    } else {
        let mut components = get_components(&ctx.decoded.data, ctx.width, height, &cs, bpc)?;
        fix_image_length(&mut components, ctx.width, &mut height, 0, &cs)?;
        let width = space.len();
        let mut samples = Vec::with_capacity(components.len() / n * width);
        let mut colors = Vec::new();
        let mut values = Vec::new();
        const CHUNK: usize = 1 << 14;
        for (c, chunk) in components.chunks(CHUNK * n).enumerate() {
            colors.clear();
            for pixel in chunk.chunks_exact(n) {
                let start = colors.len();
                for (sample, range) in pixel.iter().zip(&ctx.decode_arr) {
                    colors.push(decode_sample(*sample, bpc, *range));
                }
                colors.resize(start + n, 0.0);
            }
            if let (Some(matte), Some(alpha)) = (&matte, matte_alpha) {
                for (k, pixel) in colors.chunks_exact_mut(n).enumerate() {
                    let a = alpha.data.get(c * CHUNK + k).copied().unwrap_or(255);
                    if a == 0 {
                        continue;
                    }
                    let a = f32::from(a) / 255.0;
                    for (v, m) in pixel.iter_mut().zip(matte.iter()) {
                        *v = m + (*v - m) / a;
                    }
                }
            }
            values.clear();
            cs.ink_values(&colors, simulation, &mut values);
            samples.extend(values.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
        }
        samples
    };

    Some(InkImage {
        width: ctx.width,
        height,
        space,
        color_space: cs,
        samples,
        alpha,
        scale_factors: ctx.scale_factors,
    })
}

fn decode_mask_bytes(
    mut decoded_data: Cow<'_, [u8]>,
    width: u32,
    height: &mut u32,
    color_space: &ColorSpace,
    bits_per_component: u8,
    decode_arr: &[(f32, f32)],
    invert: bool,
) -> Option<Vec<u8>> {
    let default_decode = color_space.default_decode_arr(bits_per_component as f32);
    let inverted_default = color_space.inverted_default_decode_arr(bits_per_component as f32);
    let fast_path = bits_per_component == 8
        && (decode_arr == default_decode.as_slice() || decode_arr == inverted_default.as_slice());

    let mut data = if fast_path {
        let should_invert = invert ^ (decode_arr == inverted_default.as_slice());
        if should_invert {
            for b in decoded_data.to_mut() {
                *b = 255 - *b;
            }
        }

        decoded_data.into_owned()
    } else {
        let components = get_components(
            &decoded_data,
            width,
            *height,
            color_space,
            bits_per_component,
        )?;

        let f32_data =
            apply_decode_array(&components, color_space, bits_per_component, decode_arr)?;

        if invert {
            f32_data
                .iter()
                .map(|alpha| ((1.0 - *alpha) * 255.0 + 0.5) as u8)
                .collect()
        } else {
            f32_data
                .iter()
                .map(|alpha| (*alpha * 255.0 + 0.5) as u8)
                .collect()
        }
    };

    fix_image_length(&mut data, width, height, 0, color_space)?;

    Some(data)
}

/// JPX opacity patch (pdfcraft #7292): whether the opacity in an image's JPEG 2000 data is its soft
/// mask: `/SMaskInData` is 1 or 2 (ISO 32000-2 Table 87) and the data has opacity. The filter
/// recovers the colors that 2 says were multiplied by it. Without opacity in the data the image's
/// `/SMask` or `/Mask` applies.
fn uses_opacity_in_data(obj: &ImageXObject<'_>, decoded: &FilterResult<'_>) -> bool {
    matches!(obj.stream.dict().get::<u8>(SMASK_IN_DATA), Some(1 | 2)) && decoded.image_data.as_ref().is_some_and(|image| image.alpha.is_some())
}

/// Craft patch: a colour key is matched against the samples in `decoded`, before `/Decode`;
/// `decode_raster` matches it itself when it changes or moves them.
#[allow(clippy::too_many_arguments)]
fn resolve_alpha(
    obj: &ImageXObject<'_>,
    decoded: &mut FilterResult<'_>,
    color_space: &ColorSpace,
    bits_per_component: u8,
    width: u32,
    height: &mut u32,
    scale_factors: (f32, f32),
    target_dimension: Option<(u32, u32)>,
) -> Option<Option<LumaData>> {
    let dict = obj.stream.dict();

    let alpha = if uses_opacity_in_data(obj, decoded) {
        let smask_data = decoded.image_data.as_mut().and_then(|i| i.alpha.take());

        if let Some(mut data) = smask_data {
            fix_image_length(&mut data, width, height, 0, &ColorSpace::device_gray())?;

            Some(LumaData {
                data,
                width,
                height: *height,
                interpolate: obj.interpolate,
                one_bit: false,
                scale_factors,
            })
        } else {
            None
        }
        // Note: `SMASK` field takes precedence over `MASK`, so order matters here.
    } else if let Some(s_mask) = dict
        .get::<Stream<'_>>(SMASK)
        .or_else(|| dict.get::<Stream<'_>>(MASK))
    {
        let obj = ImageXObject::new(&s_mask, |_| None, &obj.warning_sink, None, &obj.cache, obj.decoded_cache.as_ref(), true, None, None)?;

        // PdfCraft patch (82): averaged down when far larger than where it is drawn, and cached.
        obj.decoded_soft_mask(target_dimension, (width, *height)).map(|decoded| decoded.luma)
    } else {
        colour_key_alpha(obj, &decoded.data, color_space, bits_per_component, width, height, scale_factors)
    };

    Some(alpha)
}

/// Craft patch: the alpha that the image's colour-key `/Mask` array, if it has one, gives `samples`,
/// the image's own ones before `/Decode`. Split out of [`resolve_alpha`].
fn colour_key_alpha(
    obj: &ImageXObject<'_>,
    samples: &[u8],
    color_space: &ColorSpace,
    bits_per_component: u8,
    width: u32,
    height: &mut u32,
    scale_factors: (f32, f32),
) -> Option<LumaData> {
    let color_key_mask = obj.stream.dict().get::<SmallVec<[u16; 4]>>(MASK)?;
    let mut mask_data = vec![];

    let components = get_components(samples, width, *height, color_space, bits_per_component)?;

    for pixel in components.chunks_exact(color_space.num_components() as usize) {
        let mut mask_val = 0;

        for (component, min_max) in pixel.iter().zip(color_key_mask.chunks_exact(2)) {
            if *component > min_max[1] || *component < min_max[0] {
                mask_val = 255;
            }
        }

        mask_data.push(mask_val);
    }

    fix_image_length(&mut mask_data, width, height, 0, &ColorSpace::device_gray())?;

    Some(LumaData {
        data: mask_data,
        width,
        height: *height,
        interpolate: obj.interpolate,
        one_bit: false,
        scale_factors,
    })
}

fn resolve_matte(
    obj: &ImageXObject<'_>,
    color_space: &ColorSpace,
    target_dimension: Option<(u32, u32)>,
) -> Option<(LumaData, ColorComponents)> {
    let (s_mask, matte) = matte_of(obj, color_space)?;

    let mask_obj = ImageXObject::new(&s_mask, |_| None, &obj.warning_sink, None, &obj.cache, obj.decoded_cache.as_ref(), true, None, None)?;
    let alpha = decode_mask(&mask_obj, target_dimension)?.luma;

    Some((alpha, matte))
}

/// The image's soft mask and the `/Matte` it gives, in the image's colour space, when it has
/// one with a component for each of the space's. Matte patch (pdfcraft #7291): split out of
/// [`resolve_matte`], so whether there is one is known before the mask is decoded.
fn matte_of<'a>(
    obj: &ImageXObject<'a>,
    color_space: &ColorSpace,
) -> Option<(Stream<'a>, ColorComponents)> {
    let s_mask = obj.stream.dict().get::<Stream<'_>>(SMASK)?;
    let matte = s_mask.dict().get::<ColorComponents>(MATTE)?;

    if matte.len() != color_space.num_components() as usize {
        return None;
    }

    Some((s_mask, matte))
}

/// Matte patch (pdfcraft #7291): the preblending with `matte` removed from decoded components `data`,
/// before they are converted (ISO 32000-1 §11.6.5.3): `c = m + (c′ − m) / α`, each component
/// kept within its range of `ranges`. A pixel with no alpha stays as it is: it isn't drawn.
fn unpremultiply_components(data: &mut [f32], alpha: &[u8], matte: &[f32], ranges: &[(f32, f32)]) {
    let n = matte.len();
    if n == 0 {
        return;
    }
    for (pixel, &a) in data.chunks_exact_mut(n).zip(alpha) {
        if a == 0 {
            continue;
        }
        let inv_alpha = 255.0 / a as f32;
        for ((c, &m), &(lo, hi)) in pixel.iter_mut().zip(matte).zip(ranges) {
            let value = m + (*c - m) * inv_alpha;
            // A NaN component (a NaN matte) is left as decoded; `max` and `min`, unlike
            // `clamp`, can't panic on a range the file made NaN.
            if value.is_finite() {
                *c = value.max(lo.min(hi)).min(lo.max(hi));
            }
        }
    }
}

fn unpremultiply(image: &mut ImageData, alpha: &[u8], matte_rgb: &[u8]) {
    match image {
        ImageData::Rgb(rgb) => {
            for (pixel, &a) in rgb.data.chunks_exact_mut(3).zip(alpha.iter()) {
                if a == 0 {
                    continue;
                }
                let inv_alpha = 255.0 / a as f32;
                for (c, &m) in pixel.iter_mut().zip(matte_rgb.iter()) {
                    let m = m as f32;
                    *c = (m + (*c as f32 - m) * inv_alpha) as u8;
                }
            }
        }
        ImageData::Luma(luma) => {
            let m = matte_rgb[0] as f32;
            for (c, &a) in luma.data.iter_mut().zip(alpha.iter()) {
                if a == 0 {
                    continue;
                }
                let inv_alpha = 255.0 / a as f32;
                *c = (m + (*c as f32 - m) * inv_alpha) as u8;
            }
        }
    }
}

fn get_rgb_data(
    decoded: &[f32],
    width: u32,
    height: u32,
    scale_factors: (f32, f32),
    cs: &ColorSpace,
    interpolate: bool,
    one_bit: bool,
) -> Option<RgbData> {
    // To prevent a panic when calling the `chunks` method.
    if cs.num_components() == 0 {
        return None;
    }

    let mut output = vec![0; width as usize * height as usize * 3];
    cs.convert_f32(decoded, &mut output, false);

    Some(RgbData {
        data: output,
        width,
        height,
        interpolate,
        one_bit,
        scale_factors,
    })
}

/// Matte patch (pdfcraft #7291): `decoded` converted to RGB with each pixel on its own, so a tint
/// transform that gives the wrong number of components shifts no other pixel (patch 28's table
/// converts each entry on its own), and each colour converted once however many pixels have it,
/// as that table did before the matte took the image off it.
fn get_rgb_data_converted_once(
    decoded: &[f32],
    width: u32,
    height: u32,
    scale_factors: (f32, f32),
    cs: &ColorSpace,
    interpolate: bool,
    one_bit: bool,
) -> Option<RgbData> {
    // To prevent a panic when calling the `chunks` method.
    let n = usize::from(cs.num_components());
    if n == 0 {
        return None;
    }

    let mut output = vec![0; width as usize * height as usize * 3];
    // At most this many colours are kept, so the memory stays bounded. When that many are, a new
    // colour replaces one kept colour picked pseudo-randomly, not all of them, so a colour that
    // repeats later in the image is still converted about once, and colours that recur in each
    // row stay kept even when a row has more colours than the cache.
    const MAX_KEPT: usize = 4096;
    let mut converted: HashMap<Vec<u32>, [u8; 3]> = HashMap::new();
    let mut kept: Vec<Vec<u32>> = Vec::new();
    // xorshift64 with a fixed seed, so an image always draws with the same conversions.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut key = Vec::with_capacity(n);
    for (pixel, rgb) in decoded.chunks_exact(n).zip(output.chunks_exact_mut(3)) {
        key.clear();
        key.extend(pixel.iter().map(|component| component.to_bits()));
        if let Some(colour) = converted.get(key.as_slice()) {
            rgb.copy_from_slice(colour);
            continue;
        }
        // A failed conversion leaves black, as in `get_rgb_data`.
        let mut colour = [0_u8; 3];
        let _ = cs.convert_f32(pixel, &mut colour, false);
        if kept.len() < MAX_KEPT {
            kept.push(key.clone());
        } else {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let slot = (state % MAX_KEPT as u64) as usize;
            if let Some(entry) = kept.get_mut(slot) {
                let dropped = core::mem::replace(entry, key.clone());
                converted.remove(&dropped);
            }
        }
        converted.insert(key.clone(), colour);
        rgb.copy_from_slice(&colour);
    }

    Some(RgbData {
        data: output,
        width,
        height,
        interpolate,
        one_bit,
        scale_factors,
    })
}

impl CacheKey for ImageXObject<'_> {
    fn cache_key(&self) -> u128 {
        let dict = self.stream.cache_key();
        // PdfCraft patch: a stream's key is its dictionary's, which tells image XObjects apart by
        // their `/Length` and object. An inline image has neither of its own, so inline images of
        // the same size and encoding, such as the bitmap glyphs of a Type 3 font, had one key and
        // a device reusing images by key drew them all with the first one's samples. Its samples
        // go into its key.
        if self.stream.dict().obj_id().is_some() {
            dict
        } else {
            crate::util::hash128(&(dict, self.stream.raw_data().as_ref()))
        }
    }
}

#[must_use]
fn fix_image_length<T: Copy>(
    image: &mut Vec<T>,
    width: u32,
    height: &mut u32,
    filler: T,
    cs: &ColorSpace,
) -> Option<()> {
    let row_len = width as usize * cs.num_components() as usize;

    if (row_len * *height as usize) <= image.len() {
        // Too much data (or just the right amount), truncate it.
        image.truncate(row_len * *height as usize);
    } else {
        // Too little data, adapt the height and pad.
        *height = image.len().div_ceil(row_len) as u32;

        if !image.len().is_multiple_of(row_len) {
            image.extend(iter::repeat_n(filler, row_len - (image.len() % row_len)));
        }
    }

    if width == 0 || *height == 0 {
        None
    } else {
        Some(())
    }
}

fn get_components(
    data: &[u8],
    width: u32,
    height: u32,
    color_space: &ColorSpace,
    bits_per_component: u8,
) -> Option<Vec<u16>> {
    let result = match bits_per_component {
        1..8 | 9..16 => {
            let mut buf = vec![];
            let bpc = bits_per_component;
            let mut reader = BitReader::new(data);

            for _ in 0..height {
                for _ in 0..width {
                    for _ in 0..color_space.num_components() {
                        // See `stream_ccit_not_enough_data`, some images seemingly don't have
                        // enough data, so we just pad with zeroes in this case.
                        let next = reader.read(bpc).unwrap_or(0) as u16;

                        buf.push(next);
                    }
                }

                reader.align();
            }

            buf
        }
        8 => data.iter().map(|v| *v as u16).collect(),
        // A trailing odd byte is the high byte of a last sample whose low byte is missing, so pad
        // it with zero like the other branches pad short data.
        16 => data
            .chunks(2)
            .map(|v| u16::from_be_bytes([v[0], v.get(1).copied().unwrap_or(0)]))
            .collect(),
        _ => {
            warn!("unsupported bits per component: {bits_per_component}");
            return None;
        }
    };

    Some(result)
}

fn apply_decode_array(
    components: &[u16],
    color_space: &ColorSpace,
    bits_per_component: u8,
    decode: &[(f32, f32)],
) -> Option<Vec<f32>> {
    let mut decoded_arr = vec![];

    for pixel in components.chunks(color_space.num_components() as usize) {
        for (component, range) in pixel.iter().zip(decode) {
            decoded_arr.push(decode_sample(*component, bits_per_component, *range));
        }
    }

    Some(decoded_arr)
}

/// One sample mapped through its `/Decode` range (ISO 32000-2 §8.9.5.2). PdfCraft patch (28):
/// shared by [`apply_decode_array`] and [`rgb_via_lookup`], so both decode alike.
fn decode_sample(sample: u16, bits_per_component: u8, (d_min, d_max): (f32, f32)) -> f32 {
    interpolate(
        sample as f32,
        0.0,
        2.0_f32.powi(bits_per_component as i32) - 1.0,
        d_min,
        d_max,
    )
}

/// PdfCraft patch (28): the most bits a pixel's samples may hold together for
/// [`rgb_via_lookup`] (a table of 65,536 colours).
const MAX_LOOKUP_BITS: usize = 16;

/// PdfCraft patch (28): the RGB of an image whose pixels hold at most [`MAX_LOOKUP_BITS`] bits
/// of samples, converted once per possible pixel value rather than once per pixel, at the
/// height `fix_image_length` gives. `None` when the table would not pay off (the image has no
/// more pixels than it has entries) or does not apply; the caller then converts every pixel.
///
/// The colour of a pixel depends only on its own samples, so the result is the per-pixel one,
/// except where a tint transform gives the wrong number of components. The per-pixel batch then
/// shifts the colours after that pixel. The table converts each entry on its own
/// ([`convert_each`]), so a wrong-sized entry changes only itself, and a value the image never
/// uses cannot change the colour of one it does.
/// A Separation or DeviceN tint transform is a PDF function, often a PostScript calculator
/// program: run once per pixel, an 8-bit spot-colour background of 3304 × 4105 took four
/// seconds and 430 MB to draw; looked up from 256 entries it takes milliseconds.
#[allow(clippy::too_many_arguments)]
fn rgb_via_lookup(
    components: &[u16],
    width: u32,
    height: u32,
    scale_factors: (f32, f32),
    cs: &ColorSpace,
    bits_per_component: u8,
    decode: &[(f32, f32)],
    interpolate: bool,
    one_bit: bool,
) -> Option<RgbData> {
    let n = cs.num_components() as usize;
    let bpc = usize::from(bits_per_component);
    let bits = bpc.checked_mul(n)?;
    // `apply_decode_array` decodes only the samples `/Decode` has a range for: leave a short
    // array to it, and every sample size it doesn't read.
    if n == 0 || bits == 0 || bits > MAX_LOOKUP_BITS || bpc > 16 || decode.len() < n {
        return None;
    }
    // The length rules of `fix_image_length`: extra samples are dropped; missing ones shorten
    // the image to the rows begun, the last row padded with decoded zeros.
    let row_len = usize::try_from(width).ok()?.checked_mul(n)?;
    let wanted = row_len.checked_mul(usize::try_from(height).ok()?)?;
    let (height, used) = if wanted <= components.len() {
        (height, wanted)
    } else {
        (u32::try_from(components.len().div_ceil(row_len)).ok()?, components.len())
    };
    let pixels = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
    let total = pixels.checked_mul(n)?;
    let entries = 1usize << bits;
    if pixels <= entries {
        return None;
    }

    // Every possible pixel value, its samples in order, decoded as `apply_decode_array` would.
    let mask = (1usize << bpc) - 1;
    let mut table_input = Vec::with_capacity(entries * n);
    for code in 0..entries {
        for (k, range) in decode.iter().take(n).enumerate() {
            let sample = ((code >> (bpc * (n - 1 - k))) & mask) as u16;
            table_input.push(decode_sample(sample, bits_per_component, *range));
        }
    }
    // Matte patch (pdfcraft #7291): in the units `convert_f32` takes, as the direct path brings them.
    let unit_lab = cs.decodes_unit_lab(decode);
    let _ = cs.to_converter_units(&mut table_input, f32::from(bits_per_component), decode);
    let mut table = vec![0; entries * 3];
    convert_each(cs, &table_input, n, &mut table);

    let mut data = vec![0; pixels.checked_mul(3)?];
    let whole = used / n;
    let samples = components.get(..whole * n)?;
    for (pixel, rgb) in samples.chunks_exact(n).zip(data.chunks_exact_mut(3)) {
        let code = pixel.iter().fold(0usize, |code, s| (code << bpc) | (usize::from(*s) & mask));
        if let Some(colour) = table.get(code * 3..code * 3 + 3) {
            rgb.copy_from_slice(colour);
        }
    }
    // The pixels past the samples present (at most a row): converted as before, padding and all.
    if whole < pixels {
        let tail: Vec<f32> = (whole * n..total)
            .map(|i| match (components.get(i), decode.get(i % n)) {
                (Some(s), Some(range)) if i < used => {
                    let value = decode_sample(*s, bits_per_component, *range);
                    // Matte patch (pdfcraft #7291): as the table's entries; padding stays 0, as the
                    // direct path pads after converting the units.
                    if unit_lab { unit_lab_to_physical(i % n, value) } else { value }
                }
                _ => 0.0,
            })
            .collect();
        let _ = cs.convert_f32(&tail, data.get_mut(whole * 3..)?, false);
    }

    Some(RgbData {
        data,
        width,
        height,
        interpolate,
        // PdfCraft patch (#1700): the lookup yields RGB, but a 1-bit source stays 1 bit, so a
        // minified draw averages it as line art rather than picking samples.
        one_bit,
        scale_factors,
    })
}

/// PdfCraft patch (28): `input`, `n` decoded samples a pixel, converted into `output` (RGB) one
/// pixel at a time. A Separation or DeviceN tint transform may give more or fewer components
/// than its alternate space takes (a Type 4 program's count is only warned about): converted as
/// one batch, such a result shifts every pixel after it; converted alone, it affects only its
/// own. A failed conversion leaves black, as in `get_rgb_data`.
fn convert_each(cs: &ColorSpace, input: &[f32], n: usize, output: &mut [u8]) {
    if n == 0 {
        return;
    }
    for (pixel, rgb) in input.chunks_exact(n).zip(output.chunks_exact_mut(3)) {
        let _ = cs.convert_f32(pixel, rgb, false);
    }
}

/// PdfCraft patch: whether an image or mask of `width` × `height` may be decoded (at most
/// 2^28 pixels, the renderer's `MAX_IMAGE_PIXELS`).
pub fn image_size_ok(width: u32, height: u32) -> bool {
    image_size_within(width, height, 1 << 28)
}

/// Whether an image or mask of `width` × `height` has at most `max_pixels` pixels and is not
/// empty.
fn image_size_within(width: u32, height: u32, max_pixels: u64) -> bool {
    width > 0 && height > 0 && u64::from(width) * u64::from(height) <= max_pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteen_bit_components_with_odd_length_data_pad_the_missing_byte() {
        let color_space = ColorSpace::device_gray();

        assert_eq!(get_components(&[0x41], 1, 1, &color_space, 16), Some(vec![0x4100]));
        assert_eq!(get_components(&[0x01, 0x02, 0x03], 2, 1, &color_space, 16), Some(vec![0x0102, 0x0300]));
    }

    /// Matte patch (pdfcraft #7291) tests: a soft mask's `/Matte` is removed in the image's own colour
    /// space, before the colours are converted, and an ICC `/Lab` image's components reach the
    /// converter in the units it takes on every path.
    mod matte_source_space {
        use super::super::{ImageData, ImageXObject, decode_raster};
        use crate::color::{ColorSpace, Ink, Plate};
        use crate::cache::Cache;
        use crate::interpret::WarningSinkFn;
        use hayro_syntax::Pdf;
        use hayro_syntax::object::{Object, ObjectIdentifier, Stream};
        use std::sync::Arc;

        /// A PDF whose objects, from 1, are `objects`, then its catalog and an empty page tree.
        fn pdf(objects: &[Vec<u8>]) -> Pdf {
            let catalog = objects.len() + 1;
            let mut objects = objects.to_vec();
            objects.push(format!("<< /Type /Catalog /Pages {} 0 R >>", catalog + 1).into_bytes());
            objects.push(b"<< /Type /Pages /Count 0 /Kids [] >>".to_vec());
            let mut out = b"%PDF-1.7\n".to_vec();
            let mut offsets = Vec::new();
            for (i, body) in objects.iter().enumerate() {
                offsets.push(out.len());
                out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
                out.extend_from_slice(body);
                out.extend_from_slice(b"\nendobj\n");
            }
            let xref = out.len();
            out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
            for offset in offsets {
                out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
            }
            out.extend_from_slice(format!("trailer\n<< /Size {} /Root {catalog} 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
            Pdf::new(out).expect("synthetic pdf")
        }

        /// A stream object with the entries `dict` and the content `data`.
        fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
            let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
            out.extend_from_slice(data);
            out.extend_from_slice(b"\nendstream");
            out
        }

        /// Exercise a failed reservation followed by two decodes of the same cached image.
        fn packed_gray_attempts() -> (
            Vec<crate::InterpreterWarning>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            usize,
        ) {
            use super::super::FAIL_BILEVEL_RESERVATION;
            use crate::cache::DecodedImageCache;
            use std::sync::Mutex;

            let pdf = pdf(&[stream(
                "/Type /XObject /Subtype /Image /Width 4 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 1",
                &[0xaf, 0x51],
            )]);
            let stream = pdf
                .xref()
                .get::<Stream<'_>>(ObjectIdentifier::new(1, 0))
                .expect("image");
            let warnings = Arc::new(Mutex::new(Vec::new()));
            let sink: WarningSinkFn = {
                let warnings = warnings.clone();
                Arc::new(move |warning| warnings.lock().unwrap().push(warning))
            };
            let cache = Cache::new();
            let decoded = DecodedImageCache::new();
            let image = ImageXObject::new(
                &stream,
                |_| None,
                &sink,
                None,
                &cache,
                Some(&decoded),
                false,
                None,
                None,
            )
            .expect("image object");
            FAIL_BILEVEL_RESERVATION.with(|fail| fail.set(true));
            assert!(image.decoded_raster(None).is_none());
            let first_warnings = warnings.lock().unwrap().clone();
            let gray = || image.decoded_raster(None).map(|image| match image.image {
                ImageData::Luma(luma) => luma.data,
                ImageData::Rgb(_) => panic!("expected grayscale data"),
            });
            let retried = gray();
            let cached = gray();
            (first_warnings, retried, cached, decoded.decodes())
        }

        #[test]
        fn packed_gray_allocation_failure_reports_image_omission() {
            let (warnings, _, _, _) = packed_gray_attempts();
            assert!(matches!(
                warnings.as_slice(),
                [crate::InterpreterWarning::ImageDecodeFailure]
            ));
        }

        #[test]
        fn packed_gray_allocation_failure_retries_then_caches() {
            let (_, retried, cached, decodes) = packed_gray_attempts();
            let expected = vec![255, 0, 255, 0, 0, 255, 0, 255];
            assert_eq!(retried, Some(expected.clone()));
            assert_eq!(cached, Some(expected));
            assert_eq!(decodes, 2);
        }

        /// The RGB that object 1 of `objects`, an image, decodes to.
        fn decode(objects: &[Vec<u8>]) -> Vec<u8> {
            let pdf = pdf(objects);
            let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(1, 0)).expect("image");
            let sink: WarningSinkFn = Arc::new(|_| {});
            let cache = Cache::new();
            let image = ImageXObject::new(&stream, |_| None, &sink, None, &cache, None, false, None, None).expect("image object");
            match decode_raster(&image, None, &mut false).expect("decoded").image {
                ImageData::Rgb(rgb) => rgb.data,
                ImageData::Luma(luma) => luma.data.iter().flat_map(|&v| [v; 3]).collect(),
            }
        }

        /// A `width` × 1 image in `space` with the samples `data` and the extra entries
        /// `extra`; with a 1 × 1 soft mask of `alpha` and `/Matte [matte]` when `matte` is
        /// given. `more` are objects from 3 on.
        fn image(space: &str, bpc: u8, width: u32, extra: &str, data: &[u8], mask: Option<(u8, &str)>, more: &[Vec<u8>]) -> Vec<u8> {
            let common = format!("/Type /XObject /Subtype /Image /Width {width} /Height 1");
            let smask = if mask.is_some() { "/SMask 2 0 R" } else { "" };
            let (alpha, matte) = mask.unwrap_or((255, ""));
            let mut objects = vec![
                stream(&format!("{common} /BitsPerComponent {bpc} /ColorSpace {space} {extra} {smask}"), data),
                stream(&format!("{common} /BitsPerComponent 8 /ColorSpace /DeviceGray /Matte [{matte}]"), &vec![alpha; width as usize]),
            ];
            objects.extend_from_slice(more);
            decode(&objects)
        }

        fn close(a: &[u8], b: &[u8]) -> bool {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2)
        }

        /// An s15Fixed16Number (ICC.1 §4.6).
        fn s15f16(value: f64) -> [u8; 4] {
            ((value * 65536.0).round() as i32).to_be_bytes()
        }

        /// An ICC v2 Lab input profile (ICC.1:2001-04 §6) whose `A2B0` lookup (`lut8Type`,
        /// §6.5.7) is the identity: the device colour is CIELAB itself.
        fn lab_profile() -> Vec<u8> {
            let mut lut = [b"mft1".as_slice(), &[0; 4], &[3, 3, 2, 0]].concat();
            for value in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
                lut.extend_from_slice(&s15f16(value));
            }
            for _ in 0..3 {
                lut.extend(0..=255_u8);
            }
            // Two grid points per component, the last varying fastest.
            for point in 0..8 {
                for shift in [2, 1, 0] {
                    lut.push(if (point >> shift) & 1 == 1 { 255 } else { 0 });
                }
            }
            for _ in 0..3 {
                lut.extend(0..=255_u8);
            }
            let white = [s15f16(0.9642), s15f16(1.0), s15f16(0.8249)].concat();
            let wtpt = [b"XYZ ".as_slice(), &[0; 4], &white].concat();
            let tags = [(*b"wtpt", wtpt), (*b"A2B0", lut)];

            let start = 128 + 4 + 12 * tags.len();
            let (mut table, mut data) = (Vec::new(), Vec::new());
            for (signature, tag) in &tags {
                table.extend_from_slice(signature);
                table.extend_from_slice(&((start + data.len()) as u32).to_be_bytes());
                table.extend_from_slice(&(tag.len() as u32).to_be_bytes());
                data.extend_from_slice(tag);
                data.resize(data.len().next_multiple_of(4), 0);
            }
            let mut header = vec![0_u8; 128];
            header[0..4].copy_from_slice(&((start + data.len()) as u32).to_be_bytes());
            header[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
            header[12..16].copy_from_slice(b"scnr");
            header[16..20].copy_from_slice(b"Lab ");
            header[20..24].copy_from_slice(b"Lab ");
            header[36..40].copy_from_slice(b"acsp");
            header[68..80].copy_from_slice(&white);
            [header, (tags.len() as u32).to_be_bytes().to_vec(), table, data].concat()
        }

        /// The issue's fixture (pdfcraft#7251): CalGray with `/Gamma 4`, white at half alpha,
        /// and the same white preblended with a black matte, 128 = 0 + 128/255 × (255 − 0).
        /// Both are white once the preblending is removed; removing it after the gamma left the
        /// preblended one dark.
        #[test]
        fn a_matte_is_removed_before_a_calgray_image_is_converted() {
            let space = "[/CalGray << /WhitePoint [.9505 1 1.089] /Gamma 4 >>]";
            let straight = image(space, 8, 1, "", &[255], Some((128, "")), &[]);
            let preblended = image(space, 8, 1, "", &[128], Some((128, "0")), &[]);
            assert!(close(&preblended, &straight), "preblended {preblended:?}, straight {straight:?}");
        }

        /// An extended unit `/Decode` (`[0 2 0 2 0 2]`) still gives an ICC `/Lab` image's
        /// components in the profile's unit encoding: sample s draws as sample 2s does under
        /// the default `/Decode`, and that is the colour L\* 50 a\* 0 b\* 0 (a mid grey), not
        /// the near black of taking the unit values for physical L\*a\*b\*.
        #[test]
        fn an_extended_unit_lab_decode_draws_as_the_default_decode() {
            let profile = [stream("/N 3", &lab_profile())];
            let space = "[/ICCBased 3 0 R]";
            // 16 bits a component, so both take the same (non-byte) path.
            let sample = |v: u16| [v.to_be_bytes(), 32896_u16.to_be_bytes(), 32896_u16.to_be_bytes()].concat();
            let default = image(space, 16, 1, "", &sample(32768), None, &profile);
            let extended = image(space, 16, 1, "/Decode [0 2 0 2 0 2]", &[16384_u16.to_be_bytes(), 16448_u16.to_be_bytes(), 16448_u16.to_be_bytes()].concat(), None, &profile);
            assert!(default.iter().all(|&c| (100..140).contains(&c)), "default /Decode: {default:?}");
            assert!(close(&extended, &default), "extended {extended:?}, default {default:?}");
        }

        /// An ICC `/Lab` image converted through patch 28's table (more pixels than its 4096
        /// entries) draws the colours one converted pixel by pixel (no more pixels than
        /// entries) does: the table's entries reach the converter in the same units.
        #[test]
        fn icc_lab_images_on_either_side_of_the_lookup_threshold_draw_alike() {
            let profile = [stream("/N 3", &lab_profile())];
            let space = "[/ICCBased 3 0 R]";
            // 4 bits a component, samples 8 8 8: two pixels a 12-bit row of three bytes.
            let row = |width: usize| [0x88_u8, 0x88, 0x88].repeat(width.div_ceil(2));
            let direct = image(space, 4, 4096, "", &row(4096), None, &profile);
            let looked_up = image(space, 4, 4098, "", &row(4098), None, &profile);
            let (direct, looked_up) = (&direct[..3], &looked_up[..3]);
            assert!(direct.iter().all(|&c| c > 64), "direct: {direct:?}");
            assert!(close(looked_up, direct), "looked up {looked_up:?}, direct {direct:?}");
        }

        /// An ICC `/Lab` space whose `/Range` is only part of the unit encoding keeps its 8-bit
        /// samples off the byte path, which would stretch them over the whole encoding: the
        /// largest L\* sample under `/Range [0 .5 0 1 0 1]` draws as L\* 50 does under the
        /// whole range.
        #[test]
        fn a_part_unit_lab_range_maps_8_bit_samples_through_it() {
            let space = "[/ICCBased 3 0 R]";
            let half_l = image(space, 8, 1, "", &[255, 128, 128], None, &[stream("/N 3 /Range [0 .5 0 1 0 1]", &lab_profile())]);
            let whole = image(space, 16, 1, "", &[32768_u16.to_be_bytes(), 32896_u16.to_be_bytes(), 32896_u16.to_be_bytes()].concat(), None, &[stream("/N 3", &lab_profile())]);
            assert!(close(&half_l, &whole), "part range {half_l:?}, whole range {whole:?}");
        }

        /// A single colour in an ICC `/Lab` space whose `/Range` is part of the unit encoding
        /// is still in that encoding, as an image sample is: the colour `.5 .502 .502` under
        /// `/Range [0 .5 0 1 0 1]` draws as the largest L\* sample of an image in that space.
        #[test]
        fn a_part_unit_lab_range_draws_a_single_colour_as_an_image_sample() {
            let profile = stream("/N 3 /Range [0 .5 0 1 0 1]", &lab_profile());
            let pdf = pdf(&[b"[/ICCBased 2 0 R]".to_vec(), profile.clone()]);
            let object = pdf.xref().get::<Object<'_>>(ObjectIdentifier::new(1, 0)).expect("space");
            let space = ColorSpace::new(object, &Cache::new()).expect("ICC space");
            let [r, g, b, _] = space.to_rgba(&[0.5, 128.0 / 255.0, 128.0 / 255.0], 1.0, false).to_rgba8();
            let sample = image("[/ICCBased 3 0 R]", 8, 1, "", &[255, 128, 128], None, &[profile]);
            assert!(close(&[r, g, b], &sample), "colour {:?}, image {sample:?}", [r, g, b]);
        }

        /// A matted spot-colour image whose first 4096 colours fill the converted-once cache
        /// still converts a colour repeated after them once, not once per pixel.
        #[test]
        fn a_colour_repeated_after_the_cache_fills_is_converted_once() {
            let (distinct, repeated) = (4096_usize, 20000_usize);
            let width = distinct + repeated;
            let space = "[/Separation /Spot /DeviceGray << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>]";
            let mut samples: Vec<u8> = (0..distinct as u16).flat_map(u16::to_be_bytes).collect();
            samples.extend(4096_u16.to_be_bytes().repeat(repeated));
            let before = crate::color::tint_transform_runs();
            let _ = image(space, 16, width as u32, "", &samples, Some((255, "0")), &[]);
            let runs = crate::color::tint_transform_runs() - before;
            assert!(runs < (distinct + repeated / 2) as u64, "{runs} tint transform runs for {} colours", distinct + 1);
        }

        /// A matted spot-colour image whose rows each repeat one more colour than the
        /// converted-once cache keeps still converts most colours once, not once per row.
        #[test]
        fn colours_recurring_in_rows_longer_than_the_cache_stay_kept() {
            let (row, rows) = (4097_usize, 50_usize);
            let space = "[/Separation /Spot /DeviceGray << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>]";
            let samples: Vec<u8> = (0..rows).flat_map(|_| (0..row as u16).flat_map(u16::to_be_bytes)).collect();
            let before = crate::color::tint_transform_runs();
            let _ = image(space, 16, (row * rows) as u32, "", &samples, Some((255, "0")), &[]);
            let runs = crate::color::tint_transform_runs() - before;
            assert!(runs < (2 * row) as u64, "{runs} tint transform runs for {rows} rows of {row} colours");
        }

        /// The RGB (film) object 1 of `objects` decodes to on the black plate.
        fn decode_on_plate(objects: &[Vec<u8>], spots_as_process: bool) -> Vec<u8> {
            let pdf = pdf(objects);
            let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(1, 0)).expect("image");
            let sink: WarningSinkFn = Arc::new(|_| {});
            let cache = Cache::new();
            let image = ImageXObject::new(&stream, |_| None, &sink, None, &cache, None, false, None, None).expect("image object");
            let plate = Plate { ink: Ink::Black, overprint: false, simulation: None, spots_as_process };
            match decode_raster(&image.for_plate(&plate), None, &mut false).expect("decoded").image {
                ImageData::Rgb(rgb) => rgb.data,
                ImageData::Luma(luma) => luma.data.iter().flat_map(|&v| [v; 3]).collect(),
            }
        }

        /// An 8-bit ICC `/Lab` image on a plate with an opaque soft mask and a `/Matte` draws as
        /// it does without the matte: the plate's components reach the space it wraps in the
        /// physical L\*a\*b\* it takes.
        #[test]
        fn an_opaque_matte_leaves_an_icc_lab_image_on_a_plate_as_it_was() {
            let profile = stream("/N 3", &lab_profile());
            let common = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8";
            let sample = [128_u8, 128, 128];
            let plain = decode_on_plate(&[stream(&format!("{common} /ColorSpace [/ICCBased 3 0 R]"), &sample), stream("/N 1", b"x"), profile.clone()], false);
            let matted = decode_on_plate(
                &[
                    stream(&format!("{common} /ColorSpace [/ICCBased 3 0 R] /SMask 2 0 R"), &sample),
                    stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Matte [0 0 0]", &[255]),
                    profile,
                ],
                false,
            );
            assert!(plain[0] < 250, "a mid grey puts some black on the plate: {plain:?}");
            assert!(close(&matted, &plain), "matted {matted:?}, plain {plain:?}");
        }

        /// A matted spot-colour image on a plate still runs its tint transform once per colour,
        /// not once per pixel.
        #[test]
        fn a_matted_spot_colour_image_on_a_plate_converts_each_colour_once() {
            let width = 5000;
            let space = "[/Separation /Spot /DeviceCMYK << /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 0 0 1] /N 1 >>]";
            let common = format!("/Type /XObject /Subtype /Image /Width {width} /Height 1 /BitsPerComponent 8");
            let objects = [
                stream(&format!("{common} /ColorSpace {space} /SMask 2 0 R"), &vec![200; width]),
                stream(&format!("{common} /ColorSpace /DeviceGray /Matte [0]"), &vec![255; width]),
            ];
            let before = crate::color::tint_transform_runs();
            let film = decode_on_plate(&objects, true);
            let runs = crate::color::tint_transform_runs() - before;
            assert!(film[0] < 250, "the spot colour puts black on the plate: {:?}", &film[..3]);
            assert!(runs < width as u64 / 100, "{runs} tint transform runs for one colour");
        }
    }
}
