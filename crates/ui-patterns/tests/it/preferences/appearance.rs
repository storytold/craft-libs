//! The shared Appearance group over the suite selection.

use craft_theme::{AppId, ModeChoice, SuiteChoice, ThemeId, ThemePair, Variants, builtins};
use craft_theme_store::testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON};
use craft_theme_store::{AppearanceDraft, Op, Scope, SelectionChange, SuiteClient, Target};
use craft_ui::contract::{Bind, Entry, Role, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::patterns::preferences::appearance::AppearanceGroup;
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

fn photocraft() -> AppId {
    AppId::parse("photocraft").unwrap()
}

fn sample() -> ThemeId {
    ThemeId::parse(SAMPLE_THEME_ID).unwrap()
}

/// The group over `view`, editing `draft`, in a page's label column, with the app's own Canvas Color row after it.
fn page(ui: &mut Ui, view: &craft_theme_store::SuiteView, draft: &RefCell<AppearanceDraft>) {
    FieldGroup::new("Interface").show(ui, |ui, _| {
        AppearanceGroup::new(view, Bind::bound(&mut draft.borrow_mut())).show(ui);
        Field::new("Canvas Color").show(ui, |ui, _| {
            Select::new("Canvas Color", Bind::given("theme"), &[Entry::new("theme", "Match theme")]).show(ui);
        });
    });
}

/// A memory suite after `setup`, and PhotoCraft's group over it on a page, editing a draft the test reads.
struct Rig {
    client: SuiteClient,
    draft: Rc<RefCell<AppearanceDraft>>,
    fixture: Fixture,
}

impl Rig {
    fn new(setup: impl FnOnce(&mut SuiteClient)) -> Rig {
        let mut client = SuiteClient::memory();
        setup(&mut client);
        client.sync();
        let view = client.app_view(&photocraft());
        let draft = Rc::new(RefCell::new(AppearanceDraft::default()));
        let held = Rc::clone(&draft);
        let mut fixture = Fixture::new(move |ui| page(ui, &view, &held));
        fixture.settle();
        Rig { client, draft, fixture }
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("the group shows {label}"));
        self.fixture.click(&target).settle();
    }

    /// Writes the draft to the suite as OK does, and returns the suite's state.
    fn commit(&mut self) -> craft_theme_store::Accepted {
        let draft = self.draft.borrow().clone();
        self.client.commit(&photocraft(), draft);
        self.client.sync();
        self.client.accepted().clone()
    }
}

/// PhotoCraft's own choice holds `change`.
fn own(change: SelectionChange) -> impl FnOnce(&mut SuiteClient) {
    move |client| client.change(Scope::App(photocraft()), change)
}

// A field written for All Apps reaches every app: PhotoCraft's own value of it is cleared.
#[trial]
fn all_apps_clears_this_apps_field() {
    let mut rig = Rig::new(own(SelectionChange::mode(ModeChoice::Light)));
    rig.click("All Apps");
    rig.click("Mode");
    rig.click("Dark");
    assert_eq!(rig.draft.borrow().target, Target::AllApps);
    let accepted = rig.commit();
    assert_eq!(accepted.suite.mode, Some(ModeChoice::Dark));
    assert_eq!(accepted.entry(&Scope::App(photocraft())), SuiteChoice::default());
}

// Use the Same as All Apps empties PhotoCraft's own choice on commit.
#[trial]
fn same_as_all_apps_empties_the_entry() {
    let mut rig = Rig::new(own(SelectionChange::mode(ModeChoice::Light).then(SelectionChange::size(craft_theme::Size::Comfortable))));
    rig.click("Use the Same as All Apps");
    assert!(rig.draft.borrow().same_as_all_apps);
    let accepted = rig.commit();
    assert_eq!(accepted.entry(&Scope::App(photocraft())), SuiteChoice::default());
}

// Remove… of an installed theme in use is disabled, and its reason names who uses it.
#[trial]
fn remove_is_disabled_and_names_the_users() {
    let mut rig = Rig::new(|client| {
        client.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: true });
        client.change(Scope::Suite, SelectionChange::themes(ThemePair::same(sample())));
        client.change(Scope::App(AppId::parse("filmcraft").unwrap()), SelectionChange::theme_light(sample()));
    });
    rig.fixture.advance(1.0);
    let at = rig.fixture.by_label("Navy and cream").expect("the installed theme's row").center();
    rig.fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
    rig.fixture.frame(vec![pointer::secondary(at, false)]);
    rig.fixture.settle();
    let remove = rig.fixture.by_label("Remove…").expect("the row menu has Remove…");
    let tree = rig.fixture.tree();
    assert!(tree.is_disabled_key(remove.node), "Remove… is disabled while the theme is in use");
    let reason = tree.description_of(remove.node).unwrap_or_default();
    assert!(reason.contains("All Apps") && reason.contains("FilmCraft"), "the reason names the users: {reason}");
}

// What you click is what you see: a dark-only theme picked while the mode is Light switches the mode to Dark.
#[trial]
fn a_dark_only_pick_in_light_mode_switches_the_mode() {
    let dark = builtins().iter().find(|theme| theme.variants == Variants::DarkOnly).expect("a dark-only built-in");
    let mut rig = Rig::new(own(SelectionChange::mode(ModeChoice::Light)));
    rig.click(&dark.name);
    let change = rig.draft.borrow().change.clone();
    assert_eq!((change.theme_dark, change.mode), (Some(dark.id.clone()), Some(ModeChoice::Dark)));
}

// The host puts an imported theme in the draft: its row is the one shown now, scrolled into view past the built-ins.
#[trial]
fn an_imported_theme_lands_in_the_draft() {
    let mut rig = Rig::new(|client| {
        client.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: true });
    });
    let list = rig.fixture.by_label("Theme").expect("the theme list").rect;
    let before = rig.fixture.by_label("Navy and cream").map(|row| row.rect);
    assert!(before.is_none_or(|row| !list.contains_rect(row)), "the installed row starts below the list's view");
    rig.draft.borrow_mut().change = SelectionChange::themes(ThemePair::same(sample()));
    rig.fixture.settle();
    let after = rig.fixture.by_label("Navy and cream").expect("the installed theme's row").rect;
    assert!(list.contains_rect(after), "the picked row is scrolled into view");
}

// The group's rows and the app's own row after them share the page's one label column: each control sits beside it
// where it fits there, else under its own label at the row's start; at the narrow widths only the theme list's least
// is too wide. No row runs into the next, and the theme list shortens its mode tags to the sun and moon icons where its names would get narrower than their least.
#[trial]
fn the_rows_share_one_label_column_and_never_overlap() {
    // Each row's caption and its control; Apply to's control starts with its first segment.
    let rows = [
        ("Apply to", "PhotoCraft"),
        ("Mode", "Mode"),
        ("Theme", "Theme"),
        ("Size", "Size"),
        ("UI Font Size", "UI Font Size"),
        ("Contrast", "Contrast"),
        ("Motion", "Motion"),
        ("Canvas Color", "Canvas Color"),
    ];
    let mut client = SuiteClient::memory();
    client.sync();
    let view = client.app_view(&photocraft());
    let draft = RefCell::new(AppearanceDraft::default());
    let mut fixture = Fixture::new(move |ui| page(ui, &view, &draft));
    // (room, the theme list under its label, short mode tags)
    for (room, stacked, short) in [(800.0, false, false), (440.0, false, false), (260.0, true, false), (220.0, true, true)] {
        fixture.room(Vec2::new(room, 2000.0)).settle();
        let texts = fixture.texts();
        let caption = |name: &str| texts.iter().find(|run| run.text.starts_with(name)).unwrap_or_else(|| panic!("{name} is painted")).rect;
        let control = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).rect;
        let placed: Vec<_> = rows.iter().map(|(label, name)| (caption(label), control(name))).collect();
        for ((label, _), (caption, control)) in rows.iter().zip(&placed) {
            match stacked && *label == "Theme" {
                true => assert!(
                    control.top() >= caption.bottom() - 0.5 && (control.left() - caption.left()).abs() < 0.5,
                    "at {room} {label}'s control shows under it, at the row's start: {caption:?} {control:?}"
                ),
                false => assert!(control.left() > caption.right(), "at {room} {label}'s control sits beside it: {caption:?} {control:?}"),
            }
        }
        let beside: Vec<f32> =
            rows.iter().zip(&placed).filter(|((label, _), _)| !stacked || *label != "Theme").map(|(_, (_, control))| control.left()).collect();
        assert!(beside.iter().all(|left| (left - beside[0]).abs() < 0.5), "at {room} the controls beside the column share one edge: {beside:?}");
        // Import Theme… and its hint come between the list and Size.
        let import = control("Import Theme…");
        let order = [placed[1].1, placed[2].1, import, placed[3].1, placed[4].1, placed[5].1, placed[6].1, placed[7].1];
        for pair in order.windows(2) {
            assert!(pair[1].top() >= pair[0].bottom() - 0.5, "at {room} no row runs into the next: {:?} {:?}", pair[0], pair[1]);
        }
        let hint = texts.iter().find(|run| run.text.starts_with("You can also drop")).expect("the drop hint").rect;
        assert!(placed[3].0.top().min(placed[3].1.top()) >= hint.bottom() - 0.5, "at {room} Size starts under the drop hint: {hint:?}");
        let painted = |tag: &str| texts.iter().any(|run| run.text == tag);
        let icons = |tag: &str| fixture.by_role(Role::IMAGE).iter().any(|icon| fixture.tree().name_of(icon.node) == Some(tag));
        for tag in ["Light", "Dark"] {
            assert_eq!(
                (painted(tag), icons(tag)),
                (!short, short),
                "at {room} the in-use row shows {tag} as {}",
                if short { "an icon" } else { "text" }
            );
        }
    }
}

// With nothing installed the list ends with the Installed heading and "None installed.", which takes no click.
#[trial]
fn none_installed_shows_inside_the_list() {
    let mut rig = Rig::new(|_| {});
    let list = rig.fixture.by_label("Theme").expect("the theme list").rect;
    for _ in 0..10 {
        rig.fixture.frame(vec![pointer::moved(list.center()), pointer::wheel(-120.0)]);
    }
    rig.fixture.settle();
    let heading = rig.fixture.by_label("Installed").expect("the Installed heading").rect;
    let note = rig.fixture.by_label("None installed.").expect("the empty note").rect;
    assert!(list.contains_rect(note) && note.top() >= heading.bottom() - 0.5, "the note is in the list under its heading");
    let before = rig.draft.borrow().clone();
    rig.click("None installed.");
    assert_eq!(*rig.draft.borrow(), before, "the note picks nothing");
}

// An app that shows UI Font Size in a group of its own leaves the group's row out; the rows around it stay.
#[trial]
fn text_size_off_leaves_the_ui_font_size_row_out() {
    let mut client = SuiteClient::memory();
    client.sync();
    let view = client.app_view(&photocraft());
    for shown in [true, false] {
        let view = view.clone();
        let draft = RefCell::new(AppearanceDraft::default());
        let mut fixture = Fixture::new(move |ui| {
            FieldGroup::new("Interface").show(ui, |ui, _| {
                AppearanceGroup::new(&view, Bind::bound(&mut draft.borrow_mut())).text_size(shown).show(ui);
            });
        });
        fixture.settle();
        assert_eq!(fixture.by_label("UI Font Size").is_some(), shown, "UI Font Size is shown: {shown}");
        for row in ["Size", "Contrast"] {
            assert!(fixture.by_label(row).is_some(), "{row} stays");
        }
    }
}

// An app explains and drives the group's rows by keys under the prefix it gives; without one the group has no keys.
#[trial]
fn the_groups_rows_answer_to_its_keys() {
    let mut client = SuiteClient::memory();
    own(SelectionChange::mode(ModeChoice::Light))(&mut client);
    client.sync();
    let view = client.app_view(&photocraft());
    let shown = |keys: Option<&'static str>| {
        let (view, mut draft) = (view.clone(), AppearanceDraft::default());
        let mut fixture = Fixture::new(move |ui| {
            let group = AppearanceGroup::new(&view, Bind::bound(&mut draft));
            let group = match keys {
                Some(keys) => group.keys(keys),
                None => group,
            };
            group.show(ui);
        });
        fixture.settle();
        fixture
    };
    let parts = ["applyTo", "sameAsAll", "mode", "theme", "import", "size", "textSize", "contrast", "motion"];
    let keyed = shown(Some("look"));
    let tree = keyed.tree();
    // Each key names a control of its own, and they follow one another down the page as the rows do.
    let tops: Vec<f32> = parts
        .iter()
        .map(|part| {
            let key = format!("look.{part}");
            let node = tree.keys().into_iter().find(|node| tree.key_of(*node) == Some(key.as_str()));
            node.and_then(|node| keyed.target(node)).unwrap_or_else(|| panic!("{key} is shown")).rect.top()
        })
        .collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the keys are in row order: {tops:?}");
    let plain = shown(None);
    let tree = plain.tree();
    let given: Vec<&str> = tree.keys().into_iter().filter_map(|node| tree.key_of(node)).filter(|key| key.starts_with("look.")).collect();
    assert!(given.is_empty(), "no prefix, no keys: {given:?}");
}
