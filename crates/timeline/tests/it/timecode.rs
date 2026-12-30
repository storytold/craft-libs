//! The timecode field: a drag scrubs a field that is not in edit, and the arrows on the selected text start from its
//! end. The Timecode panel: each row's menu opens from that row and acts on it.

use craft_keymap::Platform;
use craft_timeline::ui::{TimecodeField, TimecodePanel, TimecodePanelSettings, TimecodeRow, TimecodeRowKind, TimecodeSource, TimecodeText};
use craft_timeline::{FrameRate, Tick, TimeFormat};
use craft_ui::contract::{Role, Show as _};
use craft_ui::runtime::env::{WheelScope, with_env};
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, pointer, trial};
use egui::{Event, Key, Modifiers, Ui, Vec2};

/// One and a half seconds: "00:00:01:15" at 30 frames per second.
fn start() -> Tick {
    Tick::from_seconds_f64(1.5)
}

fn field(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    TimecodeField::new("Time", data.bind("time", start()), TimeFormat::timecode(FrameRate::FPS_30)).show(ui).edit.into()
}

fn fixture() -> Fixture {
    let mut fixture = Fixture::story(&Story::new("timecode", field));
    fixture.settle();
    fixture
}

fn time(fixture: &mut Fixture) -> Tick {
    *fixture.data().value("time", start())
}

/// With `wheel_steps`, each wheel notch over the field steps the time a frame, a turn toward the user forward as a
/// video editor's timecode does, in a scope that frees the wheel; without it the wheel leaves the time alone.
#[trial]
fn the_wheel_steps_a_timecode_field_that_asks_for_it() {
    fn stepping(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
        let field = TimecodeField::new("Time", data.bind("time", start()), TimeFormat::timecode(FrameRate::FPS_30));
        let field = field.wheel_steps(true);
        with_env(ui, |env| env.wheel = Some(WheelScope::Free), |ui| field.show(ui)).edit.into()
    }
    for steps in [true, false] {
        let mut fixture = Fixture::story(&Story::new("timecode", if steps { stepping } else { field }));
        fixture.settle();
        let at = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field").rect.center();
        let frame = Tick::from_seconds_f64(1.0 / 30.0);
        fixture.frame(vec![pointer::moved(at)]).idle(1);
        fixture.frame(vec![pointer::wheel_lines(-2.0)]).settle();
        let toward = time(&mut fixture);
        fixture.frame(vec![pointer::wheel_lines(1.0)]).settle();
        let away = time(&mut fixture);
        if steps {
            assert_eq!(toward, start() + frame + frame, "two notches toward the user step two frames forward");
            assert_eq!(away, start() + frame, "a notch away steps a frame back");
        } else {
            assert_eq!((toward, away), (start(), start()), "without wheel_steps the wheel steps nothing");
        }
    }
}

#[trial]
fn a_drag_on_a_timecode_field_moves_the_time() {
    let mut fixture = fixture();
    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    fixture.drag(&target, Vec2::new(20.0, 0.0));
    fixture.settle();
    assert!(time(&mut fixture) > start(), "a drag to the right moved the time on");
}

#[trial]
fn left_on_the_selected_timecode_starts_from_its_last_digit() {
    let mut fixture = fixture();
    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    fixture.click(&target);
    fixture.settle();
    fixture.key(Key::ArrowLeft, Modifiers::NONE);
    fixture.key(Key::Backspace, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    let edited = time(&mut fixture);
    assert!(edited != start() && edited > Tick::from_seconds_f64(1.0), "Backspace took a digit of the frames, not nothing at the start");
}

/// AccessKit's click on the field enters the edit as a pointer click does: the time is selected, so typing replaces it.
#[trial]
fn an_access_click_enters_the_edit_with_the_time_selected() {
    let mut fixture = fixture();
    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &target).settle();
    fixture.type_text("300");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(time(&mut fixture) > Tick::from_seconds_f64(2.5), "the typed time replaced the selected one: {:?}", time(&mut fixture));
}

/// A window in the background that a host drives (a control channel) has the focus only on the frames that carry the
/// input: the click's whole-time selection and the edit survive the frames between, so Left still starts from the last
/// digit, Delete takes that digit, and a click then typing still replaces the whole time.
#[trial]
fn a_timecode_edit_in_a_background_window_keeps_its_selection_between_inputs() {
    let mut fixture = fixture();
    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    let background = |fixture: &mut Fixture| {
        fixture.frame(vec![pointer::window_blurred()]);
        fixture.idle(4);
        fixture.frame(vec![Event::WindowFocused(true)]);
    };
    fixture.click(&target);
    background(&mut fixture);
    fixture.key(Key::ArrowLeft, Modifiers::NONE);
    background(&mut fixture);
    assert_eq!(time(&mut fixture), start(), "nothing is committed before Enter");
    fixture.key(Key::Delete, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    let edited = time(&mut fixture);
    assert!(edited < start() && edited > Tick::from_seconds_f64(1.0), "Delete took the last digit of the frames: {edited:?}");

    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    fixture.click(&target);
    background(&mut fixture);
    fixture.type_text("2000");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(time(&mut fixture) > Tick::from_seconds_f64(10.0), "the typed time replaced the whole time: {:?}", time(&mut fixture));
}

/// Under `TimecodeLook::Video` a good Enter ends the edit and gives up the focus, as Escape does.
#[trial]
fn enter_and_escape_end_the_edit_and_a_time_that_is_no_time_stays_until_escape() {
    let mut fixture = fixture();
    fixture.root_value(craft_timeline::ui::TimecodeLook::Video);
    fixture.settle();
    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    let type_and = |fixture: &mut Fixture, text: &str, key: Key| {
        fixture.click(&target);
        fixture.settle();
        fixture.type_text(text);
        fixture.key(key, Modifiers::NONE);
        fixture.settle();
    };

    type_and(&mut fixture, "100", Key::Enter);
    let entered = time(&mut fixture);
    assert_ne!(entered, start(), "Enter committed the typed time");
    assert!(fixture.focused().is_none(), "a good Enter ends the edit and gives up the focus");

    type_and(&mut fixture, "200", Key::Escape);
    assert_eq!(time(&mut fixture), entered, "Escape put the time back");
    assert!(fixture.focused().is_none(), "Escape ends the edit and gives up the focus");

    type_and(&mut fixture, "abc", Key::Enter);
    assert_eq!(time(&mut fixture), entered, "text that is no time commits nothing");
    assert!(fixture.focused().is_some(), "a bad Enter keeps the field in edit, its text marked");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert_eq!(time(&mut fixture), entered, "Escape after a bad Enter keeps the time");
    assert!(fixture.focused().is_none(), "Escape after a bad Enter ends the edit");
    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    fixture.drag(&target, Vec2::new(20.0, 0.0));
    fixture.settle();
    assert!(time(&mut fixture) > entered, "the field out of edit scrubs again");
}

/// By default a good Enter commits the time and the field keeps the focus.
#[trial]
fn a_standard_enter_commits_and_keeps_the_focus() {
    let mut fixture = fixture();
    let target = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the field");
    fixture.click(&target);
    fixture.settle();
    fixture.type_text("100");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_ne!(time(&mut fixture), start(), "Enter committed the typed time");
    assert!(fixture.focused().is_some(), "the field keeps the focus after a good Enter");
}

fn rows() -> TimecodePanelSettings {
    TimecodePanelSettings::new(
        [TimecodeRowKind::CurrentTime, TimecodeRowKind::Duration, TimecodeRowKind::Remaining]
            .map(|kind| TimecodeRow::new(kind).source(TimecodeSource::Program))
            .to_vec(),
    )
}

fn panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let text = TimecodeText::new(|row| format!("{:?}", row.kind));
    TimecodePanel::new("Timecode", data.bind("settings", rows()), text).show(ui).into()
}

/// The panel with its first time grown to its width, in the video look (the monitor first in each caption).
fn grown_panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let text = TimecodeText::new(|row| format!("{:?}", row.kind));
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(craft_timeline::ui::TimecodeLook::Video);
        },
        |ui| TimecodePanel::new("Timecode", data.bind("settings", rows()), text).scale(craft_timeline::ui::TimecodeScale::Grown).show(ui).into(),
    )
}

/// By default every row's time keeps the timecode type, whatever the panel's width, and each caption names the kind
/// first.
#[trial]
fn a_standard_panel_keeps_its_times_in_the_timecode_type_and_names_the_kind_first() {
    let mut fixture = Fixture::story(&Story::new("timecode panel", panel));
    let value = |fixture: &mut Fixture, width: f32| {
        fixture.room(Vec2::new(width, 350.0));
        fixture.settle();
        fixture.texts().iter().find(|run| run.text == "CurrentTime").expect("the first value is painted").rect
    };
    let (narrow, wide) = (value(&mut fixture, 200.0), value(&mut fixture, 600.0));
    assert!((wide.height() - narrow.height()).abs() < 0.5, "the time keeps its size: {narrow:?} vs {wide:?}");
    assert!(fixture.by_label("Current Time \u{b7} Program: CurrentTime").is_some(), "the caption names the kind first");
}

#[trial]
fn the_first_row_grows_with_the_panel_and_stays_inside_it() {
    let mut fixture = Fixture::story(&Story::new("timecode panel", grown_panel));
    fixture.room(Vec2::new(300.0, 110.0));
    fixture.settle();
    let first_name = "Program \u{b7} Current Time: CurrentTime";
    let second_name = "Program \u{b7} Duration: Duration";
    let third_name = "Program \u{b7} Remaining: Remaining";
    let small = fixture.by_label(first_name).expect("the first row remains").rect;
    let small_value = fixture.texts().iter().find(|run| run.text == "CurrentTime").expect("the first value is painted").rect;
    let add = fixture.by_label("Add a timecode row").expect("the add button remains").rect;
    assert!(small.bottom() <= add.top(), "the first row stays above Add");
    // The video look hides the rows past the panel's height, later rows first.
    assert!(fixture.by_label(third_name).is_none(), "later rows are dropped first");
    if let Some(second) = fixture.by_label(second_name) {
        assert!(second.rect.bottom() <= add.top() + 0.5, "a placed row stays above Add");
    }

    let narrow_value = |fixture: &mut Fixture, width: f32| {
        fixture.room(Vec2::new(width, 350.0));
        fixture.settle();
        fixture.texts().iter().find(|run| run.text == "CurrentTime").expect("the first value is painted").rect
    };
    let narrow = narrow_value(&mut fixture, 120.0);
    let large_value = narrow_value(&mut fixture, 300.0);
    assert!(large_value.height() > narrow.height(), "the painted value grows with the panel's width");
    assert!(large_value.height() >= small_value.height(), "a taller panel does not shrink the value");
    let large = fixture.by_label(first_name).expect("the first row").rect;
    let second = fixture.by_label(second_name).expect("the second row fits").rect;
    let third = fixture.by_label(third_name).expect("the third row fits").rect;
    let add = fixture.by_label("Add a timecode row").expect("the add button").rect;
    assert!(large.width() <= 300.0 && large.bottom() <= second.top());
    assert!(second.top() - large.bottom() < large.height(), "the rows stack right under the first, not at the panel's bottom");
    assert!(second.bottom() <= third.top() && third.bottom() <= add.top());
    assert!(add.bottom() <= 350.0, "the panel's contents stay in its room");
    assert!(add.top() - third.bottom() > large.height(), "Add keeps to the panel's bottom edge under the stacked rows");
}

/// A panel too short for its rows scrolls them: a row past its height is still there, and the wheel brings it into view
/// above Add with its menu, as the rows were all shown before the panel kept to its room.
#[trial]
fn rows_past_a_short_panels_height_scroll_into_view() {
    let mut fixture = Fixture::story(&Story::new("timecode panel", panel));
    fixture.room(Vec2::new(300.0, 110.0));
    fixture.settle();
    let third_name = "Remaining \u{b7} Program: Remaining";
    let first = fixture.by_label("Current Time \u{b7} Program: CurrentTime").expect("the first row").rect;
    for _ in 0..4 {
        fixture.frame(vec![pointer::moved(first.center())]);
        fixture.frame(vec![pointer::wheel(-40.0)]);
        fixture.idle(30);
    }
    let add = fixture.by_label("Add a timecode row").expect("the add button").rect;
    let third = fixture.by_label(third_name).expect("the third row is reachable");
    let shown = fixture.visible(&third).expect("the wheel scrolled the third row into view").rect;
    assert!(shown.bottom() <= add.top() + 0.5, "the scrolled row lies above Add: {shown:?} over {add:?}");
}

fn kinds(fixture: &mut Fixture) -> Vec<TimecodeRowKind> {
    fixture.data().value("settings", rows()).rows.iter().map(|row| row.kind).collect()
}

fn open_menu_by_key(fixture: &mut Fixture, readout: &str, key: Key, modifiers: Modifiers) {
    let target = fixture.by_label(readout).expect("the readout");
    fixture.click(&target);
    fixture.settle();
    fixture.key(key, modifiers);
    fixture.settle();
}

#[trial]
fn a_rows_menu_opens_from_a_secondary_click_or_the_menu_keys_and_acts_on_that_row() {
    use TimecodeRowKind::{CurrentTime, Duration, MediaTime, Remaining};
    let mut fixture = Fixture::story(&Story::new("timecode panel", panel));
    // The Menu key is a PC key: a Mac keyboard has none, and the shell does not read it there.
    fixture.os(Platform::Linux);
    fixture.settle();
    let second = "Duration \u{b7} Program: Duration";
    let target = fixture.by_label(second).expect("the second readout");
    fixture.click(&target);
    fixture.settle();
    assert!(fixture.by_label("Remove Row").is_none(), "a primary click opens no menu");
    assert_eq!(kinds(&mut fixture), [CurrentTime, Duration, Remaining], "a primary click changes nothing");

    let at = target.center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    let remove = fixture.by_label("Remove Row").expect("a secondary click on the row opens its menu");
    fixture.click(&remove);
    fixture.settle();
    assert_eq!(kinds(&mut fixture), [CurrentTime, Remaining], "Remove Row removed the row the menu opened from");

    open_menu_by_key(&mut fixture, "Remaining \u{b7} Program: Remaining", Key::F10, Modifiers::SHIFT);
    let media = fixture.by_label("Media Time").expect("Shift+F10 on the focused row opens its menu");
    fixture.click(&media);
    fixture.settle();
    assert_eq!(kinds(&mut fixture), [CurrentTime, MediaTime], "the menu Shift+F10 opened acted on its row");

    open_menu_by_key(&mut fixture, "Current Time \u{b7} Program: CurrentTime", Key::Menu, Modifiers::NONE);
    let duration = fixture.by_label("Duration").expect("the Menu key on the focused row opens its menu");
    fixture.click(&duration);
    fixture.settle();
    assert_eq!(kinds(&mut fixture), [Duration, MediaTime], "the menu the Menu key opened acted on its row");
}

/// Under `TimecodeLook::Video` an Active row names, first in its caption, the monitor the app read it from; one that
/// read nothing names no monitor.
#[trial]
fn an_active_row_names_the_monitor_it_was_read_from() {
    use craft_timeline::ui::TimecodeShown;
    fn active(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
        let settings = TimecodePanelSettings::new(vec![TimecodeRow::new(TimecodeRowKind::CurrentTime), TimecodeRow::new(TimecodeRowKind::Duration)]);
        let text = TimecodeText::new(|row| match row.kind {
            TimecodeRowKind::CurrentTime => TimecodeShown::new("01").subject("Edit").monitor(Some(TimecodeSource::Source)),
            _ => TimecodeShown::new("--").subject("no sequence").monitor(None),
        });
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(craft_timeline::ui::TimecodeLook::Video);
            },
            |ui| TimecodePanel::new("Timecode", data.bind("settings", settings), text).show(ui).into(),
        )
    }
    let mut fixture = Fixture::story(&Story::new("timecode panel", active));
    fixture.room(Vec2::new(400.0, 300.0));
    fixture.settle();
    let painted: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(painted.iter().any(|text| text == "Source \u{b7} Current Time \u{b7} Edit"), "the resolved monitor comes first: {painted:?}");
    assert!(painted.iter().any(|text| text == "Duration \u{b7} no sequence"), "nothing read names no monitor: {painted:?}");
    assert!(!painted.iter().any(|text| text.contains("Active Monitor")), "no caption names the Active Monitor: {painted:?}");
}

/// A one-row panel showing "00:01:02:03", its times sized by `scale`.
fn one_time(ui: &mut Ui, data: &mut StoryData, scale: craft_timeline::ui::TimecodeScale) -> StoryOutput {
    let settings = TimecodePanelSettings::new(vec![TimecodeRow::new(TimecodeRowKind::CurrentTime)]);
    TimecodePanel::new("Timecode", data.bind("settings", settings), TimecodeText::new(|_| "00:01:02:03".to_owned())).scale(scale).show(ui).into()
}

fn grown_time(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    one_time(ui, data, craft_timeline::ui::TimecodeScale::Grown)
}

fn filling_time(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    one_time(ui, data, craft_timeline::ui::TimecodeScale::FillWidth)
}

/// `TimecodeScale::FillWidth`: the first row's time grows past the type roles with the panel's width, inside the panel,
/// where the grown default stops at the display type.
#[trial]
fn a_filling_panel_scales_its_first_time_to_the_panels_width() {
    let painted = |story: fn(&mut Ui, &mut StoryData) -> StoryOutput, width: f32| {
        let mut fixture = Fixture::story(&Story::new("timecode panel", story));
        fixture.room(Vec2::new(width, 600.0));
        fixture.settle();
        fixture.texts().iter().find(|run| run.text == "00:01:02:03").map(|run| run.rect).expect("the time")
    };
    let grown = painted(grown_time, 900.0);
    let filled = painted(filling_time, 900.0);
    let narrower = painted(filling_time, 700.0);
    assert!(filled.width() > grown.width() + 1.0, "the filling time is wider than the grown one: {filled:?} vs {grown:?}");
    assert!(filled.width() > narrower.width() + 1.0, "it follows the panel's width: {filled:?} vs {narrower:?}");
    assert!(filled.left() >= 0.0 && filled.right() <= 900.0, "it stays inside the panel: {filled:?}");
}

/// FilmCraft's short docked panel: three rows, the first filling the width, in the video look.
fn short_video_panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let text = TimecodeText::new(|row| format!("{:?}", row.kind));
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(craft_timeline::ui::TimecodeLook::Video);
        },
        |ui| TimecodePanel::new("Timecode", data.bind("settings", rows()), text).scale(craft_timeline::ui::TimecodeScale::FillWidth).show(ui).into(),
    )
}

/// Under the video look a panel too short for its rows shows the ones that fit whole above Add and hides the rest,
/// with nothing to scroll, as production's did; the standard look scrolls them
/// (`rows_past_a_short_panels_height_scroll_into_view`).
#[trial]
fn a_short_video_panel_shows_the_rows_that_fit_and_hides_the_rest() {
    for height in [150.0, 180.0, 220.0] {
        let mut fixture = Fixture::story(&Story::new("timecode panel", short_video_panel));
        fixture.room(Vec2::new(1400.0, height));
        fixture.settle();
        let add = fixture.by_label("Add a timecode row").expect("the add button").rect;
        let second = fixture.by_label("Program \u{b7} Duration: Duration").expect("the filling first row leaves room for the second");
        let shown = fixture.visible(&second).expect("the second row shows").rect;
        assert!((shown.height() - second.rect.height()).abs() < 0.5, "at {height} px the second row shows whole: {shown:?} of {:?}", second.rect);
        assert!(second.rect.bottom() <= add.top() + 0.5, "at {height} px the second row stays above Add");
        assert!(fixture.by_label("Program \u{b7} Remaining: Remaining").is_none(), "at {height} px the third row hides");
    }
}

/// The largest glyph side the panel's icon buttons (its "+") resolve to, with `TimecodeLook::Video` or without.
fn add_glyph_side(video: bool) -> f32 {
    let mut fixture = Fixture::story(&Story::new("timecode panel", panel));
    if video {
        fixture.root_value(craft_timeline::ui::TimecodeLook::Video);
    }
    fixture.room(Vec2::new(400.0, 350.0)).settle();
    assert!(fixture.by_label("Add a timecode row").is_some(), "the panel shows its +");
    fixture
        .styles_of(std::any::type_name::<craft_ui::buttons::IconButton<'static>>())
        .iter()
        .filter_map(|seen| seen.looks.icons.first().map(|icon| icon.side))
        .fold(0.0, f32::max)
}

/// The panel's "+" is a small control's glyph by default and a tool glyph, larger, under `TimecodeLook::Video`, as
/// FilmCraft's production drew its "+" at a glyph's size.
#[trial]
fn the_video_panels_add_glyph_is_a_tool_glyph() {
    let (standard, video) = (add_glyph_side(false), add_glyph_side(true));
    assert!(video > standard, "the video +'s glyph ({video}) is larger than the standard one ({standard})");
}

/// The toolbar clock keeps the last tick still as bars gain digits. Enlarging the type grows the
/// well instead of cutting or overlapping the two runs.
#[trial]
fn a_toolbar_clock_keeps_its_digits_and_caption_inside_one_readable_well() {
    use craft_theme::{Contrast, Mode, Rgba, TextSize, contrast_ratio, text_contrast_min};
    use craft_timeline::ui::timecode::toolbar_clock;
    use craft_ui::contract::{LeastWidth, Props as _};
    use craft_ui::runtime::env::Env;
    use std::cell::Cell;
    use std::rc::Rc;

    for (mode, contrast) in [(Mode::Dark, Contrast::Standard), (Mode::Light, Contrast::High)] {
        let value = Rc::new(Cell::new("1:01:00"));
        let shown = value.clone();
        let colors = Rc::new(Cell::new(None));
        let seen = colors.clone();
        let mut fixture = Fixture::new(move |ui| {
            let env = Env::of(ui);
            let palette = &env.tokens.color;
            seen.set(Some((palette.surface.background, palette.accent.indicator)));
            // Keep the floor below the sample so this observes the shaped width at both type sizes.
            toolbar_clock(shown.get(), "B:S:T", "8888:88:88", LeastWidth::Points(64)).automation_key("clock").show(ui);
        });
        fixture.theme(mode, contrast).room(Vec2::new(640.0, 200.0)).settle();
        let check = |fixture: &mut Fixture| {
            let node = *fixture.tree().find_key("clock").first().expect("clock is exposed");
            let tree = fixture.tree();
            assert_eq!(tree.role_of(node), Some(Role::LABEL));
            assert_eq!(tree.value_of(node).or_else(|| tree.name_of(node)), Some(value.get()));
            let well = fixture.target(node).expect("the clock bounds").rect;
            let shapes = fixture.frame_shapes();
            let run = |text: &str| {
                let painted = shapes
                    .iter()
                    .find_map(|shape| match shape {
                        egui::Shape::Text(run) if run.galley.text() == text => Some(run),
                        _ => None,
                    })
                    .expect("the complete run");
                let bounds = painted.galley.mesh_bounds.translate(painted.pos.to_vec2());
                assert!(well.expand(0.5).contains_rect(bounds), "{text}: {bounds:?} in {well:?}");
                let ink = painted.galley.job.sections.first().map(|section| section.format.color).filter(|ink| *ink != egui::Color32::PLACEHOLDER);
                let ink = painted.override_text_color.or(ink).unwrap_or(painted.fallback_color);
                (bounds, Rgba::from(ink), painted.pos.x + painted.galley.size().x)
            };
            let (digits, color, edge) = run(value.get());
            let (caption, _, end) = run("B:S:T");
            assert!(caption.bottom() <= digits.top() && caption.height() < digits.height());
            assert!((edge - end).abs() < 1.0 && edge < well.right());
            let (surface, accent) = colors.get().expect("clock theme");
            let minimum = text_contrast_min(contrast);
            assert!(contrast_ratio(color, surface) >= minimum);
            if contrast_ratio(accent, surface) >= minimum {
                assert_eq!(color, accent);
            }
            (well, edge, digits.height())
        };
        let (first, tick, _) = check(&mut fixture);
        value.set("1000:16:47");
        fixture.settle();
        let (later, edge, normal_digits) = check(&mut fixture);
        assert!((later.width() - first.width()).abs() < 1.0 && (edge - tick).abs() < 1.0);
        fixture.text_size(TextSize::Large).pixels_per_point(1.5).settle();
        let (large, _, large_digits) = check(&mut fixture);
        assert!(large.width() > later.width() && large_digits > normal_digits);
    }
}

/// The panel's readout takes focus for its menu. A toolbar clock has no menu and must not steal
/// the Tab or digits meant for its neighbour.
#[trial]
fn a_toolbar_clock_leaves_tab_and_typing_to_the_time_field() {
    use craft_timeline::ui::timecode::toolbar_clock;
    use craft_ui::contract::LeastWidth;

    let mut fixture = Fixture::story(&Story::new("clock and time", |ui, data| {
        toolbar_clock("1:01:00", "B:S:T", "8888:88:88", LeastWidth::Points(128)).show(ui);
        field(ui, data)
    }));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.type_text("300").key(Key::Enter, Modifiers::NONE).settle();
    assert!(time(&mut fixture) > Tick::from_seconds_f64(2.5), "the field received the typed time");
}
