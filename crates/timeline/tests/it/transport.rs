//! The transport bar: its "+" editor sits at the end edge, and unchecking a button there hides it from the row and
//! reports the settings changed.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{IconId, Mixed};
use craft_timeline::ui::{TransportBar, TransportBarSettings, TransportButton, TransportLook};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::runtime::env::Direction;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

#[derive(Default)]
struct Seen {
    settings: TransportBarSettings,
    changed: bool,
}

fn bar() -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let seen = &mut *shown.borrow_mut();
        let out = TransportBar::new("Program transport", &TransportButton::PROGRAM).settings(Bind::bound(&mut seen.settings)).show(ui);
        seen.changed |= out.settings_changed;
    });
    fixture.room(vec2(900.0, 80.0));
    fixture.settle();
    (fixture, seen)
}

#[trial]
fn unchecking_a_button_in_the_end_edge_editor_hides_it_from_the_row() {
    let (mut fixture, seen) = bar();
    let row = fixture.by_role(Role::TOOLBAR).first().expect("the bar").rect;
    let opener = fixture.by_label("Button Editor").expect("the editor's opener");
    assert!(row.max.x - opener.rect.max.x < 16.0, "the opener sits at the end edge: {:?} in {:?}", opener.rect, row);
    let in_row = |fixture: &Fixture| fixture.by_role(Role::BUTTON).iter().filter(|button| row.contains(button.center())).count();
    let buttons = in_row(&fixture);

    fixture.click(&opener);
    fixture.settle();
    let first = fixture.by_role(Role::CHECK_BOX).first().cloned().expect("a checkbox per button");
    fixture.click(&first);
    fixture.settle();
    let seen = seen.borrow();
    assert_eq!(seen.settings.hidden, [TransportButton::AddMarker], "the unchecked button is hidden");
    assert!(seen.changed, "the bar reports the settings changed");
    drop(seen);
    assert_eq!(in_row(&fixture), buttons - 1, "the row left the hidden button out");
}

#[trial]
fn a_narrow_media_transport_moves_its_last_buttons_into_more_and_a_more_row_presses_them() {
    let presses = Rc::new(RefCell::new(Vec::new()));
    let saved = Rc::new(RefCell::new(TransportBarSettings::default()));
    let (reported, settings) = (presses.clone(), saved.clone());
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise the second pass");
        }
        let custom = TransportButton::custom_toggle("proxy", IconId::new("image"), "Toggle proxies");
        let buttons = [TransportButton::MarkIn, TransportButton::PlayStop, TransportButton::StepForward, custom.clone()];
        let reset = TransportBarSettings::new(vec![TransportButton::MarkIn]);
        let out = TransportBar::new("Transport", &buttons)
            .toggled(&[custom])
            .reset_to(reset)
            .settings(Bind::bound(&mut *settings.borrow_mut()))
            .automation_key("transport")
            .show(ui);
        if let Some(button) = out.pressed {
            reported.borrow_mut().push(button);
        }
    });
    fixture.root_value(TransportLook::Media);
    fixture.room(vec2(100.0, 100.0)).settle();
    assert!(fixture.by_label("Toggle proxies").is_none(), "the last button leaves the row");
    let more = fixture.by_label("More").expect("overflow opens from More");
    fixture.click(&more).settle();
    let row = fixture.by_label("Toggle proxies").expect("the toggle is in the menu");
    assert_eq!(fixture.tree().toggled_of(row.node), Some(Mixed::Same(true)), "the menu reports the toggle on");
    fixture.click(&row).settle();
    assert_eq!(presses.borrow().as_slice(), &[TransportButton::custom_toggle("proxy", IconId::new("image"), "Toggle proxies")]);
    let editor = fixture.by_label("Button Editor").expect("editor");
    fixture.click(&editor).settle();
    let reset = fixture.by_label("Reset").expect("reset");
    fixture.click(&reset).settle();
    assert_eq!(saved.borrow().hidden, vec![TransportButton::MarkIn], "reset uses the supplied settings");
}

/// In the standard look a narrow transport keeps every button in the row and offers no More menu: the bar scrolls, as
/// its members did before the media look's overflow.
#[trial]
fn a_narrow_standard_transport_keeps_its_buttons_and_offers_no_more() {
    let mut fixture = Fixture::new(|ui| {
        let _ = TransportBar::new(
            "Transport",
            &[TransportButton::MarkIn, TransportButton::PlayStop, TransportButton::StepForward, TransportButton::Loop],
        )
        .editable(false)
        .show(ui);
    });
    fixture.room(vec2(100.0, 100.0)).settle();
    assert!(fixture.by_label("More").is_none(), "no overflow menu in the standard look");
    assert!(fixture.by_label("Mark In (I)").is_some(), "the first button stays in the row");
}

/// With `play_pressed`, Play-Stop reports pressed while playing and released while stopped; without it (the default) it
/// reports no pressed state while playing.
#[trial]
fn play_pressed_shows_play_stop_pressed_while_playing_and_the_default_does_not() {
    let toggled = |play_pressed: bool, playing: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let _ = TransportBar::new("Transport", &TransportButton::PROGRAM).playing(playing).play_pressed(play_pressed).show(ui);
        });
        fixture.room(vec2(900.0, 80.0)).settle();
        let play = fixture.by_label("Play-Stop Toggle (Space)").expect("the Play-Stop button");
        fixture.tree().toggled_of(play.node)
    };
    assert_eq!(toggled(true, true), Some(Mixed::Same(true)), "Play-Stop is pressed while playing");
    assert_ne!(toggled(true, false), Some(Mixed::Same(true)), "and released while stopped");
    assert_eq!(toggled(false, true), None, "by default Play-Stop is a plain button, with no pressed state");
}

/// A right click on a button with a menu asks the host for the menu and presses nothing; a click presses the button.
#[trial]
fn a_right_click_on_a_button_with_a_menu_asks_for_it_and_presses_nothing() {
    use craft_ui::testing::pointer::{moved, secondary};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TransportBar::new("Transport", &TransportButton::PROGRAM).menus(&[TransportButton::PlayStop]).show(ui);
        let asked = out.menu.map(|(button, _)| button);
        if out.pressed.is_some() || asked.is_some() {
            held.borrow_mut().push((out.pressed, asked));
        }
    });
    fixture.room(vec2(900.0, 80.0)).settle();
    let play = fixture.by_label("Play-Stop Toggle (Space)").expect("the Play-Stop button");
    fixture.frame(vec![moved(play.center()), secondary(play.center(), true)]).frame(vec![secondary(play.center(), false)]).settle();
    assert_eq!(seen.take(), [(None, Some(TransportButton::PlayStop))], "a right click asks for the menu alone");
    fixture.click(&play).settle();
    assert_eq!(seen.take(), [(Some(TransportButton::PlayStop), None)], "a click presses the button");
}

/// Button keys name each button `<prefix>.<id>` and leave the prefix itself to no node of the bar, so a picture above
/// can hold it.
#[trial]
fn button_keys_key_only_the_buttons_under_the_prefix() {
    let mut fixture = Fixture::new(|ui| {
        let _ = TransportBar::new("Transport", &TransportButton::PROGRAM).button_keys("export.preview").show(ui);
    });
    fixture.room(vec2(800.0, 100.0)).settle();
    let tree = fixture.tree();
    assert!(tree.find_key("export.preview").is_empty(), "no node of the bar takes the prefix");
    let play = format!("export.preview.{}", TransportButton::PlayStop.id());
    let found = tree.find_key(&play);
    assert_eq!(found.len(), 1, "{play} names one button");
    for button in fixture.by_role(Role::BUTTON) {
        let key = fixture.tree().key_of(button.node).unwrap_or_default();
        assert!(key.starts_with("export.preview."), "every button is keyed under the prefix: {key:?}");
    }
}

#[trial]
fn the_bar_keeps_leading_first_and_trailing_before_the_editor_with_the_buttons_between() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut settings = TransportBarSettings::default();
        let mut fixture = Fixture::new(move |ui| {
            let _ = TransportBar::new("Transport", &[TransportButton::PlayStop])
                .settings(Bind::bound(&mut settings))
                .leading(|ui, _| {
                    Button::new("Leading").show(ui);
                })
                .trailing(|ui, _| {
                    Button::new("Trailing").show(ui);
                })
                .show(ui);
        });
        fixture.direction(direction).room(vec2(800.0, 100.0)).settle();
        let lead = fixture.by_label("Leading").expect("leading");
        let trail = fixture.by_label("Trailing").expect("trailing");
        let editor = fixture.by_label("Button Editor").expect("editor");
        let button = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|target| target.node != lead.node && target.node != trail.node && target.node != editor.node)
            .expect("transport button");
        let (lead, button, trail, editor) = (lead.center().x, button.center().x, trail.center().x, editor.center().x);
        if direction == Direction::Ltr {
            assert!(lead < button && button < trail && trail < editor);
        } else {
            assert!(lead > button && button > trail && trail > editor);
        }
    }
}

/// The media look sets its buttons a control's padding apart, as FilmCraft's monitors did, and closes them up to the
/// tight gap before any button goes into More; each button is square and wider than its glyph's tool size.
#[trial]
fn a_media_transport_spaces_its_buttons_roomily_until_they_must_close_up() {
    let gaps = Rc::new(std::cell::Cell::new((0.0_f32, 0.0_f32, 0.0_f32)));
    let seen = gaps.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tokens = &craft_ui::runtime::env::Env::of(ui).tokens;
        seen.set((tokens.space.pad.control, tokens.space.gap.tight, tokens.size.icon.md));
        let buttons = [TransportButton::MarkIn, TransportButton::StepBack, TransportButton::PlayStop, TransportButton::StepForward];
        let _ = TransportBar::new("Transport", &buttons).show(ui);
    });
    fixture.root_value(TransportLook::Media);
    let row = |fixture: &Fixture| {
        let mut buttons: Vec<_> = fixture.by_role(Role::BUTTON).into_iter().map(|button| button.rect).collect();
        buttons.sort_by(|a, b| a.left().total_cmp(&b.left()));
        buttons
    };
    fixture.room(vec2(900.0, 80.0)).settle();
    let (roomy, tight, glyph) = gaps.get();
    let wide = row(&fixture);
    assert_eq!(wide.len(), 4, "every button shows in a wide row");
    for pair in wide.windows(2) {
        assert!((pair[1].left() - pair[0].right() - roomy).abs() < 0.5, "a wide row sets its buttons {roomy} apart: {pair:?}");
    }
    let side = wide[0].width();
    assert!((side - wide[0].height()).abs() < 0.5 && side > glyph, "a square button wider than the tool glyph: {:?}", wide[0]);
    let mut closed = false;
    let mut width = 900.0;
    while width > 40.0 && !closed {
        width -= 2.0;
        fixture.room(vec2(width, 80.0)).settle();
        let buttons = row(&fixture);
        if buttons.len() < 4 || fixture.by_label("More").is_some() {
            break;
        }
        closed = buttons.windows(2).all(|pair| (pair[1].left() - pair[0].right() - tight).abs() < 0.5);
    }
    assert!(closed, "the buttons close up to the tight gap {tight} before one leaves the row");
}
