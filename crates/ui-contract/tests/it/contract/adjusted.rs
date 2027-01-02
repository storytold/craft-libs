//! The suite's check of adjusted looks: it passes a component that reads its open fields whole, and names the field of one
//! that does not.

use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role, Show as _};
use craft_ui::primitives::{PaintShape, TextRun, Wrap};
use craft_ui::style::{ComponentStyle, Insets, Metrics, Stateful, StyleColor, StyleCx, TextLook, TypeRole};
use craft_ui::testing::suite::adjusted_case_until;
use craft_ui::testing::{Registered as _, Story, StoryData, StoryOutput, trial};
use egui::{CornerRadius, Rect, Ui, Vec2, pos2};
use std::sync::atomic::{AtomicBool, Ordering};

/// What a [`Tag`] does wrong with its open fields.
#[derive(Clone, Copy, PartialEq)]
enum Flaw {
    None,
    /// It measures its dot as the token.
    Unmeasured,
    /// It is a text alone, measured in the role it has without an adjustment.
    OtherRole,
    /// It centres its dot in its rect, padding or not.
    OuterRect,
    /// It draws marks `step` apart until its width is full.
    Endless,
}

/// A dot beside a text.
#[derive(craft_ui::contract::Component)]
struct Tag {
    #[common]
    common: Common,
    flaw: Flaw,
}

const DOT: f32 = 12.0;

impl Tag {
    /// The side of its dot.
    fn dot(&self, style: &TagStyle) -> f32 {
        if self.flaw == Flaw::OtherRole { 0.0 } else { style.dot }
    }
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub(crate) struct TagStyle {
    /// The room around the content.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The text.
    #[style(text)]
    pub text: TextLook,
    /// The side of the dot.
    pub dot: f32,
    /// The space between two marks.
    pub step: f32,
    ink: StyleColor,
}

impl Component for Tag {
    const ROLE: Role = Role::GROUP;
    type Style = TagStyle;
    type Output = egui::Response;

    fn style(cx: &StyleCx<'_>, _: TagStyleKey) -> TagStyle {
        TagStyle {
            metrics: Metrics::new().padding(Insets::new(4.0, 4.0, 2.0, 2.0)),
            text: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(cx.tokens.color.text.normal))),
            dot: DOT,
            step: DOT,
            ink: cx.color(cx.tokens.color.text.normal),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let role = if self.flaw == Flaw::OtherRole { TypeRole::Caption } else { cx.style.text.role };
        let dot = if self.flaw == Flaw::Unmeasured { DOT } else { self.dot(cx.style) };
        let text = cx.layout(&TextRun::new(cx.resolved.label).role(role)).size();
        Vec2::new(dot + text.x, text.y.max(dot))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (draw, style) = (ui.draw(), cx.style);
        let content = cx.content_rect;
        let middle = if self.flaw == Flaw::OuterRect { cx.rect.center().y } else { content.center().y };
        let side = self.dot(style);
        let dot = Rect::from_center_size(pos2(content.min.x + side / 2.0, middle), Vec2::splat(side));
        draw.fill(&PaintShape::Rect(dot, CornerRadius::ZERO), style.ink);
        let run = TextRun::new(cx.resolved.label).role(style.text.role).color(style.ink).wrap(Wrap::Elide);
        let layout = draw.layout(&run, content.max.x - dot.max.x);
        draw.galley(pos2(dot.max.x, content.center().y - layout.size().y / 2.0), &layout);
        let mut at = content.min.x;
        while self.flaw == Flaw::Endless && at < content.max.x {
            let next = at + style.step;
            if next <= at {
                STUCK.store(true, Ordering::Relaxed);
            }
            at = next;
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

fn shown(ui: &mut Ui, flaw: Flaw) -> StoryOutput {
    Tag { common: Common::new(), flaw }.label("Tagged").show(ui).into()
}

fn right(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Flaw::None)
}

fn unmeasured(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Flaw::Unmeasured)
}

fn other_role(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Flaw::OtherRole)
}

fn outer_rect(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Flaw::OuterRect)
}

fn endless(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Flaw::Endless)
}

/// Whether the marks of an endless tag no longer come nearer to its end.
static STUCK: AtomicBool = AtomicBool::new(false);

fn check(name: &'static str, show: fn(&mut Ui, &mut StoryData) -> StoryOutput) -> Result<(), String> {
    let registration = Tag::registration();
    let probe = registration.probe().expect("the tag is a component");
    adjusted_case_until(probe, &Story::new(name, show), || STUCK.load(Ordering::Relaxed))
}

#[trial]
fn a_component_that_reads_its_fields_whole_passes() {
    assert_eq!(check("right", right), Ok(()));
}

#[trial]
fn a_field_that_only_the_drawing_reads_is_named() {
    let failure = check("unmeasured", unmeasured).expect_err("the dot leaves the tag");
    assert!(failure.contains("TagStyle.dot"), "{failure}");
    assert!(!failure.contains("TagStyle.metrics"), "{failure}");
}

#[trial]
fn a_text_measured_in_another_role_is_named() {
    let failure = check("other-role", other_role).expect_err("the text is cut");
    assert!(failure.contains("TagStyle.text.role"), "{failure}");
}

#[trial]
fn padding_the_drawing_leaves_out_is_named() {
    let failure = check("outer-rect", outer_rect).expect_err("the dot stands in the padding");
    assert!(failure.contains("TagStyle.metrics.padding.top"), "{failure}");
    assert!(!failure.contains("padding.start"), "{failure}");
}

/// A loop ends its process, so this trial runs itself again in one of its own.
#[trial]
fn a_loop_that_a_value_keeps_from_ending_is_named() {
    const CHILD: &str = "CRAFT_ADJUSTED_LOOP";
    if std::env::var_os(CHILD).is_some() {
        let _ = check("endless", endless);
        return;
    }
    let name = concat!(module_path!(), "::a_loop_that_a_value_keeps_from_ending_is_named");
    let name = name.split_once("::").map_or(name, |(_, name)| name);
    let program = std::env::current_exe().expect("the test executable");
    let output = std::process::Command::new(program).args(["--exact", name]).env(CHILD, "1").output().expect("the test runs again");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the loop ends the process: {said}");
    assert!(said.contains("endless") && said.contains("TagStyle.step"), "{said}");
}
