//! A multi-line text part in a family, a line spacing and a colour of the caller's own.

use craft_behavior::{PartKey, PlainText, Sense};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Input, MeasureCx, PaintUi, PartsCx, Props as _, Role, Show as _,
};
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{TextKey, TextOptions, TextRun, Wrap};
use craft_ui::style::{DataColor, StyleCx, TypeRole};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Color32, FontFamily, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");

/// A width at which the long value takes several rows.
const WIDTH: f32 = 160.0;

/// Half a point: rects compared across passes may round apart by that much.
const SNAP: f32 = 0.5;

/// What a trial reads of the part.
#[derive(Clone, Copy, Debug, Default)]
struct Read {
    /// The height the component measured its text at, which the part is as tall as.
    measured: f32,
    part: Option<Rect>,
    /// The size of the laid-out text, and its colour.
    text: Vec2,
    ink: Color32,
}

/// The type a trial sets the part's text in.
#[derive(Clone, Default)]
struct Type {
    font: Option<FontRef>,
    line_spacing: Option<f32>,
    data_color: Option<DataColor>,
    disabled: bool,
}

/// A multi-line text part as tall as its text measures.
#[derive(Component)]
struct Paragraph<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
    set: Type,
    read: &'a RefCell<Read>,
}

impl Component for Paragraph<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    const OVERLAYS: bool = false;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: ParagraphStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let value = cx.value().cloned().unwrap_or_default();
        let mut run = TextRun::new(value).role(TypeRole::Body).wrap(Wrap::Wrap);
        if let Some(font) = self.set.font.clone() {
            run = run.font(font);
        }
        if let Some(spacing) = self.set.line_spacing {
            run = run.line_spacing(spacing);
        }
        let measured = cx.layout_at(&run, WIDTH).size().y;
        self.read.borrow_mut().measured = measured;
        Vec2::new(WIDTH, measured)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let options = TextOptions {
            wraps: true,
            font: self.set.font.clone(),
            line_spacing: self.set.line_spacing,
            data_color: self.set.data_color,
            enabled: !self.set.disabled,
            ..TextOptions::default()
        };
        let shown = cx.value().cloned().unwrap_or_default();
        let rect = Rect::from_min_size(cx.content_rect.min, Vec2::new(WIDTH, self.read.borrow().measured));
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &options);
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(outcome) = cx.text(&TextKey::<String>::new(TEXT)) {
            let mut read = self.read.borrow_mut();
            read.part = Some(outcome.rect);
            if let Some(layout) = &outcome.layout {
                read.text = layout.size();
                read.ink = layout.galley.job.sections.first().map_or(Color32::TRANSPARENT, |section| section.format.color);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// The part showing `text` set in `set`, settled, and what it reports.
fn paragraph(text: &str, set: Type) -> (Fixture, Rc<RefCell<Read>>) {
    let (value, read) = (Rc::new(RefCell::new(text.to_owned())), Rc::new(RefCell::new(Read::default())));
    let held = read.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = value.borrow_mut();
        Paragraph { common: Common::new(), value: Bind::bound(&mut *value), set: set.clone(), read: &held }.id_salt("paragraph").show(ui);
    });
    fixture.settle();
    (fixture, read)
}

/// A component sizes its part from a measured run, so the edited text has to take the height the run measured, at a
/// spacing above and below the font's own, for a text of one line and of several. A one-line text at a tight spacing is
/// the case egui's own least row height would push down out of its part.
#[trial]
fn a_spaced_text_is_drawn_at_the_height_it_measures_and_in_its_part() {
    let several = "a paragraph long enough to break into rows\n\nand a last line";
    for text in ["one line", several] {
        let (_plain, own) = paragraph(text, Type::default());
        let own = own.borrow().text.y;
        for spacing in [0.6, 1.5, 2.0] {
            let set = Type { font: Some(FontRef::monospace()), line_spacing: Some(spacing), ..Type::default() };
            let (fixture, read) = paragraph(text, set);
            let read = *read.borrow();
            assert!((read.text.y - read.measured).abs() <= SNAP, "{text:?} at {spacing}: drawn {} tall, measured {}", read.text.y, read.measured);
            let part = read.part.expect("the text part is laid out");
            let painted = fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).expect("the text is painted");
            assert!(
                painted.top() >= part.top() - SNAP && painted.bottom() <= part.bottom() + SNAP,
                "{text:?} at {spacing} lies in its part: {painted:?} in {part:?}"
            );
        }
        let (_loose, loose) = paragraph(text, Type { line_spacing: Some(2.0), ..Type::default() });
        assert!(loose.borrow().text.y > own, "twice the spacing sets a taller text");
        let (_broken, broken) = paragraph(text, Type { line_spacing: Some(f32::NAN), ..Type::default() });
        assert!((broken.borrow().text.y - own).abs() <= SNAP, "a spacing that is no number sets the font's own rows");
    }
}

/// egui draws boxes for a family it has no face for. Such a family falls back to the role's face in the drawn text and in
/// the measured one, and is taken up once the fonts have it.
#[trial]
fn a_family_without_a_face_falls_back_until_the_fonts_have_it() {
    let text = "illicit illicit";
    let (_plain, plain) = paragraph(text, Type::default());
    let plain = *plain.borrow();
    let (mut fixture, read) = paragraph(text, Type { font: Some(FontRef::named("display trial")), ..Type::default() });
    let missing = *read.borrow();
    assert_eq!(missing.text, plain.text, "the missing family is drawn in the role's face");
    assert_eq!(missing.measured, plain.measured, "and measured in it");
    let mut definitions = fixture.ctx().fonts(|fonts| fonts.definitions().clone());
    let mono = definitions.families.get(&FontFamily::Monospace).cloned().expect("a monospace family");
    definitions.families.insert(FontFamily::Name("display trial".into()), mono);
    craft_ui::fonts::load(fixture.ctx(), definitions);
    fixture.frame(Vec::new()).settle();
    assert!(read.borrow().text.x > plain.text.x, "the monospace face sets narrow letters wider: {:?} vs {:?}", read.borrow().text, plain.text);
}

/// A colour of the caller's own is painted as given, and a disabled part shows it is disabled all the same.
#[trial]
fn a_data_color_colors_an_enabled_part_only() {
    let own = Color32::from_rgb(12, 200, 34);
    let ink = |disabled, color: Option<Color32>| {
        let (_fixture, read) = paragraph("ink", Type { data_color: color.map(DataColor::new), disabled, ..Type::default() });
        read.borrow().ink
    };
    assert_eq!(ink(false, Some(own)), own);
    assert_eq!(ink(true, Some(own)), ink(true, None), "a disabled part keeps the disabled colour");
}
