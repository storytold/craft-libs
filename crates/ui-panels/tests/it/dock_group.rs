//! A docked panel group.

use craft_behavior::{Metrics, PartKey, Sense};
use craft_ui::buttons::Button;
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PartsCx, Show as _, ShowContainer as _};
use craft_ui::docking::{DockGroup, DockGroupStyle, DragUnit, GroupGrip, PanelKey, PanelTitle, Titles, ZoneRule};
use craft_ui::runtime::env::with_env;
use craft_ui::style::{Adjust, ComponentStyle, RuleLook, RuleWidth, StyleColor, StyleCx};
use craft_ui::tabs::PanelTabLook;
use craft_ui::testing::{Fixture, Frames, pointer, trial};
use egui::{Color32, Pos2, Rect, Response, Vec2};
use std::cell::Cell;
use std::rc::Rc;

// A minimized group shows its header alone: its body does not run, so it leaves no node and nothing a press could
// reach under the groups below it. Expanded, the same body shows.
#[trial]
fn a_minimized_group_runs_no_body() {
    let body = |minimized: bool| {
        let runs = Rc::new(Cell::new(0));
        let counted = Rc::clone(&runs);
        let panels = vec![PanelTitle::new(PanelKey::new(1), "Color")];
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key);
            let group = if minimized { group.minimized() } else { group };
            let counted = Rc::clone(&counted);
            group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(240.0, 200.0)), move |ui, _| {
                counted.set(counted.get() + 1);
                Button::new("Body button").show(ui);
            });
        });
        fixture.idle(4);
        let found = fixture.by_label("Body button").is_some();
        (runs.get(), found)
    };
    let (runs, found) = body(false);
    assert!(runs > 0 && found, "an expanded group shows its body: {runs} runs, node {found}");
    assert_eq!(body(true), (0, false), "a minimized group runs no body and leaves no node");
}

#[trial]
fn a_minimized_group_keeps_its_tabs_in_either_builder_order() {
    for hide_first in [true, false] {
        let mut fixture = Fixture::new(move |ui| {
            let title = PanelTitle::new(PanelKey::new(1), "Color");
            let group = DockGroup::new(1usize, Titles::from_content(vec![title.clone()]), title.key);
            let group = if hide_first { group.tabs_hidden(true).minimized() } else { group.minimized().tabs_hidden(true) };
            group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(240.0, 200.0)), |_, _| {});
        });
        fixture.settle();
        assert!(fixture.by_label("Color").is_some(), "the tab shows with hide_first={hide_first}");
        assert!(fixture.by_label("Show Tabs").is_none(), "the reveal mark is absent with hide_first={hide_first}");
    }
}

#[trial]
fn a_headless_group_has_no_reveal_mark_in_either_builder_order() {
    for hide_first in [true, false] {
        let mut fixture = Fixture::new(move |ui| {
            let title = PanelTitle::new(PanelKey::new(1), "Color");
            let group = DockGroup::new(1usize, Titles::from_content(vec![title.clone()]), title.key);
            let group = if hide_first { group.tabs_hidden(true).headless() } else { group.headless().tabs_hidden(true) };
            group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(240.0, 200.0)), |ui, _| {
                Button::new("Body button").show(ui);
            });
        });
        fixture.settle();
        assert!(fixture.by_label("Body button").is_some(), "the body shows with hide_first={hide_first}");
        assert!(fixture.by_label("Show Tabs").is_none(), "the reveal mark is absent with hide_first={hide_first}");
    }
}

/// The top of the body's button in a group that `with` changes: under the header, or at the group's own top.
fn body_top(with: impl Fn(DockGroup<'static, usize>) -> DockGroup<'static, usize> + 'static) -> Option<f32> {
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Color")];
    let mut fixture = Fixture::new(move |ui| {
        let group = with(DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key));
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(240.0, 200.0)), |ui, _| {
            Button::new("Body button").show(ui);
        });
    });
    fixture.settle();
    fixture.by_label("Body button").map(|button| button.rect.top())
}

/// The last `tabs_hidden` counts: a group hidden and then shown has its header back, and one hidden before its titled
/// header or its tab look is set stays hidden.
#[trial]
fn a_group_whose_tabs_are_shown_after_hiding_them_has_its_header() {
    let shown = body_top(|group| group);
    let hidden = body_top(|group| group.tabs_hidden(true));
    assert!(hidden.is_some() && hidden < shown, "the body takes the header's room: {hidden:?}, {shown:?}");
    assert_eq!(body_top(|group| group.tabs_hidden(true).tabs_hidden(false)), shown, "the header is back");
    assert_eq!(body_top(|group| group.tabs_hidden(true).titled()), hidden, "a titled header stays hidden");
    assert_eq!(body_top(|group| group.tabs_hidden(true).tab_look(PanelTabLook::Pill)), hidden, "a look brings no header");
}

// A panel's count follows its name on its tab and in the tab's name; the shown panel's caption sits in the header
// under the tabs and above the body, and goes when another panel of the group is shown.
#[trial]
fn the_shown_panels_caption_sits_under_the_tabs_and_its_count_names_its_tab() {
    let shown = Rc::new(Cell::new(0usize));
    let picked = Rc::clone(&shown);
    let panels = vec![
        PanelTitle::new(PanelKey::new(1), "Comments").count(Some(3)).caption(Some("2 replies".into())),
        PanelTitle::new(PanelKey::new(2), "Pages").count(Some(9)),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[picked.get()].key);
        let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)), |ui, _| {
            Button::new("Body button").show(ui);
        });
        if let Some(key) = out.output.picked {
            picked.set(panels.iter().position(|panel| panel.key == key).unwrap_or(0));
        }
    });
    fixture.settle();
    let Some(tab) = fixture.by_label("Comments, 3") else { panic!("the tab is named with its count") };
    let Some(caption) = fixture.by_label("2 replies") else { panic!("the shown panel's caption shows") };
    let Some(body) = fixture.by_label("Body button") else { panic!("the body shows") };
    assert!(caption.rect.top() >= tab.rect.bottom() - 0.5, "the caption {:?} is under the tab {:?}", caption.rect, tab.rect);
    assert!(body.rect.top() >= caption.rect.bottom() - 0.5, "the body {:?} is under the caption {:?}", body.rect, caption.rect);
    let Some(pages) = fixture.by_label("Pages, 9") else { panic!("the other tab is named with its count") };
    fixture.click(&pages).settle();
    assert_eq!(shown.get(), 1, "the click shows Pages");
    assert!(fixture.by_label("2 replies").is_none(), "Comments' caption goes with it");
}

// A host that keeps its shown panel when another tab is picked by assistive technology gets the pick and shows its
// own panel again: the tab row shows the pick in the pass it took it and then the host's panel, not that pass's rows
// replayed while the row's props stay the same.
#[trial]
fn a_pick_the_host_keeps_out_leaves_the_shown_panels_tab_selected() {
    use craft_ui::testing::focus::AccessActionKind;
    let picks = Rc::new(Cell::new(0usize));
    let counted = Rc::clone(&picks);
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Layers"), PanelTitle::new(PanelKey::new(2), "Channels")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key);
        let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |_, _| ());
        if out.output.picked.is_some() {
            counted.set(counted.get() + 1);
        }
    });
    // The rows a replay shows are what this checks, so no audit run stands in for the replays.
    craft_ui::testing::audit_replays(fixture.ctx(), false);
    fixture.settle();
    let Some(channels) = fixture.by_label("Channels") else { panic!("the Channels tab shows") };
    fixture.access(AccessActionKind::Click, &channels).settle().idle(3);
    assert!(picks.get() > 0, "the click picks Channels");
    let selected = |fixture: &Fixture, label: &str| fixture.by_label(label).and_then(|tab| fixture.tree().selected_of(tab.node));
    assert_eq!(selected(&fixture, "Layers"), Some(true), "the host kept Layers, so its tab is the selected one");
    assert_ne!(selected(&fixture, "Channels"), Some(true), "the picked tab the host did not show is not selected");
}

// Beside pill and block tabs (VectorCraft's) and underlined tabs (FilmCraft's) the panel menu button stands in the
// strip's middle, level with the shown tab's middle; beside plain tabs it keeps to the strip's top.
#[trial]
fn the_panel_menu_button_stands_level_with_pill_block_and_underlined_tabs() {
    use craft_ui::menu::PanelRow;
    use craft_ui::tabs::PanelTabLook;
    let middles = |look: PanelTabLook| {
        let panels = vec![PanelTitle::new(PanelKey::new(1), "Layers"), PanelTitle::new(PanelKey::new(2), "Pages")];
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(Vec::<PanelRow>::new).tab_look(look);
            let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)), |_, _| ());
        });
        fixture.settle();
        let Some(tab) = fixture.by_label("Layers") else { panic!("the shown tab shows") };
        let Some(menu) = fixture.by_label("Panel Menu") else { panic!("the panel menu button shows") };
        (tab.rect.center().y, menu.rect)
    };
    let (_, plain) = middles(PanelTabLook::Plain);
    for look in [PanelTabLook::Pill, PanelTabLook::PillCaption, PanelTabLook::Block, PanelTabLook::Underline] {
        let (tab, menu) = middles(look);
        assert!((menu.center().y - tab).abs() <= 0.5, "beside {look:?} tabs the menu button {menu:?} is level with the tab's middle {tab}");
        assert!(menu.top() > plain.top() + 0.5, "beside plain tabs the button {plain:?} keeps to the strip's top, above {menu:?}");
    }
}

// A titled group shows the shown panel's name as a heading with its count and a close button, not a tab strip: the
// panel's name is not cut to a tab's width, and the close button closes the shown panel. Each title is a tab (L-224),
// the shown panel's the group's stop (L-233).
#[trial]
fn a_titled_group_shows_the_panel_title_and_a_close_button_instead_of_tabs() {
    let closed = Rc::new(Cell::new(false));
    let seen = Rc::clone(&closed);
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Accessibility Checker").closable(true), PanelTitle::new(PanelKey::new(2), "Pages")];
    let mut fixture = Fixture::new(move |ui| {
        let out = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).titled().closable().show_at(
            ui,
            Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)),
            |ui, _| {
                Button::new("Body button").show(ui);
            },
        );
        if out.output.closed.contains(&panels[0].key) {
            seen.set(true);
        }
    });
    fixture.settle();
    let title = fixture
        .by_role(craft_ui::contract::Role::TAB)
        .into_iter()
        .find(|node| fixture.tree().name_of(node.node) == Some("Accessibility Checker"))
        .expect("the title shows whole");
    assert!(title.rect.left() > 10.0, "the title clears the panel edge");
    // The other panel's title is a tab after the shown panel's (L-224), not a strip's tab cut to a tab's width.
    let other = fixture.by_label("Pages").expect("the other panel's title shows");
    assert!(other.rect.left() >= title.rect.right(), "the other panel's title follows the shown panel's whole title");
    let Some(close) = fixture.by_label("Close Accessibility Checker") else { panic!("a close button shows") };
    fixture.click(&close).settle();
    assert!(closed.get(), "it closes the shown panel");
}

/// The tab node named `name`: a titled header's panel title, whose pane shares its name.
fn title_tab(fixture: &Fixture, name: &str) -> Option<craft_ui::testing::Target> {
    fixture.by_role(craft_ui::contract::Role::TAB).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(name))
}

// A centered heading's title is its group's stop, as a titled header's is (L-251): a group that takes focus puts it on
// the title, not on the drag band, which only drags.
#[trial]
fn a_centered_group_that_takes_focus_puts_it_on_its_title() {
    let key = PanelKey::new(1);
    let mut fixture = Fixture::new(move |ui| {
        let panels = Titles::from_content(vec![PanelTitle::new(key, "Pages")]);
        DockGroup::new(1usize, panels, key).centered_title().menu(panel_rows).take_focus().show_at(
            ui,
            Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 240.0)),
            |ui, _| {
                Button::new("Body action").show(ui);
            },
        );
    });
    fixture.settle();
    let title = title_tab(&fixture, "Pages").expect("the heading's title is a tab");
    assert_eq!(fixture.tree().focused_key(), title.node, "the group's focus lands on its title");
}

#[trial]
fn tab_follows_the_centered_headers_controls_in_reading_order() {
    use craft_ui::runtime::env::Direction;
    use egui::{Key, Modifiers};

    for direction in [Direction::Ltr, Direction::Rtl] {
        for menu_at_start in [false, true] {
            let key = PanelKey::new(1);
            let mut fixture = Fixture::new(move |ui| {
                let panels = Titles::from_content(vec![PanelTitle::new(key, "Pages").closable(true)]);
                DockGroup::new(1usize, panels, key)
                    .centered_title()
                    .closable()
                    .menu(panel_rows)
                    .menu_at_start(menu_at_start)
                    .extra(|ui, _| {
                        Button::new("Filter").show(ui);
                    })
                    .show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 240.0)), |ui, _| {
                        Button::new("Body action").show(ui);
                    });
            });
            fixture.direction(direction).settle();

            // The heading's title is the group's stop, and the drag band is none (L-251).
            let order = if menu_at_start {
                ["Panel Menu", "Filter", "Pages", "Close Pages", "Body action"]
            } else {
                ["Filter", "Pages", "Panel Menu", "Close Pages", "Body action"]
            };
            let stops = order.map(|name| {
                let found = if name == "Pages" { title_tab(&fixture, name) } else { fixture.by_label(name) };
                found.unwrap_or_else(|| panic!("missing focus stop {name}"))
            });
            let reading_x = |rect: Rect| if direction.is_rtl() { -rect.center().x } else { rect.center().x };
            assert!(stops[..4].windows(2).all(|pair| reading_x(pair[0].rect) < reading_x(pair[1].rect)));
            for (name, stop) in order.iter().zip(&stops) {
                fixture.key(Key::Tab, Modifiers::NONE).idle(1);
                assert_eq!(fixture.tree().focused_key(), stop.node, "Tab should reach {name} ({direction:?}, menu at start: {menu_at_start})");
            }
            for (name, stop) in order[..4].iter().zip(&stops[..4]).rev() {
                fixture.key(Key::Tab, Modifiers::SHIFT).idle(1);
                assert_eq!(fixture.tree().focused_key(), stop.node, "Shift+Tab should reach {name} ({direction:?}, menu at start: {menu_at_start})");
            }
        }
    }
}

#[trial]
fn accesskit_reads_centered_header_parts_from_start_to_end() {
    use craft_ui::contract::Role;
    use craft_ui::runtime::env::Direction;

    for direction in [Direction::Ltr, Direction::Rtl] {
        for menu_at_start in [false, true] {
            let key = PanelKey::new(1);
            let mut fixture = Fixture::new(move |ui| {
                let panels = Titles::from_content(vec![PanelTitle::new(key, "Pages").closable(true)]);
                DockGroup::new(1usize, panels, key).centered_title().closable().menu(panel_rows).menu_at_start(menu_at_start).show_at(
                    ui,
                    Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 240.0)),
                    |_, _| (),
                );
            });
            fixture.direction(direction).settle();

            let expected =
                if menu_at_start { ["Panel Menu", "Move tab group", "Close Pages"] } else { ["Move tab group", "Panel Menu", "Close Pages"] };
            let pane =
                fixture.by_role(Role::TAB_PANEL).into_iter().find(|pane| fixture.tree().name_of(pane.node) == Some("Pages")).expect("the Pages pane");
            let buttons = fixture.by_role(Role::BUTTON).into_iter().map(|button| button.node).collect::<Vec<_>>();
            let tree = fixture.tree();
            let names = tree
                .seen_children_of(pane.node)
                .into_iter()
                .filter(|node| buttons.contains(node))
                .filter_map(|node| tree.name_of(node))
                .collect::<Vec<_>>();
            assert_eq!(names, expected, "{direction:?}, menu at start: {menu_at_start}");
        }
    }
}

#[trial]
fn a_centered_heading_moves_below_controls_when_its_title_alone_would_fit() {
    use craft_ui::contract::Role;
    use craft_ui::docking::PanelDocument;

    let key = PanelKey::new(1);
    for (remaining, below) in [(42.0, true), (180.0, false)] {
        let mut fixture = Fixture::new(move |ui| {
            let panels = Titles::from_content(vec![
                PanelTitle::new(key, "Pages").closable(true).documents(vec![PanelDocument::new(1, "Review.pdf").shown(true)]).count(Some(12)),
            ]);
            DockGroup::new(1usize, panels, key)
                .centered_title()
                .closable()
                .menu(panel_rows)
                .extra(move |ui, _| {
                    Button::new("Filter").show(ui);
                    ui.add_space(ui.available_width() - remaining);
                })
                .show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 240.0)), |ui, _| {
                    Button::new("Body action").show(ui);
                });
        });
        fixture.settle();

        // The panel's title is a tab (L-251); the document and the count are labels.
        let label = |name| {
            let role = if name == "Pages" { Role::TAB } else { Role::LABEL };
            fixture.by_role(role).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(name)).expect(name).rect
        };
        let filter = fixture.by_label("Filter").expect("the host control").rect;
        let body = fixture.by_label("Body action").expect("the panel body").rect;
        for name in ["Pages", "Review.pdf", "12"] {
            let text = label(name);
            assert!(text.is_positive() && text.bottom() <= body.top(), "the header has room to show {name}");
            assert_eq!(text.top() >= filter.bottom(), below, "{name} at {text:?}, Filter at {filter:?}, with {remaining}pt on the first line");
            assert!(fixture.texts().iter().any(|run| run.text == name && !run.elided), "{name} is shown in full");
        }
        assert!(label("Pages").right() < label("Review.pdf").left() && label("Review.pdf").right() < label("12").left());
    }
}

#[trial]
fn a_centered_header_keeps_its_panel_name_when_host_controls_fill_the_line() {
    use craft_ui::contract::Role;
    use craft_ui::layout_components::Row;
    use craft_ui::runtime::env::Direction;

    const TITLE: &str = "Accessibility Checker";
    let key = PanelKey::new(1);
    let group = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(210.0, 240.0));
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = Fixture::new(move |ui| {
            let panels = Titles::from_content(vec![PanelTitle::new(key, TITLE).closable(true)]);
            DockGroup::new(1usize, panels, key)
                .centered_title()
                .closable()
                .menu(panel_rows)
                .extra(|ui, _| {
                    Row::new().fill_width().show(ui, |ui, _| {
                        Button::new("Filter").show(ui);
                    });
                })
                .show_at(ui, group, |ui, _| {
                    Button::new("Body action").show(ui);
                });
        });
        fixture.direction(direction).settle();

        let named = |role| {
            fixture.by_role(role).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(TITLE)).expect("the panel has its full name")
        };
        let pane = named(Role::TAB_PANEL).rect;
        // The panel's title is a tab (L-251).
        let title = named(Role::TAB).rect;
        assert!(title.is_positive() && pane.contains_rect(title), "the title has room inside the panel");
        assert!(fixture.texts().iter().any(|run| run.text == TITLE && !run.elided), "the full name is visible on the second line");
        for label in ["Filter", "Move tab group", "Panel Menu", "Close Accessibility Checker"] {
            let control = fixture.by_label(label).expect(label).rect;
            assert!(control.bottom() <= title.top(), "the title is below {label}");
        }
        let body = fixture.by_label("Body action").expect("the panel body is still available").rect;
        assert!(title.bottom() <= body.top(), "the title is above the panel body");
    }
}

// A floating window of a quick-action strip is a bare grip on top: no menu, float or close action, and no column
// arrow, as production's floating toolbar is a rounded strip with grip dots.
#[trial]
fn a_grip_window_shows_a_grip_and_no_title_actions() {
    use craft_ui::docking::{FloatingGroup, WindowColumn};
    let grip = Rc::new(Cell::new(false));
    let seen = Rc::clone(&grip);
    let mut fixture = Fixture::new(move |ui| {
        let group = FloatingGroup::new("Quick tools", Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(60.0, 200.0)))
            .column(WindowColumn::expanded(craft_behavior::dock::DockEdge::Start))
            .grip(seen.get());
        let _ = group.show_group(ui, |ui, _| {
            Button::new("Select").show(ui);
        });
    });
    fixture.settle();
    let actions = |fixture: &Fixture| ["Close", "Panel Menu", "Float"].iter().filter(|name| fixture.by_label(name).is_some()).count();
    assert!(actions(&fixture) > 0, "an ordinary floating window shows its title actions");
    grip.set(true);
    fixture.settle();
    assert_eq!(actions(&fixture), 0, "a grip window shows none");
    assert!(fixture.by_label("Select").is_some(), "the body stays");
}

// A grip title row draws no rule under it, so the window keeps no band for one: its body starts the rule's width
// (a point or more) higher than an ordinary window's, whose rule takes a band of its own.
#[trial]
fn a_grip_window_keeps_no_band_for_a_title_rule() {
    use craft_ui::docking::{FloatingGroup, WindowColumn};
    let body_top = |grip: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let group = FloatingGroup::new("Quick tools", Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(120.0, 200.0)))
                .column(WindowColumn::expanded(craft_behavior::dock::DockEdge::Start))
                .grip(grip);
            let _ = group.show_group(ui, |ui, _| {
                Button::new("Select").show(ui);
            });
        });
        fixture.settle();
        fixture.by_label("Select").map_or(f32::NAN, |button| button.rect.top())
    };
    let (ruled, grip) = (body_top(false), body_top(true));
    assert!(ruled - grip >= 0.5, "the grip window's body ({grip}) starts above the ruled window's ({ruled})");
}

// A compact title row is one band with Close and the column's double arrow, and no rule under it. While the band has
// room, the grip mark stands before Close: the three stand side by side above the body, and the body starts the rule's
// width higher than an ordinary window's. A band that Close and the double arrow fill shows no grip mark.
#[trial]
fn a_compact_window_shows_its_grip_close_and_arrow_on_one_band_with_no_rule() {
    use craft_ui::docking::{FloatingGroup, WindowColumn};
    let shown = |compact: bool, width: f32| {
        let mut fixture = Fixture::new(move |ui| {
            let group = FloatingGroup::new("Quick tools", Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0)))
                .column(WindowColumn::expanded(craft_behavior::dock::DockEdge::Start))
                .compact(compact);
            let _ = group.show_group(ui, |ui, _| {
                Button::new("Select").show(ui);
            });
        });
        fixture.settle();
        let rect = |name: &str| fixture.by_label(name).map(|node| node.rect);
        (rect("Move panel window"), rect("Close"), rect("Collapse column to icons"), rect("Select"))
    };
    let (grip, close, arrow, body) = shown(true, 160.0);
    let (close, arrow, body) = (close.expect("the band shows Close"), arrow.expect("and the double arrow"), body.expect("and the body"));
    let grip = grip.expect("the band shows the grip mark");
    for (part, rect) in [("the grip mark", grip), ("Close", close), ("the double arrow", arrow)] {
        assert!(rect.bottom() <= body.top(), "{part} ({rect:?}) stands above the body ({body:?})");
        assert!(rect.min.y < close.max.y && close.min.y < rect.max.y, "{part} ({rect:?}) shares the band's line with Close ({close:?})");
    }
    assert!(grip.right() <= close.left() && close.right() <= arrow.left(), "the grip mark, Close and the arrow read in that order");
    let (none, _, ruled_arrow, ruled) = shown(false, 160.0);
    assert!(none.is_none() && ruled_arrow.is_some(), "an ordinary title row shows no grip mark and keeps its arrow");
    let ruled = ruled.expect("the ordinary window shows its body");
    assert!(ruled.top() - body.top() >= 0.5, "the compact window's body ({body:?}) starts above the ruled window's ({ruled:?})");
    let (narrow, close, arrow, _) = shown(true, 40.0);
    let (close, arrow) = (close.expect("a narrow band shows Close"), arrow.expect("and the double arrow"));
    assert!(narrow.is_none(), "a band that Close ({close:?}) and the double arrow ({arrow:?}) fill shows no grip mark");
}

// A floating window's resize grips are named, so assistive technology and automation address them: each edge and
// corner the window declares is one node.
#[trial]
fn a_floating_window_names_each_resize_grip() {
    use craft_ui::contract::Role;
    use craft_ui::docking::FloatingGroup;
    let mut fixture = Fixture::new(move |ui| {
        let group = FloatingGroup::new("Quick tools", Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(120.0, 200.0)));
        let _ = group.show_group(ui, |ui, _| {
            Button::new("Select").show(ui);
        });
    });
    fixture.settle();
    let grips = fixture.by_role(Role::SPLITTER);
    assert!(grips.len() >= 4, "a resizable window declares a grip on each edge");
    for grip in &grips {
        assert_eq!(craft_ui::testing::access::name(fixture.tree(), grip.node), Some("Resize panel window"), "every grip is named");
    }
}

// A toolbar's marked grip is a handle (photocraft#16467): the grab cursor over it and grabbing while it is held, as
// the grips of a collapsed column show. An unmarked band and a grip that does not move keep the plain arrow.
#[trial]
fn a_marked_grip_shows_the_grab_cursor() {
    let strip = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(60.0, 16.0));
    for (ticks, movable) in [(true, true), (false, true), (true, false)] {
        let mut frames = Frames::new();
        let mut show = |ui: &mut egui::Ui| {
            GroupGrip::new(DragUnit::Group(1usize), PanelKey::new(1)).ticks(ticks).movable(movable).show_at(ui, strip);
        };
        frames.frame(vec![], &mut show);
        frames.frame(vec![pointer::moved(strip.center())], &mut show);
        frames.frame(vec![], &mut show);
        let (over, held) = if ticks && movable {
            (egui::CursorIcon::Grab, egui::CursorIcon::Grabbing)
        } else {
            (egui::CursorIcon::Default, egui::CursorIcon::Default)
        };
        assert_eq!(frames.cursor_icon(), over, "over the grip (ticks {ticks}, movable {movable})");
        frames.frame(vec![pointer::press(strip.center())], &mut show);
        frames.frame(vec![], &mut show);
        assert_eq!(frames.cursor_icon(), held, "the grip held (ticks {ticks}, movable {movable})");
    }
}

// A panel's toggle command marks its tab (the marker dot) as it marks the panel's rail button. The marks resolve
// outside the memoized tab row and join its key, so a mark that comes or goes repaints the settled row.
#[trial]
fn a_tab_mark_change_repaints_the_tab_row() {
    use craft_ui::runtime::commands::{CommandRef, CommandState, EditCommands};
    let command: CommandRef = EditCommands::Undo.into();
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Brushes").command(Some(command.clone())), PanelTitle::new(PanelKey::new(2), "Swatches")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[1].key);
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 200.0)), |_, _| {});
    });
    let width = |fixture: &mut Fixture| fixture.by_label("Brushes").map_or(0.0, |tab| tab.rect.width());
    fixture.settle();
    let plain = width(&mut fixture);
    fixture.command_state(command.clone(), CommandState::new().checked(false).marked(true)).settle();
    let marked = width(&mut fixture);
    assert!(marked > plain, "the mark's dot widens the settled tab: {plain} then {marked}");
    fixture.command_state(command, CommandState::new().checked(false)).settle();
    let cleared = width(&mut fixture);
    assert!((cleared - plain).abs() < 0.5, "the tab loses its dot again: {plain} then {cleared}");
}

// A click on an app's own egui widget in a group's body (a raw text field) is the widget's, not a press on the
// group's empty body: the group reads no surface press, so its stop does not take the focus, and the field keeps
// egui's focus and takes typing. A press on the body's empty room still focuses the group's panel.
#[trial]
fn a_click_on_an_app_field_in_the_body_keeps_its_focus() {
    use std::cell::RefCell;
    let text = Rc::new(RefCell::new(String::new()));
    let field = Rc::new(Cell::new(None::<(egui::Id, Rect)>));
    let surface = Rc::new(Cell::new(false));
    let (typed, shown, pressed) = (Rc::clone(&text), Rc::clone(&field), Rc::clone(&surface));
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Color")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key);
        let (typed, shown, pressed) = (Rc::clone(&typed), Rc::clone(&shown), Rc::clone(&pressed));
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)), move |ui, cx| {
            pressed.set(pressed.get() || cx.surface_pressed());
            let response = egui::TextEdit::singleline(&mut *typed.borrow_mut()).desired_width(120.0).show(ui).response;
            shown.set(Some((response.id, response.rect)));
        });
    });
    fixture.settle();
    let Some((field_id, field_rect)) = field.get() else { panic!("the body shows the app's field") };
    let empty = Pos2::new(field_rect.center().x, field_rect.bottom() + 80.0);

    // Typing a character at a time with a click before each. The clicks are a second apart, so egui sees no double
    // click (which would select the word).
    for (clicks, typed) in ["a", "1"].into_iter().enumerate() {
        fixture.advance(1.0).click_at(field_rect.center()).settle();
        assert!(!surface.get(), "click {clicks} on the field is no press on the group's empty body");
        assert_eq!(fixture.focused(), Some(field_id), "click {clicks} leaves egui's focus on the app's field");
        fixture.type_text(typed).settle();
    }
    let on_field = fixture.focused_stop();
    assert!(text.borrow().contains("a1"), "the field takes the typing after each click: {:?}", text.borrow());

    fixture.click_at(empty).settle();
    let group_stop = fixture.focused_stop();
    assert!(surface.get(), "a press on the empty body is the group's surface press");
    assert!(group_stop.is_some() && fixture.focused() != Some(field_id), "a press on the empty body focuses the group's panel");
    assert_ne!(on_field, group_stop, "the clicks on the field left the group's stop unfocused");
}

/// A header tool's menu, picked with the pointer, leaves the focus in the panel's body, where the keys after the pick
/// go; opened and picked by keyboard from the tool, it gives the focus back to the tool.
#[trial]
fn a_header_tools_pointer_pick_leaves_the_focus_in_the_panel() {
    use craft_ui::contract::Trigger;
    use craft_ui::menu::{Menu, MenuItem};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use egui::{Key, Modifiers};
    let (picks, ids) = (Rc::new(Cell::new(0)), Rc::new(Cell::new((None, None))));
    let (picked, shown) = (Rc::clone(&picks), Rc::clone(&ids));
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Notes")];
    let mut fixture = Fixture::new(move |ui| {
        let (picked, shown, in_body) = (Rc::clone(&picked), Rc::clone(&shown), Rc::clone(&shown));
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).extra(move |ui, _| {
            let opener = Button::new("Tools").show(ui);
            shown.set((Some(opener.id), shown.get().1));
            Menu::new("Note tools").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
                if MenuItem::new("Transpose").show(ui).ran {
                    picked.set(picked.get() + 1);
                }
            });
        });
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(320.0, 240.0)), move |ui, _| {
            in_body.set((in_body.get().0, Some(Button::new("Grid").show(ui).id)));
        });
    });
    fixture.settle();
    let (Some(tools), Some(grid)) = ids.get() else { panic!("the header shows its tool and the body its grid") };
    let at = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));

    request(fixture.ctx(), FocusTarget::Id(grid));
    fixture.settle();
    let target = at(&fixture, "Tools");
    fixture.click(&target).settle();
    let row = at(&fixture, "Transpose");
    fixture.click(&row).settle();
    assert_eq!(picks.get(), 1, "the pointer picked the row");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(grid), "the pointer pick leaves the focus on the body's grid");

    request(fixture.ctx(), FocusTarget::Id(tools));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_label("Transpose").is_some(), "Enter on the tool opens its menu");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(picks.get(), 2, "Enter picked the row");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(tools), "the keyboard pick gives the focus back to the tool");
}

/// Tabs for `panels`, each keyed by its panel and named by `names`, so a group's members name its tabs.
fn tabs_of(panels: &[usize], names: &[&str]) -> Vec<PanelTitle> {
    panels.iter().zip(names).map(|(panel, name)| PanelTitle::new(PanelKey::of(panel), name.to_string())).collect()
}

/// The panel menu's command rows, so the group shows its panel menu button and its menu has rows.
fn panel_rows() -> Vec<craft_ui::menu::PanelRow> {
    use craft_ui::docking::DockCommands;
    use craft_ui::menu::PanelRow;
    use craft_ui::runtime::commands::CommandRef;
    [DockCommands::FloatPanel, DockCommands::FloatGroup].map(|command| PanelRow::Command(CommandRef::from(command))).to_vec()
}

// With `HeaderPlace::End` the host's items follow the tab row, before the panel menu button. Where the tabs at their
// ideal widths leave the room, the items keep their own width, more than their share; where the tabs need the room,
// the items are held to their share of the header's line and the tabs keep the rest. With `Start` they stay before the
// tabs.
#[trial]
fn an_end_placed_header_takes_its_share_only_when_the_tabs_need_the_room() {
    use craft_ui::docking::HeaderPlace;
    let (width, share, own) = (400.0, 0.2, 100.0);
    let placed = |place: HeaderPlace, names: Vec<String>| {
        let item = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&item);
        let keys: Vec<usize> = (1..=names.len()).collect();
        let named: Vec<&str> = names.iter().map(String::as_str).collect();
        let panels = tabs_of(&keys, &named);
        let mut fixture = Fixture::new(move |ui| {
            let seen = Rc::clone(&seen);
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows).header_place(place);
            let group = group.extra(move |ui, _| {
                // The item is `own` wide where its room allows, as a labelled button is, and as wide as its room
                // where the room is narrower.
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(own), 12.0), egui::Sense::hover());
                seen.set(rect);
            });
            let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0)), |_, _| ());
        });
        fixture.settle();
        let tabs: Vec<Rect> = names.iter().filter_map(|name| fixture.by_label(name)).map(|tab| tab.rect).collect();
        let Some(menu) = fixture.by_label("Panel Menu") else { panic!("the panel menu button shows") };
        assert!(!tabs.is_empty(), "the tabs show");
        (item.get(), tabs, menu.rect)
    };
    let few = || vec!["Layers".to_owned(), "Pages".to_owned()];

    let (item, tabs, menu) = placed(HeaderPlace::end(share), few());
    assert_eq!(tabs.len(), 2, "both tabs show");
    assert!(item.width() >= own - 0.5, "with few tabs the end item {item:?} keeps its own {own}-point width");
    assert!(item.width() > share * width, "with few tabs the end item {item:?} takes more than its share {share} of the {width}-point line");
    for tab in &tabs {
        assert!(tab.right() <= item.left() + 0.5, "the tab {tab:?} is before the end items {item:?}");
    }
    assert!(item.right() <= menu.left() + 0.5, "the end items {item:?} are before the panel menu button {menu:?}");

    let many: Vec<String> = (1..=10).map(|at| format!("Panel number {at}")).collect();
    let (item, tabs, menu) = placed(HeaderPlace::end(share), many);
    assert!(item.width() > 0.0, "the end items show beside many tabs: {item:?}");
    assert!(item.width() <= share * width + 0.5, "with many tabs the end items {item:?} take at most {share} of the {width}-point line");
    for tab in &tabs {
        assert!(tab.right() <= item.left() + 0.5, "the tab {tab:?} is before the end items {item:?}");
    }
    assert!(item.right() <= menu.left() + 0.5, "the end items {item:?} are before the panel menu button {menu:?}");

    let (item, tabs, _) = placed(HeaderPlace::Start, few());
    for tab in &tabs {
        assert!(item.right() <= tab.left() + 0.5, "with Start the items {item:?} are before the tab {tab:?}");
    }
}

// A narrow group whose tabs, shrunk to their least, leave less room than a button: the button after the tabs stays whole,
// clear of the tabs and the panel menu button, and takes a click at both of its sides. The tabs overflow instead. The
// widths go from one shown tab to all three, with a share of no room of its own and with a small one, and at each the
// header settles to one pass a frame.
#[trial]
fn an_end_placed_button_takes_clicks_at_every_width_of_a_crowded_header() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    use craft_ui::docking::HeaderPlace;
    let names = ["Transform", "Align", "Pathfinder"];
    // How many tabs a group `width` points wide shows beside its button, once the button's checks hold.
    let shown_at = |place: HeaderPlace, width: u16| {
        let clicks = Rc::new(Cell::new(0usize));
        let counted = Rc::clone(&clicks);
        let panels = tabs_of(&[1, 2, 3], &names);
        let mut fixture = Fixture::new(move |ui| {
            let counted = Rc::clone(&counted);
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[1].key).menu(panel_rows).header_place(place);
            let group = group.extra(move |ui, _| {
                if craft_ui::contract::clicked(&IconButton::new(IconId::new("settings")).label("Next size").show(ui)) {
                    counted.set(counted.get() + 1);
                }
            });
            let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(f32::from(width), 200.0)), |_, _| ());
        });
        fixture.settle();
        let passes: Vec<usize> = (0..4).map(|_| fixture.frame(Vec::new()).passes()).collect();
        assert!(passes.iter().all(|passes| *passes == 1), "at {width} points the settled header's frames each run one pass: {passes:?}");
        let tabs: Vec<Rect> = names.iter().filter_map(|name| fixture.by_label(name)).map(|tab| tab.rect).collect();
        let Some(button) = fixture.by_label("Next size").map(|node| node.rect) else { panic!("the button shows at {width} points") };
        let Some(menu) = fixture.by_label("Panel Menu") else { panic!("the panel menu button shows at {width} points") };
        for tab in &tabs {
            assert!(tab.right() <= button.left() + 0.5, "at {width} points the tab {tab:?} is before the button {button:?}");
        }
        assert!(button.right() <= menu.rect.left() + 0.5, "at {width} points the button {button:?} is before the menu {:?}", menu.rect);
        for x in [button.left() + button.width() * 0.1, button.right() - button.width() * 0.1] {
            let before = clicks.get();
            let at = Pos2::new(x, button.center().y);
            fixture.frame(vec![pointer::moved(at)]);
            fixture.frame(vec![pointer::press(at)]);
            fixture.frame(vec![pointer::release(at)]).settle();
            assert_eq!(clicks.get(), before + 1, "at {width} points the button {button:?} takes the click at {at:?}");
        }
        tabs.len()
    };
    for place in [HeaderPlace::end(0.0), HeaderPlace::end(0.2), HeaderPlace::end_capped(0.0)] {
        let shown: Vec<usize> = (180..=280).step_by(10).map(|width| shown_at(place, width)).collect();
        assert!(shown.first().is_some_and(|narrowest| *narrowest < names.len()), "{place:?}: the narrowest group overflows tabs: {shown:?}");
        assert_eq!(shown.last(), Some(&names.len()), "{place:?}: the widest group shows every tab: {shown:?}");
    }
}

// A button held to one control after the tabs leaves the empty line between them to the tab strip: a double press there
// folds the group and a drag moves it. Tab reaches the tabs first and the button after them.
#[trial]
fn the_line_between_the_tabs_and_a_capped_button_drags_the_group() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    use craft_ui::docking::HeaderPlace;
    let (folds, drags) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
    let (folded, dragged) = (Rc::clone(&folds), Rc::clone(&drags));
    let panels = tabs_of(&[1, 2], &["Align", "Pathfinder"]);
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows);
        let group = group.header_place(HeaderPlace::end_capped(0.0)).extra(|ui, _| {
            IconButton::new(IconId::new("settings")).label("Next size").show(ui);
        });
        let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
        folded.set(folded.get() + usize::from(out.output.toggle_minimized));
        dragged.set(dragged.get() + usize::from(out.output.drag_started));
    });
    fixture.settle();
    let rect = |fixture: &Fixture, name: &str| fixture.by_label(name).map(|node| node.rect).unwrap_or(Rect::NOTHING);
    let (last, button) = (rect(&fixture, "Pathfinder"), rect(&fixture, "Next size"));
    assert!(button.left() - last.right() > button.width(), "the line has empty room between the tab {last:?} and the button {button:?}");
    let between = Pos2::new((last.right() + button.left()) / 2.0, last.center().y);

    let mut reached = Vec::new();
    for _ in 0..4 {
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        reached.extend(fixture.focused().and_then(|id| fixture.tree().name(id).map(str::to_owned)));
    }
    let at = |name: &str| reached.iter().position(|reached| reached == name);
    // The tab strip is one stop, named for its panels.
    let (Some(strip), Some(next)) = (at("Panels"), at("Next size")) else { panic!("Tab reaches the tabs and the button: {reached:?}") };
    assert!(strip < next, "Tab reaches the tabs before the button after them: {reached:?}");

    fixture.frame(vec![pointer::moved(between)]);
    for _ in 0..2 {
        fixture.frame(vec![pointer::press(between)]);
        fixture.frame(vec![pointer::release(between)]);
    }
    fixture.settle();
    assert_eq!(folds.get(), 1, "a double press between the tabs and the button folds the group");
    fixture.drag_at(between, Vec2::new(0.0, 60.0)).settle();
    assert_eq!(drags.get(), 1, "a drag between the tabs and the button moves the group");
}

/// The middle of the room between `item` and the drag band `grip`, on either side of it.
fn between_item_and_band(item: Rect, grip: Rect) -> f32 {
    if item.center().x < grip.center().x { (item.right() + grip.left()) / 2.0 } else { (item.left() + grip.right()) / 2.0 }
}

// The items' room after the tabs drags the group wherever the items leave it empty, as the tab strip's own empty room
// does: beside the drag band when the shown panel has no items, and between the band and a button, which stands beside
// the tabs. A drag from the button is the button's.
#[trial]
fn the_empty_room_of_end_placed_items_drags_the_group() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    use craft_ui::docking::HeaderPlace;
    use craft_ui::runtime::env::Direction;
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (place, item) in [(HeaderPlace::end_capped(0.0), false), (HeaderPlace::end(0.2), false), (HeaderPlace::end(0.2), true)] {
            let case = format!("{place:?}, a button: {item}, {direction:?}");
            let (folds, drags) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
            let (folded, dragged) = (Rc::clone(&folds), Rc::clone(&drags));
            let panels = tabs_of(&[1, 2], &["Align", "Pathfinder"]);
            let mut fixture = Fixture::new(move |ui| {
                let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows).header_place(place);
                let group = group.extra(move |ui, _| {
                    if item {
                        IconButton::new(IconId::new("settings")).label("Next size").show(ui);
                    }
                });
                let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
                folded.set(folded.get() + usize::from(out.output.toggle_minimized));
                dragged.set(dragged.get() + usize::from(out.output.drag_started));
            });
            fixture.direction(direction).settle();
            let rect = |fixture: &Fixture, name: &str| fixture.by_label(name).map(|node| node.rect).unwrap_or(Rect::NOTHING);
            let (last, grip) = (rect(&fixture, "Pathfinder"), rect(&fixture, "Move tab group"));
            let button = rect(&fixture, "Next size");
            // The point beside the band, or halfway from the button to the band.
            let empty = if item {
                assert!(button.is_positive() && !button.intersects(grip), "the button {button:?} shows clear of the band {grip:?} ({case})");
                fixture.drag_at(button.center(), Vec2::new(0.0, 60.0)).settle();
                assert_eq!(drags.get(), 0, "a drag from the button moves no group ({case})");
                between_item_and_band(button, grip)
            } else if direction == Direction::Rtl {
                grip.right() + 12.0
            } else {
                grip.left() - 12.0
            };
            let empty = Pos2::new(empty, last.center().y);
            assert!(
                [last, button, grip].iter().all(|taken| !taken.contains(empty)),
                "{empty:?} is clear of the tab {last:?}, the button {button:?} and the band {grip:?} ({case})"
            );

            fixture.frame(vec![pointer::moved(empty)]);
            for _ in 0..2 {
                fixture.frame(vec![pointer::press(empty)]);
                fixture.frame(vec![pointer::release(empty)]);
            }
            fixture.settle();
            assert_eq!(folds.get(), 1, "a double press on the empty room folds the group ({case})");
            assert!(fixture.focused_stop().is_some(), "a press on the empty room focuses the group's panel ({case})");
            fixture.drag_at(empty, Vec2::new(0.0, 60.0)).settle();
            assert_eq!(drags.get(), 1, "a drag from the empty room moves the group ({case})");
        }
    }
}

// An item that takes no click lies over the items' room, which would take the press beneath it: a disabled button that
// gives its reason, a disabled segment, a button that is a drag source and an app's own egui widget that drags. A double
// press or a drag on one of them is not the group's.
#[trial]
fn a_press_on_an_end_placed_item_that_takes_no_click_is_not_the_groups() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::choice::Segmented;
    use craft_ui::contract::{Bind, DragPreview, Entry, Props as _, TooltipSpec};
    use craft_ui::docking::HeaderPlace;
    for item in ["disabled", "disabled segment", "drag source", "egui"] {
        let (folds, drags) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
        let (folded, dragged) = (Rc::clone(&folds), Rc::clone(&drags));
        let shown = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&shown);
        let panels = tabs_of(&[1, 2], &["Align", "Pathfinder"]);
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows);
            let seen = Rc::clone(&seen);
            let group = group.header_place(HeaderPlace::end(0.2)).extra(move |ui, _| {
                let button = IconButton::new(IconId::new("settings")).label("Next size");
                seen.set(match item {
                    "disabled" => {
                        let tooltip = TooltipSpec::new("Next size").disabled_text("Pick an object first");
                        button.enabled(false).tooltip(tooltip).show(ui).rect
                    }
                    "disabled segment" => {
                        let entries = [Entry::new(0_u8, "A"), Entry::new(1, "B").enabled(false)];
                        let rect = Segmented::new("Sizes", Bind::given(0_u8), &entries).show(ui).response.rect;
                        // The second segment: the last quarter of the strip.
                        Rect::from_min_max(Pos2::new(rect.right() - rect.width() / 4.0, rect.top()), rect.max)
                    }
                    "drag source" => button.drag_source(5_u32, DragPreview::None).show(ui).rect,
                    _ => ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::drag()).0,
                });
            });
            let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
            folded.set(folded.get() + usize::from(out.output.toggle_minimized));
            dragged.set(dragged.get() + usize::from(out.output.drag_started));
        });
        fixture.settle();
        let at = shown.get().center();
        assert!(shown.get().is_positive(), "the item shows ({item})");
        fixture.frame(vec![pointer::moved(at)]);
        for _ in 0..2 {
            fixture.frame(vec![pointer::press(at)]);
            fixture.frame(vec![pointer::release(at)]);
        }
        fixture.settle();
        assert_eq!(folds.get(), 0, "a double press on the item folds no group ({item})");
        fixture.drag_at(at, Vec2::new(0.0, 60.0)).settle();
        assert_eq!(drags.get(), 0, "a drag from the item moves no group ({item})");
    }
}

const HANDLE: PartKey = PartKey::new("handle");

/// A style with no look.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
struct PlainStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// An app's own header item that clicks and passes its drag to the shape under it.
#[derive(craft_ui::contract::Component)]
struct PassingItem {
    #[common]
    common: Common,
}

impl Component for PassingItem {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PassingItemStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(16.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(HANDLE, rect).sense(Sense::CLICK | Sense::PASSES_DRAG).pointer_only("the trial presses it with the pointer");
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

// The items' room gets the drag of an item that clicks and passes its drag, with no press before it. That drag is the
// item's and moves no group, also right after a drag from the empty room moved it.
#[trial]
fn a_drag_an_end_placed_item_passes_on_is_not_the_groups() {
    use craft_ui::contract::Props as _;
    use craft_ui::docking::HeaderPlace;
    let drags = Rc::new(Cell::new(0usize));
    let dragged = Rc::clone(&drags);
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&shown);
    let panels = tabs_of(&[1, 2], &["Align", "Pathfinder"]);
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows);
        let seen = Rc::clone(&seen);
        let group = group.header_place(HeaderPlace::end(0.2)).extra(move |ui, _| {
            seen.set(PassingItem { common: Common::new() }.id_salt("passing").show(ui).rect);
        });
        let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
        dragged.set(dragged.get() + usize::from(out.output.drag_started));
    });
    fixture.settle();
    let (item, grip) = (shown.get(), fixture.by_label("Move tab group").map_or(Rect::NOTHING, |node| node.rect));
    assert!(item.is_positive() && grip.is_positive(), "the item {item:?} and the drag band {grip:?} show");
    let empty = Pos2::new(between_item_and_band(item, grip), item.center().y);
    assert!(!item.contains(empty) && !grip.contains(empty), "{empty:?} is between the item {item:?} and the band {grip:?}");
    fixture.drag_at(empty, Vec2::new(0.0, 60.0)).settle();
    assert_eq!(drags.get(), 1, "a drag from the empty room moves the group");
    fixture.drag_at(item.center(), Vec2::new(0.0, 60.0)).settle();
    assert_eq!(drags.get(), 1, "a drag the item passes on moves no group");
}

// The items' room is on the tabs' line: a press on the caption under the tabs, which is in the header too, neither folds
// nor moves the group.
#[trial]
fn a_press_on_the_caption_under_end_placed_items_is_not_the_groups() {
    use craft_ui::docking::HeaderPlace;
    let (folds, drags) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
    let (folded, dragged) = (Rc::clone(&folds), Rc::clone(&drags));
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Comments").caption(Some("2 replies".into())), PanelTitle::new(PanelKey::new(2), "Pages")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows);
        let group = group.header_place(HeaderPlace::end(0.2)).extra(|_, _| ());
        let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
        folded.set(folded.get() + usize::from(out.output.toggle_minimized));
        dragged.set(dragged.get() + usize::from(out.output.drag_started));
    });
    fixture.settle();
    let Some(caption) = fixture.by_label("2 replies") else { panic!("the shown panel's caption shows") };
    let at = caption.rect.center();
    fixture.frame(vec![pointer::moved(at)]);
    for _ in 0..2 {
        fixture.frame(vec![pointer::press(at)]);
        fixture.frame(vec![pointer::release(at)]);
    }
    fixture.settle();
    assert_eq!(folds.get(), 0, "a double press on the caption folds no group");
    fixture.drag_at(at, Vec2::new(0.0, 60.0)).settle();
    assert_eq!(drags.get(), 0, "a drag from the caption moves no group");
}

// A double press folds the group when both presses go down on the header's empty room, also when one is on the room
// beside the drag band and the other on the band. A click on the last tab or on the host's button and a press right
// beside it fold nothing, and that press counts as the first of the next double press.
#[trial]
fn a_double_press_that_folds_a_group_has_both_presses_in_the_headers_empty_room() {
    use craft_behavior::IconId;
    use craft_theme::Size;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::{Gap, Props as _};
    use craft_ui::docking::HeaderPlace;
    for (control, compact) in [("Pathfinder", false), ("Next size", false), ("Pathfinder", true)] {
        let folds = Rc::new(Cell::new(0usize));
        let folded = Rc::clone(&folds);
        let region_gap = Rc::new(Cell::new(0.0));
        let gap = Rc::clone(&region_gap);
        let panels = tabs_of(&[1, 2], &["Align", "Pathfinder"]);
        let mut fixture = Fixture::new(move |ui| {
            gap.set(Gap::Tight.points(ui));
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows);
            let group = if control == "Next size" {
                group.header_place(HeaderPlace::end(0.2)).extra(|ui, _| {
                    IconButton::new(IconId::new("settings")).label("Next size").show(ui);
                })
            } else {
                group
            };
            let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
            folded.set(folded.get() + usize::from(out.output.toggle_minimized));
        });
        if compact {
            fixture.density(Size::Compact);
        }
        fixture.settle();
        let rect = |name: &str| fixture.by_label(name).map(|node| node.rect).unwrap_or(Rect::NOTHING);
        let (taken, grip) = (rect(control), rect("Move tab group"));
        assert!(grip.left() - taken.right() > 8.0, "the header has room between {control} {taken:?} and the band {grip:?}");
        let at = |x: f32| Pos2::new(x, taken.center().y);
        let (on, beside) = (at(taken.right() - 1.0), at(taken.right() + 1.0));
        let mut rows = vec![
            ("twice in the empty room", vec![beside, beside], 1),
            ("on the control, then beside it", vec![on, beside], 0),
            ("on the control, then twice beside it", vec![on, beside, beside], 1),
        ];
        // The room of the host's items reaches the band. The tabs' own room ends a gap before it.
        if control == "Next size" {
            rows.push(("in the room, then on the band", vec![at(grip.left() - 1.0), at(grip.left() + 1.0)], 1));
        } else if compact {
            let (in_strip, on_band) = (at(grip.left() - region_gap.get() - 0.25), at(grip.left() + 0.25));
            assert!(in_strip.distance(on_band) <= 3.0, "the strip and band presses are close enough for a double click");
            rows.push(("in the tab strip, then on the band", vec![in_strip, on_band], 1));
        }
        for (presses, points, expected) in rows {
            folds.set(0);
            // The pause ends the run of clicks before.
            fixture.advance(1.0).idle(1);
            for point in points {
                fixture.click_at(point);
            }
            fixture.settle();
            assert_eq!(folds.get(), expected, "{presses} ({control})");
        }
    }
}

// A grip reports a double press when the primary button goes down on it twice. A press that follows a click on a button
// or on another grip right beside it, or a click of another button on it, is the first of the next double press.
#[trial]
fn a_double_press_on_a_grip_has_both_presses_on_that_grip() {
    use craft_ui::contract::Props as _;
    type Click = fn(Pos2, bool) -> egui::Event;
    let primary: Click = |at, down| if down { pointer::press(at) } else { pointer::release(at) };
    let at = |x: f32| Rect::from_min_size(Pos2::new(x, 10.0), Vec2::new(60.0, 24.0));
    let (button, grips) = (at(10.0), [at(70.0), at(130.0)]);
    let doubles = Rc::new(Cell::new(0usize));
    let counted = Rc::clone(&doubles);
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Collapse").show_at(ui, button);
        for (group, strip) in (1_u64..).zip(grips) {
            let grip = GroupGrip::new(DragUnit::Group(group), PanelKey::new(group)).label("Move tab group").id_salt(group).show_at(ui, strip);
            counted.set(counted.get() + usize::from(grip.double_pressed));
        }
    });
    fixture.settle();
    // Two points a little way to either side of the start of a grip.
    let around = |grip: Rect| [grip.left_center() - Vec2::new(1.0, 0.0), grip.left_center() + Vec2::new(1.0, 0.0)];
    let ([on_button, on_first], [beside_second, on_second]) = (around(grips[0]), around(grips[1]));
    let rows: [(&str, Click, Pos2, Pos2, usize); 4] = [
        ("twice on the grip", primary, on_first, on_first, 1),
        ("on the button, then on the grip", primary, on_button, on_first, 0),
        ("on one grip, then on the other", primary, beside_second, on_second, 0),
        ("with the middle button, then with the primary one", pointer::middle, on_first, on_first, 0),
    ];
    for (presses, click, first, second, expected) in rows {
        doubles.set(0);
        // The pause ends the run of clicks before.
        fixture.advance(1.0).idle(1);
        fixture.frame(vec![pointer::moved(first), click(first, true)]).frame(vec![click(first, false)]);
        fixture.click_at(second).settle();
        assert_eq!(doubles.get(), expected, "{presses}");
    }
    doubles.set(0);
    fixture.advance(1.0).idle(1).click_at(on_first);
    fixture.advance(1.0).idle(1).click_at(on_button).click_at(on_first).settle();
    assert_eq!(doubles.get(), 0, "a click from an expired run does not pair with a press after a button click");
}

// A titled header reports a double click on the shown panel's title when both presses are on that title. That holds for
// the title of a panel behind too, which the first click brings to the front. A middle click and then a press are none,
// and so are two presses on the titles that one panel has in two groups.
#[trial]
fn a_double_press_on_a_title_has_both_presses_on_that_title() {
    use craft_ui::contract::Props as _;
    let (shown, doubles) = (Rc::new(Cell::new(PanelKey::new(1))), Rc::new(Cell::new(0usize)));
    let view = Rc::new(Cell::new("first view"));
    let (active, counted, in_view) = (Rc::clone(&shown), Rc::clone(&doubles), Rc::clone(&view));
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Tips"), PanelTitle::new(PanelKey::new(2), "Accessibility Checker")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), active.get()).titled().id_salt(in_view.get());
        let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)), |_, _| ());
        if let Some(picked) = out.output.picked {
            active.set(picked);
        }
        counted.set(counted.get() + usize::from(out.output.title_double_pressed));
    });
    fixture.settle();
    let title = |fixture: &Fixture| title_tab(fixture, "Accessibility Checker").expect("the longer title shows").rect;
    // The start of the longer title behind the shorter one, which it covers as well once it is the first.
    let behind = title(&fixture).left_center() + Vec2::new(4.0, 0.0);
    fixture.click_at(behind).click_at(behind).settle();
    assert_eq!(shown.get(), PanelKey::new(2), "the first click shows the panel");
    assert!(title(&fixture).contains(behind), "its title covers the point as the first title too");
    assert_eq!(doubles.get(), 1, "a double click on the title of the panel behind");

    doubles.set(0);
    fixture.advance(1.0).idle(1);
    let at = title(&fixture).center();
    fixture.frame(vec![pointer::moved(at), pointer::middle(at, true)]).frame(vec![pointer::middle(at, false)]);
    fixture.click_at(at).settle();
    assert_eq!(doubles.get(), 0, "a middle click on the title, then a press on it");

    fixture.advance(1.0).idle(1);
    fixture.click_at(at);
    // A group of another view takes the place of the first one and shows the same panel.
    view.set("second view");
    fixture.idle(1);
    fixture.click_at(at);
    assert_eq!(doubles.get(), 0, "a press on the title in one group, then one on it in the other");
    fixture.click_at(at);
    assert_eq!(doubles.get(), 1, "the next press is the second one in that group");
}

// Items with a large share of a crowded header: the drag band narrows for them, and once it has, each frame runs one
// pass at every width. Their room follows the line and the line follows the band, so a band that followed their room
// changed with every frame at the widths where the shrunk tabs start to fit beside one control.
#[trial]
fn a_large_end_share_settles_at_every_width() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    use craft_ui::docking::HeaderPlace;
    for place in [HeaderPlace::end(0.7), HeaderPlace::end_capped(0.7), HeaderPlace::end(1.0)] {
        for width in (160_u16..=280).step_by(8) {
            let panels = tabs_of(&[1, 2, 3], &["Transform", "Align", "Pathfinder"]);
            let mut fixture = Fixture::new(move |ui| {
                let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[1].key).menu(panel_rows).header_place(place);
                let group = group.extra(|ui, _| {
                    IconButton::new(IconId::new("settings")).label("Next size").show(ui);
                });
                let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(f32::from(width), 200.0)), |_, _| ());
            });
            fixture.settle();
            let passes: Vec<usize> = (0..4).map(|_| fixture.frame(Vec::new()).passes()).collect();
            assert!(passes.iter().all(|passes| *passes == 1), "{place:?} at {width} points runs one pass a frame once settled: {passes:?}");
        }
    }
}

// The shown tab with a long count beside an overflow button takes more than both tabs do once they shrink, as the count
// goes first. In a wide group with items of a large share after them, every tab shows, and the drag band keeps the
// width it has without items.
#[trial]
fn short_tabs_beside_a_large_end_share_keep_the_drag_band_whole() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    use craft_ui::docking::HeaderPlace;
    use craft_ui::tabs::PanelTabLook;
    let band = |place: Option<HeaderPlace>| {
        let panels = vec![PanelTitle::new(PanelKey::new(1), "A").count(Some(1_000_000)), PanelTitle::new(PanelKey::new(2), "B")];
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows);
            let mut group = group.tab_look(PanelTabLook::Underline);
            if let Some(place) = place {
                group = group.header_place(place).extra(|ui, _| {
                    IconButton::new(IconId::new("settings")).label("Next size").show(ui);
                });
            }
            let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
        });
        fixture.settle();
        assert!(fixture.by_label("B").is_some_and(|node| node.rect.is_positive()), "the last tab shows ({place:?})");
        fixture.by_label("Move tab group").map_or(0.0, |node| node.rect.width())
    };
    let whole = band(None);
    assert!(whole > 0.0, "the drag band shows");
    for place in [HeaderPlace::end(0.7), HeaderPlace::end_capped(0.7), HeaderPlace::end(1.0)] {
        assert!((band(Some(place)) - whole).abs() < 0.5, "the drag band beside {place:?} is as wide as without items");
    }
}

// With `HeaderShare::Always` (`HeaderPlace::end_capped`) the end items are held to their share even where the few tabs
// leave the room, so wide items are cut to their share and the tabs keep the rest of the line.
#[trial]
fn a_capped_end_placed_header_keeps_to_its_share_with_few_tabs() {
    use craft_ui::docking::HeaderPlace;
    let (width, share, own) = (400.0, 0.2, 200.0);
    let item = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&item);
    let panels = tabs_of(&[1, 2], &["Layers", "Pages"]);
    let mut fixture = Fixture::new(move |ui| {
        let seen = Rc::clone(&seen);
        let group =
            DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows).header_place(HeaderPlace::end_capped(share));
        let group = group.extra(move |ui, _| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(own), 12.0), egui::Sense::hover());
            seen.set(rect);
        });
        let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0)), |_, _| ());
    });
    fixture.settle();
    let item = item.get();
    let tabs: Vec<Rect> = ["Layers", "Pages"].iter().filter_map(|name| fixture.by_label(name)).map(|tab| tab.rect).collect();
    let Some(menu) = fixture.by_label("Panel Menu").map(|menu| menu.rect) else { panic!("the panel menu button shows") };
    assert_eq!(tabs.len(), 2, "both tabs show");
    assert!(item.width() > 0.0, "the end items show: {item:?}");
    assert!(item.width() < own, "the capped end item {item:?} is cut below its own {own}-point width");
    assert!(item.width() <= share * width + 0.5, "the capped end item {item:?} takes at most {share} of the {width}-point line");
    for tab in &tabs {
        assert!(tab.right() <= item.left() + 0.5, "the tab {tab:?} is before the end items {item:?}");
    }
    assert!(item.right() <= menu.left() + 0.5, "the end items {item:?} are before the panel menu button {menu:?}");
}

// The tools may precede a row of titled tabs. Moving them leaves both title targets and the panel menu in reach.
#[trial]
fn a_capped_start_keeps_both_title_targets_beside_the_tools() {
    use craft_ui::docking::HeaderPlace;
    let placed = |place| {
        let [first, second] = ["The first long document title", "A second long document title"];
        let panels = tabs_of(&[1, 2], &[first, second]);
        let picked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&picked);
        let mut fixture = Fixture::new(move |ui| {
            let group =
                DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).titled().menu(panel_rows).header_place(place).extra(
                    |ui, _| {
                        Button::new("Draw").show(ui);
                    },
                );
            let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(480.0, 200.0)), |_, _| ());
            if out.output.picked == Some(panels[1].key) {
                seen.set(true);
            }
        });
        fixture.in_room(craft_ui::testing::Room::Window).settle();
        let Some(draw) = fixture.by_label("Draw") else { panic!("the tool shows for {place:?}") };
        let Some(active) = title_tab(&fixture, first) else { panic!("the active title keeps its name") };
        let Some(other) = title_tab(&fixture, second) else { panic!("the other title keeps its name") };
        let Some(menu) = fixture.by_label("Panel Menu") else { panic!("the panel menu shows") };
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).idle(1);
        assert_eq!(fixture.tree().focused_key(), active.node, "the active title remains the first focus stop");
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).idle(1);
        assert_eq!(fixture.tree().focused_key(), draw.node, "the tool follows the title for keyboard navigation");
        fixture.click(&other).settle();
        assert!(picked.get(), "the other title still picks its panel");
        (draw.rect, active.rect, other.rect, menu.rect)
    };
    let (_, before, behind, _) = placed(HeaderPlace::end_capped(0.6));
    let (draw, active, other, menu) = placed(HeaderPlace::start_capped(0.6));
    assert!(draw.is_positive() && draw.right() <= active.left() && active.right() <= other.left() && other.right() <= menu.left());
    assert!(draw.y_range().contains(active.center().y), "the titles stay beside the tools");
    assert!(active.width() >= before.width() - 0.5 && other.width() >= behind.width() - 0.5, "both titles keep their room");
}

// A narrow group whose end items want more than the line: the tabs shrink before any overflows, the items giving up the
// part of their share the shrunk tabs need, so both tabs show (LoopCraft's tiled column, the playlist's tools after its
// tabs).
#[trial]
fn an_end_placed_header_shrinks_its_tabs_before_they_overflow() {
    use craft_ui::docking::HeaderPlace;
    let (names, share) = (["Playlist", "Piano roll"], 0.7);
    let item = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&item);
    let panels = tabs_of(&[1, 2], &names);
    let mut fixture = Fixture::new(move |ui| {
        let seen = Rc::clone(&seen);
        let group =
            DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows).header_place(HeaderPlace::end(share));
        // The items take all the room they are given, as a row of tools wider than the line does.
        let group = group.extra(move |ui, _| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), egui::Sense::hover());
            seen.set(rect);
        });
        // A line where the tabs at their ideal widths need more than the items' share leaves them.
        let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 300.0)), |_, _| ());
    });
    fixture.settle();
    let tabs: Vec<Rect> = names.iter().filter_map(|name| fixture.by_label(name)).map(|tab| tab.rect).collect();
    assert_eq!(tabs.len(), names.len(), "both tabs show, shrunk, with none in the overflow menu");
    let item = item.get();
    assert!(item.width() > 0.0, "the end items still show: {item:?}");
    for tab in &tabs {
        assert!(tab.right() <= item.left() + 0.5, "the tab {tab:?} is before the end items {item:?}");
    }
}

// A header whose end items fill their share settles: once it has, each frame runs one pass, as a frame with nothing
// new does, whether the items are held to their share always or only where the tabs need the room.
#[trial]
fn an_end_placed_header_settles() {
    use craft_ui::docking::HeaderPlace;
    for place in [HeaderPlace::end_capped(0.5), HeaderPlace::end(0.5)] {
        let panels = tabs_of(&[1, 2], &["Layers", "Pages"]);
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows).header_place(place);
            // The items take all the room they are given, as a strip of tabs aligned to its end does.
            let group = group.extra(|ui, _| {
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), egui::Sense::hover());
            });
            let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 200.0)), |_, _| ());
        });
        fixture.settle();
        let passes: Vec<usize> = (0..4).map(|_| fixture.frame(Vec::new()).passes()).collect();
        assert!(passes.iter().all(|passes| *passes == 1), "{place:?}: the settled header's frames each run one pass: {passes:?}");
    }
}

// Journey 2: a titled group whose end-placed header tools are wider than the room its title leaves (the piano roll's
// row in a narrow column, the playlist's tools in a narrowed window) settles, each frame one pass with no discard loop,
// and wraps them (L-242): every tool lies inside the group, uncut, on more than one line; the title keeps the first
// line; the header grows by the lines and the body starts below them. The tools go straight into the header or into a
// wrapping bar, as the playlist's do.
#[trial]
fn a_titled_groups_end_tools_wider_than_the_header_wrap_inside_it_and_push_the_body_down() {
    use craft_ui::bars::{Bar, BarKind};
    use craft_ui::docking::HeaderPlace;
    const TOOLS: [&str; 10] = ["Slide", "Porta", "Pluck", "Scale: Off", "Snap", "Ghosts", "Lock", "Stamp: Off", "View", "Tools"];
    for (width, copies, in_bar) in [(360.0, 1, false), (1024.0, 3, false), (1024.0, 3, true)] {
        let tools: Vec<String> = (0..copies).flat_map(|copy| TOOLS.map(|tool| format!("{tool} {copy}"))).collect();
        let shown_tools = tools.clone();
        let panels = tabs_of(&[1], &["Piano roll"]);
        let group_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 300.0));
        let mut fixture = Fixture::new(move |ui| {
            let group =
                DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).titled().closable().header_place(HeaderPlace::end(0.5));
            let buttons = |ui: &mut egui::Ui| {
                for tool in &shown_tools {
                    Button::new(tool.clone()).show(ui);
                }
            };
            let group = group.extra(move |ui, _| {
                if in_bar {
                    let _ = Bar::new("Tools", BarKind::Tool).wrap().show(ui, |ui, _| buttons(ui));
                } else {
                    buttons(ui);
                }
            });
            let _ = group.show_at(ui, group_rect, |ui, _| {
                Button::new("Body button").show(ui);
            });
        });
        fixture.in_room(craft_ui::testing::Room::Window).settle();
        let case = format!("{width} wide, {} tools, in a bar: {in_bar}", tools.len());
        let passes: Vec<usize> = (0..4).map(|_| fixture.frame(Vec::new()).passes()).collect();
        assert!(passes.iter().all(|passes| *passes == 1), "{case}: the settled header's frames each run one pass: {passes:?}");
        let tree = fixture.tree();
        let rects: Vec<Rect> = tools
            .iter()
            .map(|tool| {
                let shown = fixture.by_label(tool).unwrap_or_else(|| panic!("{case}: the tool {tool:?} shows"));
                assert!(group_rect.contains_rect(shown.rect), "{case}: the tool {tool:?} at {:?} lies inside the group", shown.rect);
                assert!(!tree.clipped(shown.node), "{case}: the tool {tool:?} is not cut");
                shown.rect
            })
            .collect();
        let first_top = rects.iter().map(|rect| rect.top()).fold(f32::INFINITY, f32::min);
        let first_bottom = rects.iter().filter(|rect| rect.top() <= first_top + 0.5).map(|rect| rect.bottom()).fold(f32::NEG_INFINITY, f32::max);
        let last_bottom = rects.iter().map(|rect| rect.bottom()).fold(f32::NEG_INFINITY, f32::max);
        assert!(rects.iter().any(|rect| rect.top() >= first_bottom), "{case}: the tools take more than one line");
        let title = fixture.by_label("Piano roll").expect("the title shows");
        assert!(title.rect.center().y < first_bottom, "{case}: the title keeps the first line: {:?}", title.rect);
        let body = fixture.by_label("Body button").expect("the body shows");
        assert!(body.rect.top() >= last_bottom, "{case}: the body starts below the header's last line: {:?}", body.rect);
    }
}

static RULED: Adjust<DockGroupStyle> = Adjust::new("test.ruled", |style, _| {
    style.rule = Some(RuleLook { color: Color32::RED, width: RuleWidth::Points(4.0) });
    style.current = StyleColor(Color32::BLUE);
});

// An app's rule stands under the last line of the group's header, and none shows without a header. The current group shows
// its own rule there, with nothing of the app's thicker one under it.
#[trial]
fn one_rule_stands_under_the_last_line_of_a_groups_header() {
    use craft_ui::docking::HeaderPlace;
    const TOOLS: [&str; 10] = ["Slide", "Porta", "Pluck", "Scale: Off", "Snap", "Ghosts", "Lock", "Stamp: Off", "View", "Tools"];
    for (headless, tools, current, expected) in [
        (false, 1, false, vec![Color32::RED]),
        (false, TOOLS.len(), false, vec![Color32::RED]),
        (false, TOOLS.len(), true, vec![Color32::BLUE]),
        (true, 0, false, Vec::new()),
    ] {
        let case = format!("headless: {headless}, {tools} tools, current: {current}");
        let panels = tabs_of(&[1], &["Piano roll"]);
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).titled().header_place(HeaderPlace::end(0.5));
            let group = if headless { group.headless() } else { group };
            let group = if current { group.current() } else { group };
            let group = group.extra(move |ui, _| {
                for tool in &TOOLS[..tools] {
                    Button::new(*tool).show(ui);
                }
            });
            with_env(
                ui,
                |scope| _ = scope.adjust(&RULED),
                |ui| {
                    let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(360.0, 300.0)), |ui, _| {
                        Button::new("Body button").show(ui);
                    });
                },
            );
        });
        fixture.in_room(craft_ui::testing::Room::Window).settle();
        let (colors, tops): (Vec<Color32>, Vec<f32>) = fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == Color32::RED => Some((stroke.color, points[0].y - stroke.width / 2.0)),
                egui::Shape::Rect(rect) if rect.fill == Color32::BLUE => Some((rect.fill, rect.rect.top())),
                _ => None,
            })
            .unzip();
        assert_eq!(colors, expected, "{case}");
        let bottom = |label: &&str| fixture.by_label(label).expect("the tool shows").rect.bottom();
        let last = TOOLS[..tools].iter().map(bottom).fold(0.0, f32::max);
        let body = fixture.by_label("Body button").expect("the body shows").rect.top();
        assert!(tops.iter().all(|top| (last - 0.5..=body).contains(top)), "{case}: the rule at {tops:?} lies between {last} and {body}");
    }
}

// `DockTargets::panel_at` answers with the shown panel of the group on top at a point: over a docked group, a floating
// window's group wins where it lies; where only the docked group is, its shown panel (not the panel of the tab under
// the point); outside both, none.
#[trial]
fn a_panel_at_a_point_is_the_top_layers_active_panel() {
    use craft_ui::docking::{DockTargets, FloatingGroup};
    use std::cell::RefCell;
    let dock = egui::Id::unique("panel_at dock");
    let probes = Rc::new(RefCell::new(Vec::<Pos2>::new()));
    let answers = Rc::new(RefCell::new(Vec::<Option<usize>>::new()));
    let (asked, answered) = (Rc::clone(&probes), Rc::clone(&answers));
    let docked = tabs_of(&[1, 2], &["Brushes", "Swatches"]);
    let floating = tabs_of(&[3, 4], &["Navigator", "Info"]);
    let mut fixture = Fixture::new(move |ui| {
        let ctx = ui.ctx().clone();
        *answered.borrow_mut() = asked.borrow().iter().map(|at| DockTargets::<usize>::panel_at(&ctx, dock, *at)).collect();
        let members = [1usize, 2];
        let group = DockGroup::new(1usize, Titles::from_content(docked.clone()), PanelKey::of(&2usize)).members(&members).dock(dock);
        let _ = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)), |_, _| ());
        let window = FloatingGroup::new("Tools", Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(170.0, 150.0)));
        let floating = floating.clone();
        let _ = window.show_group(ui, move |ui, _| {
            let members = [3usize, 4];
            let group = DockGroup::new(3usize, Titles::from_content(floating.clone()), PanelKey::of(&3usize));
            let group = group.members(&members).dock(dock).zones(ZoneRule::Window);
            let _ = group.show(ui, |_, _| ());
        });
    });
    fixture.settle();
    let Some(over) = fixture.by_label("Navigator") else { panic!("the floating group's tab shows") };
    let Some(under) = fixture.by_label("Brushes") else { panic!("the docked group's tab shows") };
    let Some(docked_rect) = fixture.by_label("Swatches").map(|tab| tab.rect) else { panic!("the docked group's other tab shows") };
    let both = over.rect.center();
    let docked_group = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0));
    assert!(docked_group.contains(both), "the floating tab {both:?} lies over the docked group");
    let outside = Pos2::new(docked_rect.right().max(over.rect.right()) + 200.0, 400.0);
    *probes.borrow_mut() = vec![both, under.rect.center(), outside];
    fixture.settle();
    assert_eq!(*answers.borrow(), vec![Some(3), Some(2), None], "the top group's shown panel, the docked one's, then none");
}

// A press on an app's own egui widget in a group's body that only drags (a canvas) is the widget's, not a press on the
// group's empty body; a press on the body's empty room still is.
#[trial]
fn a_press_on_an_app_drag_widget_in_the_body_is_no_surface_press() {
    let surface = Rc::new(Cell::new(false));
    let canvas = Rc::new(Cell::new(None::<Rect>));
    let (pressed, shown) = (Rc::clone(&surface), Rc::clone(&canvas));
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Navigator")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key);
        let (pressed, shown) = (Rc::clone(&pressed), Rc::clone(&shown));
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)), move |ui, cx| {
            pressed.set(pressed.get() || cx.surface_pressed());
            let (rect, _) = ui.allocate_exact_size(Vec2::new(120.0, 60.0), egui::Sense::drag());
            shown.set(Some(rect));
        });
    });
    fixture.settle();
    let Some(rect) = canvas.get() else { panic!("the body shows the app's canvas") };
    fixture.click_at(rect.center()).settle();
    assert!(!surface.get(), "a press on the drag-only widget is no press on the group's empty body");
    fixture.click_at(Pos2::new(rect.center().x, rect.bottom() + 80.0)).settle();
    assert!(surface.get(), "a press on the empty body is the group's surface press");
}

// As a group narrows, at both densities, the drag band narrows to its least before the shown tab goes below the width a
// shrunk tab keeps (its first letters), alone and beside a tab that goes to the overflow menu. The shown tab stays
// inside the group, and the band never covers it, down to a 40 pt column.
#[trial]
fn a_narrow_groups_drag_band_narrows_before_the_shown_tab() {
    use craft_theme::Size;
    let tab = |width: f32, density: Size, names: &'static [&'static str]| {
        let panels: Vec<PanelTitle> = names.iter().enumerate().map(|(at, name)| PanelTitle::new(PanelKey::new(at as u64 + 1), *name)).collect();
        let group_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0));
        let grip = Rc::new(Cell::new(None::<Rect>));
        let seen = Rc::clone(&grip);
        let mut fixture = Fixture::new(move |ui| {
            let out = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).show_at(ui, group_rect, |_, _| ());
            seen.set(out.output.grip.map(|(rect, _)| rect));
        });
        fixture.density(density).settle();
        (fixture.by_label("Tools").map(|node| node.rect), grip.get())
    };
    for density in [Size::Compact, Size::Comfortable] {
        // The least a tab shows: the narrowest "Tools" gets beside a shown tab as the group narrows by 1 pt steps, before
        // it overflows; so within 1 pt of the strip's least.
        let least = (0..260)
            .filter_map(|step| tab(300.0 - step as f32, density, &["Tools Options", "Tools"]).0)
            .map(|rect| rect.width())
            .fold(f32::INFINITY, f32::min);
        assert!(least.is_finite(), "the other tab shows shrunk in some group ({density:?})");
        for names in [&["Tools"][..], &["Tools", "Swatches"][..]] {
            let (Some(natural), Some(whole)) = tab(300.0, density, names) else { panic!("a wide group shows the tab and the band ({density:?})") };
            let least = least.min(natural.width());
            // The band at its narrowest, in the narrowest group.
            let (_, Some(narrowest)) = tab(40.0, density, names) else { panic!("a 40 pt group shows the band ({density:?}, {names:?})") };
            assert!(narrowest.width() < whole.width() - 0.5, "the band narrows in a 40 pt group ({density:?}, {names:?})");
            for width in (0..13).map(|step| 40.0 + 8.0 * step as f32) {
                let (shown, grip) = tab(width, density, names);
                let Some(shown) = shown else { panic!("the shown tab shows in a {width} pt group ({density:?}, {names:?})") };
                let Some(grip) = grip else { panic!("the band shows in a {width} pt group ({density:?}, {names:?})") };
                let group = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0));
                assert!(group.contains_rect(shown), "the shown tab {shown:?} lies inside the {width} pt group ({density:?}, {names:?})");
                assert!(!grip.intersects(shown.shrink(0.5)), "the band {grip:?} does not cover the shown tab {shown:?} in {width} pt ({density:?})");
                assert!(
                    shown.width() >= least - 1.0 || grip.width() <= narrowest.width() + 0.5,
                    "the band {grip:?} narrows to {} pt before the shown tab {shown:?} goes below {least} pt in {width} pt ({density:?}, {names:?})",
                    narrowest.width()
                );
            }
        }
    }
}

// The host's items before the tab strip count in the room the header keeps: as a group with one or two of them narrows,
// at both densities and in both directions, the drag band narrows to its least before the shown tab goes below the
// width a shrunk tab keeps, and the host's items stay inside the group, clear of the band and the shown tab.
#[trial]
fn a_narrow_groups_drag_band_leaves_room_for_the_hosts_header_items() {
    use craft_behavior::IconId;
    use craft_theme::Size;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::env::Direction;
    const HOSTS: [&str; 2] = ["Host one", "Host two"];
    let tab = |width: f32, (density, direction): (Size, Direction), names: &'static [&'static str], hosts: usize| {
        let panels: Vec<PanelTitle> = names.iter().enumerate().map(|(at, name)| PanelTitle::new(PanelKey::new(at as u64 + 1), *name)).collect();
        let group_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0));
        let grip = Rc::new(Cell::new(None::<Rect>));
        let seen = Rc::clone(&grip);
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).extra(move |ui, _| {
                for name in &HOSTS[..hosts] {
                    IconButton::new(IconId::new("settings")).label(*name).show(ui);
                }
            });
            let out = group.show_at(ui, group_rect, |_, _| ());
            seen.set(out.output.grip.map(|(rect, _)| rect));
        });
        fixture.density(density).direction(direction).settle();
        let host = HOSTS[..hosts].iter().map(|name| fixture.by_label(name).map(|node| node.rect)).collect::<Vec<_>>();
        (fixture.by_label("Tools").map(|node| node.rect), grip.get(), host)
    };
    for density in [Size::Compact, Size::Comfortable] {
        // The least a tab shows, found as the trial above finds it, with no host items.
        let least = (0..260)
            .filter_map(|step| tab(300.0 - step as f32, (density, Direction::Ltr), &["Tools Options", "Tools"], 0).0)
            .map(|rect| rect.width())
            .fold(f32::INFINITY, f32::min);
        assert!(least.is_finite(), "the other tab shows shrunk in some group ({density:?})");
        let looks = [Direction::Ltr, Direction::Rtl].map(|direction| (density, direction));
        for (look, names) in looks.into_iter().flat_map(|look| [(look, &["Tools"][..]), (look, &["Tools", "Swatches"][..])]) {
            for hosts in 1..=HOSTS.len() {
                let (Some(natural), _, _) = tab(300.0, look, names, hosts) else { panic!("a wide group shows the tab ({look:?})") };
                let least = least.min(natural.width());
                let (_, Some(narrowest), _) = tab(40.0, look, names, 0) else { panic!("a 40 pt group shows the band ({look:?})") };
                for width in (0..17).map(|step| 40.0 + 8.0 * step as f32) {
                    let (shown, grip, host) = tab(width, look, names, hosts);
                    let case = format!("{width} pt, {look:?}, {names:?}, {hosts} host items");
                    let Some(grip) = grip else { panic!("the band shows ({case})") };
                    let group = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0));
                    // With no tab in the strip, the group's own node carries the shown panel's name.
                    let shown = shown.filter(|shown| shown.width() < group.width() - 0.5);
                    let shown_width = shown.map_or(0.0, |shown| shown.width());
                    // A band above its least leaves the line room for the host's items.
                    if grip.width() > narrowest.width() + 0.5 {
                        for item in &host {
                            let Some(item) = item else { panic!("each host item shows ({case})") };
                            assert!(group.contains_rect(*item), "the host item {item:?} lies inside the group ({case})");
                            assert!(!grip.intersects(item.shrink(0.5)), "the band {grip:?} does not cover the host item {item:?} ({case})");
                        }
                        if let Some(shown) = shown {
                            assert!(!grip.intersects(shown.shrink(0.5)), "the band {grip:?} does not cover the shown tab {shown:?} ({case})");
                        }
                    }
                    assert!(
                        shown_width >= least - 1.0 || grip.width() <= narrowest.width() + 0.5,
                        "the band {grip:?} narrows to {} pt before the shown tab ({shown_width} pt) goes below {least} pt ({case})",
                        narrowest.width()
                    );
                }
            }
        }
    }
}

// Underline and Block tabs keep full titles until the drag band reaches its least. Check single tabs,
// several tabs, and a host item. An Underline title that is cut reaches up to the panel menu button.
// Plain tabs keep the original balance between the drag band and the available title width.
#[trial]
fn dock_tab_titles_keep_their_room_until_the_drag_band_is_at_its_least() {
    use craft_behavior::IconId;
    use craft_theme::Size;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    use craft_ui::menu::PanelRow;
    use craft_ui::runtime::env::Direction;
    use craft_ui::tabs::PanelTabLook;
    // Each tab's width, `None` for a tab in the overflow menu, the band's, and the room between the last tab and the panel
    // menu button.
    let header = |width: f32, look: PanelTabLook, (density, direction): (Size, Direction), names: &'static [&'static str], host: bool| {
        let panels: Vec<PanelTitle> = names.iter().enumerate().map(|(at, name)| PanelTitle::new(PanelKey::new(at as u64 + 1), *name)).collect();
        let group_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0));
        let grip = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
        let seen = Rc::clone(&grip);
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key);
            let group = group.menu(Vec::<PanelRow>::new).tab_look(look).extra(move |ui, _| {
                if host {
                    IconButton::new(IconId::new("settings")).label("Host item").show(ui);
                }
            });
            let out = group.show_at(ui, group_rect, |_, _| ());
            let env = craft_ui::runtime::env::Env::of(ui);
            let least = if look == PanelTabLook::Underline { env.tokens.space.gap.item } else { env.tokens.size.icon.lg };
            seen.set((out.output.grip.map_or(0.0, |(rect, _)| rect.width()), least));
        });
        fixture.density(density).direction(direction).settle();
        let tabs = names.iter().map(|name| fixture.by_label(name).map(|node| node.rect).filter(|tab| tab.width() < width - 0.5)).collect::<Vec<_>>();
        let menu = fixture.by_label("Panel Menu").map(|node| node.rect);
        let room = tabs.iter().rev().flatten().next().zip(menu).map(|(tab, menu)| (menu.left() - tab.right()).max(tab.left() - menu.right()));
        (tabs.iter().map(|tab| tab.map(|tab| tab.width())).collect::<Vec<_>>(), grip.get(), (room, menu.map(|menu| menu.width())))
    };
    let cut = |tabs: &[Option<f32>], whole: &[Option<f32>]| {
        tabs.iter().zip(whole).any(|(tab, whole)| tab.zip(*whole).is_none_or(|(tab, whole)| tab < whole - 0.5))
    };
    let (ltr, rtl) = ((Size::Compact, Direction::Ltr), (Size::Comfortable, Direction::Rtl));
    let (lone, several) = (&["Audio Meters"][..], &["Project", "Media Browser", "Effects"][..]);
    let character = &["Character", "Paragraph"][..];
    for (look, names, host, at) in [
        (PanelTabLook::Underline, lone, false, ltr),
        (PanelTabLook::Underline, lone, true, rtl),
        (PanelTabLook::Underline, several, false, rtl),
        (PanelTabLook::Block, character, false, ltr),
        (PanelTabLook::Block, character, true, rtl),
        (PanelTabLook::Plain, several, false, ltr),
    ] {
        let case = format!("{look:?}, {names:?}, host item {host}, {at:?}");
        let (whole, (full, least), _) = header(500.0, look, at, names, host);
        assert!(whole.iter().all(Option::is_some), "a wide group shows every tab ({case})");
        let (_, (narrow, _), _) = header(40.0, look, at, names, host);
        assert!(narrow <= least + 0.5 && narrow < full - 0.5, "the band narrows in a 40 pt group ({case})");
        // Per width: a tab is cut, the band is narrower than its whole width, and the band's actual width.
        let steps: Vec<_> = (0..40)
            .map(|step| 80.0 + 8.0 * step as f32)
            .map(|width| {
                let (tabs, (grip, _), (room, menu)) = header(width, look, at, names, host);
                if look == PanelTabLook::Underline && names.len() == 1 && cut(&tabs, &whole) {
                    let (Some(room), Some(menu)) = (room, menu) else { panic!("the tab and the menu button show in {width} pt ({case})") };
                    assert!(room >= 0.0 && room < menu, "a cut name reaches up to the {menu} pt menu button, {room} pt away, in {width} pt ({case})");
                }
                (width, cut(&tabs, &whole), grip < full - 0.5, grip)
            })
            .collect();
        assert!(steps.iter().any(|(_, cut, narrowed, _)| !cut && !narrowed), "a wide group keeps the whole band ({case})");
        if look == PanelTabLook::Plain {
            assert!(steps.iter().any(|(_, cut, narrowed, _)| *cut && !narrowed), "plain tabs are cut beside the whole band ({case})");
            continue;
        }
        for (width, cut, _, grip) in &steps {
            assert!(!cut || *grip <= least + 0.5, "a tab is cut at {width} pt while the band can narrow from {grip} to {least} pt ({case})");
        }
        assert!(steps.iter().any(|(_, cut, narrowed, _)| !cut && *narrowed), "the band gives its room to whole titles ({case})");
    }
}

// Closable panel tabs stay panel tabs: in a group too narrow for their whole names every tab keeps its place in the
// strip, the shown one its whole name, and each shows a close button. A middle click closes an inactive tab without
// showing it first, on its name and on its close button.
#[trial]
fn closable_panel_tabs_shrink_and_close_on_a_middle_click() {
    let (picked, closed) = (Rc::new(Cell::new(None::<PanelKey>)), Rc::new(Cell::new(None::<PanelKey>)));
    let (picks, closes) = (Rc::clone(&picked), Rc::clone(&closed));
    let names = ["Character", "Paragraph", "Glyphs"];
    let panels: Vec<PanelTitle> = (0..3).map(|at| PanelTitle::new(PanelKey::new(at as u64 + 1), names[at]).closable(true)).collect();
    let keys: Vec<PanelKey> = panels.iter().map(|panel| panel.key).collect();
    let group_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0));
    let mut fixture = Fixture::new(move |ui| {
        let out = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).closable().show_at(ui, group_rect, |_, _| ());
        if let Some(key) = out.output.picked {
            picks.set(Some(key));
        }
        if let Some(key) = out.output.closed.first() {
            closes.set(Some(*key));
        }
    });
    fixture.settle();
    let tabs: Vec<_> = names.iter().map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("the {name} tab stays in the strip"))).collect();
    for (name, tab) in names.iter().zip(&tabs) {
        assert!(group_rect.contains_rect(tab.rect), "the {name} tab {:?} lies inside the group", tab.rect);
        assert!(fixture.by_label(&format!("Close {name}")).is_some(), "the {name} tab shows a close button");
    }
    // Paragraph's name is as long as Character's: shrunk beside the shown tab, which keeps its whole name.
    assert!(tabs[1].rect.width() < tabs[0].rect.width() - 0.5, "the other tabs shrink and the shown tab keeps its whole name");
    assert!(fixture.by_label("More tabs").is_none(), "no tab goes to the overflow menu while its first letters fit");
    let button = fixture.by_label("Close Paragraph").expect("the Paragraph tab shows a close button");
    for (at, key) in [(tabs[2].center(), keys[2]), (button.center(), keys[1])] {
        closed.set(None);
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::middle(at, true)]);
        fixture.frame(vec![pointer::middle(at, false)]).settle();
        assert_eq!(closed.get(), Some(key), "a middle click at {at:?} closes the tab there");
        assert_eq!(picked.get(), None, "a middle click at {at:?} does not show the tab first");
    }
}

// Closable panel tabs keep their first letters before any goes to the overflow menu: in ThemeCraft's 280 pt column
// the inactive tabs give up their close buttons, and the shown tab keeps its whole name and its close button.
#[trial]
fn closable_panel_tabs_keep_their_first_letters_in_a_280_pt_column() {
    use craft_theme::Size;
    let names = ["Basics", "Roles", "Icons", "App icons"];
    let panels: Vec<PanelTitle> =
        names.iter().enumerate().map(|(at, name)| PanelTitle::new(PanelKey::new(at as u64 + 1), *name).closable(true)).collect();
    let group_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(280.0, 200.0));
    let mut fixture = Fixture::new(move |ui| {
        let _ = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).closable().show_at(ui, group_rect, |_, _| ());
    });
    fixture.density(Size::Compact).settle();
    assert!(fixture.by_label("More tabs").is_none(), "no tab goes to the overflow menu while its first letters fit");
    for name in names {
        let tab = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} tab stays in the strip"));
        assert!(group_rect.contains_rect(tab.rect), "the {name} tab {:?} lies inside the group", tab.rect);
    }
    assert!(fixture.by_label("Close Basics").is_some(), "the shown tab keeps its close button");
}

// An AccessKit click on a closable tab's close button closes the tab, as a click on it does, though the tab row has
// settled and replays its last run.
#[trial]
fn an_access_click_on_a_settled_tabs_close_button_closes_it() {
    use craft_ui::testing::focus::AccessActionKind;
    let closed = Rc::new(Cell::new(None::<PanelKey>));
    let closes = Rc::clone(&closed);
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Color").closable(true), PanelTitle::new(PanelKey::new(2), "Swatches").closable(true)];
    let key = panels[1].key;
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).closable();
        let out = group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 240.0)), |_, _| ());
        if let Some(key) = out.output.closed.first() {
            closes.set(Some(*key));
        }
    });
    fixture.idle(4);
    let Some(close) = fixture.by_label("Close Swatches") else { panic!("the Swatches tab shows a close button") };
    fixture.access(AccessActionKind::Click, &close).settle();
    assert_eq!(closed.get(), Some(key), "the access click closes the tab");
}

/// Each panel tab and the panel menu button say what a click on them does (L-196): their nodes are hinted, so an agent
/// reading the tree finds them explained.
#[trial]
fn panel_tabs_and_the_panel_menu_are_hinted() {
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Timeline"), PanelTitle::new(PanelKey::new(2), "Project")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).menu(panel_rows);
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |_, _| ());
    });
    fixture.settle();
    let tree = fixture.tree();
    let tabs = fixture.by_role(craft_ui::contract::Role::TAB);
    assert_eq!(tabs.len(), 2, "both panels show a tab");
    assert!(tabs.iter().all(|tab| tree.hinted(tab.node)), "every panel tab is hinted");
    let menu = fixture.by_label("Panel Menu").expect("the group shows its panel menu button");
    assert!(tree.hinted(menu.node), "the panel menu button is hinted");
}

// A panel that hides its lone tab shows the host's header items and its body without it; with another panel in the group
// its tab shows, as the two are told apart by it.
#[trial]
fn a_lone_panel_can_show_no_tab() {
    let shown = |hide: bool, others: &'static [&'static str]| {
        let mut panels = vec![PanelTitle::new(PanelKey::new(1), "Timeline").hide_lone_tab(hide)];
        panels.extend(others.iter().enumerate().map(|(i, name)| PanelTitle::new(PanelKey::of(&(i + 2)), *name)));
        let mut fixture = Fixture::new(move |ui| {
            let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).extra(|ui, _| {
                Button::new("Sequence 01").show(ui);
            });
            group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |ui, _| {
                Button::new("Body button").show(ui);
            });
        });
        fixture.settle();
        assert!(fixture.by_label("Sequence 01").is_some() && fixture.by_label("Body button").is_some(), "the rest of the group shows");
        let tree = fixture.tree();
        let tab = fixture.by_role(craft_ui::contract::Role::TAB).into_iter().find(|tab| tree.name_of(tab.node) == Some("Timeline"));
        (tab.is_some(), tab.is_some_and(|tab| fixture.tree().selected_of(tab.node) == Some(true)))
    };
    assert!(shown(false, &[]).1, "a lone panel shows its tab");
    assert!(!shown(true, &[]).0, "the hidden Timeline tab is absent, not merely unselected");
    assert!(shown(true, &["Project"]).1, "beside another panel it shows its tab");
}

/// A column's clip limits both drops and pointer lookup, and lifting it leaves the next column unrestricted.
#[trial]
fn scrolled_group_targets_stay_inside_the_column_view() {
    use craft_behavior::DockSide;
    use craft_ui::docking::{DockSpot, DockTargets};
    use std::cell::RefCell;
    let dock = egui::Id::unique("clipped column targets");
    let answers = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&answers);
    let tabs = tabs_of(&[1], &["Clipped"]);
    let other = tabs_of(&[2], &["Unclipped"]);
    let probes = [Pos2::new(50.0, 90.0), Pos2::new(50.0, 160.0), Pos2::new(50.0, 250.0), Pos2::new(300.0, 250.0)];
    let mut fixture = Fixture::new(move |ui| {
        *seen.borrow_mut() = probes
            .iter()
            .map(|at| (DockTargets::<usize>::resolve(ui.ctx(), dock, *at).is_some(), DockTargets::<usize>::panel_at(ui.ctx(), dock, *at)))
            .collect();
        DockTargets::<usize>::register_clip(ui.ctx(), dock, Some(Rect::from_min_max(Pos2::new(10.0, 120.0), Pos2::new(210.0, 200.0))));
        let rect = Rect::from_min_size(Pos2::new(10.0, 60.0), Vec2::new(200.0, 240.0));
        DockTargets::<usize>::register(ui.ctx(), dock, DockSpot::Edge(DockSide::Start), rect);
        DockGroup::new(1usize, Titles::from_content(tabs.clone()), PanelKey::of(&1usize)).members(&[1usize]).dock(dock).show_at(ui, rect, |_, _| ());
        // A second group lies wholly below the viewport.
        DockGroup::new(3usize, Titles::from_content(tabs_of(&[3], &["Hidden"])), PanelKey::of(&3usize)).members(&[3usize]).dock(dock).show_at(
            ui,
            Rect::from_min_size(Pos2::new(10.0, 220.0), Vec2::new(200.0, 80.0)),
            |_, _| (),
        );
        DockTargets::<usize>::register_clip(ui.ctx(), dock, None);
        let rect = Rect::from_min_size(Pos2::new(240.0, 60.0), Vec2::new(200.0, 240.0));
        DockTargets::<usize>::register(ui.ctx(), dock, DockSpot::Edge(DockSide::End), rect);
        DockGroup::new(2usize, Titles::from_content(other.clone()), PanelKey::of(&2usize)).members(&[2usize]).dock(dock).show_at(ui, rect, |_, _| ());
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    assert_eq!(*answers.borrow(), vec![(false, None), (true, Some(1)), (false, None), (true, Some(2))]);
}

/// Adjoining icon columns share a union only over shared height, and a clip limits where a column counts.
#[trial]
fn adjoining_icon_columns_merge_only_with_shared_height_inside_the_clip() {
    use craft_ui::docking::DockTargets;
    use std::cell::RefCell;
    let dock = egui::Id::unique("adjoining icon columns");
    let unit = egui::Style::default().spacing.interact_size.x;
    let rect = |left, top, right, bottom| Rect::from_min_max(Pos2::new(left * unit, top * unit), Pos2::new(right * unit, bottom * unit));
    let (first, second, below, across) = (rect(1.0, 1.0, 2.0, 4.0), rect(2.0, 1.0, 3.0, 4.0), rect(1.0, 4.0, 2.0, 6.0), rect(8.0, 1.0, 9.0, 4.0));
    let (clipped, clip, outside) = (rect(4.0, 0.0, 5.0, 6.0), rect(4.0, 2.0, 5.0, 3.0), rect(4.0, 4.0, 5.0, 5.0));
    let probes = [
        first.center(),
        second.center(),
        below.center(),
        across.center(),
        clip.center(),
        Pos2::new(clipped.center().x, first.top()),
        outside.center(),
    ];
    let answers = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&answers);
    let mut fixture = Fixture::new(move |ui| {
        *seen.borrow_mut() = probes.iter().map(|at| DockTargets::<usize>::icons_at(ui.ctx(), dock, *at)).collect();
        for column in [first, second, below, across] {
            DockTargets::<usize>::register_icons(ui.ctx(), dock, column);
        }
        DockTargets::<usize>::register_clip(ui.ctx(), dock, Some(clip));
        for column in [clipped, outside] {
            DockTargets::<usize>::register_icons(ui.ctx(), dock, column);
        }
        DockTargets::<usize>::register_clip(ui.ctx(), dock, None);
    });
    fixture.room(Vec2::new(unit * 10.0, unit * 8.0)).settle();
    let joined = first.union(second);
    assert_eq!(*answers.borrow(), vec![Some(joined), Some(joined), Some(below), Some(across), Some(clip), None, None]);
}

// L-252: a floating group the app opens from a button the keyboard is on takes the focus onto the first control of its
// body, and gives it back to the button when it goes, whether the app closes it (a body action, as an Escape the app
// takes) or its Close action does. One opened by the pointer, or shown from the start with nothing focused, leaves the
// focus where it is.
#[trial]
fn a_floating_group_opened_from_a_keyed_button_takes_the_focus_and_gives_it_back() {
    use craft_ui::docking::FloatingGroup;
    use craft_ui::sections::HeaderAction;
    use egui::{Key, Modifiers};
    let show = |open_at_start: bool| {
        let open = Rc::new(Cell::new(open_at_start));
        let shown = Rc::clone(&open);
        let fixture = Fixture::new(move |ui| {
            if Button::new("Open tools").show(ui).clicked() {
                shown.set(true);
            }
            if !shown.get() {
                return;
            }
            let window = FloatingGroup::new("Tools", Rect::from_min_size(Pos2::new(160.0, 60.0), Vec2::new(180.0, 140.0)));
            let done = Cell::new(false);
            let out = window.show_group(ui, |ui, _| {
                done.set(Button::new("Done").show(ui).clicked());
                Button::new("Reset").show(ui);
            });
            if done.get() || out.output.action == Some(HeaderAction::Close) {
                shown.set(false);
            }
        });
        (fixture, open)
    };
    let focused = |fixture: &Fixture| fixture.focused().and_then(|id| fixture.tree().name(id).map(str::to_owned));

    for close_by_action in [false, true] {
        let (mut fixture, open) = show(false);
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Open tools"), "Tab reaches the docked button");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert!(open.get(), "Enter opens the window");
        assert_eq!(focused(&fixture).as_deref(), Some("Done"), "the window's first control takes the focus");
        if close_by_action {
            let Some(close) = fixture.by_label("Close") else { panic!("the window's title row shows Close") };
            fixture.click(&close).settle();
        } else {
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        }
        assert!(!open.get(), "the window closed (by its Close action: {close_by_action})");
        assert_eq!(focused(&fixture).as_deref(), Some("Open tools"), "the focus is back on the button (Close action: {close_by_action})");
    }

    let (mut fixture, open) = show(false);
    fixture.settle();
    let Some(button) = fixture.by_label("Open tools") else { panic!("the docked button shows") };
    fixture.click(&button).settle();
    assert!(open.get(), "a click opens the window");
    assert_ne!(focused(&fixture).as_deref(), Some("Done"), "a window the pointer opened takes no focus");

    let (mut fixture, _) = show(true);
    fixture.settle();
    assert_eq!(fixture.focused(), None, "a window shown from the start with nothing focused takes no focus");
}
