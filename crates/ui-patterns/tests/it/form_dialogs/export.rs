//! The export dialogs' own logic: the settings a document can take and what Export As answers.

use craft_behavior::PixelSize;
use craft_ui::contract::{Bind, Role, SaveKey, Show as _};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog};
use craft_ui::patterns::form_dialogs::{
    ExportAsDialog, ExportAsResult, ExportFormat, ExportMetadata, ExportOptions, ExportOptionsKind, ExportPreview, ExportSize, FormatOptions,
    FormatOptionsDialog, HostedExportAs, HostedFormatOptions, JpegOptions, OutputPathRow, PreviewPane, PreviewState, PreviewView, Resample, ScaleRow,
    ScaleSize, SizeEstimate,
};
use craft_ui::runtime::requests::PathRequest;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

fn document() -> PixelSize {
    PixelSize::new(1200, 800)
}

/// The file name Export asks the host to save under for a document called `name`.
fn requested_file(name: &str) -> String {
    let name = name.to_owned();
    let asked = Rc::new(RefCell::new(None::<PathRequest>));
    let request = Rc::clone(&asked);
    let mut options = ExportOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut out = ExportAsDialog::new(name.clone(), document(), Bind::bound(&mut options)).show(ui);
        if let Some(filed) = out.requests.take_path() {
            *request.borrow_mut() = Some(filed);
        }
    });
    fixture.settle();
    let export = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&export);
    fixture.settle();
    let filed = asked.borrow().clone().expect("Export files a save request");
    filed.file_name.expect("the request names a file")
}

#[trial]
fn export_as_edge_resize_grows_the_preview_well() {
    let mut options = ExportOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1440.0, 1000.0)).settle();
    let layer = craft_ui::testing::snapshot::layer_rects(fixture.ctx()).into_iter().max_by(|a, b| a.area().total_cmp(&b.area())).unwrap();
    let before = fixture.by_label("Preview").expect("the preview well").rect;
    fixture.drag_at(egui::pos2(layer.right() - 1.0, layer.center().y), egui::vec2(140.0, 0.0)).idle(4);
    let after = fixture.by_label("Preview").expect("the resized preview well").rect;
    assert!(after.width() > before.width() + 60.0, "the preview grows from {before:?} to {after:?}");
    let export = fixture.by_label("Export…").expect("the export action");
    assert!(fixture.visible(&export).is_some_and(|target| target.rect.area() > 0.0), "the export action stays visible");
}

#[trial]
fn export_as_keeps_its_footer_reachable_with_larger_fonts_in_a_short_viewport() {
    use std::cell::Cell;
    use std::sync::Arc;

    for scale in [14.0 / 12.0, 16.0 / 12.0] {
        let open = Rc::new(Cell::new(false));
        let shown = Rc::clone(&open);
        let asked = Rc::new(RefCell::new(None::<PathRequest>));
        let requests = Rc::clone(&asked);
        let mut options = ExportOptions::default();
        let mut fixture = Fixture::new(move |ui| {
            if shown.get() {
                let mut out = ExportAsDialog::new("Poster", document(), Bind::bound(&mut options)).show(ui);
                if let Some(request) = out.requests.take_path() {
                    *requests.borrow_mut() = Some(request);
                }
            }
        });
        fixture.window(Vec2::new(640.0, 480.0)).pixels_per_point(1.65).settle();
        assert_eq!(fixture.ctx().viewport_rect().size(), Vec2::new(640.0, 480.0), "the test uses the exact short window");
        let mut fonts = fixture.ctx().fonts(|fonts| fonts.definitions().clone());
        // PhotoCraft changes the loaded faces independently of display scaling.
        for data in fonts.font_data.values_mut() {
            Arc::make_mut(data).tweak.scale *= scale;
        }
        let (face, resized_scale) = fonts.font_data.iter().next().map(|(name, data)| (name.clone(), data.tweak.scale)).expect("the fixture fonts");
        fixture.ctx().set_fonts(fonts);
        open.set(true);
        fixture.settle();
        assert_eq!(fixture.ctx().fonts(|fonts| fonts.definitions().font_data[&face].tweak.scale), resized_scale);

        let dialog = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("Export As is open").rect;
        let visible_export = |fixture: &Fixture| {
            let export = fixture.by_label("Export…").expect("the export action");
            assert!(fixture.ctx().viewport_rect().contains_rect(export.rect), "Export fits the short viewport at {scale}: {export:?}");
            assert!(dialog(fixture).contains_rect(export.rect), "Export stays inside the dialog at {scale}: {export:?}");
            export
        };
        let _ = visible_export(&fixture);
        let initial = dialog(&fixture);
        fixture.drag_at(egui::pos2(initial.center().x, initial.bottom() - 1.0), egui::vec2(0.0, -80.0)).idle(4);
        assert!(dialog(&fixture).height() < initial.height() - 10.0, "the bottom edge resizes the dialog at {scale}");
        let export = visible_export(&fixture);
        fixture.click(&export).settle();
        assert!(asked.borrow().is_some(), "Export opens the save request at {scale}");
    }
}

#[trial]
fn export_as_keeps_its_resized_footer_reachable_when_the_window_shrinks() {
    let asked = Rc::new(RefCell::new(None::<PathRequest>));
    let requests = Rc::clone(&asked);
    let mut options = ExportOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut out = ExportAsDialog::new("Poster", document(), Bind::bound(&mut options)).show(ui);
        if let Some(request) = out.requests.take_path() {
            *requests.borrow_mut() = Some(request);
        }
    });
    fixture.window(Vec2::new(1440.0, 1000.0)).settle();
    let initial = fixture.by_role(Role::DIALOG).first().expect("Export As is open").rect;
    fixture.drag_at(initial.right_bottom() - Vec2::splat(1.0), Vec2::new(260.0, 180.0)).idle(4);
    let resized = fixture.by_role(Role::DIALOG).first().expect("the resized dialog").rect;
    assert!(
        resized.width() > initial.width() + 100.0 && resized.height() > initial.height() + 100.0,
        "the dialog remembers a real resize: {initial:?} -> {resized:?}"
    );

    fixture.window(Vec2::new(640.0, 480.0)).settle();
    let viewport = fixture.ctx().viewport_rect();
    let dialog = fixture.by_role(Role::DIALOG).first().expect("Export As remains open").rect;
    let export = fixture.by_label("Export…").expect("the Export action");
    assert!(viewport.contains_rect(export.rect), "the footer stays inside the smaller window: {export:?} in {viewport:?}");
    assert!(dialog.contains_rect(export.rect), "the footer stays inside the resized dialog: {export:?} in {dialog:?}");
    fixture.click(&export).settle();
    assert!(asked.borrow().is_some(), "the footer action remains reachable after the resize");

    fixture.window(Vec2::new(800.0, 600.0)).settle();
    let before_move = fixture.by_role(Role::DIALOG).first().expect("Export As remains open after the smaller resize").rect;
    fixture.drag_at(egui::pos2(before_move.center().x, before_move.top() + 10.0), Vec2::new(8.0, 8.0)).idle(4);
    let after_move = fixture.by_role(Role::DIALOG).first().expect("Export As remains open after moving").rect;
    assert_eq!(after_move, before_move, "the fitted dialog fills this viewport, so the move is held inside it");

    fixture.window(Vec2::new(1440.0, 1000.0)).settle();
    let restored = fixture.by_role(Role::DIALOG).first().expect("Export As remains open").rect;
    assert_eq!(restored.size(), resized.size(), "the original user-sized dimensions return when the window grows");

    fixture.drag_at(egui::pos2(restored.center().x, restored.top() + 10.0), Vec2::new(450.0, 350.0)).idle(4);
    let moved = fixture.by_role(Role::DIALOG).first().expect("Export As remains open after moving").rect;
    assert!(
        moved.width() <= 1200.0 && moved.height() <= 900.0 && moved.right() > 1200.0 && moved.bottom() > 900.0,
        "the saved dimensions fit but the moved position would hide the footer: {moved:?}"
    );

    fixture.window(Vec2::new(1200.0, 900.0)).settle();
    let viewport = fixture.ctx().viewport_rect();
    let dialog = fixture.by_role(Role::DIALOG).first().expect("Export As remains open in the smaller viewport").rect;
    let export = fixture.by_label("Export…").expect("the export action after the move");
    assert!(viewport.contains_rect(export.rect), "the footer remains in the viewport after a saved move: {export:?} in {viewport:?}");
    assert!(dialog.contains_rect(export.rect), "the footer remains in the dialog after a saved move: {export:?} in {dialog:?}");
    assert_eq!(dialog.size(), moved.size(), "the saved size already fits and remains unchanged");

    fixture.window(Vec2::new(900.0, 700.0)).settle();
    let fitted = fixture.by_role(Role::DIALOG).first().expect("Export As is fitted to the smaller viewport").rect;
    fixture.drag_at(egui::pos2(fitted.center().x, fitted.top() + 10.0), Vec2::new(-40.0, -40.0)).idle(4);
    let positioned = fixture.by_role(Role::DIALOG).first().expect("Export As is positioned for resizing").rect;
    fixture.drag_at(positioned.right_bottom() - Vec2::splat(1.0), Vec2::new(8.0, 8.0)).idle(4);
    let clipped_resize = fixture.by_role(Role::DIALOG).first().expect("the fitted dialog after resizing").rect;
    assert_eq!(clipped_resize.size(), positioned.size(), "the small viewport still caps the displayed size");
    fixture.window(Vec2::new(1000.0, 800.0)).settle();
    let grown_resize = fixture.by_role(Role::DIALOG).first().expect("the resized geometry after room grows").rect;
    assert!(
        (grown_resize.width() - positioned.width() - 8.0).abs() < 2.0 && (grown_resize.height() - positioned.height() - 8.0).abs() < 2.0,
        "a grip resize starts from the fitted visible rect: {positioned:?} -> {grown_resize:?}"
    );
}

#[trial]
fn actual_pixels_uses_one_device_pixel_at_nine_pixels_per_point() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(1440.0, 1000.0)).pixels_per_point(9.0);
    let source = PixelSize::new(6000, 400);
    host.borrow_mut().open(HostedExportAs::new("Poster", source, ExportOptions::default()));
    fixture.settle();
    let revision = host.borrow_mut().get_mut::<HostedExportAs>().unwrap().wanted_preview().expect("the initial preview request").revision;
    fixture.settle();
    host.borrow_mut().get_mut::<HostedExportAs>().unwrap().set_preview(
        ExportPreview::new(
            revision,
            PreviewState::Ready(egui::load::SizedTexture::new(egui::TextureId::User(2), egui::vec2(source.width as f32, source.height as f32))),
        )
        .output_pixels(),
    );
    fixture.settle();

    let actual = fixture.by_label("Actual Pixels").expect("the full output has Actual Pixels");
    fixture.click(&actual).settle();
    let (image, uv) = fixture
        .frame_shapes()
        .into_iter()
        .find_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::User(2) => {
                let uv = egui::Rect::from_points(&mesh.vertices.iter().map(|vertex| vertex.uv).collect::<Vec<_>>());
                Some((mesh.calc_bounds(), uv))
            }
            _ => None,
        })
        .expect("the output texture is painted");
    let device_width = image.width() * fixture.ctx().pixels_per_point();
    let visible_texels = uv.width() * source.width as f32;
    assert!(
        (device_width - visible_texels).abs() < 1.0,
        "nine device pixels per point still show one device pixel per texel: {device_width} vs {visible_texels}"
    );
}

#[trial]
fn pixel_aligned_preview_overlay_receives_the_painted_transform() {
    use craft_behavior::CanvasTransform;
    use egui::{Rect, emath::TSTransform};

    let overlay = Rc::new(RefCell::new(None::<(CanvasTransform, Rect)>));
    let received = Rc::clone(&overlay);
    let texture = egui::load::SizedTexture::new(egui::TextureId::User(3), egui::vec2(900.0, 500.0));
    let view = PreviewView::new(CanvasTransform::new(0.8, Vec2::new(0.137, -0.219)));
    let view_for_ui = view.clone();
    let parent = TSTransform::from_translation(Vec2::new(0.25, -0.125));
    let pixels_per_point = 1.65;
    let mut fixture = Fixture::new(move |ui| {
        ui.ctx().set_transform_layer(ui.layer_id(), parent);
        let slot = Rc::clone(&received);
        let _ = PreviewPane::new("Preview", texture, &view_for_ui)
            .pixel_aligned_origin(true)
            .overlay(move |_, transform, picture| *slot.borrow_mut() = Some((transform, picture)))
            .show(ui);
    });
    fixture.room(Vec2::new(420.0, 300.0)).pixels_per_point(pixels_per_point).settle();

    let well = fixture.by_label("Preview").expect("the preview pane").rect;
    let (painted, picture) = *overlay.borrow().as_ref().expect("the overlay ran");
    let picture_offset = picture.center() - well.center();
    assert!(
        (painted.offset - picture_offset).length() < 0.001,
        "overlay uses the snapped picture origin: {:?} vs {picture_offset:?}",
        painted.offset
    );
    assert_eq!(painted.scale, view.transform.scale, "snapping changes only the painted origin");
    let global_origin = parent * picture.min;
    assert!(
        (global_origin.x * pixels_per_point - (global_origin.x * pixels_per_point).round()).abs() < 0.01
            && (global_origin.y * pixels_per_point - (global_origin.y * pixels_per_point).round()).abs() < 0.01,
        "the painted origin is aligned after the parent's fractional translation: {global_origin:?}"
    );
}

#[trial]
fn actual_pixels_requires_full_output_for_the_current_request() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(1440.0, 1000.0)).pixels_per_point(2.0);
    let source = PixelSize::new(6000, 400);
    host.borrow_mut().open(HostedExportAs::new("Poster", source, ExportOptions::default()));
    fixture.settle();
    let take_preview_request = || host.borrow_mut().get_mut::<HostedExportAs>().unwrap().wanted_preview();
    let revision = take_preview_request().expect("the initial preview request").revision;
    fixture.settle();
    assert!(take_preview_request().is_none(), "an unchanged form has no new preview request");
    let set_preview = |state| host.borrow_mut().get_mut::<HostedExportAs>().unwrap().set_preview(state);
    let texture_id = egui::TextureId::User(1);
    let texture = |size| PreviewState::Ready(egui::load::SizedTexture::new(texture_id, size));
    set_preview(ExportPreview::new(revision, texture(egui::vec2(300.0, 200.0))));
    fixture.settle();
    assert!(fixture.by_label("Fit").is_some());
    assert!(fixture.by_label("Actual Pixels").is_none(), "a proxy is not actual output pixels");

    set_preview(ExportPreview::new(revision, texture(egui::vec2(300.0, 200.0))).output_pixels());
    fixture.settle();
    assert!(fixture.by_label("Actual Pixels").is_none(), "an inconsistent size stays a proxy");

    let output_size = egui::vec2(source.width as f32, source.height as f32);
    set_preview(ExportPreview::new(revision, texture(output_size)).output_pixels());
    fixture.settle();
    let dialog = fixture.by_role(Role::DIALOG).first().expect("the resizable Export As dialog").rect;
    fixture.drag_at(dialog.right_bottom() - Vec2::splat(1.0), Vec2::new(440.0, 340.0)).idle(4);
    let painted = |fixture: &mut Fixture| {
        let mesh = fixture
            .frame_shapes()
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => Some(mesh),
                _ => None,
            })
            .expect("the preview texture was painted");
        let uv = egui::Rect::from_points(&mesh.vertices.iter().map(|vertex| vertex.uv).collect::<Vec<_>>());
        (mesh.calc_bounds(), uv)
    };
    let assert_whole_picture = |fixture: &mut Fixture| {
        let (_, uv) = painted(fixture);
        // The pane's border may trim a point of the fitted mesh.
        assert!(uv.width() > 0.99 && uv.height() > 0.99, "the complete picture is fitted: {uv:?}");
    };
    assert_whole_picture(&mut fixture);
    let preview = fixture.by_label("Preview").expect("the preview well");
    fixture.frame(vec![pointer::moved(preview.center())]);
    fixture.frame(vec![pointer::zoom_wheel(-40.0)]).settle();
    assert_whole_picture(&mut fixture);
    fixture.frame(vec![pointer::zoom_wheel(40.0)]).settle();
    let (_, uv) = painted(&mut fixture);
    assert!(uv.width() < 0.99, "wheel zoom in still crops the picture: {uv:?}");

    let actual = fixture.by_label("Actual Pixels").expect("the real size control");
    fixture.click(&actual).settle();
    let (onscreen, uv) = painted(&mut fixture);
    let visible_texels = uv.width() * output_size.x;
    let device_pixels = onscreen.width() * fixture.ctx().pixels_per_point();
    assert!((device_pixels - visible_texels).abs() < 1.0, "Actual Pixels should give each texel one device pixel");
    assert!(uv.width() < 0.99 && uv.height() > 0.99, "the test image overflows horizontally and fits vertically: {uv:?}");
    let painted_origin = |fixture: &mut Fixture| {
        let (onscreen, uv) = painted(fixture);
        let pixels_per_point = fixture.ctx().pixels_per_point();
        let uv_offset = Vec2::new(uv.min.x * output_size.x, uv.min.y * output_size.y);
        let origin = onscreen.min - uv_offset / pixels_per_point;
        assert!((origin.x * pixels_per_point - (origin.x * pixels_per_point).round()).abs() < 0.01, "x origin is pixel aligned: {origin:?}");
        assert!((origin.y * pixels_per_point - (origin.y * pixels_per_point).round()).abs() < 0.01, "y origin is pixel aligned: {origin:?}");
        origin.to_vec2()
    };
    let _ = painted_origin(&mut fixture);
    let sized_dialog = fixture.by_role(Role::DIALOG).first().expect("the resized dialog").rect;
    let smaller_window = Vec2::new(1200.0, 800.0);
    fixture.window(smaller_window).settle();
    let viewport = fixture.ctx().viewport_rect();
    assert_eq!(viewport.size(), smaller_window, "the fixture applies the requested smaller viewport");
    let fitted_dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog fitted to the smaller window").rect;
    assert!(
        viewport.contains_rect(fitted_dialog),
        "the resizable saved dialog fits inside the actual viewport {viewport:?}: {sized_dialog:?} -> {fitted_dialog:?}"
    );
    assert!(
        (fitted_dialog.width() - sized_dialog.width()).abs() < 1.0,
        "the dialog keeps its available width: {sized_dialog:?} -> {fitted_dialog:?}"
    );
    assert!(fitted_dialog.height() < sized_dialog.height(), "the dialog reduces its constrained height: {sized_dialog:?} -> {fitted_dialog:?}");
    let before_pan = painted_origin(&mut fixture);
    let preview = fixture.by_label("Preview").expect("the resized preview well");
    fixture.drag_at(preview.center(), Vec2::new(8.25, 0.25)).idle(4);
    let after_pan = painted_origin(&mut fixture);
    assert!((after_pan.x - before_pan.x).abs() > 4.0, "a real pan moves the image origin: {before_pan:?} -> {after_pan:?}");

    let preview = fixture.by_label("Preview").expect("the preview well");
    fixture.drag_at(preview.center(), Vec2::new(5000.25, 0.0)).idle(4);
    let at_limit = painted_origin(&mut fixture);
    let preview = fixture.by_label("Preview").expect("the preview well at the pan limit");
    fixture.drag_at(preview.center(), Vec2::new(1000.25, 0.0)).idle(4);
    let beyond_limit = painted_origin(&mut fixture);
    assert!((beyond_limit.x - at_limit.x).abs() < 0.01, "panning remains bounded at the edge: {at_limit:?} -> {beyond_limit:?}");
    let fit = fixture.by_label("Fit").expect("the return to fit");
    fixture.click(&fit).settle();
    assert_whole_picture(&mut fixture);

    let actual = fixture.by_label("Actual Pixels").expect("the one-device-pixel view");
    fixture.click(&actual).settle();
    let preview = fixture.by_label("Preview").expect("the preview to double click");
    fixture.click_at(preview.center()).click_at(preview.center()).settle();
    assert_whole_picture(&mut fixture);
    let fitted_width = painted(&mut fixture).0.width();
    fixture.window(Vec2::new(1700.0, 1200.0)).settle();
    let available_well = fixture.by_label("Preview").expect("the preview well before room growth").rect;
    let before_move = fixture.by_role(Role::DIALOG).first().expect("the dialog to move after room growth").rect;
    fixture.drag_at(egui::pos2(before_move.center().x, before_move.top() + 10.0), Vec2::new(-400.0, 0.0)).idle(4);
    let dialog = fixture.by_role(Role::DIALOG).first().expect("the moved dialog to resize").rect;
    assert!(dialog.left() < before_move.left() - 100.0, "the dialog moved left to create resize headroom: {before_move:?} -> {dialog:?}");
    let viewport = fixture.ctx().viewport_rect();
    assert!(viewport.max.x - dialog.max.x > 180.0, "the enlarged viewport leaves right-edge resize room: {dialog:?} in {viewport:?}");
    assert!(viewport.max.y - dialog.max.y > 100.0, "the enlarged viewport leaves bottom-edge resize room: {dialog:?} in {viewport:?}");
    fixture.drag_at(dialog.right_bottom() - Vec2::splat(1.0), Vec2::new(180.0, 100.0)).idle(4);
    let grown_well = fixture.by_label("Preview").expect("the enlarged preview well").rect;
    assert!(
        grown_well.width() > available_well.width() + 50.0,
        "the enlarged dialog provides a wider limiting well: {available_well:?} -> {grown_well:?}"
    );
    let larger_fitted_width = painted(&mut fixture).0.width();
    assert!(
        larger_fitted_width > fitted_width + 10.0,
        "a double-clicked Fit view follows the enlarged well: {fitted_width} -> {larger_fitted_width}"
    );
    assert_whole_picture(&mut fixture);

    let width = fixture.by_label("Width").expect("export width");
    fixture.click(&width).settle().key(Key::A, Modifiers::COMMAND).type_text("600").key(Key::Tab, Modifiers::NONE).settle();
    let edited = take_preview_request().expect("the edit requests a fresh preview");
    assert!(edited.revision > revision);
    assert_eq!(edited.options.output_size(source).width, 600);
    assert!(fixture.by_label("Actual Pixels").is_none(), "the previous answer no longer describes the output");
}

/// The suggested file name is the document's with what no file name holds turned into underscores; spaces and dots
/// at its ends stay, as production PhotoCraft keeps them, and a name of nothing but spaces and dots is Untitled.
#[trial]
fn the_suggested_file_name_keeps_its_ends_and_drops_what_no_file_name_holds() {
    assert_eq!(requested_file("Poster"), "Poster.png");
    assert_eq!(requested_file(" Artboard 1 "), " Artboard 1 .png");
    assert_eq!(requested_file(" a/b "), " a_b .png");
    assert_eq!(requested_file("a/b:c*?"), "a_b_c__.png");
    assert_eq!(requested_file(" . "), "Untitled.png");
    assert_eq!(requested_file("..."), "Untitled.png");
    let long = "x".repeat(100);
    assert_eq!(requested_file(&long).len(), 80 + ".png".len(), "at most 80 characters");
}

/// Export As picks its format from a select: JPG brings its Quality row. With Constrain Proportions on, a typed width
/// takes the height with it; off, the height stays.
#[trial]
fn export_as_picks_a_format_and_constrains_the_size_by_its_check_box() {
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let shared = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shared.borrow_mut();
        let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut *current)).show(ui);
    });
    fixture.settle();
    assert!(fixture.by_label("Quality").is_none(), "PNG has no quality");
    let format = fixture.by_label("Format").expect("the format select");
    fixture.click(&format).settle();
    let jpg = fixture.by_label("JPG").expect("the select offers JPG");
    fixture.click(&jpg).settle();
    assert_eq!(options.borrow().format, "jpg");
    assert!(fixture.by_label("Quality").is_some(), "JPG shows its Quality row");

    let type_width = |fixture: &mut Fixture, text: &str| {
        let width = fixture.by_label("Width").expect("the width field");
        fixture.click(&width).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
    };
    type_width(&mut fixture, "600");
    assert_eq!(options.borrow().size, ExportSize::pixels(600, 400), "constrained, the height follows the width");

    let constrain = fixture.by_label("Constrain Proportions").expect("the check box under Height");
    fixture.click(&constrain).settle();
    assert!(!options.borrow().lock_aspect, "the check box turns the constraint off");
    type_width(&mut fixture, "900");
    assert_eq!(options.borrow().size, ExportSize::pixels(900, 400), "unconstrained, the height stays");
}

/// The formats of a host that names its own Quality steps for JPG; WebP names none.
fn stepped_formats() -> Vec<ExportFormat> {
    vec![ExportFormat::new("jpg", "JPG").quality(true).quality_scale(1..=7), ExportFormat::new("webp", "WebP").quality(true)]
}

/// A quality that the app sets for the format that the open Format list previews is held to the steps of the format that
/// Escape puts back.
#[trial]
fn escape_in_the_export_format_list_holds_a_quality_of_the_app_to_the_steps_from_before() {
    let options = Rc::new(RefCell::new(options("jpg", 5)));
    let shared = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shared.borrow_mut();
        let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut *current)).formats(stepped_formats()).show(ui);
    });
    fixture.settle();
    let held = || (options.borrow().format.clone(), options.borrow().quality);
    assert_eq!(held(), ("jpg".to_owned(), 5), "the dialog opens on the given settings");
    let format = fixture.by_label("Format").expect("the format select");
    fixture.click(&format).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(held().0, "webp", "the arrow key applies WebP");
    options.borrow_mut().quality = 90;
    fixture.settle();
    assert_eq!(held().1, 90, "WebP takes the quality of the app");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(held(), ("jpg".to_owned(), 7), "JPG has 7 steps");
}

/// Escape in the open Format list puts back the format and the quality that the other format's steps replaced, and keeps
/// a quality that the app set while the list was open.
#[trial]
fn escape_in_the_export_format_list_puts_the_quality_back() {
    for (app, left) in [(None, 85), (Some(5), 5)] {
        let options = Rc::new(RefCell::new(ExportOptions::default()));
        options.borrow_mut().format = "webp".to_owned();
        options.borrow_mut().quality = 85;
        let shared = Rc::clone(&options);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shared.borrow_mut();
            let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut *current)).formats(stepped_formats()).show(ui);
        });
        fixture.settle();
        let held = || (options.borrow().format.clone(), options.borrow().quality);
        assert_eq!(held(), ("webp".to_owned(), 85), "the dialog opens on the given settings");
        let format = fixture.by_label("Format").expect("the format select");
        fixture.click(&format).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(held(), ("jpg".to_owned(), 7), "the arrow key applies JPG, which holds the quality to its steps");
        if let Some(quality) = app {
            options.borrow_mut().quality = quality;
            fixture.settle();
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(held(), ("webp".to_owned(), left), "the quality of the app: {app:?}");
    }
}

/// Escape in the Quality field gives the export the quality from before the typing.
#[trial]
fn escape_in_the_quality_field_puts_the_quality_back() {
    let options = Rc::new(RefCell::new(options("jpg", 5)));
    let shared = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shared.borrow_mut();
        let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut *current)).formats(stepped_formats()).show(ui);
    });
    fixture.settle();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let quality = fields.into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Quality")).expect("the quality field");
    fixture.click(&quality).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
    assert_eq!(options.borrow().quality, 3, "the typed quality shows at once");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(options.borrow().quality, 5);
}

/// The quality that Escape puts back is held to the steps of a format that the app sets during the typing.
#[trial]
fn escape_in_the_quality_field_holds_the_quality_to_the_steps_of_a_new_format() {
    let options = Rc::new(RefCell::new(options("webp", 85)));
    let shared = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shared.borrow_mut();
        let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut *current)).formats(stepped_formats()).show(ui);
    });
    fixture.settle();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let quality = fields.into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Quality")).expect("the quality field");
    fixture.click(&quality).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("5").settle();
    assert_eq!(options.borrow().quality, 5, "the typed quality shows at once");
    options.borrow_mut().format = "jpg".to_owned();
    fixture.settle();
    assert_eq!(options.borrow().quality, 5, "JPG takes the typed quality");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(options.borrow().quality, 7, "JPG has 7 steps");
}

/// A format that names Quality steps captions the two ends of its row and holds an edit to them, and
/// opens a quality outside them on the nearer end. A format that names none keeps the 1 to 100 row,
/// captions and all.
#[trial]
fn a_format_that_names_quality_steps_holds_its_row_to_them() {
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    options.borrow_mut().format = "jpg".to_owned();
    options.borrow_mut().quality = 85;
    let shared = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shared.borrow_mut();
        let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut *current)).formats(stepped_formats()).show(ui);
    });
    fixture.settle();
    assert_eq!(options.borrow().quality, 7, "the opening 85 lands on the scale's last step");
    let shown = painted(&fixture);
    assert!(shown.iter().any(|text| text == "Low") && shown.iter().any(|text| text == "High"), "the row captions the two ends: {shown:?}");

    // The number field: the row's slider, before it on the line, carries the same name, and a click on it would set the
    // value under the pointer.
    let type_quality = |fixture: &mut Fixture, text: &str| {
        let quality = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Quality"))
            .expect("the quality field");
        fixture.click(&quality).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
    };
    type_quality(&mut fixture, "12");
    assert_eq!(options.borrow().quality, 7, "a typed 12 stays on the last step");
    type_quality(&mut fixture, "3");
    assert_eq!(options.borrow().quality, 3, "a step inside the scale stays as typed");

    let format = fixture.by_label("Format").expect("the format select");
    fixture.click(&format).settle();
    let webp = fixture.by_label("WebP").expect("the select offers WebP");
    fixture.click(&webp).settle();
    type_quality(&mut fixture, "100");
    assert_eq!(options.borrow().quality, 100, "WebP keeps the 1 to 100 percent row");
    let shown = painted(&fixture);
    assert!(!shown.iter().any(|text| text == "Low"), "WebP's row shows no scale captions: {shown:?}");
}

/// Switching INTO a format that names Quality steps takes the app's default quality for that format
/// and clamps it into the scale: the default 85 becomes the scale's last step. The framework does not
/// know any app's own steps, so an app that wants an older, wider quality to land on its nearest step
/// maps it before opening the dialog.
#[trial]
fn switching_into_a_stepped_format_clamps_the_quality_it_is_given() {
    let formats = vec![
        ExportFormat::new("png", "PNG").transparency(true),
        ExportFormat::new("jpg", "JPG").quality(true).quality_scale(1..=7),
        ExportFormat::new("webp", "WebP").quality(true),
        ExportFormat::new("avif", "AVIF").quality(true).quality_scale(1..=7),
    ];
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let shared = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shared.borrow_mut();
        let _ = ExportAsDialog::new("Poster", document(), Bind::bound(&mut *current)).formats(formats.clone()).show(ui);
    });
    fixture.settle();
    assert_eq!(
        (options.borrow().format.as_str(), options.borrow().quality),
        ("png", 85),
        "the format the dialog opens on keeps the app's percent quality"
    );
    let format = fixture.by_label("Format").expect("the format select");
    fixture.click(&format).settle();
    let jpg = fixture.by_label("JPG").expect("the select offers JPG");
    fixture.click(&jpg).settle();
    assert_eq!(options.borrow().format, "jpg");
    assert_eq!(options.borrow().quality, 7, "the switch clamps the 85 into the scale, at its last step");

    let pick = |fixture: &mut Fixture, name: &str| {
        let format = fixture.by_label("Format").expect("the format select");
        fixture.click(&format).settle();
        let item = fixture.by_label(name).unwrap_or_else(|| panic!("the select offers {name}"));
        fixture.click(&item).settle();
    };
    pick(&mut fixture, "WebP");
    assert_eq!(options.borrow().quality, 85, "WebP takes its own percent default");
    pick(&mut fixture, "AVIF");
    assert_eq!(options.borrow().format, "avif");
    assert_eq!(options.borrow().quality, 7, "a stepped format with no default of its own clamps the quality it is given too");
}

/// The scale holds the settings a host comes back with, from a preset or its last-used memory, and
/// leaves a format without one at 1 to 100.
#[trial]
fn the_quality_scale_fits_the_settings_a_host_comes_back_with() {
    let formats = stepped_formats();
    let fitted = |format: &str, quality: u8| {
        let mut options = ExportOptions::default();
        options.format = format.to_owned();
        options.quality = quality;
        options.fitted(&formats, &[], document()).quality
    };
    assert_eq!((fitted("jpg", 85), fitted("jpg", 0), fitted("jpg", 4)), (7, 1, 4), "a stepped format keeps its quality inside its steps");
    assert_eq!((fitted("webp", 85), fitted("webp", 140), fitted("webp", 0)), (85, 100, 1), "a format without a scale keeps 1 to 100");
    let reversed = [ExportFormat::new("jpg", "JPG").quality(true).quality_scale(std::ops::RangeInclusive::new(7, 1))];
    assert_eq!(reversed[0].quality_steps(), 1..=7, "a scale named back to front holds the same steps");
    let mut options = ExportOptions::default();
    options.format = "jpg".to_owned();
    options.quality = 85;
    assert_eq!(options.fitted(&reversed, &[], document()).quality, 7, "and fits a quality into them without a panic");
}

/// The JPEG options dialog over `quality`, recording what OK answers.
fn jpeg_dialog(quality: u8) -> (Fixture, Rc<RefCell<Vec<FormatOptions>>>) {
    let answers = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&answers);
    let mut fixture = Fixture::new(move |ui| {
        let shown = FormatOptionsDialog::new(ExportOptionsKind::Jpeg).initial(FormatOptions::Jpeg(JpegOptions::new(quality))).show(ui);
        seen.borrow_mut().extend(shown.result);
    });
    fixture.idle(30);
    (fixture, answers)
}

fn ok(fixture: &mut Fixture) {
    let ok = fixture.by_label("OK").expect("the dialog shows OK");
    fixture.click(&ok).idle(10);
}

#[trial]
fn jpeg_quality_answers_its_opening_value_and_a_preset_pick() {
    let (mut fixture, answers) = jpeg_dialog(6);
    ok(&mut fixture);
    assert_eq!(answers.borrow().as_slice(), [FormatOptions::Jpeg(JpegOptions::new(6))], "OK without an edit answers the opening quality");

    let (mut fixture, answers) = jpeg_dialog(3);
    let preset = fixture.by_label("Preset").expect("the preset list sits beside the quality field");
    fixture.click(&preset).idle(10);
    let maximum = fixture.by_label("Maximum").expect("the list offers Maximum");
    fixture.click(&maximum).idle(10);
    ok(&mut fixture);
    assert_eq!(answers.borrow().as_slice(), [FormatOptions::Jpeg(JpegOptions::new(10))], "picking Maximum sets the quality to 10");
}

/// Escape in the open Preset list puts back the quality from before the list opened, or keeps the quality that assistive
/// technology sets in the Quality field in the same frame.
#[trial]
fn escape_in_the_jpeg_preset_list_keeps_a_quality_set_in_the_same_frame() {
    for (set, expected) in [(None, 8), (Some(6.0), 6)] {
        let (mut fixture, answers) = jpeg_dialog(8);
        let fields = fixture.by_role(Role::SPIN_BUTTON);
        let quality = fields.into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Quality")).expect("the quality field");
        let preset = fixture.by_label("Preset").expect("the preset list sits beside the quality field");
        fixture.click(&preset).idle(10);
        fixture.key(Key::ArrowDown, Modifiers::NONE).idle(10);
        assert!(painted(&fixture).contains(&"10".to_owned()), "the arrow key applies Maximum: {:?}", painted(&fixture));
        let mut events = vec![key_press(Key::Escape, Modifiers::NONE)];
        events.extend(set.map(|value| access_request_on(AccessActionKind::SetValue(value), &quality)));
        fixture.frame(events).idle(10);
        ok(&mut fixture);
        assert_eq!(answers.borrow().as_slice(), [FormatOptions::Jpeg(JpegOptions::new(expected))], "the quality set: {set:?}");
    }
}

#[trial]
fn the_output_file_name_browses_on_a_click_and_edits_the_template_on_alt_click() {
    let path = Rc::new(RefCell::new("render.mov".to_owned()));
    let browsed = Rc::new(RefCell::new(0));
    let (held, count) = (Rc::clone(&path), Rc::clone(&browsed));
    let mut fixture = Fixture::new(move |ui| {
        let shown = OutputPathRow::new(Bind::bound(&mut *held.borrow_mut())).show(ui);
        *count.borrow_mut() += usize::from(shown.browse.is_some());
    });
    fixture.idle(10);
    let link = fixture.by_label("render.mov").expect("the file name is a link");
    fixture.click(&link).idle(4);
    assert_eq!(*browsed.borrow(), 1, "a click on the file name asks for the file dialog");

    fixture.hold(Modifiers::ALT);
    let link = fixture.by_label("render.mov").expect("the link stays after the click");
    fixture.click(&link).idle(2);
    fixture.hold(Modifiers::NONE).idle(4);
    assert_eq!(*browsed.borrow(), 1, "Alt-click opens no file dialog");
    assert!(fixture.by_role(Role::LINK).is_empty(), "Alt-click puts the template field in the link's place");
    fixture.type_text("_v2").idle(2);
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(*path.borrow(), "render.mov", "Escape leaves the value as it was");
    assert!(!fixture.by_role(Role::LINK).is_empty(), "Escape brings the link back");

    fixture.hold(Modifiers::ALT);
    let link = fixture.by_label("render.mov").expect("the link is back");
    fixture.click(&link).idle(2);
    fixture.hold(Modifiers::NONE).idle(4);
    fixture.type_text("_v2").idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(path.borrow().contains("_v2"), "Enter commits the typed template, got {}", path.borrow());
    assert!(!fixture.by_role(Role::LINK).is_empty(), "the committed template shows as the link");
}

/// A radio row is its own section: Targa Options shows "Resolution" once, as the title of the group it names.
#[trial]
fn a_radio_row_shows_its_name_once_as_the_title_of_its_group() {
    let mut fixture = Fixture::new(|ui| {
        FormatOptionsDialog::new(ExportOptionsKind::Targa).opened(Bind::given(true)).show(ui);
    });
    fixture.settle();
    let shown = fixture.texts().iter().filter(|run| run.text.trim_end_matches(':') == "Resolution").count();
    assert_eq!(shown, 1, "the name shows once");
    let groups = fixture.by_role(Role::RADIO_GROUP);
    let [group] = groups.as_slice() else { panic!("one radio group") };
    assert_eq!(fixture.tree().name_of(group.node), Some("Resolution"), "the group is named by the title");
}

fn painted(fixture: &Fixture) -> Vec<String> {
    fixture.texts().iter().map(|run| run.text.clone()).collect()
}

/// The footer note follows the answers for the current values: a request per revision, a stale answer dropped, and the
/// last answer kept while a newer revision is pending.
#[trial]
fn a_format_estimate_shows_only_the_answer_for_the_current_values() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let jpeg = HostedFormatOptions::new(fixture.ctx(), ExportOptionsKind::Jpeg).initial(FormatOptions::Jpeg(JpegOptions::new(6)));
    host.borrow_mut().open(jpeg);
    fixture.idle(10);
    let waiting = painted(&fixture);

    let wanted = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<HostedFormatOptions>().and_then(HostedFormatOptions::wanted_estimate);
    let answer = |host: &Rc<RefCell<DialogHost>>, revision: u64, estimate: Option<SizeEstimate>| {
        if let Some(dialog) = host.borrow_mut().get_mut::<HostedFormatOptions>() {
            dialog.set_estimate(revision, estimate);
        }
    };
    let first = wanted(&host).expect("the dialog asks for an estimate of its opening values").revision;
    fixture.idle(6);
    assert!(wanted(&host).is_none(), "the same values are asked for once");

    answer(&host, first, Some(SizeEstimate::Exact(5_000_000)));
    fixture.idle(4);
    let answered = painted(&fixture);
    assert_ne!(answered, waiting, "the answer replaces the footer note that waited for it");

    let sent = host.borrow_mut().get_mut::<HostedFormatOptions>().map(|dialog| dialog.set_json_field(fixture.ctx(), "format", "progressive".into()));
    assert_eq!(sent, Some(Ok(())), "the encoding is a field of the form");
    fixture.idle(4);
    let second = wanted(&host).expect("a changed value asks again").revision;
    assert!(second > first, "the new request has a newer revision");
    assert_eq!(painted(&fixture), answered, "while the new revision is pending, the last answer stays");

    answer(&host, first, Some(SizeEstimate::Exact(9_000_000_000)));
    fixture.idle(4);
    assert_eq!(painted(&fixture), answered, "an answer for an older revision is dropped");

    answer(&host, second, None);
    fixture.idle(4);
    let none = painted(&fixture);
    assert_ne!(none, answered, "the answer for the current values shows");

    answer(&host, first, Some(SizeEstimate::Exact(1)));
    fixture.idle(4);
    assert_eq!(painted(&fixture), none, "an older answer does not replace a newer one");
}

const REMEMBERED: SaveKey = SaveKey::new("test.export.remembered");

/// Opens Export As over `start` with the remembered key and exports to a path.
fn export_from(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, start: ExportOptions) -> ExportAsResult {
    host.borrow_mut().open(HostedExportAs::new("Poster", document(), start).remember(REMEMBERED));
    fixture.idle(10);
    let export = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&export).idle(4);
    let request = host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).expect("Export asks for a path");
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key.clone(), PathBuf::from("/tmp/poster"));
    }
    fixture.idle(6);
    host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).expect("the answered path finishes the dialog")
}

/// The options Export As opens with when the app gave `start`, then cancelled.
fn opened_with(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, start: ExportOptions) -> ExportOptions {
    host.borrow_mut().open(HostedExportAs::new("Poster", document(), start).remember(REMEMBERED));
    fixture.idle(10);
    let options = host.borrow_mut().get_mut::<HostedExportAs>().map(|dialog| dialog.options().clone()).expect("the dialog is open");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(host.borrow().is_empty(), "Escape closes the dialog");
    options
}

/// The default options with `format` at `quality`.
fn options(format: &str, quality: u8) -> ExportOptions {
    let mut options = ExportOptions::default();
    options.format = format.to_owned();
    options.quality = quality;
    options
}

#[trial]
fn export_as_starts_from_its_remembered_options_and_stores_the_confirmed_ones() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let mut jpeg = options("jpg", 40);
    jpeg.scale_all = vec![ScaleRow::default(), ScaleRow::new(ScaleSize::X2, "@2x")];

    let first = export_from(&host, &mut fixture, jpeg.clone());
    assert_eq!(first.options.format, "jpg", "nothing stored: the dialog exports what it was given");
    assert_eq!(opened_with(&host, &mut fixture, ExportOptions::default()).format, "png", "an export not stored leaves the next open as given");

    first.remember(fixture.ctx());
    let reopened = opened_with(&host, &mut fixture, ExportOptions::default());
    assert_eq!((reopened.format.as_str(), reopened.quality), ("jpg", 40), "the stored options replace the given ones at open");
    assert_eq!(reopened.scale_all, jpeg.scale_all, "the stored Scale All rows come back with them");

    let webp = options("webp", 55);
    let _unstored = export_from(&host, &mut fixture, webp);
    let again = opened_with(&host, &mut fixture, ExportOptions::default());
    assert_eq!((again.format.as_str(), again.quality), ("jpg", 40), "a result not stored leaves the stored options as they were");
    assert_eq!(again.scale_all, jpeg.scale_all, "and their Scale All rows");
}

/// Export As lists the app's resample methods in the order it gives, and an unlisted opening method opens as Automatic
/// when listed, else as the first listed one.
#[trial]
fn export_as_lists_resample_methods_in_the_hosts_order() {
    let methods = vec![Resample::Bicubic, Resample::BicubicSmoother, Resample::NearestNeighbor, Resample::PreserveDetails];
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let mut start = ExportOptions::default();
    start.resample = Resample::Lanczos;
    host.borrow_mut().open(HostedExportAs::new("Poster", document(), start).methods(methods.clone()));
    fixture.idle(10);
    let opened = host.borrow_mut().get_mut::<HostedExportAs>().map(|dialog| dialog.options().resample).expect("the dialog is open");
    assert_eq!(opened, Resample::Bicubic, "without Automatic in the list, the first listed method opens");

    let select = fixture.by_label("Resample").expect("the resample select");
    fixture.access(AccessActionKind::Focus, &select).idle(2);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    let mut options = fixture.by_role(Role::LIST_BOX_OPTION);
    options.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let names: Vec<String> = options.iter().map(|option| fixture.tree().name_of(option.node).expect("the option has a name").to_owned()).collect();
    assert_eq!(names.len(), methods.len(), "the list offers the listed methods only");
    assert_eq!(
        names,
        ["Bicubic (smooth gradients)", "Bicubic Smoother (enlargement)", "Nearest Neighbor (hard edges)", "Preserve Details"],
        "the list keeps the host's order"
    );
}

/// Export As with the app's resample methods offers no other: an unlisted opening method opens as the first listed
/// one, and automation cannot set an unlisted one.
#[trial]
fn export_as_offers_only_the_apps_resample_methods() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let mut start = ExportOptions::default();
    start.resample = Resample::Lanczos;
    let methods = vec![Resample::Automatic, Resample::Bicubic];
    host.borrow_mut().open(HostedExportAs::new("Poster", document(), start).methods(methods));
    fixture.idle(10);
    let opened = host.borrow_mut().get_mut::<HostedExportAs>().map(|dialog| dialog.options().resample).expect("the dialog is open");
    assert_eq!(opened, Resample::Automatic, "an unlisted method opens as the first listed one");

    let mut host = host.borrow_mut();
    let dialog = host.get_mut::<HostedExportAs>().expect("the dialog is open");
    assert!(dialog.set_json_field(fixture.ctx(), "resample", "lanczos".into()).is_err(), "an unlisted method is refused");
    dialog.set_json_field(fixture.ctx(), "resample", "bicubic".into()).expect("a listed method is taken");
    assert_eq!(dialog.options().resample, Resample::Bicubic);
}

/// Whether `shapes` paint the transparency checkerboard: a rect filled with a texture that repeats across it.
fn checkered(shapes: &[egui::Shape]) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.brush.as_ref().is_some_and(|brush| brush.uv.width() > 1.0 || brush.uv.height() > 1.0),
        egui::Shape::Vec(inner) => checkered(inner),
        _ => false,
    })
}

/// Whether Export As over `start` paints a checkerboard in its preview, while the preview renders and, with `ready`,
/// once a wide opaque picture is shown.
fn previews_over_a_checkerboard(start: ExportOptions, ready: bool) -> bool {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedExportAs::new("Poster", document(), start));
    fixture.idle(10);
    let size = [300, 100];
    let image = egui::ColorImage::new(size, vec![egui::Color32::WHITE; size[0] * size[1]]);
    let texture = fixture.ctx().load_texture("wide-opaque", image, egui::TextureOptions::default());
    if ready {
        let picture = egui::load::SizedTexture::new(texture.id(), Vec2::new(size[0] as f32, size[1] as f32));
        if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
            let wanted = dialog.wanted_preview().expect("the dialog asks for a preview of its opening values");
            dialog.set_preview(ExportPreview::new(wanted.revision, PreviewState::Ready(picture)));
        }
        fixture.idle(4);
    }
    checkered(&fixture.frame_shapes())
}

/// A file that keeps transparency previews over a checkerboard; one without it (JPG, or transparency unchecked) shows
/// none, under the picture or in the empty well while it renders, as it has no transparent parts to show.
#[trial]
fn only_a_file_that_keeps_transparency_previews_over_a_checkerboard() {
    let mut flat = ExportOptions::default();
    flat.transparency = false;
    for ready in [false, true] {
        assert!(previews_over_a_checkerboard(ExportOptions::default(), ready), "PNG keeps transparency (ready: {ready})");
        assert!(!previews_over_a_checkerboard(options("jpg", 85), ready), "JPG has none (ready: {ready})");
        assert!(!previews_over_a_checkerboard(flat.clone(), ready), "PNG with transparency off has none (ready: {ready})");
    }
}

/// Export As over `options` for a `source`-sized document.
fn export_as(source: PixelSize, options: &Rc<RefCell<ExportOptions>>) -> Fixture {
    let shared = Rc::clone(options);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shared.borrow_mut();
        let _ = ExportAsDialog::new("Poster", source, Bind::bound(&mut *current)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    fixture
}

/// Types `text` into the field named `label` and commits it.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

/// The warning under the size while it was rounded or held to the limits.
const INEXACT: &str = "The size could not be met exactly as typed and was rounded or limited. For an exact size, use Canvas Size or scale the layer.";

/// storytold/photocraft#13729: Metadata is None or Copyright and Contact Info, two radio buttons; settings saved with
/// the earlier EXIF or All open on Copyright and Contact Info, so they never write the whole packet.
#[trial]
fn metadata_is_none_or_copyright_and_the_earlier_choices_load_as_copyright() {
    for earlier in [ExportMetadata::Exif, ExportMetadata::All] {
        let mut options = ExportOptions::default();
        options.metadata = earlier;
        assert_eq!(options.fitted(&ExportFormat::standard(), &[], document()).metadata, ExportMetadata::Copyright, "{earlier:?}");
    }
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let mut fixture = export_as(document(), &options);
    assert!(fixture.by_label("EXIF").is_none(), "no EXIF choice");
    let copyright = fixture.by_label("Copyright and Contact Info").expect("the second radio button");
    let none = fixture.by_label("None").expect("the first radio button");
    assert!(none.center().y < copyright.center().y, "None comes first");
    fixture.click(&copyright).settle();
    assert_eq!(options.borrow().metadata, ExportMetadata::Copyright);
}

/// storytold/photocraft#13738: Scale takes decimals and stops at 7500 percent; a size rounded to whole pixels or held
/// to the limit shows the warning, an exact one does not.
#[trial]
fn scale_takes_decimals_up_to_7500_percent_and_warns_when_it_rounds_or_clamps() {
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let mut fixture = export_as(document(), &options);
    type_into(&mut fixture, "Scale", "33.3");
    let ExportSize::Scale(scale) = options.borrow().size else { panic!("a scale") };
    assert!(scale > 33.0 && scale < 34.0, "decimals kept: {scale}");
    assert!(fixture.by_label(INEXACT).is_some(), "1200 × 33.3 % is not whole: the warning");
    type_into(&mut fixture, "Scale", "250");
    assert_eq!(options.borrow().size, ExportSize::Scale(250.0));
    assert!(fixture.by_label(INEXACT).is_none(), "an exact size clears it");
    type_into(&mut fixture, "Scale", "9000");
    assert_eq!(options.borrow().size, ExportSize::Scale(7500.0), "held to 7500 percent");
    assert!(fixture.by_label(INEXACT).is_some(), "and says so");
    let mut over = ExportOptions::default();
    over.size = ExportSize::Scale(7500.0);
    assert_eq!(over.fitted(&ExportFormat::standard(), &[], document()).size, ExportSize::Scale(7500.0), "a remembered 7500 percent loads");
}

/// storytold/photocraft#13738: on a source whose 7500 percent passes the pixel limit, a preset from Scale's list past
/// it applies held to the limit, with the warning; with Constrain Proportions a typed side is held so the linked side
/// stays inside the limit too.
#[trial]
fn a_scale_preset_and_a_linked_side_past_the_pixel_limit_are_held_to_it() {
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let mut fixture = export_as(PixelSize::new(100_000, 100_000), &options);
    let scale = fixture.by_label("Scale").expect("the scale field");
    fixture.click(&scale).settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    let preset = fixture.by_label("500%").expect("the preset list");
    fixture.click(&preset).settle();
    assert_eq!(options.borrow().size, ExportSize::Scale(300.0), "300000 pixels is the limit");
    assert!(fixture.by_label(INEXACT).is_some());

    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let mut fixture = export_as(PixelSize::new(100, 10_000), &options);
    type_into(&mut fixture, "Width", "4000");
    assert_eq!(options.borrow().size, ExportSize::pixels(3000, 300_000), "the linked height stops at the pixel limit");
    assert!(fixture.by_label(INEXACT).is_some());

    // A valid Scale result one pixel past the linked limit (7498 % of 1 × 4001 is 75 × 299995) is left alone; an edit
    // of the side is held to the limit, 74 pixels.
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let mut fixture = export_as(PixelSize::new(1, 4001), &options);
    type_into(&mut fixture, "Scale", "7498");
    fixture.idle(4);
    assert_eq!(options.borrow().size, ExportSize::Scale(7498.0), "left alone");
    type_into(&mut fixture, "Width", "200");
    assert_eq!(options.borrow().size, ExportSize::pixels(74, 296_074), "held to the linked limit");
}

/// A size field whose text is deleted puts back the output size from before the typing: a size in pixels stays one after
/// an edit of Scale, and a scale stays one after an edit of Width, also past the limit of a typed side.
#[trial]
fn an_export_size_field_left_empty_puts_the_exact_size_back() {
    let apart = ExportSize::pixels(100, 50);
    for (source, size, lock, label, typed, changed) in [
        (PixelSize::new(100, 100), apart, false, "Scale", "50", ExportSize::Scale(50.0)),
        (PixelSize::new(1, 4001), ExportSize::Scale(7498.0), true, "Width", "50", ExportSize::pixels(50, 200_050)),
        (PixelSize::new(1, 4001), ExportSize::Scale(7498.0), true, "Height", "4001", ExportSize::pixels(1, 4001)),
        // The linked limit holds the typed width to 74 pixels.
        (PixelSize::new(1, 4001), ExportSize::Scale(7498.0), true, "Width", "200", ExportSize::pixels(74, 296_074)),
    ] {
        let mut given = ExportOptions::default();
        given.size = size;
        given.lock_aspect = lock;
        let options = Rc::new(RefCell::new(given));
        let mut fixture = export_as(source, &options);
        let field = fixture.by_label(label).expect("the size field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).idle(2);
        assert_eq!(options.borrow().size, changed, "{label}: the typed number applies");
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
        assert_eq!(options.borrow().size, size, "{label}: the size from before the typing is back");
    }
}

/// Export As for a source of 100 by 100 pixels with an unlinked output size of 100 by 50, after `text` is typed into the
/// field named `label` and selected.
fn typed_unlinked(label: &str, text: &str) -> (Fixture, Rc<RefCell<ExportOptions>>) {
    let mut given = ExportOptions::default();
    given.size = ExportSize::pixels(100, 50);
    given.lock_aspect = false;
    let options = Rc::new(RefCell::new(given));
    let mut fixture = export_as(PixelSize::new(100, 100), &options);
    let field = fixture.by_label(label).expect("the size field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND);
    (fixture, options)
}

/// A width that assistive technology sets in the frame in which Height is left empty stays, and the height from before
/// the typing is back.
#[trial]
fn an_export_width_set_while_the_height_ends_empty_stays() {
    let (mut fixture, options) = typed_unlinked("Height", "40");
    assert_eq!(options.borrow().size, ExportSize::pixels(100, 40), "the typed height applies");
    let [width, height] = ["Width", "Height"].map(|label| fixture.by_label(label).expect("the size field"));
    // Setting Width moves the focus to it. The focus returns to Height in the same frame, so the typing stays open.
    let mut events = vec![access_request_on(AccessActionKind::SetValue(70.0), &width), access_request_on(AccessActionKind::Focus, &height)];
    events.extend([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)));
    fixture.frame(events).settle();
    assert_eq!(options.borrow().size, ExportSize::pixels(70, 50));
}

/// A linked width that is set in the frame in which Height is left empty keeps its height, also where that height is the
/// typed one.
#[trial]
fn a_linked_export_width_set_while_the_height_ends_empty_keeps_its_height() {
    let options = Rc::new(RefCell::new(ExportOptions::default()));
    let mut fixture = export_as(PixelSize::new(300, 100), &options);
    let [width, height] = ["Width", "Height"].map(|label| fixture.by_label(label).expect("the size field"));
    fixture.click(&height).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("51").idle(2);
    assert_eq!(options.borrow().size, ExportSize::pixels(153, 51), "the width follows the typed height");
    fixture.key(Key::A, Modifiers::COMMAND);
    let mut events = vec![access_request_on(AccessActionKind::SetValue(152.0), &width), access_request_on(AccessActionKind::Focus, &height)];
    events.extend([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)));
    fixture.frame(events).settle();
    assert_eq!(options.borrow().size, ExportSize::pixels(152, 51));
}

/// Constrain Proportions checked while a typed width is open still holds when the width is left empty: the height follows
/// the restored width.
#[trial]
fn an_export_size_linked_during_a_width_edit_keeps_its_proportions() {
    let (mut fixture, options) = typed_unlinked("Width", "60");
    let [constrain, width] = ["Constrain Proportions", "Width"].map(|label| fixture.by_label(label).expect("the control"));
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &constrain), access_request_on(AccessActionKind::Focus, &width)]).settle();
    assert_eq!(options.borrow().size, ExportSize::pixels(60, 60), "the height follows the typed width");
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
    assert_eq!((options.borrow().size, options.borrow().lock_aspect), (ExportSize::pixels(100, 100), true));
}

/// A scale that is left empty is the one from before the typing, also where the typed scale makes the same pixels and
/// Constrain Proportions is unchecked during the typing.
#[trial]
fn an_export_scale_unlinked_during_its_edit_comes_back_exactly() {
    let mut given = ExportOptions::default();
    given.size = ExportSize::Scale(100.0);
    given.lock_aspect = true;
    let options = Rc::new(RefCell::new(given));
    let mut fixture = export_as(PixelSize::new(100, 100), &options);
    let [constrain, scale] = ["Constrain Proportions", "Scale"].map(|label| fixture.by_label(label).expect("the control"));
    fixture.click(&scale).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("100.1").idle(2);
    assert_eq!(options.borrow().size, ExportSize::Scale(100.1), "the typed scale applies");
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &constrain), access_request_on(AccessActionKind::Focus, &scale)]).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
    assert_eq!((options.borrow().size, options.borrow().lock_aspect), (ExportSize::Scale(100.0), false));
}

/// A height that is rounded to the height that the size had keeps its warning when a width typed at the same time is left
/// empty, whether or not the typed width was rounded too. Without such a height the warning goes with the typed width.
#[trial]
fn the_warning_of_a_rounded_height_stays_when_a_typed_width_is_left_empty() {
    for (typed, height, warns) in [("60", Some(50.4), true), ("60.4", Some(50.4), true), ("60.4", None, false)] {
        let case = format!("width {typed}, height {height:?}");
        let (mut fixture, options) = typed_unlinked("Width", typed);
        assert_eq!(options.borrow().size, ExportSize::pixels(60, 50), "{case}: the typed width applies");
        assert_eq!(fixture.by_label(INEXACT).is_some(), typed == "60.4", "{case}: only a rounded width shows the warning");
        if let Some(height) = height {
            let [width_field, height_field] = ["Width", "Height"].map(|label| fixture.by_label(label).expect("the size field"));
            // Setting Height moves the focus to it. The focus returns to Width in the same frame, so the typing stays open.
            let set = access_request_on(AccessActionKind::SetValue(height), &height_field);
            fixture.frame(vec![set, access_request_on(AccessActionKind::Focus, &width_field)]).settle();
            assert_eq!(options.borrow().size, ExportSize::pixels(60, 50), "{case}: the height is rounded to the one it had");
            assert!(fixture.by_label(INEXACT).is_some(), "{case}: the rounded height shows the warning");
        }
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
        assert_eq!(options.borrow().size, ExportSize::pixels(100, 50), "{case}: the width from before the typing is back");
        assert_eq!(fixture.by_label(INEXACT).is_some(), warns, "{case}");
    }
}
