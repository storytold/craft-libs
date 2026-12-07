//! The App icons panel with its host: New app-icon set, a PNG or SVG picked or dropped for the picked app edits the set
//! draft and undo takes it back, and a file the set or the apps refuse is refused with its reason at the app.

use crate::fixtures::{DiskFiles, library_session};
use craft_behavior::edit_history::Step;
use craft_host::{AppInfo, Host, Picked};
use craft_theme::app_icons::Drawing;
use craft_theme::{AppId, Appearance, Contrast, Mode, Size, TextSize, ThemeId};
use craft_theme_editor::{AppIconsHost, SessionKey, SuiteApp, ThemePanel, ThemePanels, ThemeWorkspace};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="4" y="4" width="24" height="24"/></svg>"#;
const WIDE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 32"><rect width="64" height="32"/></svg>"#;

/// The start of a PNG of `side` x `side` px: its signature and header, all the checks read.
fn png(side: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 13];
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&side.to_be_bytes());
    bytes.extend_from_slice(&side.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

/// The App icons panel over an editable library session, with its host on a file service whose picks answer from a
/// queue, and one app listed.
struct Panel {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
    files: Arc<DiskFiles>,
}

impl Panel {
    fn new() -> Panel {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(library_session()).id().clone();
        *workspace.borrow_mut().apps = vec![SuiteApp::new(AppId::parse("pdfcraft").unwrap(), "PdfCraft", None)];
        let files = Arc::new(DiskFiles::default());
        let (shown, id, service) = (Rc::clone(&workspace), theme.clone(), Arc::clone(&files));
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        let mut host = AppIconsHost::new();
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance);
            ui.columns(2, |columns| {
                panels.show(&mut columns[0], ThemePanel::AppIcons);
                panels.show(&mut columns[1], ThemePanel::Inspector);
            });
            let out = panels.into_output();
            workspace.apply(&id, out.edits);
            let key = SessionKey::Theme(id.clone());
            for action in out.app_icons {
                host.run(action, &*service, &mut workspace, &key);
            }
            host.poll(&*service, &mut workspace);
        });
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build()));
        fixture.room(Vec2::new(1000.0, 700.0)).settle();
        Panel { fixture, workspace, theme, files }
    }

    /// The set draft's master of `app`.
    fn master(&self, app: &str) -> Option<Drawing> {
        let workspace = self.workspace.borrow();
        let set = workspace.sessions.get(&self.theme).and_then(|session| (**session.app_icons()).clone());
        set.and_then(|set| set.apps.get(&AppId::parse(app).unwrap()).map(|icon| icon.master.clone()))
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        self.fixture.click(&target).settle();
    }

    fn says(&self, words: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.contains(words))
    }

    /// Writes `bytes` as the file `name` of `dir` and queues it as the next pick's answer.
    fn answer(&self, dir: &std::path::Path, name: &str, bytes: &[u8]) {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        self.files.queue(Picked::Paths(vec![path]));
    }
}

/// New app-icon set makes the set the theme names; a PNG picked for the picked app is its master in the set draft and
/// undo takes it back, and a 1023 px PNG is refused with the set's reason at the app.
#[trial]
fn a_picked_png_replaces_the_master_and_a_too_small_one_is_refused_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = Panel::new();
    assert!(panel.fixture.by_label("Replace…").is_none(), "nothing is picked yet");

    panel.click("New set");
    {
        let workspace = panel.workspace.borrow();
        let session = workspace.sessions.get(&panel.theme).unwrap();
        let set = (**session.app_icons()).clone().expect("the session holds the new set");
        assert_eq!(session.draft().app_icons.as_ref(), Some(&set.id), "the theme names the new set");
    }
    panel.click("PdfCraft");
    panel.answer(dir.path(), "icon.png", &png(1024));
    panel.click("Replace…");
    assert!(matches!(panel.master("pdfcraft"), Some(Drawing::Png(_))), "the picked PNG is the master in the set draft");
    assert!(panel.fixture.by_label("PdfCraft replaced").is_some(), "the app's cell is named replaced and shows the replaced icon");

    panel.answer(dir.path(), "small.png", &png(1023));
    panel.click("Replace…");
    assert!(matches!(panel.master("pdfcraft"), Some(Drawing::Png(png)) if png.width() == 1024), "a 1023 px PNG leaves the master as it was");
    assert!(panel.says("1024 to 4096"), "the set's reason shows at the app");

    let mut workspace = panel.workspace.borrow_mut();
    let session = workspace.sessions.get_mut(&panel.theme).unwrap();
    assert!(session.step(Step::Undo), "the replace was one undo step");
    drop(workspace);
    panel.fixture.settle();
    assert!(panel.master("pdfcraft").is_none(), "undo takes the master back");
}

/// An SVG dropped on the 16 px slot of an app with a master is its small drawing; a non-square SVG is refused with the
/// apps' reason.
#[trial]
fn a_dropped_svg_becomes_a_small_drawing_and_a_non_square_one_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = Panel::new();
    panel.click("New set");
    panel.click("PdfCraft");
    panel.answer(dir.path(), "icon.svg", SQUARE.as_bytes());
    panel.click("Replace…");
    assert!(matches!(panel.master("pdfcraft"), Some(Drawing::Svg(_))));

    panel.click("16 generated");
    let slot = panel.fixture.by_label("Replace 16 px…").expect("the 16 px slot").rect.center();
    for (file, bytes) in [("square.svg", SQUARE), ("wide.svg", WIDE)] {
        panel.fixture.hover_files(&[file]);
        panel.fixture.frame(vec![pointer::moved(slot)]).idle(1);
        panel.fixture.drop_with_bytes(file, bytes.as_bytes());
        panel.fixture.frame(vec![pointer::moved(slot)]).settle();
    }
    assert!(panel.fixture.by_label("16 replaced").is_some(), "the square SVG is the 16 px drawing");
    assert!(panel.says("wide.svg cannot be an app icon"), "the reason shows at the app");
}

/// ↺ on a replaced master removes it again, as one step.
#[trial]
fn revert_takes_a_replaced_master_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = Panel::new();
    panel.click("New set");
    panel.click("PdfCraft");
    panel.answer(dir.path(), "icon.png", &png(1024));
    panel.click("Replace…");
    assert!(panel.master("pdfcraft").is_some(), "the master is replaced");
    panel.click("Revert app icon");
    assert!(panel.master("pdfcraft").is_none(), "↺ removes it");
}
