//! The histogram of RAW Develop's scope as storytold/photocraft#28715 measured it: the part a drag starts in, how far a
//! drag moves its slider, the line under the plot that names the part under the pointer, and the clipping warnings
//! that stand in the Contrast strip.

use std::cell::RefCell;
use std::rc::Rc;

use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::style::DataChannel;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, pos2, vec2};

use super::RawScopeStrip;
use crate::raw::RawDevelopSettings;
use crate::scopes::ChannelMask;
use crate::ui::scopes::{ClippingFrame, ScopeFrame, ScopePanelState, ScopeWords};
use crate::ui::{ChannelColor, HistogramSet, ScopeChannel};

/// Points of the plot, as shares of its width and height, each with the slider a drag from there moves: two points
/// beside each border the issue measured (10, 33, 67 and 90 % of the width under the upper 40 % of the height) and
/// three in the Contrast strip.
const PARTS: [(f32, f32, &str); 13] = [
    (0.08, 0.70, "Blacks"),
    (0.12, 0.70, "Shadows"),
    (0.31, 0.70, "Shadows"),
    (0.35, 0.70, "Exposure"),
    (0.65, 0.70, "Exposure"),
    (0.69, 0.70, "Highlights"),
    (0.88, 0.70, "Highlights"),
    (0.92, 0.70, "Whites"),
    (0.50, 0.43, "Exposure"),
    (0.50, 0.37, "Contrast"),
    (0.50, 0.03, "Contrast"),
    (0.06, 0.30, "Contrast"),
    (0.94, 0.30, "Contrast"),
];

/// RAW Develop's docked scope on its own, over settings and a scope state the trial reads.
struct Rig {
    fixture: Fixture,
    settings: Rc<RefCell<RawDevelopSettings>>,
    state: Rc<RefCell<ScopePanelState>>,
}

/// The scope over default settings in a room `width` points wide.
fn rig(width: f32) -> Rig {
    rig_over(width, RawDevelopSettings::default())
}

/// The scope over `settings` in a room `width` points wide. Its frame has counts and clipped channels at both ends, so
/// the plot shows its zones and both clipping warnings.
fn rig_over(width: f32, settings: RawDevelopSettings) -> Rig {
    let settings = Rc::new(RefCell::new(settings));
    let state = Rc::new(RefCell::new(ScopePanelState::default()));
    let (held, scope) = (Rc::clone(&settings), Rc::clone(&state));
    let mut fixture = Fixture::new(move |ui| {
        let bins = [10_u32; 256];
        let channels = [ScopeChannel::new("rgb", "RGB", ChannelColor::Channel(DataChannel::Luma), &bins, false)];
        let frame = ScopeFrame::histogram(HistogramSet::new(&channels)).clipping(ClippingFrame::new(ChannelMask::R, ChannelMask::B));
        let (mut settings, mut state) = (held.borrow_mut(), scope.borrow_mut());
        RawScopeStrip::new(&mut state, Some(&frame), Bind::bound(&mut *settings)).show(ui);
    });
    fixture.room(vec2(width, 400.0)).settle();
    Rig { fixture, settings, state }
}

impl Rig {
    /// The plot's rect.
    fn plot(&self) -> Rect {
        let name = ScopeWords::default().histogram;
        let tree = self.fixture.tree();
        self.fixture.by_role(Role::IMAGE).into_iter().find(|image| tree.name_of(image.node) == Some(name.as_str())).expect("the plot").rect
    }

    /// The point at the shares `across` and `down` of the plot.
    fn at(&self, across: f32, down: f32) -> Pos2 {
        let plot = self.plot();
        pos2(plot.left() + across * plot.width(), plot.top() + down * plot.height())
    }

    /// The text and the rect of the line under the plot, as the access tree has them; `None` while it names no part.
    fn line(&self) -> Option<(String, Rect)> {
        let plot = self.plot();
        let label = self.fixture.by_role(Role::LABEL).into_iter().find(|label| label.rect.top() >= plot.bottom())?;
        Some((self.fixture.tree().name_of(label.node)?.to_owned(), label.rect))
    }

    /// Tab until the tone zones hold the focus.
    fn focus_zones(&mut self) {
        let name = ScopeWords::default().tone_zones;
        for _ in 0..8 {
            self.fixture.key(Key::Tab, Modifiers::NONE);
            let tree = self.fixture.tree();
            if tree.name_of(tree.focused_key()) == Some(name.as_str()) {
                return;
            }
        }
        panic!("Tab reaches the tone zones");
    }

    /// The Light sliders whose values differ from `before`.
    fn moved_since(&self, before: &RawDevelopSettings) -> Vec<&'static str> {
        let light = |settings: &RawDevelopSettings| {
            [
                ("Blacks", settings.blacks),
                ("Shadows", settings.shadows),
                ("Exposure", settings.exposure),
                ("Highlights", settings.highlights),
                ("Whites", settings.whites),
                ("Contrast", settings.contrast),
            ]
        };
        let (was, now) = (light(before), light(&self.settings.borrow()));
        was.iter().zip(now).filter(|(was, now)| was.1 != now.1).map(|(was, _)| was.0).collect()
    }
}

#[trial]
fn a_drag_in_the_histogram_moves_the_slider_of_the_measured_part_it_starts_in() {
    let mut rig = rig(500.0);
    for (across, down, part) in PARTS {
        let before = rig.settings.borrow().clone();
        let from = rig.at(across, down);
        rig.fixture.drag_at(from, vec2(20.0, 0.0));
        let (across, down) = (across * 100.0, down * 100.0);
        assert_eq!(rig.moved_since(&before), [part], "a drag from {across:.0} % of the plot's width and {down:.0} % of its height");
    }
}

/// The issue measured 1 for each pixel and 0.01 for Exposure, whatever the width of the panel.
#[trial]
fn a_point_of_a_drag_is_one_for_a_slider_and_a_hundredth_of_a_stop_for_exposure_in_a_plot_of_any_width() {
    let travel = 40.0;
    let mut widths = Vec::new();
    for room in [320.0, 760.0] {
        let mut rig = rig(room);
        widths.push(rig.plot().width());
        let in_contrast = rig.at(0.3, 0.2);
        rig.fixture.drag_at(in_contrast, vec2(travel, 0.0));
        let in_exposure = rig.at(0.4, 0.7);
        rig.fixture.drag_at(in_exposure, vec2(travel, 0.0));
        let (contrast, exposure) = (rig.settings.borrow().contrast, rig.settings.borrow().exposure);
        assert!((contrast - travel).abs() < 0.01, "{travel} points move Contrast by {contrast} in a room of {room} points");
        assert!((exposure - travel / 100.0).abs() < 0.001, "{travel} points move Exposure by {exposure} in a room of {room} points");
    }
    assert!((widths[0] - widths[1]).abs() > 100.0, "the two plots differ in width: {widths:?}");
}

#[trial]
fn the_part_under_the_pointer_is_named_with_its_value_in_a_line_under_the_plot() {
    let words = ScopeWords::default();
    let mut rig = rig_over(500.0, RawDevelopSettings { contrast: 25.0, exposure: -1.5, ..Default::default() });
    let plot = rig.plot();
    assert_eq!(rig.line(), None, "no part is named while the pointer is off the plot");

    let in_contrast = rig.at(0.5, 0.2);
    rig.fixture.frame(vec![pointer::moved(in_contrast)]).settle();
    let (text, line) = rig.line().expect("the line names the part under the pointer");
    assert!(text.starts_with(words.contrast.as_str()) && text.ends_with("25"), "the Contrast strip and its value: {text:?}");
    assert!(line.top() >= plot.bottom() && plot.x_range().contains(line.left()), "the line stands under the plot: {line:?} under {plot:?}");

    let in_exposure = rig.at(0.5, 0.7);
    rig.fixture.frame(vec![pointer::moved(in_exposure)]).settle();
    let (text, _) = rig.line().expect("the line names the part under the pointer");
    assert!(text.starts_with(words.exposure.as_str()) && text.ends_with("-1.50"), "Exposure and its value: {text:?}");

    rig.fixture.frame(vec![pointer::moved(plot.center_bottom() + vec2(0.0, 150.0))]).settle();
    assert_eq!(rig.line(), None, "the pointer has left the plot");
}

/// What stands under the scope does not move when the pointer comes over a part.
#[trial]
fn the_line_under_the_plot_has_its_room_while_it_names_no_part() {
    let mut rig = rig(500.0);
    let room = rig.fixture.shown();
    let in_exposure = rig.at(0.5, 0.7);
    rig.fixture.frame(vec![pointer::moved(in_exposure)]).settle();
    assert!(rig.line().is_some(), "the line names the part under the pointer");
    assert_eq!(rig.fixture.shown(), room, "the scope is as high with the line's text as without");
}

#[trial]
fn a_press_on_a_clipping_warning_in_the_contrast_strip_is_the_warnings() {
    let words = ScopeWords::default();
    let mut rig = rig(500.0);
    let warning = rig.fixture.by_label(words.shadow_warning.as_str()).expect("the shadow warning");
    let strip = rig.fixture.by_label(words.contrast.as_str()).expect("the Contrast strip");
    assert!(strip.rect.contains_rect(warning.rect), "the warning stands in the strip: {:?} in {:?}", warning.rect, strip.rect);

    rig.fixture.frame(vec![pointer::moved(warning.center())]).settle();
    assert_eq!(rig.line(), None, "the pointer over the warning is over no part");
    rig.fixture.click(&warning);
    assert!(rig.state.borrow().settings.shadow_warning, "a click on the warning turns it on");
    rig.fixture.drag(&warning, vec2(30.0, 0.0));
    assert_eq!(*rig.settings.borrow(), RawDevelopSettings::default(), "a press on the warning moves no slider");
}

/// The keys start on the middle one of the five parts that stand side by side; Contrast comes after the last of them.
#[trial]
fn page_up_goes_from_the_middle_part_through_the_last_one_to_contrast() {
    let mut rig = rig(500.0);
    rig.focus_zones();
    for (page, part) in [(false, "Exposure"), (true, "Highlights"), (true, "Whites"), (true, "Contrast")] {
        let before = rig.settings.borrow().clone();
        if page {
            rig.fixture.key(Key::PageUp, Modifiers::NONE);
        }
        rig.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        assert_eq!(rig.moved_since(&before), [part], "the arrow steps the part the keys are on");
    }
}

#[trial]
fn the_line_names_the_part_the_keys_are_on_while_the_pointer_is_elsewhere() {
    let words = ScopeWords::default();
    let mut rig = rig(500.0);
    rig.focus_zones();
    assert_eq!(rig.line(), None, "the keys are on no part before the first one");
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let (text, _) = rig.line().expect("the line names the part the keys are on");
    assert!(text.starts_with(words.exposure.as_str()) && text.ends_with("0.05"), "Exposure after one step: {text:?}");
}
