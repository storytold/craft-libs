//! `CaptionInk`: a field's caption in the muted ink by default and in the faint ink under `CaptionInk::Faint`, so a
//! readout's captions stand back from its values (FilmCraft's Info panel). A theme whose quieter ink is too translucent
//! to read keeps the stronger one, for a caption and for the text after a check box (`AfterInk`).

use craft_theme::{ColorToken, Contrast, Mode, Rgba, ThemeDef, ThemeId, builtins};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{AfterInk, Bind, CaptionInk, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::runtime::env::{Env, RootEnv, with_env};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The theme's `text.normal`, `text.muted` and `text.faint`.
type Inks = [Color32; 3];

/// A fixture showing `show`, and the text inks of the theme it was last shown in.
fn inked(show: fn(&mut Ui)) -> (Fixture, Rc<Cell<Inks>>) {
    let inks = Rc::new(Cell::new([Color32::TRANSPARENT; 3]));
    let held = inks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.tokens().color.text;
        let color = |Rgba([r, g, b, a]): Rgba| Color32::from_rgba_unmultiplied(r, g, b, a);
        held.set([text.normal, text.muted, text.faint].map(color));
        show(ui);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    (fixture, inks)
}

/// The colors the text that starts with `name` is painted in.
fn tints(fixture: &mut Fixture, name: &str) -> Vec<Color32> {
    let rect = fixture
        .texts()
        .iter()
        .find(|painted| painted.text.starts_with(name))
        .map(|painted| painted.rect)
        .unwrap_or_else(|| panic!("{name} is painted"));
    let mut tints: Vec<Color32> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) if rect.contains(text.visual_bounding_rect().center()) => {
                Some(text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter().map(|vertex| vertex.color)).collect::<Vec<_>>())
            }
            _ => None,
        })
        .flatten()
        .filter(|color| color.a() > 0)
        .collect();
    tints.sort_by_key(|color| color.to_array());
    tints.dedup();
    tints
}

/// A plain field and one with a faint caption.
fn captions(ui: &mut Ui) {
    Field::new("Speed").id_salt("plain").value("12 fps").show(ui, |ui, _| {
        Text::new("12 fps").show(ui);
    });
    with_env(
        ui,
        |overrides| {
            overrides.values.set(CaptionInk::Faint);
        },
        |ui| {
            Field::new("Codec").id_salt("faint").value("H.264").show(ui, |ui, _| {
                Text::new("H.264").show(ui);
            });
        },
    );
}

/// A check box whose text asks for the muted ink.
fn muted_check_box(ui: &mut Ui) {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(AfterInk::Muted);
        },
        |ui| {
            Checkbox::new(Bind::given(false)).label("Snap").show(ui);
        },
    );
}

/// Graphite with `token` pinned to white at `alpha` in dark mode.
fn white_ink(token: ColorToken, alpha: u8) -> RootEnv {
    let mut theme: ThemeDef = builtins().iter().find(|theme| theme.id.as_str() == "craft.graphite").expect("a built-in theme").clone();
    theme.id = ThemeId::parse("test.translucent-ink").expect("a theme id");
    theme.pins.dark.colors.insert(token, Rgba::WHITE.with_alpha(alpha));
    RootEnv::new().library_theme(Arc::new(theme))
}

#[trial]
fn a_faint_caption_paints_in_the_faint_ink_and_a_plain_one_in_the_muted() {
    let (mut fixture, inks) = inked(captions);
    fixture.settle();
    let [_, muted, faint] = inks.get();
    assert_ne!(muted, faint, "the fixture's theme tells the faint ink from the muted one");
    assert_eq!(tints(&mut fixture, "Speed"), [muted], "a caption rests in text.muted");
    assert_eq!(tints(&mut fixture, "Codec"), [faint], "a faint caption paints in text.faint");
}

/// White at a quarter of its strength is too faint to read on a dark panel, where opaque white reads: the caption keeps
/// `text.muted`. At most of its strength it reads, and the caption takes it.
#[trial]
fn a_caption_takes_a_translucent_faint_ink_only_where_it_reads() {
    for (alpha, reads) in [(0x40, false), (0xe0, true)] {
        let (mut fixture, inks) = inked(captions);
        fixture.root(white_ink(ColorToken::TextFaint, alpha)).theme(Mode::Dark, Contrast::Standard).settle();
        let [_, muted, faint] = inks.get();
        assert_eq!(faint.a(), alpha, "the theme keeps its pinned faint ink");
        let expected = if reads { faint } else { muted };
        assert_eq!(tints(&mut fixture, "Codec"), [expected], "the caption under a faint ink of alpha {alpha:#x}");
    }
}

/// The text after a check box keeps `text.normal` where the muted ink is too translucent to read.
#[trial]
fn the_text_after_a_check_box_takes_a_translucent_muted_ink_only_where_it_reads() {
    for (alpha, reads) in [(0x40, false), (0xe0, true)] {
        let (mut fixture, inks) = inked(muted_check_box);
        fixture.root(white_ink(ColorToken::TextMuted, alpha)).theme(Mode::Dark, Contrast::Standard).settle();
        let [normal, muted, _] = inks.get();
        assert_eq!(muted.a(), alpha, "the theme keeps its pinned muted ink");
        let expected = if reads { muted } else { normal };
        assert_eq!(tints(&mut fixture, "Snap"), [expected], "the text after the box under a muted ink of alpha {alpha:#x}");
    }
}
