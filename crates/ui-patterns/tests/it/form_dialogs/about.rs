//! About's Contributors tab (the grab bag of name links and the Table view and its order), the hosted dialog's `tab`
//! field and the app's own tabs.

use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, StackDialog as _};
use craft_ui::patterns::form_dialogs::{
    AboutAppTab, AboutColumn, AboutDialog, AboutFact, AboutFeatured, AboutImage, AboutInfo, AboutLayout, AboutLicense, AboutLink, AboutTab,
    AboutWords, Contributor, Credits, HostedAbout, ModelCredit,
};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, access, trial};
use egui::{Event, Key, Modifiers, Vec2};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

/// WordCraft #5070's About case already follows the framework's focused-control ownership.
#[trial]
fn hosted_about_enter_on_a_focused_checkbox_answers_the_footer_default() {
    use craft_ui::choice::Checkbox;
    use craft_ui::contract::{Props as _, Show as _};
    use egui::{Key, Modifiers};

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    let mut checked = false;
    let tab = AboutAppTab::new("details", "Details", move |ui| {
        Checkbox::new(Bind::bound(&mut checked)).label("Keep details visible").show(ui);
    });
    let id = host.borrow_mut().open(HostedAbout::new(INFO.clone(), CREDITS.clone()).layout(AboutLayout::Listed).app_tab(tab).tab(AboutTab::App(0)));
    fixture.idle(30);
    let checkbox = fixture.by_role(Role::CHECK_BOX).first().copied().expect("the app tab's checkbox");
    assert_eq!(access::name(fixture.tree(), checkbox.node), Some("Keep details visible"));
    for _ in 0..8 {
        if access::focused_key(fixture.tree()) == checkbox.node {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(4);
    }
    assert_eq!(access::focused_key(fixture.tree()), checkbox.node);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(host.borrow().get_by_id::<HostedAbout>(id).is_none(), "Enter on the checkbox answers the footer default and closes About");
}

static INFO: LazyLock<AboutInfo> = LazyLock::new(|| AboutInfo::new("PhotoCraft", "An image editor.", "1.0"));
static CREDITS: LazyLock<Credits> = LazyLock::new(|| {
    Credits::new(
        vec![
            Contributor::new("alice").profile("https://github.com/alice").counts(1, 12),
            Contributor::new("bob").profile("https://github.com/bob").counts(3, 40),
        ],
        Vec::new(),
        52,
    )
});

#[trial]
fn icon_links_leave_room_for_their_visible_labels() {
    let info = AboutInfo::new("App", "An app", "1").links([
        AboutLink::new("A much longer community link", "https://example.org").icon(craft_behavior::IconId::new("globe")),
        AboutLink::new("Go", "https://example.org").icon(craft_behavior::IconId::new("globe")),
    ]);
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&info, &CREDITS).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let long = fixture.by_label("A much longer community link").expect("long link").rect;
    let short = fixture.by_label("Go").expect("short link").rect;
    assert!(long.width() > short.width(), "the icon link must show its label");
}

/// Every tab of the dialog shows a hint under the pointer, an app tab its own: no tab of an app's About is left without
/// one (LoopCraft's every-control-has-a-hint check).
#[trial]
fn every_tab_shows_a_hint_under_the_pointer() {
    let seen: Rc<RefCell<Option<Arc<str>>>> = Rc::new(RefCell::new(None));
    let read = Rc::clone(&seen);
    let mut extra = [AboutAppTab::new("languageData", "Languages", |_: &mut egui::Ui| {}).hint("Show the languages")];
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&INFO, &CREDITS).app_tabs(&mut extra).show(ui);
        *read.borrow_mut() = craft_ui::contract::tooltip::hovered_hint(ui.ctx());
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    for title in ["About", "Contributors", "Models", "Languages"] {
        let at = fixture.by_label(title).unwrap_or_else(|| panic!("the {title} tab")).center();
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).idle(1);
        assert!(seen.borrow().as_deref().is_some_and(|hint| !hint.is_empty()), "the {title} tab shows a hint");
    }
    assert_eq!(seen.borrow().as_deref(), Some("Show the languages"), "an app tab shows its own hint");
}

/// Each built-in tab is keyed `about.tab.<name>` by its name in the hosted dialog's `tab` field, so a script opens a
/// tab by its key; the key names the tab with that title.
#[trial]
fn each_built_in_tab_is_keyed_by_its_name_and_opens_by_its_key() {
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&INFO, &CREDITS).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    for (key, title) in [("about.tab.about", "About"), ("about.tab.contributors", "Contributors"), ("about.tab.models", "Models")] {
        let found = fixture.tree().find_key(key);
        assert_eq!(found.len(), 1, "{key} names one node");
        let tab = fixture.by_label(title).unwrap_or_else(|| panic!("the {title} tab"));
        assert_eq!(found[0], tab.node, "{key} names the {title} tab");
    }
    assert!(fixture.by_label("@bob").is_none(), "the dialog opens on About");
    let contributors = fixture.by_label("Contributors").expect("the Contributors tab");
    fixture.click(&contributors).idle(6);
    assert!(fixture.by_label("@bob").is_some(), "the Contributors tab shows its grab bag");
}

#[trial]
fn a_click_on_a_name_in_the_grab_bag_reports_its_profile() {
    let links = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&links);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&INFO, &CREDITS).tab(Bind::given(AboutTab::Contributors)).show(ui);
        seen.borrow_mut().extend(shown.link);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(fixture.by_role(Role::TABLE).is_empty(), "the tab opens on the grab bag");
    let bob = fixture.by_label("@bob").expect("the grab bag lists bob");
    fixture.click(&bob).idle(4);
    assert_eq!(links.borrow().as_slice(), ["https://github.com/bob".to_owned()], "one click reports bob's profile");
    assert!(fixture.opened().is_empty(), "the dialog opens nothing itself: the app opens the link");
    let table = fixture.by_label("Table").expect("the View control offers Table");
    fixture.click(&table).idle(10);
    assert!(!fixture.by_role(Role::TABLE).is_empty(), "Table shows the contributors as a table");
}

// The listed layout stands the name, version, blurb, links and built-with line in one column from the start edge,
// the links in the community-then-links order, one to a line; a link click reports its URL and the button is Close.
#[trial]
fn the_listed_about_tab_stands_one_item_to_a_line_and_closes_with_close() {
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0")
        .community(AboutLink::new("Chat", "https://chat.example"))
        .links([AboutLink::new("Website", "https://example.org"), AboutLink::new("Source", "https://example.org/source")])
        .built_with("MIT");
    let links = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&links);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Listed).show(ui);
        seen.borrow_mut().extend(shown.link);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(fixture.by_label("OK").is_none(), "no OK button");
    assert!(fixture.by_label("Close").is_some(), "Close closes the listed dialog");
    let [chat, website, source] = ["Chat", "Website", "Source"].map(|name| fixture.by_label(name).expect("every link shows").rect);
    let painted = |text: &str| fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect).expect("the text shows");
    let (name, version) = (painted("PhotoCraft"), painted("Version 1.0"));
    assert!(name.bottom() <= version.top() && version.bottom() <= painted("An image editor.").top(), "name, version, blurb in order");
    assert!(chat.bottom() <= website.top() && website.bottom() <= source.top(), "one link to a line, community first");
    assert!((chat.left() - website.left()).abs() < 1.0 && (website.left() - name.left()).abs() < 1.0, "every line starts at one edge");
    assert!(source.bottom() <= painted("MIT").top(), "the built-with line comes last");
    let website = fixture.by_label("Website").expect("the website link");
    fixture.click(&website).idle(4);
    assert_eq!(links.borrow().as_slice(), ["https://example.org".to_owned()]);
}

/// Footer buttons close their dialog by default; the app's own About button reports once and leaves the dialog open,
/// with no stay-open mark of its own, while OK beside it still closes the dialog.
#[trial]
fn the_about_action_reports_without_closing() {
    use craft_ui::sections::{DialogRole, FooterButton};
    use std::cell::Cell;
    let open = Rc::new(Cell::new(true));
    let actions = Rc::new(Cell::new(0usize));
    let closes = Rc::new(Cell::new(0usize));
    let (held, acted, closed) = (Rc::clone(&open), Rc::clone(&actions), Rc::clone(&closes));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let shown =
            AboutDialog::new(&INFO, &CREDITS).opened(Bind::bound(&mut now)).action(FooterButton::new("Copy diagnostics", DialogRole::Other)).show(ui);
        held.set(now);
        acted.set(acted.get() + usize::from(shown.action));
        closed.set(closed.get() + usize::from(shown.closed.is_some()));
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let button = fixture.by_label("Copy diagnostics").expect("the app's button shows in the footer");
    fixture.click(&button).idle(6);
    assert_eq!(actions.get(), 1, "one click on the app's button reports once");
    assert!(open.get() && closes.get() == 0, "the app's button closed the dialog");
    assert!(fixture.by_label("Copy diagnostics").is_some(), "the dialog and its button stay after the click");
    let ok = fixture.by_label("OK").expect("OK shows beside the app's button");
    fixture.click(&ok).idle(6);
    assert!(!open.get(), "OK beside the app's button closes the dialog");
    assert_eq!(actions.get(), 1, "OK was reported as the app's button");
}

/// The single page shows the About page with no tab strip and no closing footer button; the app's button, then the
/// footer's only one, still reports without closing, and the hosted dialog names no other tab.
#[trial]
fn the_single_page_about_has_no_tabs_and_no_closing_button() {
    use craft_ui::patterns::form_dialogs::AboutPages;
    use craft_ui::sections::{DialogRole, FooterButton};
    use std::cell::Cell;
    let actions = Rc::new(Cell::new(0usize));
    let acted = Rc::clone(&actions);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&INFO, &CREDITS)
            .layout(AboutLayout::Column)
            .pages(AboutPages::Single)
            .tab(Bind::given(AboutTab::Contributors))
            .action(FooterButton::new("Copy diagnostics", DialogRole::Other))
            .show(ui);
        acted.set(acted.get() + usize::from(shown.action));
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(fixture.by_role(Role::TAB).is_empty(), "no tab strip");
    assert!(painted(&fixture, "Version 1.0"), "the About page shows, whatever tab is asked for");
    let button = fixture.by_label("Copy diagnostics").expect("the app's button shows in the footer");
    assert!(fixture.by_label("OK").is_none(), "no OK");
    // The title row's close x is named Close too; it stands above the body, not in the footer.
    assert!(fixture.by_label("Close").is_none_or(|close| close.rect.bottom() < button.rect.top()), "no Close in the footer");
    fixture.click(&button).idle(6);
    assert_eq!(actions.get(), 1, "the app's button, the footer's first, reports once");
    assert!(fixture.by_label("Copy diagnostics").is_some(), "the dialog stays open after the app's button");

    let mut hosted = HostedAbout::new(INFO.clone(), CREDITS.clone()).pages(AboutPages::Single);
    let ctx = egui::Context::default();
    assert!(hosted.set_json_field(&ctx, "tab", json!("contributors")).is_err(), "the single page has no Contributors tab");
    assert_eq!(hosted.json_fields(), Some(json!({ "tab": "about" })), "its one page is About");
}

const MARK: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><rect width="32" height="32" fill="#36c"/></svg>"##;

// The branded layout stands the mark beside the name and version, the blurb above the built-with line, and the actions
// as buttons from one edge; a click on an action reports its URL and the button is Close.
#[trial]
fn the_branded_about_groups_the_identity_and_wraps_its_actions_from_one_edge() {
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0")
        .mark(AboutImage::svg("PhotoCraft mark", MARK))
        .community(AboutLink::new("Chat", "https://chat.example"))
        .links([AboutLink::new("Website", "https://example.org"), AboutLink::new("Source", "https://example.org/source")])
        .built_with("MIT");
    let links = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&links);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Branded).show(ui);
        seen.borrow_mut().extend(shown.link);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(fixture.by_label("OK").is_none(), "no OK button");
    assert!(fixture.by_label("Close").is_some(), "Close closes the branded dialog");
    let mark = fixture.by_label("PhotoCraft mark").expect("the mark shows").rect;
    let [chat, website, source] = ["Chat", "Website", "Source"].map(|name| fixture.by_label(name).expect("every action shows").rect);
    let painted = |text: &str| fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect).expect("the text shows");
    let (name, version, blurb, built_with) = (painted("PhotoCraft"), painted("Version 1.0"), painted("An image editor."), painted("MIT"));
    assert!(mark.right() <= name.left() && mark.right() <= version.left(), "the mark stands beside the name and version: {mark:?}");
    assert!(name.bottom() <= version.top(), "the version stands under the name");
    assert!(version.bottom() <= blurb.top() && blurb.bottom() <= built_with.top(), "the blurb comes above the built-with line");
    assert!(built_with.bottom() <= chat.top().min(website.top()).min(source.top()), "the actions come last");
    assert!(chat.right() <= website.left() && website.right() <= source.left(), "the actions stand in a row, community first");
    assert!((mark.left() - blurb.left()).abs() < 1.0 && (blurb.left() - chat.left()).abs() < 1.0, "the blocks start at one edge");

    let website = fixture.by_label("Website").expect("the website action");
    fixture.click(&website).idle(4);
    assert_eq!(links.borrow().as_slice(), ["https://example.org".to_owned()], "a click on an action reports its URL");
}

// The branded actions wrap in their row: when they do not fit one line, the next line starts at the edge of the first.
#[trial]
fn the_branded_abouts_actions_wrap_to_the_edge_they_started_at() {
    let names = ["Join the community chat", "Read the documentation website", "Browse the source code", "Report an issue", "Read the release notes"];
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0")
        .community(AboutLink::new(names[0], "https://chat.example"))
        .links(names[1..].iter().map(|name| AboutLink::new(*name, "https://example.org")));
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Branded).show(ui);
    });
    fixture.room(Vec2::new(900.0, 1000.0)).idle(30);
    let actions = names.map(|name| fixture.by_label(name).expect("every action shows").rect);
    let first = actions[0];
    let wrapped = actions.iter().find(|action| action.top() >= first.bottom()).expect("an action wraps to a later line");
    assert!((wrapped.left() - first.left()).abs() < 1.0, "a wrapped action starts at the first one's edge: {wrapped:?} against {first:?}");
}

/// With `open_links` the dialog opens an activated link itself, and still reports it.
#[trial]
fn with_open_links_the_dialog_opens_a_link_and_reports_it() {
    let links = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&links);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&INFO, &CREDITS).tab(Bind::given(AboutTab::Contributors)).open_links(true).show(ui);
        seen.borrow_mut().extend(shown.link);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let bob = fixture.by_label("@bob").expect("the grab bag lists bob");
    fixture.click(&bob).idle(4);
    assert!(
        matches!(fixture.opened(), [craft_ui::runtime::open::OpenRequest::Url { url, .. }] if url == "https://github.com/bob"),
        "one click opens bob's profile"
    );
    assert_eq!(links.borrow().as_slice(), ["https://github.com/bob".to_owned()], "and reports it");
}

/// In every layout the version line is selectable text: a press focuses it, and Select All then Copy puts the whole
/// line on the clipboard, a nightly's build and commit too, so a user can paste it into a report (photocraft#21460).
#[trial]
fn every_about_layout_lets_the_whole_version_line_be_selected_and_copied() {
    const NIGHTLY: &str = "0.25.0-nightly.20261205 (commit 3f9c2a1e8b7d)";
    let line = format!("Version {NIGHTLY}");
    let layouts = [
        (AboutLayout::Centred, AboutColumn::Centred),
        (AboutLayout::Listed, AboutColumn::Centred),
        (AboutLayout::Branded, AboutColumn::Centred),
        (AboutLayout::Column, AboutColumn::Centred),
        (AboutLayout::Column, AboutColumn::Start),
        (AboutLayout::Sidebar, AboutColumn::Centred),
    ];
    for (layout, column) in layouts {
        let info = AboutInfo::new("PhotoCraft", "An image editor.", NIGHTLY);
        let mut fixture = Fixture::new(move |ui| {
            let _ = AboutDialog::new(&info, &CREDITS).layout(layout).column(column).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        assert!(fixture.texts().iter().any(|painted| painted.text == line), "{layout:?} {column:?}: the whole version line shows");
        let version = fixture.by_label(line.as_str()).unwrap_or_else(|| panic!("{layout:?} {column:?}: the version line has a node"));
        assert_eq!(fixture.tree().role_of(version.node), Some(Role::LABEL), "{layout:?} {column:?}: the version line is read-only text");
        fixture.click(&version).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.frame(vec![Event::Copy]);
        assert_eq!(fixture.copied(), std::slice::from_ref(&line), "{layout:?} {column:?}: Copy copies the whole version line");
    }
}

// In every layout the tab strip stands apart from the first line of the About tab by more than the gap between two
// lines of one block: the version and the blurb, or in the branded layout, whose blurb is a block of its own, the name
// and the version.
#[trial]
fn every_about_layout_sets_its_tabs_apart_from_the_content() {
    const BLURB: (&str, &str) = ("Version 1.0", "An image editor.");
    for (layout, first, (above, below)) in [
        (AboutLayout::Centred, "An image editor.", BLURB),
        (AboutLayout::Listed, "PhotoCraft", BLURB),
        (AboutLayout::Branded, "PhotoCraft", ("PhotoCraft", "Version 1.0")),
        (AboutLayout::Column, "PhotoCraft", BLURB),
    ] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = AboutDialog::new(&INFO, &CREDITS).layout(layout).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let tabs = fixture.by_role(Role::TAB).into_iter().map(|tab| tab.rect).reduce(|a, b| a.union(b)).expect("the tabs show");
        let painted = |text: &str| {
            fixture.texts().iter().filter(|painted| painted.text == text && painted.rect.top() >= tabs.bottom()).map(|painted| painted.rect).next()
        };
        let line = painted(first).expect("the first line shows under the tabs");
        let gap = line.top() - tabs.bottom();
        let (above, below) = (painted(above).expect("the first line of the block shows"), painted(below).expect("its second line shows"));
        let step = (above.top() - below.bottom()).abs().min((below.top() - above.bottom()).abs());
        assert!(gap > step + 1.0, "{layout:?}: the tabs stand apart from the content: {gap} against {step}");
    }
}

// The listed layout sets its three blocks apart, as WordCraft's About: the gap from the blurb to the first link and
// from the last link to the built-with line is wider than the gap between two lines of one block.
#[trial]
fn the_listed_about_sets_its_blocks_apart() {
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0")
        .links([AboutLink::new("Website", "https://example.org"), AboutLink::new("Source", "https://example.org/source")])
        .built_with("MIT");
    let links = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&links);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Listed).show(ui);
        seen.borrow_mut().extend(shown.link);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    // The links' own rects (a link's padding is its own) against the painted lines of text around them; the gap
    // between two lines of one block is the one from the version to the blurb.
    let [website, source] = ["Website", "Source"].map(|name| fixture.by_label(name).expect("every link shows").rect);
    let painted = |text: &str| fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect).expect("the text shows");
    let within = painted("An image editor.").top() - painted("Version 1.0").bottom();
    let after_blurb = website.top() - painted("An image editor.").bottom();
    let before_caption = painted("MIT").top() - source.bottom();
    assert!(after_blurb > within + 1.0, "the links stand apart from the blurb: {after_blurb} against {within}");
    assert!(before_caption > within + 1.0, "the built-with line stands apart from the links: {before_caption} against {within}");
}

// The centred layout (the default) sets its blocks apart: the gap from the version to the community button, from the
// button to the link row and from the link row to the built-with line is wider than the one from the blurb to the
// version. The button and the link row stand centred in the dialog, also when the dialog is wider than its lines.
#[trial]
fn the_centred_about_sets_its_blocks_apart_and_centres_the_button_and_links() {
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0")
        .community(AboutLink::new("Chat", "https://chat.example"))
        .links([AboutLink::new("Website", "https://example.org"), AboutLink::new("Source", "https://example.org/source")])
        .built_with("MIT");
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&info, &CREDITS).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let [chat, website, source] = ["Chat", "Website", "Source"].map(|name| fixture.by_label(name).expect("every link shows").rect);
    let painted = |text: &str| fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect).expect("the text shows");
    let (blurb, version, caption) = (painted("An image editor."), painted("Version 1.0"), painted("MIT"));
    let within = version.top() - blurb.bottom();
    for (gap, what) in [
        (chat.top() - version.bottom(), "the button stands apart from the version"),
        (website.top() - chat.bottom(), "the links stand apart from the button"),
        (caption.top() - source.bottom(), "the built-with line stands apart from the links"),
    ] {
        assert!(gap > within + 1.0, "{what}: {gap} against {within}");
    }
    // Centred across the body: the button and the link row share one middle, the dialog's.
    let middle = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect.center().x;
    let links = website.union(source);
    assert!((chat.center().x - links.center().x).abs() < 1.0, "the button and the link row share a middle: {chat:?}, {links:?}");
    assert!((chat.center().x - middle).abs() < 1.0, "the button is centred: {} against {middle}", chat.center().x);
    assert!(blurb.left() < chat.left() - 10.0, "the blurb still starts at the start edge");
}

// The column layout, as DeckCraft's About: the name, version, each blurb line, the links one to a line and the
// built-with line stand in that order, every one centred in the dialog, and the button is Close.
#[trial]
fn the_column_about_centres_every_line_in_order_and_closes_with_close() {
    let info = AboutInfo::new("DeckCraft", "Slides in Rust.\nAn open-source project, not affiliated with anyone.", "1.0")
        .community(AboutLink::new("Chat", "https://chat.example"))
        .links([AboutLink::new("Website", "https://example.org")])
        .built_with("MIT");
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Column).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(fixture.by_label("OK").is_none() && fixture.by_label("Close").is_some(), "Close closes the column dialog");
    let painted = |text: &str| fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect).expect("the text shows");
    let [chat, website] = ["Chat", "Website"].map(|name| fixture.by_label(name).expect("every link shows").rect);
    let lines = [
        painted("DeckCraft"),
        painted("Version 1.0"),
        painted("Slides in Rust."),
        painted("An open-source project, not affiliated with anyone."),
        chat,
        website,
        painted("MIT"),
    ];
    assert!(lines.windows(2).all(|pair| pair[0].bottom() <= pair[1].top()), "one line under another, in order: {lines:?}");
    let middle = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect.center().x;
    for line in lines {
        assert!((line.center().x - middle).abs() < 1.0, "every line is centred: {line:?} against {middle}");
    }
}

/// The listed layout is a wide dialog (`LeastWidth::WideDialog`), as WordCraft's About: wider than the centred one
/// with the same text.
#[trial]
fn the_listed_about_is_a_wide_dialog() {
    let width = |layout: AboutLayout| {
        let mut fixture = Fixture::new(move |ui| {
            let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0");
            let _ = AboutDialog::new(&info, &CREDITS).layout(layout).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect.width()
    };
    let (listed, centred) = (width(AboutLayout::Listed), width(AboutLayout::Centred));
    assert!(listed > centred + 200.0, "the listed About is a wide dialog: {listed} against {centred}");
}

/// The column layout keeps its About tab narrow, as DeckCraft's, and opens its credit tables as wide as the listed
/// layout's, so their toolbars and columns show whole.
#[trial]
fn the_column_abouts_credit_tabs_are_wider_than_its_about_tab() {
    let width = |tab: AboutTab| {
        let mut fixture = Fixture::new(move |ui| {
            let _ = AboutDialog::new(&INFO, &CREDITS).layout(AboutLayout::Column).tab(Bind::given(tab)).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect.width()
    };
    let about = width(AboutTab::About);
    for tab in [AboutTab::Contributors, AboutTab::Models] {
        let credits = width(tab);
        assert!(credits > about + 200.0, "{tab:?} is a wide dialog: {credits} against About's {about}");
    }
}

/// The column layout's Contributors tab lays its toolbar and its grab bag across the wide tab from the first frame:
/// the toolbar stands on one line and the names run over most of the tab, not at a paragraph's line length, and the
/// first frame's lines are the settled ones. A width learnt a pass late wraps them at the narrow About tab's width.
#[trial]
fn the_column_abouts_grab_bag_spans_its_wide_tab_on_the_first_frame() {
    static MANY: LazyLock<Credits> = LazyLock::new(|| {
        let people: Vec<Contributor> = (0..60).map(|at| Contributor::new(format!("contributor-{at:02}")).counts(1, 2)).collect();
        Credits::new(people, Vec::new(), 120)
    });
    let mut fixture = Fixture::new(|ui| {
        let _ = AboutDialog::new(&INFO, &MANY).layout(AboutLayout::Column).tab(Bind::given(AboutTab::Contributors)).show(ui);
    });
    let lines = |fixture: &Fixture| {
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
        let names = fixture.by_role(Role::LINK);
        let right = names.iter().map(|name| name.rect.right()).fold(f32::MIN, f32::max);
        let tops: Vec<i32> = names.iter().map(|name| name.rect.top().round() as i32).collect();
        let (show, view) = (fixture.by_label("Username").expect("the Show control").rect, fixture.by_label("Table").expect("the View control").rect);
        (dialog, right, tops, show, view)
    };
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(1);
    let (dialog, right, first, show, view) = lines(&fixture);
    assert!(view.top() < show.bottom() && show.top() < view.bottom(), "the toolbar stands on one line: {show:?} and {view:?}");
    assert!(right - dialog.left() > dialog.width() * 0.75, "the names run across the tab: to {right} in {dialog:?}");
    fixture.idle(30);
    let (_, _, settled, _, _) = lines(&fixture);
    assert_eq!(first, settled, "the first frame's lines are the settled ones");
}

/// The listed layout's tabs are tab faces, as WordCraft's About's strip: each title is set in from its tab's start edge.
/// The centred layout's are their text alone, starting at the tab's edge.
#[trial]
fn the_listed_about_shows_tab_faces() {
    let inset = |layout: AboutLayout| {
        let mut fixture = Fixture::new(move |ui| {
            let _ = AboutDialog::new(&INFO, &CREDITS).layout(layout).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let tab = fixture.by_role(Role::TAB).into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some("Contributors")).expect("the tab");
        let text = fixture.texts().iter().find(|painted| painted.text == "Contributors").map(|painted| painted.rect).expect("its title");
        text.left() - tab.rect.left()
    };
    let (listed, centred) = (inset(AboutLayout::Listed), inset(AboutLayout::Centred));
    assert!(centred.abs() < 1.0, "a centred tab is its text: {centred}");
    assert!(listed > 3.0, "a listed tab is a face with its title set in: {listed}");
}

/// The names of the grab bag, in the order it shows them.
fn grab_bag(fixture: &Fixture) -> Vec<String> {
    fixture.by_role(Role::LINK).iter().filter_map(|link| fixture.tree().name_of(link.node).map(str::to_owned)).collect()
}

/// Picks `entry` from the Sort list.
fn pick_sort(fixture: &mut Fixture, entry: &str) {
    let sort = fixture.by_label("Sort").expect("the Sort list");
    fixture.click(&sort).idle(4);
    let pick = fixture.by_label(entry).unwrap_or_else(|| panic!("the Sort list offers {entry}"));
    fixture.click(&pick).idle(10);
}

// The name order ignores the `@` of a username and the case, so display names and usernames interleave; someone
// with no commit date sorts after everyone with one, by first and by last commit. A slip reorders the credits.
#[trial]
fn contributors_sort_by_name_without_at_or_case_and_undated_last() {
    let credits = Credits::new(
        vec![
            Contributor::new("carl").counts(0, 9).active("2025-01-01T10:00:00Z", "2026-01-01T10:00:00Z"),
            Contributor::new("zed").display_name("Bea").counts(1, 0),
            Contributor::new("alice").counts(0, 3).active("2025-03-01T10:00:00Z", "2025-04-01T10:00:00Z"),
        ],
        Vec::new(),
        12,
    );
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&INFO, &credits).tab(Bind::given(AboutTab::Contributors)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert_eq!(grab_bag(&fixture), ["@carl", "@alice", "@zed"], "oldest first commit first, the undated last");

    pick_sort(&mut fixture, "Last commit");
    assert_eq!(grab_bag(&fixture), ["@alice", "@carl", "@zed"], "oldest last commit first, the undated last");

    let display = fixture.by_label("Display name").expect("Show offers Display name");
    fixture.click(&display).idle(10);
    pick_sort(&mut fixture, "Name (A\u{2013}Z)");
    assert_eq!(grab_bag(&fixture), ["@alice", "Bea", "@carl"], "names compare without the `@` and the case");
}

#[trial]
fn about_tab_is_a_field() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let models = vec![ModelCredit::new("Acme", "Writer", "2").work(4, 100, 10)];
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0");
    let id = host.borrow_mut().open(HostedAbout::new(info, Credits::new(Vec::new(), models, 4)));
    fixture.idle(10);
    assert!(fixture.by_role(Role::TABLE).is_empty(), "the dialog opens on the About tab");

    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "tab", json!("models")).expect("`tab` takes a tab's name");
    fixture.idle(4);
    assert_eq!(fixture.by_role(Role::TABLE).len(), 1, "the Models table shows once `tab` is set");
    let refused = host.borrow_mut().set_json_field(&ctx, id, "tab", json!("credits"));
    assert!(refused.is_err_and(|message| message.contains("can't take")), "a name that is no tab is refused");

    let contributors = fixture.by_label("Contributors").expect("the tab strip offers Contributors");
    fixture.click(&contributors).idle(4);
    let fields = host.borrow().get::<HostedAbout>().and_then(|about| about.json_fields());
    assert_eq!(fields, Some(json!({ "tab": "contributors" })), "the field lists the tab a click picked");
}

/// The header cell of the column `head`.
fn header(fixture: &Fixture, head: &str) -> craft_ui::testing::Target {
    fixture.by_role(Role::COLUMN_HEADER).into_iter().find(|cell| fixture.tree().name_of(cell.node) == Some(head)).expect("the table has the column")
}

/// Drags the end edge of the column `head` by `by` and returns the column's width before and after.
fn drag_edge(fixture: &mut Fixture, head: &str, by: f32) -> (f32, f32) {
    let before = header(fixture, head).rect;
    fixture.drag_at(egui::Pos2::new(before.max.x - 1.0, before.center().y), Vec2::new(by, 0.0)).idle(10);
    (before.width(), header(fixture, head).rect.width())
}

/// The text the tooltip of the column `head` paints after the pointer rests on its header.
fn header_tip(fixture: &mut Fixture, head: &str) -> String {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::testing::pointer;
    let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    let cell = header(fixture, head);
    fixture.frame(vec![pointer::moved(cell.rect.center())]);
    fixture.advance(DELAY * 2.0).settle();
    let mut fresh: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect();
    fresh.dedup();
    fresh.join(" ")
}

/// The Models table's columns resize by a drag of a header's edge, and the header's tooltip names only that, since the
/// table neither sorts nor moves its columns.
#[trial]
fn the_models_tables_columns_resize_by_their_header_edge() {
    let credits = Credits::new(Vec::new(), vec![ModelCredit::new("Anthropic", "Writer", "2").work(4, 100, 10)], 4);
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&INFO, &credits).tab(Bind::given(AboutTab::Models)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let (before, after) = drag_edge(&mut fixture, "Company", 60.0);
    assert!(after > before + 30.0, "a drag of the Company edge widens the column: {before} to {after}");
    let (before, after) = drag_edge(&mut fixture, "Company", -40.0);
    assert!(after < before - 20.0, "a drag back narrows it: {before} to {after}");
    assert_eq!(header_tip(&mut fixture, "Company"), "Drag its edge to resize it.", "the tooltip names only the resize");
}

/// The Contributors table's columns resize by a drag of a header's edge, and the header's tooltip names the sort and
/// the resize, without a move the table does not offer.
#[trial]
fn the_contributors_tables_columns_resize_by_their_header_edge() {
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&INFO, &CREDITS).tab(Bind::given(AboutTab::Contributors)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let table = fixture.by_label("Table").expect("the View control offers Table");
    fixture.click(&table).idle(30);
    let (before, after) = drag_edge(&mut fixture, "Name", 60.0);
    assert!(after > before + 30.0, "a drag of the Name edge widens the column: {before} to {after}");
    assert_eq!(header_tip(&mut fixture, "Name"), "Click to sort. Drag its edge to resize it.", "the tooltip names the sort and the resize");
}

/// Guards the app tabs of the About dialog: an app tab is listed after Models, `tab` takes its name and shows its
/// body, a click on it reports its name in the field, and a name that is neither built in nor an app tab's is refused.
#[trial]
fn an_app_tab_shows_after_models_and_is_a_tab_field_value() {
    let drawn = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&drawn);
    let languages = AboutAppTab::new("languageData", "Languages", move |_| {
        counted.fetch_add(1, Ordering::Relaxed);
    });
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0");
    let id = host.borrow_mut().open(HostedAbout::new(info, CREDITS.clone()).app_tab(languages));
    fixture.idle(10);
    assert_eq!(drawn.load(Ordering::Relaxed), 0, "the dialog opens on About");

    let tabs: Vec<String> = fixture.by_role(Role::TAB).iter().filter_map(|tab| access::name(fixture.tree(), tab.node).map(str::to_owned)).collect();
    let models = tabs.iter().position(|name| name == "Models").expect("the strip lists Models");
    assert_eq!(tabs.get(models + 1).map(String::as_str), Some("Languages"), "the app tab follows Models: {tabs:?}");

    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "tab", json!("languageData")).expect("`tab` takes the app tab's name");
    fixture.idle(4);
    assert!(drawn.load(Ordering::Relaxed) > 0, "setting `tab` to the app tab's name shows its body");

    host.borrow_mut().set_json_field(&ctx, id, "tab", json!("about")).expect("`tab` takes a built-in name");
    fixture.idle(4);
    let fields = host.borrow().get::<HostedAbout>().and_then(|about| about.json_fields());
    assert_eq!(fields, Some(json!({ "tab": "about" })));
    let app = fixture.by_label("Languages").expect("the strip offers the app tab");
    fixture.click(&app).idle(4);
    let fields = host.borrow().get::<HostedAbout>().and_then(|about| about.json_fields());
    assert_eq!(fields, Some(json!({ "tab": "languageData" })), "the field names the app tab a click picked");

    let refused = host.borrow_mut().set_json_field(&ctx, id, "tab", json!("languages"));
    assert!(refused.is_err(), "a name that is no tab's is refused");
}

/// The tab titles in the strip, in order.
fn tab_titles(fixture: &Fixture) -> Vec<String> {
    fixture.by_role(Role::TAB).iter().filter_map(|tab| access::name(fixture.tree(), tab.node).map(str::to_owned)).collect()
}

/// Whether a painted run of text holds `text`.
fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text.contains(text))
}

/// Guards the Licenses tab: it follows Models and comes before an app tab, it opens on the first license's text, and
/// the License picker shows the license picked in it in place of the first.
#[trial]
fn the_licenses_tab_follows_models_and_shows_the_picked_license() {
    let licenses = [AboutLicense::new("MIT License", "Permission is hereby granted"), AboutLicense::new("Font License", "Reserved Font Name")];
    let mut app = [AboutAppTab::new("languageData", "Languages", |_| {})];
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&INFO, &CREDITS).tab(Bind::given(AboutTab::Licenses)).licenses(&licenses).app_tabs(&mut app).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert_eq!(tab_titles(&fixture), ["About", "Contributors", "Models", "Licenses", "Languages"], "Licenses follows Models");
    assert!(painted(&fixture, "Permission is hereby granted"), "the tab opens on the first license");
    assert!(!painted(&fixture, "Reserved Font Name"), "one license shows at a time");

    let picker =
        fixture.by_role(Role::COMBO_BOX).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("License")).expect("the picker");
    fixture.click(&picker).idle(4);
    let font = fixture.by_label("Font License").expect("the picker lists the second license");
    fixture.click(&font).idle(10);
    assert!(painted(&fixture, "Reserved Font Name"), "the picked license shows");
    assert!(!painted(&fixture, "Permission is hereby granted"), "in place of the first");
}

/// Guards the Licenses tab's absence: without licenses the strip has no Licenses tab and the hosted dialog's `tab`
/// field refuses its name; with them `tab` takes the name, shows the text without a picker for one license, and lists
/// it back.
#[trial]
fn the_licenses_tab_shows_only_with_licenses_and_is_a_tab_field_value() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0");
    let id = host.borrow_mut().open(HostedAbout::new(info.clone(), CREDITS.clone()));
    fixture.idle(10);
    assert!(!tab_titles(&fixture).iter().any(|title| title == "Licenses"), "no Licenses tab without licenses");
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().set_json_field(&ctx, id, "tab", json!("licenses")).is_err(), "`tab` refuses Licenses without licenses");
    host.borrow_mut().close_by_id(id);
    fixture.idle(4);

    let licensed = HostedAbout::new(info, CREDITS.clone()).licenses([AboutLicense::new("MIT License", "Permission is hereby granted")]);
    let id = host.borrow_mut().open(licensed);
    fixture.idle(10);
    assert!(tab_titles(&fixture).iter().any(|title| title == "Licenses"), "the Licenses tab shows with licenses");
    host.borrow_mut().set_json_field(&ctx, id, "tab", json!("licenses")).expect("`tab` takes the Licenses tab's name");
    fixture.idle(4);
    assert!(painted(&fixture, "Permission is hereby granted"), "setting `tab` shows the license");
    assert!(fixture.by_role(Role::COMBO_BOX).is_empty(), "one license needs no picker");
    let fields = host.borrow().get::<HostedAbout>().and_then(|about| about.json_fields());
    assert_eq!(fields, Some(json!({ "tab": "licenses" })));
}

/// The contributors of the order trial: a capitalised login with a display name, an undated (pull request only)
/// contributor, and one with a real name.
static PEOPLE: LazyLock<Credits> = LazyLock::new(|| {
    let dated = |login: &'static str, day: &'static str| Contributor::new(login).counts(0, 1).active(day, day);
    Credits::new(
        vec![
            dated("zed", "2026-01-02T00:00:00Z").lines(5, 50),
            dated("Bob", "2026-01-01T00:00:00Z").display_name("Ann").lines(10, 0),
            Contributor::new("alice").counts(1, 0).lines(7, 1),
            dated("carol", "2026-01-03T00:00:00Z").real_name("Dana").lines(1, 0),
        ],
        Vec::new(),
        3,
    )
});

/// The contributors' names among `names` in the order the table shows them, top to bottom.
fn rows(fixture: &Fixture, names: &[&str]) -> Vec<String> {
    let mut placed: Vec<(f32, &str)> =
        names.iter().map(|name| (fixture.by_label(name).expect("the table lists every contributor").rect.top(), *name)).collect();
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    placed.into_iter().map(|(_, name)| name.to_owned()).collect()
}

/// A press on the column head `head`. The idle frames outlast the double-click time, so a second press of the same
/// head is a click of its own.
fn sort_by(fixture: &mut Fixture, head: &str) {
    let cell = fixture
        .by_role(Role::COLUMN_HEADER)
        .into_iter()
        .find(|cell| fixture.tree().name_of(cell.node) == Some(head))
        .expect("the table has the column");
    fixture.click(&cell).idle(30);
}

/// Timestamps and date-only credits share a calendar day; an absent date stays visibly undated.
#[trial]
fn a_commit_time_shows_as_its_day_and_no_date_as_a_mark() {
    let credits = Credits::new(
        vec![
            Contributor::new("timestamp").active("2026-10-07T18:45:23Z", "2026-10-07T18:45:23Z"),
            Contributor::new("day").active("2026-10-07", "2026-10-07"),
            Contributor::new("undated"),
        ],
        Vec::new(),
        0,
    );
    let labels = Rc::new(RefCell::new((String::new(), String::new())));
    let resolved = labels.clone();
    let mut fixture = Fixture::new(move |ui| {
        let words = Env::of(ui).words::<AboutWords>();
        *resolved.borrow_mut() = (words.table.as_str().to_owned(), words.head_first.as_str().to_owned());
        let _ = AboutDialog::new(&INFO, &credits).tab(Bind::given(AboutTab::Contributors)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).settle();
    let (table_label, first_label) = labels.borrow().clone();
    let table = fixture.by_label(&table_label).expect("the table view choice");
    fixture.click(&table).settle();
    let tree = fixture.tree();
    // Header nodes and cell indices both follow the table's declared column order.
    let column = fixture
        .by_role(Role::COLUMN_HEADER)
        .iter()
        .position(|head| tree.name_of(head.node) == Some(first_label.as_str()))
        .expect("the first-commit column");
    let day_cell = |login: &str| {
        let row = fixture.by_label(login).expect("the contributor row");
        let cell = tree
            .children_of(row.node)
            .into_iter()
            .find(|node| tree.role_of(*node) == Some(Role::CELL) && tree.grid_of(*node).column_index == Some(column))
            .expect("the row's first-commit cell");
        tree.name_of(cell).expect("the displayed date or mark").to_owned()
    };
    let (timestamp, day, undated) = (day_cell("@timestamp"), day_cell("@day"), day_cell("@undated"));
    assert!(day.chars().any(|ch| ch.is_ascii_digit()), "a supplied day shows a date");
    assert_eq!(timestamp, day, "the time of day does not change the displayed calendar day");
    assert!(!undated.is_empty() && !undated.chars().any(|ch| ch.is_ascii_digit()), "an absent date shows a mark without a date");
}

/// Guards the contributors' order: names compare without the `@` and without case, a display name sorts among the
/// usernames, and a contributor with no commit date follows everyone with one whichever way the dates sort.
#[trial]
fn names_sort_without_at_and_case_and_undated_contributors_sort_last_both_ways() {
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&INFO, &PEOPLE).tab(Bind::given(AboutTab::Contributors)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let table = fixture.by_label("Table").expect("the View control offers Table");
    fixture.click(&table).idle(30);
    let logins = ["@zed", "@Bob", "@alice", "@carol"];

    assert_eq!(rows(&fixture, &logins), ["@Bob", "@zed", "@carol", "@alice"], "oldest first commit first, the undated last");
    sort_by(&mut fixture, "First");
    assert_eq!(rows(&fixture, &logins), ["@carol", "@zed", "@Bob", "@alice"], "newest first commit first, the undated still last");

    sort_by(&mut fixture, "Name");
    assert_eq!(rows(&fixture, &logins), ["@alice", "@Bob", "@carol", "@zed"], "A to Z without the @ and without case");
    sort_by(&mut fixture, "Name");
    assert_eq!(rows(&fixture, &logins), ["@zed", "@carol", "@Bob", "@alice"], "Z to A");

    let display = fixture.by_label("Display name").expect("the Show control offers Display name");
    fixture.click(&display).idle(30);
    sort_by(&mut fixture, "Name");
    assert_eq!(rows(&fixture, &["@zed", "Ann", "@alice", "@carol"]), ["@alice", "Ann", "@carol", "@zed"], "a display name sorts among the usernames");
}

/// A crowd of contributors whose grab bag is taller than a small window.
static CROWD: LazyLock<Credits> = LazyLock::new(|| {
    let people: Vec<Contributor> = (0..400).map(|at| Contributor::new(format!("contributor-number-{at}")).counts(1, 1)).collect();
    Credits::new(people, Vec::new(), 400)
});

/// photocraft#16326: in a small window the Contributors tab, whose grab bag fills the room it is offered, keeps the
/// About dialog inside the window, and back on About the dialog stands centred again, as it opened.
#[trial]
fn about_stays_inside_a_small_window_on_contributors_and_comes_back_to_the_middle() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1200.0, 700.0));
    let id = host.borrow_mut().open(HostedAbout::new(AboutInfo::new("PhotoCraft", "An image editor.", "1.0"), CROWD.clone()));
    fixture.settle();
    let screen = fixture.ctx().content_rect();
    let dialog = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
    let opened = dialog(&fixture);
    assert!((opened.center().y - screen.center().y).abs() < 1.0, "About opens centred: {opened:?} in {screen:?}");

    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "tab", json!("contributors")).expect("`tab` takes Contributors");
    fixture.settle();
    let tall = dialog(&fixture);
    assert!(screen.contains_rect(tall), "Contributors keeps the dialog inside the window: {tall:?} in {screen:?}");
    let ok = fixture.by_label("OK").expect("the footer's OK").rect;
    assert!(tall.bottom() - ok.bottom() < 20.0, "OK is the dialog's last row: {ok:?} in {tall:?}");
    assert!(tall.height() <= 0.9 * screen.height() + 1.0, "the dialog keeps to its share of the window: {tall:?} in {screen:?}");

    host.borrow_mut().set_json_field(&ctx, id, "tab", json!("about")).expect("`tab` takes About");
    fixture.settle();
    let back = dialog(&fixture);
    assert!((back.center().y - screen.center().y).abs() < 1.0, "back on About the dialog is centred again: {back:?} in {screen:?}");
}

/// An About whose sidebar layout has every kind of row.
fn sidebar_info() -> AboutInfo {
    AboutInfo::new("PhotoCraft", "An image editor.", "1.0")
        .featured([
            AboutFeatured::new("Wiki", "Guides and reference", "wiki.example", "https://wiki.example").icon(craft_behavior::IconId::new("file")),
            AboutFeatured::new("Chat", "Talk with the community", "chat.example", "https://chat.example").icon(craft_behavior::IconId::new("globe")),
        ])
        .links([
            AboutLink::new("example.org", "https://example.org").term("Website"),
            AboutLink::new("example.org/source", "https://example.org/source").term("Source code"),
            AboutLink::new("Bare link", "https://example.org/bare"),
        ])
        .facts([AboutFact::new("License", "MIT"), AboutFact::new("Copyright", "© 2026 The PhotoCraft contributors")])
}

/// The sidebar layout puts the list of tabs before the content, and a click on a tab or the arrow keys in the list
/// switch the content.
#[trial]
fn the_sidebar_lists_the_tabs_before_the_content_and_a_click_or_an_arrow_key_switches_it() {
    let info = sidebar_info();
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect);
    let [about, contributors, models] = ["About", "Contributors", "Models"].map(|name| fixture.by_label(name).expect("every tab is listed").rect);
    let heading = painted(&fixture, "PhotoCraft").expect("the About tab shows the name");
    assert!(about.right() <= heading.left() && contributors.right() <= heading.left(), "the list stands before the content");
    assert!(about.bottom() <= contributors.top() && contributors.bottom() <= models.top(), "the tabs stand one under another");

    let tab = fixture.by_label("Contributors").expect("the Contributors tab");
    fixture.click(&tab).idle(10);
    assert!(fixture.by_label("@bob").is_some(), "a click on Contributors shows its content");
    assert!(painted(&fixture, "Guides and reference").is_none(), "About's content is gone");

    // The list holds egui's focus after the click: an arrow key moves to the next tab and its content.
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(10);
    assert!(fixture.by_label("@bob").is_none(), "ArrowDown leaves Contributors");
    assert!(
        fixture.by_label("Company").is_some() || fixture.by_label("No model credits were built into this copy.").is_some(),
        "ArrowDown shows Models"
    );
    fixture.key(Key::ArrowUp, Modifiers::NONE).key(Key::ArrowUp, Modifiers::NONE).idle(10);
    assert!(painted(&fixture, "Guides and reference").is_some(), "two ArrowUps come back to About");
}

/// The sidebar layout with the single page shows About without the list of sections, and the app's button, then the
/// footer's only one, still reports once and leaves the dialog open.
#[trial]
fn the_sidebar_with_the_single_page_shows_about_without_the_list() {
    use craft_ui::patterns::form_dialogs::AboutPages;
    use craft_ui::sections::{DialogRole, FooterButton};
    use std::cell::Cell;
    let info = sidebar_info();
    let (open, actions) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0)));
    let (shown_open, shown_actions) = (open.clone(), actions.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown_open.get();
        let out = AboutDialog::new(&info, &CREDITS)
            .opened(Bind::bound(&mut now))
            .layout(AboutLayout::Sidebar)
            .pages(AboutPages::Single)
            .action(FooterButton::new("Copy diagnostics", DialogRole::Other))
            .show(ui);
        shown_open.set(now);
        shown_actions.set(shown_actions.get() + u32::from(out.action));
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(fixture.texts().iter().any(|text| text.text == "Guides and reference"), "the About page shows");
    for section in ["Contributors", "Models"] {
        assert!(fixture.by_label(section).is_none(), "{section} is not listed");
    }
    let button = fixture.by_label("Copy diagnostics").expect("the app's button shows in the footer");
    assert!(fixture.by_label("Close").is_none_or(|close| close.rect.bottom() < button.rect.top()), "no Close in the footer");
    fixture.click(&button).idle(3);
    assert_eq!((actions.get(), open.get()), (1, true), "the app's button reports once and the dialog stays");
}

/// The selected tab is marked by more than its colour, and the tab names keep their automation keys.
#[trial]
fn the_sidebar_marks_the_shown_tab_as_selected_and_keeps_the_tab_keys() {
    let info = sidebar_info();
    let mut fixture = Fixture::new(move |ui| {
        let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    for (key, title) in [("about.tab.about", "About"), ("about.tab.contributors", "Contributors"), ("about.tab.models", "Models")] {
        let found = fixture.tree().find_key(key);
        assert_eq!(found.len(), 1, "{key} names one node");
        assert_eq!(found[0], fixture.by_label(title).expect("the tab").node, "{key} names the {title} tab");
    }
    let about = fixture.by_label("About").expect("the About tab");
    let contributors = fixture.by_label("Contributors").expect("the Contributors tab");
    let selected = |node| fixture.tree().selected_of(node).unwrap_or(false);
    assert!(selected(about.node), "the shown tab reads as selected");
    assert!(!selected(contributors.node), "another tab does not");
}

/// A featured row is one link-role control named by its title that reports its URL by a click and by the keyboard; the
/// terms' values stand aligned, and a link without a term still shows.
#[trial]
fn a_featured_row_is_one_link_that_reports_its_url_and_the_term_rows_line_up() {
    let info = sidebar_info();
    let links = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&links);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).show(ui);
        seen.borrow_mut().extend(shown.link);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let wiki = fixture.by_label("Wiki").expect("the featured row is named by its title");
    assert_eq!(fixture.tree().role_of(wiki.node), Some(Role::LINK), "a featured row is a link");
    assert_eq!(fixture.by_role(Role::LINK).iter().filter(|link| link.rect.height() > 40.0).count(), 2, "each large row is one control");
    fixture.click(&wiki).idle(4);
    assert_eq!(links.borrow().as_slice(), ["https://wiki.example".to_owned()]);
    let chat = fixture.by_label("Chat").expect("the second row");
    assert!(wiki.rect.bottom() <= chat.rect.top(), "the rows stand one under another");

    // Tab walks the dialog's controls to a featured row, and Enter on it reports its URL.
    links.borrow_mut().clear();
    let mut reached = false;
    for _ in 0..10 {
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
        let name = fixture.focused().and_then(|id| fixture.node_of(id)).and_then(|target| fixture.tree().name_of(target.node).map(str::to_owned));
        if name.as_deref() == Some("Wiki") {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the Wiki row");
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(links.borrow().as_slice(), ["https://wiki.example".to_owned()], "Enter on the focused row reports its URL");

    let value = |text: &str| fixture.by_label(text).unwrap_or_else(|| panic!("{text} shows")).rect;
    let (website, source, bare) = (value("example.org"), value("example.org/source"), value("Bare link"));
    assert!((website.left() - source.left()).abs() < 1.0 && (source.left() - bare.left()).abs() < 1.0, "the values stand in one column");
    let (term, license) = (value("Website"), value("License"));
    assert!((term.left() - license.left()).abs() < 1.0, "the terms stand in one column");
    assert!(term.right() <= website.left(), "a term stands before its value");
}

/// Copy puts the app's name and the version on the clipboard and leaves the dialog open.
#[trial]
fn copy_in_the_sidebar_copies_the_name_and_version_and_keeps_the_dialog_open() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedAbout::new(sidebar_info(), CREDITS.clone()).layout(AboutLayout::Sidebar));
    fixture.settle();
    let copy = fixture.by_label("Copy").expect("the Copy button");
    fixture.press(&copy).release(&copy);
    let mut copied = fixture.copied().concat();
    if copied.is_empty() {
        fixture.frame(Vec::new());
        copied = fixture.copied().concat();
    }
    assert!(copied.contains("PhotoCraft") && copied.contains("1.0"), "the name and version are copied: {copied:?}");
    assert!(!fixture.by_role(Role::DIALOG).is_empty(), "the dialog stays open");
    assert!(fixture.by_label("Close").is_some(), "Close is still there");
    assert!(fixture.by_label("Copy version info").is_none(), "the footer has Close alone");
}

/// The sidebar layout's dialog stays inside a small window on every tab, with Close in reach.
#[trial]
fn the_sidebar_stays_inside_a_small_window_on_every_tab() {
    for tab in ["about", "contributors", "models"] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(Vec2::new(760.0, 480.0));
        let credits = Credits::new(CROWD.contributors.clone(), vec![ModelCredit::new("Acme", "Big", "1").work(60, 5_000, 100)], 400);
        let id = host.borrow_mut().open(HostedAbout::new(sidebar_info(), credits).layout(AboutLayout::Sidebar));
        fixture.settle();
        let ctx = fixture.ctx().clone();
        host.borrow_mut().set_json_field(&ctx, id, "tab", json!(tab)).expect("`tab` takes the name");
        fixture.settle();
        let screen = fixture.ctx().content_rect();
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
        assert!(screen.contains_rect(dialog), "{tab}: the dialog stays inside the window: {dialog:?} in {screen:?}");
        let close = fixture.by_label("Close").expect("Close shows").rect;
        assert!(dialog.contains_rect(close), "{tab}: Close is inside the dialog");
    }
}

/// In a window too short for the whole About tab, the sidebar layout scrolls it, so its last row can be reached.
#[trial]
fn the_sidebars_about_tab_scrolls_to_its_last_row_in_a_short_window() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(760.0, 360.0));
    host.borrow_mut().open(HostedAbout::new(sidebar_info(), CREDITS.clone()).layout(AboutLayout::Sidebar));
    fixture.settle();
    let in_view = |fixture: &Fixture| {
        // The title bar's button is named Close too: the footer's is the lowest.
        let named = |node| fixture.tree().name_of(node) == Some("Close");
        let closes = fixture.by_role(Role::BUTTON).into_iter().filter(|button| named(button.node));
        let footer = closes.map(|button| button.rect.top()).fold(f32::MIN, f32::max);
        assert!(footer > 180.0 && footer < 360.0, "the footer's Close stands at the bottom of the window: {footer}");
        fixture.by_label("Copyright").is_some_and(|row| row.rect.bottom() <= footer)
    };
    assert!(!in_view(&fixture), "the window is too short for the last row");
    let over = fixture.by_label("Wiki").expect("the Wiki row").rect.center();
    fixture.frame(vec![egui::Event::PointerMoved(over)]);
    for _ in 0..20 {
        fixture.frame(vec![craft_ui::testing::pointer::wheel(-120.0)]);
    }
    fixture.settle();
    assert!(in_view(&fixture), "the wheel brings the last row above the footer");
}

/// A tab the dialog does not have shows About, which scrolls in a short window as it does when picked.
#[trial]
fn the_sidebar_scrolls_about_when_it_stands_in_for_a_tab_it_does_not_have() {
    for missing in [AboutTab::Licenses, AboutTab::App(0)] {
        let info = sidebar_info();
        let mut fixture = Fixture::new(move |ui| {
            let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).tab(Bind::given(missing)).show(ui);
        });
        fixture.window(Vec2::new(760.0, 360.0));
        fixture.settle();
        let wiki = |fixture: &Fixture| fixture.by_label("Wiki").expect("About shows its Wiki row").rect;
        let before = wiki(&fixture);
        fixture.frame(vec![egui::Event::PointerMoved(before.center())]);
        for _ in 0..5 {
            fixture.frame(vec![craft_ui::testing::pointer::wheel(-120.0)]);
        }
        fixture.settle();
        assert!(wiki(&fixture).top() < before.top(), "the wheel scrolls About in place of {missing:?}");
    }
}

/// The sidebar layout keeps the dialog and its list of tabs where they are while the shown tab changes.
#[trial]
fn the_sidebar_keeps_the_dialogs_size_and_the_lists_place_on_every_tab() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(1200.0, 800.0));
    let id = host.borrow_mut().open(HostedAbout::new(sidebar_info(), CROWD.clone()).layout(AboutLayout::Sidebar));
    fixture.settle();
    let place = |fixture: &Fixture| {
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
        let tab = fixture.tree().find_key("about.tab.models")[0];
        let tab = fixture.by_label("Models").filter(|found| found.node == tab).expect("the Models tab").rect;
        (dialog, tab)
    };
    let (dialog, tab) = place(&fixture);
    let ctx = fixture.ctx().clone();
    for name in ["contributors", "models", "about"] {
        host.borrow_mut().set_json_field(&ctx, id, "tab", json!(name)).expect("`tab` takes the name");
        fixture.settle();
        let (dialog_now, tab_now) = place(&fixture);
        let same = |a: egui::Rect, b: egui::Rect| (a.min - b.min).length() < 1.0 && (a.max - b.max).length() < 1.0;
        assert!(same(dialog, dialog_now), "{name}: the dialog keeps its size: {dialog:?}, then {dialog_now:?}");
        assert!(same(tab, tab_now), "{name}: the list stays in place: {tab:?}, then {tab_now:?}");
    }
}

/// Copy says it copied only when the clipboard took the text: synthetic input writes nothing, so nothing is said.
#[trial]
fn copy_in_the_sidebar_says_it_copied_only_when_the_clipboard_took_it() {
    use craft_platform::clipboard::{Clipboard, MemoryClipboard};
    use craft_ui::runtime::commands::ClipboardHandle;
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::{Frames, install_spec, pointer};
    for synthetic in [false, true] {
        let mut frames = Frames::uninstalled();
        let mut clipboard = Clipboard::new(MemoryClipboard::default());
        clipboard.set_synthetic(synthetic);
        craft_ui::install(&frames.ctx, install_spec().clipboard(clipboard)).expect("the runtime installs once");
        frames.window(Vec2::new(1400.0, 1000.0));
        let info = sidebar_info();
        let mut show = |ui: &mut egui::Ui| {
            let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).show(ui);
        };
        frames.idle(30, &mut show);
        let copy = frames.texts().iter().find(|text| text.text == "Copy").expect("the Copy button").rect.center();
        let _ = take_output(&frames.ctx);
        let mut said = Vec::new();
        for events in [vec![pointer::moved(copy)], vec![pointer::press(copy)], vec![pointer::release(copy)], Vec::new()] {
            frames.frame(events, &mut show);
            said.extend(take_output(&frames.ctx).announcements);
        }
        let written = ClipboardHandle::of(&frames.ctx).read_text().expect("the clipboard reads").is_some();
        assert_eq!(written, !synthetic, "synthetic input leaves the clipboard alone");
        assert_eq!(said.iter().any(|text| text.contains("Version copied")), written, "synthetic {synthetic}: {said:?}");
    }
}

/// Without a host clipboard, the windowless egui fallback only queues the copy, so Copy announces a queued request
/// rather than a completed copy.
#[trial]
fn copy_in_the_sidebar_announces_a_queued_copy_under_the_windowless_egui_fallback() {
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::{Frames, install_spec, pointer};
    for windowless_root in [false, true] {
        let mut frames = Frames::uninstalled();
        let spec = if windowless_root { install_spec().windowless_root() } else { install_spec() };
        craft_ui::install(&frames.ctx, spec).expect("the runtime installs once");
        frames.window(Vec2::new(1400.0, 1000.0));
        let info = sidebar_info();
        let mut show = |ui: &mut egui::Ui| {
            let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).show(ui);
        };
        frames.idle(30, &mut show);
        let copy = frames.texts().iter().find(|text| text.text == "Copy").expect("the Copy button").rect.center();
        let _ = take_output(&frames.ctx);
        let mut said = Vec::new();
        for events in [vec![pointer::moved(copy)], vec![pointer::press(copy)], vec![pointer::release(copy)], Vec::new()] {
            frames.frame(events, &mut show);
            said.extend(take_output(&frames.ctx).announcements);
        }
        assert!(
            said.iter().any(|text| text.contains("Version copy requested")),
            "windowless_root {windowless_root}: expected queued acknowledgment in {said:?}"
        );
        assert!(
            !said.iter().any(|text| text.contains("Version copied")),
            "windowless_root {windowless_root}: must not claim completed copy in {said:?}"
        );
    }
}

/// Words the app gives for a large row and for the name show in the scope's language: painted, read out and copied.
#[trial]
fn the_sidebar_shows_and_copies_the_apps_words_in_the_scopes_language() {
    use craft_i18n::{Word, WordRows};
    use craft_ui::runtime::env::{Label, WordsOverride, with_env};
    const NAME: Word = Word::keyed("aboutTrial.name", "Painter");
    const GUIDES: Word = Word::keyed("aboutTrial.guides", "Guides");
    const ADDRESS: Word = Word::keyed("aboutTrial.address", "wiki.example");
    let info = AboutInfo::new(Label::Word(NAME), "An image editor.", "1.0").featured([AboutFeatured::new(
        "Wiki",
        Label::Word(GUIDES),
        Label::Word(ADDRESS),
        "https://wiki.example",
    )]);
    let mut fixture = Fixture::new(move |ui| {
        let rows = WordRows::new().row(NAME, "Maler").row(GUIDES, "Anleitungen").row(ADDRESS, "wiki.beispiel");
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Overlay(rows)),
            |ui| {
                let _ = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).show(ui);
            },
        );
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    for (shown, english) in [("Anleitungen", "Guides"), ("wiki.beispiel", "wiki.example")] {
        let painted = |text: &str| fixture.texts().iter().any(|painted| painted.text == text);
        assert!(painted(shown) && !painted(english), "{english} is painted as {shown}");
    }
    let wiki = fixture.by_label("Wiki").expect("the row").node;
    let described = fixture.tree().description_of(wiki).unwrap_or_default().to_owned();
    assert!(described.contains("Anleitungen") && described.contains("wiki.beispiel"), "the row is described translated: {described:?}");
    let copy = fixture.by_label("Copy").expect("the Copy button");
    fixture.press(&copy).release(&copy);
    let mut copied = fixture.copied().concat();
    if copied.is_empty() {
        fixture.frame(Vec::new());
        copied = fixture.copied().concat();
    }
    assert!(copied.contains("Maler") && !copied.contains("Painter"), "the name is copied translated: {copied:?}");
}

/// In a short RTL window, every sidebar link keeps its accessible name and Tab reaches the links and Copy button.
#[trial]
fn the_sidebars_keyboard_focus_and_link_names_work_in_a_short_rtl_window() {
    use craft_ui::runtime::env::Direction;

    let info = sidebar_info();
    let links = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&links);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AboutDialog::new(&info, &CREDITS).layout(AboutLayout::Sidebar).show(ui);
        seen.borrow_mut().extend(shown.link);
    });
    fixture.direction(Direction::Rtl).room(Vec2::new(720.0, 260.0)).idle(30);

    let link_names: Vec<String> =
        fixture.by_role(Role::LINK).iter().map(|link| fixture.tree().name_of(link.node).unwrap_or_default().to_owned()).collect();
    assert_eq!(link_names, ["Wiki", "Chat", "example.org", "example.org/source", "Bare link"]);

    let mut focused_names = Vec::new();
    for _ in 0..16 {
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
        if let Some(name) =
            fixture.focused().and_then(|id| fixture.node_of(id)).and_then(|target| fixture.tree().name_of(target.node).map(str::to_owned))
        {
            if name == "Bare link" {
                fixture.key(Key::Enter, Modifiers::NONE).idle(4);
            }
            if !focused_names.contains(&name) {
                focused_names.push(name);
            }
        }
    }
    for expected in ["Copy", "Wiki", "Chat", "example.org", "example.org/source", "Bare link"] {
        assert!(focused_names.iter().any(|n| n == expected), "Tab did not reach {expected:?} in short RTL window: {focused_names:?}");
    }
    assert_eq!(links.borrow().as_slice(), ["https://example.org/bare".to_owned()]);
}
