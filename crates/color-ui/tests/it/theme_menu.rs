//! Theme colour-menu regressions driven through a split button's real menu body.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_color_ui::ui::{ColorPick, ThemeColorMenu};
use craft_drawingml::color::{ColorScheme, Rgba, STANDARD_COLORS, SchemeSlot, variants_of};
use craft_drawingml::theme::Theme;
use craft_theme::Srgba;
use craft_ui::buttons::SplitButton;
use craft_ui::contract::Show as _;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::requests::{EyedropperRequest, HostAnswer};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Event, Key, Modifiers, pos2, vec2};

use crate::ui::theme_menu::ThemeColorMenuWords;

struct MenuTrial {
    fixture: Fixture,
    picks: Rc<RefCell<Vec<ColorPick>>>,
    requests: Rc<RefCell<Vec<EyedropperRequest>>>,
    rerun: Rc<Cell<bool>>,
    words: Rc<RefCell<Option<Arc<ThemeColorMenuWords>>>>,
}

impl MenuTrial {
    fn new(scheme: ColorScheme, key: Option<&'static str>) -> Self {
        Self::with_current(scheme, key, None)
    }

    fn with_current(scheme: ColorScheme, key: Option<&'static str>, current: Option<(ColorPick, Rgba)>) -> Self {
        let picks = Rc::new(RefCell::new(Vec::new()));
        let requests = Rc::new(RefCell::new(Vec::new()));
        let rerun = Rc::new(Cell::new(false));
        let words = Rc::new(RefCell::new(None));
        let (reported, asked, again, menu_words) = (picks.clone(), requests.clone(), rerun.clone(), words.clone());
        let mut fixture = Fixture::new(move |ui| {
            SplitButton::<u8>::body("Fill colour", |ui, cx| {
                *menu_words.borrow_mut() = Some(cx.env.words::<ThemeColorMenuWords>());
                let mut menu = ThemeColorMenu::new("Fill colour", &scheme).none("No Fill");
                if let Some(key) = key {
                    menu = menu.key(key);
                }
                if let Some((pick, resolved)) = &current {
                    menu = menu.current_color(pick.clone(), *resolved);
                }
                let output = menu.show(ui, cx);
                reported.borrow_mut().extend(output.pick);
                asked.borrow_mut().extend(output.eyedropper);
            })
            .arrow_label("Fill colours")
            .show(ui);
            if again.get() && ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the menu's input frame runs twice");
            }
        });
        fixture.room(vec2(640.0, 720.0));
        fixture.settle();
        Self { fixture, picks, requests, rerun, words }
    }

    fn open(&mut self) -> Target {
        let arrow = self.fixture.by_label("Fill colours").expect("the split arrow");
        self.fixture.click(&arrow);
        self.fixture.settle();
        assert_eq!(self.fixture.tree().expanded_of(arrow.node), Some(true), "the split button's menu opens");
        arrow
    }

    fn hex(&self) -> Target {
        self.fixture.by_label(self.words().more.as_str()).expect("the More Colors field")
    }

    fn selected_swatches(&self) -> Vec<Target> {
        self.fixture.by_role(Role::LIST_BOX_OPTION).into_iter().filter(|cell| self.fixture.tree().selected_of(cell.node) == Some(true)).collect()
    }

    fn words(&self) -> Arc<ThemeColorMenuWords> {
        self.words.borrow().as_ref().expect("the open menu resolves its words").clone()
    }
}

/// The swatch that matches semantic identity is accessible, even when another swatch has the same RGB.
#[trial]
fn a_current_theme_variant_is_selected_without_picking_and_can_be_repicked() {
    let mut scheme = Theme::default().colors;
    let (standard, standard_name) = STANDARD_COLORS[0];
    scheme.set(SchemeSlot::Accent2, standard);
    // The Accent 2 base shares its RGB with a standard swatch; the scheme pick selects only the theme cell.
    let mut shared = MenuTrial::with_current(scheme.clone(), None, Some((ColorPick::scheme(SchemeSlot::Accent2, vec![]), standard)));
    shared.open();
    let base = shared.fixture.by_role(Role::LIST_BOX_OPTION).into_iter().nth(5).expect("the Accent 2 base");
    let selected = shared.selected_swatches();
    assert_eq!(selected.len(), 1, "the standard swatch with the same RGB stays unselected");
    assert_eq!(selected[0].node, base.node);
    assert!(shared.picks.borrow().is_empty());

    let variant = variants_of(standard, None, true).remove(0);
    let expected = ColorPick::scheme(SchemeSlot::Accent2, variant.mods.expect("the variant supplies its transforms"));
    let mut trial = MenuTrial::with_current(scheme, None, Some((expected.clone(), variant.color)));
    let arrow = trial.open();
    // The first variant under the Accent 2 base is in the same column, one row below.
    let cells = trial.fixture.by_role(Role::LIST_BOX_OPTION);
    let cell = cells.get(15).expect("the Accent 2 variant");
    let selected = trial.selected_swatches();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].node, cell.node);
    assert!(trial.picks.borrow().is_empty(), "display selection never emits a pick");

    trial.rerun.set(true);
    trial.fixture.click(cell).settle();
    assert_eq!(trial.picks.borrow().as_slice(), &[expected]);
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false));

    let mut scheme = Theme::default().colors;
    scheme.set(SchemeSlot::Accent2, standard);
    let mut trial = MenuTrial::with_current(scheme, None, Some((ColorPick::Rgb(standard), standard)));
    trial.open();
    let swatch = trial.fixture.by_label(standard_name).expect("the standard swatch");
    let selected = trial.selected_swatches();
    assert_eq!(selected.len(), 1, "an explicit RGB match selects the standard swatch only");
    assert_eq!(selected[0].node, swatch.node);
    trial.fixture.access(AccessActionKind::Focus, &swatch).settle();
    assert!(trial.picks.borrow().is_empty(), "focus alone chooses nothing");
    trial.fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(trial.picks.borrow().as_slice(), &[ColorPick::Rgb(standard)]);
}

#[trial]
fn enter_picks_and_closes_on_a_preselected_swatch() {
    let scheme = Theme::default().colors;
    let selected = [
        (ColorPick::scheme(SchemeSlot::Accent2, vec![]), scheme.get(SchemeSlot::Accent2)),
        (ColorPick::Rgb(STANDARD_COLORS[0].0), STANDARD_COLORS[0].0),
    ];
    for (expected, resolved) in selected {
        let mut trial = MenuTrial::with_current(scheme.clone(), None, Some((expected.clone(), resolved)));
        let arrow = trial.open();
        let selected = trial.selected_swatches();
        assert_eq!(selected.len(), 1);
        trial.fixture.access(AccessActionKind::Focus, &selected[0]).settle();
        assert!(trial.picks.borrow().is_empty(), "display selection and focus do not pick a color");
        trial.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(trial.picks.borrow().as_slice(), &[expected]);
        assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false));
    }
}

/// Enter straight after opening applies nothing while a colour is shown, whichever table shows its selection.
#[trial]
fn enter_straight_after_opening_picks_nothing_when_a_color_is_shown() {
    let scheme = Theme::default().colors;
    let shown =
        [(ColorPick::Rgb(STANDARD_COLORS[0].0), STANDARD_COLORS[0].0), (ColorPick::Rgb(Rgba::rgb(0x2E, 0x8B, 0xC0)), Rgba::rgb(0x2E, 0x8B, 0xC0))];
    for (pick, resolved) in shown {
        let mut trial = MenuTrial::with_current(scheme.clone(), None, Some((pick, resolved)));
        trial.open();
        trial.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert!(trial.picks.borrow().is_empty(), "Enter without choosing a swatch keeps the shown colour");
    }
}

/// A scheme pick given as Lt1, Dk1, Lt2 or Dk2 selects the swatch of its style alias.
#[trial]
fn a_current_scheme_pick_given_by_its_base_slot_selects_the_alias_swatch() {
    let scheme = Theme::default().colors;
    for (index, slot) in [(0, SchemeSlot::Lt1), (1, SchemeSlot::Dk1), (2, SchemeSlot::Lt2), (3, SchemeSlot::Dk2)] {
        let mut trial = MenuTrial::with_current(scheme.clone(), None, Some((ColorPick::scheme(slot, vec![]), scheme.get(slot))));
        trial.open();
        let cells = trial.fixture.by_role(Role::LIST_BOX_OPTION);
        let selected = trial.selected_swatches();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].node, cells[index].node);
        assert!(trial.picks.borrow().is_empty());
    }
}

/// Confirming the seeded field unchanged keeps the current colour's alpha.
#[trial]
fn confirming_the_seeded_hex_field_unchanged_keeps_the_current_alpha() {
    let seed = Rgba::rgba(0x2E, 0x8B, 0xC0, 0x80);
    let mut trial = MenuTrial::with_current(Theme::default().colors, None, Some((ColorPick::Rgb(seed), seed)));
    let arrow = trial.open();
    let field = trial.hex();
    trial.fixture.click(&field);
    trial.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(trial.picks.borrow().as_slice(), &[ColorPick::Rgb(seed)]);
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false));
}

/// Confirming the seeded field unchanged keeps a theme colour linked to the theme.
#[trial]
fn confirming_the_seeded_hex_field_unchanged_keeps_the_scheme_pick() {
    let scheme = Theme::default().colors;
    let current = ColorPick::scheme(SchemeSlot::Accent1, vec![]);
    let mut trial = MenuTrial::with_current(scheme.clone(), None, Some((current.clone(), scheme.get(SchemeSlot::Accent1))));
    trial.open();
    let field = trial.hex();
    trial.fixture.click(&field);
    trial.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(trial.picks.borrow().as_slice(), &[current]);
}

/// The field opens on the supplied RGB, preserves an unsubmitted draft through blur, and resets on reopening.
#[trial]
fn more_colors_seeds_custom_rgb_and_resets_the_draft_on_reopening() {
    let seed = Rgba::rgba(0x2E, 0x8B, 0xC0, 0x80);
    let mut trial = MenuTrial::with_current(Theme::default().colors, None, Some((ColorPick::Rgb(seed), seed)));
    let arrow = trial.open();
    let field = trial.hex();
    assert!(trial.selected_swatches().is_empty());
    assert_eq!(trial.fixture.tree().value_of(field.node), Some("2E8BC0"));
    trial.fixture.click(&field);
    trial.fixture.key(Key::A, Modifiers::COMMAND);
    trial.fixture.type_text("A75D39");
    trial.fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(trial.fixture.tree().value_of(trial.hex().node), Some("A75D39"));
    assert!(trial.picks.borrow().is_empty(), "opening and blurring choose nothing");
    trial.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false));

    trial.open();
    let field = trial.hex();
    assert_eq!(trial.fixture.tree().value_of(field.node), Some("2E8BC0"), "reopening discards the old draft");
    assert!(trial.picks.borrow().is_empty());
    trial.fixture.click(&field);
    trial.fixture.key(Key::A, Modifiers::COMMAND);
    trial.fixture.type_text("A75D39");
    trial.fixture.key(Key::Enter, Modifiers::NONE).settle();
    let expected = ColorPick::Rgb(Rgba::rgb(0xA7, 0x5D, 0x39));
    assert_eq!(trial.picks.borrow().as_slice(), &[expected], "the six-digit field still submits opaque RGB");
}

#[trial]
fn quickly_reopening_more_colors_starts_a_fresh_field_with_the_same_seed() {
    let seed = Rgba::rgb(0x2E, 0x8B, 0xC0);
    let mut trial = MenuTrial::with_current(Theme::default().colors, None, Some((ColorPick::Rgb(seed), seed)));
    let arrow = trial.open();
    let field = trial.hex();
    trial.fixture.click(&field);
    trial.fixture.key(Key::A, Modifiers::COMMAND);
    trial.fixture.type_text("12");
    assert_eq!(trial.fixture.tree().value_of(field.node), Some("12"), "the edit holds an incomplete hex draft");
    assert!(trial.picks.borrow().is_empty());

    trial.fixture.click_at(pos2(635.0, 715.0));
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false));
    assert!(trial.picks.borrow().is_empty(), "closing the field with an invalid draft chooses nothing");
    *trial.words.borrow_mut() = None;
    let at = arrow.center();
    trial.fixture.frame(vec![Event::PointerMoved(at)]);
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false));
    assert!(trial.words.borrow().is_some(), "the closed menu body still runs just before the reopen press");
    trial.fixture.frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    trial.fixture.release(&arrow).settle();

    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(true));
    let reopened = trial.hex();
    assert_ne!(reopened.node, field.node, "the reopened field cannot reuse the fading field's raw text");
    assert_eq!(trial.fixture.tree().value_of(reopened.node), Some("2E8BC0"));
    assert!(trial.picks.borrow().is_empty(), "neither dismissal nor reopening picks a color");
}

/// Neither the default menu nor an explicitly neutral display selects a swatch or seeds the field.
#[trial]
fn neutral_theme_color_menus_open_without_a_selected_swatch_or_hex_value() {
    for current in [None, Some((ColorPick::None, Rgba::rgb(0, 0, 0)))] {
        let mut trial = MenuTrial::with_current(Theme::default().colors, None, current);
        trial.open();
        assert!(trial.selected_swatches().is_empty());
        assert_eq!(trial.fixture.tree().value_of(trial.hex().node).unwrap_or_default(), "");
        assert!(trial.picks.borrow().is_empty());
    }
}

/// Clicking or committing on blur must not dismiss the hex editor; submitting picks once even when its pass reruns.
#[trial]
fn a_click_in_the_hex_field_keeps_the_menu_open_and_enter_picks_and_closes() {
    let mut trial = MenuTrial::new(Theme::default().colors, None);
    let arrow = trial.open();
    let words = trial.words();
    let field = trial.fixture.by_label(words.more.as_str()).expect("the hex field");
    trial.rerun.set(true);
    trial.fixture.click(&field);
    assert_eq!(trial.fixture.tree().focused_key(), field.node, "the click focuses the field");
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(true), "a field click keeps the layer open");
    let typed = "2E8BC0";
    trial.fixture.key(Key::A, Modifiers::COMMAND);
    trial.fixture.type_text(typed);
    trial.fixture.key(Key::Tab, Modifiers::NONE);
    assert!(trial.picks.borrow().is_empty(), "a valid draft and its blur commit choose nothing");
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(true), "Tab within the menu keeps it open");
    let field = trial.fixture.by_label(words.more.as_str()).expect("the menu still has its field");
    trial.fixture.click(&field);
    trial.fixture.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    trial.fixture.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }]);
    trial.fixture.settle();
    let expected = ColorPick::Rgb(Rgba::from_hex(typed).expect("the trial types a colour"));
    assert_eq!(trial.picks.borrow().as_slice(), &[expected], "only Enter reports the typed colour, once across both passes");
    assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false), "submission closes the split menu");
}

/// The closed menu's key identifies its answer without stealing another row's or another kind of answer.
#[trial]
fn the_eyedropper_row_files_its_key_and_the_answer_comes_back_once_as_its_pick() {
    for key in [None, Some("outline-colour")] {
        let mut trial = MenuTrial::new(Theme::default().colors, key);
        let arrow = trial.open();
        let words = trial.words();
        let row = trial.fixture.by_label(words.eyedropper.as_str()).expect("the eyedropper row");
        trial.rerun.set(true);
        trial.fixture.click(&row);
        trial.fixture.settle();
        let expected_key = key.unwrap_or("Fill colour");
        assert_eq!(trial.requests.borrow().as_slice(), &[EyedropperRequest::new(expected_key)], "the row requests its own key once");
        assert!(trial.picks.borrow().is_empty(), "asking for a sample chooses no colour");
        assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false), "sampling closes the menu");

        let sample = Srgba::new(0.2, 0.6, 0.8, 0.5);
        let other = HostAnswer::Eyedropper { key: "another-menu".into(), color: Srgba::WHITE };
        let picker = HostAnswer::Color { key: expected_key.into(), color: Srgba::BLACK };
        let mut answers = vec![other.clone(), picker.clone(), HostAnswer::Eyedropper { key: expected_key.into(), color: sample }];
        let [r, g, b, a] = sample.to_rgba().0;
        assert_eq!(ThemeColorMenu::take_answer(&mut answers, expected_key), Some(ColorPick::Rgb(Rgba { r, g, b, a })));
        assert_eq!(ThemeColorMenu::take_answer(&mut answers, expected_key), None, "the sample is consumed once");
        assert_eq!(answers, vec![other, picker], "other keys and other answer kinds stay available");
    }
}

/// Cell positions must stay under their slots, and picks preserve the style alias and computed transforms.
#[trial]
fn a_cell_reports_its_slot_with_the_style_alias_and_its_variants_mods() {
    // Index 23 is the second variant under column 3 (Dk2), whose style alias is Tx2.
    for (index, slot, alias, variant) in [
        (0, SchemeSlot::Lt1, SchemeSlot::Bg1, None),
        (1, SchemeSlot::Dk1, SchemeSlot::Tx1, None),
        (2, SchemeSlot::Lt2, SchemeSlot::Bg2, None),
        (3, SchemeSlot::Dk2, SchemeSlot::Tx2, None),
        (13, SchemeSlot::Dk2, SchemeSlot::Tx2, Some(0)),
        (23, SchemeSlot::Dk2, SchemeSlot::Tx2, Some(1)),
        (54, SchemeSlot::Accent1, SchemeSlot::Accent1, Some(4)),
    ] {
        let scheme = Theme::default().colors;
        let variants = variants_of(scheme.get(slot), None, true);
        let mods = variant.map(|row| variants[row].mods.clone().expect("computed variants carry transforms")).unwrap_or_default();
        let mut trial = MenuTrial::new(scheme, None);
        let arrow = trial.open();
        let cells = trial.fixture.by_role(Role::LIST_BOX_OPTION);
        let cell = cells.get(index).expect("the theme grid contains the chosen cell");
        if variant.is_some() {
            let base = trial.fixture.by_label(slot.label()).expect("the slot's base cell");
            assert!(cell.center().y > base.center().y, "a variant lies below its slot");
            assert!((cell.center().x - base.center().x).abs() < base.rect.width() / 2.0, "a variant stays in its slot's column");
        }
        trial.rerun.set(true);
        trial.fixture.click(cell);
        trial.fixture.settle();
        assert_eq!(trial.picks.borrow().as_slice(), &[ColorPick::scheme(alias, mods)], "the cell reports its slot and row once");
        assert_eq!(trial.fixture.tree().expanded_of(arrow.node), Some(false), "a cell pick closes the menu");
    }
}
