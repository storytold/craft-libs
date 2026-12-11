//! The Icons panel with its host: New pack, an SVG picked or dropped onto the picked icon replaces it in the pack
//! draft and a broken one is refused with its reason at the icon, and the grid's search finds the replaced icons.

use crate::fixtures::{DiskFiles, THEME, library_session, stamped};
use craft_host::{AppInfo, Host, Picked};
use craft_theme::icon_pack::PackEdit;
use craft_theme::{Appearance, Contrast, Mode, Size, TextSize, ThemeId};
use craft_theme_editor::{IconsAction, IconsHost, Selection, SessionEdit, SessionKey, ThemePanel, ThemePanels, ThemeSession, ThemeWorkspace};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const GOOD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="16"/></svg>"#;
const BROKEN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect"#;

/// The Icons panel over an editable library session, with its host on a file service whose picks answer from a queue.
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
        let files = Arc::new(DiskFiles::default());
        let (shown, id, service) = (Rc::clone(&workspace), theme.clone(), Arc::clone(&files));
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        let mut host = IconsHost::new();
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance);
            ui.columns(2, |columns| {
                panels.show(&mut columns[0], ThemePanel::Icons);
                panels.show(&mut columns[1], ThemePanel::Inspector);
            });
            let out = panels.into_output();
            workspace.apply(&id, out.edits);
            let key = SessionKey::Theme(id.clone());
            for action in out.icons {
                host.run(action, &*service, &mut workspace, &key);
            }
            host.poll(&*service, &mut workspace);
        });
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build()));
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        Panel { fixture, workspace, theme, files }
    }

    /// The pack draft's drawing of `name`.
    fn drawing(&self, name: &str) -> Option<Arc<str>> {
        let workspace = self.workspace.borrow();
        let pack = workspace.sessions.get(&self.theme).and_then(|session| (**session.pack()).clone());
        pack.and_then(|pack| pack.icons.get(name).cloned())
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        self.fixture.click(&target).settle();
    }

    /// Whether a painted text contains `words`.
    fn says(&self, words: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.contains(words))
    }

    /// Makes a pack for the theme and picks `name` in the grid, as setup.
    fn with_pack_and_pick(&mut self, name: &str) {
        let mut workspace = self.workspace.borrow_mut();
        let key = SessionKey::Theme(self.theme.clone());
        workspace.apply(key, vec![SessionEdit::new_pack("New pack")]);
        workspace.selection.edit(|selection| selection.select(Selection::Icon(name.to_owned())));
        drop(workspace);
        self.fixture.settle();
    }
}

/// New pack on a theme drawing a built-in set makes the pack the theme names; an SVG picked for the picked icon then
/// draws it, and a broken one leaves the drawing and shows why at the icon.
#[trial]
fn new_pack_then_a_picked_svg_replaces_the_icon_and_a_broken_one_is_refused_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (good, broken) = (dir.path().join("square.svg"), dir.path().join("broken.svg"));
    std::fs::write(&good, GOOD).unwrap();
    std::fs::write(&broken, BROKEN).unwrap();
    let mut panel = Panel::new();
    assert!(panel.fixture.by_label("Replace…").is_none(), "nothing is picked yet");

    panel.click("New pack");
    {
        let workspace = panel.workspace.borrow();
        let session = workspace.sessions.get(&panel.theme).unwrap();
        let pack = (**session.pack()).clone().expect("the session holds the new pack");
        assert_eq!(session.draft().icon_pack.as_ref(), Some(&pack.id), "the theme names the new pack");
    }
    assert!(panel.fixture.by_label("New pack").is_none(), "a theme with a pack offers no other");

    let search = panel.fixture.by_label("Search icons").expect("the grid's search field");
    panel.fixture.click(&search).type_text("close").settle();
    panel.click("close");
    panel.files.queue(Picked::Paths(vec![good]));
    panel.click("Replace…");
    assert_eq!(panel.drawing("close").as_deref(), Some(GOOD), "the picked drawing replaces the icon");
    assert_eq!(panel.files.requests().len(), 1, "Replace… asked for one file");

    panel.files.queue(Picked::Paths(vec![broken]));
    panel.click("Replace…");
    assert_eq!(panel.drawing("close").as_deref(), Some(GOOD), "a broken drawing leaves the icon as it was");
    assert!(panel.says("broken.svg is not an SVG drawing"), "the reason shows at the icon");

    panel.click("Revert icon");
    assert_eq!(panel.drawing("close"), None, "Revert sets the icon back to the saved pack's");
    assert!(!panel.says("broken.svg"), "an accepted pack edit clears the reason");
}

/// An SVG dropped on the picked icon replaces it; a broken one is refused with its reason.
#[trial]
fn a_dropped_svg_replaces_the_picked_icon_and_a_broken_one_is_refused() {
    let mut panel = Panel::new();
    panel.with_pack_and_pick("close");
    let slot = panel.fixture.by_label("fallback").expect("the picked icon's mark, inside the drop slot").rect.center();
    for (file, bytes) in [("square.svg", GOOD), ("broken.svg", BROKEN)] {
        panel.fixture.hover_files(&[file]);
        panel.fixture.frame(vec![pointer::moved(slot)]).idle(1);
        panel.fixture.drop_with_bytes(file, bytes.as_bytes());
        panel.fixture.frame(vec![pointer::moved(slot)]).settle();
    }
    assert_eq!(panel.drawing("close").as_deref(), Some(GOOD), "the dropped drawing replaces the icon, and the broken one does not");
    assert!(panel.says("broken.svg is not an SVG drawing"), "the reason shows at the icon");
}

/// The grid's search narrows the cells by name, and "replaced" finds the icons the pack draws.
#[trial]
fn the_search_filters_the_grid_by_name_and_by_the_replaced_mark() {
    let mut panel = Panel::new();
    panel.with_pack_and_pick("close");
    {
        let mut workspace = panel.workspace.borrow_mut();
        let edit = SessionEdit::pack(PackEdit::SetIcon { name: "check".to_owned(), svg: Arc::from(GOOD) }, "Replace icon");
        workspace.apply(SessionKey::Theme(panel.theme.clone()), vec![edit]);
    }
    let search = panel.fixture.by_label("Search icons").expect("the grid's search field");
    panel.fixture.click(&search).type_text("chec").settle();
    assert!(panel.fixture.by_label("check").is_some(), "the cell named like the search shows");
    assert!(panel.fixture.by_label("copy").is_none(), "a cell the search does not match is hidden");

    panel.fixture.key(Key::Escape, Modifiers::NONE).settle();
    panel.click("Replaced");
    assert!(panel.fixture.by_label("check").is_some(), "the replaced icon shows under Replaced");
    assert!(panel.fixture.by_label("chevron_down").is_none(), "an icon the pack does not draw does not");
    panel.click("Missing");
    assert!(panel.fixture.by_label("check").is_none(), "the replaced icon is hidden under Missing");
    assert!(panel.fixture.by_label("chevron_down").is_some(), "an icon the pack does not draw shows");
}

/// A Replace… pick lands in the document it was asked for, whichever document is shown when its answer arrives.
#[trial]
fn a_replace_pick_lands_in_the_document_it_was_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("square.svg");
    std::fs::write(&good, GOOD).unwrap();
    let (_, stamp) = stamped();
    let other = craft_theme::format::parse(THEME.replace("trial-theme", "other-theme").as_bytes()).expect("the other theme parses");
    let mut workspace = ThemeWorkspace::new();
    let asked = workspace.sessions.open(library_session()).key();
    let shown = workspace.sessions.open(ThemeSession::library(other, stamp)).key();
    for key in [&asked, &shown] {
        workspace.apply(key.clone(), vec![SessionEdit::new_pack("New pack")]);
    }
    let files = DiskFiles::default();
    let mut host = IconsHost::new();
    files.queue(Picked::Paths(vec![good]));
    host.run(IconsAction::Pick("close".to_owned()), &files, &mut workspace, &asked);
    host.poll(&files, &mut workspace);
    let close = |key: &SessionKey| {
        workspace.sessions.get(key).and_then(|session| (**session.pack()).clone()).and_then(|pack| pack.icons.get("close").cloned())
    };
    assert_eq!(close(&asked).as_deref(), Some(GOOD), "the document the pick was asked for takes the drawing");
    assert_eq!(close(&shown), None, "the other document is untouched");
}

/// Clicking a cell selects the icon, and the Inspector shows its Replace… and mark.
#[trial]
fn clicking_an_icon_selects_it_and_the_inspector_shows_it() {
    let mut panel = Panel::new();
    panel.click("New pack");
    assert!(panel.fixture.by_label("Replace…").is_none(), "nothing is selected yet");
    let search = panel.fixture.by_label("Search icons").expect("the grid's search field");
    panel.fixture.click(&search).type_text("close").settle();
    panel.click("close");
    assert_eq!(panel.workspace.borrow().selection.get(), &Selection::Icon("close".to_owned()), "the click selects the icon");
    assert!(panel.fixture.by_label("Replace…").is_some(), "the Inspector shows the icon");
    assert!(panel.says("fallback"), "with its mark");
}
