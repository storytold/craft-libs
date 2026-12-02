//! A select's width (the field width by default, its widest entry when it is sized to its content) and the type role
//! its look sets on the face.

use craft_theme::TypeRole;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, Sizing};
use craft_ui::pickers::{Select, SelectFace, SelectLook};
use craft_ui::testing::{Fixture, trial};
use std::cell::Cell;
use std::rc::Rc;

/// A select sized to its content is narrower than the field width a select takes by default, and still shows its
/// widest entry whole.
#[trial]
fn a_content_sized_select_fits_its_widest_entry() {
    let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 2]));
    let seen = rects.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "One"), Entry::new(1u8, "Twelve")];
        let plain = Select::new("Plain", Bind::given(1u8), &entries).show(ui).response.rect;
        let fitted = Select::new("Fitted", Bind::given(1u8), &entries).sizing(Sizing::Content).show(ui).response.rect;
        seen.set([plain, fitted]);
    });
    fixture.settle();
    let [plain, fitted] = rects.get();
    assert!(fitted.width() < plain.width(), "the content-sized select is narrower than the default one: {fitted:?} {plain:?}");
    let shown = fixture.texts().iter().find(|run| run.text == "Twelve" && fitted.contains_rect(run.rect)).map(|run| run.elided);
    assert_eq!(shown, Some(false), "the content-sized select shows its widest entry whole inside its box");
}

#[trial]
fn a_content_sized_select_ignores_a_placeholder_replaced_by_an_unlisted_label() {
    let widths = Rc::new(Cell::new([0.0; 2]));
    let seen = widths.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "Uniform")];
        let a = Select::new("First", Bind::given(2u8), &entries).unlisted_label("Custom").sizing(Sizing::Content).show(ui).response.rect;
        let b = Select::new("Second", Bind::given(2u8), &entries)
            .unlisted_label("Custom")
            .placeholder("An unusually long placeholder which no current state can display")
            .sizing(Sizing::Content)
            .show(ui)
            .response
            .rect;
        seen.set([a.width(), b.width()]);
    });
    fixture.settle();
    let [without, with] = widths.get();
    assert!((without - with).abs() < 0.5, "the unseen placeholder does not change the field width: {without} vs {with}");
}

/// The width of a quiet select showing entry `held` of a short and a long entry.
fn quiet_width(held: u8) -> f32 {
    let width = Rc::new(Cell::new(0.0));
    let seen = width.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Essentials"), Entry::new(1u8, "Print production and prepress")];
        seen.set(Select::new("Workspace", Bind::given(held), &entries).look(SelectLook::Quiet).show(ui).response.rect.width());
    });
    fixture.settle();
    width.get()
}

/// A quiet select is as wide as the entry it shows, not its widest one: it widens with a longer pick.
#[trial]
fn a_quiet_select_fits_the_entry_it_shows() {
    let (short, long) = (quiet_width(0), quiet_width(1));
    assert!(short > 0.0 && short < long, "the quiet select is narrower showing the short entry: {short} against {long}");
}

/// The type role of the picked text (the face style's first text look) in each face style a select in `look`
/// resolved.
fn face_roles(look: SelectLook) -> Vec<TypeRole> {
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Essentials"), Entry::new(1u8, "Painting")];
        let _ = Select::new("Workspace", Bind::given(0u8), &entries).look(look).show(ui);
    });
    fixture.settle();
    fixture
        .styles_of(std::any::type_name::<SelectFace<'static>>())
        .iter()
        .filter_map(|style| style.looks.texts.first().map(|text| text.role))
        .collect()
}

/// A caption select lays out its face's text in the caption role, where a quiet one keeps the body role.
#[trial]
fn a_caption_select_sets_its_face_in_the_caption_role() {
    let (caption, quiet) = (face_roles(SelectLook::Caption), face_roles(SelectLook::Quiet));
    assert!(
        !caption.is_empty() && caption.iter().all(|role| *role == TypeRole::Caption),
        "the caption select's face takes the caption role: {caption:?}"
    );
    assert!(!quiet.is_empty() && quiet.iter().all(|role| *role == TypeRole::Body), "the quiet select's face keeps the body role: {quiet:?}");
}

/// A filled select (`SelectLook::Filled`, VectorCraft's status bar) paints its closed box in `surface.control`, which
/// a field does not, and keeps a field's width whichever entry it shows.
#[trial]
fn a_filled_select_lies_on_the_control_surface_at_a_fields_width() {
    let shown = |look: SelectLook, held: u8| {
        let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
        let seen = rect.clone();
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0u8, "Essentials"), Entry::new(1u8, "Print production and prepress")];
            seen.set(Select::new("Workspace", Bind::given(held), &entries).look(look).show(ui).response.rect);
        });
        fixture.settle();
        let control = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.color.surface.control).0;
        let control = egui::Color32::from_rgba_unmultiplied(control[0], control[1], control[2], control[3]);
        let box_rect = rect.get();
        let filled = fixture.frame_shapes().iter().any(|shape| {
            matches!(shape, egui::Shape::Rect(fill) if fill.fill == control && fill.rect.expand(0.5).contains_rect(box_rect) && box_rect.expand(0.5).contains_rect(fill.rect))
        });
        (box_rect.width(), filled)
    };
    let ((short, filled), (long, _)) = (shown(SelectLook::Filled, 0), shown(SelectLook::Filled, 1));
    assert!(filled, "the filled select's box is surface.control");
    assert!((short - long).abs() <= 0.5, "the filled select keeps its width: {short} against {long}");
    let (_, field) = shown(SelectLook::Field, 0);
    assert!(!field, "a field's box is not surface.control");
}

/// A mark select (`SelectLook::Mark`, a header's workspace switcher) reads as a label: its caption text with the mark
/// right after it, so it keeps no least width and is narrower than a caption select over a short name.
#[trial]
fn a_mark_select_is_its_caption_and_mark_with_no_least_width() {
    let width = |look: SelectLook| {
        let width = Rc::new(Cell::new(0.0));
        let seen = width.clone();
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0u8, "Edit")];
            let mark = craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("workspaces"));
            seen.set(Select::new("Workspace", Bind::given(0u8), &entries).look(look).mark(mark).show(ui).response.rect.width());
        });
        fixture.settle();
        width.get()
    };
    let (mark, caption) = (width(SelectLook::Mark), width(SelectLook::Caption));
    assert!(mark > 0.0 && mark < caption, "the mark select fits its text and mark: {mark} against {caption}");
    let roles = face_roles(SelectLook::Mark);
    assert!(!roles.is_empty() && roles.iter().all(|role| *role == TypeRole::Caption), "its face takes the caption role: {roles:?}");
}
