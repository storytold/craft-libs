use crate::GlyphDrawMode;
use crate::context::Context;
use crate::device::{Device, TextShow};
use crate::font::Glyph;
use crate::interpret::path::{
    get_paint, in_fill_stroke_group, needs_fill_stroke_group, paints_nothing, with_fill_stroke_group,
};
use crate::interpret::state::TextStateFont;
use hayro_syntax::object;
use hayro_syntax::page::Resources;
use kurbo::Affine;

pub(crate) fn show_text_string<'a>(
    ctx: &mut Context<'a>,
    device: &mut impl Device<'a>,
    resources: &Resources<'a>,
    text: &object::String<'_>,
) {
    device.begin_text_show(text_show(ctx));
    show_text_run(ctx, device, |ctx, device, pass| show_string_pass(ctx, device, resources, text, pass));
    device.end_text_show();
}

pub(crate) fn show_text_array<'a>(
    ctx: &mut Context<'a>,
    device: &mut impl Device<'a>,
    resources: &Resources<'a>,
    text: &object::Array<'_>,
) {
    device.begin_text_show(text_show(ctx));
    show_text_run(ctx, device, |ctx, device, pass| {
        for item in text.iter::<object::Object<'_>>() {
            match item {
                object::Object::Number(number) => ctx.get_mut().text_state.apply_adjustment(number.as_f32()),
                object::Object::String(text) => show_string_pass(ctx, device, resources, &text, pass),
                _ => {}
            }
        }
    });
    device.end_text_show();
}

/// Craft patch (text operators): how text shown in the current state paints.
fn text_show(ctx: &Context<'_>) -> TextShow {
    use TextRenderingMode as Mode;
    let state = ctx.get();
    let mode = state.text_state.render_mode;
    // Type 3 procedures paint themselves in every mode but the invisible one (`show_glyph`).
    let (fill, stroke) = if state.text_state.font.as_ref().is_some_and(|font| font.is_type3()) {
        (!matches!(mode, Mode::Invisible), false)
    } else {
        (
            matches!(
                mode,
                Mode::Fill | Mode::FillStroke | Mode::FillAndClip | Mode::FillAndStrokeAndClip
            ),
            matches!(
                mode,
                Mode::Stroke | Mode::FillStroke | Mode::StrokeAndClip | Mode::FillAndStrokeAndClip
            ),
        )
    };
    TextShow {
        knockout: state.graphics_state.text_knockout,
        fill: fill.then_some(state.graphics_state.non_stroke_alpha),
        stroke: stroke.then_some(state.graphics_state.stroke_alpha),
    }
}

#[derive(Clone, Copy)]
enum TextPass {
    /// Everything that the rendering mode paints, one glyph after the other.
    All,
    Fill,
    Stroke,
}

/// Fill the entire text-showing operation before stroking it, including all strings in TJ.
/// Replaying the source avoids an input-sized vector of positioned glyphs. Only the text
/// matrix advances while reading these operands; clipping paths from the first pass remain.
///
/// Craft patch (text operators): for a device that takes the group
/// (`Device::groups_text_fill_and_stroke`), what the operator fills and strokes composites as a
/// knockout group where that shows (ISO 32000-2 §11.7.4.4). With text knockout on, the group
/// holds all glyphs, and a pass that paints nothing runs outside it. With it off, each glyph
/// composites with the ones before it (§9.3.8) and gets a group only when both paints mark the page.
fn show_text_run<'a, D: Device<'a>>(
    ctx: &mut Context<'a>,
    device: &mut D,
    mut draw: impl FnMut(&mut Context<'a>, &mut D, TextPass),
) {
    let state = ctx.get();
    if !matches!(
        state.text_state.render_mode,
        TextRenderingMode::FillStroke | TextRenderingMode::FillAndStrokeAndClip
    ) {
        draw(ctx, device, TextPass::All);
        return;
    }

    let text_knockout = state.graphics_state.text_knockout;
    // A Type 3 glyph is drawn once, whatever the mode (`show_glyph`).
    let strokes = state.text_state.font.as_ref().is_some_and(|font| !font.is_type3());
    if !(strokes && device.groups_text_fill_and_stroke()) {
        fill_then_stroke(ctx, device, draw);
        return;
    }

    let needs_group = needs_fill_stroke_group(ctx, device);
    let empty_fill = needs_group && paints_nothing(ctx, false);
    let empty_stroke = needs_group && paints_nothing(ctx, true);
    if !text_knockout
        && (device.in_knockout_group() || (needs_group && !empty_fill && !empty_stroke))
    {
        // The elements of an enclosing knockout group replace each other, so there the order alone
        // keeps the fill and the stroke of a glyph together.
        draw(ctx, device, TextPass::All);
    } else if !text_knockout || !needs_group || (empty_fill && empty_stroke) {
        fill_then_stroke(ctx, device, draw);
    } else if empty_fill {
        let start = ctx.get().text_state.text_matrix;
        draw(ctx, device, TextPass::Fill);
        in_fill_stroke_group(ctx, device, |ctx, device| replay_stroke(ctx, device, start, draw));
    } else if empty_stroke {
        let start = ctx.get().text_state.text_matrix;
        in_fill_stroke_group(ctx, device, |ctx, device| draw(ctx, device, TextPass::Fill));
        replay_stroke(ctx, device, start, draw);
    } else {
        in_fill_stroke_group(ctx, device, |ctx, device| fill_then_stroke(ctx, device, draw));
    }
}

/// Fills all glyphs of a text-showing operation, and then strokes them all.
fn fill_then_stroke<'a, D: Device<'a>>(
    ctx: &mut Context<'a>,
    device: &mut D,
    mut draw: impl FnMut(&mut Context<'a>, &mut D, TextPass),
) {
    let start = ctx.get().text_state.text_matrix;
    draw(ctx, device, TextPass::Fill);
    replay_stroke(ctx, device, start, draw);
}

fn replay_stroke<'a, D: Device<'a>>(
    ctx: &mut Context<'a>,
    device: &mut D,
    start: Affine,
    draw: impl FnOnce(&mut Context<'a>, &mut D, TextPass),
) {
    let end = ctx.get().text_state.text_matrix;
    ctx.get_mut().text_state.text_matrix = start;
    draw(ctx, device, TextPass::Stroke);
    ctx.get_mut().text_state.text_matrix = end;
}

fn show_string_pass<'a>(
    ctx: &mut Context<'a>,
    device: &mut impl Device<'a>,
    resources: &Resources<'a>,
    text: &object::String<'_>,
    pass: TextPass,
) {
    let bytes = text.as_bytes();

    let Some(font) = ctx.get().text_state.font.clone() else {
        warn!("tried to show text without active font");
        // Craft patch (omission reports): the text is not drawn; an unreadable composite font
        // keeps the reading of its codes whether or not a stand-in loaded.
        let shows = match ctx.get().text_state.unreadable {
            Some(type3) => unreadable_shows_text(bytes, type3),
            None => shows_a_character(bytes),
        };
        report_text_not_drawn(ctx, shows);

        return;
    };

    // In case we have a fallback font (which occurs if either no font was set at all
    // in the content stream, or an invalid one), we only want to show the glyphs
    // using Helvetica if the bytes are actually valid ASCII.
    let show_glyphs = matches!(font, TextStateFont::Font(_))
        || (matches!(font, TextStateFont::Fallback(_)) && bytes.is_ascii());

    if let Some(type3) = ctx.get().text_state.unreadable {
        // Craft patch (omission reports): no stand-in reads the codes of this font.
        report_text_not_drawn(ctx, unreadable_shows_text(bytes, type3));
    } else if !show_glyphs {
        // Craft patch (omission reports): non-ASCII text in the fallback font advances but is
        // not drawn. Any byte is checked, not only the non-ASCII ones.
        report_text_not_drawn(ctx, shows_a_character(bytes));
    }

    let mut cur_idx = 0;

    while cur_idx < bytes.len() {
        let code = font.read_code(bytes, cur_idx);
        cur_idx += usize::from(code.len);

        if show_glyphs {
            let (glyph, glyph_transform) = font.get_glyph(
                font.map_code(code),
                code,
                ctx,
                resources,
                font.origin_displacement(code),
            );
            show_glyph(ctx, device, &glyph, glyph_transform, pass);
        }

        ctx.get_mut().text_state.apply_code_advance(code);
    }
}

/// Craft patch (omission reports): whether text has a character: a byte is a blank if it
/// is a control, a space or the no-break space.
fn shows_a_character(bytes: &[u8]) -> bool {
    bytes.iter().any(|b| *b > 0x20 && *b != 0x7F && *b != 0xA0)
}

/// Craft patch (omission reports): whether text in a font that could not be read has a character.
/// A Type 3 font reads a byte a code, and a byte is a blank only if it is a control, a space or the
/// no-break space. A Type 0 font reads two bytes a code (a last single byte is a code of its own),
/// and only the codes 0, 0x20 and 0xA0 are known to be blank: any other code is a glyph of the
/// font, even a small one, so it is reported.
fn unreadable_shows_text(bytes: &[u8], type3: bool) -> bool {
    if type3 {
        return shows_a_character(bytes);
    }
    bytes.chunks(2).any(|code| {
        let value = code.iter().fold(0u16, |v, b| (v << 8) | u16::from(*b));
        !matches!(value, 0 | 0x20 | 0xA0)
    })
}

/// Craft patch (omission reports): reports `UnsupportedFont` for text that is not drawn, when it
/// would show: in visible optional content, in a mode that paints (not 3, and not 7, which only
/// clips), and when `shows` says it has a character.
fn report_text_not_drawn(ctx: &Context<'_>, shows: bool) {
    if shows
        && ctx.ocg_state.is_visible()
        && !matches!(
            ctx.get().text_state.render_mode,
            TextRenderingMode::Invisible | TextRenderingMode::Clip
        )
    {
        (ctx.settings.warning_sink)(crate::InterpreterWarning::UnsupportedFont);
    }
}

pub(crate) fn next_line(ctx: &mut Context<'_>, tx: f64, ty: f64) {
    let new_matrix = ctx.get_mut().text_state.text_line_matrix * Affine::translate((tx, ty));
    ctx.get_mut().text_state.text_line_matrix = new_matrix;
    ctx.get_mut().text_state.text_matrix = new_matrix;
}

fn show_glyph<'a>(
    ctx: &mut Context<'a>,
    device: &mut impl Device<'a>,
    glyph: &Glyph<'a>,
    glyph_transform: Affine,
    pass: TextPass,
) {
    if !ctx.ocg_state.is_visible() {
        return;
    }

    // Type 3 procedures paint themselves and ignore fill/stroke modes. Keep the existing
    // single-paint behavior when an outline run requires a second, stroke-only pass.
    if matches!((glyph, pass), (Glyph::Type3(_), TextPass::Stroke)) {
        return;
    }

    device.set_soft_mask(ctx.get().graphics_state.soft_mask.clone());
    device.set_blend_mode(ctx.get().graphics_state.blend_mode);
    device.set_alpha_is_shape(ctx.get().graphics_state.alpha_is_shape);
    // Craft patch (flatten): tell the device the overprint parameters.
    crate::interpret::path::set_overprint(ctx, device);
    let stroke_props = ctx.stroke_props();

    // PdfCraft patch: only mode 3 has any effect on text in a Type 3 font (ISO 32000-1
    // 9.3.6). Stroking ran the glyph procedure a second time, so `2 Tr` made bitmap fonts
    // look bold, and the clip modes have no outline to clip with.
    let render_mode = match (glyph, ctx.get().text_state.render_mode, pass) {
        (Glyph::Type3(_), TextRenderingMode::Invisible, _) => TextRenderingMode::Invisible,
        (Glyph::Type3(_), _, _) => TextRenderingMode::Fill,
        (_, TextRenderingMode::FillAndStrokeAndClip, TextPass::Fill) => TextRenderingMode::FillAndClip,
        (_, _, TextPass::Fill) => TextRenderingMode::Fill,
        (_, _, TextPass::Stroke) => TextRenderingMode::Stroke,
        (_, mode, TextPass::All) => mode,
    };

    match render_mode {
        TextRenderingMode::Fill => {
            device.draw_glyph(
                glyph,
                ctx.get().ctm,
                glyph_transform,
                &get_paint(ctx, false),
                &GlyphDrawMode::Fill,
            );
        }
        TextRenderingMode::Stroke => {
            device.draw_glyph(
                glyph,
                ctx.get().ctm,
                glyph_transform,
                &get_paint(ctx, true),
                &GlyphDrawMode::Stroke(stroke_props),
            );
        }
        TextRenderingMode::FillStroke | TextRenderingMode::FillAndStrokeAndClip => {
            if matches!(render_mode, TextRenderingMode::FillAndStrokeAndClip) {
                clip_glyph(ctx, glyph, glyph_transform);
            }
            with_fill_stroke_group(ctx, device, |ctx, device| {
                device.draw_glyph(
                    glyph,
                    ctx.get().ctm,
                    glyph_transform,
                    &get_paint(ctx, false),
                    &GlyphDrawMode::Fill,
                );
                device.draw_glyph(
                    glyph,
                    ctx.get().ctm,
                    glyph_transform,
                    &get_paint(ctx, true),
                    &GlyphDrawMode::Stroke(stroke_props),
                );
            });
        }
        TextRenderingMode::Invisible => {
            // Still call draw_glyph for invisible text, so that it can
            // for example be used for text extraction.
            device.draw_glyph(
                glyph,
                ctx.get().ctm,
                glyph_transform,
                &get_paint(ctx, false),
                &GlyphDrawMode::Invisible,
            );
        }
        TextRenderingMode::Clip => {
            clip_glyph(ctx, glyph, glyph_transform);
            // PdfCraft patch (#3116): report clipping text separately from invisible OCR text.
            // Extraction filters must retain text that is filled through its
            // clipping path without rendering devices drawing it directly.
            device.draw_glyph(
                glyph,
                ctx.get().ctm,
                glyph_transform,
                &get_paint(ctx, false),
                &GlyphDrawMode::Clip,
            );
        }
        TextRenderingMode::FillAndClip => {
            clip_glyph(ctx, glyph, glyph_transform);
            device.draw_glyph(
                glyph,
                ctx.get().ctm,
                glyph_transform,
                &get_paint(ctx, false),
                &GlyphDrawMode::Fill,
            );
        }
        TextRenderingMode::StrokeAndClip => {
            clip_glyph(ctx, glyph, glyph_transform);
            device.draw_glyph(
                glyph,
                ctx.get().ctm,
                glyph_transform,
                &get_paint(ctx, true),
                &GlyphDrawMode::Stroke(stroke_props),
            );
        }
    }
}

pub(crate) fn clip_glyph(context: &mut Context<'_>, glyph: &Glyph<'_>, transform: Affine) {
    // Only actual glyph outlines contribute to the accumulated text clip.
    match glyph {
        Glyph::Outline(o) => {
            let outline = (context.get().ctm * transform) * o.outline();
            let has_outline = outline.segments().next().is_some();

            if has_outline {
                context.text_clip.path.extend(outline);
            }
        }
        Glyph::Type3(_) => {
            warn!("text rendering mode clip not implemented for shape glyphs");
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum TextRenderingMode {
    #[default]
    Fill,
    Stroke,
    FillStroke,
    Invisible,
    FillAndClip,
    StrokeAndClip,
    FillAndStrokeAndClip,
    Clip,
}

#[cfg(test)]
mod unreadable_text_tests {
    use super::{shows_a_character, unreadable_shows_text};

    #[test]
    fn only_known_blank_codes_of_an_unreadable_font_are_silent() {
        // Type 0: two bytes a code.
        for shown in [&[0u8, 1, 0, 2][..], &[0, 0x12, 0, 0x1F], &[0, 3], &[0x41], &[0, 0x20, 0, 3]] {
            assert!(unreadable_shows_text(shown, false), "{shown:?}");
        }
        for blank in [&[][..], &[0, 0x20], &[0, 0, 0, 0x20], &[0, 0x20, 0, 0xA0]] {
            assert!(!unreadable_shows_text(blank, false), "{blank:?}");
        }
        // Type 3: one byte a code, and a control or a space is blank.
        assert!(unreadable_shows_text(&[0x41], true));
        assert!(!unreadable_shows_text(&[0, 1, 0x1F, 0x20, 0x7F, 0xA0], true));
    }

    #[test]
    fn a_no_break_space_alone_shows_no_character() {
        assert!(!shows_a_character(&[0xA0]));
        assert!(!shows_a_character(&[0xA0, 0x20, 0x09, 0x7F, 0]));
        assert!(shows_a_character(&[b'A', 0xA0]));
        assert!(shows_a_character(&[0xA0, 0xE9]));
    }
}
