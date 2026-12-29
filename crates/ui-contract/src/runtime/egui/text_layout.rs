//! Galleys and layout jobs.

use crate::style::text_measure::{ReadingOrder, text_direction};
use craft_i18n::Direction;
use egui::emath::GuiRounding as _;
use egui::epaint::text::FontsView;
use egui::text::{ByteIndex, LayoutJob, LayoutSection};
use egui::{Context, Galley};
use std::ops::Range;
use std::sync::Arc;

/// Lays `job` out with the context's fonts. A section with no line height gets its face's row height rounded up to a
/// whole number of points: egui rounds a row to whole physical pixels, so a fractional height would give rows of
/// different logical heights at different interface scales (14.5 at scale 2, 15 at scale 1), and a wrapped text would
/// change height with the scale.
pub(crate) fn layout(ctx: &Context, job: LayoutJob) -> Arc<Galley> {
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_text_layout(ctx);
    ctx.fonts_mut(|fonts| layout_with(fonts, job))
}

/// [`layout`] over fonts the caller already holds.
pub(crate) fn layout_with(fonts: &mut FontsView<'_>, mut job: LayoutJob) -> Arc<Galley> {
    set_line_heights(fonts, &mut job);
    fonts.layout_job(job)
}

fn set_line_heights(fonts: &mut FontsView<'_>, job: &mut LayoutJob) {
    for section in &mut job.sections {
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
/// row the job allows are not laid out, so the galley's intrinsic size leaves them out.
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
        paragraph.wrap.max_rows = rows_left;
        if !galleys.is_empty() {
            paragraph.first_row_min_height = 0.0;
        }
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
            galley = fonts.layout_job(cut);
        }
        if limited {
            rows_left = rows_left.saturating_sub(galley.rows.len());
        }
        let elided = galley.elided;
        galleys.push(galley);
        if elided || last {
            break;
        }
        start = end + 1;
    }
    let pixels_per_point = galleys.first().map_or(1.0, |galley| galley.pixels_per_point);
    job.text = text;
    job.sections = sections;
    Arc::new(Galley::concat(Arc::new(job), &galleys, pixels_per_point))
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
