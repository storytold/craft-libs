//! `Adjust`: an app changes a component's style from the shared one, in the whole app, in a scope or on one instance.

use craft_behavior::keyed;
use craft_host::target::ShellInfo;
use craft_theme::{Contrast, Mode, Size};
use craft_ui::InstallSpec;
use craft_ui::buttons::{Button, ButtonStyle};
use craft_ui::choice::{SegmentStyle, Segmented};
use craft_ui::contract::{Bind, Entry, Looks, MemoProps, MemoView, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::{LayoutStyle, Stack};
use craft_ui::list::{ListRow, ListRowStyle, UndoList};
use craft_ui::menu::{MenuItem, MenuItemStyle};
use craft_ui::pickers::{Select, SelectStyle};
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Env, Overrides, ThemeScope, with_env};
use craft_ui::style::{Adjust, LetterCase, Stateful, TextWeight, TokenAdjust, TypeRole};
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{FieldStyle, TextField};
use craft_ui::tile_grid::{CaptionPlace, Tile, TileGrid, TileStyle};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Wider by 40 points at the start edge.
static WIDE: Adjust<ButtonStyle> = Adjust::new("test.wide", |style, _| style.metrics.padding.start += 40.0);
/// Twice as wide a start edge as whatever ran before it left.
static DOUBLE: Adjust<ButtonStyle> = Adjust::new("test.double", |style, _| style.metrics.padding.start *= 2.0);

/// The widths of the buttons `show` puts in a column, in order.
fn widths(show: impl Fn(&mut egui::Ui, &mut Vec<f32>) + 'static) -> Vec<f32> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut widths = Vec::new();
        Stack::new().show(ui, |ui, _| show(ui, &mut widths));
        *seen.borrow_mut() = widths;
    });
    fixture.room(egui::vec2(600.0, 400.0)).settle();
    out.borrow().clone()
}

fn button(ui: &mut egui::Ui, out: &mut Vec<f32>) {
    out.push(Button::new("Apply").show(ui).rect.width());
}

#[trial]
fn an_adjustment_changes_one_instance_or_everything_in_its_scope() {
    let widths = widths(|ui, out| {
        button(ui, out);
        out.push(Button::new("Apply").adjust(&WIDE).show(ui).rect.width());
        with_env(
            ui,
            |o| {
                o.adjust(&WIDE);
            },
            |ui| {
                button(ui, out);
                button(ui, out);
            },
        );
        button(ui, out);
    });
    let [plain, one, first, second, after] = widths[..] else { panic!("{widths:?}") };
    assert!(one > plain, "the adjusted instance is wider");
    assert_eq!((first, second), (one, one), "every button of the scope");
    assert_eq!(after, plain, "a button after the scope keeps the shared look");
}

#[trial]
fn adjustments_run_from_the_outer_scope_to_the_instance() {
    let widths = widths(|ui, out| {
        button(ui, out);
        with_env(
            ui,
            |o| {
                o.adjust(&WIDE);
            },
            |ui| {
                with_env(
                    ui,
                    |o| {
                        o.adjust(&DOUBLE);
                    },
                    |ui| button(ui, out),
                );
                out.push(Button::new("Apply").adjust(&DOUBLE).show(ui).rect.width());
            },
        );
        with_env(
            ui,
            |o| {
                o.adjust(&DOUBLE).adjust(&WIDE);
            },
            |ui| button(ui, out),
        );
        out.push(Button::new("Apply").adjust(&WIDE).adjust(&DOUBLE).show(ui).rect.width());
    });
    let [plain, nested, instance, reversed, both] = widths[..] else { panic!("{widths:?}") };
    assert_eq!(nested, instance, "a scope and an instance inside a scope both run last");
    assert_eq!(nested, both, "an instance keeps every adjustment it is given, in order");
    assert!(nested > reversed && reversed > plain, "added then doubled is wider than doubled then added");
}

/// Every push button twice as high.
static TALL: TokenAdjust = TokenAdjust::new("test.tall", |tokens, _| {
    tokens.size.button *= 2.0;
});

#[trial]
fn a_token_change_reaches_everything_in_its_scope_and_nothing_outside() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut heights = Vec::new();
        Stack::new().show(ui, |ui, _| {
            heights.push(Button::new("Apply").show(ui).rect.height());
            with_env(
                ui,
                |o| {
                    o.adjust_tokens(&TALL);
                },
                |ui| heights.push(Button::new("Apply").show(ui).rect.height()),
            );
            heights.push(Button::new("Apply").show(ui).rect.height());
        });
        *seen.borrow_mut() = heights;
    });
    fixture.room(egui::vec2(600.0, 400.0)).settle();
    let [plain, tall, after] = out.borrow()[..] else { panic!("{:?}", out.borrow()) };
    assert!(tall > plain * 1.5, "{tall} against {plain}");
    assert_eq!(after, plain);
}

/// The answers of a message box 60 points high.
static HIGH_ANSWERS: TokenAdjust = TokenAdjust::new("test.high-answers", |tokens, _| tokens.size.dialog.message_button = 60.0);
/// Every dialog's footer buttons 10 points higher.
static HIGHER: TokenAdjust = TokenAdjust::new("test.higher", |tokens, _| tokens.size.dialog.button_height += 10.0);

/// A message box takes its button height from a token of its own, so its scope has to read what the scopes around it made
/// of that token, and a scope inside keeps the changes of those outside.
#[trial]
fn token_changes_run_from_the_outer_scope_in() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let height = |ui: &mut egui::Ui| Env::of(ui).tokens.size.dialog.button_height;
        let in_theme = |ui: &mut egui::Ui, scope: ThemeScope| with_env(ui, |o| o.theme = Some(scope), height);
        let message = || ThemeScope::new().message_box(true);
        let mut heights = vec![height(ui)];
        with_env(
            ui,
            |o| _ = o.adjust_tokens(&HIGH_ANSWERS),
            |ui| {
                heights.push(height(ui));
                heights.push(in_theme(ui, message()));
                heights.push(in_theme(ui, message().adjust(&HIGHER)));
                heights.push(with_env(ui, |o| o.theme = Some(ThemeScope::new().density(Size::Comfortable)), |ui| in_theme(ui, message())));
            },
        );
        *seen.borrow_mut() = heights;
    });
    fixture.settle();
    let [shared, outside, answers, higher, through_density] = out.borrow()[..] else { panic!("{:?}", out.borrow()) };
    assert_eq!(outside, shared, "only a message box reads the token");
    assert_eq!((answers, higher, through_density), (60.0, 70.0, 60.0));
}

#[trial]
fn an_app_wide_adjustment_reaches_every_instance_and_a_scope_adds_to_it() {
    let show = |ui: &mut egui::Ui, out: &mut Vec<f32>| {
        button(ui, out);
        with_env(
            ui,
            |o| {
                o.adjust(&DOUBLE);
            },
            |ui| button(ui, out),
        );
    };
    let run = |looks: Looks| {
        let ctx = egui::Context::default();
        craft_ui::install(&ctx, InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::default())).looks(looks)).unwrap();
        let mut out = Vec::new();
        for _ in 0..3 {
            out.clear();
            let mut output = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))), ..Default::default() },
                |ui| show(ui, &mut out),
            );
            output.textures_delta.clear();
        }
        out
    };
    let mut looks = Looks::new();
    looks.adjust(&WIDE);
    let (shared, adjusted) = (run(Looks::new()), run(looks));
    assert!(adjusted[0] > shared[0], "every button of the app");
    assert!(adjusted[1] - adjusted[0] > shared[1] - shared[0], "the scope doubles the app's wider edge");
}

/// A label in the accent's text colour, with a control's height more room at its start.
static FROM_TOKENS: Adjust<ButtonStyle> = Adjust::new("test.from-tokens", |style, cx| {
    style.text.color = Stateful::new(cx.color(cx.tokens.color.accent.text));
    style.metrics.padding.start += cx.control().height;
});

fn rgb(color: craft_ui::style::StyleColor) -> [u8; 3] {
    let [r, g, b, _] = color.egui().to_array();
    [r, g, b]
}

#[trial]
fn an_adjustment_follows_the_theme_and_the_density() {
    let seen = Rc::new(RefCell::new((0.0, 0.0, 0.0, None)));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let plain = Button::new("Plain").show(ui).rect.width();
            let adjusted = Button::new("Plain").adjust(&FROM_TOKENS).show(ui).rect.width();
            let env = Env::of(ui);
            *seen.borrow_mut() = (plain, adjusted, env.tokens.size.control.md, Some(env.tokens.color.accent.text));
        });
    });
    fixture.room(egui::vec2(600.0, 400.0));
    let mut inks = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        for density in [Size::Compact, Size::Comfortable] {
            fixture.theme(mode, Contrast::Standard).density(density).settle();
            let (plain, adjusted, control, ink) = *out.borrow();
            assert!(adjusted - plain >= control - 0.5, "{mode:?} {density:?}: {adjusted} against {plain} with a control of {control}");
            let ink = ink.map(|ink| ink.to_rgb_array().map(|part| (part * 255.0).round() as u8));
            let looks = fixture.styles_of(std::any::type_name::<Button>());
            let uses = |style: &craft_ui::testing::style::StyleLooks| style.texts.first().map(|text| rgb(text.color.off.rest)) == ink;
            assert!(looks.iter().any(|seen| uses(&seen.looks)), "{mode:?} {density:?}: a label in {ink:?}");
            inks.push(ink);
        }
    }
    assert_ne!(inks[0], inks[2], "the two modes differ in the colour the adjustment reads");
}

/// What the scope around a button changes.
#[derive(Clone, Copy, Debug, PartialEq, MemoProps)]
enum Change {
    Nothing,
    Style,
    Tokens,
}

impl Change {
    fn set(self, scope: &mut Overrides) {
        match self {
            Change::Nothing => {}
            Change::Style => drop(scope.adjust(&WIDE)),
            Change::Tokens => drop(scope.adjust_tokens(&TALL)),
        }
    }
}

/// Where the button and its scope are: straight in the body, or on either side of a memoized view.
#[derive(Clone, Copy, Debug)]
enum Place {
    Body,
    ViewInScope,
    ScopeInView,
}

#[derive(MemoProps)]
struct Around {
    change: Change,
}

fn scoped_button(props: &mut Around, ui: &mut egui::Ui) {
    with_env(ui, |scope| props.change.set(scope), |ui| drop(Button::new("Apply").show(ui)));
}

#[trial]
fn a_scope_that_changes_between_frames_reaches_settled_views() {
    for place in [Place::Body, Place::ViewInScope, Place::ScopeInView] {
        let now = Rc::new(Cell::new(Change::Nothing));
        let shown = now.clone();
        let mut fixture = Fixture::new(move |ui| {
            let change = shown.get();
            match place {
                Place::Body => scoped_button(&mut Around { change }, ui),
                Place::ViewInScope => {
                    with_env(ui, |scope| change.set(scope), |ui| MemoView::new("inside", Around { change: Change::Nothing }, scoped_button).show(ui));
                }
                Place::ScopeInView => drop(MemoView::new("around", Around { change }, scoped_button).show(ui)),
            }
        });
        fixture.room(egui::vec2(600.0, 400.0));
        let [plain, wide, back, tall, last] = [Change::Nothing, Change::Style, Change::Nothing, Change::Tokens, Change::Nothing].map(|change| {
            now.set(change);
            // Long enough for a view to settle, so the next change has to run it again.
            fixture.settle().idle(8);
            fixture.by_label("Apply").expect("the button is shown").rect.size()
        });
        assert!(wide.x > plain.x && wide.y == plain.y, "{place:?}: {wide:?} against {plain:?}");
        assert!(tall.y > plain.y * 1.5, "{place:?}: {tall:?} against {plain:?}");
        assert_eq!((back, last), (plain, plain), "{place:?}: the shared look comes back");
    }
}

#[trial]
fn a_popup_opened_in_a_scope_takes_its_changes_and_one_outside_does_not() {
    let mut fixture = Fixture::new(|ui| {
        Stack::new().show(ui, |ui, _| {
            for (name, change) in [("Plain", Change::Nothing), ("Wide", Change::Style), ("Tall", Change::Tokens)] {
                with_env(
                    ui,
                    |scope| change.set(scope),
                    |ui| {
                        Popover::new(format!("{name} card"), Bind::given(true)).show(ui, |ui, _| drop(Button::new("Apply").label(name).show(ui)));
                    },
                );
            }
        });
    });
    fixture.room(egui::vec2(600.0, 600.0)).settle();
    let [plain, wide, tall] = ["Plain", "Wide", "Tall"].map(|name| fixture.by_label(name).expect("the popup is open").rect.size());
    assert!(wide.x > plain.x + 20.0, "{wide:?} against {plain:?}");
    assert!(tall.y > plain.y * 1.5, "{tall:?} against {plain:?}");
}

/// Each segment of a segmented control wider by 40 points.
static WIDE_SEGMENT: Adjust<SegmentStyle> = Adjust::new("test.wide-segment", |style, _| style.metrics.padding.start += 40.0);

#[trial]
fn a_scope_reaches_the_parts_a_composite_is_made_of() {
    let widths = widths(|ui, out| {
        let entries = [Entry::new(0u8, "Left"), Entry::new(1u8, "Right")];
        let mut control = |ui: &mut egui::Ui| out.push(Segmented::new("Align", Bind::given(0u8), &entries).show(ui).response.rect.width());
        control(ui);
        with_env(ui, |scope| _ = scope.adjust(&WIDE_SEGMENT), control);
    });
    let [shared, adjusted] = widths[..] else { panic!("{widths:?}") };
    assert!(adjusted >= shared + 80.0 - 1.0, "both segments are wider: {adjusted} against {shared}");
}

/// Has the id of `WIDE` by mistake.
static SAME_ID: Adjust<ButtonStyle> = Adjust::new("test.wide", |style, _| style.metrics.padding.start += 90.0);

#[trial]
fn two_adjustments_that_share_an_id_keep_their_own_looks() {
    let widths = widths(|ui, out| {
        out.push(Button::new("Apply").adjust(&WIDE).show(ui).rect.width());
        out.push(Button::new("Apply").adjust(&SAME_ID).show(ui).rect.width());
    });
    assert!(widths[1] > widths[0] + 20.0, "{widths:?}");
}

/// A select with 60 points more at its start.
static WIDE_SELECT: Adjust<SelectStyle> = Adjust::new("test.wide-select", |style, _| style.metrics.padding.start += 60.0);
/// A stack with 30 points of room before its content.
static INDENTED: Adjust<LayoutStyle> = Adjust::new("test.indented", |style, _| style.metrics.padding.start += 30.0);

/// The same component is adjusted in one frame and not in the next: nothing it measured before is taken for it.
#[trial]
fn an_instance_takes_and_loses_its_adjustment_between_frames() {
    let on = Rc::new(Cell::new(false));
    let seen = Rc::new(Cell::new([0.0; 3]));
    let (shown, out) = (on.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let entries = [Entry::new(0u8, "Left"), Entry::new(1u8, "Right")];
            let (mut button, mut select, mut stack) =
                (Button::new("Apply"), Select::new("Side", Bind::given(0u8), &entries).sizing(Sizing::Content), Stack::new().id_salt("indented"));
            if shown.get() {
                (button, select, stack) = (button.adjust(&WIDE), select.adjust(&WIDE_SELECT), stack.adjust(&INDENTED));
            }
            let (button, select) = (button.show(ui).rect.width(), select.show(ui).response.rect.width());
            let inside = stack.show(ui, |ui, _| Button::new("Inside").show(ui).rect.left()).inner.unwrap_or_default();
            out.set([button, select, inside]);
        });
    });
    fixture.room(egui::vec2(600.0, 400.0));
    let [plain, adjusted, back] = [false, true, false].map(|now| {
        on.set(now);
        fixture.settle();
        seen.get()
    });
    for (at, (name, by)) in [("button", 40.0), ("select", 60.0), ("stack", 30.0)].into_iter().enumerate() {
        assert!((adjusted[at] - plain[at] - by).abs() < 1.0, "{name}: {} against {}", adjusted[at], plain[at]);
    }
    assert_eq!(back, plain, "the shared look comes back");
}

/// Menu headings in small capitals.
static CAPITALS: Adjust<MenuItemStyle> = Adjust::new("test.capitals", |style, _| style.heading.case = Some(LetterCase::Upper));

#[trial]
fn an_app_sets_menu_headings_in_capitals_and_keeps_their_name() {
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |scope| _ = scope.adjust(&CAPITALS),
            |ui| {
                Stack::new().show(ui, |ui, _| {
                    MenuItem::heading("Add effect").show(ui);
                    MenuItem::new("Blur").show(ui);
                });
            },
        );
    });
    fixture.room(egui::vec2(300.0, 200.0)).settle();
    let painted: Vec<&str> = fixture.texts().iter().map(|text| text.text.as_str()).collect();
    assert!(painted.contains(&"ADD EFFECT") && painted.contains(&"Blur"), "only the heading is in capitals: {painted:?}");
    assert!(fixture.by_label("Add effect").is_some(), "its name stays as written");
}

static HUGE: Adjust<FieldStyle> = Adjust::new("test.huge", |style, _| style.text.scale = 1e30);

#[trial]
fn a_text_scale_beyond_any_text_stops_neither_a_value_nor_a_placeholder() {
    for value in ["", "Wide"] {
        let show = |ui: &mut egui::Ui| drop(TextField::new("Name", Bind::given(value.to_owned())).placeholder("Hint").show(ui));
        Fixture::new(move |ui| with_env(ui, |scope| _ = scope.adjust(&HUGE), show)).settle();
    }
}

static TALL_ROWS: Adjust<ListRowStyle> = Adjust::new("test.tall-rows", |style, _| style.text.scale = 3.0);

/// Every row of an undo list is as high as the next, whatever it holds, and higher only in a larger text.
#[trial]
fn an_undo_lists_rows_are_as_high_as_a_line_of_their_text() {
    let height = |detail: bool, change: fn(&mut Overrides)| {
        let seen = Rc::new(Cell::new(0.0));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            with_env(ui, change, |ui| {
                let list = UndoList::new("Undo").sizing(Sizing::Content);
                let shown = list.show_items(ui, &keyed(&[0_usize, 1, 2], |key| *key), &mut |key, _| {
                    let row = ListRow::new(format!("Step {key}"));
                    if detail { row.detail("12:00") } else { row }
                });
                out.set(shown.response.rect.height());
            });
        });
        fixture.settle();
        seen.get()
    };
    let (plain, detail, tall) = (height(false, |_| {}), height(true, |_| {}), height(false, |scope| _ = scope.adjust(&TALL_ROWS)));
    assert_eq!(detail, plain);
    assert!(tall > plain, "{tall} in the larger text, {plain} without it");
}

static ROW_STRONG: Adjust<ListRowStyle> = Adjust::new("test.row-strong", |style, _| style.text.role = TypeRole::BodyStrong);
static ROW_REGULAR: Adjust<ListRowStyle> = Adjust::new("test.row-regular", |style, _| style.text.weight = Some(TextWeight::Regular));
static FIELD_STRONG: Adjust<FieldStyle> = Adjust::new("test.field-strong", |style, _| style.text.role = TypeRole::BodyStrong);
static FIELD_REGULAR: Adjust<FieldStyle> = Adjust::new("test.field-regular", |style, _| style.text.weight = Some(TextWeight::Regular));

/// A text in a semibold role that an app sets regular measures and paints as one in the regular role of that size.
#[trial]
fn an_app_sets_a_semibold_role_in_the_regular_weight() {
    let shown = |change: fn(&mut Overrides), show: fn(&mut egui::Ui) -> egui::Rect| {
        let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
        let out = rect.clone();
        let mut fixture = Fixture::new(move |ui| out.set(with_env(ui, change, show)));
        // Loaded as an app loads them, so there is a semibold face.
        craft_ui::fonts::load(fixture.ctx(), craft_ui::fonts::deflated_default_definitions());
        fixture.settle();
        let text = fixture.texts().iter().find(|text| text.text == "Wavelength").expect("the text is painted").rect;
        (rect.get().size(), text.width())
    };
    let row: fn(&mut egui::Ui) -> egui::Rect = |ui| ListRow::new("Wavelength").show(ui).response.rect;
    let field: fn(&mut egui::Ui) -> egui::Rect = |ui| TextField::new("Name", Bind::given("Wavelength".to_owned())).show(ui).response.rect;
    type Case = (fn(&mut egui::Ui) -> egui::Rect, fn(&mut Overrides), fn(&mut Overrides));
    let cases: [Case; 2] = [
        (row, |scope| _ = scope.adjust(&ROW_STRONG), |scope| _ = scope.adjust(&ROW_STRONG).adjust(&ROW_REGULAR)),
        (field, |scope| _ = scope.adjust(&FIELD_STRONG), |scope| _ = scope.adjust(&FIELD_STRONG).adjust(&FIELD_REGULAR)),
    ];
    for (show, strong, regular) in cases {
        let (plain, strong, regular) = (shown(|_| {}, show), shown(strong, show), shown(regular, show));
        assert_eq!(regular, plain);
        assert!(strong.1 > plain.1, "{strong:?} in the semibold role, {plain:?} in the regular one");
    }
}

static BIG_DETAIL: Adjust<TileStyle> = Adjust::new("test.big-detail", |style, _| style.detail.scale = 4.0);

/// A grid keeps room for a detail an app enlarged where it stands beside the name, as a tile alone does.
#[trial]
fn a_grid_keeps_room_for_an_enlarged_detail_beside_the_name() {
    let height = |change: fn(&mut Overrides)| {
        let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
        let out = rect.clone();
        let mut fixture = Fixture::new(move |ui| {
            let grid = TileGrid::new("Items").sizing(Sizing::Content).caption(CaptionPlace::BelowInline);
            let keys = keyed(&[0_usize], |key| *key);
            let shown = with_env(ui, change, |ui| grid.show_items(ui, &keys, &mut |_, _| Tile::new("Name").detail("Detail")));
            out.set(shown.response.response.rect);
        });
        fixture.settle();
        let detail = fixture.texts().iter().find(|text| text.text == "Detail").expect("the detail is painted").rect;
        assert!(rect.get().expand(0.5).contains_rect(detail), "the detail {detail:?} lies in the grid {:?}", rect.get());
        rect.get().height()
    };
    let (plain, grown) = (height(|_| {}), height(|scope| _ = scope.adjust(&BIG_DETAIL)));
    assert!(grown > plain + 10.0, "{grown} with a detail four times as large, {plain} without");
}
