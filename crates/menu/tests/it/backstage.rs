//! The File view's one navigation sequence and its page-local key claims.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::IconId;
use craft_menu::ribbon::{BackLook, BackstageCommands, BackstageEntry, BackstageEvent, BackstageView};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::runtime::commands::CommandSet as _;
use craft_ui::runtime::egui::access::NodeKey;
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::frame::discard_pass;
use craft_ui::shell::{AppShell, PageKind};
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::TextField;
use egui::{Key, Modifiers};

const HOME: u32 = 0;
const NEW: u32 = 1;
const SAVE: u32 = 2;
const DISABLED: u32 = 3;
const ABOUT: u32 = 4;

#[derive(Default)]
struct Seen {
    shown: Cell<u32>,
    focus: Cell<bool>,
    rerun: Cell<bool>,
    passes: Cell<usize>,
    back_look: Cell<BackLook>,
    events: RefCell<Vec<(usize, BackstageEvent<u32>)>>,
}

fn fixture(keyboard: bool) -> (Fixture, Rc<Seen>) {
    let seen = Rc::new(Seen::default());
    seen.focus.set(keyboard);
    let out = Rc::clone(&seen);
    let mut text = String::new();
    let fixture = Fixture::new(move |ui| {
        let focus = out.focus.get();
        out.passes.set(out.passes.get() + 1);
        AppShell::embedded(WindowKey::main())
            .page(
                true,
                BackstageCommands::SCOPE,
                |_| None,
                |ui, cx, _: &mut ()| {
                    let first = [BackstageEntry::page(HOME, "Home", IconId::new("home")), BackstageEntry::page(NEW, "New", IconId::new("file_plus"))];
                    let second = [
                        BackstageEntry::action(SAVE, "Save", IconId::new("save")),
                        BackstageEntry::page(DISABLED, "Unavailable", IconId::new("file")).enabled(false),
                    ];
                    let bottom = [BackstageEntry::page(ABOUT, "About", IconId::new("info"))];
                    let view: BackstageView<'_, u32> = BackstageView::new(out.shown.get())
                        .back_look(out.back_look.get())
                        .group(&first)
                        .group(&second)
                        .bottom(&bottom)
                        .focus_shown(focus);
                    let shown = view.show(ui, cx, |ui, _| {
                        TextField::new("Search", Bind::bound(&mut text)).show(ui);
                        Button::new("Home").show(ui);
                        Button::new("Back").show(ui);
                    });
                    if let Some(event) = shown.event {
                        if let BackstageEvent::Show(key) = &event {
                            out.shown.set(*key);
                        }
                        out.events.borrow_mut().push((ui.ctx().current_pass_index(), event));
                    }
                },
            )
            .page_kind(PageKind::BelowTitle)
            .show(ui, &mut ());
        if !craft_ui::testing::is_measuring(ui.ctx()) {
            out.focus.set(false);
        }
        if out.rerun.take() {
            discard_pass(ui.ctx(), "backstage trial");
        }
    });
    (fixture, seen)
}

fn navigation(fixture: &Fixture) -> NodeKey {
    fixture
        .tree()
        .with_role(Role::GROUP)
        .into_iter()
        .find(|key| fixture.tree().name_of(*key) == Some("File navigation"))
        .expect("one named navigation group")
}

fn inside(fixture: &Fixture, mut node: NodeKey, group: NodeKey) -> bool {
    while let Some(parent) = fixture.tree().parent_of_key(node) {
        if parent == group {
            return true;
        }
        node = parent;
    }
    false
}

fn menu(fixture: &Fixture, label: &str) -> Target {
    let group = navigation(fixture);
    let matches: Vec<_> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|target| fixture.tree().name_of(target.node) == Some(label) && inside(fixture, target.node, group))
        .collect();
    assert_eq!(matches.len(), 1, "the navigation names one {label} entry, independently of duplicate page labels");
    matches[0]
}

fn take(seen: &Seen) -> Vec<BackstageEvent<u32>> {
    std::mem::take(&mut *seen.events.borrow_mut()).into_iter().map(|(_, event)| event).collect()
}

#[trial]
fn backstage_escape_and_back_report_back() {
    let (mut fixture, seen) = fixture(false);
    fixture.room(egui::vec2(900.0, 650.0)).settle();
    assert!(fixture.focused().is_none(), "opening by pointer takes no focus");
    let group = navigation(&fixture);
    assert_eq!(fixture.tree().with_role(Role::GROUP).into_iter().filter(|key| fixture.tree().name_of(*key) == Some("File navigation")).count(), 1);
    for label in ["Back", "Home", "New", "Save", "Unavailable", "About"] {
        menu(&fixture, label);
    }
    let duplicates: Vec<_> = fixture.by_role(Role::BUTTON).into_iter().filter(|target| fixture.tree().name_of(target.node) == Some("Home")).collect();
    assert_eq!(duplicates.len(), 2, "page and navigation labels can coincide");
    assert_eq!(duplicates.iter().filter(|target| inside(&fixture, target.node, group)).count(), 1);
    let field = fixture.by_label("Search").expect("the page's field");
    assert!(!inside(&fixture, field.node, group), "page controls are outside navigation");

    fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(take(&seen), vec![BackstageEvent::Back]);
    let page_back = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Back") && !inside(&fixture, target.node, group))
        .expect("the page's independent Back-labelled button");
    fixture.click(&page_back);
    assert!(take(&seen).is_empty(), "a duplicate page label does not become a navigation command");
    let back = menu(&fixture, "Back");
    fixture.click(&back);
    assert_eq!(take(&seen), vec![BackstageEvent::Back]);

    fixture.click(&field).type_text("draft").key(Key::Escape, Modifiers::NONE);
    assert!(take(&seen).is_empty(), "a focused page editor keeps Escape");
    fixture.key(Key::Escape, Modifiers::NONE);
    assert!(take(&seen).is_empty(), "the focused field's claim also wins without a draft");
    let disabled = menu(&fixture, "Unavailable");
    fixture.click(&disabled);
    assert!(take(&seen).is_empty(), "a disabled page cannot report Show");
}

/// `BackLook::Glyph` draws Back as the glyph alone: a control narrower than the entries' rows, still named Back,
/// that reports Back when clicked.
#[trial]
fn a_glyph_back_is_narrower_than_the_entries_and_still_goes_back() {
    let (mut fixture, seen) = fixture(false);
    fixture.room(egui::vec2(900.0, 650.0)).settle();
    let labelled = menu(&fixture, "Back").rect.width();
    seen.back_look.set(BackLook::Glyph);
    fixture.idle(2);
    let back = menu(&fixture, "Back");
    assert!(back.rect.width() < labelled, "the glyph Back is narrower than the labelled one");
    assert!(back.rect.width() < menu(&fixture, "Home").rect.width(), "the glyph Back is narrower than an entry's row");
    fixture.click(&back);
    assert_eq!(take(&seen), vec![BackstageEvent::Back]);
}

#[trial]
fn backstage_arrows_show_pages_and_enter_acts() {
    let (mut fixture, seen) = fixture(true);
    fixture.room(egui::vec2(900.0, 650.0)).settle();
    assert_eq!(fixture.tree().focused_key(), menu(&fixture, "Home").node, "keyboard opening focuses the shown page");
    take(&seen);
    let before = seen.passes.get();
    seen.rerun.set(true);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    assert!(seen.passes.get() > before + 2, "the key frame includes a rerun and its release frame");
    let events = std::mem::take(&mut *seen.events.borrow_mut());
    assert_eq!(events, vec![(0, BackstageEvent::Show(NEW))], "only the input pass shows the next page");
    assert_eq!(fixture.tree().focused_key(), menu(&fixture, "New").node);

    fixture.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(fixture.tree().focused_key(), menu(&fixture, "Save").node);
    assert!(take(&seen).is_empty(), "arriving on an action does not run it");
    for key in [Key::Enter, Key::Space] {
        fixture.key(key, Modifiers::NONE);
        assert_eq!(take(&seen), vec![BackstageEvent::Act(SAVE)]);
    }
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(take(&seen), vec![BackstageEvent::Show(ABOUT)], "disabled entries are skipped across visual sections");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(take(&seen), vec![BackstageEvent::Show(HOME)], "the bottom wraps to the top");
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(take(&seen), vec![BackstageEvent::Show(ABOUT)], "Up from the top wraps to the bottom");
    fixture.settle();
    assert!(take(&seen).is_empty(), "held focus does not report another page");

    let (mut pointer, pointer_seen) = self::fixture(false);
    pointer.room(egui::vec2(900.0, 650.0)).settle();
    assert!(pointer.focused().is_none());
    pointer.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(pointer.tree().focused_key(), menu(&pointer, "Home").node, "an unfocused arrow enters at shown");
    assert_eq!(take(&pointer_seen), vec![BackstageEvent::Show(HOME)]);
    pointer.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(take(&pointer_seen), vec![BackstageEvent::Show(NEW)], "subsequent arrows navigate the roving group");
}
