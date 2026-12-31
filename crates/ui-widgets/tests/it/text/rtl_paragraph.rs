//! Right-to-left paragraphs: a line that starts with a Latin word keeps the paragraph's direction, and wrapped lines
//! share the right edge, where right-to-left reading starts, with their first letters whole.

use craft_ui::buttons::Link;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::display::{Elide, Text};
use craft_ui::fonts::{FontRef, I18nScripts, SystemFonts, UiFonts, deflated_default_definitions};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::primitives::{DocRun, Span};
use craft_ui::runtime::env::Direction;
use craft_ui::style::{DataColor, TypeRole};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::emath::TSTransform;
use egui::{Color32, Pos2, Rangef, Rect, Ui, UiBuilder, Vec2, pos2};

/// An Arabic label that starts with an alef, a letter as narrow as the pixels a row can be drawn past its width.
const LABEL: &str = "التقسيمات الفرعية";
/// A Latin caption that an interface without its translation shows, wrapped, in a right-to-left paragraph.
const CAPTION: &str = "A new size applies to every open document and to new ones.";
/// A difference between two pixel edges too small to show.
const PIXEL_SLACK: f32 = 0.2;

/// The framework's Arabic test face, for the Arabic script these paragraphs are written in.
const ARABIC: &[u8] = include_bytes!("../../../../ui-contract/tests/fonts/NotoSansArabic-test.ttf");

/// A right-to-left fixture showing `text` as a `Text` in a column `width` wide, set in the interface face and the
/// Arabic test face.
fn paragraph(text: &'static str, width: f32) -> Fixture {
    let mut fixture = right_to_left(move |ui| {
        let _ = Text::new(text).show(ui);
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    fixture
}

/// A right-to-left fixture showing `content`, set in the interface face and the Arabic test face.
fn right_to_left(content: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(content);
    let egui_face = |name: &str| (**deflated_default_definitions().font_data.get(name).expect("an egui default face")).clone();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("arabic", egui::FontData::from_static(ARABIC), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .install(fixture.ctx());
    fixture.direction(Direction::Rtl);
    fixture
}

/// Each painted row of a text: its text, the pixels its glyphs cover from left to right, and the pixels its clip shows,
/// whose edges the renderers round to the nearest pixel.
fn painted_pixels(fixture: &mut Fixture) -> Vec<(String, Rangef, Rangef)> {
    let scale = fixture.ctx().pixels_per_point();
    let mut rows = Vec::new();
    for (clip, shape) in fixture.frame_clipped_shapes() {
        let egui::Shape::Text(shown) = shape else { continue };
        for placed in &shown.galley.rows {
            let bounds = placed.visuals.mesh_bounds;
            if !bounds.is_finite() {
                continue;
            }
            let left = (shown.pos.x * scale).round() + placed.pos.x * scale;
            let glyphs = Rangef::new(left + bounds.left() * scale, left + bounds.right() * scale);
            rows.push((placed.text(), glyphs, Rangef::new((clip.left() * scale).round(), (clip.right() * scale).round())));
        }
    }
    rows
}

/// A painted row: its top, its text in reading order, and each glyph's character, screen left and advance.
type PaintedRow = (f32, String, Vec<(char, f32, f32)>);

/// Each painted row of the text shape whose text holds `part`: its top, its text in reading order, and each glyph's
/// character, screen left and advance.
fn painted_rows(fixture: &mut Fixture, part: &str) -> Vec<PaintedRow> {
    let shapes = fixture.frame_shapes();
    let shown = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(shown) if shown.galley.text().contains(part) => Some(shown.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a text holding {part:?} paints"));
    shown
        .galley
        .rows
        .iter()
        .map(|placed| {
            let left = shown.pos.x + placed.pos.x;
            let glyphs: Vec<(char, f32, f32)> = placed.row.glyphs.iter().map(|glyph| (glyph.chr, left + glyph.pos.x, glyph.advance_width)).collect();
            (shown.pos.y + placed.pos.y, glyphs.iter().map(|(chr, ..)| *chr).collect(), glyphs)
        })
        .collect()
}

/// The first letter of a painted row lies inside its clip, at the right for Arabic and at the left for Latin, and so
/// does the row's other end when the clip has the pixels for both. The clip shows a part of a pixel at one of its edges
/// at some places only, so that pixel does not count.
fn assert_first_letter_whole((text, glyphs, clip): &(String, Rangef, Rangef), scale: f32) {
    let (fits, arabic) = (glyphs.span() <= clip.span() - 1.0 + PIXEL_SLACK, text.chars().any(is_arabic));
    if fits || arabic {
        assert!(glyphs.max <= clip.max + PIXEL_SLACK, "{text:?} is cut at the right at {scale}: {glyphs:?} in {clip:?}");
    }
    if fits || !arabic {
        assert!(glyphs.min >= clip.min - PIXEL_SLACK, "{text:?} is cut at the left at {scale}: {glyphs:?} in {clip:?}");
    }
}

/// Whether `chr` is a letter of the Arabic block, which Arabic and Persian are written in.
fn is_arabic(chr: char) -> bool {
    ('\u{0600}'..='\u{06FF}').contains(&chr)
}

/// A line of a right-to-left paragraph that starts with a Latin word keeps the paragraph's direction: the word reads
/// first, at the right, not at the left as a line of its own direction would put it.
#[trial]
fn a_right_to_left_paragraph_starting_with_latin_keeps_its_base() {
    let mut fixture = paragraph("این نظر\nPDF درباره فایل است", 300.0);
    let rows = painted_rows(&mut fixture, "PDF");
    let (_, text, glyphs) = rows.iter().find(|(_, text, _)| text.contains("PDF")).expect("a line holds PDF");
    assert!(text.starts_with("PDF"), "the line starts with the Latin word: {text:?}");
    let p = glyphs.iter().find(|(chr, ..)| *chr == 'P').map(|(_, x, _)| *x).expect("a Latin P");
    let arabic: Vec<f32> = glyphs.iter().filter(|(chr, ..)| is_arabic(*chr)).map(|(_, x, _)| *x).collect();
    assert!(!arabic.is_empty(), "the line has Arabic letters: {text:?}");
    assert!(arabic.iter().all(|x| p > *x), "the line stays right to left, the P right of the Arabic letters: {glyphs:?}");
}

/// On a zoomed layer a link in a wrapped right-to-left sentence takes the press where its words are painted, up to both
/// ends of each of its rows. Regression: the rows kept the places of the layout without the zoom for the press.
#[trial]
fn a_link_in_a_zoomed_right_to_left_sentence_takes_the_press_where_it_is_painted() {
    const WORDS: &str = "الفرعية التقسيمات الفرعية التقسيمات";
    for (zoom, width) in [1.3, 1.5, 2.5].into_iter().flat_map(|zoom| [90.0, 120.0, 150.0].map(|width| (zoom, width))) {
        let case = format!("zoom {zoom}, {width} points wide");
        let mut fixture = right_to_left(move |ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(zoom));
            let room = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0));
            let mut zoomed = ui.new_child(UiBuilder::new().id_salt("zoomed").max_rect(room));
            zoomed.set_clip_rect(room);
            let _ = Link::new(WORDS).in_sentence(format!("{LABEL} "), format!(" {LABEL}")).url("https://example.com").show(&mut zoomed);
        });
        fixture.window(Vec2::new(600.0, 600.0)).settle();
        let from = LABEL.chars().count() + 1;
        let link = from..from + WORDS.chars().count();
        let mut at = 0;
        let mut painted = Vec::new();
        for (_, _, glyphs) in painted_rows(&mut fixture, WORDS) {
            let of_link = glyphs.iter().zip(at..).filter(|(_, at)| link.contains(at));
            let ends = of_link.fold(Rangef::NOTHING, |ends, ((_, x, advance), _)| Rangef::new(ends.min.min(*x), ends.max.max(x + advance)));
            if ends.span() > 0.0 {
                painted.push(ends);
            }
            at += glyphs.len();
        }
        assert!(painted.len() > 1, "{case}: the link wraps");
        // The nodes have their bounds in the points of the zoomed layer.
        let tree = fixture.tree();
        let mut taken: Vec<Rect> = tree.with_role(Role::LINK).into_iter().map(|row| tree.bounds_of(row).expect("the row's bounds") * zoom).collect();
        taken.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert_eq!(taken.len(), painted.len(), "{case}: one part a row");
        for (row, ends) in taken.iter().zip(&painted) {
            let off = (row.min.x - ends.min).abs().max((row.max.x - ends.max).abs());
            assert!(off < 0.02, "{case}: the part {row:?} covers the painted words {ends:?}");
            for x in [ends.min + 0.1, ends.max - 0.1] {
                let opened = fixture.opened().len();
                fixture.click_at(pos2(x, row.center().y));
                assert_eq!(fixture.opened().len(), opened + 1, "{case}: a press at {x} of {ends:?} opens the link");
            }
        }
    }
}

/// A right-to-left paragraph wraps against the right edge of its column: its lines end on one right edge inside the
/// column, and the first words read on the top line.
#[trial]
fn wrapped_right_to_left_lines_align_to_the_right_edge() {
    const WIDTH: f32 = 120.0;
    let persian = "این یک نظر طولانی به زبان فارسی است که باید در چند خط شکسته شود";
    let mut fixture = paragraph(persian, WIDTH);
    let rows = painted_rows(&mut fixture, "این");
    assert!(rows.len() > 1, "the paragraph wraps: {rows:?}");
    // Where each line's ink spans: a space at a line's end takes no room at the edge.
    let spans: Vec<(f32, f32)> = rows
        .iter()
        .map(|(_, _, glyphs)| {
            let ink = glyphs.iter().filter(|(chr, ..)| !chr.is_whitespace());
            ink.fold((f32::INFINITY, f32::NEG_INFINITY), |(left, right), (_, x, advance)| (left.min(*x), right.max(x + advance)))
        })
        .collect();
    let right = spans.iter().map(|(_, right)| *right).fold(f32::NEG_INFINITY, f32::max);
    // Glyphs are placed on whole device pixels and their advances are not, so line ends differ by under a pixel.
    let pixel = 1.0 / fixture.ctx().pixels_per_point();
    for ((left, end), (_, text, _)) in spans.iter().zip(&rows) {
        assert!((end - right).abs() <= pixel, "{text:?} ends at the right edge {right}: {end}");
        assert!(*left >= -0.5, "{text:?} stays inside the column: {left}");
    }
    assert!(right <= WIDTH + 0.5, "the lines stay inside the column: {right}");
    let top = rows.iter().min_by(|a, b| a.0.total_cmp(&b.0)).expect("a line");
    assert!(top.1.starts_with("این"), "the first words read on the top line: {:?}", top.1);
}

/// A label, a caption and styled document text that reach the right edge of their column show their first letters whole,
/// at any fraction of a pixel the column ends on and at every scale.
#[trial]
fn the_first_letter_at_the_right_edge_is_whole() {
    for scale in [1.0, 1.5, 2.0] {
        let mut fixture = right_to_left(|ui| {
            FieldGroup::new("Grid").show(ui, |ui, _| {
                Field::new(LABEL).show(ui, |ui, _| NumberField::new(LABEL, Bind::given(Some(8.0))).show(ui));
                Text::new(CAPTION).role(TypeRole::Caption).show(ui);
                let run = DocRun::new(CAPTION, FontRef::proportional(), 11.0, DataColor::new(Color32::GRAY));
                Text::spans(&[run]).show(ui);
            });
        });
        fixture.pixels_per_point(scale);
        for step in 0..8_u8 {
            let width = 230.0 + 1.3 * f32::from(step);
            fixture.room(Vec2::new(width, 300.0)).settle();
            let rows = painted_pixels(&mut fixture);
            assert!(rows.iter().any(|(text, ..)| text == LABEL), "the label shows whole: {rows:?}");
            assert!(rows.iter().filter(|(text, ..)| CAPTION.contains(text.as_str())).count() >= 4, "both captions wrap: {rows:?}");
            for row in &rows {
                assert_first_letter_whole(row, scale);
            }
        }
    }
}

/// A line that is only as wide as its text, cut with an ellipsis or not, shows its first letter whole too.
#[trial]
fn the_first_letter_of_a_line_as_wide_as_its_text_is_whole() {
    for scale in [1.0, 1.5, 2.0] {
        for text in [LABEL, "PDF درباره فایل است", CAPTION, "new ones.", "1,234.50"] {
            let mut fixture = right_to_left(move |ui| {
                Text::new(text).elide(Elide::End).show(ui);
            });
            fixture.pixels_per_point(scale);
            for width in [90.3, 101.6, 600.3] {
                fixture.room(Vec2::new(width, 100.0)).settle();
                let rows = painted_pixels(&mut fixture);
                let [row] = rows.as_slice() else { panic!("{text:?} is one line: {rows:?}") };
                assert_first_letter_whole(row, scale);
            }
        }
    }
}

/// A highlight reaches past the letters it covers, and turning it on leaves the letters in place.
#[trial]
fn a_highlight_does_not_move_the_text() {
    let place = |highlight: bool| {
        let mut fixture = right_to_left(move |ui| {
            let label = Span::new(LABEL);
            Text::styled(vec![if highlight { label.highlight() } else { label }]).show(ui);
        });
        fixture.pixels_per_point(2.0).room(Vec2::new(300.0, 100.0)).settle();
        let mut starts = Vec::new();
        for (_, shape) in fixture.frame_clipped_shapes() {
            if let egui::Shape::Text(shown) = shape {
                starts.extend(shown.galley.rows.iter().map(|placed| shown.pos.x + placed.pos.x));
            }
        }
        assert_eq!(starts.len(), 1, "one line");
        starts
    };
    assert_eq!(place(true), place(false));
}

/// A clip that cuts the text does not move it, so slices of one text painted under several clips line up.
#[trial]
fn a_clip_does_not_move_the_text() {
    let place = |cut: f32| {
        let mut fixture = right_to_left(move |ui| {
            let clip = Rect::from_min_max(ui.min_rect().min, pos2(cut, 1000.0));
            ui.set_clip_rect(clip);
            Text::new(LABEL).show(ui);
        });
        fixture.room(Vec2::new(300.0, 100.0)).settle();
        let rows = painted_pixels(&mut fixture);
        let [(_, glyphs, clip)] = rows.as_slice() else { panic!("one line: {rows:?}") };
        (*glyphs, *clip)
    };
    let (whole, _) = place(1000.0);
    let (cut, clip) = place(whole.max - 20.0);
    assert!(clip.max < whole.max, "the clip cuts the text: {clip:?} in {whole:?}");
    assert_eq!(cut, whole, "the text stays in place under the clip");
}
