//! The preview window: opened from the dialog, zoomed, and asking the app for a finer picture of the part in view once
//! the view is still, no finer than the printer prints.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_print::resolution::{DeviceResolution, job_resolution};
use craft_print::ui::{DetailAsk, DetailPicture, HostedPrint, PrintSheet, SheetPage, State};
use craft_ui::dialog::{DialogHost, StackDialog as _};
use craft_ui::patterns::form_dialogs::DialogFields;
use craft_ui::primitives::TextureCache;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, ColorImage, Rect, Ui, Vec2, pos2, vec2};

/// US Letter, in points.
const PAPER: Vec2 = Vec2::new(612.0, 792.0);

/// The texture an app hands back as the finer drawing.
const DETAIL: egui::TextureId = egui::TextureId::User(77);

/// The printer's dots per inch.
const PRINTER_DPI: u32 = 600;

fn page(ui: &Ui, shift: f32) -> SheetPage {
    let id = TextureCache::texture(ui.ctx(), "preview-window-trial", || ColorImage::filled([61, 79], Color32::from_rgb(0x4a, 0x7f, 0xc1)));
    let corners = [pos2(0.0, 0.0), pos2(PAPER.x, 0.0), pos2(PAPER.x, PAPER.y), pos2(0.0, PAPER.y)].map(|corner| corner + vec2(shift, 0.0));
    SheetPage::new(corners, "1").picture(id, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))
}

/// A hosted dialog over a one-page sheet for a 600 dpi printer, with Match printer resolution `matching`.
fn rig(matching: bool) -> (Fixture, Rc<RefCell<DialogHost>>) {
    rig_shifted(matching, Rc::new(Cell::new(0.0)))
}

/// [`rig`], with the page moved right by `shift` points.
fn rig_shifted(matching: bool, shift: Rc<Cell<f32>>) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), Vec::new());
    let printer = DeviceResolution::new(PRINTER_DPI, PRINTER_DPI).expect("positive");
    dialog.set_printer_resolution(Some(job_resolution(printer, 1200)));
    dialog.set_match_printer(matching);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let shared = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::pages(PAPER, vec![page(ui, shift.get())], "Letter".into());
        let mut host = shared.borrow_mut();
        if let Some(dialog) = host.get_mut::<HostedPrint>() {
            dialog.set_sheet(Some(sheet));
        }
        host.run(ui);
    });
    fixture.room(vec2(1400.0, 1000.0));
    fixture.settle();
    (fixture, host)
}

fn on_print<T>(host: &Rc<RefCell<DialogHost>>, act: impl FnOnce(&mut HostedPrint) -> T) -> T {
    act(host.borrow_mut().get_mut::<HostedPrint>().expect("the dialog is open"))
}

/// Whether the window paints: a test frame embeds it in the dialog's window, under the dialog's modal layer, so it is
/// found by what it paints rather than in the accessibility tree.
fn window_shown(fixture: &Fixture) -> bool {
    fixture.texts().iter().any(|text| text.text == "Zoom In")
}

fn zoom(fixture: &mut Fixture, host: &Rc<RefCell<DialogHost>>, zoom: f64) {
    on_print(host, |dialog| dialog.set_preview_zoom(zoom)).expect("a zoom the window takes");
    fixture.settle();
}

/// Opens the window by its button and zooms in fivefold.
fn open_and_zoom(fixture: &mut Fixture, host: &Rc<RefCell<DialogHost>>) {
    let open = fixture.by_label("Open Preview Window").expect("the dialog offers the window");
    fixture.click(&open).settle();
    assert!(on_print(host, |dialog| dialog.preview_window()), "the button opens the window");
    assert!(window_shown(fixture));
    zoom(fixture, host, 5.0);
}

/// Whether the latest frame draws the app's finer picture.
fn detail_painted(fixture: &mut Fixture) -> bool {
    fixture.frame_shapes().iter().any(|shape| matches!(shape, egui::Shape::Mesh(mesh) if mesh.texture_id == DETAIL))
}

fn take(host: &Rc<RefCell<DialogHost>>) -> Option<DetailAsk> {
    on_print(host, HostedPrint::take_detail_ask)
}

/// A zoomed, still view asks once for the part in view, finer than the dialog's picture and no finer than the printer;
/// a picture drawn for it answers the ask, and closing the window stops the drawing.
#[trial]
fn a_still_zoomed_view_asks_for_the_part_in_view_once() {
    let (mut fixture, host) = rig(true);
    open_and_zoom(&mut fixture, &host);
    assert_eq!(take(&host), None, "nothing is asked while the view has just moved");

    fixture.advance(1.0).settle();
    let Some(DetailAsk::Draw(request)) = take(&host) else { panic!("a still view asks for a drawing") };
    let paper = Rect::from_min_size(pos2(0.0, 0.0), PAPER);
    assert!(paper.contains_rect(request.region.shrink(0.5)), "the part lies on the paper: {request:?}");
    assert!(request.region.area() < paper.area(), "a zoomed view asks for part of the sheet: {request:?}");
    assert!(request.scale <= PRINTER_DPI as f32 / 72.0, "no finer than the printer: {request:?}");
    assert!(request.width > 0 && request.height > 0);

    fixture.advance(1.0).settle();
    assert_eq!(take(&host), None, "an unchanged view does not ask again");

    assert!(!detail_painted(&mut fixture));
    on_print(&host, |dialog| dialog.set_detail(Some(DetailPicture::new(DETAIL, &request))));
    assert!(detail_painted(&mut fixture), "the drawing for the ask is shown over the part in view");
    let dpi = on_print(&host, |dialog| dialog.preview_detail_dpi()).expect("a finer picture is shown");
    assert!(dpi <= PRINTER_DPI, "the window says it shows no finer than the printer: {dpi}");
    fixture.advance(1.0).settle();
    assert_eq!(take(&host), None, "an answered view does not ask again");

    on_print(&host, |dialog| dialog.set_preview_window(false));
    assert_eq!(take(&host), Some(DetailAsk::Stop), "closing the window stops the drawing");
    fixture.settle();
    assert!(!window_shown(&fixture), "the window is gone");
    on_print(&host, |dialog| dialog.set_preview_window(true));
    fixture.settle();
    assert!(window_shown(&fixture) && !detail_painted(&mut fixture), "a reopened window does not show the old drawing");
}

/// A finer picture drawn before the pages moved is not shown over them, and the moved view is asked for afresh.
#[trial]
fn moved_pages_drop_the_old_drawing() {
    let shift = Rc::new(Cell::new(0.0));
    let (mut fixture, host) = rig_shifted(true, shift.clone());
    open_and_zoom(&mut fixture, &host);
    fixture.advance(1.0).settle();
    let Some(DetailAsk::Draw(request)) = take(&host) else { panic!("a still view asks for a drawing") };
    on_print(&host, |dialog| dialog.set_detail(Some(DetailPicture::new(DETAIL, &request))));
    assert!(detail_painted(&mut fixture));

    shift.set(36.0);
    fixture.settle();
    assert!(!detail_painted(&mut fixture), "the old drawing no longer matches the pages");
    assert_eq!(take(&host), Some(DetailAsk::Stop), "the drawing for the old pages is no longer needed");
    fixture.advance(1.0).settle();
    assert!(matches!(take(&host), Some(DetailAsk::Draw(_))), "the moved pages are asked for afresh");
}

/// Without Match printer resolution the window only enlarges the dialog's picture: it asks for nothing.
#[trial]
fn without_matching_the_printer_nothing_is_asked() {
    let (mut fixture, host) = rig(false);
    open_and_zoom(&mut fixture, &host);
    fixture.advance(1.0).settle();
    assert_eq!(take(&host), None);
}

/// Turning Match printer resolution off while a drawing is asked for stops it; on again asks afresh.
#[trial]
fn turning_matching_off_stops_the_drawing() {
    let (mut fixture, host) = rig(true);
    open_and_zoom(&mut fixture, &host);
    fixture.advance(1.0).settle();
    assert!(matches!(take(&host), Some(DetailAsk::Draw(_))));
    on_print(&host, |dialog| dialog.set_match_printer(false));
    fixture.settle();
    assert_eq!(take(&host), Some(DetailAsk::Stop));
    on_print(&host, |dialog| dialog.set_match_printer(true));
    fixture.settle().advance(1.0).settle();
    assert!(matches!(take(&host), Some(DetailAsk::Draw(_))), "on again, the view asks afresh");
}

/// Automation opens and closes the window through the `preview_window` field and the listing reports it.
#[trial]
fn automation_opens_the_window() {
    let (mut fixture, host) = rig(true);
    let ctx = egui::Context::default();
    let listed = |host: &Rc<RefCell<DialogHost>>| on_print(host, |dialog| dialog.json_fields()).and_then(|fields| fields["preview_window"].as_bool());
    assert_eq!(listed(&host), Some(false));
    on_print(&host, |dialog| dialog.set_json_field(&ctx, "preview_window", serde_json::json!(true))).expect("a boolean opens it");
    fixture.settle();
    assert!(window_shown(&fixture), "the window is shown");
    assert_eq!(listed(&host), Some(true));
    assert!(on_print(&host, |dialog| dialog.set_json_field(&ctx, "preview_window", serde_json::json!("yes"))).is_err());
    on_print(&host, |dialog| dialog.set_json_field(&ctx, "preview_zoom", serde_json::json!(3.0))).expect("a zoom in range");
    assert!(on_print(&host, |dialog| dialog.set_json_field(&ctx, "preview_zoom", serde_json::json!(0.5))).is_err(), "below fitting");
}

/// A deeper zoom asks again, for a smaller part no coarser than before, and a drawing for the earlier ask is dropped.
#[trial]
fn a_deeper_zoom_asks_for_a_smaller_part() {
    let (mut fixture, host) = rig(true);
    open_and_zoom(&mut fixture, &host);
    fixture.advance(1.0).settle();
    let Some(DetailAsk::Draw(first)) = take(&host) else { panic!("a still view asks for a drawing") };
    zoom(&mut fixture, &host, 10.0);
    fixture.advance(1.0).settle();
    let Some(DetailAsk::Draw(second)) = take(&host) else { panic!("a deeper zoom asks again") };
    assert!(second.region.area() < first.region.area(), "{first:?} then {second:?}");
    assert!(second.scale >= first.scale, "{first:?} then {second:?}");
    on_print(&host, |dialog| dialog.set_detail(Some(DetailPicture::new(DETAIL, &first))));
    assert!(!detail_painted(&mut fixture), "a drawing for the replaced ask is not shown");
}

/// A drawing grown to whole pixels past the part asked for still answers the ask: here the whole paper's width is in
/// view, so the drawing's region overhangs the paper's edge.
#[trial]
fn a_drawing_grown_to_whole_pixels_is_shown() {
    let (mut fixture, host) = rig(true);
    open_and_zoom(&mut fixture, &host);
    zoom(&mut fixture, &host, 4.0);
    fixture.advance(1.0).settle();
    let Some(DetailAsk::Draw(request)) = take(&host) else { panic!("a still view asks for a drawing") };
    assert!(request.region.width() > PAPER.x, "the drawing overhangs the paper: {request:?}");
    on_print(&host, |dialog| dialog.set_detail(Some(DetailPicture::new(DETAIL, &request))));
    assert!(detail_painted(&mut fixture));
}
