//! Save for Web's zoom: the Zoom Level list below the panes, a pane's zoom menu and the zoom in the title.

use craft_behavior::{GESTURE_GAP, PixelSize};
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::patterns::form_dialogs::{HostedSaveForWeb, SaveForWebDialog, SaveForWebOptions, WebPictures, WebVariant};

use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::load::SizedTexture;
use egui::{Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const IMAGE: PixelSize = PixelSize::new(200, 100);

/// The Original pane's accessible name for `IMAGE` named `poster.psd`.
const ORIGINAL_PANE: &str = "Original: Original, poster.psd  ·  200 × 100 px";

fn texture() -> SizedTexture {
    SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0))
}

/// A host running the dialog every pass, in a room large enough for it.
fn open() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    fixture.settle();
    (host, fixture)
}

/// The names of the rows of `role`, top row first.
fn rows_top_down(fixture: &Fixture, role: Role) -> Vec<String> {
    let mut rows = fixture.by_role(role);
    rows.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let tree = fixture.tree();
    rows.iter().filter_map(|row| tree.name_of(row.node).map(str::to_owned)).collect()
}

/// The distance from the centre of the row named `above` down to the centre of the row named `below`.
fn drop_between(fixture: &Fixture, role: Role, above: &str, below: &str) -> f32 {
    let tree = fixture.tree();
    let y_of = |name: &str| {
        let row = fixture.by_role(role).into_iter().find(|row| tree.name_of(row.node) == Some(name));
        row.unwrap_or_else(|| panic!("a row named {name}")).center().y
    };
    y_of(below) - y_of(above)
}

/// The percent of a step row, read from its digits whatever the digit grouping.
fn percent_of(name: &str) -> Option<u32> {
    if !name.ends_with('%') {
        return None;
    }
    name.chars().filter(char::is_ascii_digit).collect::<String>().parse().ok()
}

/// Asserts that `names` start with zoom steps that grow from 6% and end with `tail`, and returns the steps.
fn assert_steps_then(names: &[String], tail: &[&str]) -> Vec<u32> {
    assert!(names.len() > tail.len(), "the rows: {names:?}");
    let (steps, rest) = names.split_at(names.len() - tail.len());
    assert_eq!(rest, tail, "the rows end with {tail:?}: {names:?}");
    let percents: Vec<u32> = steps.iter().map(|name| percent_of(name).unwrap_or_else(|| panic!("{name} is a zoom step: {names:?}"))).collect();
    assert_eq!(percents.first(), Some(&6), "the steps start at 6%: {names:?}");
    assert!(percents.windows(2).all(|pair| pair[0] < pair[1]), "the steps grow top to bottom: {names:?}");
    assert!(percents.contains(&100) && percents.last().is_some_and(|last| *last > 1000), "the steps run past 1000%: {names:?}");
    percents
}

/// The Zoom Level list's accessible value.
fn zoom_level(fixture: &Fixture) -> Option<String> {
    let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
    fixture.tree().value_of(select.node).map(str::to_owned)
}

fn title_shows(fixture: &Fixture, title: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text == title)
}

/// The right-click events at `at`, then the passes the menu needs to open.
fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(3);
}

#[trial]
fn the_zoom_level_list_offers_the_steps_then_actual_pixels_and_both_fits_and_a_pick_zooms_the_panes() {
    let (_host, mut fixture) = open();
    let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
    fixture.click(&select).settle();
    let names = rows_top_down(&fixture, Role::LIST_BOX_OPTION);
    let steps = assert_steps_then(&names, &["Actual Pixels", "Fit in View", "Fit on Screen"]);
    assert!(steps.contains(&200), "the list has 200%: {names:?}");
    let plain = drop_between(&fixture, Role::LIST_BOX_OPTION, "1200%", "1600%");
    assert!(drop_between(&fixture, Role::LIST_BOX_OPTION, "1600%", "Actual Pixels") > plain, "a rule parts the steps from Actual Pixels");

    let entry = fixture.by_label("200%").expect("the 200% entry");
    fixture.click(&entry).settle();
    assert_eq!(zoom_level(&fixture).as_deref(), Some("200%"), "the list shows the zoom it picked");
    assert!(title_shows(&fixture, "Save for Web (200%)"), "the title follows the zoom");
}

#[trial]
fn a_right_click_in_a_pane_opens_the_zoom_menu_without_fit_on_screen() {
    let (_host, mut fixture) = open();
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    right_click(&mut fixture, pane.center());
    let names = rows_top_down(&fixture, Role::MENU_ITEM);
    assert_steps_then(&names, &["Actual Pixels", "Fit in View"]);
    assert!(!names.iter().any(|name| name == "Fit on Screen"), "the pane menu has no Fit on Screen: {names:?}");
    let plain = drop_between(&fixture, Role::MENU_ITEM, "50%", "66%");
    for (above, below) in [("66%", "100%"), ("100%", "200%"), ("1600%", "Actual Pixels")] {
        assert!(drop_between(&fixture, Role::MENU_ITEM, above, below) > plain, "a rule parts {above} from {below}");
    }
    let ruled = drop_between(&fixture, Role::MENU_ITEM, "66%", "100%");
    assert!(drop_between(&fixture, Role::MENU_ITEM, "200%", "300%") < ruled, "no rule parts 200% from 300%");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty(), "Escape closes the menu");
}

#[trial]
fn the_pane_menu_opens_by_its_access_action_and_its_pick_and_the_zoom_field_set_the_shared_zoom() {
    let (host, mut fixture) = open();
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    fixture.access(AccessActionKind::ShowContextMenu, &pane).idle(3);
    let item = fixture.by_label("300%").expect("the menu's 300% row");
    fixture.click(&item).settle();
    assert_eq!(zoom_level(&fixture).as_deref(), Some("300%"), "the menu's pick is the zoom the list shows");
    assert!(title_shows(&fixture, "Save for Web (300%)"), "the title follows the menu's pick");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "zoom", serde_json::json!(0.5)).unwrap();
    fixture.settle();
    assert_eq!(zoom_level(&fixture).as_deref(), Some("50%"), "the automation zoom shows in the list");
    assert!(title_shows(&fixture, "Save for Web (50%)"), "the title follows the automation zoom");
}

/// Sets the panes' zoom through the automation field.
fn zoom_to(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, scale: f64) {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "zoom", serde_json::json!(scale)).unwrap();
    fixture.settle();
}

/// The painted title that starts with the dialog's name.
fn title(fixture: &Fixture) -> Option<String> {
    fixture.texts().iter().map(|painted| painted.text.clone()).find(|text| text.starts_with("Save for Web"))
}

#[trial]
fn escape_after_browsing_the_open_zoom_level_list_leaves_the_zoom_as_it_was() {
    let (host, mut fixture) = open();
    zoom_to(&host, &mut fixture, 3.0);
    let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
    fixture.click(&select).settle();
    for _ in 0..3 {
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    }
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Escape closes the list");
    assert_eq!(zoom_level(&fixture).as_deref(), Some("300%"), "the rows the keys passed did not zoom the panes");
    assert!(title_shows(&fixture, "Save for Web (300%)"), "the title keeps the zoom: {:?}", title(&fixture));
}

#[trial]
fn a_step_from_a_zoom_between_two_steps_lands_on_the_step_next_to_it() {
    let (host, mut fixture) = open();
    for (key, step) in [(Key::ArrowDown, "50%"), (Key::ArrowUp, "33%")] {
        zoom_to(&host, &mut fixture, 0.4);
        assert_eq!(zoom_level(&fixture).as_deref(), Some("40%"), "the list shows a zoom between its steps");
        let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
        fixture.access(AccessActionKind::Focus, &select).settle();
        fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(zoom_level(&fixture).as_deref(), Some(step), "{key:?} from 40% reaches the step beside it");
    }
}

#[trial]
fn a_zoom_set_during_a_wheel_run_from_another_zoom_between_the_steps_is_kept() {
    let (host, mut fixture) = open();
    zoom_to(&host, &mut fixture, 0.4);
    let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
    fixture.access(AccessActionKind::Focus, &select).settle();
    fixture.frame(vec![pointer::moved(select.rect.center())]);
    fixture.frame(vec![pointer::wheel_lines(-1.0)]);
    assert_ne!(zoom_level(&fixture).as_deref(), Some("40%"), "the notch over the closed list proposes a step");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "zoom", serde_json::json!(0.7)).unwrap();
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(zoom_level(&fixture).as_deref(), Some("70%"), "the wheel run's step does not replace the zoom set after it");
}

#[trial]
fn a_zoom_set_just_beside_the_step_a_wheel_run_started_from_is_kept() {
    let (host, mut fixture) = open();
    zoom_to(&host, &mut fixture, 0.5);
    let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
    fixture.access(AccessActionKind::Focus, &select).settle();
    fixture.frame(vec![pointer::moved(select.rect.center())]);
    fixture.frame(vec![pointer::wheel_lines(-1.0)]);
    assert_ne!(zoom_level(&fixture).as_deref(), Some("50%"), "the notch over the closed list proposes a step");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "zoom", serde_json::json!(0.50005)).unwrap();
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(zoom_level(&fixture).as_deref(), Some("50%"), "the wheel run's step does not replace the zoom set beside the step it started from");
}

#[trial]
fn a_step_from_a_zoom_just_beside_a_step_moves_as_from_that_step() {
    let (host, mut fixture) = open();
    for (key, step) in [(Key::ArrowDown, "66%"), (Key::ArrowUp, "33%")] {
        zoom_to(&host, &mut fixture, 0.50005);
        let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
        fixture.access(AccessActionKind::Focus, &select).settle();
        fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(zoom_level(&fixture).as_deref(), Some(step), "{key:?} from a zoom shown as 50% leaves 50%");
    }
}

#[trial]
fn a_fitted_pane_with_no_picture_yet_reads_as_fit_in_view_not_as_a_zoom() {
    let (_host, mut fixture) = open();
    let before = title(&fixture);
    let optimized = fixture.by_label("Optimized").expect("the Optimized tab");
    fixture.click(&optimized).settle();
    assert_eq!(zoom_level(&fixture).as_deref(), Some("Fit in View"), "the only pane has no picture, so the fit has no zoom");
    assert_eq!(title(&fixture), before, "the title keeps the zoom the panes last showed");
}

/// What a host that shows the dialog itself gives it in each pass.
struct Direct {
    /// The pictures to show, or none to stop showing the dialog without closing it.
    pictures: RefCell<Option<WebPictures>>,
    /// Whether the encodes the dialog asks for are answered.
    encodes: Cell<bool>,
}

/// The dialog shown directly, as `host` says in each pass.
fn direct(pictures: WebPictures, encodes: bool) -> (Rc<Direct>, Fixture) {
    let host = Rc::new(Direct { pictures: RefCell::new(Some(pictures)), encodes: Cell::new(encodes) });
    let shown = Rc::clone(&host);
    let mut options = SaveForWebOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let Some(pictures) = shown.pictures.borrow().clone() else { return };
        let output = SaveForWebDialog::new("poster.psd", IMAGE, pictures, Bind::bound(&mut options)).show(ui);
        if let (true, Some(pictures)) = (shown.encodes.get(), shown.pictures.borrow_mut().as_mut()) {
            for variant in output.wanted_variants {
                pictures.set(WebVariant::new(variant.index, variant.request.revision, texture(), 1000));
            }
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    (host, fixture)
}

#[trial]
fn a_pane_with_a_picture_gives_the_zoom_when_the_pane_before_it_still_waits() {
    let (_host, mut fixture) = direct(WebPictures::new(), true);
    let two_up = fixture.by_label("2-Up").expect("the 2-Up tab");
    fixture.click(&two_up).advance(1.0).settle();
    let level = zoom_level(&fixture).filter(|level| level.ends_with('%'));
    assert!(level.is_some(), "the Optimized pane fits its picture, so the list has a zoom: {:?}", zoom_level(&fixture));
    let named = level.map(|level| format!("Save for Web ({level})"));
    assert_eq!(title(&fixture), named, "the title has the zoom of the pane with a picture");
}

#[trial]
fn a_dialog_the_host_stopped_showing_does_not_leave_its_zoom_to_the_next_one() {
    let (host, mut fixture) = direct(WebPictures::new().original(texture()), true);
    let with_zoom = |fixture: &Fixture| title(fixture).filter(|title| title.ends_with("%)"));
    assert!(with_zoom(&fixture).is_some(), "the title has the panes' zoom: {:?}", title(&fixture));
    *host.pictures.borrow_mut() = None;
    fixture.advance(60.0).idle(10);
    // The next dialog at the same place has no picture, so its panes report no zoom of their own.
    host.encodes.set(false);
    *host.pictures.borrow_mut() = Some(WebPictures::new());
    fixture.settle();
    assert!(title(&fixture).is_some(), "the dialog shows again");
    assert_eq!(with_zoom(&fixture), None, "the title has no zoom until a pane of this dialog reports one");
}

#[trial]
fn two_dialogs_shown_from_one_scope_each_title_their_own_zoom() {
    let mut options = [SaveForWebOptions::default(), SaveForWebOptions::default()];
    let mut fixture = Fixture::new(move |ui| {
        // The first has a picture to fit; the second has none, so its panes report no zoom.
        for (options, pictures) in options.iter_mut().zip([WebPictures::new().original(texture()), WebPictures::new()]) {
            let _ = SaveForWebDialog::new("poster.psd", IMAGE, pictures, Bind::bound(options)).show(ui);
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    let titles: Vec<String> = fixture.texts().iter().map(|painted| painted.text.clone()).filter(|text| text.starts_with("Save for Web")).collect();
    let with_zoom = titles.iter().filter(|title| title.ends_with("%)")).count();
    assert!(with_zoom >= 1, "the dialog with a picture titles its zoom: {titles:?}");
    assert!(with_zoom < titles.len(), "the dialog with no picture does not take the other's zoom: {titles:?}");
}

#[trial]
fn the_list_and_the_title_round_a_zoom_between_the_steps_alike() {
    let (host, mut fixture) = open();
    // 6.05% lies on the edge between two one-decimal percents, where a product in less precision rounds the other way.
    zoom_to(&host, &mut fixture, 0.0605);
    let level = zoom_level(&fixture).expect("the list's zoom");
    assert_eq!(title(&fixture), Some(format!("Save for Web ({level})")), "the title and the list show one percent");
}

/// The dialog's `zoom` automation field: a number for a fixed zoom, `fit` while the panes fit.
fn zoom_field(host: &Rc<RefCell<DialogHost>>) -> serde_json::Value {
    let fields = host.borrow().get::<HostedSaveForWeb>().expect("open").json_fields().expect("the dialog's fields");
    fields["zoom"].clone()
}

#[trial]
fn setting_the_list_to_the_step_a_fitted_view_is_at_fixes_the_zoom() {
    let (host, mut fixture) = open();
    // A picture of twice the pane's size on each axis fits it at 50%, a step of the list.
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    let twice = SizedTexture::new(egui::TextureId::Managed(1), pane.rect.size() * 2.0);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_original(twice);
    fixture.settle();
    assert_eq!(zoom_level(&fixture).as_deref(), Some("50%"), "the fitted view is at a step");
    assert_eq!(zoom_field(&host), serde_json::json!("fit"), "the panes fit");

    // The list's value is set to its fifth stop, 50%, as an assistive tool sets it.
    let select = fixture.by_label("Zoom Level").expect("the Zoom Level list");
    fixture.access(AccessActionKind::SetValue(4.0), &select).settle();
    assert_ne!(zoom_field(&host), serde_json::json!("fit"), "the pick leaves the fit for the step's fixed zoom");
    assert_eq!(zoom_level(&fixture).as_deref(), Some("50%"), "the list shows the step");
}
