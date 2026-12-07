//! The work areas: the page, the sheet, the slide and its strip, and the task pane. Their content is painted from
//! the theme's colour roles; the grid and the pages have no shared component.

use craft_behavior::IconId;
use craft_theme::Variant;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, Gap, MemoProps, MemoView, Outbox, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Picture, PictureSize, Text};
use craft_ui::form::{Field, FieldGroup, SliderField};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::pickers::Select;
use craft_ui::primitives::{ContentPainterCx, HAlign, PaintShape, StrokeWidth, TextRun};
use craft_ui::style::TypeRole;
use craft_ui::tabs::{DocumentTab, DocumentTabs};
use craft_ui::text::TextField;
use egui::{CornerRadius, Rect, Ui, pos2, vec2};

use super::Kind;

/// How many slides the deck holds.
pub(super) const SLIDES: usize = 4;

/// The sheet's columns and rows, headers apart.
const COLUMNS: usize = 7;
const ROWS: usize = 12;

/// The cell the sheet's formula bar shows, as (column, row).
const ACTIVE: (usize, usize) = (1, 3);

/// The selected range, as inclusive (column, row) corners.
const RANGE: ((usize, usize), (usize, usize)) = ((1, 1), (2, 5));

/// The page and the slide keep their paper's proportions: letter and 16 to 9.
const PAGE_ASPECT: (u16, u16) = (17, 22);
const SLIDE_ASPECT: (u16, u16) = (16, 9);

/// The width of the task pane as a share of the work row is its own content's; the pane's fields stand in a column.
const PANE_TITLE: [&str; 3] = ["Format Paragraph", "Format Cells", "Format Shape"];

fn rect(cx: &ContentPainterCx, rect: Rect, fill: impl FnOnce(&craft_theme::ColorTokens) -> craft_theme::Rgba) {
    cx.with_draw(|draw| draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), draw.role(fill)));
}

fn outline(cx: &ContentPainterCx, rect: Rect, line: impl FnOnce(&craft_theme::ColorTokens) -> craft_theme::Rgba) {
    cx.with_draw(|draw| draw.stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), StrokeWidth::Thin, draw.role(line)));
}

fn text(
    cx: &ContentPainterCx,
    at: Rect,
    words: &str,
    role: TypeRole,
    align: HAlign,
    ink: impl FnOnce(&craft_theme::ColorTokens) -> craft_theme::Rgba,
) {
    cx.with_draw(|draw| {
        draw.text(at, &TextRun::new(words.to_owned()).role(role).align(align).color(draw.role(ink)));
    });
}

/// A band `height` tall at `y` inside `within`.
fn band(within: Rect, y: f32, height: f32) -> Rect {
    Rect::from_min_size(pos2(within.min.x, y), vec2(within.width(), height))
}

/// A painted sample of a paragraph style, as the styles gallery shows it.
pub(super) fn style_sample(cx: &ContentPainterCx, at: Rect, style: usize) {
    rect(cx, at, |c| c.surface.page);
    let role = [TypeRole::Body, TypeRole::Heading, TypeRole::BodyStrong, TypeRole::Title, TypeRole::Body, TypeRole::Caption][style % 6];
    text(cx, at, "AaBb", role, HAlign::Center, |c| c.text.normal);
}

/// The document area for `kind`.
pub(super) fn area(ui: &mut Ui, kind: Kind, slide: usize) {
    Stack::new().fill().gap(Gap::None).show(ui, |ui, _| match kind {
        Kind::Word => {
            Picture::painter("Page", ThumbAspect::new(PAGE_ASPECT.0, PAGE_ASPECT.1), page).extent(PictureSize::Fit).show(ui);
        }
        Kind::Grid => sheet(ui),
        Kind::Deck => {
            Picture::painter("Slide", ThumbAspect::new(SLIDE_ASPECT.0, SLIDE_ASPECT.1), move |cx, at| slide_face(cx, at, slide))
                .extent(PictureSize::Fit)
                .show(ui);
            Text::new("Click to add notes").show(ui);
        }
    });
}

/// The page: a heading, paragraphs as text lines, one selected run and the caret.
fn page(cx: &ContentPainterCx, at: Rect) {
    rect(cx, at, |c| c.surface.canvas);
    let margin = at.width() * 0.1;
    let inner = at.shrink2(vec2(margin, margin));
    let line = inner.height() / 22.0;
    text(cx, band(inner, inner.min.y, line * 2.0), "Quarterly report", TypeRole::Title, HAlign::Start, |c| c.text.normal);
    let words = [
        "Revenue grew in every region this quarter, led by",
        "subscriptions and the new studio plans.",
        "",
        "Highlights",
        "- Churn fell to its lowest level in two years.",
        "- Support response time halved.",
        "- Three launches shipped on schedule.",
    ];
    for (at_line, words) in words.iter().enumerate() {
        let y = inner.min.y + line * (3.0 + at_line as f32);
        let role = if *words == "Highlights" { TypeRole::BodyStrong } else { TypeRole::Body };
        text(cx, band(inner, y, line), words, role, HAlign::Start, |c| c.text.normal);
    }
    // The selected run over the first line's last words, and the caret after the second line.
    let first = band(inner, inner.min.y + line * 3.0, line);
    rect(cx, Rect::from_min_size(pos2(first.min.x + first.width() * 0.6, first.min.y), vec2(first.width() * 0.3, line)), |c| c.state.text_selection);
    let caret = band(inner, inner.min.y + line * 4.0, line);
    rect(cx, Rect::from_min_size(pos2(caret.min.x + caret.width() * 0.62, caret.min.y), vec2(line * 0.08, line)), |c| c.overlay.cursor);
}

/// The sheet: formula bar, grid and sheet tabs.
fn sheet(ui: &mut Ui) {
    Row::new().fill_width().show(ui, |ui, _| {
        TextField::new("Name box", Bind::bound(&mut String::from("B4"))).show(ui);
        Text::new("fx").show(ui);
        TextField::new("Formula", Bind::bound(&mut String::from("=SUM(B2:B4)"))).show(ui);
    });
    Picture::painter("Sheet", ThumbAspect::new(2, 1), grid).extent(PictureSize::Fill).show(ui);
    let sheets = [
        DocumentTab::new(0_usize, "Sheet1").closable(false),
        DocumentTab::new(1, "Sheet2").closable(false),
        DocumentTab::new(2, "+").closable(false),
    ];
    let _ = DocumentTabs::new("Sheets", &sheets).selected(0).show(ui);
}

/// The grid: headers, lines, values, the selected range and the active cell.
fn grid(cx: &ContentPainterCx, at: Rect) {
    rect(cx, at, |c| c.surface.page);
    let cell = vec2(at.width() / (COLUMNS + 1) as f32, at.height() / (ROWS + 1) as f32);
    let cell_at = |column: usize, row: usize| Rect::from_min_size(at.min + vec2(cell.x * column as f32, cell.y * row as f32), cell);
    for column in 0..=COLUMNS {
        for row in 0..=ROWS {
            let area = cell_at(column, row);
            let header = column == 0 || row == 0;
            if header {
                rect(cx, area, |c| c.surface.chrome);
            }
            outline(cx, area, |c| c.line.divider);
            let words = match (column, row) {
                (0, 0) => String::new(),
                (0, row) => row.to_string(),
                (column, 0) => ((b'A' + column as u8 - 1) as char).to_string(),
                (1, 1) => "Item".to_owned(),
                (2, 1) => "Cost".to_owned(),
                (1, row) if row <= 5 => ["Hosting", "Support", "Design", "Tools"][row - 2].to_owned(),
                (2, row) if row <= 5 => ["1,200", "840", "660", "480"][row - 2].to_owned(),
                _ => String::new(),
            };
            let (align, ink): (_, fn(&craft_theme::ColorTokens) -> craft_theme::Rgba) = if header {
                (HAlign::Center, |c| c.text.muted)
            } else if column == 2 {
                (HAlign::End, |c| c.text.normal)
            } else {
                (HAlign::Start, |c| c.text.normal)
            };
            text(cx, area.shrink2(vec2(cell.x * 0.08, 0.0)), &words, TypeRole::Body, align, ink);
        }
    }
    let range = Rect::from_two_pos(cell_at(RANGE.0.0, RANGE.0.1).min, cell_at(RANGE.1.0, RANGE.1.1).max);
    rect(cx, range, |c| c.state.selected);
    outline(cx, range, |c| c.accent.border);
    outline(cx, cell_at(ACTIVE.0, ACTIVE.1).shrink(1.0), |c| c.accent.solid);
}

/// A slide: a title bar band, bullet lines and an accent shape.
fn slide_face(cx: &ContentPainterCx, at: Rect, which: usize) {
    rect(cx, at, |c| c.surface.page);
    outline(cx, at, |c| c.line.border);
    let pad = at.width() * 0.08;
    let inner = at.shrink2(vec2(pad, pad));
    let title = band(inner, inner.min.y, inner.height() * 0.25);
    let heads = ["Pitch", "Problem", "Solution", "Next steps"];
    text(cx, title, heads[which % heads.len()], TypeRole::Title, HAlign::Start, |c| c.text.normal);
    let line = inner.height() * 0.12;
    for at_line in 0..3 {
        let y = inner.min.y + inner.height() * 0.32 + line * at_line as f32;
        text(cx, band(inner, y, line), "A point worth making", TypeRole::Body, HAlign::Start, |c| c.text.muted);
    }
    let shape = Rect::from_min_size(
        pos2(inner.max.x - inner.width() * 0.25, inner.max.y - inner.height() * 0.3),
        vec2(inner.width() * 0.25, inner.height() * 0.3),
    );
    rect(cx, shape, |c| c.accent.solid);
}

/// The slide strip: one thumbnail per slide, the shown one in the primary look. Each thumbnail is its own view, so a
/// pointer over one runs that one alone.
pub(super) fn slide_strip(ui: &mut Ui, shown: usize, picked: &mut Outbox<'_, usize>) {
    let mut sent = Vec::new();
    Stack::new().sizing(Sizing::FillHeight).gap(Gap::Tight).show(ui, |ui, _| {
        for which in 0..SLIDES {
            let props = SlideThumb { which, shown: which == shown, picked: Outbox::new(&mut sent) };
            let _ = MemoView::new(("ribbon-scene.slide", which), props, slide_thumb).show(ui);
        }
    });
    for which in sent {
        picked.send(which);
    }
}

/// One thumbnail of the slide strip.
#[derive(MemoProps)]
struct SlideThumb<'a> {
    which: usize,
    shown: bool,
    picked: Outbox<'a, usize>,
}

fn slide_thumb(props: &mut SlideThumb<'_>, ui: &mut Ui) {
    let which = props.which;
    let thumb =
        Picture::painter(format!("Slide {}", which + 1), ThumbAspect::new(SLIDE_ASPECT.0, SLIDE_ASPECT.1), move |cx, at| slide_face(cx, at, which));
    let variant = if props.shown { Variant::PRIMARY } else { Variant::GHOST };
    let button =
        Button::new(format!("Slide {}", which + 1)).picture(ThumbAspect::new(SLIDE_ASPECT.0, SLIDE_ASPECT.1), thumb).variant(variant).show(ui);
    if button.clicks > 0 {
        props.picked.send(which);
    }
}

/// The task pane at the end edge.
pub(super) fn task_pane(ui: &mut Ui, kind: Kind) {
    let title = PANE_TITLE[kind as usize];
    let choices = [Entry::new(0_u8, "Single"), Entry::new(1, "1.5 lines"), Entry::new(2, "Double")];
    Stack::new().sizing(Sizing::FillHeight).show(ui, |ui, _| {
        Row::new().fill_width().show(ui, |ui, _| {
            Text::new(title).role(TypeRole::BodyStrong).show(ui);
            IconButton::new(IconId::new("close")).label("Close pane").show(ui);
        });
        FieldGroup::new("Spacing").show(ui, |ui, _| {
            Field::new("Line spacing").show(ui, |ui, _| Select::new("Line spacing", Bind::given(0_u8), &choices).show(ui));
            Field::new("Before").show(ui, |ui, _| SliderField::new("Before", Bind::given(6.0), 0.0..=48.0).show(ui));
            Checkbox::new(Bind::given(true)).label("Keep with next").show(ui);
            Checkbox::new(Bind::given(false)).label("Keep lines together").show(ui);
        });
    });
}
