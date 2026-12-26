//! A run's own direction comes from its first strong letter: right-to-left text cut in a left-to-right paragraph keeps
//! its letters right to left and its ellipsis at its own end, and a left-to-right run holding a right-to-left phrase
//! stays left to right.

use craft_ui::contract::{Common, Component, Cx, PaintUi, Role, Show as _};
use craft_ui::fonts::{FontRef, I18nScripts, SystemFonts, UiFonts, deflated_default_definitions};
use craft_ui::primitives::{TextRun, Wrap};
use craft_ui::runtime::env::Direction;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Rect, Response, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The framework's Arabic test face, for the Arabic phrases below.
const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");

/// A rect too narrow for either text, so both are cut.
const AT: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(110.0, 40.0) };

/// Each painted glyph: its character and its screen left, control characters left out.
type Glyphs = Rc<RefCell<Vec<(char, f32)>>>;

/// Paints `text` cut at its end in its rect and records the glyphs it painted.
#[derive(craft_ui::contract::Component)]
struct Cut {
    #[common]
    common: Common,
    text: &'static str,
    glyphs: Glyphs,
}

impl Component for Cut {
    const ROLE: Role = Role::LABEL;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CutStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let layout = ui.draw().text(cx.rect, &TextRun::new(self.text).wrap(Wrap::Elide));
        let mut glyphs = self.glyphs.borrow_mut();
        glyphs.clear();
        for placed in &layout.galley.rows {
            glyphs.extend(placed.row.glyphs.iter().filter(|glyph| !glyph.chr.is_control()).map(|glyph| (glyph.chr, placed.pos.x + glyph.pos.x)));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The glyphs `text` paints, cut in `AT`, in a left-to-right window set in the interface face and the Arabic test face.
fn painted(text: &'static str) -> Vec<(char, f32)> {
    let glyphs = Glyphs::default();
    let shown = Rc::clone(&glyphs);
    let mut fixture = Fixture::new(move |ui| {
        Cut { common: Common::new(), text, glyphs: Rc::clone(&shown) }.show_at(ui, AT);
    });
    let egui_face = |name: &str| (**deflated_default_definitions().font_data.get(name).expect("an egui default face")).clone();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("arabic", egui::FontData::from_static(ARABIC), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .install(fixture.ctx());
    fixture.direction(Direction::Ltr).room(Vec2::new(400.0, 100.0));
    fixture.settle();
    glyphs.take()
}

/// Whether `chr` is a letter of the Arabic block.
fn is_arabic(chr: char) -> bool {
    ('\u{0600}'..='\u{06FF}').contains(&chr)
}

/// The screen left of the first glyph `chr`.
fn left_of(glyphs: &[(char, f32)], chr: char) -> f32 {
    glyphs.iter().find(|(c, _)| *c == chr).map(|(_, x)| *x).unwrap_or_else(|| panic!("{chr:?} is painted: {glyphs:?}"))
}

/// Guards against a run that took its direction from the paragraph alone: right-to-left text cut in a left-to-right
/// window would put its ellipsis on the right, after its first word, and lose its own reading order.
#[trial]
fn a_paragraph_takes_its_direction_from_its_first_strong_letter() {
    // The first strong letter is Arabic: the run reads right to left, its first letter rightmost, and its cut end, the
    // ellipsis, is at its left.
    let rtl = painted("كلمة أخرى في سطر طويل جدا لا يتسع");
    let arabic: Vec<f32> = rtl.iter().filter(|(chr, _)| is_arabic(*chr)).map(|(_, x)| *x).collect();
    assert!(arabic.len() > 1, "some Arabic letters are kept: {rtl:?}");
    let first = left_of(&rtl, 'ك');
    assert!(arabic.iter().all(|x| *x <= first), "the first letter reads at the right: {rtl:?}");
    let ellipsis = left_of(&rtl, '…');
    assert!(arabic.iter().all(|x| ellipsis < *x), "the ellipsis ends the text at its left: {rtl:?}");

    // The first strong letter is Latin: an Arabic phrase inside does not turn the run, which starts at the left and is
    // cut at its right.
    let ltr = painted("Lesson كلمة أخرى and the rest of a long line");
    let start = left_of(&ltr, 'L');
    assert!(ltr.iter().all(|(_, x)| start <= *x), "the run starts with its first word at the left: {ltr:?}");
    let ellipsis = left_of(&ltr, '…');
    assert!(ltr.iter().filter(|(chr, _)| *chr != '…').all(|(_, x)| *x < ellipsis), "the ellipsis ends the run at its right: {ltr:?}");
}
