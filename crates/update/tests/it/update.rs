//! The update dialogs on the dialog host and the `Updater` that feeds them: defaults and keys, startup order,
//! the check dialog's states, the install flow and the launcher's version choice.

use craft_host::{AppInfo, Host};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogResult, dialog_id};
use craft_ui::testing::{Fixture, trial};
use craft_update::Distribution;
use craft_update::pins::{Pins, VersionTrack};
use craft_update::release::Release;
use craft_update::stack_dialogs::{CheckChoice, UpdateCheckDialog, UpdateChoice, UpdatePromptDialog, UpdateWords};
use craft_update::suite::PHOTOCRAFT;
use craft_update::updater::{Action, CheckSource, Status, Updater};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

type Dialogs = Rc<RefCell<DialogHost>>;
type Checked = Result<Option<Release>, craft_update::CheckError>;

fn newer() -> Release {
    Release { tag: "v9.0.0".into(), version: craft_update::parse_version("9.0.0"), ..Release::default() }
}

/// The host builder of a test app. Its jobs run inline, so an icon's raster lands in the next frame, not whenever a
/// background thread gets to it.
fn photocraft() -> craft_host::HostBuilder {
    Host::builder(AppInfo { id: "photocraft", name: "PhotoCraft", version: "1.0" }).jobs(Arc::new(craft_host::InlineJobs))
}

/// A fixture running `dialogs` every pass for an app named PhotoCraft.
fn rig(dialogs: DialogHost) -> (Fixture, Dialogs) {
    rig_for(dialogs, photocraft().build())
}

/// A fixture running `dialogs` every pass for the app `host` names.
fn rig_for(dialogs: DialogHost, host: Host) -> (Fixture, Dialogs) {
    let dialogs: Dialogs = Rc::new(RefCell::new(dialogs));
    let shown = dialogs.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.host(Arc::new(host));
    fixture.settle();
    (fixture, dialogs)
}

fn click(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("no `{label}` on screen"));
    fixture.click(&target);
    fixture.idle(3);
}

fn ctx() -> egui::Context {
    Fixture::new(|_| {}).ctx().clone()
}

/// An updater that never reads the real version-choice file.
fn updater(answer: Checked) -> Updater {
    Updater::new(&PHOTOCRAFT, "0.1.0").with_source(Arc::new(move || answer.clone())).with_pins_path(no_pins())
}

fn no_pins() -> std::path::PathBuf {
    std::env::temp_dir().join("craft-update-tests-no-such-dir").join("versions.json")
}

#[trial]
fn a_request_during_the_startup_check_is_not_lost() {
    let (ctx, mut u) = (ctx(), updater(Ok(None)));
    u.check_at_start();
    u.check_now();
    u.settle_for_tests(&ctx);
    assert_eq!(u.status(), &Status::UpToDate);
}

/// A ready updater built for a screen test reports Ready to a requested check, asks the app to close only on Restart
/// to Update while the app may close, and starts its helper once, at the exit.
#[trial]
fn a_ready_updater_closes_on_restart_and_starts_its_helper_at_the_exit() {
    let (_fixture, dialogs) = rig(DialogHost::new());
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let helper = started.clone();
    let mut u = Updater::ready_for_tests(&PHOTOCRAFT, "0.1.0", newer(), move || {
        helper.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    })
    .with_pins_path(no_pins());
    u.check_now();
    assert_eq!(u.status(), &Status::Ready, "a requested check finds the update ready");
    assert_eq!(u.run(&mut dialogs.borrow_mut(), true), Action::None, "nothing closes the app before Restart to Update");
    u.restart_to_update();
    assert_eq!(u.run(&mut dialogs.borrow_mut(), false), Action::None, "unsaved work holds the close");
    assert_eq!(u.run(&mut dialogs.borrow_mut(), true), Action::Close, "Restart to Update asks the app to close");
    assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 0, "the helper waits for the exit");
    drop(u);
    assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1, "the exit starts the helper once");
}

#[trial]
fn a_check_exposes_the_release_it_found_and_an_up_to_date_one_exposes_none() {
    let ctx = ctx();
    let mut found = updater(Ok(Some(newer())));
    assert!(found.available().is_none());
    found.check_now();
    found.settle_for_tests(&ctx);
    assert_eq!(found.available().map(|r| r.tag.as_str()), Some("v9.0.0"));
    let mut current = updater(Ok(None));
    current.check_now();
    current.settle_for_tests(&ctx);
    assert!(current.available().is_none());
}

#[trial]
fn a_rate_limited_check_is_its_own_status_so_the_app_can_translate_it() {
    let ctx = ctx();
    let mut u = updater(Err(craft_update::CheckError::RateLimited));
    u.check_now();
    u.settle_for_tests(&ctx);
    assert_eq!(u.status(), &Status::RateLimited);
    let mut other = updater(Err("offline".into()));
    other.check_now();
    other.settle_for_tests(&ctx);
    assert_eq!(other.status(), &Status::Failed("offline".into()), "any other reason stays data");
}

/// The check dialog open in `status`: whether `text` is on screen.
fn check_dialog_shows(status: Status, text: &str) -> bool {
    let mut dialog = UpdateCheckDialog::new("0.1.0");
    dialog.set_status(status);
    let mut dialogs = DialogHost::new();
    dialogs.open(dialog);
    let (fixture, _) = rig(dialogs);
    fixture.texts().iter().any(|t| t.text.contains(text)) || fixture.by_label(text).is_some()
}

/// The check dialog's head for the app `host` names: how many textured shapes the dialog paints (the dialog's own
/// chrome paints some), and whether it shows the app name's initial in the icon's place.
fn check_dialog_head(host: Host) -> (usize, bool) {
    let mut dialog = UpdateCheckDialog::new("0.1.0");
    dialog.set_status(Status::UpToDate);
    let mut dialogs = DialogHost::new();
    dialogs.open(dialog);
    let (mut fixture, _) = rig_for(dialogs, host);
    let textured = textured_shapes(&mut fixture);
    (textured, fixture.texts().iter().any(|t| t.text == "P"))
}

/// How many textured shapes the frame paints: pictures, and the dialog's own chrome that is textured.
fn textured_shapes(fixture: &mut Fixture) -> usize {
    fixture
        .frame_shapes()
        .iter()
        .filter(|shape| match shape {
            egui::Shape::Mesh(mesh) => mesh.texture_id != egui::TextureId::default(),
            egui::Shape::Rect(rect) => rect.brush.is_some(),
            _ => false,
        })
        .count()
}

/// The app gives its icon once, to its host beside its name, and the check dialog shows it in its head, which the
/// prompt shares; an app without one shows its name's initial.
#[trial]
fn the_update_dialogs_show_the_icon_the_app_gives_its_host() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([240, 122, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap_or_else(|error| panic!("the icon encodes: {error}"));
    let icon: &'static [u8] = Box::leak(png.into_boxed_slice());
    let (with_icon, initial_with_icon) = check_dialog_head(photocraft().app_icon(craft_host::AppIconSource::new(icon)).build());
    let (without, initial_without) = check_dialog_head(photocraft().build());
    assert!(with_icon > without, "the icon paints a picture: {with_icon} textured shapes against {without}");
    assert!(!initial_with_icon, "the icon takes the initial's place");
    assert!(initial_without, "no icon: the initial");
}

#[trial]
fn the_check_dialog_words_a_rate_limit_itself_and_passes_other_reasons_through() {
    let words = UpdateWords::default();
    assert!(check_dialog_shows(Status::RateLimited, words.rate_limited.as_str()));
    assert!(!check_dialog_shows(Status::Failed("offline".into()), words.rate_limited.as_str()));
    assert!(check_dialog_shows(Status::Failed("offline".into()), "offline"));
}

/// A requested check while checks are off says so, and offers no second check.
#[trial]
fn the_check_dialog_says_checks_are_off() {
    assert!(check_dialog_shows(Status::Off, "Update checks are turned off in PhotoCraft."));
    let words = UpdateWords::default();
    assert!(!check_dialog_shows(Status::Off, words.check_again.as_str()));
}

#[trial]
fn a_panicking_check_is_an_error_not_a_hang() {
    let ctx = ctx();
    let mut u = Updater::new(&PHOTOCRAFT, "0.1.0").with_source(Arc::new(|| std::panic::panic_any("boom"))).with_pins_path(no_pins());
    u.check_now();
    u.settle_for_tests(&ctx);
    assert!(matches!(u.status(), Status::Failed(_)));
}

#[trial]
fn an_install_waits_while_the_app_holds_unsaved_work() {
    let (mut fixture, dialogs) = rig(DialogHost::new());
    let mut u = updater(Ok(None));
    u.offer(newer());
    u.settle_for_tests(&ctx());
    u.request_install(false);
    assert!(!u.is_installing(), "nothing is scheduled while there is unsaved work");
    assert!(u.status_message().is_some());
    u.run(&mut dialogs.borrow_mut(), false);
    fixture.idle(3);
    click(&mut fixture, "Later");
    u.run(&mut dialogs.borrow_mut(), false);
    assert!(!u.prompt_open());
    assert!(u.request_install(false), "a release the updater knows of needs no open prompt");
    assert!(!updater(Ok(None)).request_install(true), "no known release reports false");
    assert!(u.status_message().is_some_and(|m| m.contains("Save or close")), "the public status line carries the note");
}

fn pin(path: &Path, track: &VersionTrack) {
    let mut pins = Pins::default();
    pins.set(PHOTOCRAFT.id, track);
    pins.save(path).expect("the pins save");
}

#[trial]
fn a_prompt_opened_before_the_pin_cannot_install_the_stable_release() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("versions.json");
    let mut u = Updater::new(&PHOTOCRAFT, "0.13.0").with_source(Arc::new(|| Ok(Some(newer())))).with_pins_path(&path);
    u.offer(newer());
    u.settle_for_tests(&ctx());
    assert!(u.prompt_open());
    pin(&path, &VersionTrack::Pinned("v0.13.0".into()));
    u.request_install(true);
    assert!(!u.is_installing(), "nothing installs once the launcher pinned the app");
    assert!(!u.prompt_open());
}

/// A pin the launcher makes while an offer is inspected holds the offer: no prompt opens.
#[trial]
fn a_pin_made_while_an_offer_is_inspected_holds_the_offer() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("versions.json");
    let mut u = Updater::new(&PHOTOCRAFT, "0.13.0").with_source(Arc::new(|| Ok(Some(newer())))).with_pins_path(&path);
    u.offer(newer());
    pin(&path, &VersionTrack::Pinned("v0.13.0".into()));
    u.settle_for_tests(&ctx());
    assert!(!u.prompt_open(), "no prompt for the stable release once the launcher pinned the app");
    assert!(u.managed().is_some());
}

#[trial]
fn a_pin_made_while_the_check_runs_still_holds_its_answer() {
    let ctx = ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("versions.json");
    let during = path.clone();
    // The check itself pins the app before answering, as the launcher could mid-check.
    let source: CheckSource = Arc::new(move || {
        pin(&during, &VersionTrack::Pinned("v0.13.0".into()));
        Ok(Some(newer()))
    });
    let mut u = Updater::new(&PHOTOCRAFT, "0.13.0").with_source(source).with_pins_path(&path);
    u.check_now();
    u.settle_for_tests(&ctx);
    assert!(!u.prompt_open());
    assert_eq!(u.status(), &Status::Managed);
}

#[trial]
fn the_launchers_pin_wins_over_a_package_manager() {
    let ctx = ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("versions.json");
    pin(&path, &VersionTrack::Pinned("v0.13.0".into()));
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&asked);
    let mut u = Updater::new(&PHOTOCRAFT, "0.13.0")
        .with_source(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Some(newer()))
        }))
        .with_pins_path(&path)
        .with_distribution(Some(Distribution::new("Nix", "Rebuild to update.")));
    u.check_at_start();
    u.settle_for_tests(&ctx);
    assert!(!u.prompt_open(), "no prompt, not even the package manager's");
    u.check_now();
    u.settle_for_tests(&ctx);
    assert_eq!(u.status(), &Status::Managed);
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0, "the pin is read before any release lookup");
}

/// The update prompt for `self_updating`, set up by `set`, open on a host in a fixture.
fn prompt(self_updating: bool, set: impl FnOnce(&mut UpdatePromptDialog)) -> (Fixture, Dialogs) {
    let mut dialog = UpdatePromptDialog::new(newer(), "0.1.0", self_updating);
    set(&mut dialog);
    let mut dialogs = DialogHost::new();
    dialogs.open(dialog);
    rig(dialogs)
}

fn prompt_dialog(dialogs: &Dialogs, read: impl FnOnce(&mut UpdatePromptDialog) -> bool) -> bool {
    dialogs.borrow_mut().get_mut_by_id::<UpdatePromptDialog>(dialog_id("updateDialog.prompt")).is_some_and(read)
}

/// Work the app can save: the main button says so, and a click answers as the update button does.
#[trial]
fn a_prompt_with_work_to_save_offers_save_and_update() {
    let (mut fixture, dialogs) = prompt(true, |d| d.set_offer_save(true));
    assert!(fixture.by_label("Save and Update").is_some() && fixture.by_label("Later").is_some());
    assert!(fixture.by_label("Update and Restart").is_none());
    click(&mut fixture, "Save and Update");
    assert!(prompt_dialog(&dialogs, UpdatePromptDialog::take_update_request));
}

/// A ready update with work to save offers Save and Update, not Restart to Update.
#[trial]
fn a_ready_prompt_with_work_to_save_offers_save_and_update() {
    let (mut fixture, dialogs) = prompt(false, |d| {
        d.set_ready(true);
        d.set_offer_save(true);
    });
    assert!(fixture.by_label("Save and Update").is_some());
    assert!(fixture.by_label("Restart to Update").is_none());
    click(&mut fixture, "Save and Update");
    assert!(prompt_dialog(&dialogs, UpdatePromptDialog::take_update_request));
}

/// A copy that can't update itself keeps its Download button, whatever the app can save.
#[trial]
fn a_download_prompt_never_offers_save_and_update() {
    let (fixture, _dialogs) = prompt(false, |d| d.set_offer_save(true));
    assert!(fixture.by_label("Download").is_some() && fixture.by_label("Save and Update").is_none());
}

/// While the app saves, the prompt says that, and Save and Update, where the second click of a
/// double click would land, takes no click.
#[trial]
fn a_saving_prompt_says_so_and_offers_no_second_click() {
    let (fixture, _dialogs) = prompt(true, |d| {
        d.set_offer_save(true);
        d.set_saving(true);
    });
    assert!(fixture.by_label("Saving your work…").is_some());
    assert!(fixture.by_label("Installing…").is_none());
    let button = fixture.by_label("Save and Update").expect("Save and Update is on screen");
    assert!(fixture.tree().is_disabled_key(button.node));
}

/// The second click of a double click lands where Save and Update was: it must not dismiss or
/// ask again.
#[trial]
fn a_second_click_during_the_save_leaves_the_prompt_open() {
    let (mut fixture, dialogs) = prompt(true, |d| d.set_offer_save(true));
    let button = fixture.by_label("Save and Update").expect("Save and Update is on screen");
    assert!(prompt_dialog(&dialogs, |d| {
        d.set_saving(true);
        true
    }));
    fixture.idle(3);
    fixture.click(&button);
    fixture.idle(3);
    assert!(!prompt_dialog(&dialogs, UpdatePromptDialog::take_update_request), "no second request");
    assert!(dialogs.borrow_mut().take::<UpdatePromptDialog>().is_none(), "the prompt stays open");
    assert!(dialogs.borrow().is_open::<UpdatePromptDialog>());
}

/// A requested check yields before drawing Idle; a dismissed release cannot withdraw a later check.
#[trial]
fn a_check_hands_off_to_one_release_prompt_without_showing_idle() {
    let u = Rc::new(RefCell::new(updater(Ok(Some(newer())))));
    u.borrow_mut().check_now();
    let mut check = UpdateCheckDialog::new("0.1.0");
    check.set_status(u.borrow().status().clone());
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    dialogs.borrow_mut().open(check);
    let shown = Rc::clone(&dialogs);
    let rerun = Rc::new(Cell::new(false));
    let repeat = Rc::clone(&rerun);
    let driven = Rc::clone(&u);
    let mut fixture = Fixture::new(move |ui| {
        let mut updater = driven.borrow_mut();
        let mut dialogs = shown.borrow_mut();
        updater.run(&mut dialogs, true);
        if let Some(check) = dialogs.get_mut::<UpdateCheckDialog>() {
            check.set_status(updater.status().clone());
        }
        dialogs.run(ui);
        if repeat.replace(false) {
            ui.ctx().request_discard("repeat the update handoff in the same frame");
        }
    });
    fixture.host(Arc::new(photocraft().build()));
    fixture.settle();
    let words = UpdateWords::default();
    assert!(fixture.by_label(words.checking.as_str()).is_some());

    u.borrow_mut().settle_for_tests(fixture.ctx());
    rerun.set(true);
    fixture.idle(1);
    assert!(!dialogs.borrow().is_open::<UpdateCheckDialog>());
    assert!(matches!(dialogs.borrow_mut().take::<UpdateCheckDialog>(), Some(DialogResult::Cancel)));
    assert!(!fixture.texts().iter().any(|text| text.text == words.not_checked.as_str()));
    fixture.idle(3);
    assert!(dialogs.borrow().is_open::<UpdatePromptDialog>());
    for _ in 0..2 {
        fixture.idle(1);
        assert_eq!(dialogs.borrow().stack().ids().count(), 1, "the handoff leaves only the release prompt");
    }

    rerun.set(true);
    click(&mut fixture, words.later.as_str());
    fixture.idle(3);
    assert!(!dialogs.borrow().is_open::<UpdatePromptDialog>());
    assert!(u.borrow().available().is_some(), "dismissing retains the known release");
    let mut check = UpdateCheckDialog::new("0.1.0");
    check.set_status(u.borrow().status().clone());
    dialogs.borrow_mut().open(check);
    fixture.idle(3);
    assert!(dialogs.borrow().is_open::<UpdateCheckDialog>(), "a known release alone starts no handoff");
    assert!(fixture.by_label(words.check_now.as_str()).is_some());
}

/// An app that presents the available release itself keeps its check dialog and its answer.
#[trial]
fn an_explicit_available_release_keeps_the_check_dialog_answerable() {
    for feed_before_run in [true, false] {
        let mut u = updater(Ok(None));
        u.offer(newer());
        u.settle_for_tests(&ctx());
        let u = Rc::new(RefCell::new(u));
        let mut host = DialogHost::new();
        host.open(UpdateCheckDialog::new("0.1.0").with_self_updating(false));
        let dialogs = Rc::new(RefCell::new(host));
        let shown = Rc::clone(&dialogs);
        let driven = Rc::clone(&u);
        let mut fixture = Fixture::new(move |ui| {
            let mut updater = driven.borrow_mut();
            let mut dialogs = shown.borrow_mut();
            if feed_before_run && let Some(check) = dialogs.get_mut::<UpdateCheckDialog>() {
                check.set_available(updater.available().cloned());
            }
            updater.run(&mut dialogs, true);
            if let Some(check) = dialogs.get_mut::<UpdateCheckDialog>() {
                check.set_status(updater.status().clone());
                if !feed_before_run {
                    check.set_available(updater.available().cloned());
                }
            }
            dialogs.run(ui);
        });
        fixture.host(Arc::new(photocraft().build()));
        fixture.settle();
        assert!(dialogs.borrow().is_open::<UpdateCheckDialog>());
        assert!(!dialogs.borrow().is_open::<UpdatePromptDialog>(), "the startup prompt waits behind the explicit check");
        click(&mut fixture, UpdateWords::default().download.as_str());
        assert!(matches!(dialogs.borrow_mut().take::<UpdateCheckDialog>(), Some(DialogResult::Ok(CheckChoice::Download))));
    }
}

/// The fills of the frame's filled rectangles that are clearly red: PdfCraft's accent and the ramp derived from it.
fn red_fills(fixture: &mut Fixture) -> usize {
    fixture
        .frame_shapes()
        .iter()
        .filter(|shape| match shape {
            egui::Shape::Rect(rect) => {
                let [r, g, b, _] = rect.fill.to_srgba_unmultiplied();
                r > 120 && u16::from(g) * 2 < u16::from(r) && u16::from(b) * 2 < u16::from(r)
            }
            _ => false,
        })
        .count()
}

/// A simulated update for an app that gives its icon and accent to the updater but not to its host (PdfCraft 0.23):
/// the prompt the updater opens shows that icon, not the name's initial, the Update chip, and the accent.
#[trial]
fn the_updaters_prompt_shows_the_apps_icon_and_accent() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([183, 2, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap_or_else(|error| panic!("the icon encodes: {error}"));
    let icon: &'static [u8] = Box::leak(png.into_boxed_slice());
    let branded: &'static craft_update::app::App =
        Box::leak(Box::new(craft_update::app::App { icon_png: Some(icon), accent: Some([0xb7, 0x02, 0x28]), ..craft_update::suite::PDFCRAFT }));
    let shown = |app: &'static craft_update::app::App| {
        let host = Host::builder(AppInfo { id: "pdfcraft", name: "PdfCraft", version: "0.23.0" }).jobs(Arc::new(craft_host::InlineJobs)).build();
        let (mut fixture, dialogs) = rig_for(DialogHost::new(), host);
        let mut u = Updater::new(app, "0.23.0").with_source(Arc::new(|| Ok(Some(newer())))).with_pins_path(no_pins());
        u.check_now();
        u.settle_for_tests(&ctx());
        u.run(&mut dialogs.borrow_mut(), true);
        fixture.idle(3);
        assert!(u.prompt_open(), "the check found a newer release");
        let initial = fixture.texts().iter().any(|t| t.text == "P");
        let chip = fixture.texts().iter().any(|t| t.text == "Update");
        (initial, chip, red_fills(&mut fixture), textured_shapes(&mut fixture))
    };
    let (initial, chip, red, pictures) = shown(branded);
    let (plain_initial, _, plain_red, plain_pictures) = shown(&craft_update::suite::PDFCRAFT);
    assert!(!initial && plain_initial, "the updater's icon takes the initial's place");
    assert!(pictures > plain_pictures, "the icon is drawn, not only the initial left out: {pictures} textured shapes against {plain_pictures}");
    assert!(chip, "the Update chip follows the name");
    assert!(red > plain_red, "the accent fills the default button and the chip: {red} red fills against {plain_red}");
}

/// A check dialog the app opens and draws before its updater's first run (an iconless host, so it shows the
/// initial) takes the updater's icon on the run after: the first pass's decoded icon is not kept.
#[trial]
fn a_check_dialog_drawn_before_the_updater_runs_takes_its_icon() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([183, 2, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap_or_else(|error| panic!("the icon encodes: {error}"));
    let icon: &'static [u8] = Box::leak(png.into_boxed_slice());
    let branded: &'static craft_update::app::App =
        Box::leak(Box::new(craft_update::app::App { icon_png: Some(icon), ..craft_update::suite::PDFCRAFT }));
    let mut dialog = UpdateCheckDialog::new("0.23.0");
    dialog.set_status(Status::UpToDate);
    let mut dialogs = DialogHost::new();
    dialogs.open(dialog);
    let host = Host::builder(AppInfo { id: "pdfcraft", name: "PdfCraft", version: "0.23.0" }).jobs(Arc::new(craft_host::InlineJobs)).build();
    let (mut fixture, dialogs) = rig_for(dialogs, host);
    assert!(fixture.texts().iter().any(|t| t.text == "P"), "before the updater runs: the initial");
    let mut u = Updater::new(branded, "0.23.0").with_pins_path(no_pins());
    u.run(&mut dialogs.borrow_mut(), true);
    fixture.idle(3);
    assert!(!fixture.texts().iter().any(|t| t.text == "P"), "after it runs: the updater's icon");
}

/// Compare the live button targets, including platform-specific button order.
#[trial]
fn both_update_dialogs_follow_the_hosts_button_spacing() {
    use craft_update::stack_dialogs::UpdateDialogSpacing;

    for offer in [false, true] {
        let mut host = DialogHost::new();
        let (title, first, second) = if offer {
            host.open(UpdatePromptDialog::new(newer(), "0.1.0", false));
            ("Update available", "Download", "Later")
        } else {
            let mut check = UpdateCheckDialog::new("0.1.0");
            check.set_status(Status::UpToDate);
            host.open(check);
            ("Check for Updates", "OK", "Check Again")
        };
        let (mut fixture, _) = rig(host);
        let distances = |f: &Fixture| {
            let rect = |label: &str| f.by_label(label).unwrap_or_else(|| panic!("missing {label}")).rect;
            let (dialog, a, b) = (rect(title), rect(first), rect(second));
            let row = a.union(b);
            (dialog.right() - row.right(), dialog.bottom() - row.bottom(), row.width() - a.width() - b.width())
        };
        let (right, bottom, gap) = distances(&fixture);
        fixture.root_value(UpdateDialogSpacing::Inset).settle();
        let (inset_right, inset_bottom, spaced) = distances(&fixture);
        assert!(inset_right > right && inset_bottom > bottom && spaced > gap, "{title} should gain space around and between actions");
    }
}

/// The prompt's version line and the size of the app's mark for an app with an icon under the root value `look`.
fn prompt_head(look: craft_update::stack_dialogs::UpdateHeadLook) -> (Vec<String>, f32) {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([240, 122, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap_or_else(|error| panic!("the icon encodes: {error}"));
    let icon: &'static [u8] = Box::leak(png.into_boxed_slice());
    let mut dialogs = DialogHost::new();
    dialogs.open(UpdatePromptDialog::new(newer(), "0.1.0", true));
    let dialogs: Dialogs = Rc::new(RefCell::new(dialogs));
    let shown = dialogs.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.host(Arc::new(photocraft().app_icon(craft_host::AppIconSource::new(icon)).build()));
    fixture.root_value(look);
    fixture.settle();
    let lines = fixture.texts().iter().filter(|t| t.text.starts_with("v0.1.0")).map(|t| t.text.clone()).collect();
    let mark = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds().width()),
            _ => None,
        })
        .fold(0.0, f32::max);
    (lines, mark)
}

/// By default the prompt's head shows the app's mark as an inline icon and its version line as "v0.1.0 - 9.0.0"; under
/// `UpdateHeadLook::Thumbnail` (FilmCraft's) the mark is a larger thumbnail and the line reads "v0.1.0 to 9.0.0".
#[trial]
fn the_update_head_keeps_its_icon_and_dash_unless_the_app_asks_for_the_thumbnail_look() {
    use craft_update::stack_dialogs::UpdateHeadLook;
    let (icon_lines, icon) = prompt_head(UpdateHeadLook::Icon);
    let (thumb_lines, thumb) = prompt_head(UpdateHeadLook::Thumbnail);
    assert!(icon_lines.iter().any(|line| line.contains(" - ")), "the default line has the dash: {icon_lines:?}");
    assert!(thumb_lines.iter().any(|line| line.contains(" to ")), "the thumbnail look's line reads to: {thumb_lines:?}");
    assert!(icon > 0.0 && thumb > icon + 1.0, "the thumbnail is larger than the icon: {thumb} against {icon}");
}

fn nix_distribution() -> Distribution {
    Distribution::new("Nix", "Update your Nix sources and rebuild to get the new version.")
}

fn newer_with_notes() -> Release {
    Release { html_url: "https://github.com/storytold/photocraft/releases/tag/v9.0.0".into(), ..newer() }
}

/// A copy a package manager updates: the prompt shows the release notes and the hint, and no
/// button that downloads or installs, whatever the copy could do itself or the app could save.
/// Both Enter and Esc close it as Later.
#[trial]
fn a_package_managed_prompt_shows_the_hint_and_offers_nothing_to_install() {
    let nix = nix_distribution();
    for (self_updating, offer_save) in [(false, false), (true, false), (true, true)] {
        let mut dialog = UpdatePromptDialog::new(newer_with_notes(), "0.1.0", self_updating);
        dialog.set_offer_save(offer_save);
        dialog.set_distribution(Some(nix.clone()));
        let mut dialogs = DialogHost::new();
        dialogs.open(dialog);
        let (fixture, _dialogs) = rig(dialogs);
        let texts: String = fixture.texts().iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("\n");
        for expected in [
            "v0.1.0 - 9.0.0",
            "PhotoCraft 9.0.0 is available. PhotoCraft was installed with Nix, so it can't update itself.",
            nix.hint.as_str(),
            "What's New",
            "Later",
        ] {
            assert!(texts.contains(expected), "missing {expected:?} in {texts:?}");
        }
        for absent in ["Download", "Update and Restart", "Save and Update", "Restart to Update", "latest features"] {
            assert!(!texts.contains(absent), "unexpected {absent:?} in {texts:?}");
        }
        let tree = fixture.tree();
        let read = tree
            .with_role(Role::LABEL)
            .into_iter()
            .any(|key| tree.name_of(key) == Some(nix.hint.as_str()) && tree.value_of(key) == Some(nix.hint.as_str()));
        assert!(read, "the hint is a label in the accessibility tree with its full text as value");
    }

    // Both dialogs read `UpdateWords::package_managed` while leaving the manager and hint verbatim.
    let mut prompt = UpdatePromptDialog::new(newer_with_notes(), "0.1.0", false);
    prompt.set_distribution(Some(nix.clone()));
    let mut dialogs = DialogHost::new();
    dialogs.open(prompt);
    let dialogs: Dialogs = Rc::new(RefCell::new(dialogs));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| {
        let rows = craft_ui::runtime::env::WordRows::new().row(
            craft_ui::runtime::env::Word::keyed(
                "updateDialog.packageManaged",
                "{app} {version} is available. {app} was installed with {manager}, so it can't update itself.",
            ),
            "TR[{app}|{version}|{manager}]",
        );
        craft_ui::runtime::env::with_env(
            ui,
            |env| env.words = Some(craft_ui::runtime::env::WordsOverride::Overlay(rows)),
            |ui| shown.borrow_mut().run(ui),
        );
    });
    fixture.host(Arc::new(photocraft().build()));
    fixture.settle();
    let texts: String = fixture.texts().iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("\n");
    assert!(texts.contains("TR[PhotoCraft|9.0.0|Nix]"), "the prompt sentence uses UpdateWords: {texts:?}");
    assert!(texts.contains(nix.hint.as_str()), "the prompt hint is drawn verbatim: {texts:?}");

    for key in [egui::Key::Enter, egui::Key::Escape] {
        let mut dialog = UpdatePromptDialog::new(newer_with_notes(), "0.1.0", true);
        dialog.set_distribution(Some(nix.clone()));
        let mut dialogs = DialogHost::new();
        dialogs.open(dialog);
        let (mut fixture, dialogs) = rig(dialogs);
        fixture.key(key, egui::Modifiers::NONE);
        fixture.idle(3);
        assert!(matches!(dialogs.borrow_mut().take::<UpdatePromptDialog>(), Some(DialogResult::Ok(UpdateChoice::Later))), "{key:?}");
    }
}

/// An explicit available release in `UpdateCheckDialog` on a package-managed copy shows the
/// translated sentence, the verbatim hint and Release Notes, with OK and Check Again instead of
/// Update and Restart or Download; `Updater::run` feeds its distribution to an open check dialog.
#[trial]
fn a_package_managed_check_dialog_shows_the_hint_and_translates_only_its_sentence() {
    let nix = nix_distribution();
    let words = UpdateWords { package_managed: craft_ui::runtime::env::WordTemplate::new("TR[{app}|{version}|{manager}]"), ..UpdateWords::default() };
    let mut check = UpdateCheckDialog::new("0.1.0").with_self_updating(true).words(words);
    check.set_available(Some(newer_with_notes()));
    let mut host = DialogHost::new();
    host.open(check);
    let dialogs: Dialogs = Rc::new(RefCell::new(host));
    let u = Rc::new(RefCell::new(updater(Ok(None)).with_distribution(Some(nix.clone()))));
    let shown = Rc::clone(&dialogs);
    let driven = Rc::clone(&u);
    let mut fixture = Fixture::new(move |ui| {
        let mut dialogs = shown.borrow_mut();
        driven.borrow_mut().run(&mut dialogs, true);
        dialogs.run(ui);
    });
    fixture.host(Arc::new(photocraft().build()));
    fixture.settle();

    let texts: String = fixture.texts().iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("\n");
    assert!(texts.contains("TR[PhotoCraft|9.0.0|Nix]"), "the sentence uses UpdateWords: {texts:?}");
    assert!(texts.contains(nix.hint.as_str()), "the hint is drawn verbatim: {texts:?}");
    assert!(fixture.by_label("Release Notes").is_some());
    assert!(fixture.by_label("OK").is_some() && fixture.by_label("Check Again").is_some());
    for absent in ["Update and Restart", "Download", "Cannot auto-update", "latest features"] {
        assert!(!texts.contains(absent), "unexpected {absent:?} in {texts:?}");
    }
    let tree = fixture.tree();
    let read = tree
        .with_role(Role::LABEL)
        .into_iter()
        .any(|key| tree.name_of(key) == Some(nix.hint.as_str()) && tree.value_of(key) == Some(nix.hint.as_str()));
    assert!(read, "the hint is a label in the accessibility tree with its full text as value");
}

/// A multi-line hint draws whole (not elided to a single line), and a hint taller than a small
/// viewport scrolls inside the dialog body so Later stays on screen and a screen reader still has
/// the whole hint.
#[trial]
fn a_long_package_managed_hint_keeps_later_on_screen_and_whole_in_access_tree() {
    let mid_hint = format!("{} Final rebuild step.", "Run the package manager's update command, then rebuild the system. ".repeat(5));
    let mut mid = UpdatePromptDialog::new(newer_with_notes(), "0.1.0", false);
    mid.set_distribution(Some(Distribution::new("Nix", mid_hint.clone())));
    let mut mid_dialogs = DialogHost::new();
    mid_dialogs.open(mid);
    let (mid_fixture, _mid_dialogs) = rig(mid_dialogs);
    let painted_hint = mid_fixture.texts().iter().find(|t| t.text == mid_hint);
    assert!(painted_hint.is_some(), "a multi-line hint is painted whole without elision");

    let hint = "Run the package manager's update command, then rebuild the system. ".repeat(20);
    let hint = hint.trim().to_owned();
    let mut dialog = UpdatePromptDialog::new(newer_with_notes(), "0.1.0", false);
    dialog.set_distribution(Some(Distribution::new("Nix", hint.clone())));
    let mut dialogs = DialogHost::new();
    dialogs.open(dialog);
    let dialogs: Dialogs = Rc::new(RefCell::new(dialogs));
    let shown = Rc::clone(&dialogs);
    let room = egui::vec2(480.0, 260.0);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(room);
    fixture.host(Arc::new(photocraft().build()));
    fixture.settle();

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, room);
    let later = fixture.by_label("Later").expect("Later is in the tree");
    let later_rect = fixture.tree().bounds_of(later.node).expect("Later has bounds");
    assert!(screen.contains_rect(later_rect), "Later at {later_rect:?} is off screen {screen:?}");
    let tree = fixture.tree();
    let read =
        tree.with_role(Role::LABEL).into_iter().any(|key| tree.name_of(key) == Some(hint.as_str()) && tree.value_of(key) == Some(hint.as_str()));
    assert!(read, "the whole hint is a label in the accessibility tree");
}
