//! A panel shows no header unless it is titled: in a dock the tab names it, and its title only names the group for
//! assistive technology.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::IconId;
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::sections::{HeaderStrength, Panel, TitleRowStyle};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};

/// A screen reader says a dialog's title as level 1, a title row of its own as 2 and the header of a section or a group
/// box as 3. AccessKit counts them from zero.
#[trial]
fn titles_state_the_level_of_what_they_head() {
    use craft_ui::contract::{Bind, Show as _};
    use craft_ui::dialog::Dialog;
    use craft_ui::sections::{GroupBox, Section, TitleRow};
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Grid").opened(Bind::bound(&mut open)).show(ui, |ui, _| {
            TitleRow::new("Lines").show(ui);
            Section::new("Spacing").show(ui, |_, _| {});
            GroupBox::new("Color", None).show(ui, |_, _| {});
        });
    });
    fixture.settle();
    let tree = fixture.tree();
    let mut titles: Vec<_> = fixture.by_role(Role::HEADING).iter().map(|title| (tree.name_of(title.node), tree.level_of(title.node))).collect();
    titles.sort_unstable();
    let title = |name: &'static str, level: usize| (Some(name), Some(level));
    assert_eq!(titles, [title("Color", 2), title("Grid", 0), title("Lines", 1), title("Spacing", 2)]);
}

#[trial]
fn title_note_remains_accessible_when_the_row_is_narrow() {
    use craft_ui::contract::Show as _;
    use craft_ui::sections::TitleRow;
    let mut fixture = Fixture::new(|ui| {
        ui.set_max_width(100.0);
        TitleRow::new("Properties").note("A long description of the selection").show(ui);
    });
    fixture.settle();
    let heading = fixture.by_label("Properties").expect("title node");
    assert!(fixture.tree().description_of(heading.node).is_some_and(|description| description.contains("A long description of the selection")));
    assert!(fixture.texts().iter().any(|run| run.text.contains('·')), "the note is painted even when it is cut");
}

/// Guards two header menus sharing one name: each title row's menu button is named after its own title, so the
/// names differ and each starts with the title the row shows.
#[trial]
fn each_header_menu_is_named_after_its_title() {
    use craft_ui::contract::Show as _;
    use craft_ui::sections::{HeaderAction, TitleRow};
    let titles = ["Output maps", "Texture sets"];
    let mut fixture = Fixture::new(move |ui| {
        for title in titles {
            TitleRow::new(title).actions([HeaderAction::Menu]).show(ui);
        }
    });
    fixture.settle();
    let tree = fixture.tree();
    let names: Vec<String> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter_map(|button| tree.name_of(button.node).map(str::to_owned))
        .filter(|name| titles.iter().any(|title| name.starts_with(title) && name.len() > title.len()))
        .collect();
    assert_eq!(names.len(), titles.len(), "each row's menu button starts with its own title: {names:?}");
    assert_ne!(names[0], names[1], "the two menus have different names");
}

#[trial]
fn a_corner_title_row_names_its_heading_and_menu_from_spoken() {
    use craft_ui::contract::Show as _;
    use craft_ui::sections::{HeaderAction, TitleActionLook, TitleRow};
    for key in [None, Some(std::sync::Arc::from("test.menu"))] {
        let keyed = key.is_some();
        let mut fixture = Fixture::new(move |ui| {
            let row = TitleRow::new("").spoken("Properties").action_look(TitleActionLook::Corner).actions([HeaderAction::Menu]);
            row.menu_key(key.clone()).show(ui);
        });
        fixture.settle();
        let tree = fixture.tree();
        assert!(fixture.by_role(Role::HEADING).iter().any(|heading| tree.name_of(heading.node) == Some("Properties")));
        let named = fixture.by_role(Role::BUTTON).iter().any(|button| tree.name_of(button.node) == Some("Properties menu"));
        assert!(named, "with a menu key: {keyed}");
    }
}

#[trial]
fn a_spoken_title_word_is_translated_in_the_heading_and_menu_name() {
    use craft_i18n::{Word, WordRows};
    use craft_ui::contract::Show as _;
    use craft_ui::runtime::env::{Label, WordsOverride};
    use craft_ui::sections::{HeaderAction, TitleRow};

    const TITLE: Word = Word::keyed("titleRowTrial.properties", "Properties");
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Overlay(WordRows::new().row(TITLE, "Eigenschaften"))),
            |ui| {
                TitleRow::new("").spoken(Label::Word(TITLE)).actions([HeaderAction::Menu]).show(ui);
            },
        );
    });
    fixture.settle();
    let tree = fixture.tree();
    assert!(fixture.by_role(Role::HEADING).iter().any(|heading| tree.name_of(heading.node) == Some("Eigenschaften")));
    assert!(fixture.by_role(Role::BUTTON).iter().any(|button| tree.name_of(button.node) == Some("Eigenschaften menu")));
}

#[trial]
fn a_content_sized_title_row_reserves_its_actions_without_eliding() {
    use craft_ui::contract::Show as _;
    use craft_ui::sections::{HeaderAction, HeaderStrength, QuietTitleRow, TitleRow};
    let mut fixture = Fixture::new(|ui| {
        TitleRow::new("Properties").strength(HeaderStrength::Quiet).fill(false).actions([HeaderAction::Close]).show(ui);
    });
    let mut definitions = craft_ui::fonts::deflated_default_definitions();
    for face in definitions.font_data.values_mut() {
        std::sync::Arc::make_mut(face).tweak.y_offset = 6.0;
    }
    craft_ui::fonts::load(fixture.ctx(), definitions);
    fixture.root_value(QuietTitleRow::Text).text_size(craft_theme::TextSize::Large).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Properties" && !run.elided), "the title fits beside its action at its measured width");
    let title = fixture.by_role(Role::HEADING).first().map(|node| node.rect).expect("the title is accessible");
    let close = fixture.by_label("Close").expect("the close action").rect;
    assert!(close.left() >= title.left(), "the action stays inside the title row");
}

/// In either action look an action part is a square, so its hover fill and edge read as one; a command part keeps the
/// row's height.
#[trial]
fn action_parts_are_square_and_command_parts_as_tall_as_the_row() {
    use craft_ui::contract::Show as _;
    use craft_ui::runtime::commands::EditCommands;
    use craft_ui::sections::{HeaderAction, HeaderCommand, HeaderStrength, TitleActionLook, TitleRow};
    for look in [TitleActionLook::Plain, TitleActionLook::Framed] {
        let mut fixture = Fixture::new(move |ui| {
            TitleRow::new("Plain")
                .strength(HeaderStrength::Heading)
                .action_look(look)
                .actions([HeaderAction::Close])
                .commands([HeaderCommand::new(craft_behavior::IconId::new("undo"), EditCommands::Undo)])
                .show(ui);
        });
        fixture.settle();
        let close = fixture.by_label("Close").expect("the close action").rect;
        let command = fixture.by_role(Role::BUTTON).into_iter().map(|node| node.rect).find(|rect| *rect != close).expect("the command part");
        assert!((close.width() - close.height()).abs() < 0.5, "{look:?}: the action part is square: {close:?}");
        assert!(command.height() > command.width() + 0.5, "{look:?}: the command part keeps the row's height: {command:?}");
    }
}

/// The deprecated `framed_actions` setter still picks the look: `true` outlines the action, `false` leaves it bare.
#[trial]
#[allow(deprecated, reason = "checks the deprecated setter still maps to the action looks")]
fn the_deprecated_framed_actions_setter_picks_the_action_look() {
    use craft_theme::Variant;
    use craft_ui::contract::Show as _;
    use craft_ui::sections::{HeaderAction, HeaderStrength, TitleRow};
    for framed in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            TitleRow::new("Grid").strength(HeaderStrength::Heading).framed_actions(framed).actions([HeaderAction::Close]).show(ui);
        });
        fixture.settle();
        let styles = fixture.styles_of(std::any::type_name::<craft_ui::buttons::IconButton<'static>>());
        let outlined = styles.iter().any(|style| style.variant == Variant::SECONDARY);
        assert_eq!(outlined, framed, "framed_actions({framed}) outlines the close action only when true");
    }
}

fn panel(titled: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let panel = Panel::new("Brush settings");
        let panel = if titled { panel.titled() } else { panel };
        panel.show(ui, |ui, _| {
            ui.label("body");
        });
    });
    fixture.settle();
    fixture
}

#[trial]
fn a_panel_paints_its_title_only_when_titled_and_is_named_by_it_either_way() {
    let plain = panel(false);
    assert!(!plain.texts().iter().any(|run| run.text == "Brush settings"), "an untitled panel paints no title");
    assert!(plain.by_label("Brush settings").is_some(), "the title still names the panel");
    assert!(plain.by_role(Role::HEADING).is_empty(), "an untitled panel has no title row");
    let titled = panel(true);
    assert!(titled.texts().iter().any(|run| run.text == "Brush settings"), "a titled panel paints its title in a header");
}

/// Regression: a band's width, which already spans the padding, had the padding added to it once more.
#[trial]
fn a_header_band_does_not_count_the_padding_it_spans() {
    use craft_ui::contract::{Pad, Props as _, Sizing};
    use craft_ui::style::SurfaceKind;
    use craft_ui::testing::Frames;
    use std::cell::Cell;
    let width = |pad: Pad| {
        let seen = Cell::new(0.0);
        let mut frames = Frames::new();
        frames.idle(4, |ui| {
            let panel = Panel::new("A title wider than the body").band(SurfaceKind::Background).pad(pad).sizing(Sizing::Content);
            seen.set(
                panel
                    .show(ui, |ui, _| {
                        ui.label("body");
                    })
                    .response
                    .rect
                    .width(),
            );
        });
        seen.get()
    };
    let (flush, padded) = (width(Pad::None), width(Pad::Regular));
    assert!(flush > 0.0 && (flush - padded).abs() <= 0.5, "the band alone sets the panel's width: {flush} without padding, {padded} with it");
}

/// Two padded panels with header bands fit the fill columns they fill, so the grid measures its columns once.
/// Regression: each panel asked its column for its width and its padding, so the grid asked for the leasts at any width.
#[trial]
fn padded_panels_with_header_bands_fit_their_fill_columns() {
    use craft_behavior::ColumnWidth;
    use craft_ui::contract::{Pad, Props as _, Sizing};
    use craft_ui::layout_components::Grid;
    use craft_ui::style::SurfaceKind;
    use craft_ui::testing::{Frames, shrink_least_runs};
    const HALVES: &[ColumnWidth] = &[ColumnWidth::fill(1.0); 2];
    let mut frames = Frames::new();
    frames.idle(4, |ui| {
        ui.set_max_width(800.0);
        Grid::new(HALVES).fill_width().show(ui, |ui, _| {
            for title in ["Brush", "Eraser"] {
                Panel::new(title).band(SurfaceKind::Background).pad(Pad::Regular).sizing(Sizing::FillWidth).show(ui, |ui, _| {
                    ui.label("body");
                });
            }
        });
    });
    assert!(shrink_least_runs(&frames.ctx).is_empty(), "the panels fit their columns");
}

#[trial]
fn panel_routes_unused_arrow_from_button_to_its_collection() {
    use craft_behavior::keyed;
    use craft_ui::buttons::Button;
    use craft_ui::contract::{CollectionEvent, Props as _, Show as _, ShowCollection as _};
    use craft_ui::list::{List, ListRow};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use egui::{Id, Key, Modifiers};
    use std::cell::RefCell;
    use std::rc::Rc;
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    let list_id = Id::unique("panel fallback list");
    let button_id = Id::unique("panel button");
    let mut fixture = Fixture::new(move |ui| {
        Panel::new("Region").fallback_collection(list_id).show(ui, |ui, _| {
            Button::new("Action").id(button_id).show(ui);
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let out = List::new("Items").id(list_id).natural_height(true).show_items(ui, &source, &mut |key, _| ListRow::new(format!("Item {key}")));
            seen.borrow_mut().extend(out.events);
        });
    });
    fixture.settle();
    request(fixture.ctx(), FocusTarget::Id(button_id));
    fixture.settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, CollectionEvent::LeadMoved { .. })), "the list receives the move");
}

/// Left and Right in a focused number field move its caret, so the region's collection receives neither key.
#[trial]
fn panel_keeps_horizontal_arrows_in_a_focused_number_field() {
    use craft_behavior::keyed;
    use craft_ui::contract::{Bind, Props as _, Show as _, ShowCollection as _};
    use craft_ui::list::{List, ListRow};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::text::NumberField;
    use egui::{Id, Key, Modifiers};
    use std::cell::RefCell;
    use std::rc::Rc;
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    let list_id = Id::unique("panel fallback list");
    let field_id = Id::unique("panel number field");
    let mut fixture = Fixture::new(move |ui| {
        Panel::new("Region").fallback_collection(list_id).show(ui, |ui, _| {
            let mut value = Some(10.0);
            NumberField::new("Size", Bind::bound(&mut value)).id(field_id).show(ui);
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let out = List::new("Items").id(list_id).natural_height(true).show_items(ui, &source, &mut |key, _| ListRow::new(format!("Item {key}")));
            seen.borrow_mut().extend(out.events);
        });
    });
    fixture.settle();
    request(fixture.ctx(), FocusTarget::Id(field_id));
    fixture.settle();
    events.borrow_mut().clear();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    let events = events.borrow();
    assert!(events.is_empty(), "the list receives no horizontal arrow: {events:?}");
}

/// An app whose quiet title heads its body (`QuietHeader::Heads`, VectorCraft's kind line) draws no rule between the
/// title and the first section, where the default keeps the section's rule; a second section still stands under its
/// rule.
#[trial]
fn the_first_section_under_a_heading_quiet_title_draws_no_rule() {
    use craft_ui::contract::QuietHeader;
    use craft_ui::sections::{HeaderStrength, Section};
    use egui::Shape;
    let rules = |sections: &'static [&'static str], quiet: QuietHeader| {
        let mut fixture = Fixture::new(move |ui| {
            Panel::new("Properties").titled().strength(HeaderStrength::Quiet).show(ui, |ui, _| {
                for title in sections {
                    Section::fixed(*title).show(ui, |ui, _| {
                        ui.label("body");
                    });
                }
            });
        });
        fixture.root_value(quiet).room(egui::Vec2::new(400.0, 300.0)).settle();
        fixture
            .frame_shapes()
            .iter()
            .filter(|shape| !matches!(shape, Shape::Text(_)))
            .map(Shape::visual_bounding_rect)
            .filter(|rect| rect.is_finite() && rect.height() <= 2.0 && rect.width() >= 200.0)
            .count()
    };
    let one = rules(&["Transform"], QuietHeader::Heads);
    assert!(one < rules(&["Transform"], QuietHeader::Ruled), "no rule between the heading title and the first section");
    assert!(rules(&["Transform", "Appearance"], QuietHeader::Heads) > one, "a section after another still stands under its rule");
}

/// A titled panel's header row stands centered between the panel's top edge and the rule under it, and the header keeps
/// the height one padding and its row give it: the padding splits evenly above and under the row.
#[trial]
fn a_ruled_panel_header_stands_centred_between_the_top_edge_and_its_rule() {
    use craft_ui::contract::Show as _;
    use craft_ui::display::Text;
    use craft_ui::sections::HeaderAction;
    let mut fixture = Fixture::new(|ui| {
        Panel::new("Layers").titled().actions([HeaderAction::Close]).show(ui, |ui, _| {
            Text::new("body").show(ui);
        });
    });
    fixture.settle().record_paint();
    fixture.frame(Vec::new());
    let row = fixture.by_role(Role::HEADING).first().map(|node| node.rect).expect("the title row");
    let panel = fixture
        .by_role(Role::GROUP)
        .into_iter()
        .map(|node| node.rect)
        .filter(|rect| rect.contains_rect(row))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the panel");
    let mut thin = Vec::new();
    for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
        collect_thin(clipped.shape, row, &mut thin);
    }
    let rule = thin.into_iter().min_by(|a, b| a.top().total_cmp(&b.top())).expect("the rule under the header");
    let (above, below) = (row.top() - panel.top(), rule.top() - row.bottom());
    assert!((above - below).abs() <= 0.5, "the row stands centered between the top edge and the rule: {above} above, {below} below");
    // The panel's padding, as its body text stands in from its start edge.
    let pad = fixture.texts().iter().find(|run| run.text == "body").expect("the body text").rect.left() - panel.left();
    let header = rule.top() - panel.top();
    assert!((header - (pad + row.height())).abs() <= 0.5, "the header is one padding and its row high: {header} against {pad} + {row:?}");
}

/// The thin shapes as wide as half of `row` or more that lie under it: the rules.
fn collect_thin(shape: egui::Shape, row: egui::Rect, out: &mut Vec<egui::Rect>) {
    if let egui::Shape::Vec(shapes) = shape {
        shapes.into_iter().for_each(|shape| collect_thin(shape, row, out));
        return;
    }
    let bounds = shape.visual_bounding_rect();
    if bounds.is_positive() && bounds.height() <= 2.5 && bounds.width() >= row.width() / 2.0 && bounds.top() >= row.bottom() - 0.5 {
        out.push(bounds);
    }
}

static GLYPH: Adjust<TitleRowStyle> = Adjust::new("test.title-glyph", |style, _| style.icon.side *= 2.0);

/// A title row holds its icon and its drag handle at twice their side.
#[trial]
fn a_title_row_holds_the_glyphs_an_app_doubled() {
    use craft_ui::contract::Show as _;
    use craft_ui::sections::TitleRow;
    let shown = |strength: HeaderStrength, change: fn(&mut Overrides)| {
        let seen = Rc::new(Cell::new(egui::Rect::NOTHING));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let row =
                |ui: &mut egui::Ui| TitleRow::new("Clip").strength(strength).icon(IconId::new("eye").into()).handle(true).show(ui).edit.response.rect;
            out.set(with_env(ui, change, row));
        });
        fixture.settle();
        let row = seen.get();
        // The handle shows under the pointer.
        fixture.frame(vec![craft_ui::testing::pointer::moved(row.center())]).settle();
        let glyphs =
            fixture.frame_shapes().into_iter().filter(|shape| shape.texture_id() != egui::TextureId::default()).filter_map(|shape| match shape {
                egui::Shape::Text(_) => None,
                _ => Some(shape.visual_bounding_rect()),
            });
        (row, glyphs.filter(|at| row.contains(at.center())).collect::<Vec<_>>())
    };
    for strength in [HeaderStrength::Bar, HeaderStrength::TitledBar, HeaderStrength::Band] {
        let (plain, own) = shown(strength, |_| {});
        let (row, glyphs) = shown(strength, |scope| _ = scope.adjust(&GLYPH));
        assert_eq!((glyphs.len(), row.height() > plain.height()), (own.len(), true), "{strength:?}: {row:?} from {plain:?}");
        let (room, out) = (row.expand(0.5), |at: &&egui::Rect| !row.expand(0.5).contains_rect(**at));
        assert!(!glyphs.is_empty() && glyphs.iter().find(out).is_none(), "{strength:?}: {glyphs:?} leave {room:?}");
    }
}
