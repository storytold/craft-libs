//! Galleys and layout jobs.

use crate::style::text_measure::{ReadingOrder, text_direction};
use craft_i18n::Direction;
use egui::emath::GuiRounding as _;
use egui::epaint::text::FontsView;
use egui::text::{ByteIndex, LayoutJob, LayoutSection};
use egui::{Context, FontId, Galley, Rect};
use std::ops::Range;
use std::sync::Arc;

/// The least and the largest text size handed to egui, in points, for an app's style can hold any number. egui panics on
/// a size that is not above 0 and on a glyph over 65,535 pixels wide, and draws none over 1,024 pixels. Nothing shows at
/// the least size.
const LEAST_SIZE: f32 = 0.01;
const LARGEST_SIZE: f32 = 4096.0;

/// `size` as egui can lay it out.
pub(crate) fn drawable_size(size: f32) -> f32 {
    if size.is_nan() { LEAST_SIZE } else { size.clamp(LEAST_SIZE, LARGEST_SIZE) }
}

/// Lays `job` out with the context's fonts. A section with no line height gets its face's row height rounded up to a
/// whole number of points: egui rounds a row to whole physical pixels, so a fractional height would give rows of
/// different logical heights at different interface scales (14.5 at scale 2, 15 at scale 1), and a wrapped text would
/// change height with the scale.
pub(crate) fn layout(ctx: &Context, job: LayoutJob) -> Arc<Galley> {
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_text_layout(ctx);
    crate::fonts::on_demand::laid_out(ctx, &job.text);
    ctx.fonts_mut(|fonts| layout_with(fonts, job))
}

/// `spacing` when it is one a text can take: finite and above zero.
pub(crate) fn usable_spacing(spacing: f32) -> Option<f32> {
    (spacing.is_finite() && spacing > 0.0).then_some(spacing)
}

/// The height of a line of a text whose family or line spacing is the caller's own, where `role_line` is the line height
/// of the role that gives its size, at the text's scale. A measured text and an edited one both take their lines from
/// here, so they agree on the text's height. `spacing` is a [`usable_spacing`]. `None` is the font's own row height, for a
/// size or role line that gives no height.
pub(crate) fn spaced_line(fonts: &mut FontsView<'_>, font: &FontId, role_line: f32, spacing: Option<f32>) -> Option<f32> {
    held_line(fonts.row_height(font), role_line, spacing.unwrap_or(1.0))
}

/// `spacing` times the font's `row`, a whole number of points as [`layout`]'s own heights are, and no higher than
/// `spacing` times `role_line`: components keep that room for a line (`TextLook::line_height`) without measuring the
/// font. A line is at least a point high.
fn held_line(row: f32, role_line: f32, spacing: f32) -> Option<f32> {
    let room = role_line * spacing;
    let line = (row.min(role_line) * spacing).ceil();
    let line = if line > room { room.floor().max(1.0) } else { line };
    (line.is_finite() && row > 0.0 && role_line > 0.0).then_some(line)
}

/// [`layout`] over fonts the caller already holds: every text of the kit passes here.
pub(crate) fn layout_with(fonts: &mut FontsView<'_>, mut job: LayoutJob) -> Arc<Galley> {
    set_line_heights(fonts, &mut job);
    fonts.layout_job(job)
}

fn set_line_heights(fonts: &mut FontsView<'_>, job: &mut LayoutJob) {
    for section in &mut job.sections {
        section.format.font_id.size = drawable_size(section.format.font_id.size);
        if section.format.line_height.is_none() {
            section.format.line_height = Some(fonts.row_height(&section.format.font_id).ceil());
        }
    }
}

/// [`layout`] with the base direction of each paragraph from `order`. The galley holds the text and sections of `job`
/// whole, so its characters and bytes count as in a layout of one direction.
pub(crate) fn layout_paragraphs(ctx: &Context, mut job: LayoutJob, order: &ReadingOrder) -> Arc<Galley> {
    match order {
        ReadingOrder::Each(directions) if job.wrap.max_rows > 1 => {
            #[cfg(feature = "testing")]
            crate::runtime::measure::count_text_layout(ctx);
            crate::fonts::on_demand::laid_out(ctx, &job.text);
            ctx.fonts_mut(|fonts| stack_paragraphs(fonts, job, directions))
        }
        // One row shows the first paragraph only.
        _ => {
            job.direction = text_direction(order.at(0));
            layout(ctx, job)
        }
    }
}

/// Lays each paragraph of `job` out in its own direction and stacks the rows in one galley. Paragraphs below the last
/// row the job allows have no rows in it, and its intrinsic size counts them.
fn stack_paragraphs(fonts: &mut FontsView<'_>, mut job: LayoutJob, directions: &[Direction]) -> Arc<Galley> {
    set_line_heights(fonts, &mut job);
    if job.wrap.max_width.is_finite() {
        // The width the font cache lays the paragraphs out at, which bounds the galley's rect too.
        job.wrap.max_width = job.wrap.max_width.round_ui();
    }
    let text = std::mem::take(&mut job.text);
    let sections = std::mem::take(&mut job.sections);
    let limited = job.wrap.max_rows != usize::MAX;
    let mut rows_left = job.wrap.max_rows;
    let mut galleys: Vec<Arc<Galley>> = Vec::new();
    let (mut start, mut first_section) = (0, 0);
    let (mut hidden, mut ends_with_newline) = (false, false);
    for &direction in directions {
        let rest = text.get(start..).unwrap_or_default();
        let end = rest.find('\n').map_or(text.len(), |at| start + at);
        // A `\n` that ends the text stays in the last paragraph, whose layout adds the empty row after it.
        let end = if end + 1 == text.len() { text.len() } else { end };
        let last = end == text.len();
        first_section += sections.iter().skip(first_section).take_while(|section| section.byte_range.end.0 <= start).count();
        let mut paragraph = LayoutJob {
            text: text.get(start..end).unwrap_or_default().to_owned(),
            sections: sections_within(sections.get(first_section..).unwrap_or_default(), start..end),
            direction: text_direction(direction),
            ..job.clone()
        };
        if !galleys.is_empty() {
            paragraph.first_row_min_height = 0.0;
        }
        if hidden {
            paragraph.wrap.max_rows = 1;
            let mut galley = fonts.layout_job(paragraph);
            show_rows(Arc::make_mut(&mut galley), None);
            galleys.push(galley);
            if last {
                break;
            }
            start = end + 1;
            continue;
        }
        paragraph.wrap.max_rows = rows_left;
        let uncut = (limited && !last).then(|| paragraph.clone());
        let mut galley = fonts.layout_job(paragraph);
        if let Some(mut cut) = uncut
            && !galley.elided
            && galley.rows.len() >= rows_left
        {
            // The rows are used up and text follows: a `\n` after the paragraph makes its last row end with the
            // overflow character.
            cut.text.push('\n');
            if let Some(section) = cut.sections.last_mut() {
                section.byte_range.end = ByteIndex(cut.text.len());
            }
            let cut = fonts.layout_job(cut);
            show_rows(Arc::make_mut(&mut galley), Some(&cut));
        }
        if limited {
            rows_left = rows_left.saturating_sub(galley.rows.len());
        }
        hidden = galley.elided;
        ends_with_newline = galley.rows.last().is_some_and(|row| row.ends_with_newline);
        galleys.push(galley);
        if last {
            break;
        }
        start = end + 1;
    }
    let pixels_per_point = galleys.first().map_or(1.0, |galley| galley.pixels_per_point);
    job.text = text;
    job.sections = sections;
    let mut stacked = Galley::concat(Arc::new(job), &galleys, pixels_per_point);
    if let Some(row) = stacked.rows.last_mut() {
        // `concat` ends every galley but the last with a line break, and hidden paragraphs can follow this row's.
        row.ends_with_newline = ends_with_newline;
    }
    Arc::new(stacked)
}

/// Gives `galley` the rows of `shown`, or none, and keeps its intrinsic size.
fn show_rows(galley: &mut Galley, shown: Option<&Galley>) {
    galley.rows = shown.map_or_else(Vec::new, |shown| shown.rows.clone());
    galley.elided = shown.is_none_or(|shown| shown.elided);
    galley.rect = shown.map_or(Rect::ZERO, |shown| shown.rect);
    galley.mesh_bounds = shown.map_or(Rect::NOTHING, |shown| shown.mesh_bounds);
    galley.num_vertices = shown.map_or(0, |shown| shown.num_vertices);
    galley.num_indices = shown.map_or(0, |shown| shown.num_indices);
}

/// The parts of `sections` within `bytes` of their text, counted from its start. `sections` start with the one that
/// holds the first of those bytes. A blank line keeps an empty section, which gives it its height.
fn sections_within(sections: &[LayoutSection], bytes: Range<usize>) -> Vec<LayoutSection> {
    sections
        .iter()
        .take_while(|section| section.byte_range.start.0 <= bytes.end)
        .map(|section| {
            let Range { start, end } = section.byte_range;
            LayoutSection {
                leading_space: if bytes.start <= start.0 { section.leading_space } else { 0.0 },
                byte_range: ByteIndex(start.0.saturating_sub(bytes.start))..ByteIndex(end.0.min(bytes.end).saturating_sub(bytes.start)),
                format: section.format.clone(),
            }
        })
        .collect()
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod line_tests {
    use super::held_line;
    use crate::testing::trial;

    /// The face's row, the role's line, the spacing, and the line they give.
    #[trial]
    fn a_line_is_no_higher_than_its_role_allows() {
        for (row, role_line, spacing, line) in [
            (14.5, 16.0, 1.0, Some(15.0)),
            (22.0, 16.0, 1.0, Some(16.0)),
            // A role's line at a scale is no whole number of points: rounding up would pass it.
            (22.0, 17.6, 1.0, Some(17.0)),
            (17.2, 17.6, 1.0, Some(17.0)),
            (22.0, 16.0, 1.1, Some(17.0)),
            (22.0, 16.0, 0.6, Some(9.0)),
            (14.5, 16.0, 0.6, Some(9.0)),
            (22.0, 16.0, 0.01, Some(1.0)),
            (0.0, 0.0, 1.0, None),
            (f32::NAN, 16.0, f32::MAX, None),
        ] {
            assert_eq!(held_line(row, role_line, spacing), line, "a row of {row} on a line of {role_line} at {spacing}");
        }
    }
}
