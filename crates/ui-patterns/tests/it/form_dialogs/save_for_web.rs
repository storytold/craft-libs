//! Save for Web on a `DialogHost`: slice selection, palette edits and the animation clock.

use craft_behavior::{Mixed, PixelSize};
use craft_theme::{Size, Srgba};
use craft_ui::contract::{Bind, Role, SaveKey};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog};
use craft_ui::patterns::form_dialogs::{
    Animation, ColorTable, ColorTableEdit, ColorTableEvent, Dither, HostedSaveForWeb, MATTE_COLOR_KEY, OptimizeAnswer, PALETTE_COLOR_KEY,
    SAVE_PATH_KEY, SaveForWebDialog, SaveForWebOptions, TableMarks, TableOrder, WebFormat, WebMatte, WebMetadata, WebPane, WebPictures, WebPreset,
    WebPresetEvent, WebPreviewColor, WebSlice, WebSlices, WebVariant,
};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::access::{Declared, NodeKey};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, check_host_reset, pointer, trial};
use egui::load::SizedTexture;
use egui::{Key, Modifiers, Pos2, Rect, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// The seconds one Fixture frame adds to the clock.
const FRAME: f64 = 1.0 / 60.0;

/// The seconds the clock runs between the frame Play is pressed in and `playing` returning: the click's idle frame
/// and `idle(2)`.
const AFTER_PLAY: f64 = 3.0 * FRAME;

const IMAGE: PixelSize = PixelSize::new(200, 100);

/// The Original pane's accessible name for `IMAGE` named `poster.psd`.
const ORIGINAL_PANE: &str = "Original: Original, poster.psd  ·  200 × 100 px";

fn texture() -> SizedTexture {
    SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0))
}

/// Two side-by-side slices, 1 on the left half and 2 on the right.
fn slices() -> Vec<WebSlice> {
    [(1, 0.0), (2, 100.0)].into_iter().map(|(number, left)| WebSlice::new(number, Rect::from_min_size(pos2(left, 0.0), vec2(100.0, 100.0)))).collect()
}

/// A host running `web` every pass, in a room large enough for the dialog.
fn open(web: HostedSaveForWeb) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(web);
    fixture.settle();
    (host, fixture)
}

fn current(host: &Rc<RefCell<DialogHost>>) -> SaveForWebOptions {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().map(|web| web.current().clone()).expect("the dialog is open")
}

#[trial]
fn image_size_can_unlink_and_preserves_exact_pixels() {
    let document = PixelSize::new(8_001, 100);
    let mut preset_options = SaveForWebOptions::default();
    preset_options.format = WebFormat::Png24;
    let preset = WebPreset::new("PNG exact", preset_options);
    let (host, mut fixture) = open(HostedSaveForWeb::new("wide.psd", document, texture()).presets(vec![preset.clone()]));
    assert!(current(&host).constrain_proportions);

    let field = |fixture: &mut Fixture, label, value| {
        let field = fixture.by_label(label).expect("the size field");
        fixture.click(&field).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(value).key(Key::Tab, Modifiers::NONE).idle(4);
    };
    field(&mut fixture, "Width", "3601");
    assert_eq!(current(&host).percent, 45.01);

    let link = fixture.by_label("Constrain proportions").expect("the proportions check box");
    fixture.click(&link).idle(2);
    field(&mut fixture, "Height", "37");
    assert_eq!(current(&host).size, Some(PixelSize::new(3_601, 37)));

    let select = fixture.by_label("Preset").expect("the Preset list");
    fixture.click(&select).idle(2);
    let entry = fixture.by_label("PNG exact").expect("the preset entry");
    fixture.click(&entry).idle(4);
    let current = current(&host);
    assert!(preset.is_set_in(&current), "the preset remains selected after editing the size");
    assert!(!current.constrain_proportions);
    assert_eq!(current.size, Some(PixelSize::new(3_601, 37)));

    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    let wanted = web.wanted_variants();
    assert_eq!(wanted[0].request.options.size, Some(PixelSize::new(3_601, 37)));
    web.answer_path(SAVE_PATH_KEY, PathBuf::from("wide.png"));
    let result = web.confirm(fixture.ctx()).expect("Save returns the exact unlinked size");
    assert_eq!((result.width, result.height), (3_601, 37));
}

#[trial]
fn initial_exact_size_respects_save_for_webs_side_limit() {
    let mut options = SaveForWebOptions::default();
    options.size = Some(PixelSize::new(8_193, 0));
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    let normalized = Some(PixelSize::new(8_192, 1));

    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    let wanted = web.wanted_variants();
    assert_eq!(wanted[0].request.options.size, normalized);
    assert_eq!(web.current().size, normalized);
    let fields = web.json_fields().expect("the dialog fields");
    assert_eq!(fields["width"], 8_192);
    assert_eq!(fields["height"], 1);

    web.answer_path(SAVE_PATH_KEY, PathBuf::from("poster.jpg"));
    let result = web.confirm(fixture.ctx()).expect("Save returns the preview size");
    assert_eq!((result.width, result.height), (8_192, 1));
    assert_eq!(result.options.size, normalized);

    let input = serde_json::json!({ "width": 0, "height": 8_193 });
    web.set_json_field(fixture.ctx(), "size", input).expect("the automation accepts supplied dimensions");
    let result = web.confirm(fixture.ctx()).expect("Save uses the new dimensions before the next frame");
    assert_eq!((result.width, result.height), (1, 8_192));
    assert_eq!(result.options.size, Some(PixelSize::new(1, 8_192)));
}

#[trial]
fn bound_exact_size_matches_preview_size() {
    let mut options = SaveForWebOptions::default();
    options.size = Some(PixelSize::new(8_193, 0));
    let options = Rc::new(RefCell::new(options));
    let bound = Rc::clone(&options);
    let size = Rc::new(RefCell::new(None));
    let shown = Rc::clone(&size);
    let mut fixture = Fixture::new(move |ui| {
        let mut options = bound.borrow_mut();
        let output = SaveForWebDialog::new("poster.psd", IMAGE, WebPictures::new().original(texture()), Bind::bound(&mut *options)).show(ui);
        if let Some(variant) = output.wanted_variants.first() {
            *shown.borrow_mut() = Some((output.size, variant.request.options.size));
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(10);

    let expected = PixelSize::new(8_192, 1);
    assert_eq!(*size.borrow(), Some((expected, Some(expected))));
    assert_eq!(options.borrow().size, Some(expected));
}

/// Shows the pictures at 100% and clicks the point `at` of the Original pane's picture.
fn click_picture(fixture: &mut Fixture, at: Pos2) {
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    let origin = pane.rect.center() - vec2(IMAGE.width as f32 / 2.0, IMAGE.height as f32 / 2.0);
    fixture.click_at(origin + at.to_vec2()).idle(2);
}

/// Selects the Optimized pane with a click in its margin, beside the picture, where no slice lies. The Color Table
/// shows the selected pane's palette, and a slice click on the Original pane selects the Original pane.
fn select_optimized_pane(fixture: &mut Fixture) {
    let tree = fixture.tree();
    let pane = tree
        .keys()
        .into_iter()
        .find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with("Optimized: ")))
        .and_then(|key| fixture.target(key))
        .expect("the Optimized pane");
    fixture.click_at(pos2(pane.rect.left() + 4.0, pane.rect.center().y)).idle(2);
}

/// The default options as a GIF of `colors` colours.
fn gif(colors: u16) -> SaveForWebOptions {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Gif;
    options.colors = colors;
    options
}

/// The colours of the palette the shown encode reports.
const PALETTE: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];

/// Answers the encode with the given colours and selects the Optimized pane, which shows the Color Table.
fn show_palette_with(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, palette: &[[u8; 3]]) {
    let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::wanted_variants).expect("open");
    let revision = wanted.first().map_or(1, |want| want.request.revision);
    let variant = WebVariant::new(0, revision, texture(), 1000).colors(palette.len() as u16).palette(palette.to_vec());
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_variant(variant);
    fixture.settle();
    select_optimized_pane(fixture);
}

/// Answers the encode the dialog asked for with `PALETTE` and selects the Optimized pane, which shows the Color Table.
fn show_palette(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture) {
    show_palette_with(host, fixture, &PALETTE);
}

/// The colour table events the dialog filed since the last call.
fn table_events(host: &Rc<RefCell<DialogHost>>) -> Vec<(ColorTableEdit, Vec<[u8; 3]>)> {
    let events = host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::take_table_events).expect("the dialog is open");
    events.into_iter().map(|event: ColorTableEvent| (event.edit, event.colors)).collect()
}

/// Reports `colors` as the host's web-shifted colours.
fn report_web_shifted(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, colors: Vec<[u8; 3]>) {
    let mut marks = TableMarks::default();
    marks.web_shifted = Some(colors);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_marks(marks);
    fixture.settle();
}

/// Sets the Color Table's selection to the colours named by `hexes`.
fn select_table_colors(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, hexes: serde_json::Value) {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "colorSelection", hexes).unwrap();
    fixture.settle();
}

/// Every color of a full palette can be reached in a window narrower than the table's sixteen cells: they wrap inside it.
#[trial]
fn the_color_table_wraps_a_full_palette_in_a_narrow_window() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(256)));
    let palette: Vec<[u8; 3]> = (0..=255).map(|at| [at, 255 - at, 128]).collect();
    show_palette_with(&host, &mut fixture, &palette);
    let cell = |fixture: &Fixture, at: usize| {
        let [r, g, b] = palette[at];
        fixture.by_label(&format!("{at} #{r:02x}{g:02x}{b:02x}")).expect("a color cell").rect
    };
    let same_row = |a: Rect, b: Rect| (a.top() - b.top()).abs() < 0.5;
    assert!(same_row(cell(&fixture, 0), cell(&fixture, 15)), "sixteen cells share a row in a wide window");
    assert!(!same_row(cell(&fixture, 0), cell(&fixture, 16)), "and no more");

    let width = (cell(&fixture, 15).right() - cell(&fixture, 0).left()) * 0.8;
    fixture.window(Vec2::new(width, 1000.0)).settle();
    for at in 0..16 {
        let rect = cell(&fixture, at);
        assert!(rect.left() >= 0.0 && rect.right() <= width, "color {at} is inside the window: {rect:?}");
    }
}

#[trial]
fn the_web_shift_button_follows_the_selected_colors_reported_by_the_host() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8));
    let (host, mut fixture) = open(web);
    let set_web_shifted = |colors| {
        let mut marks = TableMarks::default();
        marks.web_shifted = Some(colors);
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_marks(marks);
    };
    set_web_shifted(Vec::new());
    let mut palette = PALETTE;
    let source = [220, 210, 196];
    palette[1] = source;
    show_palette_with(&host, &mut fixture, &palette);
    let cell = fixture.by_label("1 #dcd2c4").expect("the unshifted entry");
    fixture.click(&cell).settle();

    assert!(fixture.by_label("Unshift Colors").is_none(), "an unshifted selection offers Shift");
    let shift = fixture.by_label("Shift to Web Palette").expect("the Shift button");
    fixture.click(&shift).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::WebShift, vec![source])]);

    let shifted = [204, 204, 204];
    palette[1] = shifted;
    set_web_shifted(vec![shifted]);
    show_palette_with(&host, &mut fixture, &palette);
    let cell = fixture.by_label("1 #cccccc").expect("the shifted entry");
    fixture.click(&cell).settle();
    assert!(fixture.by_label("Shift to Web Palette").is_none(), "a shifted selection offers Unshift");
    let unshift = fixture.by_label("Unshift Colors").expect("the Unshift button");
    fixture.click(&unshift).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::Unshift, vec![shifted])]);

    // With a hand-shifted swatch in the selection, both web actions are still available.
    let hand_shifted = palette[2];
    let mut marks = TableMarks::default();
    marks.web_shifted = Some(vec![shifted]);
    marks.shifted = vec![([0x99, 0x88, 0x77], hand_shifted)];
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_marks(marks);
    fixture.settle();
    let set_selection = |fixture: &Fixture, colors| {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "colorSelection", colors).unwrap();
    };
    let unshift = fixture.by_label("Unshift Colors").expect("the shifted selection offers Unshift");
    fixture.access(AccessActionKind::Focus, &unshift).idle(1);
    set_selection(&fixture, serde_json::json!(["#cccccc", "#0000ff"]));
    fixture.settle();
    assert!(fixture.by_label("Shift to Web Palette").is_some(), "a mixed selection still offers Shift");
    let unshift = fixture.by_label("Unshift Colors").expect("a mixed selection also offers Unshift");
    assert_eq!(fixture.focused().map(NodeKey::of), Some(unshift.node), "Unshift keeps focus as Shift appears");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::Unshift, vec![shifted])]);
    assert_eq!(fixture.focused().map(NodeKey::of), Some(unshift.node), "Unshift keeps focus while the host still shows it");

    set_web_shifted(Vec::new());
    fixture.settle();
    assert!(fixture.by_label("Unshift Colors").is_none());
    let shift = fixture.by_label("Shift to Web Palette").expect("Shift stays in the toolbar");
    assert_eq!(fixture.focused().map(NodeKey::of), Some(shift.node), "keyboard focus stays in the palette toolbar");

    set_web_shifted(vec![shifted]);
    fixture.settle();
    let unshift = fixture.by_label("Unshift Colors").expect("mixed selection restored");
    fixture.access(AccessActionKind::Focus, &unshift).idle(1);
    set_selection(&fixture, serde_json::json!([]));
    fixture.settle();
    let menu = fixture.by_label("Color Table Menu").expect("the menu remains available");
    assert_eq!(fixture.focused().map(NodeKey::of), Some(menu.node), "clearing the selection keeps focus in the toolbar");

    set_web_shifted(Vec::new());
    set_selection(&fixture, serde_json::json!(["#cccccc"]));
    fixture.settle();
    let shift = fixture.by_label("Shift to Web Palette").expect("the unshifted selection offers Shift");
    fixture.access(AccessActionKind::Focus, &shift).idle(1);
    set_selection(&fixture, serde_json::json!([]));
    fixture.settle();
    let menu = fixture.by_label("Color Table Menu").expect("the menu remains available");
    assert_eq!(fixture.focused().map(NodeKey::of), Some(menu.node), "disabling a focused Shift keeps focus in the toolbar");
}

#[trial]
fn a_host_that_reports_no_web_shift_state_keeps_both_web_actions() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8));
    let (host, mut fixture) = open(web);
    show_palette(&host, &mut fixture);
    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000"]));
    assert!(fixture.by_label("Shift to Web Palette").is_some(), "Shift shows without the host's web-shift state");
    let unshift = fixture.by_label("Unshift Colors").expect("Unshift shows without the host's web-shift state");
    fixture.click(&unshift).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::Unshift, vec![[255, 0, 0]])], "Unshift sends the whole selection");
}

/// With `table_files`, the table menu's Save Color Table… and Load Color Table… file their events, with or without a
/// selection.
#[trial]
fn the_table_menu_files_save_and_load_color_table_for_a_host_that_offers_them() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).table_files();
    let (host, mut fixture) = open(web);
    show_palette(&host, &mut fixture);
    for selection in [serde_json::json!([]), serde_json::json!(["#ff0000", "#0000ff"])] {
        select_table_colors(&host, &mut fixture, selection);
        for (label, edit) in [("Save Color Table…", ColorTableEdit::Save), ("Load Color Table…", ColorTableEdit::Load)] {
            let menu = fixture.by_label("Color Table Menu").expect("the table menu button");
            fixture.click(&menu).settle();
            let item = fixture.by_label(label).unwrap_or_else(|| panic!("the menu lists {label}"));
            fixture.click(&item).settle();
            assert_eq!(table_events(&host), [(edit, Vec::new())], "{label} files its event independently of the selection");
        }
    }
}

/// A host that does not offer `table_files` has no Save Color Table… or Load Color Table… in the table menu.
#[trial]
fn the_table_menu_has_no_table_files_unless_the_host_offers_them() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8));
    let (host, mut fixture) = open(web);
    show_palette(&host, &mut fixture);
    let menu = fixture.by_label("Color Table Menu").expect("the table menu button");
    fixture.click(&menu).settle();
    assert!(fixture.by_label("Order: Hue").is_some(), "the menu is open");
    assert!(fixture.by_label("Save Color Table…").is_none());
    assert!(fixture.by_label("Load Color Table…").is_none());
}

/// Whether Output Settings… was pressed since the last call.
fn output_settings_pressed(host: &Rc<RefCell<DialogHost>>) -> bool {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::take_output_settings).expect("the dialog is open")
}

/// With `output_settings`, a click on Output Settings… and the automation field each report one press, and the dialog
/// stays open with its settings as they were.
#[trial]
fn output_settings_reports_each_press_once_for_a_host_that_offers_it() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).output_settings());
    let before = current(&host);
    assert!(!output_settings_pressed(&host), "nothing is pressed at opening");

    let button = fixture.by_label("Output Settings…").expect("the button");
    fixture.click(&button).settle();
    assert!(output_settings_pressed(&host), "the click is reported");
    assert!(!output_settings_pressed(&host), "the press is reported once");

    let set = |value: bool| {
        let fields = [("outputSettingsOpen".to_owned(), value.into())];
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_fields(fixture.ctx(), &fields)
    };
    set(true).expect("automation presses the button");
    set(false).expect_err("the field takes no press back");
    assert!(output_settings_pressed(&host), "the refused field keeps the press the host has not taken");
    assert_eq!(current(&host), before, "the settings are unchanged");
}

/// A refused batch of fields leaves the settings, the view, the tool, the slices' visibility, the table edits and the
/// Output Settings press as they were, at once and after the next pass.
#[trial]
fn a_refused_batch_of_fields_changes_nothing() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).output_settings().slices(slices()));
    let shown = || host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(|web| web.json_fields()).expect("the dialog's fields");
    let before = (current(&host), shown());
    assert_eq!((&before.1["tool"], &before.1["slicesVisible"]), (&serde_json::json!("hand"), &serde_json::json!(true)));
    let fields = serde_json::json!({
        "colors": 4, "view": "original", "path": "a.gif", "choice": "done", "outputSettingsOpen": true, "tool": "zoom", "slicesVisible": false
    });
    let mut fields: Vec<(String, serde_json::Value)> = fields.as_object().expect("an object").clone().into_iter().collect();
    fields.push(("quality".to_owned(), "bad".into()));
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_fields(fixture.ctx(), &fields).expect_err("a bad quality");
    assert_eq!((current(&host), shown()), before);
    fixture.idle(3);
    assert_eq!((current(&host), shown()), before, "the next pass finds nothing of the refused batch");
    assert!(pressed(&fixture, "Hand Tool"), "the strip still shows the tool");
    assert!(pressed(&fixture, "Toggle Slices Visibility"), "and the slices");
    assert_eq!(table_events(&host), [], "the refused color count restores no table");
    assert!(!output_settings_pressed(&host));
}

/// A host that does not offer `output_settings` has no Output Settings… button and no automation field for it.
#[trial]
fn output_settings_is_absent_unless_the_host_offers_it() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    assert!(fixture.by_label("Output Settings…").is_none());
    let set = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "outputSettingsOpen", true.into());
    assert!(set.is_err());
    assert!(!output_settings_pressed(&host));
}

/// A missing or failed encode supplies no table to save or replace, even for a host that offers file actions.
#[trial]
fn table_file_actions_are_absent_without_a_usable_palette() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).table_files();
    let (host, mut fixture) = open(web);
    select_optimized_pane(&mut fixture);
    assert!(fixture.by_label("Color Table Menu").is_none(), "no menu before the encode answers");
    let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").wanted_variants();
    let revision = wanted.first().map_or(1, |want| want.request.revision);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_variant(WebVariant::failed(0, revision, "Encoding failed"));
    fixture.settle();
    assert!(fixture.by_label("Restore Generated Table").is_some(), "the failure offers recovery");
    assert!(fixture.by_label("Color Table Menu").is_none(), "no menu for a failed encode");
    assert!(fixture.by_label("Save Color Table…").is_none());
    assert!(fixture.by_label("Load Color Table…").is_none());
    assert!(table_events(&host).is_empty(), "no file action was requested");
}

#[trial]
fn unshift_on_a_mixed_selection_leaves_the_colors_that_are_not_web_shifted() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8));
    let (host, mut fixture) = open(web);
    show_palette(&host, &mut fixture);
    report_web_shifted(&host, &mut fixture, vec![[0, 255, 0]]);
    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000", "#00ff00"]));
    let shift = fixture.by_label("Shift to Web Palette").expect("a mixed selection offers Shift");
    fixture.click(&shift).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::WebShift, vec![[255, 0, 0], [0, 255, 0]])], "Shift sends the whole selection");
    let unshift = fixture.by_label("Unshift Colors").expect("a mixed selection offers Unshift");
    fixture.click(&unshift).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::Unshift, vec![[0, 255, 0]])], "Unshift sends only the web-shifted colour");
}

#[trial]
fn a_focused_unshift_that_goes_away_hands_focus_to_shift() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8));
    let (host, mut fixture) = open(web);
    show_palette(&host, &mut fixture);
    report_web_shifted(&host, &mut fixture, vec![[255, 0, 0]]);
    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000"]));
    assert!(fixture.by_label("Shift to Web Palette").is_none(), "a web-shifted selection offers Unshift alone");
    let unshift = fixture.by_label("Unshift Colors").expect("the Unshift button");
    fixture.access(AccessActionKind::Focus, &unshift).idle(1);
    report_web_shifted(&host, &mut fixture, Vec::new());
    assert!(fixture.by_label("Unshift Colors").is_none(), "an unshifted selection offers Shift alone");
    let shift = fixture.by_label("Shift to Web Palette").expect("the Shift button");
    assert_eq!(fixture.focused().map(NodeKey::of), Some(shift.node), "focus moves to Shift");
}

#[trial]
fn a_slice_warning_appears_once_below_the_preview_captions() {
    let warning = "5 stored slices past the first 10000 were ignored";
    let web = || HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices());
    let (_, normal) = open(web());
    assert!(!normal.texts().iter().any(|run| run.text == warning));

    let (_, mut overflow) = open(web().slice_warning(Some(warning.into())));
    let four_up = overflow.by_label("4-Up").expect("the 4-Up view");
    overflow.click(&four_up).idle(4);
    let notices = overflow.texts().iter().filter(|run| run.text == warning).collect::<Vec<_>>();
    assert_eq!(notices.len(), 1, "the dialog shows one warning before Save is pressed");
    let captions = overflow.texts().iter().filter(|run| run.text == "Encoding").collect::<Vec<_>>();
    assert_eq!(captions.len(), 3, "the three encoded preview captions");
    assert!(captions.iter().all(|caption| notices[0].rect.top() >= caption.rect.bottom()), "the warning follows both rows");
}

#[trial]
fn slices_and_palette_edits_follow_the_settings() {
    let start = gif(8);
    let preset = WebPreset::new("GIF 16", gif(16));
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(start).slices(slices()).presets(vec![preset]);
    let (host, mut fixture) = open(web);
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();

    // A click selects one slice; Shift adds and removes.
    click_picture(&mut fixture, pos2(50.0, 50.0));
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1]), "a click selects the slice under it");
    fixture.hold(Modifiers::SHIFT);
    click_picture(&mut fixture, pos2(150.0, 50.0));
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1, 2]), "Shift adds a slice");
    // A second click at one point inside the double-click time is a double click, which the pane does not report.
    fixture.advance(1.0);
    click_picture(&mut fixture, pos2(150.0, 50.0));
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1]), "Shift on a selected slice removes it");
    fixture.advance(1.0);
    click_picture(&mut fixture, pos2(150.0, 50.0));
    fixture.hold(Modifiers::NONE);

    // An answered swatch is a Shift event on its colour; a setting that leaves the palette alone files nothing, and a
    // colour-count change restores the generated table.
    show_palette(&host, &mut fixture);
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1, 2]), "a click beside the picture leaves the slices");
    let cell = fixture.by_label("1 #00ff00").expect("the Color Table lists the palette");
    fixture.click(&cell).key(Key::Enter, Modifiers::NONE).settle();
    let (id, request) = host.borrow_mut().take_color_request().expect("opening a cell asks for its colour");
    assert_eq!(request.key, PALETTE_COLOR_KEY);
    host.borrow_mut().answer_color(id, PALETTE_COLOR_KEY, Srgba::rgb(1.0, 0.0, 1.0));
    fixture.settle();
    let shift = (ColorTableEdit::Shift([255, 0, 255]), vec![[0, 255, 0]]);
    assert_eq!(table_events(&host), vec![shift], "the answer shifts the opened entry's colour");

    let interlaced = fixture.by_label("Interlaced").expect("the Interlaced check box");
    fixture.click(&interlaced).settle();
    assert!(table_events(&host).is_empty(), "a setting that leaves the palette alone files no table event");
    let colors = fixture.by_label("Colors").expect("the Colors field");
    fixture.click(&colors).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(current(&host).colors, 9, "the colour count changed");
    let restore = (ColorTableEdit::Restore, Vec::new());
    assert_eq!(table_events(&host), vec![restore], "a colour-count change restores the generated table");

    // A preset pick keeps the slices.
    let select = fixture.by_label("Preset").expect("the Preset list");
    fixture.click(&select).settle();
    let entry = fixture.by_label("GIF 16").expect("the preset entry");
    fixture.click(&entry).settle();
    let after = current(&host);
    assert_eq!(after.colors, 16, "the preset applied");
    assert_eq!(after.slices, WebSlices::Selected(vec![1, 2]), "a preset keeps the slices");
    let picked = [(ColorTableEdit::Restore, Vec::new()), (ColorTableEdit::Preset("GIF 16".into()), Vec::new())];
    assert_eq!(table_events(&host), picked, "the pick names its preset after the generated table is restored");

    // Save answers the selection in the order it was made.
    let save = fixture.by_label("Save…").expect("the Save button");
    fixture.click(&save).settle();
    let request = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::pick_path).expect("Save asks for a path");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_path(request.key.clone(), PathBuf::from("/tmp/poster.gif"));
    fixture.settle();
    let result = host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("the path finishes the dialog");
    assert_eq!(result.options.slices, WebSlices::Selected(vec![1, 2]), "Save answers the selected slices");
}

/// A preset set by automation files its event in the order of the fields, with the same palette settings too, and a refused
/// batch files none. The events that the host has not taken come with the result.
#[trial]
fn a_preset_set_by_automation_is_named_in_the_table_events() {
    let presets = vec![WebPreset::new("GIF 8", gif(8)), WebPreset::new("GIF 16", gif(16))];
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).presets(presets));
    let set = |fields: &[(&str, serde_json::Value)]| {
        let fields: Vec<(String, serde_json::Value)> = fields.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_fields(fixture.ctx(), &fields)
    };
    let preset = |name: &str| (ColorTableEdit::Preset(name.to_owned()), Vec::new());
    let restore = || (ColorTableEdit::Restore, Vec::new());

    set(&[("preset", "GIF 8".into())]).expect("the preset is listed");
    assert_eq!(table_events(&host), [preset("GIF 8")], "the palette settings stay, so nothing is restored first");
    set(&[("preset", "GIF 16".into()), ("quality", "bad".into())]).expect_err("a bad quality");
    assert!(table_events(&host).is_empty(), "a refused batch names no preset");
    set(&[("preset", "GIF 16".into()), ("colors", 4.into())]).expect("both fields are valid");
    assert_eq!(table_events(&host), [restore(), preset("GIF 16"), restore()], "the later color count restores the table again");

    set(&[("preset", "GIF 16".into()), ("choice", "done".into())]).expect("both fields are valid");
    let result = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").confirm(fixture.ctx()).expect("Done answers at once");
    let left: Vec<_> = result.table_events.into_iter().map(|event| (event.edit, event.colors)).collect();
    assert_eq!(left, [restore(), preset("GIF 16")], "the result has the events the host did not take");
    assert!(table_events(&host).is_empty(), "each event is given once");
}

/// A Reset restores the settings. The view, the frame, the download speed and the destination stay. With the number of
/// colors it restores the generated table, once, whether the host resets the dialog or its button does.
#[trial]
fn a_reset_restores_the_settings_and_the_generated_table_once() {
    check_host_reset(|_| HostedSaveForWeb::new("poster.psd", IMAGE, texture()), &[("quality", 40.into()), ("format", "gif".into())]);

    let kept: [(&str, serde_json::Value); 4] =
        [("view", "original".into()), ("frame", 2.into()), ("kbps", 256.0.into()), ("path", "/tmp/poster.gif".into())];
    for pressed in [false, true] {
        let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).animation(Animation::new(4, 10.0));
        let (host, mut fixture) = open(web);
        let ctx = fixture.ctx().clone();
        let id = host.borrow().open_dialogs()[0].id;
        for (field, value) in &kept {
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value.clone()), Ok(()), "{field} is taken");
        }
        assert!(!host.borrow().can_reset_by_id(id), "pressed {pressed}: none of these is a setting");
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "colors", 16.into()), Ok(()));
        fixture.idle(4);
        assert_eq!(table_events(&host), [(ColorTableEdit::Restore, Vec::new())], "pressed {pressed}: the set restores the table");

        if pressed {
            fixture.hold(Modifiers::ALT).idle(2);
            let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
            fixture.click(&reset).idle(4);
            fixture.hold(Modifiers::NONE);
        } else {
            assert!(host.borrow_mut().reset_by_id(&ctx, id), "the number of colors is reset");
        }
        fixture.idle(4);
        assert_eq!(current(&host).colors, 8, "pressed {pressed}: the number of colors is back");
        assert_eq!(table_events(&host), [(ColorTableEdit::Restore, Vec::new())], "pressed {pressed}: so is the table, once");
        let shown = super::hosted::listed(&host, id);
        for (field, value) in &kept {
            assert_eq!(&shown[*field], value, "pressed {pressed}: {field} stays");
        }
    }
}

#[trial]
fn a_reset_applies_a_waiting_table_color_only_when_the_reduction_stays() {
    let shift = (ColorTableEdit::Shift([255, 0, 255]), vec![[0, 255, 0]]);
    let restore = (ColorTableEdit::Restore, Vec::new());
    // Where the list has Custom, an applied color would pick that table, so a Reset drops it either way. In a dialog that
    // opened with Custom the color picks nothing.
    for (custom, table, field, value, expected) in [
        (false, ColorTable::Selective, "interlaced", serde_json::Value::from(true), vec![shift.clone()]),
        (false, ColorTable::Selective, "colors", 16.into(), vec![restore.clone()]),
        (true, ColorTable::Selective, "interlaced", true.into(), Vec::new()),
        (true, ColorTable::Selective, "colors", 16.into(), vec![restore]),
        (true, ColorTable::Custom, "interlaced", true.into(), vec![shift]),
    ] {
        let mut options = gif(8);
        options.color_table = table;
        let mut web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options);
        if custom {
            web = web.color_tables(vec![ColorTable::Selective, ColorTable::Adaptive, ColorTable::Custom]);
        }
        let (host, mut fixture) = open(web);
        let opening = current(&host);
        show_palette(&host, &mut fixture);
        let cell = fixture.by_label("1 #00ff00").expect("the Color Table lists the palette");
        fixture.click(&cell).key(Key::Enter, Modifiers::NONE).idle(4);
        let (id, request) = host.borrow_mut().take_color_request().expect("opening a cell asks for its color");
        assert_eq!(request.key, PALETTE_COLOR_KEY);
        assert_eq!(host.borrow_mut().set_json_field(fixture.ctx(), id, field, value), Ok(()));
        let _ = table_events(&host);

        host.borrow_mut().answer_color(id, PALETTE_COLOR_KEY, Srgba::rgb(1.0, 0.0, 1.0));
        assert!(host.borrow().can_reset_by_id(id), "{field}: the setting changed");
        assert!(host.borrow_mut().reset_by_id(fixture.ctx(), id), "{field}: Reset restores the setting");
        fixture.idle(4);
        let case = format!("{field}, {table:?}, Custom listed {custom}");
        assert_eq!(table_events(&host), expected, "{case}: the table edits that Reset leaves");
        assert_eq!(current(&host), opening, "{case}: the restored settings stay");
        assert!(!host.borrow().can_reset_by_id(id), "{case}: nothing is left to reset");
    }
}

#[trial]
fn a_reset_closes_optimize_without_applying_its_waiting_settings_or_showing_a_result() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).optimize());
    let ctx = fixture.ctx().clone();
    let id = host.borrow().get::<HostedSaveForWeb>().expect("the dialog is open").id();
    let opening = current(&host);
    let mut found = opening.clone();
    found.quality = opening.quality + 10;
    let answer = OptimizeAnswer::new(Some(found.clone()), 317, 519, true);
    let give_answer = || host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").answer_optimize(Ok(answer.clone()));
    let units = Env::of_root(&ctx).units();
    let (size, target) = (units.file_size(answer.bytes), units.file_size(answer.target_bytes));
    let result_shows = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text.contains(&size) && text.text.contains(&target));

    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "quality", (opening.quality - 10).into()), Ok(()));
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "optimizeOpen", true.into()), Ok(()));
    fixture.idle(4);
    let rows_open =
        || host.borrow().get::<HostedSaveForWeb>().and_then(StackDialog::json_fields).is_some_and(|fields| fields.get("optimizeK").is_some());
    assert!(rows_open(), "the Optimize rows are open while the answer waits");
    give_answer();
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "Reset restores the opening settings");
    fixture.idle(4);
    assert_eq!(current(&host), opening, "the waiting answer leaves the restored settings");
    assert!(!host.borrow().can_reset_by_id(id), "nothing is left to reset");
    assert!(!rows_open(), "the waiting answer closes the Optimize rows");
    assert!(!result_shows(&fixture), "the waiting answer shows no result line");

    give_answer();
    fixture.idle(4);
    assert_eq!(current(&host), found, "the answer after Reset applies its settings");
    assert!(result_shows(&fixture), "the answer after Reset shows its result line");
}

/// The footer's Reset files the `Restore` of the generated table in the pass in which it restores the number of colors, so an
/// OK right after that pass answers with both.
#[trial]
fn the_footer_reset_restores_the_generated_table_in_the_same_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    let notes = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::clone(&host);
    let observed = Rc::clone(&notes);
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        observed.borrow_mut().push((current(&shown).colors, table_events(&shown)));
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).settle();

    assert_eq!(host.borrow_mut().set_json_field(fixture.ctx(), id, "colors", 16.into()), Ok(()));
    fixture.hold(Modifiers::ALT).idle(4);
    notes.borrow_mut().clear();
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(4);

    let restored: Vec<_> = notes.take().into_iter().skip_while(|(colors, _)| *colors == 16).take(2).collect();
    let expected = [(8, vec![(ColorTableEdit::Restore, Vec::new())]), (8, Vec::new())];
    assert_eq!(restored, expected, "the pass of the Reset has the event, and the next pass has none");
}

/// The dialog opens with the settings it remembers in place of the app's, so a Reset of the host restores those, before the
/// first pass too.
#[trial]
fn a_reset_of_the_host_restores_the_remembered_settings() {
    let remembering = || HostedSaveForWeb::new("poster.psd", IMAGE, texture()).remember(SaveKey::new("test.web.reset"));
    for passes in [0, 4] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = super::hosted::fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(remembering());
        for (field, value) in [("format", "gif".into()), ("colors", 16.into()), ("choice", serde_json::Value::from("done"))] {
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{field} is taken");
        }
        assert!(host.borrow_mut().confirm::<HostedSaveForWeb>(&ctx), "Done answers at once");
        host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("the settings").remember(&ctx);

        let id = host.borrow_mut().open(remembering());
        fixture.idle(passes);
        let shown = super::hosted::listed(&host, id);
        assert!(host.borrow_mut().set_json_field(&ctx, id, "colors", "many".into()).is_err(), "a text is no number of colors");
        assert_eq!(super::hosted::listed(&host, id), shown, "after {passes} passes: the refused number leaves every field");
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "colors", 4.into()), Ok(()));
        assert!(host.borrow_mut().reset_by_id(&ctx, id), "after {passes} passes the number of colors is reset");
        fixture.idle(4);
        let restored = current(&host);
        assert_eq!((restored.format, restored.colors), (WebFormat::Gif, 16), "after {passes} passes: the remembered settings");
    }
}

/// A dialog without the preview color list opens with the colors of the display, whatever a dialog with the list
/// remembered, and a Reset restores those. A dialog with the list opens with the remembered choice.
#[trial]
fn a_remembered_preview_color_is_left_out_of_a_dialog_without_its_list() {
    let opened = |lists: bool| {
        let dialog = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).remember(SaveKey::new("test.web.previewColor"));
        if lists { dialog.preview_color() } else { dialog }
    };
    let mut macintosh = gif(16);
    macintosh.preview_color = WebPreviewColor::LegacyMacintosh;
    for (lists, color) in [(true, WebPreviewColor::LegacyMacintosh), (false, WebPreviewColor::MonitorColor)] {
        for passes in [0, 4] {
            let case = format!("the list shows {lists}, after {passes} passes");
            let host = Rc::new(RefCell::new(DialogHost::new()));
            let mut fixture = super::hosted::fixture(&host);
            let ctx = fixture.ctx().clone();
            let id = host.borrow_mut().open(opened(true).options(macintosh.clone()));
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "choice", "done".into()), Ok(()), "{case}: Done is taken");
            assert!(host.borrow_mut().confirm::<HostedSaveForWeb>(&ctx), "{case}: Done answers at once");
            host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("the settings").remember(&ctx);

            let id = host.borrow_mut().open(opened(lists));
            fixture.idle(passes);
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "colors", 4.into()), Ok(()), "{case}: the number of colors is taken");
            assert_eq!(current(&host).preview_color, color, "{case}: the choice the dialog opened with");
            assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: the number of colors is reset");
            fixture.idle(4);
            assert_eq!(current(&host).preview_color, color, "{case}: the choice after the Reset");
            assert!(!host.borrow().can_reset_by_id(id), "{case}: nothing is left to reset");
        }
    }
}

/// A remembered Foreground Color matte stands for the foreground color of the app that opens the dialog next. Done before
/// the first pass answers with that color, and a Reset restores it also when a field was set before the first pass.
#[trial]
fn a_remembered_foreground_matte_takes_the_color_of_the_app_that_opens_the_dialog() {
    let opened_over = |foreground| {
        HostedSaveForWeb::new("poster.psd", IMAGE, texture()).matte_colors(foreground, [4, 5, 6]).remember(SaveKey::new("test.web.matte"))
    };
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = super::hosted::fixture(&host);
    let ctx = fixture.ctx().clone();
    let set = |id, field: &str, value: serde_json::Value| {
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{field} is taken");
    };
    let done = |id| {
        set(id, "choice", "done".into());
        assert!(host.borrow_mut().confirm::<HostedSaveForWeb>(&ctx), "Done answers at once");
        host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("the settings")
    };
    let id = host.borrow_mut().open(opened_over([200, 0, 0]));
    set(id, "matteKind", "foreground".into());
    done(id).remember(&ctx);

    let id = host.borrow_mut().open(opened_over([10, 20, 30]));
    assert_eq!(done(id).options.matte_color(), Some([10, 20, 30]), "Done before the first pass answers with this app's color");

    let id = host.borrow_mut().open(opened_over([10, 20, 30]));
    set(id, "colors", 4.into());
    fixture.idle(4);
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the number of colors is reset");
    assert_eq!(current(&host).matte_color(), Some([10, 20, 30]), "the Reset restores this app's color at once");
    fixture.idle(4);
    assert!(!host.borrow().can_reset_by_id(id), "the restored settings are the ones that Reset restores");
}

/// Save… asks for a file name in the current format. The format stays fixed through automation and Alt leaves Cancel in
/// the footer while the request is out. After cancellation, the footer's Reset restores the opening format.
#[trial]
fn the_format_stays_while_the_save_request_is_out() {
    let mut png = SaveForWebOptions::default();
    png.format = WebFormat::Png24;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).presets(vec![WebPreset::new("PNG", png)]));
    let ctx = fixture.ctx().clone();
    let id = host.borrow().open_dialogs()[0].id;
    let opening = current(&host).format;
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "format", "gif".into()), Ok(()));
    fixture.idle(4);
    let asks_for_a_name = || {
        assert!(!host.borrow_mut().confirm::<HostedSaveForWeb>(&ctx), "OK waits for the file name");
        let request = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::pick_path).expect("OK asks for a file name");
        assert_eq!(request.file_name.as_deref(), Some("poster.gif"));
        request.key
    };
    let keeps_the_format = |when: &str| {
        assert!(!host.borrow().can_reset_by_id(id), "{when}: there is nothing to reset");
        assert!(!host.borrow_mut().reset_by_id(&ctx, id), "{when}: Reset restores nothing");
        for (field, value) in [("format", "png24"), ("preset", "PNG")] {
            assert!(host.borrow_mut().set_json_field(&ctx, id, field, value.into()).is_err(), "{when}: {field} sets no other format");
        }
        assert_eq!(current(&host).format, WebFormat::Gif, "{when}: the format stays");
    };
    let reset = |fixture: &mut Fixture| {
        fixture.hold(Modifiers::ALT).idle(2);
        let button = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
        fixture.click(&button).idle(4);
        fixture.hold(Modifiers::NONE).idle(4);
    };
    asks_for_a_name();
    keeps_the_format("while the request is out");
    fixture.idle(4);
    fixture.hold(Modifiers::ALT).idle(2);
    assert!(fixture.by_label("Reset").is_none(), "Alt offers no Reset while the request is out");
    assert!(fixture.by_label("Cancel").is_some(), "Alt leaves Cancel in the footer");
    fixture.hold(Modifiers::NONE).idle(4);
    assert_eq!(current(&host).format, WebFormat::Gif, "the requested format stays");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").cancel_requests();
    fixture.idle(4);
    assert!(host.borrow().can_reset_by_id(id), "the canceled request leaves the format to reset");
    reset(&mut fixture);
    assert_eq!(current(&host).format, opening, "after the cancel, the footer's Reset restores the opening format");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "format", "gif".into()), Ok(()));
    fixture.idle(4);

    let key = asks_for_a_name();
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").answer_path(key, PathBuf::from("/tmp/poster.gif"));
    keeps_the_format("until a pass takes the answer");
    fixture.idle(6);
    let saved = host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("the answered path finishes the dialog");
    assert_eq!((saved.options.format, saved.path), (WebFormat::Gif, Some(PathBuf::from("/tmp/poster.gif"))));
}

/// The Preset row names the chosen preset and each pick requests a fresh encode, even with equal settings.
#[trial]
fn the_preset_row_names_the_picked_preset_of_two_with_the_same_settings() {
    let presets = vec![WebPreset::new("Warm", gif(8)), WebPreset::new("Cool", gif(8))];
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).presets(presets.clone()));
    let shown = |fixture: &Fixture| ["Warm", "Cool"].map(|name| fixture.texts().iter().any(|run| run.text == name));
    let wanted = || {
        let mut wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").wanted_variants();
        assert_eq!(wanted.len(), 1, "the dialog requests one encode");
        let variant = wanted.pop().expect("the optimized pane");
        assert_eq!(variant.index, 0);
        variant.request
    };
    let initial = wanted();
    assert_eq!(shown(&fixture), [true, false], "no pick: the first preset with the settings");
    let select = fixture.by_label("Preset").expect("the Preset list");
    fixture.click(&select).settle();
    let entry = fixture.by_label("Cool").expect("the preset entry");
    fixture.click(&entry).advance(1.0).settle();
    assert_eq!(shown(&fixture), [false, true], "the picked preset");
    let manual = wanted();
    assert_eq!(manual.options, initial.options);
    assert!(manual.revision > initial.revision, "a manual pick requests a new revision");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "preset", "Warm".into()).unwrap();
    fixture.settle();
    assert_eq!(shown(&fixture), [true, false], "the preset set by automation");
    let automated = wanted();
    assert_eq!(automated.options, manual.options);
    assert!(automated.revision > manual.revision, "an automated pick requests a new revision");
    for (field, value) in [("preset", serde_json::Value::from("Cool")), ("colors", 9.into()), ("colors", 8.into())] {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), field, value).unwrap();
    }
    fixture.settle();
    assert_eq!(shown(&fixture), [true, false], "a change of the color count drops the table of the picked preset, and its name");

    let pick_cool = |fixture: &mut Fixture| {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "preset", "Cool".into()).unwrap();
        fixture.settle();
        assert_eq!(shown(fixture), [false, true], "Cool is the picked preset");
    };
    pick_cool(&mut fixture);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_presets(vec![WebPreset::new("Warm", gif(8))]);
    fixture.settle();
    assert_eq!(shown(&fixture), [true, false], "the picked preset is absent");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_presets(presets);
    fixture.settle();
    assert_eq!(shown(&fixture), [true, false], "a preset with the same name does not inherit the pick");

    select_optimized_pane(&mut fixture);
    pick_cool(&mut fixture);
    let fresh = wanted();
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_variant(WebVariant::failed(0, automated.revision, "Encoding failed"));
    fixture.settle();
    assert!(fixture.by_label("Restore Generated Table").is_none(), "the dialog drops an answer for an older revision");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_variant(WebVariant::failed(0, fresh.revision, "Encoding failed"));
    fixture.settle();
    let restore = fixture.by_label("Restore Generated Table").expect("the failure offers recovery");
    fixture.click(&restore).settle();
    assert_eq!(shown(&fixture), [true, false], "restoring the generated table clears the pick");
}

/// The Preset row goes on naming a picked preset that is renamed: by its old name until the host lists the new one.
#[trial]
fn a_renamed_preset_stays_the_picked_one_of_two_with_the_same_settings() {
    let presets = vec![WebPreset::new("Warm", gif(8)), WebPreset::new("Cool", gif(8))];
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).presets(presets));
    let shown = |fixture: &Fixture| ["Warm", "Cool", "Cold"].map(|name| fixture.texts().iter().any(|run| run.text == name));
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "preset", "Cool".into()).unwrap();
    fixture.settle();
    assert_eq!(shown(&fixture), [false, true, false], "the picked preset");

    let picker = fixture.by_label("Preset").expect("the Preset list");
    fixture.access(AccessActionKind::Focus, &picker).settle();
    fixture.key(Key::F2, Modifiers::NONE).settle();
    fixture.type_text("Cold").settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let events = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").take_preset_events();
    assert!(matches!(events.as_slice(), [WebPresetEvent::Renamed { from, to, .. }] if from == "Cool" && to == "Cold"), "{events:?}");
    assert_eq!(shown(&fixture), [false, true, false], "the host has not renamed the preset yet");

    let renamed = vec![WebPreset::new("Warm", gif(8)), WebPreset::new("Cold", gif(8))];
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_presets(renamed);
    fixture.settle();
    assert_eq!(shown(&fixture), [false, false, true], "the pick follows the new name");
}

/// A preset with equal settings clears a pending variant selection that would restore the generated table.
#[trial]
fn a_preset_with_the_same_settings_drops_the_pending_variant() {
    let (host, mut fixture) = ready_four_up(WebFormat::Png24);
    let options = current(&host);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_presets(vec![WebPreset::new("Same", options)]);
    fixture.settle();
    assert!(table_events(&host).is_empty(), "opening the dialog and switching to 4-Up file no table events");
    let pane = variant_target(&fixture, "Optimized 3: ");
    fixture.click(&pane);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "preset", "Same".into()).unwrap();
    fixture.advance(1.0).settle();
    assert_eq!(current(&host).format, WebFormat::Png24, "the variant is not adopted");
    assert_eq!(table_events(&host), [(ColorTableEdit::Preset("Same".into()), Vec::new())]);
}

/// A Reset of the host clears a pending variant selection, also when it changes no setting.
#[trial]
fn a_reset_drops_the_pending_variant() {
    let (host, mut fixture) = ready_four_up(WebFormat::Png24);
    let id = host.borrow().get::<HostedSaveForWeb>().expect("the dialog is open").id();
    let opening = current(&host);
    let pane = variant_target(&fixture, "Optimized 3: ");
    fixture.click(&pane);
    assert_eq!(current(&host), opening, "the click waits for a second one");
    assert!(host.borrow_mut().reset_by_id(fixture.ctx(), id), "the dialog has a Reset");
    fixture.advance(1.0).settle();
    assert_eq!(current(&host), opening, "the variant is not adopted");
    assert!(!host.borrow().can_reset_by_id(id), "nothing is left to reset");
}

#[trial]
fn a_save_or_done_that_waits_for_a_picked_variant_has_no_reset() {
    for (choice, footer) in [("save", Some("Save…")), ("done", Some("Done")), ("save", None), ("done", None)] {
        let source = if footer.is_some() { "footer" } else { "automation" };
        let case = format!("{choice} through {source}");
        let (host, mut fixture) = ready_four_up(WebFormat::Png24);
        let id = host.borrow().get::<HostedSaveForWeb>().unwrap_or_else(|| panic!("The dialog is open ({case}).")).id();
        assert_eq!(host.borrow_mut().set_json_field(fixture.ctx(), id, "interlaced", true.into()), Ok(()), "PNG-24 accepts interlacing ({case}).");
        fixture.settle();
        encode_panes(&host);
        fixture.advance(1.0).settle();
        assert!(host.borrow().can_reset_by_id(id), "The edited setting can be reset ({case}).");

        let pane = variant_target(&fixture, "Optimized 3: ");
        if let Some(label) = footer {
            let button = fixture.by_label(label).unwrap_or_else(|| panic!("The footer button is shown ({case})."));
            fixture.click(&pane).click(&button);
        } else {
            fixture.click(&pane);
            let mut host = host.borrow_mut();
            assert_eq!(host.set_json_field(fixture.ctx(), id, "choice", choice.into()), Ok(()), "The finish action is set ({case}).");
            assert!(!host.confirm_by_id(fixture.ctx(), id), "Confirmation waits for the variant ({case}).");
            assert_eq!(host.held_state(id), Some(craft_ui::dialog::HeldOk::Waiting), "The host reports a waiting confirmation ({case}).");
        }

        let before_reset = current(&host);
        assert!(!host.borrow().can_reset_by_id(id), "Reset is unavailable while the finish action waits ({case}).");
        assert!(!host.borrow_mut().reset_by_id(fixture.ctx(), id), "The host refuses Reset ({case}).");
        assert_eq!(current(&host), before_reset, "The refused Reset preserves the settings ({case}).");

        fixture.advance(1.0).settle();
        let mut host = host.borrow_mut();
        if choice == "save" {
            let path = host.get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::pick_path);
            assert_eq!(path.as_ref().and_then(|path| path.file_name.as_deref()), Some("poster.gif"), "Save proposes a GIF file name ({case}).");
        } else {
            assert!(host.get::<HostedSaveForWeb>().is_none(), "Done closes the dialog ({case}).");
            let result = host.take::<HostedSaveForWeb>().and_then(DialogResult::ok).unwrap_or_else(|| panic!("Done returns a result ({case})."));
            assert_eq!(result.options.format, WebFormat::Gif, "Done uses the selected variant's format ({case}).");
            assert!(result.path.is_none(), "Done returns no path ({case}).");
        }
    }
}

/// GIF and PNG-8 with Transparency show the Transparency Dither list, and its amount only for Diffusion; settings saved
/// before the list existed read as no transparency dither at 100 %.
#[trial]
fn the_transparency_dither_rows_follow_the_format_and_the_method() {
    let mut start = gif(8);
    start.dither = Dither::None;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(start));
    assert_eq!((current(&host).transparency_dither, current(&host).transparency_dither_amount), (Dither::None, 100), "no dither by default");
    assert!(fixture.by_label("Transparency Dither").is_some(), "GIF with Transparency shows the list");
    assert!(fixture.by_label("Transparency Amount").is_none(), "no amount without Diffusion");

    let select = fixture.by_label("Transparency Dither").expect("the Transparency Dither list");
    fixture.click(&select).settle();
    let entry = fixture.by_label("Diffusion").expect("the Diffusion entry");
    fixture.click(&entry).settle();
    assert_eq!(current(&host).transparency_dither, Dither::Diffusion, "the pick is the setting");
    assert!(fixture.by_label("Transparency Amount").is_some(), "Diffusion shows its amount");

    let transparency = fixture.by_label("Transparency").expect("the Transparency check box");
    fixture.click(&transparency).settle();
    assert!(!current(&host).transparency, "Transparency is off");
    assert!(fixture.by_label("Transparency Dither").is_none(), "without Transparency the list is hidden");
    assert!(fixture.by_label("Transparency Amount").is_none(), "and so is the amount");

    let mut png = SaveForWebOptions::default();
    png.format = WebFormat::Png24;
    png.transparency_dither = Dither::Diffusion;
    let (_host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png));
    assert!(fixture.by_label("Transparency Dither").is_none(), "PNG-24 has no transparency dither");

    let mut saved = serde_json::to_value(SaveForWebOptions::default()).expect("the options serialize");
    let object = saved.as_object_mut().expect("an object");
    assert_eq!((object.remove("transparencyDither"), object.remove("transparencyDitherAmount")), (Some("none".into()), Some(100.into())));
    let read: SaveForWebOptions = serde_json::from_value(saved).expect("older settings read");
    assert_eq!((read.transparency_dither, read.transparency_dither_amount), (Dither::None, 100), "older settings take the defaults");
}

/// The access node of `role` named `label`, with its key.
fn named_node(fixture: &Fixture, role: egui::accesskit::Role, label: &str) -> (NodeKey, egui::accesskit::Node) {
    fixture
        .tree()
        .update()
        .nodes
        .iter()
        .find(|(_, node)| node.role() == role && node.label() == Some(label))
        .map(|(id, node)| (NodeKey::from_raw(id.0), node.clone()))
        .unwrap_or_else(|| panic!("no {role:?} named {label}"))
}

/// Picks `entry` in the list named `list`.
fn pick(fixture: &mut Fixture, list: &str, entry: &str) {
    let (key, _) = named_node(fixture, egui::accesskit::Role::ComboBox, list);
    let select = fixture.target(key).expect("the list is on screen");
    fixture.click(&select).settle();
    let item = fixture.by_label(entry).unwrap_or_else(|| panic!("the {entry} entry"));
    fixture.click(&item).settle();
}

/// The Colors field: its number, and whether it paints the Auto word.
fn colors_field(fixture: &Fixture) -> (Option<f64>, bool) {
    let (key, node) = named_node(fixture, egui::accesskit::Role::SpinButton, "Colors");
    let field = fixture.target(key).expect("the Colors field is on screen");
    let auto = fixture.texts().iter().any(|run| run.text == "Auto" && field.rect.contains(run.rect.center()));
    (node.numeric_value(), auto)
}

/// photocraft#26478: picking the Restrictive table makes the color count automatic, so Colors reads Auto instead of a
/// number; a typed count shows again, and a cleared field is Auto again. The other tables keep their count. Settings
/// saved before the option existed keep a count.
#[trial]
fn restrictive_makes_the_color_count_automatic() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(64)));
    fixture.record_paint().settle();
    assert_eq!(colors_field(&fixture), (Some(64.0), false), "Selective shows its count");
    assert!(!current(&host).automatic_colors());

    pick(&mut fixture, "Color Table", "Restrictive");
    assert!(current(&host).automatic_colors(), "Restrictive makes the count automatic");
    assert_eq!(colors_field(&fixture), (None, true), "Colors reads Auto");

    let (key, _) = named_node(&fixture, egui::accesskit::Role::SpinButton, "Colors");
    let field = fixture.target(key).expect("the Colors field");
    fixture.click(&field).type_text("32").key(Key::Enter, Modifiers::NONE).settle();
    assert!(!current(&host).automatic_colors(), "a typed count is a count again");
    assert_eq!((current(&host).colors, colors_field(&fixture).0), (32, Some(32.0)));

    fixture.click(&field).key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert!(current(&host).automatic_colors(), "a cleared field is Auto again");

    let mut automatic = gif(64);
    automatic.color_table = ColorTable::Restrictive;
    automatic.auto_colors = true;
    let preset = WebPreset::new("Web", automatic);
    assert!(preset.is_set_in(&current(&host)), "a count typed and cleared leaves the automatic preset named");
    let mut counted = current(&host);
    counted.auto_colors = false;
    assert!(!preset.is_set_in(&counted), "a count in force is not the automatic preset");

    pick(&mut fixture, "Color Table", "Selective");
    assert!(!current(&host).automatic_colors(), "the other tables have no automatic count");
    assert_eq!(colors_field(&fixture), (Some(32.0), false), "and show their count");
    assert!(WebPreset::new("GIF 32", gif(32)).is_set_in(&current(&host)), "leaving Restrictive leaves no hidden difference from a preset");

    let mut saved = serde_json::to_value(SaveForWebOptions::default()).expect("the options serialize");
    assert_eq!(saved.as_object_mut().expect("an object").remove("autoColors"), Some(false.into()));
    let read: SaveForWebOptions = serde_json::from_value(saved).expect("older settings read");
    assert!(!read.auto_colors, "older settings keep a count");
}

/// While the count is automatic, a typed count waits for the commit: a draft that is rejected and abandoned leaves Auto
/// on and files no Restore, so the host's edits of the generated table stay.
#[trial]
fn a_rejected_colors_draft_leaves_the_automatic_count() {
    let mut options = gif(64);
    options.color_table = ColorTable::Restrictive;
    options.auto_colors = true;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    fixture.settle();
    let _ = table_events(&host);
    let (key, _) = named_node(&fixture, egui::accesskit::Role::SpinButton, "Colors");
    let field = fixture.target(key).expect("the Colors field");
    fixture.click(&field).type_text("2").settle();
    fixture.type_text("+x").settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(current(&host).automatic_colors(), "a rejected draft leaves Auto on");
    assert!(table_events(&host).is_empty(), "and the host's table edits stay");
}

/// 4-Up's reduced panes are counts even when the current settings' count is automatic, so the host reduces to them.
#[trial]
fn four_up_variants_of_an_automatic_count_are_counts() {
    let mut options = gif(64);
    options.color_table = ColorTable::Restrictive;
    options.auto_colors = true;
    // A dithering GIF's panes keep the count (they differ in the dither amount), so this one does not dither.
    options.dither = Dither::None;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).settle();
    let [half, quarter] = four_up_options(&host);
    assert!(current(&host).automatic_colors(), "the current settings stay automatic");
    assert!(!half.automatic_colors() && !quarter.automatic_colors(), "the reduced panes are counts");
    assert!(quarter.colors < half.colors && half.colors < 64, "each with fewer colors: {} and {}", half.colors, quarter.colors);
}

/// Automation's `colorTable` and `colors` writes follow the form: Restrictive makes the count automatic, a count turns
/// that off and drops the edits of the generated table, and another table leaves no automatic count behind.
#[trial]
fn automation_writes_follow_the_automatic_count() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(64)));
    let set = |field: &str, value: serde_json::Value| {
        let mut host = host.borrow_mut();
        host.get_mut::<HostedSaveForWeb>()
            .expect("the dialog is open")
            .set_json_field(fixture.ctx(), field, value)
            .expect("the field takes the value");
    };
    set("colorTable", serde_json::to_value(ColorTable::Restrictive).expect("the table serializes"));
    assert!(current(&host).automatic_colors(), "Restrictive makes the count automatic");
    let _ = table_events(&host);

    set("colors", 32.into());
    assert!(!current(&host).automatic_colors(), "a count is a count again");
    assert_eq!(current(&host).colors, 32);
    assert_eq!(table_events(&host), vec![(ColorTableEdit::Restore, Vec::new())], "leaving the automatic count restores the generated table");

    set("colorTable", serde_json::to_value(ColorTable::Restrictive).expect("the table serializes"));
    assert!(current(&host).automatic_colors(), "picking Restrictive again makes a count automatic again");
    assert_eq!(table_events(&host), vec![(ColorTableEdit::Restore, Vec::new())], "and restores the generated table");

    set("colorTable", serde_json::to_value(ColorTable::Selective).expect("the table serializes"));
    set("colorTable", serde_json::to_value(ColorTable::Restrictive).expect("the table serializes"));
    let automatic = current(&host);
    assert!(automatic.automatic_colors(), "picking Restrictive again makes the count automatic again");
    let _ = table_events(&host);
    let batch = [("colors".to_owned(), 16.into()), ("no such field".to_owned(), true.into())];
    let refused = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").set_json_fields(fixture.ctx(), &batch);
    assert!(refused.is_err(), "the batch is refused");
    assert_eq!(current(&host), automatic, "a refused batch leaves the automatic count on");
    assert!(table_events(&host).is_empty(), "and files no table event");

    set("colorTable", serde_json::to_value(ColorTable::Selective).expect("the table serializes"));
    assert_eq!(current(&host), gif(32), "another table drops the automatic count");
}

/// A refused automation batch sets none of its fields: no path stays for Save to finish with, and the Optimize rows
/// the batch asked for do not open.
#[trial]
fn a_refused_batch_leaves_no_path_and_opens_no_rows() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).optimize());
    let batch = [("path".to_owned(), "out.gif".into()), ("optimizeOpen".to_owned(), true.into()), ("no such field".to_owned(), true.into())];
    let refused = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").set_json_fields(fixture.ctx(), &batch);
    assert!(refused.is_err(), "the batch is refused");
    fixture.idle(4);
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    assert_eq!(web.json_fields().expect("the fields")["path"], serde_json::Value::Null, "the refused batch's path is gone");
    assert!(!web.take_optimize_open(), "the refused batch opens no Optimize rows");
}

/// photocraft#26478: No Dither greys the dither Amount and keeps its value; a dither method makes it live again.
#[trial]
fn no_dither_greys_the_dither_amount() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(64)));
    let amount_disabled = |fixture: &Fixture| named_node(fixture, egui::accesskit::Role::Slider, "Amount").1.is_disabled();
    assert!(!amount_disabled(&fixture), "Diffusion has an amount");
    pick(&mut fixture, "Dither", "No Dither");
    assert_eq!(current(&host).dither, Dither::None);
    assert!(amount_disabled(&fixture), "No Dither greys the amount");
    assert_eq!(current(&host).dither_amount, SaveForWebOptions::default().dither_amount, "the amount keeps its value");
    pick(&mut fixture, "Dither", "Pattern");
    assert!(!amount_disabled(&fixture), "Pattern has an amount");
}

/// PNG-8 and PNG-24 show Embed Color Profile as JPEG and WebP do; GIF and WBMP don't. A host with no profile to write
/// greys it in every format that shows it, and a click there leaves the setting (photocraft#26488).
#[trial]
fn embed_color_profile_shows_for_png_and_greys_without_a_profile() {
    let shows = [
        (WebFormat::Png8, true),
        (WebFormat::Png24, true),
        (WebFormat::Jpeg, true),
        (WebFormat::WebP, true),
        (WebFormat::Gif, false),
        (WebFormat::Wbmp, false),
    ];
    for (format, shown) in shows {
        let mut options = SaveForWebOptions::default();
        options.format = format;
        let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options.clone()));
        let check = fixture.by_label("Embed Color Profile");
        assert_eq!(check.is_some(), shown, "{format:?}");
        let Some(check) = check else { continue };
        assert!(!fixture.tree().is_disabled_key(check.node), "{format:?}: enabled with a profile");
        let before = current(&host).embed_profile;
        fixture.click(&check).settle();
        assert_ne!(current(&host).embed_profile, before, "{format:?}: a click changes the setting");

        let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options).profile_unavailable());
        let check = fixture.by_label("Embed Color Profile").unwrap_or_else(|| panic!("{format:?}: still shown"));
        assert!(fixture.tree().is_disabled_key(check.node), "{format:?}: greyed without a profile");
        let before = current(&host).embed_profile;
        fixture.click(&check).settle();
        assert_eq!(current(&host).embed_profile, before, "{format:?}: a click on the greyed box changes nothing");

        let mut on = SaveForWebOptions::default();
        on.format = format;
        on.embed_profile = true;
        let ticked = |fixture: &Fixture| {
            let check = fixture.by_label("Embed Color Profile").unwrap_or_else(|| panic!("{format:?}: still shown"));
            fixture.tree().toggled_of(check.node)
        };
        let (_, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(on.clone()));
        let with_profile = ticked(&fixture);
        let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(on).profile_unavailable());
        assert_ne!(ticked(&fixture), with_profile, "{format:?}: greyed, a setting that is on does not show ticked");
        assert!(current(&host).embed_profile, "{format:?}: the setting stays on for a document with a profile");
    }
}

#[trial]
fn the_opted_in_vector_dialog_picks_artboard_fill_and_dither_from_the_preset() {
    use craft_ui::patterns::form_dialogs::WebDocument;
    let mut start = gif(8);
    start.clip_to_artboard = true;
    let mut preset_options = start.clone();
    preset_options.transparency_dither = Dither::Diffusion;
    preset_options.transparency_dither_amount = 42;
    let preset = WebPreset::new("Filled artboard", preset_options);
    let web = HostedSaveForWeb::new("design.svg", IMAGE, texture())
        .document(WebDocument::vector_with_artboard_fill(vec!["Artboard 1".into()]))
        .options(start)
        .presets(vec![preset.clone()]);
    let (host, mut fixture) = open(web);
    let fill = fixture.by_label("Include Artboard Fill").expect("the opted-in fill checkbox");
    assert!(current(&host).include_artboard_fill);
    fixture.click(&fill).settle();
    assert!(!current(&host).include_artboard_fill);
    let clip = fixture.by_label("Clip to Artboard").expect("the clip checkbox");
    fixture.click(&clip).settle();
    let fill = fixture.by_label("Include Artboard Fill").expect("the fill checkbox stays displayed");
    assert!(fixture.tree().is_disabled_key(fill.node));
    assert!(!current(&host).include_artboard_fill, "unclipping preserves the setting");
    let clip = fixture.by_label("Clip to Artboard").expect("the clip checkbox");
    fixture.click(&clip).settle();
    let fill = fixture.by_label("Include Artboard Fill").expect("the fill checkbox");
    assert!(!fixture.tree().is_disabled_key(fill.node));

    let picker = fixture.by_label("Preset").expect("the preset list");
    fixture.click(&picker).settle();
    let entry = fixture.by_label("Filled artboard").expect("the preset entry");
    fixture.click(&entry).settle();
    let selected = current(&host);
    assert!(preset.is_set_in(&selected));
    assert!(selected.include_artboard_fill);
    assert_eq!((selected.transparency_dither, selected.transparency_dither_amount), (Dither::Diffusion, 42));
}

#[trial]
fn artboard_fill_is_opt_in_and_older_settings_include_the_fill() {
    use craft_ui::patterns::form_dialogs::WebDocument;
    let (_, fixture) = open(HostedSaveForWeb::new("design.svg", IMAGE, texture()).document(WebDocument::vector(vec!["Artboard 1".into()])));
    assert!(fixture.by_label("Include Artboard Fill").is_none());
    let (_, fixture) = open(HostedSaveForWeb::new("photo.psd", IMAGE, texture()));
    assert!(fixture.by_label("Include Artboard Fill").is_none());

    let mut saved = serde_json::to_value(SaveForWebOptions::default()).expect("options serialize");
    assert_eq!(saved.as_object_mut().expect("settings").remove("includeArtboardFill"), Some(true.into()));
    let read: SaveForWebOptions = serde_json::from_value(saved).expect("older settings read");
    assert!(read.include_artboard_fill);
}

#[trial]
fn table_edits_carry_the_selected_colors() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette(&host, &mut fixture);
    let chosen = serde_json::json!(["#ff0000", "#0000ff"]);
    host.borrow_mut()
        .get_mut::<HostedSaveForWeb>()
        .expect("open")
        .set_json_field(&egui::Context::default(), "colorSelection", chosen.clone())
        .expect("a selection");
    fixture.idle(4);
    let listed = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(|web| web.json_fields()).expect("the fields");
    assert_eq!(listed["colorSelection"], chosen, "the selection lists back as the colours of the selected cells");

    let lock = fixture.by_label("Lock Colors").expect("the Lock button");
    fixture.click(&lock).idle(4);
    let selected = vec![[255, 0, 0], [0, 0, 255]];
    assert_eq!(table_events(&host), vec![(ColorTableEdit::Lock, selected.clone())]);
    let delete = fixture.by_label("Delete Color").expect("the Delete button");
    fixture.click(&delete).idle(4);
    assert_eq!(table_events(&host), vec![(ColorTableEdit::Delete, selected)]);
}

#[trial]
fn enter_in_the_optimize_rows_files_the_search_and_never_saves() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).optimize());
    let opener = fixture.by_label("Optimize to File Size…").expect("the Optimize button");
    fixture.click(&opener).idle(4);
    let web = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().take::<HostedSaveForWeb>();
    let _ = web;
    assert!(host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").take_optimize_open(), "opening the rows asks for the opening size");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_optimize_start(Some(48 * 1024));
    fixture.idle(4);

    let field = fixture.by_label("Desired File Size (K)").expect("the Desired File Size field");
    fixture.click(&field).key(Key::Enter, Modifiers::NONE).idle(4);
    let request = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_optimize_request).expect("Enter files the search");
    assert_eq!(request.desired_k, 48.0, "the search asks for the size the rows opened at");
    assert_eq!(request.options, current(&host), "the search starts from the current settings");
    assert!(host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::pick_path).is_none(), "Enter in the rows never saves");

    fixture.key(Key::Enter, Modifiers::CTRL).idle(4);
    let again = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_optimize_request);
    assert!(again.is_none(), "Enter with Ctrl held files nothing");

    let cancel = fixture.by_label("Cancel Optimize").expect("the rows' Cancel");
    fixture.click(&cancel).idle(4);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::pick_path).is_some(), "with the rows closed Enter saves");
}

// While the Desired File Size holds text the field refuses (not a number, or empty), the Optimize rows' OK and Enter in
// the field file no search with the size the rows held before; once the text parses, OK files the typed size.
#[trial]
fn the_optimize_rows_file_nothing_while_the_size_text_is_refused() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).optimize());
    let opener = fixture.by_label("Optimize to File Size…").expect("the Optimize button");
    fixture.click(&opener).idle(4);
    assert!(host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").take_optimize_open(), "opening the rows asks for the opening size");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_optimize_start(Some(48 * 1024));
    fixture.idle(4);
    let request = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_optimize_request);

    for (text, what) in [("abc", "text that is not a number"), ("", "an empty field")] {
        let field = fixture.by_label("Desired File Size (K)").expect("the Desired File Size field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).type_text(text);
        fixture.idle(2);
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert!(request(&host).is_none(), "Enter in the field files nothing while it holds {what}");
        let ok = fixture.by_label("OK").expect("the rows' OK");
        fixture.click(&ok).idle(4);
        assert!(request(&host).is_none(), "OK files nothing while the field holds {what}");
    }

    let field = fixture.by_label("Desired File Size (K)").expect("the Desired File Size field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("20");
    fixture.idle(2);
    let ok = fixture.by_label("OK").expect("the rows' OK");
    fixture.click(&ok).idle(4);
    let filed = request(&host).expect("OK files the search once the text parses");
    assert_eq!(filed.desired_k, 20.0, "the search asks for the typed size");
}

/// The frame the animation shows after the host's passes.
fn frame_of(host: &Rc<RefCell<DialogHost>>) -> u32 {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().map(|web| web.frame()).expect("the dialog is open")
}

/// A playing animation of four frames at `fps`, after Play.
fn playing(fps: f32) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).animation(Animation::new(4, fps)));
    let play = fixture.by_label("Play").expect("the Play button");
    fixture.click(&play).idle(2);
    (host, fixture)
}

#[trial]
fn advance_frame_keeps_time_across_slow_frames_pauses_and_bad_rates() {
    // Every Fixture frame adds 1/60 s to the clock, so a step of `seconds` is `advance(seconds - FRAME)` and the
    // frame that follows it.
    let step = |fixture: &mut Fixture, seconds: f64| {
        fixture.advance(seconds - FRAME).idle(1);
    };
    let (host, mut fixture) = playing(10.0);
    // Four steps of 0.06 s at 10 fps, after the half frame Play's own frames left: 1.1, 1.7, 2.3 and 2.9 frames.
    // The unspent fraction carries over.
    let mut seen = Vec::new();
    for _ in 0..4 {
        step(&mut fixture, 0.06);
        seen.push(frame_of(&host));
    }
    let expected: Vec<u32> = (1..=4).map(|n| (((AFTER_PLAY + 0.06 * f64::from(n)) * 10.0).floor() as u32) % 4).collect();
    assert_eq!(seen, expected, "whole frames step and the fraction of a frame is kept");

    // Paused time does not advance the frames, and Play resumes without a jump.
    let pause = fixture.by_label("Pause").expect("the Pause button");
    fixture.click(&pause).idle(2);
    let held = frame_of(&host);
    fixture.advance(5.0).idle(2);
    assert_eq!(frame_of(&host), held, "a paused animation holds its frame");
    let play = fixture.by_label("Play").expect("the Play button");
    fixture.click(&play).idle(2);
    assert_eq!(frame_of(&host), held, "Play resumes where the animation stopped");

    // Past the last frame the animation wraps: 0.33 s and the half frame Play left are 3.8 frames, so three steps.
    assert!(held >= 1, "the frames to come run past the last one");
    step(&mut fixture, 0.33);
    assert_eq!(frame_of(&host), (held + 3) % 4, "the animation wraps to the first frame");

    // A rate that is not positive or finite runs at the default 30 fps: 0.07 s and the half frame of Play's own
    // frames are 3.6 frames, so three steps.
    for fps in [0.0, f32::NAN, -5.0] {
        let (host, mut fixture) = playing(fps);
        step(&mut fixture, 0.07);
        assert_eq!(frame_of(&host), 3, "a rate of {fps} runs at the default");
    }
}

/// Automation sets the animation's frame by a whole number, also one written with a zero fraction.
#[trial]
fn the_frame_field_takes_a_whole_number() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).animation(Animation::new(4, 10.0)));
    let set = |value: serde_json::Value| {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "frame", value).is_ok()
    };
    assert!(set(serde_json::json!(2.0)));
    assert_eq!(frame_of(&host), 2);
    for refused in [serde_json::json!(1.5), serde_json::json!(-1), serde_json::json!("1")] {
        assert!(!set(refused.clone()), "{refused} is no frame");
    }
    assert_eq!(frame_of(&host), 2, "a refused frame changes nothing");
    assert!(set(serde_json::json!(u64::MAX)));
    assert_eq!(frame_of(&host), 3, "a frame past the last one is the last");
}

/// The textures a pass paints, other than the font atlas.
fn painted_textures(fixture: &mut Fixture) -> Vec<egui::TextureId> {
    fn collect(shape: &egui::Shape, into: &mut Vec<egui::TextureId>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, into)),
            shape if shape.texture_id() != egui::TextureId::default() => into.push(shape.texture_id()),
            _ => {}
        }
    }
    let mut textures = Vec::new();
    fixture.frame_shapes().iter().for_each(|shape| collect(shape, &mut textures));
    textures
}

/// While an animation plays, the app hands the Original pane each frame's picture.
#[trial]
fn the_original_pane_shows_the_picture_the_app_sets() {
    // User textures, so none of them is one the dialog loads for itself.
    let picture = |id| SizedTexture::new(egui::TextureId::User(id), Vec2::new(200.0, 100.0));
    let (first, next) = (picture(1), picture(2));
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, first).animation(Animation::new(4, 10.0)));
    assert!(painted_textures(&mut fixture).contains(&first.id), "the Original pane shows the picture the dialog opened with");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").set_original(next);
    fixture.idle(1);
    let painted = painted_textures(&mut fixture);
    assert!(painted.contains(&next.id), "the Original pane shows the new picture");
    assert!(!painted.contains(&first.id), "the old picture is gone");
}

/// The options 4-Up's panes 1 and 2 are asked to encode, from the dialog's request for them.
fn four_up_options(host: &Rc<RefCell<DialogHost>>) -> [SaveForWebOptions; 2] {
    let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::wanted_variants).expect("the dialog is open");
    let options = |index: usize| wanted.iter().find(|variant| variant.index == index).expect("the 4-Up pane is asked for").request.options.clone();
    [options(1), options(2)]
}

fn ready_four_up(format: WebFormat) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let mut options = SaveForWebOptions::default();
    options.format = format;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).settle();
    encode_panes(&host);
    fixture.advance(1.0).settle();
    (host, fixture)
}

fn encode_panes(host: &Rc<RefCell<DialogHost>>) {
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("open");
    for variant in web.wanted_variants() {
        web.set_variant(WebVariant::new(variant.index, variant.request.revision, texture(), 1000));
    }
}

fn variant_target(fixture: &Fixture, label: &str) -> craft_ui::testing::Target {
    let tree = fixture.tree();
    tree.keys()
        .into_iter()
        .find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with(label)))
        .and_then(|key| fixture.target(key))
        .expect("the ready variant")
}

#[trial]
fn variant_adoption_keeps_a_newer_pane_selection_and_requires_a_plain_click() {
    let settings = Rc::new(RefCell::new(SaveForWebOptions::default()));
    let shown_settings = settings.clone();
    let pictures = Rc::new(RefCell::new(WebPictures::new().original(texture())));
    let shown_pictures = pictures.clone();
    let selected = Rc::new(RefCell::new(WebPane::Encoded(0)));
    let shown_selected = selected.clone();
    let mut fixture = Fixture::new(move |ui| {
        let output =
            SaveForWebDialog::new("poster.psd", IMAGE, shown_pictures.borrow().clone(), Bind::bound(&mut *shown_settings.borrow_mut())).show(ui);
        *shown_selected.borrow_mut() = output.selected;
        for variant in output.wanted_variants {
            shown_pictures.borrow_mut().set(WebVariant::new(variant.index, variant.request.revision, texture(), 1000));
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).settle();
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).advance(1.0).settle();

    let initial_quality = settings.borrow().quality;
    for mods in [Modifiers::CTRL, Modifiers::ALT, Modifiers::COMMAND] {
        let alternative = variant_target(&fixture, "Optimized 2: ");
        fixture.hold(mods).click(&alternative).hold(Modifiers::NONE).advance(1.0).settle();
        assert_eq!(settings.borrow().quality, initial_quality, "modified click: {mods:?}");
    }

    let alternative = variant_target(&fixture, "Optimized 2: ");
    let point = alternative.rect.center();
    fixture.frame(vec![
        egui::Event::PointerMoved(point),
        egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::ALT },
    ]);
    fixture.frame(vec![egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT }]);
    fixture.advance(1.0).settle();
    assert_eq!(settings.borrow().quality, initial_quality, "release modifiers still apply when the pass has no held modifiers");

    let alternative = variant_target(&fixture, "Optimized 2: ");
    let original = variant_target(&fixture, "Original: ");
    fixture.click(&alternative).click(&original);
    assert_eq!(settings.borrow().quality, initial_quality, "adoption waits until the deadline");
    assert_eq!(*selected.borrow(), WebPane::Original);
    fixture.advance(1.0).settle();
    assert!(settings.borrow().quality < initial_quality, "adopt the chosen alternative settings");
    assert_eq!(*selected.borrow(), WebPane::Original, "keep the newer pane selection");

    let alternative = variant_target(&fixture, "Optimized 2: ");
    fixture.click(&alternative).advance(1.0).settle();
    assert_eq!(*selected.borrow(), WebPane::Encoded(0), "an isolated click selects Optimized");
}

#[trial]
fn bound_color_reduction_restores_table_edits() {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Png8;
    options.colors = 128;
    let settings = Rc::new(RefCell::new(options));
    let shown_settings = settings.clone();
    let events = Rc::new(RefCell::new(Vec::new()));
    let shown_events = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let output =
            SaveForWebDialog::new("poster.psd", IMAGE, WebPictures::new().original(texture()), Bind::bound(&mut *shown_settings.borrow_mut()))
                .show(ui);
        shown_events.borrow_mut().extend(output.table.into_iter().map(|event| event.edit));
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).settle();

    settings.borrow_mut().interlaced = true;
    fixture.settle();
    assert!(events.borrow().is_empty());

    settings.borrow_mut().colors = 64;
    fixture.settle();
    assert_eq!(*events.borrow(), [ColorTableEdit::Restore]);
}

#[trial]
fn pending_variant_is_invalidated_when_a_bound_option_changes() {
    let (host, mut fixture) = ready_four_up(WebFormat::Jpeg);
    let pane = variant_target(&fixture, "Optimized 2: ");
    let initial_quality = current(&host).quality;
    let updated_quality = initial_quality + 20;
    fixture.click(&pane);
    assert_eq!(current(&host).quality, initial_quality);
    host.borrow_mut()
        .get_mut::<HostedSaveForWeb>()
        .expect("open")
        .set_json_field(fixture.ctx(), "quality", updated_quality.into())
        .expect("quality is settable");
    fixture.advance(1.0).settle();
    assert_eq!(current(&host).quality, updated_quality);
    let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").wanted_variants();
    assert_eq!(
        wanted.iter().find(|variant| variant.index == 1).expect("a fresh half preview was requested").request.options.quality,
        updated_quality / 2
    );
}

#[trial]
fn deferred_save_is_dropped_when_optimize_opens() {
    let (host, mut fixture) = ready_four_up(WebFormat::Png24);
    let pane = variant_target(&fixture, "Optimized 3: ");
    let save = fixture.by_label("Save\u{2026}").expect("Save button");
    fixture.click(&pane).click(&save);
    {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("open");
        assert!(web.pick_path().is_none(), "Save is deferred");
        web.set_json_field(fixture.ctx(), "optimizeOpen", true.into()).expect("open Optimize");
    }
    fixture.advance(1.0).settle();
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("open");
    assert!(web.pick_path().is_none(), "do not open a picker while Optimize is open");
}

#[trial]
fn programmatic_save_waits_for_the_pending_variant() {
    let (host, mut fixture) = ready_four_up(WebFormat::Png24);
    let pane = variant_target(&fixture, "Optimized 3: ");
    fixture.click(&pane);
    {
        let mut host = host.borrow_mut();
        let id = host.get_mut::<HostedSaveForWeb>().expect("open").id();
        assert!(!host.confirm_by_id(fixture.ctx(), id));
        assert!(matches!(host.held_state(id), Some(craft_ui::dialog::HeldOk::Waiting)));
        let web = host.get_mut::<HostedSaveForWeb>().expect("open");
        assert!(web.pick_path().is_none(), "no picker while the variant is pending");
    }
    fixture.advance(1.0).settle();
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("open");
    let path = web.pick_path().expect("the held confirmation opens the picker without a retry");
    assert_eq!(path.file_name.as_deref(), Some("poster.gif"));
}

#[trial]
fn automation_waits_through_a_deferred_done_and_sees_acceptance_before_close() {
    for (confirm_again, footer) in [(false, None), (true, None), (true, Some("Done")), (false, Some("Save…"))] {
        let (host, mut fixture) = ready_four_up(WebFormat::Png24);
        let pane = variant_target(&fixture, "Optimized 3: ");
        fixture.click(&pane);
        let id = {
            let mut host = host.borrow_mut();
            let id = host.get_mut::<HostedSaveForWeb>().expect("open").id();
            host.set_json_field(fixture.ctx(), id, "choice", "done".into()).unwrap();
            assert!(!host.confirm_by_id(fixture.ctx(), id));
            assert_eq!(host.held_state(id), Some(craft_ui::dialog::HeldOk::Waiting));
            id
        };
        host.borrow_mut().set_json_field(fixture.ctx(), id, "choice", "save".into()).unwrap();
        if let Some(label) = footer {
            let button = fixture.by_label(label).expect("the footer button");
            fixture.click(&button);
        }
        fixture.advance(1.0).frame(Vec::new());
        assert_eq!(host.borrow().held_state(id), Some(craft_ui::dialog::HeldOk::Accepted));
        assert!(!host.borrow().can_reset_by_id(id), "the dialog closes with the accepted answer, so it has no Reset");
        assert!(!host.borrow_mut().reset_by_id(fixture.ctx(), id), "a Reset after the acceptance does not run");
        assert_eq!(current(&host).format, WebFormat::Gif, "and it leaves the settings");
        assert!(host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").pick_path().is_none(), "held Done cannot open a Save picker");
        host.borrow_mut().set_json_field(fixture.ctx(), id, "colors", 4.into()).expect("a color count is valid");
        if confirm_again {
            assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id), "a second confirmation returns the accepted Done result");
        } else {
            fixture.settle();
        }
        let result = host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("Done returns the settings");
        assert_eq!(result.options.format, WebFormat::Gif);
        assert!(result.path.is_none());
        let edits: Vec<_> = result.table_events.into_iter().map(|event| event.edit).collect();
        assert_eq!(edits, [ColorTableEdit::Restore], "the result has the event of the adopted variant and not the later one");
    }
}

/// The host cancels its requests after the dialog accepted a deferred Done: the dialog stays open and has its Reset again.
#[trial]
fn a_canceled_acceptance_gives_the_dialog_its_reset_again() {
    let (host, mut fixture) = ready_four_up(WebFormat::Png24);
    let pane = variant_target(&fixture, "Optimized 3: ");
    fixture.click(&pane);
    let id = {
        let mut host = host.borrow_mut();
        let id = host.get::<HostedSaveForWeb>().expect("open").id();
        host.set_json_field(fixture.ctx(), id, "choice", "done".into()).unwrap();
        assert!(!host.confirm_by_id(fixture.ctx(), id), "Done waits for the variant");
        id
    };
    fixture.advance(1.0).frame(Vec::new());
    assert_eq!(host.borrow().held_state(id), Some(craft_ui::dialog::HeldOk::Accepted));
    assert_eq!(current(&host).format, WebFormat::Gif, "the dialog has the settings of the variant");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").cancel_requests();
    assert_eq!(host.borrow().held_state(id), None, "no answer is left to close with");
    assert!(host.borrow().can_reset_by_id(id), "the format can be reset");
    assert!(host.borrow_mut().reset_by_id(fixture.ctx(), id), "the Reset runs");
    assert_eq!(current(&host).format, WebFormat::Png24);
}

#[trial]
fn optimize_blocks_a_deferred_picker_but_allows_a_preset_destination() {
    for destination in [None, Some("poster.gif")] {
        let (host, mut fixture) = ready_four_up(WebFormat::Png24);
        let pane = variant_target(&fixture, "Optimized 3: ");
        fixture.click(&pane);
        let id = {
            let mut host = host.borrow_mut();
            let id = host.get_mut::<HostedSaveForWeb>().expect("open").id();
            if let Some(path) = destination {
                host.set_json_field(fixture.ctx(), id, "path", path.into()).unwrap();
            }
            assert!(!host.confirm_by_id(fixture.ctx(), id));
            assert_eq!(host.held_state(id), Some(craft_ui::dialog::HeldOk::Waiting));
            host.set_json_field(fixture.ctx(), id, "optimizeOpen", true.into()).unwrap();
            id
        };
        fixture.advance(1.0).settle();
        let mut host = host.borrow_mut();
        if let Some(path) = destination {
            let saved = host.take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("Save uses the supplied destination");
            assert_eq!(saved.path, Some(PathBuf::from(path)));
            assert_eq!(saved.options.format, WebFormat::Gif);
            continue;
        }
        assert!(matches!(host.held_state(id), Some(craft_ui::dialog::HeldOk::Refused(reason)) if reason.as_str().contains("Optimize")));
        let web = host.get_mut::<HostedSaveForWeb>().expect("open");
        assert_eq!(web.current().format, WebFormat::Gif, "the variant still applies");
        assert!(web.pick_path().is_none(), "Optimize blocks the deferred picker");
    }
}

#[trial]
fn keyboard_selects_a_ready_variant() {
    let (host, mut fixture) = ready_four_up(WebFormat::Jpeg);
    let initial_quality = current(&host).quality;
    let choice = fixture.by_label("Use Optimized 2 settings").expect("the variant action");
    fixture.access(AccessActionKind::Focus, &choice).idle(1);
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(current(&host).quality < initial_quality, "the lower-quality encode was selected");
}

#[trial]
fn refit_does_not_adopt_a_variant_when_the_second_release_is_late() {
    use craft_ui::testing::pointer;

    let (host, mut fixture) = ready_four_up(WebFormat::Jpeg);
    let pane = variant_target(&fixture, "Optimized 2: ");
    let quality = current(&host).quality;
    let point = pane.center();
    fixture.press(&pane).release(&pane);
    fixture.advance(0.1);
    fixture.frame(vec![pointer::press(point)]);
    fixture.advance(1.0).release(&pane).advance(1.0).settle();
    assert_eq!(current(&host).quality, quality, "the release that follows refit does not adopt a variant");
}

#[trial]
fn save_and_done_resolve_pending_selection_first() {
    for label in ["Save…", "Done"] {
        let (host, mut fixture) = ready_four_up(WebFormat::Png24);
        let pane = variant_target(&fixture, "Optimized 3: ");
        let finish = fixture.by_label(label).expect("footer action");
        fixture.click(&pane).click(&finish);
        if label == "Done" {
            let save = fixture.by_label("Save…").expect("Save footer action");
            fixture.click(&save);
        }
        assert_eq!(current(&host).format, WebFormat::Png24, "the click window has not expired");
        let path = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").pick_path();
        assert!(path.is_none(), "the picker must wait for the selected format");
        fixture.advance(1.0).settle();
        if label == "Save…" {
            let mut host = host.borrow_mut();
            let web = host.get_mut::<HostedSaveForWeb>().expect("open while picking a path");
            let path = web.pick_path().expect("the deferred save opens a picker");
            assert_eq!(path.file_name.as_deref(), Some("poster.gif"));
            web.answer_path(path.key, PathBuf::from("poster.gif"));
            drop(host);
            fixture.settle();
        }
        let saved = host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("the deferred action finishes");
        assert_eq!(saved.options.format, WebFormat::Gif);
        assert_eq!(saved.path.is_some(), label == "Save…");
    }
}

#[trial]
fn choosing_a_four_up_variant_applies_its_settings_and_keeps_the_slices() {
    let mut slices = slices();
    slices[1] = WebSlice::new(2, Rect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 100.0))).automatic(true);
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices));
    let four_up = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&four_up).idle(4);
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();

    let render = |fixture: &mut Fixture| {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("open");
        let wanted = web.wanted_variants();
        for variant in wanted {
            web.set_variant(WebVariant::new(variant.index, variant.request.revision, texture(), 1000));
        }
        drop(host);
        fixture.settle();
    };
    render(&mut fixture);

    let point_on_variant = |fixture: &Fixture, x: f32| {
        let tree = fixture.tree();
        let pane = tree
            .keys()
            .into_iter()
            .find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with("Optimized 2: ")))
            .and_then(|key| fixture.target(key))
            .expect("the half-quality pane");
        pane.rect.center() + vec2(x - IMAGE.width as f32 / 2.0, 0.0)
    };
    let click_variant = |fixture: &mut Fixture, x: f32| {
        let point = point_on_variant(fixture, x);
        fixture.advance(1.0).click_at(point).advance(1.0).settle();
    };
    let quality = current(&host).quality;
    // On macOS a Control-click is a secondary click, which picks no slice, so the user slice stays selected.
    let mac = craft_ui::runtime::windows::os_of(fixture.ctx()) == craft_host::target::Os::Mac;
    for mods in [Modifiers::CTRL, Modifiers::COMMAND, Modifiers::ALT] {
        click_variant(&mut fixture, 50.0);
        render(&mut fixture);
        fixture.hold(mods);
        click_variant(&mut fixture, 150.0);
        fixture.hold(Modifiers::NONE);
        let picked = if mac && mods == Modifiers::CTRL { 1 } else { 2 };
        assert_eq!(current(&host).slices, WebSlices::Selected(vec![picked]), "a modified click ({mods:?}) selects the generated slice");
        assert_eq!(current(&host).quality, quality, "a modified click preserves the encode settings");
        render(&mut fixture);
    }
    click_variant(&mut fixture, 50.0);
    assert_eq!(current(&host).quality, quality, "a plain user-slice click does not pick a variant");
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1]));
    render(&mut fixture);
    fixture.hold(Modifiers::SHIFT);
    click_variant(&mut fixture, 150.0);
    fixture.hold(Modifiers::NONE);
    assert_eq!(current(&host).quality, quality, "Shift on an automatic slice still selects it");
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1, 2]));
    render(&mut fixture);
    let point = point_on_variant(&fixture, 150.0);
    fixture.advance(1.0).click_at(point);
    assert_eq!(current(&host).quality, quality, "the first click must leave time for refit");
    fixture.click_at(point).advance(1.0).settle();
    assert_eq!(current(&host).quality, quality, "double-click refits without adopting the encode");
    let fields = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").json_fields().expect("fields");
    assert_eq!(fields["zoom"], "fit");

    fixture.click(&actual).settle().advance(1.0);
    let point = point_on_variant(&fixture, 150.0);
    let mut optimized = current(&host);
    let optimized_quality = quality + 20;
    optimized.quality = optimized_quality;
    fixture.frame(vec![
        egui::Event::PointerMoved(point),
        egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_optimize(Ok(OptimizeAnswer::new(Some(optimized), 1000, 1000, true)));
    fixture.release_at(point).advance(1.0).settle();
    assert_eq!(current(&host).quality, optimized_quality, "a same-pass optimize answer invalidates the displayed encode");

    let mut original = current(&host);
    original.quality = quality;
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_optimize(Ok(OptimizeAnswer::new(Some(original), 1000, 1000, true)));
    fixture.settle();
    render(&mut fixture);
    click_variant(&mut fixture, 150.0);
    let adopted_quality = current(&host).quality;
    assert!(adopted_quality < quality, "a plain automatic-slice click picks the lower-quality encode");
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1, 2]));
    assert_eq!(table_events(&host), vec![(ColorTableEdit::Restore, Vec::new())], "the old encode's palette edits are dropped");

    let save = fixture.by_label("Save…").expect("the Save button");
    fixture.click(&save).settle();
    let request = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::pick_path).expect("Save asks for a path");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_path(request.key.clone(), PathBuf::from("/tmp/poster.jpg"));
    fixture.settle();
    let saved = host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("Save answers with the chosen encode");
    assert_eq!(saved.options.quality, adopted_quality);
    assert_eq!(saved.options.slices, WebSlices::Selected(vec![1, 2]));
}

/// Lossy WebP's 4-Up panes show half and a quarter of the quality; lossless WebP has no quality, so they show PNG-8
/// and GIF instead.
#[trial]
fn four_up_webp_halves_the_quality_until_lossless() {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::WebP;
    options.quality = 80;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    let four_up = fixture.by_label("4-Up").expect("the 4-Up view");
    fixture.click(&four_up).idle(4);
    let [half, quarter] = four_up_options(&host);
    assert_eq!((half.format, half.quality, quarter.quality), (WebFormat::WebP, 40, 20));

    let lossless = fixture.by_label("Lossless").expect("the Lossless check box");
    fixture.click(&lossless).idle(4);
    let [half, quarter] = four_up_options(&host);
    assert_eq!((half.format, quarter.format), (WebFormat::Png8, WebFormat::Gif));
}

/// A palette answer that arrives as the child dialog that picked it closes and the room changes, so the dialog measures
/// its body again before it runs it, still shifts the opened entry. Guards against a body that took the host's answers
/// in whichever run of the pass came first: the measuring run used the answer up and the real run reported nothing.
#[trial]
fn a_palette_answer_survives_a_measuring_run_of_the_body() {
    use craft_ui::dialog::{Alert, HostedAlert};
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette(&host, &mut fixture);
    let cell = fixture.by_label("1 #00ff00").expect("the Color Table lists the palette");
    fixture.click(&cell).key(Key::Enter, Modifiers::NONE).idle(4);
    let (id, _) = host.borrow_mut().take_color_request().expect("opening a cell asks for its colour");
    let picker = host.borrow_mut().open_child(HostedAlert::new(Alert::new("Color Picker", "Pick a colour.")), id);
    fixture.idle(4);
    host.borrow_mut().close_by_id(picker);
    host.borrow_mut().answer_color(id, PALETTE_COLOR_KEY, Srgba::rgb(1.0, 0.0, 1.0));
    fixture.room(Vec2::new(1000.0, 700.0));
    fixture.idle(4);
    let shift = (ColorTableEdit::Shift([255, 0, 255]), vec![[0, 255, 0]]);
    assert_eq!(table_events(&host), vec![shift], "the answer shifts the opened entry's colour");
}

/// A palette colour the host answers in a frame whose first run measures the dialog still shifts the opened entry, once.
/// Guards against a hosted dialog that took its host's answers in the measuring run, whose form drops them.
#[trial]
fn a_palette_answer_in_a_measured_frame_shifts_the_entry_once() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = super::hosted::measured_fixture(&host);
    host.borrow_mut().open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    fixture.idle(10);
    show_palette(&host, &mut fixture);
    let cell = fixture.by_label("1 #00ff00").expect("the Color Table lists the palette");
    fixture.click(&cell).key(Key::Enter, Modifiers::NONE).idle(4);
    let (id, _) = host.borrow_mut().take_color_request().expect("opening a cell asks for its colour");
    host.borrow_mut().answer_color(id, PALETTE_COLOR_KEY, Srgba::rgb(1.0, 0.0, 1.0));
    fixture.idle(4);
    let shift = (ColorTableEdit::Shift([255, 0, 255]), vec![[0, 255, 0]]);
    assert_eq!(table_events(&host), vec![shift], "the answer shifts the opened entry's colour once");
}

/// The rects of the preview panes the view shows, found by their accessible names (`{pane}: {first}, {second}`).
fn pane_rects(fixture: &Fixture) -> Vec<Rect> {
    let tree = fixture.tree();
    let is_pane = |name: &str| (name.starts_with("Original") || name.starts_with("Optimized")) && name.contains(": ");
    tree.keys().into_iter().filter(|key| tree.name_of(*key).is_some_and(is_pane)).filter_map(|key| fixture.target(key)).map(|t| t.rect).collect()
}

/// In a window that holds the settings, the panes take the height of the dialog below the zoom row, so they reach down
/// beside the Image Size rows, and 4-Up splits that height between its two rows of panes.
#[trial]
fn the_preview_panes_take_the_height_beside_the_settings() {
    let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    for (view, count) in [("2-Up", 2), ("4-Up", 4)] {
        let tab = fixture.by_label(view).expect("the view tab");
        fixture.click(&tab).idle(4);
        let percent = fixture.by_label("Percent").expect("the Image Size rows").rect;
        let panes = pane_rects(&fixture);
        assert_eq!(panes.len(), count, "{view} shows {count} panes");
        let bottom = panes.iter().map(|pane| pane.bottom()).fold(f32::MIN, f32::max);
        assert!(bottom > percent.top(), "{view}: the panes end at {bottom}, above the Percent row at {}", percent.top());
        let top = panes.iter().map(|pane| pane.top()).fold(f32::MAX, f32::min);
        let (upper, lower): (Vec<&Rect>, Vec<&Rect>) = panes.iter().partition(|pane| pane.top() <= top + 0.5);
        assert_eq!(upper.len(), 2, "{view}: two panes to a row");
        assert!(lower.iter().all(|pane| upper.iter().all(|up| pane.top() >= up.bottom())), "{view}: the second row is below the first");
    }
}

/// The panes of a ready 4-Up dialog, with the theme's accent colour the dialog was drawn with.
fn four_up_with_accent() -> (Fixture, Rc<RefCell<egui::Color32>>) {
    use craft_ui::runtime::env::Env;
    let accent = Rc::new(RefCell::new(egui::Color32::TRANSPARENT));
    let seen = Rc::clone(&accent);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        *seen.borrow_mut() = egui::Color32::from(Srgba::from(Env::of(ui).tokens.color.accent.indicator));
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    fixture.settle();
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).settle();
    {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("open");
        for variant in web.wanted_variants() {
            web.set_variant(WebVariant::new(variant.index, variant.request.revision, texture(), 1000));
        }
    }
    fixture.advance(1.0).settle();
    (fixture, accent)
}

/// Whether a shape stroked in the accent colour lies along the edge of `pane`.
fn accent_outlined(fixture: &mut Fixture, accent: egui::Color32, pane: Rect) -> bool {
    fixture.frame_shapes().iter().any(|shape| {
        let stroke = match shape {
            egui::Shape::Rect(rect) => rect.stroke,
            egui::Shape::Path(path) => match path.stroke.color {
                egui::epaint::ColorMode::Solid(color) => egui::Stroke::new(path.stroke.width, color),
                _ => return false,
            },
            _ => return false,
        };
        let bounds = shape.visual_bounding_rect();
        stroke.color == accent && stroke.width > 0.0 && bounds.expand(2.0).contains_rect(pane) && pane.expand(8.0).contains_rect(bounds)
    })
}

#[trial]
fn only_four_up_preview_panes_report_selection() {
    let (_, mut fixture) = ready_four_up(WebFormat::Jpeg);
    let check = |fixture: &Fixture, four_up: bool| {
        let tree = fixture.tree();
        for (label, selected) in [("Original: ", false), ("Optimized: ", true), ("Optimized 2: ", false), ("Optimized 3: ", false)] {
            let pane = tree.keys().into_iter().find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with(label)));
            if !four_up && label.contains(char::is_numeric) {
                assert!(pane.is_none(), "{label}");
                continue;
            }
            let pane = pane.expect(label);
            assert_eq!(tree.selected_of(pane), four_up.then_some(selected), "{label}");
            assert_eq!(tree.toggled_of(pane), None, "{label}");
        }
    };
    check(&fixture, true);
    let two_up = fixture.by_label("2-Up").expect("the 2-Up tab");
    fixture.click(&two_up).settle();
    check(&fixture, false);
}

#[trial]
fn the_selected_four_up_pane_has_the_accent_outline() {
    let (mut fixture, accent) = four_up_with_accent();
    let accent = *accent.borrow();
    let optimized = variant_target(&fixture, "Optimized: ").rect;
    let alternative = variant_target(&fixture, "Optimized 2: ").rect;
    let original = variant_target(&fixture, "Original: ").rect;
    assert!(accent_outlined(&mut fixture, accent, optimized), "Optimized is outlined at first");
    assert!(!accent_outlined(&mut fixture, accent, alternative), "an alternative is not");
    assert!(!accent_outlined(&mut fixture, accent, original), "Original is not");

    let pane = variant_target(&fixture, "Optimized 2: ");
    fixture.click(&pane).advance(1.0).settle();
    assert!(accent_outlined(&mut fixture, accent, optimized), "the pane whose settings are current stays outlined after a click");
    assert!(!accent_outlined(&mut fixture, accent, alternative), "the clicked alternative is not outlined: its settings were adopted by Optimized");

    let pane = variant_target(&fixture, "Original: ");
    fixture.click(&pane).advance(1.0).settle();
    assert!(!accent_outlined(&mut fixture, accent, original), "Original is never outlined");
}

/// The settings column is as wide as its rows and the four-up comparison takes the rest: at least half of the dialog
/// at its opening size. Every settings row ends inside the dialog, and New… stays on the Preset picker's line.
#[trial]
fn four_up_gives_the_comparison_the_width_the_settings_leave() {
    let (_, mut fixture) = open(
        HostedSaveForWeb::new("poster.psd", IMAGE, texture())
            .options(gif(128))
            .presets(vec![WebPreset::new("JPEG Medium", SaveForWebOptions::default())]),
    );
    let four_up = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&four_up).idle(4);
    let panes = pane_rects(&fixture);
    assert_eq!(panes.len(), 4);
    let comparison = panes.into_iter().reduce(|a, b| a.union(b)).expect("the four previews");
    let dialog = dialog_rect(&fixture);
    assert!(comparison.width() >= dialog.width() * 0.5, "the four-up comparison at {comparison:?} takes at least half of {dialog:?}");
    let preset = fixture.by_label("Preset").expect("the Preset picker").rect;
    let new = fixture.by_label("New…").expect("the New… button").rect;
    assert!(new.left() >= preset.right() && preset.y_range().contains(new.center().y), "New… {new:?} follows the picker {preset:?} on its line");
    for label in ["New…", "Width", "Unit", "Resample method"] {
        let row = fixture.by_label(label).expect("a settings row").rect;
        assert!(
            row.left() > comparison.right() && row.right() <= dialog.right(),
            "{label} at {row:?} lies between the comparison and the dialog's edge"
        );
    }
    let format = fixture.by_label("Format").expect("the Format control").rect;
    assert!(format.left() > comparison.right() && format.right() < dialog.right(), "the Format control stays beside the comparison: {format:?}");
}

/// The last caption line of the Original pane for `IMAGE`.
const ORIGINAL_CAPTION: &str = "poster.psd  ·  200 × 100 px";

/// Turns the wheel by `dy` in several frames with the pointer at `pos`.
fn wheel_at(fixture: &mut Fixture, pos: Pos2, dy: f32) {
    fixture.frame(vec![pointer::moved(pos)]);
    for _ in 0..4 {
        fixture.frame(vec![pointer::wheel(dy)]);
    }
    fixture.settle();
}

/// In a window shorter than the settings, the settings scroll alone: the view tabs, the panes and their captions stay
/// whole in view.
#[trial]
fn the_previews_stay_in_view_while_the_settings_scroll() {
    let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    fixture.window(vec2(1000.0, 520.0)).idle(4);
    // The zoom field, the dialog's first field, takes the wheel while it has the focus.
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    for (view, count) in [("Original", 1), ("2-Up", 2)] {
        let tab = fixture.by_label(view).expect("the view tab");
        fixture.click(&tab).idle(4);
        let caption_in_view = |fixture: &Fixture| {
            let seen = fixture.texts().iter().any(|run| run.text == ORIGINAL_CAPTION && run.clip.expand(0.5).contains_rect(run.rect));
            assert!(seen, "{view}: the caption is in view");
        };
        caption_in_view(&fixture);
        let footer = fixture.by_label("Save…").expect("the Save button").rect;
        let panes = pane_rects(&fixture);
        assert_eq!(panes.len(), count, "{view} shows {count} panes");
        assert!(panes.iter().all(|pane| pane.bottom() < footer.top()), "{view}: the panes {panes:?} end above the buttons at {footer:?}");

        let format = fixture.by_label("Format").expect("the Format row").rect;
        // Over the column's empty side: a wheel over a row steps its control.
        let left = fixture.texts().iter().find(|run| run.text == "Image Size").expect("the Image Size heading").rect.left();
        let side = pos2(left + 4.0, format.center().y);
        wheel_at(&mut fixture, side, -120.0);
        let scrolled = fixture.by_label("Format").expect("the Format row").rect;
        assert!(scrolled.top() < format.top(), "{view}: the settings scroll");
        let after = pane_rects(&fixture);
        assert_eq!(after, panes, "{view}: the panes stay where they are");
        assert_eq!(fixture.by_label(view).expect("the view tab").rect, tab.rect, "{view}: the tabs stay where they are");
        caption_in_view(&fixture);
        wheel_at(&mut fixture, side, 120.0);
    }

    // Four panes too tall for the window scroll apart from the settings.
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).idle(4);
    fixture.window(vec2(1000.0, 420.0)).idle(4);
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab").rect;
    let format = fixture.by_label("Format").expect("the Format row").rect;
    let first = pane_rects(&fixture).into_iter().min_by(|a, b| a.top().total_cmp(&b.top())).expect("the first pane");
    wheel_at(&mut fixture, first.center(), -120.0);
    let footer = fixture.by_label("Save…").expect("the Save button").rect;
    let last = pane_rects(&fixture).iter().map(|pane| pane.bottom()).fold(f32::MIN, f32::max);
    assert!(last < footer.top(), "the last pane at {last} scrolls above the buttons at {footer:?}");
    assert_eq!(fixture.by_label("4-Up").expect("the 4-Up tab").rect, tab, "the tabs stay where they are");
    assert_eq!(fixture.by_label("Format").expect("the Format row").rect, format, "the settings stay where they are");
}

/// A fitted view's zoom field reads the scale the panes show their picture at, also when a run of the pass only
/// measures the dialog.
#[trial]
fn the_zoom_field_reads_the_fitted_scale() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut measured = super::hosted::measured_fixture(&host);
    host.borrow_mut().open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    measured.idle(10);
    let (_, shown_once) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    for (kind, mut fixture) in [("measured", measured), ("shown once", shown_once)] {
        let tab = fixture.by_label("2-Up").expect("the 2-Up tab");
        fixture.click(&tab).idle(4);
        let well = pane_rects(&fixture)[0].size();
        let fitted = (well.x / IMAGE.width as f32).min(well.y / IMAGE.height as f32) * 100.0;
        let field = fixture.by_label("Zoom").expect("the zoom field").rect;
        let text = fixture.texts().iter().find(|run| field.contains(run.rect.center())).expect("the zoom shows").text.clone();
        let read: f32 = text.trim_end_matches('%').trim().parse().expect("a percentage");
        assert!((read - fitted).abs() < 1.0, "{kind}: the field reads {text} over a fit of {fitted}%");
    }
}

/// The settings rows whose place the small-window trials read: the first, the widest and the last.
const SETTINGS_ROWS: [&str; 5] = ["Format", "New…", "Width", "Unit", "Resample method"];

fn row_rect(fixture: &Fixture, label: &str) -> Rect {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).rect
}

/// Asserts that the first pane starts above the dialog's buttons, and that every pane and every settings row keeps
/// within the width between the dialog's margin and the edge of its buttons, with the settings `below` or beside the
/// panes.
fn assert_columns(fixture: &Fixture, case: &str, below: bool, expected_panes: usize) {
    let footer = row_rect(fixture, "Save…");
    let right = footer.right().max(row_rect(fixture, "Cancel").right()).max(row_rect(fixture, "Done").right());
    // The first view tab starts at the dialog's margin.
    let left = row_rect(fixture, "Original").left();
    let panes = pane_rects(fixture);
    assert_eq!(panes.len(), expected_panes, "{case}: the view shows all its panes");
    for pane in &panes {
        assert!(pane.left() >= left - 0.5 && pane.right() <= right + 0.5, "{case}: pane {pane:?} lies within {left}..={right}");
    }
    let first = panes.iter().copied().reduce(|a, b| if b.top() < a.top() { b } else { a }).expect("a pane shows");
    assert!(first.top() < footer.top(), "{case}: the first pane {first:?} starts above the buttons {footer:?}");
    let all = panes.iter().copied().reduce(|a, b| a.union(b)).expect("a pane shows");
    for label in SETTINGS_ROWS {
        let row = row_rect(fixture, label);
        assert!(row.left() >= left - 0.5 && row.right() <= right + 0.5, "{case}: {label} {row:?} is cut at the side");
        if below {
            assert!(row.top() >= all.bottom(), "{case}: {label} {row:?} is below the panes {all:?}");
        } else {
            assert!(row.left() >= all.right(), "{case}: {label} {row:?} is beside the panes {all:?}");
        }
    }
}

/// In a window too narrow for both columns the settings go below the panes in every view and one scroll reaches them
/// all; with room again they return beside the panes, whichever view was shown before (photocraft#9965).
#[trial]
fn the_settings_go_below_the_panes_in_a_small_window() {
    for room in [vec2(480.0, 360.0), vec2(640.0, 400.0)] {
        for (view, count) in [("Original", 1), ("Optimized", 1), ("2-Up", 2), ("4-Up", 4)] {
            let case = format!("{room:?} {view}");
            let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
            fixture.window(room).idle(4);
            // The zoom field, the dialog's first field, takes the wheel while it has the focus.
            fixture.key(Key::Tab, Modifiers::NONE).idle(2);
            let tab = fixture.by_label(view).expect("the view tab");
            fixture.click(&tab).idle(4);
            assert_columns(&fixture, &case, true, count);

            let footer = row_rect(&fixture, "Save…");
            let last = row_rect(&fixture, "Resample method");
            assert!(last.top() > footer.top(), "{case}: the last row starts out of view");
            let tabs = row_rect(&fixture, view);
            // The tabs' line has no field that takes the wheel.
            for _ in 0..8 {
                wheel_at(&mut fixture, pos2(footer.right() - 40.0, tabs.center().y), -240.0);
            }
            let last = row_rect(&fixture, "Resample method");
            assert!(last.bottom() < footer.top(), "{case}: the wheel brings the last row {last:?} above the buttons {footer:?}");

            fixture.window(vec2(800.0, 500.0)).idle(4);
            assert_columns(&fixture, &format!("{case}, then 800 by 500"), false, count);
        }
    }
}

/// Page Down on a settings button that has no use for it scrolls the body when the settings are below the panes.
#[trial]
fn page_down_scrolls_the_body_from_a_settings_button_in_a_small_window() {
    let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    fixture.window(vec2(640.0, 400.0)).idle(4);
    let new = fixture.by_label("New…").expect("the New… button");
    fixture.access(AccessActionKind::Focus, &new).settle();
    assert_eq!(fixture.focused().map(NodeKey::of), Some(new.node), "New… has focus before Page Down");

    let tops = |fixture: &Fixture| ["Format", "4-Up", "Save…"].map(|label| row_rect(fixture, label).top());
    let before = tops(&fixture);
    fixture.key(Key::PageDown, Modifiers::NONE).settle();
    let after = tops(&fixture);
    let [settings, tabs, footer] = [0, 1, 2].map(|at| before[at] - after[at]);
    assert!(settings > 0.0, "Page Down moves the settings up");
    assert!((tabs - settings).abs() < 0.5, "the previews move with them: {tabs} and {settings}");
    assert_eq!(footer, 0.0, "the buttons stay");
}

/// The focused field keeps the focus when a change of the window's width moves the settings below the panes or back.
#[trial]
fn a_field_keeps_the_focus_when_the_settings_move() {
    for label in ["Zoom", "Width"] {
        let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
        let field = fixture.by_label(label).expect("the field");
        fixture.click(&field).idle(2);
        let focused = fixture.focused();
        assert!(focused.is_some(), "a click focuses {label}");
        for (room, below) in [(vec2(640.0, 400.0), true), (vec2(1000.0, 700.0), false)] {
            fixture.window(room).idle(4);
            let case = format!("{label} at {room:?}");
            assert_columns(&fixture, &case, below, 2);
            assert_eq!(fixture.focused(), focused, "{case}: the focus stays");
            assert_eq!(fixture.by_label(label).map(|field| field.node), Some(field.node), "{case}: the field keeps its id");
        }
    }
}

/// The comfortable density has wider rows, so in the same window its settings go below the panes where the compact
/// density keeps them beside.
#[trial]
fn the_width_that_moves_the_settings_follows_the_density() {
    for (density, below) in [(Size::Compact, false), (Size::Comfortable, true)] {
        let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
        fixture.density(density).window(vec2(800.0, 500.0)).idle(4);
        assert_columns(&fixture, &format!("{density:?}"), below, 2);
    }
}

/// The dialog's rect: the largest layer shown.
fn dialog_rect(fixture: &Fixture) -> Rect {
    craft_ui::testing::snapshot::layer_rects(fixture.ctx()).into_iter().max_by(|a, b| a.area().total_cmp(&b.area())).expect("the dialog is shown")
}

/// A view with fewer panes keeps the dialog's size, and the user can make it bigger by its edge (photocraft#21264).
#[trial]
fn the_dialog_keeps_its_size_across_views_and_resizes_by_its_edge() {
    let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let tab = fixture.by_label("2-Up").expect("the 2-Up tab");
    fixture.click(&tab).idle(4);
    let two_up = dialog_rect(&fixture);
    let tab = fixture.by_label("Original").expect("the Original tab");
    fixture.click(&tab).idle(4);
    let one_pane = dialog_rect(&fixture);
    assert!((one_pane.width() - two_up.width()).abs() < 0.5, "one pane keeps the width: {one_pane:?} after {two_up:?}");

    fixture.drag_at(pos2(one_pane.right() - 1.0, one_pane.center().y), vec2(120.0, 0.0)).idle(4);
    let dragged = dialog_rect(&fixture);
    assert!(dragged.width() > one_pane.width() + 60.0, "the right edge widens the dialog: {dragged:?} from {one_pane:?}");
}

/// The tool strip's items, top to bottom.
const TOOL_STRIP: [&str; 6] = ["Hand Tool", "Slice Select Tool", "Zoom Tool", "Eyedropper Tool", "Eyedropper Color", "Toggle Slices Visibility"];

/// Whether the strip item named `name` is pressed (the active tool, or slices shown).
fn pressed(fixture: &Fixture, name: &str) -> bool {
    let item = fixture.by_label(name).expect("the strip item");
    fixture.tree().toggled_of(item.node) == Some(Mixed::Same(true))
}

/// Makes `name` the active tool with a click.
fn pick_tool(fixture: &mut Fixture, name: &str) {
    let tool = fixture.by_label(name).expect("the tool");
    fixture.click(&tool).idle(2);
}

/// The panes' zoom as the automation reads it; `None` while they fit.
fn zoom(host: &Rc<RefCell<DialogHost>>) -> Option<f64> {
    let fields = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(|web| web.json_fields()).expect("the fields");
    fields["zoom"].as_f64()
}

/// The strip runs down the left edge, beside the panes, in the reference order (photocraft#26515); Hand is active when
/// the dialog opens, and a picked tool is the one pressed.
#[trial]
fn the_tool_strip_lists_its_items_down_the_left_edge_with_hand_active() {
    let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices()));
    let items: Vec<_> = TOOL_STRIP.iter().map(|name| fixture.by_label(name).expect("the strip has the item")).collect();
    for (pair, names) in items.windows(2).zip(TOOL_STRIP.windows(2)) {
        assert!(pair[0].center().y < pair[1].center().y, "{} comes before {}", names[0], names[1]);
    }
    let panes = pane_rects(&fixture);
    assert!(!panes.is_empty(), "the panes show");
    for (item, name) in items.iter().zip(TOOL_STRIP) {
        assert!(panes.iter().all(|pane| item.rect.right() <= pane.left()), "{name} lies left of the panes");
    }
    assert!(pressed(&fixture, "Hand Tool"), "Hand is active when the dialog opens");
    assert!(!pressed(&fixture, "Zoom Tool"));

    pick_tool(&mut fixture, "Zoom Tool");
    assert!(pressed(&fixture, "Zoom Tool"), "the picked tool is active");
    assert!(!pressed(&fixture, "Hand Tool"), "one tool is active at a time");
    pick_tool(&mut fixture, "Zoom Tool");
    assert!(pressed(&fixture, "Zoom Tool"), "a click on the active tool keeps it");
}

/// The tools work by keyboard: Space on a focused tool makes it active.
#[trial]
fn space_on_a_focused_tool_makes_it_active() {
    let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let tool = fixture.by_label("Eyedropper Tool").expect("the Eyedropper tool");
    fixture.access(AccessActionKind::Focus, &tool).idle(1);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    assert!(pressed(&fixture, "Eyedropper Tool"), "Space activates the focused tool");
    assert!(!pressed(&fixture, "Hand Tool"));
}

/// With Zoom a click zooms in one step and Alt-click zooms out; the click selects no slice.
#[trial]
fn the_zoom_tool_zooms_in_on_a_click_and_out_on_an_alt_click() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    let before = zoom(&host).expect("100% is a zoom");
    pick_tool(&mut fixture, "Zoom Tool");
    click_picture(&mut fixture, pos2(150.0, 50.0));
    fixture.settle();
    let zoomed = zoom(&host).expect("the click zooms");
    assert!(zoomed > before, "a click zooms in: {zoomed} from {before}");
    assert_eq!(current(&host).slices, WebSlices::All, "a Zoom click selects no slice");

    fixture.advance(1.0);
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    fixture.hold(Modifiers::ALT);
    fixture.click_at(pane.rect.center()).idle(2);
    fixture.hold(Modifiers::NONE);
    fixture.settle();
    let out = zoom(&host).expect("Alt-click zooms");
    assert!(out < zoomed, "Alt-click zooms out: {out} from {zoomed}");
}

/// A Zoom click keeps the picture point under the pointer where it is, once the picture is larger than the pane (a
/// picture that fits stays centred): the Eyedropper reads the same point at the same place before and after.
#[trial]
fn the_zoom_tool_zooms_about_the_clicked_point() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    let spot = pane.rect.center() + vec2(60.0, 30.0);
    let point_at_spot = |fixture: &mut Fixture| {
        pick_tool(fixture, "Eyedropper Tool");
        fixture.advance(1.0);
        fixture.click_at(spot).idle(2);
        let sample = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_eyedropper_sample);
        sample.expect("the spot is on the picture").1
    };
    pick_tool(&mut fixture, "Zoom Tool");
    for _ in 0..12 {
        let covers = |zoom: f64| {
            zoom * f64::from(IMAGE.width) > f64::from(pane.rect.width()) && zoom * f64::from(IMAGE.height) > f64::from(pane.rect.height())
        };
        if zoom(&host).is_some_and(covers) {
            break;
        }
        fixture.advance(1.0);
        fixture.click_at(spot).idle(2);
        fixture.settle();
    }
    let before = point_at_spot(&mut fixture);
    let zoom_before = zoom(&host).expect("zoomed");
    pick_tool(&mut fixture, "Zoom Tool");
    fixture.advance(1.0);
    fixture.click_at(spot).idle(2);
    fixture.settle();
    assert!(zoom(&host).is_some_and(|zoom| zoom > zoom_before), "the click zooms in further");
    let after = point_at_spot(&mut fixture);
    assert!((after - before).length() < 1.0, "the point under the pointer stays: {after:?} from {before:?}");
}

/// Quick clicks stay the tool's: the second of two Zoom clicks zooms a second step instead of returning the panes to
/// fit, and the second of two Eyedropper clicks takes a sample and leaves the zoom alone.
#[trial]
fn quick_clicks_stay_with_the_zoom_and_eyedropper_tools() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    let before = zoom(&host).expect("100% is a zoom");
    pick_tool(&mut fixture, "Zoom Tool");
    fixture.advance(1.0);
    click_picture(&mut fixture, pos2(100.0, 50.0));
    fixture.settle();
    let once = zoom(&host).expect("the click zooms");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    fixture.click_at(pane.rect.center()).idle(2);
    fixture.click_at(pane.rect.center()).idle(2);
    fixture.settle();
    let after = zoom(&host).expect("quick clicks do not return the panes to fit");
    assert!(once > before && after > once, "each quick click zooms a step: {before}, {once}, {after}");

    pick_tool(&mut fixture, "Eyedropper Tool");
    fixture.advance(1.0);
    let take = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_eyedropper_sample);
    fixture.click_at(pane.rect.center()).idle(2);
    assert!(take(&host).is_some(), "the first click takes a sample");
    fixture.click_at(pane.rect.center()).idle(2);
    assert!(take(&host).is_some(), "a quick second click takes a sample too");
    fixture.settle();
    assert_eq!(zoom(&host), Some(after), "and keeps the zoom");
}

/// Zoom and Eyedropper work by keyboard: Space on the focused pane is the tool's click at the pane's centre.
#[trial]
fn space_on_a_focused_pane_is_the_tools_click_at_its_centre() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    let before = zoom(&host).expect("100% is a zoom");
    let take = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_eyedropper_sample);
    let space_on_pane = |fixture: &mut Fixture| {
        let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
        fixture.access(AccessActionKind::Focus, &pane).idle(1);
        fixture.key(Key::Space, Modifiers::NONE).idle(3);
    };

    space_on_pane(&mut fixture);
    assert_eq!(zoom(&host), Some(before), "with Hand, Space on a pane does nothing");
    assert_eq!(current(&host).slices, WebSlices::All);

    pick_tool(&mut fixture, "Eyedropper Tool");
    space_on_pane(&mut fixture);
    let (pane, point) = take(&host).expect("Space takes a sample");
    assert_eq!(pane, WebPane::Original, "the sample names the focused pane");
    let centre = pos2(IMAGE.width as f32 / 2.0, IMAGE.height as f32 / 2.0);
    assert!((point - centre).length() < 1.5, "the sample is the pixel at the pane's centre: {point:?}");

    pick_tool(&mut fixture, "Zoom Tool");
    space_on_pane(&mut fixture);
    fixture.settle();
    assert!(zoom(&host).is_some_and(|zoom| zoom > before), "Space zooms in with the Zoom tool");
}

/// The sample the host has not taken yet.
fn taken(host: &Rc<RefCell<DialogHost>>) -> Option<(WebPane, Pos2)> {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_eyedropper_sample)
}

/// The pane of a Zoom or Eyedropper tool advertises a Click to assistive technology (Hand's does not), and invoking it
/// acts at the pane's sample point, as Space does.
#[trial]
fn a_tool_pane_advertises_click_and_it_acts_at_the_sample_point() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    let before = zoom(&host).expect("100% is a zoom");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    assert!(!fixture.tree().declares_key(pane.node, Declared::Click), "with Hand the pane offers no click");

    pick_tool(&mut fixture, "Eyedropper Tool");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    assert!(fixture.tree().declares_key(pane.node, Declared::Click), "the Eyedropper pane offers a click");
    fixture.access(AccessActionKind::Click, &pane).idle(3);
    let (from, point) = taken(&host).expect("the Click action takes a sample");
    assert_eq!(from, WebPane::Original, "the sample names the pane");
    let centre = pos2(IMAGE.width as f32 / 2.0, IMAGE.height as f32 / 2.0);
    assert!((point - centre).length() < 1.5, "the sample is at the pane's centre: {point:?}");

    pick_tool(&mut fixture, "Zoom Tool");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    assert!(fixture.tree().declares_key(pane.node, Declared::Click), "the Zoom pane offers a click");
    fixture.access(AccessActionKind::Click, &pane).settle();
    assert!(zoom(&host).is_some_and(|zoom| zoom > before), "the Click action zooms in");

    pick_tool(&mut fixture, "Hand Tool");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    assert!(!fixture.tree().declares_key(pane.node, Declared::Click), "Hand takes the click away again");
}

/// The arrow keys move the tool's sample point by picture pixels, and Shift by ten, to every edge pixel: in a picture
/// that fits its pane, where the view cannot pan, and in one larger than the pane. Space samples there, and the pane
/// names the point.
#[trial]
fn the_arrow_keys_move_the_sample_point_to_every_pixel() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    pick_tool(&mut fixture, "Eyedropper Tool");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    assert!(pane.rect.width() > IMAGE.width as f32 && pane.rect.height() > IMAGE.height as f32, "the picture fits its pane: {:?}", pane.rect);
    fixture.access(AccessActionKind::Focus, &pane).idle(1);
    let press = |fixture: &mut Fixture, key: Key, times: usize, modifiers: Modifiers| {
        for _ in 0..times {
            fixture.key(key, modifiers).idle(2);
        }
    };
    let sample = |fixture: &mut Fixture| {
        fixture.key(Key::Space, Modifiers::NONE).idle(3);
        taken(&host).expect("Space takes a sample").1
    };

    let centre = sample(&mut fixture);
    press(&mut fixture, Key::ArrowRight, 3, Modifiers::NONE);
    press(&mut fixture, Key::ArrowDown, 2, Modifiers::NONE);
    let moved = sample(&mut fixture);
    assert!((moved.x - centre.x - 3.0).abs() < 0.01 && (moved.y - centre.y - 2.0).abs() < 0.01, "one pixel a press: {centre:?} to {moved:?}");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    let name = fixture.tree().description_of(pane.node).unwrap_or_default();
    assert!(name.contains(&format!("{}, {}", moved.x.floor(), moved.y.floor())), "the pane names the point: {name:?}");

    press(&mut fixture, Key::ArrowRight, 30, Modifiers::SHIFT);
    press(&mut fixture, Key::ArrowDown, 30, Modifiers::SHIFT);
    let far = sample(&mut fixture);
    assert!(far.x > IMAGE.width as f32 - 1.0 && far.x < IMAGE.width as f32, "the last column: {far:?}");
    assert!(far.y > IMAGE.height as f32 - 1.0 && far.y < IMAGE.height as f32, "the last row: {far:?}");
    press(&mut fixture, Key::ArrowLeft, 30, Modifiers::SHIFT);
    press(&mut fixture, Key::ArrowUp, 30, Modifiers::SHIFT);
    let near = sample(&mut fixture);
    assert!(near.x < 1.0 && near.y < 1.0, "the first column and row: {near:?}");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "zoom", 8.0.into()).expect("8 is a zoom");
    fixture.idle(3);
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    assert!(pane.rect.width() < IMAGE.width as f32 * 8.0, "the picture is larger than its pane now");
    press(&mut fixture, Key::ArrowRight, 30, Modifiers::SHIFT);
    press(&mut fixture, Key::ArrowDown, 30, Modifiers::SHIFT);
    let corner = sample(&mut fixture);
    assert!(corner.x > IMAGE.width as f32 - 1.0 && corner.y > IMAGE.height as f32 - 1.0, "the bottom right pixel of a larger picture: {corner:?}");
    press(&mut fixture, Key::ArrowLeft, 30, Modifiers::SHIFT);
    press(&mut fixture, Key::ArrowUp, 30, Modifiers::SHIFT);
    let origin = sample(&mut fixture);
    assert!(origin.x < 1.0 && origin.y < 1.0, "the top left pixel of a larger picture: {origin:?}");
}

/// An Eyedropper sample lies on the picture's pixels: a click on its right or bottom edge is the last column or row,
/// and a picture with no pixels gives none.
#[trial]
fn an_eyedropper_sample_is_a_pixel_of_the_picture() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    pick_tool(&mut fixture, "Eyedropper Tool");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    let (width, height) = (IMAGE.width as f32, IMAGE.height as f32);
    for edge in [vec2(width / 2.0, 0.0), vec2(0.0, height / 2.0), vec2(width / 2.0, height / 2.0), vec2(-width / 2.0, -height / 2.0)] {
        fixture.advance(1.0);
        fixture.click_at(pane.rect.center() + edge).idle(2);
        let (_, point) = taken(&host).expect("a click on the picture's edge takes a sample");
        assert!((0.0..width).contains(&point.x) && (0.0..height).contains(&point.y), "the sample is a pixel of the picture: {point:?}");
    }

    let empty = SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(0.0, 100.0));
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, empty));
    pick_tool(&mut fixture, "Eyedropper Tool");
    let pane = fixture.by_label(ORIGINAL_PANE).expect("the Original pane");
    fixture.click_at(pane.rect.center()).idle(2);
    assert_eq!(taken(&host), None, "a click on a picture with no pixels takes no sample");
    fixture.access(AccessActionKind::Focus, &pane).idle(1);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    assert_eq!(taken(&host), None, "nor does Space");
}

/// The navigation hint under the zoom row follows the tool: the double-click fit is Hand's and Slice Select's, and Zoom
/// and Eyedropper say what their clicks and Space do.
#[trial]
fn the_navigation_hint_follows_the_tool() {
    let (_, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let hint = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|painted| painted.text.contains(text));
    for (tool, fits) in [("Hand Tool", true), ("Zoom Tool", false), ("Eyedropper Tool", false), ("Slice Select Tool", true)] {
        pick_tool(&mut fixture, tool);
        assert_eq!(hint(&fixture, "Double-click to fit"), fits, "{tool}: the double-click fit is listed only where it works");
    }
    pick_tool(&mut fixture, "Zoom Tool");
    assert!(hint(&fixture, "Click to zoom in"), "Zoom says what a click does");
    assert!(hint(&fixture, "Space zooms"), "and Space");
    pick_tool(&mut fixture, "Eyedropper Tool");
    assert!(hint(&fixture, "Click to sample a colour"), "Eyedropper says what a click does");
    assert!(hint(&fixture, "Space samples"), "and Space");
}

/// The host's Eyedropper answer is announced once, with the colour's name and hexadecimal value: not at opening, and
/// not again on the passes that follow.
#[trial]
fn the_eyedropper_answer_is_announced() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let said = |fixture: &Fixture| {
        take_output(fixture.ctx()).announcements.iter().filter(|text| text.contains("Eyedropper Color")).cloned().collect::<Vec<_>>()
    };
    assert!(said(&fixture).is_empty(), "nothing is announced at opening");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_eyedropper(Srgba::rgb(1.0, 0.0, 0.0));
    fixture.idle(2);
    let announced = said(&fixture);
    assert_eq!(announced.len(), 1, "the answer is announced once: {announced:?}");
    assert!(announced[0].contains("#FF0000"), "with its hexadecimal value: {announced:?}");
    fixture.idle(4);
    assert!(said(&fixture).is_empty(), "later passes repeat nothing");
}

/// With Slice Select a click selects a slice and Shift-click adds one, as a pane click does.
#[trial]
fn the_slice_select_tool_selects_slices() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    pick_tool(&mut fixture, "Slice Select Tool");
    click_picture(&mut fixture, pos2(50.0, 50.0));
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1]), "a click selects the slice under it");
    fixture.advance(1.0);
    fixture.hold(Modifiers::SHIFT);
    click_picture(&mut fixture, pos2(150.0, 50.0));
    fixture.hold(Modifiers::NONE);
    assert_eq!(current(&host).slices, WebSlices::Selected(vec![1, 2]), "Shift adds a slice");
}

/// With Eyedropper a click asks the host for the pixel under it, and the host's answer is the eyedropper colour, black
/// until then.
#[trial]
fn the_eyedropper_takes_the_clicked_pixel_into_its_swatch() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices()));
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    let color = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<HostedSaveForWeb>().map(|web| web.eyedropper_color()).expect("open");
    assert_eq!(color(&host), [0, 0, 0], "the eyedropper colour is black at first");

    pick_tool(&mut fixture, "Eyedropper Tool");
    click_picture(&mut fixture, pos2(30.0, 40.0));
    let sample = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_eyedropper_sample);
    let (pane, point) = sample.expect("the click asks for its pixel");
    assert_eq!(pane, WebPane::Original, "the sample names the pane clicked");
    assert!((point - pos2(30.0, 40.0)).length() < 1.5, "the sample is the pixel clicked: {point:?}");
    assert_eq!(current(&host).slices, WebSlices::All, "an Eyedropper click selects no slice");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_eyedropper(Srgba::rgb(1.0, 0.0, 0.0));
    fixture.settle();
    assert_eq!(color(&host), [255, 0, 0], "the host's answer is the eyedropper colour");
    let fields = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(|web| web.json_fields()).expect("the fields");
    assert_eq!(fields["eyedropperColor"].as_str(), Some("#ff0000"), "automation reads the eyedropper colour");
}

/// How many closed outlines the pass strokes inside the panes: the slices' outlines, while they show.
fn outlines_in_panes(fixture: &mut Fixture) -> usize {
    fn count(shape: &egui::Shape, panes: &[Rect]) -> usize {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().map(|shape| count(shape, panes)).sum(),
            egui::Shape::Path(path) if path.closed => {
                let bounds = shape.visual_bounding_rect();
                usize::from(panes.iter().any(|pane| pane.expand(2.0).contains_rect(bounds)))
            }
            _ => 0,
        }
    }
    let panes = pane_rects(fixture);
    fixture.frame_shapes().iter().map(|shape| count(shape, &panes)).sum()
}

/// Toggle Slices Visibility hides and shows the slices, and is disabled while the document has none.
#[trial]
fn toggle_slices_visibility_follows_the_slices() {
    let (_, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let toggle = fixture.by_label("Toggle Slices Visibility").expect("the toggle");
    assert!(fixture.tree().is_disabled_key(toggle.node), "no slices, no toggle");

    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices()));
    let toggle = fixture.by_label("Toggle Slices Visibility").expect("the toggle");
    assert!(!fixture.tree().is_disabled_key(toggle.node), "slices enable the toggle");
    assert!(pressed(&fixture, "Toggle Slices Visibility"), "the slices show at first");
    let shown = outlines_in_panes(&mut fixture);
    assert!(shown >= slices().len(), "each slice is outlined: {shown}");
    fixture.click(&toggle).idle(2);
    assert!(!pressed(&fixture, "Toggle Slices Visibility"), "a click hides them");
    let hidden = outlines_in_panes(&mut fixture);
    assert!(hidden + slices().len() <= shown, "the outlines are gone: {hidden} of {shown}");
    let actual = fixture.by_label("100%").expect("the 100% button");
    fixture.click(&actual).settle();
    click_picture(&mut fixture, pos2(50.0, 50.0));
    assert_eq!(current(&host).slices, WebSlices::All, "a click selects no slice while they are hidden");
    fixture.advance(1.0);
    fixture.click(&toggle).idle(2);
    assert!(pressed(&fixture, "Toggle Slices Visibility"), "a second click shows them");
    assert_eq!(outlines_in_panes(&mut fixture), shown, "the outlines are back");
}

/// The automation picks the tool and hides the slices as the strip does, and reads both back.
#[trial]
fn automation_picks_the_tool_and_hides_the_slices() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).slices(slices()));
    let field = |host: &Rc<RefCell<DialogHost>>, name: &str| {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(|web| web.json_fields()).expect("the fields")[name].clone()
    };
    let set = |host: &Rc<RefCell<DialogHost>>, fixture: &Fixture, name: &str, value: serde_json::Value| {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), name, value)
    };
    assert_eq!(field(&host, "tool"), "hand");
    assert_eq!(field(&host, "slicesVisible"), true);

    set(&host, &fixture, "tool", "zoom".into()).expect("zoom is a tool");
    set(&host, &fixture, "slicesVisible", false.into()).expect("the document has slices");
    fixture.idle(3);
    assert!(pressed(&fixture, "Zoom Tool"), "the strip shows the tool the automation picked");
    assert!(!pressed(&fixture, "Toggle Slices Visibility"), "and that the slices are hidden");
    assert_eq!(field(&host, "tool"), "zoom");
    assert_eq!(field(&host, "slicesVisible"), false);
    assert!(set(&host, &fixture, "tool", "lasso".into()).is_err(), "an unknown tool is refused");

    pick_tool(&mut fixture, "Slice Select Tool");
    assert_eq!(field(&host, "tool"), "sliceSelect", "the automation reads the tool the strip picked");

    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    assert_eq!(field(&host, "slicesVisible"), false, "no slices, none visible");
    assert!(set(&host, &fixture, "slicesVisible", true.into()).is_err(), "no slices to show");
}

/// A host that opts in gets the preview colour list below Convert to sRGB, with its four entries in order and Monitor
/// Color chosen; a pick is the setting and asks for new previews with it, a preset neither sets it nor stops matching
/// over it, the Optimize result stays, since the file is the same, and an Optimize answer found from the settings
/// before the pick keeps the pick (photocraft#26492). Without the opt-in there is no list: an app that does not apply
/// the choice must not offer it.
#[trial]
fn the_preview_color_list_sits_below_convert_to_srgb_and_asks_for_new_previews() {
    let mut preset_options = SaveForWebOptions::default();
    preset_options.format = WebFormat::Png24;
    let preset = WebPreset::new("PNG exact", preset_options);
    let (_plain, plain) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    assert!(plain.by_label("Preview Color").is_none(), "no list without the opt-in");

    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).presets(vec![preset.clone()]).preview_color().optimize();
    let (host, mut fixture) = open(web);
    assert_eq!(current(&host).preview_color, WebPreviewColor::MonitorColor, "Monitor Color is the default");
    let before_the_pick = current(&host);
    let found = OptimizeAnswer::new(Some(before_the_pick.clone()), 1000, 1000, true);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_optimize(Ok(found));
    fixture.idle(4);
    let result_line = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text.starts_with("Optimized to"));
    assert!(result_line(&fixture), "the Optimize result shows");
    let srgb = fixture.by_label("Convert to sRGB").expect("the Convert to sRGB check box").rect;
    let metadata = fixture.by_label("Metadata").expect("the Metadata list").rect;
    let list = fixture.by_label("Preview Color").expect("the preview colour list");
    assert!(list.rect.top() >= srgb.bottom() - 0.5, "the list is below Convert to sRGB: {:?} under {srgb:?}", list.rect);
    assert!(list.rect.bottom() <= metadata.top() + 0.5, "and above Metadata: {:?} over {metadata:?}", list.rect);
    let first = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").wanted_variants();
    let first = first.iter().map(|wanted| wanted.request.revision).max().unwrap_or(0);

    fixture.click(&list).settle();
    let names = ["Monitor Color", "Legacy Macintosh (No Color Management)", "Internet Standard RGB (No Color Management)", "Use Document Profile"];
    let tops: Vec<f32> = names.iter().map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("the {name} entry")).rect.top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the entries are in order: {tops:?}");
    let legacy = fixture.by_label(names[1]).expect("the Legacy Macintosh entry");
    fixture.click(&legacy).settle();
    assert_eq!(current(&host).preview_color, WebPreviewColor::LegacyMacintosh, "the pick is the setting");

    let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").wanted_variants();
    let asked = wanted.iter().find(|wanted| wanted.index == 0).expect("the pick asks for a new preview");
    assert!(asked.request.revision > first, "a new revision");
    assert_eq!(asked.request.options.preview_color, WebPreviewColor::LegacyMacintosh, "the request carries the preview colour");
    assert!(result_line(&fixture), "the Optimize result stays through a preview colour pick");

    let picker = fixture.by_label("Preset").expect("the Preset list");
    fixture.click(&picker).idle(2);
    let entry = fixture.by_label("PNG exact").expect("the preset entry");
    fixture.click(&entry).idle(4);
    assert_eq!(current(&host).format, WebFormat::Png24, "the preset is applied");
    assert_eq!(current(&host).preview_color, WebPreviewColor::LegacyMacintosh, "a preset keeps the picked preview colour");
    assert!(preset.is_set_in(&current(&host)), "the preview colour is not a preset setting");

    let late = OptimizeAnswer::new(Some(before_the_pick.clone()), 1000, 1000, true);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").answer_optimize(Ok(late));
    fixture.idle(4);
    assert_eq!(current(&host).format, before_the_pick.format, "the answer's settings are taken");
    assert_eq!(current(&host).preview_color, WebPreviewColor::LegacyMacintosh, "an answer from before the pick keeps the picked preview colour");
}

/// The JPEG quality name list left of Quality: a name sets its quality, and a quality shows the name whose range holds
/// it.
#[trial]
fn the_jpeg_quality_name_and_the_quality_follow_each_other() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    assert_eq!(current(&host).format, WebFormat::Jpeg);
    let name = fixture.by_label("Quality name").expect("the quality name list");
    let quality = fixture.by_label("Quality").expect("the Quality slider");
    assert!(name.rect.right() <= quality.rect.left() + 1.0, "the name list {:?} is left of Quality {:?}", name.rect, quality.rect);

    let mut picked = Vec::new();
    for entry in ["Low", "Medium", "High", "Very High", "Maximum"] {
        let name = fixture.by_label("Quality name").expect("the quality name list");
        fixture.click(&name).settle();
        let item = fixture.by_label(entry).expect("the quality name entry");
        fixture.click(&item).settle();
        picked.push(current(&host).quality);
    }
    assert!(picked.windows(2).all(|pair| pair[0] < pair[1]), "each name sets a higher quality than the one before: {picked:?}");
    assert_eq!(picked.last(), Some(&100), "Maximum sets the most quality");

    for (typed, shown) in
        [(0, "Low"), (29, "Low"), (30, "Medium"), (59, "Medium"), (60, "High"), (79, "High"), (80, "Very High"), (99, "Very High"), (100, "Maximum")]
    {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "quality", typed.into()).unwrap();
        fixture.settle();
        let name = fixture.by_label("Quality name").expect("the quality name list");
        assert_eq!(fixture.tree().value_of(name.node), Some(shown), "quality {typed} reads as {shown}");
        assert_eq!(current(&host).quality, typed, "showing the name leaves the quality");
    }
}

/// Escape in the open quality name list puts back the quality from before the list opened, not the quality of the
/// name the arrow keys reached or of the name the list opened on.
#[trial]
fn escape_in_the_jpeg_quality_name_list_puts_the_quality_back() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "quality", 45.into()).unwrap();
    fixture.settle();
    let name = fixture.by_label("Quality name").expect("the quality name list");
    fixture.click(&name).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
    assert_ne!(current(&host).quality, 45, "the arrow key previews the next name's quality");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(current(&host).quality, 45, "Escape puts back the quality from before the list opened");
}

/// A quality the app sets while the quality name list previews one stays: neither the cancel that write causes nor a
/// later Escape puts back the quality from before the list opened.
#[trial]
fn a_quality_set_under_the_open_jpeg_quality_name_list_stays() {
    // A quality with another name ends the list's gesture itself; one with the previewed name leaves the list open.
    for (set, escape, why) in [(90, false, "a quality with another name"), (65, true, "a quality with the previewed name")] {
        let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "quality", 45.into()).unwrap();
        fixture.settle();
        let name = fixture.by_label("Quality name").expect("the quality name list");
        fixture.click(&name).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
        let previewed = current(&host).quality;
        assert!(previewed != 45 && previewed != set, "the arrow key previews the next name's quality: {previewed}");
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "quality", set.into()).unwrap();
        fixture.idle(4);
        assert_eq!(current(&host).quality, set, "{why} stays once the list sees it");
        if escape {
            fixture.key(Key::Escape, Modifiers::NONE).idle(4);
            assert_eq!(current(&host).quality, set, "{why} stays after Escape closes the list");
        }
    }
}

/// The app may set the very quality the list previews, by itself or in a preset: a later Escape leaves it. Setting
/// another field does not keep the preview.
#[trial]
fn escape_keeps_only_a_previewed_jpeg_quality_the_app_set() {
    for field in ["quality", "preset", "blur"] {
        let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).blur());
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "quality", 45.into()).unwrap();
        fixture.settle();
        let name = fixture.by_label("Quality name").expect("the quality name list");
        fixture.click(&name).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
        let previewed = current(&host).quality;
        assert_ne!(previewed, 45, "the arrow key previews the next name's quality");

        let mut preset = SaveForWebOptions::default();
        preset.quality = previewed;
        preset.blur = 1.0;
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_presets(vec![WebPreset::new("Soft", preset)]);
        let value = match field {
            "quality" => previewed.into(),
            "preset" => "Soft".into(),
            _ => 1.0.into(),
        };
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), field, value).unwrap();
        fixture.idle(4);
        fixture.key(Key::Escape, Modifiers::NONE).idle(4);
        let kept = if field == "blur" { 45 } else { previewed };
        assert_eq!(current(&host).quality, kept, "Escape after automation sets {field}");
    }
}

/// A host Reset under the open quality name list restores the opening quality, which the list may preview at that moment.
/// A later Escape leaves it.
#[trial]
fn escape_leaves_the_jpeg_quality_a_host_reset_restored() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).blur());
    let ctx = fixture.ctx().clone();
    let id = host.borrow().get::<HostedSaveForWeb>().expect("the dialog is open").id();
    let opening = current(&host);
    for (field, value) in [("quality", 45.into()), ("blur", 0.5.into())] {
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{field} is set");
    }
    fixture.settle();
    let name = fixture.by_label("Quality name").expect("the quality name list");
    fixture.click(&name).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
    let previewed = current(&host);
    assert_eq!(previewed.quality, opening.quality, "the arrow key previews the opening quality");
    assert_ne!(previewed, opening, "the blur is still the edited one");

    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the dialog has a Reset");
    fixture.idle(4);
    assert_eq!(current(&host), opening, "Reset restores the opening settings");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(current(&host), opening, "Escape leaves the restored settings");
}

/// Presets the app sets while the quality name list previews a quality take JPEG's rows away and bring them back: the
/// list's gesture ends once it shows again, and the quality the last preset set stays.
#[trial]
fn a_preset_that_brings_the_jpeg_rows_back_keeps_its_quality() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "quality", 45.into()).unwrap();
    fixture.settle();
    let name = fixture.by_label("Quality name").expect("the quality name list");
    fixture.click(&name).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
    let previewed = current(&host).quality;
    assert_ne!(previewed, 45, "the arrow key previews the next name's quality");

    // Both presets hold the previewed quality, so the quality alone does not tell the list the app wrote it.
    let mut away = gif(16);
    away.quality = previewed;
    let mut back = SaveForWebOptions::default();
    back.quality = previewed;
    let presets = vec![WebPreset::new("Away", away), WebPreset::new("Back", back)];
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_presets(presets);
    for preset in ["Away", "Back"] {
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "preset", preset.into()).unwrap();
        fixture.idle(4);
    }
    assert_eq!(current(&host).format, WebFormat::Jpeg);
    assert_eq!(current(&host).quality, previewed, "the preset's quality stays once the list shows again");
}

/// JPEG's Blur shows only for an app that turned it on, since only that app's encoder applies it; the quality name
/// list needs no encoder and always shows.
#[trial]
fn the_jpeg_blur_field_shows_only_when_the_app_turns_it_on() {
    let (_host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    assert!(fixture.by_label("Quality name").is_some(), "the quality name list needs no encoder support");
    assert!(fixture.by_label("Blur").is_none(), "no Blur field until the app turns it on");
    let (_host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).blur());
    assert!(fixture.by_label("Blur").is_some(), "the Blur field shows once the app turns it on");
}

/// Automation's `blur` field is refused while the app has not turned Blur on, and leaves the setting at no blur.
#[trial]
fn automation_refuses_blur_until_the_app_turns_it_on() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let result = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "blur", 1.5.into());
    assert!(result.is_err(), "blur is refused without the app's opt-in: {result:?}");
    assert_eq!(current(&host).blur, 0.0, "a refused blur leaves no blur");
}

/// JPEG's Blur takes 0.00 to 2.00 and holds typed and scripted numbers past either end to it; settings remembered
/// before Blur existed read as no blur.
#[trial]
fn the_jpeg_blur_field_holds_its_range() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).blur());
    let blur = |fixture: &mut Fixture, value: &str| {
        let field = fixture.by_label("Blur").expect("the Blur field");
        fixture.click(&field).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(value).key(Key::Tab, Modifiers::NONE).idle(4);
    };
    blur(&mut fixture, "1.25");
    assert!((current(&host).blur - 1.25).abs() < 1e-9, "a number in the range is kept");
    blur(&mut fixture, "5");
    let most = current(&host).blur;
    blur(&mut fixture, "-1");
    let least = current(&host).blur;
    assert!(most > 1.25 && most <= 2.0, "a number past the top is held to the top: {most}");
    assert!(least < most && least >= 0.0, "a number below the bottom is held to the bottom: {least}");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "blur", 9.0.into()).unwrap();
    assert_eq!(current(&host).blur, most, "automation is held to the same top");

    let two_decimals = |blur: f64| ((blur * 100.0).round() / 100.0 - blur).abs() < 1e-9;
    blur(&mut fixture, "1.234");
    let typed = current(&host).blur;
    assert!(two_decimals(typed) && typed > 1.0 && typed < 2.0, "a typed third decimal is not kept: {typed}");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "blur", 0.123.into()).unwrap();
    let scripted = current(&host).blur;
    assert!(two_decimals(scripted) && scripted > 0.0 && scripted < 1.0, "a scripted third decimal is not kept: {scripted}");
    // An assistive tool sets the field's number itself, past the rounding typed text gets.
    let field = fixture.by_label("Blur").expect("the Blur field");
    let set = egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::SetValue,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: egui::accesskit::NodeId(field.node.raw()),
        data: Some(egui::accesskit::ActionData::NumericValue(1.567)),
    });
    fixture.frame(vec![set]).idle(4);
    let set = current(&host).blur;
    assert!(two_decimals(set) && set > 1.0 && set < 2.0, "a third decimal an assistive tool set is not kept: {set}");

    let mut old = serde_json::to_value(SaveForWebOptions::default()).unwrap();
    old.as_object_mut().unwrap().remove("blur");
    let read: SaveForWebOptions = serde_json::from_value(old).expect("settings without Blur still read");
    assert_eq!(read.blur, 0.0, "settings without Blur read as no blur");
}

/// The Matte list's entries, in the order the list shows them.
const MATTE_ENTRIES: [&str; 7] = ["None", "Eyedropper Color", "Foreground Color", "Background Color", "White", "Black", "Other…"];

/// Opens the Matte list and picks `entry`.
fn pick_matte(fixture: &mut Fixture, entry: &str) {
    let list = fixture.by_label("Matte").expect("the Matte list");
    fixture.click(&list).settle();
    let row = fixture.by_label(entry).expect("the Matte entry");
    fixture.click(&row).settle();
}

/// The Matte list's accessible value: the chosen entry.
fn matte_value(fixture: &Fixture) -> Option<String> {
    let list = fixture.by_label("Matte").expect("the Matte list");
    fixture.tree().value_of(list.node).map(str::to_owned)
}

/// Matte is a list of named mattes in the reference order (photocraft#26486): White and Black are those colours,
/// Foreground Color and Background Color the host's, and None is no matte at all.
#[trial]
fn the_matte_list_offers_the_named_mattes_in_order_and_a_pick_sets_the_matte() {
    let foreground = [10, 20, 30];
    let background = [200, 100, 50];
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).matte_colors(foreground, background));
    assert_eq!(current(&host).matte_color(), Some([255, 255, 255]), "the dialog opens with the White matte");
    assert_eq!(matte_value(&fixture).as_deref(), Some("White"), "the list exposes the chosen entry");

    let list = fixture.by_label("Matte").expect("the Matte list");
    fixture.click(&list).settle();
    // The tool strip's Eyedropper Color swatch has the entry's name and is the first node to carry it: the entry is the
    // disabled one.
    let rows: Vec<_> = MATTE_ENTRIES
        .iter()
        .map(|entry| {
            let tree = fixture.tree();
            let entry_row = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(*entry) && tree.is_disabled_key(*key));
            entry_row.and_then(|key| fixture.target(key)).or_else(|| fixture.by_label(entry)).expect("the Matte list has the entry")
        })
        .collect();
    for (pair, names) in rows.windows(2).zip(MATTE_ENTRIES.windows(2)) {
        assert!(pair[0].center().y < pair[1].center().y, "{} comes before {}", names[0], names[1]);
    }
    assert!(fixture.tree().is_disabled_key(rows[1].node), "Eyedropper Color waits for the dialog's eyedropper");
    let black = fixture.by_label("Black").expect("the Black entry");
    fixture.click(&black).settle();
    assert_eq!(current(&host).matte_color(), Some([0, 0, 0]), "Black is a black matte");
    assert_eq!(matte_value(&fixture).as_deref(), Some("Black"));

    pick_matte(&mut fixture, "Foreground Color");
    assert_eq!(current(&host).matte_color(), Some(foreground), "Foreground Color is the host's foreground");
    pick_matte(&mut fixture, "Background Color");
    assert_eq!(current(&host).matte_color(), Some(background), "Background Color is the host's background");
    pick_matte(&mut fixture, "None");
    assert_eq!(current(&host).matte_kind, WebMatte::None);
    assert_eq!(current(&host).matte_color(), None, "None exports with no matte");
}

/// Other… and the swatch ask the app's colour picker, and the picked colour becomes the matte; until the picker
/// answers the matte stays as it was.
#[trial]
fn other_and_the_swatch_ask_the_picker_and_its_answer_is_the_matte() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    pick_matte(&mut fixture, "Other…");
    let (id, request) = host.borrow_mut().take_color_request().expect("Other… asks for a colour");
    assert_eq!(request.key, MATTE_COLOR_KEY);
    assert_eq!(current(&host).matte_kind, WebMatte::White, "the matte waits for the picker's answer");
    host.borrow_mut().answer_color(id, MATTE_COLOR_KEY, Srgba::rgb(1.0, 0.0, 1.0));
    fixture.settle();
    assert_eq!(current(&host).matte_color(), Some([255, 0, 255]), "the picked colour is the matte");
    assert_eq!(matte_value(&fixture).as_deref(), Some("Other…"));

    pick_matte(&mut fixture, "Black");
    let swatch = fixture.by_label("Matte color").expect("the matte swatch");
    fixture.click(&swatch).settle();
    let (id, request) = host.borrow_mut().take_color_request().expect("the swatch asks for a colour");
    assert_eq!(request.key, MATTE_COLOR_KEY);
    host.borrow_mut().answer_color(id, MATTE_COLOR_KEY, Srgba::rgb(0.0, 1.0, 0.0));
    fixture.settle();
    assert_eq!(current(&host).matte_color(), Some([0, 255, 0]), "the swatch's colour is the matte");
    assert_eq!(current(&host).matte_kind, WebMatte::Other);
}

/// The keys step the closed Matte list past the separators and the entries it cannot offer: without the host's
/// colours, Foreground Color and Background Color are disabled.
#[trial]
fn the_keys_step_the_matte_list_past_the_entries_it_cannot_offer() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let list = fixture.by_label("Matte").expect("the Matte list");
    fixture.access(AccessActionKind::Focus, &list).idle(1);
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(current(&host).matte_kind, WebMatte::None, "Up from White skips the entries without a colour");
    assert_eq!(matte_value(&fixture).as_deref(), Some("None"));
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(current(&host).matte_kind, WebMatte::White, "Down from None skips them too");
}

/// Automation sets the entry alone and the matte follows it; a colour set alone is a picked colour.
#[trial]
fn automation_sets_the_matte_entry_or_its_colour() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).matte_colors([1, 2, 3], [4, 5, 6]));
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    web.set_json_field(fixture.ctx(), "matteKind", serde_json::json!("background")).expect("the entry is a field");
    assert_eq!(web.current().matte_color(), Some([4, 5, 6]), "the matte follows the entry");
    web.set_json_field(fixture.ctx(), "matte", serde_json::json!([9, 8, 7])).expect("the colour is a field");
    assert_eq!(web.current().matte_kind, WebMatte::Other, "a colour set alone is a picked colour");
    assert_eq!(web.current().matte_color(), Some([9, 8, 7]));
}

/// Automation cannot set an entry the list does not offer: a refused entry leaves the matte as it was, where a
/// success would name a colour the export does not use.
#[trial]
fn automation_refuses_a_matte_entry_the_list_does_not_offer() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    for entry in ["foreground", "background", "eyedropper"] {
        assert!(web.set_json_field(fixture.ctx(), "matteKind", serde_json::json!(entry)).is_err(), "{entry} is not offered");
        assert_eq!(web.current().matte_kind, WebMatte::White, "a refused entry changes nothing");
    }
    web.set_json_field(fixture.ctx(), "matteKind", serde_json::json!("black")).expect("Black is offered");
    assert_eq!(web.current().matte_color(), Some([0, 0, 0]));
}

/// A preset saved with Foreground Color stands for the foreground of the host that applies it, at once: automation
/// that applies it and confirms gets that colour, and the preset still counts as the one in use.
#[trial]
fn a_preset_with_a_host_colour_takes_the_colour_of_the_host_that_applies_it() {
    let foreground = [10, 20, 30];
    let mut saved = SaveForWebOptions::default();
    saved.matte_kind = WebMatte::Foreground;
    saved.matte = [200, 0, 0];
    let preset = WebPreset::new("Over foreground", saved);
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).matte_colors(foreground, [4, 5, 6]).presets(vec![preset.clone()]);
    let (host, mut fixture) = open(web);
    {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
        web.set_json_field(fixture.ctx(), "preset", serde_json::json!("Over foreground")).expect("the preset is in the list");
        assert_eq!(web.current().matte_color(), Some(foreground), "the matte is this host's foreground before any pass");
    }
    fixture.settle();
    assert_eq!(current(&host).matte_color(), Some(foreground));
    assert!(preset.is_set_in(&current(&host)), "the preset is still the one in use though its saved colour differs");

    let mut picked = current(&host);
    picked.matte_kind = WebMatte::Other;
    assert!(!preset.is_set_in(&picked), "another entry is another setting");
}

/// A host that writes the matte colour alone on default settings, as hosts did before the list existed, keeps its
/// colour: the entry reads as Other.
#[trial]
fn a_colour_the_host_wrote_alone_stays_the_matte() {
    let mut options = SaveForWebOptions::default();
    options.matte = [12, 34, 56];
    let (host, _fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    assert_eq!(current(&host).matte_color(), Some([12, 34, 56]), "the host's colour is the matte");
    assert_eq!(current(&host).matte_kind, WebMatte::Other);
}

/// The keys never open the colour picker by passing Other…: stepping the closed list stops before it, and in the open
/// list a highlighted row is not a pick, so Escape leaves the matte as it was.
#[trial]
fn the_keys_reach_other_without_asking_and_escape_keeps_the_matte() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    pick_matte(&mut fixture, "Black");
    let list = fixture.by_label("Matte").expect("the Matte list");
    fixture.access(AccessActionKind::Focus, &list).idle(1);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(host.borrow_mut().take_color_request().is_none(), "Down from Black does not ask for a colour");
    assert_eq!(current(&host).matte_kind, WebMatte::Black, "Other… is not a step of the closed list");

    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(host.borrow_mut().take_color_request().is_none(), "highlighting Other… does not ask for a colour");
    assert_eq!(current(&host).matte_kind, WebMatte::Black, "Escape keeps the matte the list opened with");
    assert!(host.borrow_mut().get_mut::<HostedSaveForWeb>().is_some(), "Escape closed the list, not the dialog");
}

/// The swatch shows no matte as clear, and its picker still opens on a colour.
#[trial]
fn the_swatch_of_no_matte_opens_the_picker_on_an_opaque_colour() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    pick_matte(&mut fixture, "None");
    let swatch = fixture.by_label("Matte color").expect("the matte swatch");
    fixture.click(&swatch).settle();
    let (_, request) = host.borrow_mut().take_color_request().expect("the swatch asks for a colour");
    let alpha = request.color.map(|color| color.to_rgba().0[3]);
    assert_eq!(alpha, Some(u8::MAX), "the picker opens on an opaque colour");
}

/// A refused batch puts the matte back as it was, entry and colour together, also an entry the list does not offer
/// that the host's settings came with.
#[trial]
fn a_refused_batch_keeps_the_matte_entry_and_its_colour() {
    let mut options = SaveForWebOptions::default();
    options.matte_kind = WebMatte::Eyedropper;
    options.matte = [7, 8, 9];
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    let batch = [("matte".to_owned(), serde_json::json!([1, 1, 1])), ("kbps".to_owned(), serde_json::json!("fast"))];
    assert!(web.set_json_fields(fixture.ctx(), &batch).is_err(), "the batch is refused");
    assert_eq!(web.current().matte_kind, WebMatte::Eyedropper, "the entry is back");
    assert_eq!(web.current().matte_color(), Some([7, 8, 9]), "and so is its colour");
}

/// A refused batch leaves no path behind: a path an earlier field of the batch set is unset again.
#[trial]
fn a_refused_batch_unsets_the_path_it_set() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    let path_of = |web: &HostedSaveForWeb| web.json_fields().and_then(|fields| fields.get("path").cloned());
    let before = path_of(web);
    let batch = [("path".to_owned(), serde_json::json!("out/poster.gif")), ("kbps".to_owned(), serde_json::json!("fast"))];
    assert!(web.set_json_fields(fixture.ctx(), &batch).is_err(), "the batch is refused");
    assert_eq!(path_of(web), before, "the path is as it was before the batch");
}

/// A refused batch leaves the size as it was: a percentage stays that percentage and does not become the exact size
/// it gave.
#[trial]
fn a_refused_batch_keeps_a_percentage_size() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    web.set_json_field(fixture.ctx(), "percent", serde_json::json!(50.5)).expect("a percentage is taken");
    let before = web.json_fields();
    let batch = [("kbps".to_owned(), serde_json::json!("fast"))];
    assert!(web.set_json_fields(fixture.ctx(), &batch).is_err(), "the batch is refused");
    assert_eq!(web.json_fields(), before, "every field is as it was before the batch");
}

/// A refused batch starts nothing: the Optimize rows an earlier field of the batch asked for do not open on the next
/// pass, and the host is not told to drop its colour table edits for a palette change that was taken back. What was
/// queued before the batch still reaches the host.
#[trial]
fn a_refused_batch_drops_what_it_queued() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let colors = current(&host).colors;
    let refused = ("kbps".to_owned(), serde_json::json!("fast"));
    {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
        web.set_json_field(fixture.ctx(), "colors", (colors / 2).into()).expect("a colour count is taken");
        let batch = [("optimizeOpen".to_owned(), true.into()), ("colors".to_owned(), (colors / 4).into()), refused.clone()];
        assert!(web.set_json_fields(fixture.ctx(), &batch).is_err(), "the batch is refused");
    }
    fixture.advance(1.0).settle();
    assert_eq!(current(&host).colors, colors / 2, "the colour count is as it was before the batch");
    assert_eq!(table_events(&host).len(), 1, "the host is told of the palette change made before the batch, and of no other");
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    assert!(web.set_json_field(fixture.ctx(), "optimizeK", 32.into()).is_err(), "the Optimize rows did not open");
}

/// A preset whose host wrote the matte colour alone, as hosts did before the list existed, is still the one in use
/// after it is applied, and another picked colour is another setting.
#[trial]
fn a_preset_with_a_colour_written_alone_is_recognised_once_applied() {
    let mut saved = SaveForWebOptions::default();
    saved.matte = [12, 34, 56];
    let preset = WebPreset::new("Over teal", saved);
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).presets(vec![preset.clone()]));
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    web.set_json_field(fixture.ctx(), "preset", serde_json::json!("Over teal")).expect("the preset is in the list");
    assert_eq!(web.current().matte_color(), Some([12, 34, 56]), "the preset's colour is the matte");
    assert!(preset.is_set_in(web.current()), "the applied preset is the one in use");

    let mut picked = web.current().clone();
    picked.matte = [1, 1, 1];
    assert!(!preset.is_set_in(&picked), "another picked colour is another setting");
}

/// Settings saved before the Matte list existed hold white as a picked colour: the White presets are still the ones in
/// use, and such a preset is what default settings show. Another picked colour is another setting.
#[trial]
fn settings_saved_before_the_matte_list_still_match_white_presets() {
    let mut json = serde_json::to_value(SaveForWebOptions::default()).expect("the settings serialise");
    json.as_object_mut().expect("an object").remove("matteKind");
    let mut old: SaveForWebOptions = serde_json::from_value(json).expect("older settings are read");

    assert!(WebPreset::new("White", SaveForWebOptions::default()).is_set_in(&old), "the White preset is in use");
    assert!(WebPreset::new("Saved before", old.clone()).is_set_in(&SaveForWebOptions::default()), "and the other way round");
    old.matte = [12, 34, 56];
    assert!(!WebPreset::new("White", SaveForWebOptions::default()).is_set_in(&old), "another colour is another setting");
}

/// Settings that name a host colour the host does not give hold their saved colour as a picked one, so the list does
/// not show an entry it disables; a preset applied so is still the one in use. Colours given after the settings keep
/// the entry.
#[trial]
fn a_host_colour_entry_without_the_colour_is_a_picked_colour() {
    let mut saved = SaveForWebOptions::default();
    saved.matte_kind = WebMatte::Background;
    saved.matte = [200, 0, 0];
    let preset = WebPreset::new("Over background", saved.clone());
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).presets(vec![preset.clone()]));
    {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
        web.set_json_field(fixture.ctx(), "preset", serde_json::json!("Over background")).expect("the preset is in the list");
        assert_eq!(web.current().matte_kind, WebMatte::Other, "the entry is not one the list offers");
        assert_eq!(web.current().matte_color(), Some([200, 0, 0]), "the saved colour stays");
        assert!(preset.is_set_in(web.current()), "the applied preset is the one in use");
    }
    fixture.settle();
    assert_eq!(matte_value(&fixture).as_deref(), Some("Other…"));

    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(saved).matte_colors([1, 2, 3], [4, 5, 6]);
    assert_eq!(web.current().matte_kind, WebMatte::Background, "the colours given afterwards keep the entry");
    assert_eq!(web.current().matte_color(), Some([4, 5, 6]));
}

/// A batch that sets the matte's colour and its entry gives the same result in either order, and one whose entry stands
/// for another colour is refused rather than losing that colour.
#[trial]
fn a_batch_of_matte_colour_and_entry_does_not_depend_on_their_order() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    for (entry, kind) in [("black", WebMatte::Black), ("none", WebMatte::None), ("other", WebMatte::Other)] {
        let mut batch = [("matte".to_owned(), serde_json::json!([0, 0, 0])), ("matteKind".to_owned(), serde_json::json!(entry))];
        for _ in 0..2 {
            web.set_json_field(fixture.ctx(), "matteKind", serde_json::json!("white")).expect("White is offered");
            web.set_json_fields(fixture.ctx(), &batch).expect("the colour fits the entry");
            assert_eq!(web.current().matte_kind, kind, "{entry}");
            batch.reverse();
        }
    }

    web.set_json_field(fixture.ctx(), "matteKind", serde_json::json!("white")).expect("White is offered");
    let mut batch = [("matte".to_owned(), serde_json::json!([9, 8, 7])), ("matteKind".to_owned(), serde_json::json!("black"))];
    for _ in 0..2 {
        assert!(web.set_json_fields(fixture.ctx(), &batch).is_err(), "Black is not that colour");
        assert_eq!(web.current().matte_kind, WebMatte::White, "a refused batch changes nothing");
        batch.reverse();
    }
}

/// The keys of the Preset list's `[Unnamed]` rows that report a selected state (list rows, not the field's text).
fn unnamed_rows(fixture: &Fixture) -> Vec<NodeKey> {
    let tree = fixture.tree();
    tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("[Unnamed]") && tree.selected_of(*key).is_some()).collect()
}

/// Opens the Preset list.
fn open_presets(fixture: &mut Fixture) {
    let select = fixture.by_label("Preset").expect("the Preset list");
    fixture.click(&select).settle();
}

/// `[Unnamed]` is a row of the Preset list after the presets, checked, only while the settings match no preset; a
/// change after a pick brings it back, and choosing it changes nothing.
#[trial]
fn the_unnamed_row_is_listed_and_checked_only_while_no_preset_matches() {
    let preset = WebPreset::new("GIF 16", gif(16));
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).presets(vec![preset.clone()]));

    open_presets(&mut fixture);
    let rows = unnamed_rows(&fixture);
    assert_eq!(rows.len(), 1, "settings that match no preset list one [Unnamed] row");
    let tree = fixture.tree();
    assert_eq!(tree.selected_of(rows[0]), Some(true), "the [Unnamed] row is the checked one");
    let entry = fixture.by_label("GIF 16").expect("the preset entry");
    let unnamed = tree.bounds_of(rows[0]).expect("the [Unnamed] row is shown");
    assert!(unnamed.top() > entry.rect.bottom(), "[Unnamed] {unnamed:?} follows the presets {:?}", entry.rect);
    fixture.click(&entry).settle();
    assert!(preset.is_set_in(&current(&host)), "the preset applied");

    open_presets(&mut fixture);
    assert!(unnamed_rows(&fixture).is_empty(), "no [Unnamed] row while a named preset is current");
    let entry = fixture.by_label("GIF 16").expect("the preset entry");
    assert_eq!(fixture.tree().selected_of(entry.node), Some(true), "the current preset is the checked one");
    fixture.click(&entry).settle();

    let colors = fixture.by_label("Colors").expect("the Colors field");
    fixture.click(&colors).key(Key::ArrowUp, Modifiers::NONE).settle();
    let changed = current(&host);
    assert!(!preset.is_set_in(&changed), "a change leaves the preset");
    open_presets(&mut fixture);
    let rows = unnamed_rows(&fixture);
    assert_eq!(rows.len(), 1, "a change after a pick lists [Unnamed] again");
    assert_eq!(fixture.tree().selected_of(rows[0]), Some(true), "and checks it");
    let row = fixture.target(rows[0]).expect("the [Unnamed] row");
    fixture.click(&row).settle();
    assert_eq!(current(&host), changed, "choosing [Unnamed] changes no setting");
    assert!(unnamed_rows(&fixture).is_empty(), "choosing [Unnamed] closes the list");
}

/// Picks `name` in the Format list.
fn pick_format(fixture: &mut Fixture, name: &str) {
    let select = fixture.by_label("Format").expect("the Format list");
    fixture.click(&select).settle();
    let entry = fixture.by_label(name).expect("the format entry");
    fixture.click(&entry).settle();
}

/// A switch of the Format list lands on the preset the host named for a switch from the old format, by the list and by
/// automation; a switch from any other format changes only the format.
#[trial]
fn a_format_switch_lands_on_the_preset_named_for_it() {
    let mut medium = SaveForWebOptions::default();
    medium.format = WebFormat::Jpeg;
    medium.quality = 30;
    let preset = WebPreset::new("JPEG Medium", medium).switched_from([WebFormat::Gif]);
    let mut start = gif(8);
    start.format = WebFormat::Png24;
    start.quality = 60;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(start).presets(vec![preset.clone()]));

    pick_format(&mut fixture, "JPEG");
    let from_png = current(&host);
    assert_eq!(from_png.format, WebFormat::Jpeg, "the format changed");
    assert_eq!(from_png.quality, 60, "a switch from a format the preset does not name keeps the quality");

    pick_format(&mut fixture, "GIF");
    assert_eq!(current(&host).format, WebFormat::Gif);
    pick_format(&mut fixture, "JPEG");
    assert!(preset.is_set_in(&current(&host)), "GIF to JPEG lands on the named preset");

    pick_format(&mut fixture, "GIF");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "quality", 60.into()).unwrap();
    assert_ne!(current(&host).quality, preset.options.quality, "the quality left the preset's");
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "format", "jpeg".into()).unwrap();
    assert!(preset.is_set_in(&current(&host)), "automation's GIF to JPEG lands on the named preset too");
}

/// A switch that lands on a preset is a pick of it: the host is told to swap in the preset's colour table, after the
/// restore of the switch's own change, by the Format list and by automation.
#[trial]
fn a_format_switch_that_lands_on_a_preset_asks_for_its_color_table() {
    let preset = WebPreset::new("GIF 16", gif(16)).switched_from([WebFormat::Png24]);
    let mut start = gif(8);
    start.format = WebFormat::Png24;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(start.clone()).presets(vec![preset.clone()]));
    let picked = (ColorTableEdit::Preset("GIF 16".into()), Vec::new());

    pick_format(&mut fixture, "GIF");
    assert!(preset.is_set_in(&current(&host)), "PNG-24 to GIF lands on the named preset");
    let events = table_events(&host);
    assert_eq!(events.last(), Some(&picked), "the switch asks for the preset's colour table last: {events:?}");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "format", "png24".into()).unwrap();
    fixture.settle();
    let _ = table_events(&host);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "format", "gif".into()).unwrap();
    fixture.settle();
    let events = table_events(&host);
    assert_eq!(events.last(), Some(&picked), "automation's switch asks for it too: {events:?}");
}

/// A refused batch leaves every setting as it was: writing the old format back is a format switch, which must not
/// land on the preset the host named for that switch. Nor does it tell the host to drop the colour table's edits.
#[trial]
fn a_refused_batch_keeps_the_settings_a_format_switch_back_would_change() {
    let back = WebPreset::new("GIF 16", gif(16)).switched_from([WebFormat::Jpeg]);
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).presets(vec![back]));
    let before = current(&host);

    let batch = [("format".to_owned(), "jpeg".into()), ("quality".to_owned(), "high".into())];
    let refused = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_fields(fixture.ctx(), &batch);
    assert!(refused.is_err(), "a text is no quality");
    assert_eq!(current(&host), before, "the refused batch changed no setting");
    let events = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").take_table_events();
    assert!(events.is_empty(), "the refused batch queued no colour table event: {events:?}");
}

/// A refused batch leaves the destination unset and queues nothing for the next pass: Save still asks for a file, and
/// the Optimize rows the batch asked for do not open.
#[trial]
fn a_refused_batch_keeps_no_destination_and_opens_nothing() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    let before = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").json_fields().expect("fields");

    let batch = [("path".to_owned(), "poster.gif".into()), ("optimizeOpen".to_owned(), true.into()), ("quality".to_owned(), "high".into())];
    let refused = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_fields(fixture.ctx(), &batch);
    assert!(refused.is_err(), "a text is no quality");
    fixture.advance(1.0).settle();
    let after = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").json_fields().expect("fields");
    assert_eq!(after, before, "the refused batch set no destination and opened no Optimize rows");
}

/// Types `text` in the number field named `label` and moves on with Tab.
fn type_number(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture
        .by_role(craft_ui::contract::Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}

/// WBMP offers the Dither list of GIF and PNG-8, Noise included, and the Dither amount: 0 to 100, greyed with No
/// Dither (photocraft#26490).
#[trial]
fn wbmp_offers_noise_and_a_dither_amount_greyed_without_dither() {
    let mut start = SaveForWebOptions::default();
    start.format = WebFormat::Wbmp;
    start.dither = Dither::None;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(start));
    let amount = fixture.by_label("Amount").expect("WBMP shows the Dither amount");
    assert!(fixture.tree().is_disabled_key(amount.node), "No Dither greys the amount");

    let select = fixture.by_label("Dither").expect("the Dither list");
    fixture.click(&select).settle();
    let entry = fixture.by_label("Noise").expect("WBMP offers Noise");
    fixture.click(&entry).settle();
    assert_eq!(current(&host).dither, Dither::Noise, "the pick is the setting");
    let amount = fixture.by_label("Amount").expect("the Dither amount");
    assert!(!fixture.tree().is_disabled_key(amount.node), "a dither method takes an amount");

    type_number(&mut fixture, "Amount", "150");
    assert_eq!(current(&host).dither_amount, 100, "the amount stops at 100");
    type_number(&mut fixture, "Amount", "-5");
    assert_eq!(current(&host).dither_amount, 0, "and at 0");
}

/// The key the Remember trials keep the settings under.
const WEB_REMEMBERED: SaveKey = SaveKey::new("trial.web_remembered");

/// A JPEG at `quality`.
fn jpeg(quality: u8) -> SaveForWebOptions {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Jpeg;
    options.quality = quality;
    options
}

fn set_quality(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, quality: u8) {
    host.borrow_mut()
        .get_mut::<HostedSaveForWeb>()
        .expect("open")
        .set_json_field(fixture.ctx(), "quality", quality.into())
        .expect("quality is settable");
    fixture.idle(2);
}

/// A dialog at JPEG `quality` whose host stores what Remember reports.
fn remembering(quality: u8) -> HostedSaveForWeb {
    HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(jpeg(quality)).remember_button()
}

/// Holds Alt and presses the footer button Done turns into.
fn remember(fixture: &mut Fixture) {
    fixture.hold(Modifiers::ALT).idle(2);
    let remember = fixture.by_label("Remember").expect("Alt turns Done into Remember");
    fixture.click(&remember).idle(2);
    fixture.hold(Modifiers::NONE).idle(2);
}

#[trial]
fn alt_turns_done_into_remember_and_back() {
    let (_host, mut fixture) = open(remembering(80));
    assert!(fixture.by_label("Done").is_some() && fixture.by_label("Remember").is_none(), "Done without Alt");
    fixture.hold(Modifiers::ALT).idle(2);
    assert!(fixture.by_label("Remember").is_some(), "the button's name follows its label");
    assert!(fixture.by_label("Done").is_none(), "Done is gone while Alt is held");
    assert!(fixture.by_label("Reset").is_some(), "Cancel still reads Reset");
    fixture.hold(Modifiers::NONE).idle(2);
    assert!(fixture.by_label("Done").is_some() && fixture.by_label("Remember").is_none(), "releasing Alt brings back Done");
}

#[trial]
fn remember_reports_the_settings_and_keeps_the_dialog_open() {
    let (host, mut fixture) = open(remembering(80));
    set_quality(&host, &mut fixture, 40);
    remember(&mut fixture);
    let mut host = host.borrow_mut();
    assert!(host.take::<HostedSaveForWeb>().is_none(), "Remember finishes nothing");
    let web = host.get_mut::<HostedSaveForWeb>().expect("Remember keeps the dialog open");
    let remembered = web.take_remembered().expect("Remember reports the settings");
    assert_eq!(remembered.options.quality, 40);
    assert!(remembered.path.is_none(), "Remember writes no file");
    assert!(web.pick_path().is_none(), "Remember asks for no file");
    assert!(web.take_remembered().is_none(), "the settings are reported once");
    assert_eq!(web.current().quality, 40, "the settings stay as they were");
}

#[trial]
fn after_remember_reset_returns_to_the_remembered_settings() {
    let (host, mut fixture) = open(remembering(80));
    set_quality(&host, &mut fixture, 40);
    remember(&mut fixture);
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    assert!(fixture.tree().is_disabled_key(reset.node), "Reset has nothing to restore at the remembered settings");
    fixture.hold(Modifiers::NONE).idle(2);
    for later in [70, 80] {
        // 80 is the opening quality: Reset is offered there too, since it differs from the remembered one.
        set_quality(&host, &mut fixture, later);
        fixture.hold(Modifiers::ALT).idle(2);
        let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
        fixture.click(&reset).idle(2);
        fixture.hold(Modifiers::NONE).idle(2);
        assert_eq!(current(&host).quality, 40, "Reset from {later} goes back to the remembered settings, not the opening ones");
    }
}

#[trial]
fn cancel_after_remember_keeps_the_remembered_settings_for_the_next_opening() {
    let (host, mut fixture) = open(remembering(80).remember(WEB_REMEMBERED));
    set_quality(&host, &mut fixture, 40);
    remember(&mut fixture);
    let remembered = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_remembered).expect("Remember reports");
    // The host remembers them as it does Done's.
    remembered.remember(fixture.ctx());
    set_quality(&host, &mut fixture, 70);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(matches!(host.borrow_mut().take::<HostedSaveForWeb>(), Some(DialogResult::Cancel)), "Escape still cancels");

    host.borrow_mut().open(remembering(80).remember(WEB_REMEMBERED));
    fixture.settle();
    assert_eq!(current(&host).quality, 40, "the next opening shows the remembered settings, not the edit Escape dropped");
}

/// What Remember stored belongs to the dialog that was open: a dialog removed right after it leaves nothing for the
/// next opening, whose Reset targets its own opening settings and is not offered at them.
#[trial]
fn remembered_settings_end_with_the_dialog() {
    let (host, mut fixture) = open(remembering(80));
    set_quality(&host, &mut fixture, 40);
    host.borrow_mut()
        .get_mut::<HostedSaveForWeb>()
        .expect("open")
        .set_json_field(fixture.ctx(), "remember", true.into())
        .expect("Remember is settable");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(matches!(host.borrow_mut().take::<HostedSaveForWeb>(), Some(DialogResult::Cancel)), "Escape cancels");

    host.borrow_mut().open(remembering(60));
    fixture.settle();
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    assert!(fixture.tree().is_disabled_key(reset.node), "the untouched opening has nothing to reset");
    set_quality(&host, &mut fixture, 50);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    assert_eq!(current(&host).quality, 60, "Reset goes back to the opening settings, not the earlier dialog's");
}

#[trial]
fn alt_done_closes_a_dialog_without_the_remember_button() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(jpeg(80)));
    fixture.hold(Modifiers::ALT).idle(2);
    assert!(fixture.by_label("Remember").is_none(), "no Remember in a host that stores nothing");
    let done = fixture.by_label("Done").expect("Done keeps its label while Alt is held");
    fixture.click(&done).settle();
    let finished = host.borrow_mut().take::<HostedSaveForWeb>().and_then(DialogResult::ok).expect("Alt and Done finishes the dialog");
    assert!(finished.path.is_none(), "Done writes no file");
}

#[trial]
fn remember_behind_a_waiting_save_is_kept() {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Png24;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options).remember_button());
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).settle();
    {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("open");
        for variant in web.wanted_variants() {
            web.set_variant(WebVariant::new(variant.index, variant.request.revision, texture(), 1000));
        }
    }
    fixture.advance(1.0).settle();
    let pane = variant_target(&fixture, "Optimized 3: ");
    let save = fixture.by_label("Save…").expect("Save footer action");
    fixture.click(&pane).click(&save);
    fixture.hold(Modifiers::ALT).idle(1);
    let remember = fixture.by_label("Remember").expect("Alt turns Done into Remember");
    fixture.click(&remember);
    fixture.hold(Modifiers::NONE);
    assert_eq!(current(&host).format, WebFormat::Png24, "the selection is still pending");
    fixture.advance(1.0).settle();
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("open while picking a path");
    assert!(web.pick_path().is_some(), "the waiting Save… still asks for the file");
    let remembered = web.take_remembered().expect("Remember is not dropped behind the waiting Save…");
    assert_eq!(remembered.options.format, WebFormat::Gif, "Remember waits for the selection, as Save… does");
}

#[trial]
fn automation_remembers_as_the_button_does() {
    let (host, mut fixture) = open(remembering(80));
    set_quality(&host, &mut fixture, 40);
    host.borrow_mut()
        .get_mut::<HostedSaveForWeb>()
        .expect("open")
        .set_json_field(fixture.ctx(), "remember", true.into())
        .expect("Remember is settable");
    fixture.idle(2);
    let remembered =
        host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_remembered).expect("the dialog stays open and reports");
    assert_eq!(remembered.options.quality, 40);
    set_quality(&host, &mut fixture, 70);
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    assert_eq!(current(&host).quality, 40, "Reset goes back to what automation remembered");

    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(jpeg(80)));
    let refused = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "remember", true.into());
    let refusal = refused.expect_err("a host that stores nothing refuses Remember instead of reporting success");
    assert!(refusal.contains("unknown field"), "and names the field as unknown, not the value as wrong: {refusal}");
}

/// After Remember, by the button or by automation, the host's Reset restores the remembered settings, as the footer's does.
/// Until the next pass has stored the settings for automation, the host has no Reset.
#[trial]
fn a_reset_of_the_host_after_remember_returns_to_the_remembered_settings() {
    for pressed in [true, false] {
        let (host, mut fixture) = open(remembering(80));
        let ctx = fixture.ctx().clone();
        let id = host.borrow().get::<HostedSaveForWeb>().expect("the dialog is open").id();
        set_quality(&host, &mut fixture, 40);
        if pressed {
            remember(&mut fixture);
        } else {
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "remember", true.into()), Ok(()));
            assert!(!host.borrow().can_reset_by_id(id), "no Reset while Remember waits for the next pass");
            assert!(!host.borrow_mut().reset_by_id(&ctx, id), "the host refuses a Reset before Remember has the settings");
            assert_eq!(current(&host).quality, 40, "the refused Reset leaves the settings that Remember stores");
            fixture.idle(2);
        }
        assert!(!host.borrow().can_reset_by_id(id), "pressed {pressed}: nothing to reset at the remembered settings");
        // 80 is the opening quality: it differs from the remembered one.
        for later in [70, 80] {
            set_quality(&host, &mut fixture, later);
            assert!(host.borrow().can_reset_by_id(id), "pressed {pressed}: {later} differs from the remembered quality");
            assert!(host.borrow_mut().reset_by_id(&ctx, id), "pressed {pressed}: the host resets {later}");
            assert_eq!(current(&host).quality, 40, "pressed {pressed}: the host restores the remembered quality from {later}");
            fixture.idle(2);
            assert_eq!(current(&host).quality, 40, "pressed {pressed}: the next passes keep it");
        }
    }
}

/// A Remember that waits for the settings of a picked pane stores those, and the host has no Reset until then.
#[trial]
fn a_remember_that_waits_for_a_picked_variant_has_no_reset() {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Png24;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options).remember_button());
    let ctx = fixture.ctx().clone();
    let id = host.borrow().get::<HostedSaveForWeb>().expect("the dialog is open").id();
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).settle();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "interlaced", true.into()), Ok(()));
    fixture.settle();
    encode_panes(&host);
    fixture.advance(1.0).settle();
    assert!(host.borrow().can_reset_by_id(id), "the edited setting can be reset");

    let pane = variant_target(&fixture, "Optimized 3: ");
    fixture.click(&pane);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "remember", true.into()), Ok(()));
    fixture.idle(1);
    assert_eq!(current(&host).format, WebFormat::Png24, "the selection is still pending");
    assert!(!host.borrow().can_reset_by_id(id), "no Reset while Remember waits for the selection");
    assert!(!host.borrow_mut().reset_by_id(&ctx, id), "the host refuses it");

    fixture.advance(1.0).settle();
    let remembered = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(HostedSaveForWeb::take_remembered).expect("Remember reports");
    assert_eq!(remembered.options.format, WebFormat::Gif, "Remember stores the settings of the picked pane");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "format", "png24".into()), Ok(()));
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the host has its Reset again");
    assert_eq!(current(&host), remembered.options, "Reset restores the remembered settings");
}

/// The Metadata list's accessible value and the dialog's setting.
fn metadata_shown(host: &Rc<RefCell<DialogHost>>, fixture: &Fixture) -> (Option<String>, WebMetadata) {
    let select = fixture.by_label("Metadata").expect("the Metadata list");
    (fixture.tree().value_of(select.node).map(str::to_owned), current(host).metadata)
}

#[trial]
fn the_metadata_list_steps_through_all_except_camera_info_between_contact_and_all() {
    let mut options = SaveForWebOptions::default();
    options.metadata = WebMetadata::None;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    let select = fixture.by_label("Metadata").expect("the Metadata list");
    fixture.access(AccessActionKind::Focus, &select).idle(1);
    let mut seen = vec![metadata_shown(&host, &fixture)];
    for _ in 0..4 {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        seen.push(metadata_shown(&host, &fixture));
    }
    let expected = [
        ("None", WebMetadata::None),
        ("Copyright", WebMetadata::Copyright),
        ("Copyright and Contact Info", WebMetadata::CopyrightAndContact),
        ("All Except Camera Info", WebMetadata::AllExceptCameraInfo),
        ("All", WebMetadata::All),
    ]
    .map(|(label, metadata)| (Some(label.to_owned()), metadata));
    assert_eq!(seen, expected, "the list steps through the five entries in order");
}

#[trial]
fn all_except_camera_info_round_trips_through_the_dialog_fields() {
    let mut options = SaveForWebOptions::default();
    options.metadata = WebMetadata::AllExceptCameraInfo;
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(options));
    assert_eq!(
        metadata_shown(&host, &fixture),
        (Some("All Except Camera Info".to_owned()), WebMetadata::AllExceptCameraInfo),
        "an opening setting of All Except Camera Info shows as its entry"
    );
    let fields = host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").json_fields().expect("fields");
    assert_eq!(fields["metadata"], "allExceptCameraInfo", "the fields report the setting by its engine name");

    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_json_field(fixture.ctx(), "metadata", serde_json::json!("all")).unwrap();
    fixture.settle();
    assert_eq!(metadata_shown(&host, &fixture).1, WebMetadata::All);
    host.borrow_mut()
        .get_mut::<HostedSaveForWeb>()
        .expect("open")
        .set_json_field(fixture.ctx(), "metadata", serde_json::json!("allExceptCameraInfo"))
        .unwrap();
    fixture.settle();
    assert_eq!(
        metadata_shown(&host, &fixture),
        (Some("All Except Camera Info".to_owned()), WebMetadata::AllExceptCameraInfo),
        "a field write of allExceptCameraInfo selects the entry"
    );
}

/// Types `value` in the field named `label` and moves on with Tab.
fn type_in(fixture: &mut Fixture, label: &str, value: &str) {
    let field = fixture.by_label(label).expect("the Image Size field");
    fixture.click(&field).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text(value).key(Key::Tab, Modifiers::NONE).idle(4);
}

/// The output size the dialog reports.
fn output_size(host: &Rc<RefCell<DialogHost>>) -> (u64, u64) {
    let fields = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(|web| web.json_fields()).expect("the dialog is open");
    (fields["width"].as_u64().expect("a width"), fields["height"].as_u64().expect("a height"))
}

/// The text the Percent field shows, as a number.
fn shown_percent(fixture: &Fixture) -> f64 {
    let field = fixture.by_label("Percent").expect("the Percent field").rect;
    let text = fixture.texts().iter().find(|run| field.contains(run.rect.center())).expect("the percent shows").text.clone();
    text.trim_end_matches('%').trim().parse().expect("a percentage")
}

/// Width and Height take 1 to 8192 pixels in Save for Web, as in the reference application: a typed 9000 stops at
/// 8192 with the other side in proportion and Percent at 4096, and a typed 0 gives 1 pixel (photocraft#26477).
#[trial]
fn typed_sides_stay_within_8192_pixels() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    type_in(&mut fixture, "Width", "9000");
    let (width, height) = output_size(&host);
    assert_eq!(width, 8192, "the width stops at the limit");
    assert_eq!(width, height * 2, "the height follows in proportion");
    assert_eq!(current(&host).percent, 4096.0);

    // A height within the range whose width would pass the limit: the width stops there and the height follows.
    type_in(&mut fixture, "Height", "5000");
    let (width, height) = output_size(&host);
    assert_eq!(width, 8192, "the scaled width stops at the limit");
    assert_eq!(width, height * 2, "the typed height keeps the proportions");

    type_in(&mut fixture, "Height", "0");
    assert_eq!(output_size(&host).1, 1, "a typed 0 gives 1 pixel");

    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    web.set_json_field(fixture.ctx(), "width", serde_json::json!(9000)).expect("the automation sets the width");
    let fields = web.json_fields().expect("the dialog fields");
    assert_eq!(fields["width"], 8192, "the automation stops at the same limit");
    web.set_json_field(fixture.ctx(), "height", serde_json::json!(5000)).expect("the automation sets the height");
    let fields = web.json_fields().expect("the dialog fields");
    assert_eq!(fields["width"].as_u64(), fields["height"].as_u64().map(|height| height * 2), "and keeps the proportions");
}

/// Percent takes 0.01 to 4096: a typed 0 reads 0.01 % and makes a 1 x 1 pixel image, a typed 5000 stops with the
/// width at 8192 (photocraft#26477).
#[trial]
fn percent_stays_within_its_range() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()));
    type_in(&mut fixture, "Percent", "0");
    assert_eq!(output_size(&host), (1, 1));
    assert_eq!(shown_percent(&fixture), 0.01);

    type_in(&mut fixture, "Percent", "5000");
    let (width, height) = output_size(&host);
    assert_eq!(width, 8192, "the width stops at the limit");
    assert_eq!(width, height * 2, "the height follows in proportion");

    // The automation's percent is held to the same range, so it reads back what the Percent row shows.
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    web.set_json_field(fixture.ctx(), "percent", serde_json::json!(5000)).expect("the automation sets the percent");
    assert_eq!(web.json_fields().expect("the dialog fields")["percent"], 4096.0);
    web.set_json_field(fixture.ctx(), "percent", serde_json::json!(0)).expect("the automation sets the percent");
    assert_eq!(web.json_fields().expect("the dialog fields")["percent"], 0.01);
}

/// A document over 8192 pixels on a side opens at the largest size that fits, proportions kept, with Percent at the
/// fitted scale; one within the limit opens at its own size (photocraft#26477).
#[trial]
fn a_document_over_the_limit_opens_reduced_to_fit() {
    let (host, fixture) = open(HostedSaveForWeb::new("large.psd", PixelSize::new(9000, 9000), texture()));
    assert_eq!(output_size(&host), (8192, 8192));
    let shown = shown_percent(&fixture);
    assert_eq!(shown, 91.02);
    let mut host = host.borrow_mut();
    let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
    assert_eq!(web.json_fields().expect("the dialog fields")["percent"], shown, "the automation reads the fitted percent too");
    web.answer_path(SAVE_PATH_KEY, PathBuf::from("large.jpg"));
    let result = web.confirm(fixture.ctx()).expect("Save returns the fitted size");
    assert_eq!((result.width, result.height), (8192, 8192));

    let (host, _) = open(HostedSaveForWeb::new("wide.psd", PixelSize::new(12_000, 3000), texture()));
    let (width, height) = output_size(&host);
    assert_eq!(width, 8192, "the longer side fits the limit");
    assert_eq!(width, height * 4, "the shorter side keeps the proportions");

    // A document one pixel wide: its width stays 1 pixel at any percent, and Percent still reads the fitted scale.
    let (host, fixture) = open(HostedSaveForWeb::new("tall.psd", PixelSize::new(1, 9000), texture()));
    assert_eq!(output_size(&host), (1, 8192));
    assert_eq!(shown_percent(&fixture), 91.02);

    // A percent in range that would pass the limit: the automation reads back the percent the size is written at.
    let (host, mut fixture) = open(HostedSaveForWeb::new("photo.psd", PixelSize::new(4000, 3000), texture()));
    assert_eq!(output_size(&host), (4000, 3000));
    let set = |host: &Rc<RefCell<DialogHost>>, ctx: &egui::Context| {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
        web.set_json_field(ctx, "percent", serde_json::json!(4096)).expect("the automation sets the percent");
        web.json_fields().expect("the dialog fields")["percent"].as_f64().expect("a percent")
    };
    let read = set(&host, fixture.ctx());
    fixture.idle(4);
    assert_eq!(output_size(&host).0, 8192);
    assert_eq!(read, shown_percent(&fixture), "the automation and the Percent row agree");
    assert!(read < 4096.0, "the percent read back is the fitted one, {read}");
}

/// A percent multiplies the side before it divides, so a size that lands on a half pixel rounds up as it does
/// elsewhere (29 % of 50 is 14.5, which is 15), and a host can read the fitted size of a percent-only setting from
/// the options.
#[trial]
fn output_size_of_percent_only_options_matches_the_dialog() {
    let mut options = SaveForWebOptions::default();
    options.percent = 29.0;
    assert_eq!(options.output_size(PixelSize::new(50, 50)), PixelSize::new(15, 15), "a half pixel rounds up");

    options.percent = 100.0;
    assert_eq!(options.output_size(PixelSize::new(9000, 9000)), PixelSize::new(8192, 8192), "a document over the limit is fitted");
    options.size = Some(PixelSize::new(300, 200));
    assert_eq!(options.output_size(PixelSize::new(9000, 9000)), PixelSize::new(300, 200), "an exact size is kept");
    options.size = Some(PixelSize::new(8193, 0));
    assert_eq!(options.output_size(PixelSize::new(9000, 9000)), PixelSize::new(8192, 1), "an exact size is held to each side's range");
}

/// The Color Table menu's entries, top to bottom, for a host that offers the table files.
const TABLE_MENU: [&str; 18] = [
    "New Color",
    "Delete Color",
    "Select All Colors",
    "Select All Web-Safe Colors",
    "Select All Non-Web-Safe Colors",
    "Deselect All Colors",
    "Lock or Unlock Selected Colors",
    "Unlock All Colors",
    "Map or Unmap Selected Colors as Transparent",
    "Unmap All Transparent Colors",
    "Shift or Unshift Selected Colors to Web Palette",
    "Unshift All Colors",
    "Order: Unsorted",
    "Order: Hue",
    "Order: Luminance",
    "Order: Popularity",
    "Load Color Table…",
    "Save Color Table…",
];

/// The entries that act on the selection or on marked colours: disabled with no colour selected and nothing marked.
const NEEDS_SELECTION: [&str; 8] = [
    "Delete Color",
    "Deselect All Colors",
    "Lock or Unlock Selected Colors",
    "Unlock All Colors",
    "Map or Unmap Selected Colors as Transparent",
    "Unmap All Transparent Colors",
    "Shift or Unshift Selected Colors to Web Palette",
    "Unshift All Colors",
];

/// A palette of two web-safe colours (0 and 2) and two that are not (1 and 3).
const MIXED_PALETTE: [[u8; 3]; 4] = [[255, 0, 0], [10, 20, 30], [0, 0, 255], [200, 100, 50]];

/// Opens the Color Table menu.
fn open_table_menu(fixture: &mut Fixture) {
    let menu = fixture.by_label("Color Table Menu").expect("the table menu button");
    fixture.click(&menu).settle();
}

/// Opens the Color Table menu and runs its entry `label`.
fn run_table_entry(fixture: &mut Fixture, label: &str) {
    open_table_menu(fixture);
    let entry = table_entry(fixture, label);
    fixture.click(&entry).settle();
}

/// The entry `label` of the open Color Table menu. New Color and Delete Color also name a button under the table, so
/// the entry is looked up among the menu's items.
fn table_entry(fixture: &Fixture, label: &str) -> craft_ui::testing::Target {
    [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .find(|entry| fixture.tree().name_of(entry.node) == Some(label))
        .unwrap_or_else(|| panic!("the menu lists {label}"))
}

/// Whether the button named `label` is disabled.
fn disabled(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"));
    fixture.tree().is_disabled_key(target.node)
}

/// Whether the entry `label` of the open Color Table menu is disabled.
fn entry_disabled(fixture: &Fixture, label: &str) -> bool {
    fixture.tree().is_disabled_key(table_entry(fixture, label).node)
}

/// The colours of the Color Table's selection, as the automation lists them.
fn table_selection(host: &Rc<RefCell<DialogHost>>) -> serde_json::Value {
    let fields = host.borrow_mut().get_mut::<HostedSaveForWeb>().and_then(|web| web.json_fields()).expect("the fields");
    fields["colorSelection"].clone()
}

/// The table menu lists its entries in the reference's order, checks the host's current order, and with no colour
/// selected disables the entries that act on the selection.
#[trial]
fn the_table_menu_lists_its_entries_in_order_and_checks_the_current_order() {
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)).table_files();
    let (host, mut fixture) = open(web);
    show_palette(&host, &mut fixture);
    open_table_menu(&mut fixture);
    let tops: Vec<f32> = TABLE_MENU.iter().map(|label| table_entry(&fixture, label).rect.top()).collect();
    for (at, pair) in tops.windows(2).enumerate() {
        assert!(pair[0] < pair[1], "{} comes before {}: {tops:?}", TABLE_MENU[at], TABLE_MENU[at + 1]);
    }
    for label in TABLE_MENU {
        assert_eq!(entry_disabled(&fixture, label), NEEDS_SELECTION.contains(&label), "{label} with no colour selected");
    }
    let checked =
        |fixture: &Fixture, label: &str| fixture.tree().toggled_of(table_entry(fixture, label).node) == Some(craft_behavior::Mixed::Same(true));
    for label in ["Order: Unsorted", "Order: Hue", "Order: Luminance", "Order: Popularity"] {
        assert!(!checked(&fixture, label), "{label} is not marked while the host reports no order");
    }

    let mut marks = TableMarks::default();
    marks.order = Some(TableOrder::Hue);
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_marks(marks);
    fixture.settle();
    if fixture.by_label("Order: Hue").is_none() {
        open_table_menu(&mut fixture);
    }
    assert!(checked(&fixture, "Order: Hue"), "the host's order is checked");
    assert!(!checked(&fixture, "Order: Unsorted"), "one order is checked");
    assert_eq!(fixture.tree().role_of(table_entry(&fixture, "Order: Hue").node), Some(Role::MENU_ITEM_RADIO), "the orders are one choice");
}

/// A host that reports no shifted colours and no web-shift state still gets Unshift All Colors for a selection; one
/// that reports that nothing is web-shifted does not.
#[trial]
fn unshift_all_stays_available_to_a_host_that_reports_no_shift_state() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette(&host, &mut fixture);
    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000"]));
    let _ = table_events(&host);
    open_table_menu(&mut fixture);
    assert!(!entry_disabled(&fixture, "Unshift All Colors"), "the host said nothing about shifted colours");
    let entry = table_entry(&fixture, "Unshift All Colors");
    fixture.click(&entry).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::UnshiftAll, Vec::new())]);

    report_web_shifted(&host, &mut fixture, Vec::new());
    if fixture.by_label("Unshift All Colors").is_none() {
        open_table_menu(&mut fixture);
    }
    assert!(entry_disabled(&fixture, "Unshift All Colors"), "the host reports that no colour is web-shifted");
}

/// Without the host's web-shift state, the menu's Shift or Unshift entry unshifts a selection of shifted colours and
/// shifts any other.
#[trial]
fn the_shift_entry_goes_by_the_shifted_pairs_without_web_shift_state() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette(&host, &mut fixture);
    let red = [255, 0, 0];
    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000"]));
    let _ = table_events(&host);
    run_table_entry(&mut fixture, "Shift or Unshift Selected Colors to Web Palette");
    assert_eq!(table_events(&host), [(ColorTableEdit::WebShift, vec![red])]);

    let mut marks = TableMarks::default();
    marks.shifted = vec![([250, 4, 4], red)];
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_marks(marks);
    fixture.settle();
    run_table_entry(&mut fixture, "Shift or Unshift Selected Colors to Web Palette");
    assert_eq!(table_events(&host), [(ColorTableEdit::Unshift, vec![red])], "a shifted selection unshifts");
}

/// Selecting a colour enables Delete Color, Deselect All, Lock, Map and Shift in the table menu.
#[trial]
fn a_selected_color_enables_the_selection_entries_of_the_table_menu() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette(&host, &mut fixture);
    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000"]));
    open_table_menu(&mut fixture);
    for label in [
        "Delete Color",
        "Deselect All Colors",
        "Lock or Unlock Selected Colors",
        "Map or Unmap Selected Colors as Transparent",
        "Shift or Unshift Selected Colors to Web Palette",
    ] {
        assert!(!entry_disabled(&fixture, label), "{label} with a colour selected");
    }
}

/// The buttons under the table are Map to Transparent, Web Shift, Lock, New Color and Delete, left to right; New Color
/// needs no selection and files its event.
#[trial]
fn the_table_buttons_follow_the_reference_order() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette(&host, &mut fixture);
    let buttons = ["Map Colors to Transparent", "Shift to Web Palette", "Lock Colors", "New Color", "Delete Color"];
    let lefts: Vec<f32> = buttons.iter().map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).rect.left()).collect();
    for (at, pair) in lefts.windows(2).enumerate() {
        assert!(pair[0] < pair[1], "{} is left of {}: {lefts:?}", buttons[at], buttons[at + 1]);
    }
    assert!(!disabled(&fixture, "New Color"), "New Color needs no selection");
    let _ = table_events(&host);
    let new = fixture.by_label("New Color").expect("the New Color button");
    fixture.click(&new).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::New, Vec::new())]);
}

/// The selection entries change the table's selection and file no edit.
#[trial]
fn the_select_entries_change_only_the_selection() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette_with(&host, &mut fixture, &MIXED_PALETTE);
    let _ = table_events(&host);
    let cases = [
        ("Select All Web-Safe Colors", serde_json::json!(["#ff0000", "#0000ff"])),
        ("Select All Non-Web-Safe Colors", serde_json::json!(["#0a141e", "#c86432"])),
        ("Select All Colors", serde_json::json!(["#ff0000", "#0a141e", "#0000ff", "#c86432"])),
        ("Deselect All Colors", serde_json::json!([])),
    ];
    for (label, expected) in cases {
        run_table_entry(&mut fixture, label);
        assert_eq!(table_selection(&host), expected, "{label}");
        assert!(table_events(&host).is_empty(), "{label} files no table edit");
    }
}

/// Lock and Map to Transparent take the mark off a selection that carries it, from the buttons and the menu; the All
/// entries apply to the whole table once the host marks a colour.
#[trial]
fn lock_and_map_toggle_on_a_selection_that_carries_the_mark() {
    let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif(8)));
    show_palette(&host, &mut fixture);
    let red = [255, 0, 0];
    let mut marks = TableMarks::default();
    marks.locked = vec![red];
    marks.transparent = vec![red];
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("open").set_marks(marks);
    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000"]));
    let _ = table_events(&host);

    assert!(fixture.by_label("Lock Colors").is_none(), "a locked selection offers Unlock");
    let unlock = fixture.by_label("Unlock Colors").expect("the Unlock button");
    fixture.click(&unlock).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::Unlock, vec![red])]);
    let unmap = fixture.by_label("Unmap Colors from Transparent").expect("the Unmap button");
    fixture.click(&unmap).settle();
    assert_eq!(table_events(&host), [(ColorTableEdit::Unmap, vec![red])]);

    run_table_entry(&mut fixture, "Lock or Unlock Selected Colors");
    assert_eq!(table_events(&host), [(ColorTableEdit::Unlock, vec![red])]);
    run_table_entry(&mut fixture, "Unlock All Colors");
    assert_eq!(table_events(&host), [(ColorTableEdit::UnlockAll, Vec::new())]);
    run_table_entry(&mut fixture, "Unmap All Transparent Colors");
    assert_eq!(table_events(&host), [(ColorTableEdit::UnmapAll, Vec::new())]);

    select_table_colors(&host, &mut fixture, serde_json::json!(["#ff0000", "#0000ff"]));
    run_table_entry(&mut fixture, "Map or Unmap Selected Colors as Transparent");
    assert_eq!(table_events(&host), [(ColorTableEdit::Transparent, vec![red, [0, 0, 255]])], "a partly marked selection maps");
}
