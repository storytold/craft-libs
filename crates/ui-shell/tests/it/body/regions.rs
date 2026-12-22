//! The regions of a body: a filling body placed from this pass's header and footer.

use craft_behavior::Sense;
use craft_ui::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, FooterRegion, Gap, HeaderRegion, Role, ShowContainer as _, Sizing,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::allocate;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Rect, Response, Ui, Vec2};
use std::cell::RefCell;

const AREA: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(410.0, 210.0) };

/// The rects the regions of a `Regioned` took.
#[derive(Clone, Copy, Default)]
struct Took {
    header: Option<Rect>,
    body: Option<Rect>,
    end: Option<Rect>,
    footer: Option<Rect>,
}

/// A container whose header, end region and footer each fill a block of the size given (nothing for `None`).
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Regioned<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    header: Option<Vec2>,
    end: Vec2,
    footer: Vec2,
    /// How many blocks of its size the header and the footer each stack.
    rows: usize,
    took: &'a RefCell<Took>,
}

impl Component for Regioned<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RegionedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Regioned<'_> {
    fn header(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        self.took.borrow_mut().header = self.header.and_then(|size| stacked(ui, size, self.rows));
    }

    fn end(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        self.took.borrow_mut().end = Some(allocate(ui, self.end));
    }

    fn footer(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        self.took.borrow_mut().footer = stacked(ui, self.footer, self.rows);
    }
}

/// Shows a filling `Regioned` at `AREA` with `props` for one frame and returns what its regions took in the frame's
/// first pass, before any discard pass: no region has a size from an earlier pass then.
/// `rows` blocks of `size`, one under the other: the rect they cover.
fn stacked(ui: &mut Ui, size: Vec2, rows: usize) -> Option<Rect> {
    (0..rows).map(|_| allocate(ui, size)).reduce(|a, b| a.union(b))
}

fn first_pass(props: ContainerProps, header: Option<Vec2>) -> Took {
    let took = RefCell::new(Took::default());
    let passes = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    frames.frame(Vec::new(), |ui| {
        let shown = Regioned {
            common: Common::new(),
            props: props.clone(),
            header,
            end: Vec2::new(80.0, 40.0),
            footer: Vec2::new(70.0, 16.0),
            rows: 1,
            took: &took,
        }
        .show_at(ui, AREA, |_, cx| cx.rect);
        took.borrow_mut().body = shown.inner;
        passes.borrow_mut().push(*took.borrow());
    });
    passes.into_inner().first().copied().expect("the frame ran a pass")
}

// Edges snap to whole pixels, so a rectangle may overhang its neighbour by half a point.
const EDGE_SLACK: f32 = 0.5;

#[trial]
fn a_filling_body_lies_between_its_header_and_its_footer_in_the_first_pass() {
    let props = ContainerProps::new().sizing(Sizing::Fill).header(HeaderRegion::new()).footer(FooterRegion::new());
    let took = first_pass(props, Some(Vec2::new(100.0, 20.0)));
    let (header, body, footer) = (took.header.unwrap(), took.body.unwrap(), took.footer.unwrap());
    assert!(body.min.y >= header.max.y - EDGE_SLACK, "the body starts under the header: {header:?} {body:?}");
    assert!(body.max.y <= footer.min.y + EDGE_SLACK, "the body ends at the footer's top: {body:?} {footer:?}");
    assert!(footer.max.y <= AREA.max.y + EDGE_SLACK, "the footer lies inside the container, at its foot: {footer:?}");
}

/// A footer inset keeps the footer's content off the sides and the foot of a container without padding (a
/// full-window dialog's buttons), under the body.
#[trial]
fn a_footer_inset_keeps_the_footer_off_the_sides_and_the_foot() {
    use craft_ui::contract::Pad;
    let footer_of = |footer: FooterRegion| {
        let took = first_pass(ContainerProps::new().sizing(Sizing::Fill).footer(footer), None);
        (took.body.unwrap(), took.footer.unwrap())
    };
    let (_, flush) = footer_of(FooterRegion::new());
    let (body, inset) = footer_of(FooterRegion::new().inset(Pad::Regular));
    assert!(inset.min.x > flush.min.x + EDGE_SLACK, "the inset moves the footer off the start side: {flush:?} {inset:?}");
    assert!(inset.max.y < flush.max.y - EDGE_SLACK, "the inset lifts the footer off the foot: {flush:?} {inset:?}");
    assert!(inset.max.y <= AREA.max.y + EDGE_SLACK, "the inset footer stays inside the container: {inset:?}");
    assert!(body.max.y <= inset.min.y + EDGE_SLACK, "the body ends above the inset footer: {body:?} {inset:?}");
}

/// A row body beside an inline header and before an end region is measured in the line they leave, as it is shown:
/// a wrapping text there shows on one line while the line has room for it, between the header and the end region.
#[trial]
fn a_row_body_between_an_inline_header_and_an_end_region_measures_in_the_line_they_leave() {
    use craft_ui::contract::{BodyLayout, EndRegion, Show as _};
    use craft_ui::display::Text;
    use egui::UiBuilder;
    const WORDS: &str = "File  Edit  Image";
    let props =
        ContainerProps::new().sizing(Sizing::FillWidth).layout(BodyLayout::row()).header(HeaderRegion::new().inline(true)).end(EndRegion::new());
    let took = RefCell::new(Took::default());
    let (text, alone) = (RefCell::new(Rect::NOTHING), RefCell::new(Rect::NOTHING));
    let show = |ui: &mut Ui| {
        ui.scope_builder(UiBuilder::new().max_rect(AREA), |ui| {
            let bar = Regioned {
                common: Common::new(),
                props: props.clone(),
                header: Some(Vec2::new(40.0, 20.0)),
                end: Vec2::new(80.0, 20.0),
                footer: Vec2::ZERO,
                rows: 1,
                took: &took,
            };
            bar.show(ui, |ui, _| *text.borrow_mut() = Text::new(WORDS).show(ui).rect);
        });
        ui.scope_builder(UiBuilder::new().max_rect(AREA.translate(Vec2::new(0.0, 300.0))), |ui| *alone.borrow_mut() = Text::new(WORDS).show(ui).rect);
    };
    let mut frames = Frames::new();
    frames.idle(3, show);
    frames.frame(Vec::new(), show);
    let (text, alone, took) = (*text.borrow(), *alone.borrow(), *took.borrow());
    let (header, end) = (took.header.unwrap(), took.end.unwrap());
    assert!((text.height() - alone.height()).abs() <= EDGE_SLACK, "the text shows on one line: {text:?}, alone {alone:?}");
    assert!(
        text.min.x >= header.max.x - EDGE_SLACK && text.max.x <= end.min.x + EDGE_SLACK,
        "the text lies between {header:?} and {end:?}: {text:?}"
    );
}

/// The content of a body on a line it shares with an inline header or an end region sits on that line's centre, as the
/// end region's does: a title bar's leading text, its title and its trailing text share one centre line with the
/// caption buttons, and a bulk-edit row's check box and field share one.
#[trial]
fn a_body_on_a_line_it_shares_sits_on_the_lines_centre() {
    use craft_ui::contract::Role;
    use craft_ui::contract::{Bind, Show as _};
    use craft_ui::display::Text;
    use craft_ui::sections::GroupBox;
    use craft_ui::shell::{Caption, CaptionFamily, Captions, Frame, Title, TitleBar};
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberField;
    let centre = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect.center().y;
    let mut bar = Fixture::new(|ui| {
        let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
        let _ = TitleBar::new().frame(frame).show_titled(
            ui,
            Title::new("Landscape.psd"),
            |ui, _| {
                Text::new("File  Edit").show(ui);
            },
            |ui, _| {
                Text::new("Share").show(ui);
            },
        );
    });
    bar.idle(4);
    let line = bar.by_role(Role::BUTTON).first().expect("the caption buttons are shown").rect.center().y;
    for label in ["File  Edit", "Landscape.psd", "Share"] {
        assert!((centre(&bar, label) - line).abs() <= EDGE_SLACK, "{label} is centred on the bar's line");
    }
    let mut row = Fixture::new(|ui| {
        let mut apply = true;
        GroupBox::apply("Apply", Bind::bound(&mut apply)).show(ui, |ui, _| {
            NumberField::new("Opacity", Bind::given(Some(80.0))).show(ui);
        });
    });
    row.idle(4);
    let check = row.by_role(Role::CHECK_BOX).first().expect("the check box is shown").rect.center().y;
    assert!((centre(&row, "Opacity") - check).abs() <= EDGE_SLACK, "the field and the check box share a centre line");
}

/// A footer of several rows, in a container whose parent spaces its own children differently: the container is as
/// tall as its footer takes when shown, so nothing in the footer lies past its edge (where an enclosing clip cuts it).
#[trial]
fn a_footer_of_several_rows_lies_inside_its_container_whatever_the_parent_spacing() {
    let took = RefCell::new(Took::default());
    let shown = RefCell::new(Rect::NOTHING);
    let show = |ui: &mut Ui| {
        Slab::new(ContainerProps::new().body_gap(Gap::Section)).show_at(ui, AREA, |ui, _| {
            let regioned = Regioned {
                common: Common::new(),
                props: ContainerProps::new().footer(FooterRegion::new()),
                header: None,
                end: Vec2::ZERO,
                footer: Vec2::new(70.0, 16.0),
                rows: 3,
                took: &took,
            };
            *shown.borrow_mut() = regioned.show(ui, |ui, _| allocate(ui, Vec2::new(70.0, 16.0))).output.rect;
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, show);
    let (footer, rect) = (took.borrow().footer.expect("the footer ran"), *shown.borrow());
    assert!(footer.max.y <= rect.max.y + EDGE_SLACK, "the footer {footer:?} lies inside its container {rect:?}");
}

/// A stacked header of several rows, in a container whose parent spaces its own children differently: the body
/// starts under the header's last row, as the header is placed by the height it measured.
#[trial]
fn a_header_of_several_rows_lies_above_the_body_whatever_the_parent_spacing() {
    let took = RefCell::new(Took::default());
    let body = RefCell::new(None);
    let show = |ui: &mut Ui| {
        Slab::new(ContainerProps::new().body_gap(Gap::Section)).show_at(ui, AREA, |ui, _| {
            let regioned = Regioned {
                common: Common::new(),
                props: ContainerProps::new().header(HeaderRegion::new()),
                header: Some(Vec2::new(70.0, 16.0)),
                end: Vec2::ZERO,
                footer: Vec2::ZERO,
                rows: 3,
                took: &took,
            };
            *body.borrow_mut() = regioned.show(ui, |ui, _| allocate(ui, Vec2::new(70.0, 16.0))).inner;
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, show);
    let (header, body) = (took.borrow().header.expect("the header ran"), body.borrow().expect("the body ran"));
    assert!(body.min.y >= header.max.y - EDGE_SLACK, "the body {body:?} starts under the header {header:?}");
}

/// An end region with a rule is set off from the body by a line along its edge toward the body, the full region's
/// height; without one nothing marks that edge.
#[trial]
fn an_end_region_with_a_rule_has_a_line_along_its_edge_toward_the_body() {
    use craft_ui::contract::EndRegion;
    let edge_lines = |rule: bool| {
        let props = ContainerProps::new().sizing(Sizing::Fill).end(EndRegion::new().full_height(true).rule(rule));
        let took = RefCell::new(Took::default());
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            Regioned {
                common: Common::new(),
                props: props.clone(),
                header: None,
                end: Vec2::new(80.0, 40.0),
                footer: Vec2::ZERO,
                rows: 1,
                took: &took,
            }
            .show_at(ui, AREA, |_, _| ());
        };
        frames.idle(2, &mut show);
        let shapes = frames.frame_shapes(&mut show);
        let end = took.borrow().end.expect("the end region took its block");
        shapes
            .iter()
            .map(egui::Shape::visual_bounding_rect)
            .filter(|line| line.is_finite() && line.width() <= 2.0 && line.height() >= AREA.height() / 2.0 && line.center().x <= end.min.x + 2.0)
            .count()
    };
    assert!(edge_lines(true) > edge_lines(false), "the rule draws a line along the end region's edge toward the body");
}

/// The rules between the regions (above and under the header, over the footer, before the end region) each take a
/// band of their own: no rule shares a pixel with the header's, body's, footer's or end region's content, at 1x or 2x,
/// and a rule is one physical pixel wide at both.
#[trial]
fn region_rules_take_their_own_band_at_every_scale() {
    use craft_ui::contract::EndRegion;
    use egui::Shape;
    let rules_at = |pixels_per_point: f32| {
        let props = ContainerProps::new()
            .sizing(Sizing::Fill)
            .header(HeaderRegion::new().rule(true).rule_above(true))
            .footer(FooterRegion::new().rule(true))
            .end(EndRegion::new().full_height(true).rule(true));
        let took = RefCell::new(Took::default());
        let mut frames = Frames::new();
        frames.pixels_per_point(pixels_per_point);
        let mut show = |ui: &mut Ui| {
            let shown = Regioned {
                common: Common::new(),
                props: props.clone(),
                header: Some(Vec2::new(100.0, 20.0)),
                end: Vec2::new(80.0, 40.0),
                footer: Vec2::new(70.0, 16.0),
                rows: 1,
                took: &took,
            }
            .show_at(ui, AREA, |_, cx| cx.rect);
            took.borrow_mut().body = shown.inner;
        };
        frames.idle(2, &mut show);
        let shapes = frames.frame_shapes(&mut show);
        // Each rule's band, the segment's run as wide across it as its stroke, and its width in physical pixels.
        let bands: Vec<(Rect, f32)> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { points: [a, b], stroke } => {
                    let half = stroke.width / 2.0;
                    let run = Rect::from_two_pos(*a, *b);
                    let across = if (a.y - b.y).abs() <= (a.x - b.x).abs() { Vec2::new(0.0, half) } else { Vec2::new(half, 0.0) };
                    Some((run.expand2(across), stroke.width * pixels_per_point))
                }
                _ => None,
            })
            .collect();
        let took = *took.borrow();
        let regions = [("header", took.header), ("body", took.body), ("footer", took.footer), ("end", took.end)];
        for (band, _) in &bands {
            for (name, region) in regions {
                let region = region.unwrap_or_else(|| panic!("the {name} ran"));
                let shared = band.intersect(region);
                assert!(
                    shared.width() <= 1e-3 || shared.height() <= 1e-3,
                    "at {pixels_per_point}x a rule {band:?} lies over the {name}'s content {region:?}"
                );
            }
        }
        bands
    };
    let (one, two) = (rules_at(1.0), rules_at(2.0));
    assert!(one.len() >= 4 && two.len() == one.len(), "the four rules draw at both scales: {} and {}", one.len(), two.len());
    for ((_, at_one), (_, at_two)) in one.iter().zip(&two) {
        let one_pixel = |width: &f32| (width - 1.0).abs() < 1e-3;
        assert!(one_pixel(at_one) && one_pixel(at_two), "a rule is {at_one} px wide at 1x and {at_two} px at 2x");
    }
}

/// The rule under the header of a container in an OS window of its own takes a band as wide as the window paints it,
/// beside a main window at another scale too: with a window that reports its place and its scale, one that reports its
/// scale alone, as Wayland tells no window its place, and one that reports its place alone, which paints at 1x whatever
/// its monitor's scale.
#[trial]
fn a_windows_header_rule_takes_the_band_its_window_paints() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_host::target::ShellInfo;
    use craft_ui::contract::{Mount, Overlay, Props as _};
    use craft_ui::runtime::InstallSpec;
    use craft_ui::testing::windows::FakeSystem;
    use craft_ui_test_kit::windows::Windows;
    use egui::{Shape, ViewportId, ViewportInfo};
    let at = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let band_and_rule = |main: f32, place: Option<Rect>, scale: Option<f32>| {
        let system = std::sync::Arc::new(FakeSystem::new());
        system.set_monitors(vec![Monitor::new(MonitorKey::new("dense", [3840, 2160]), [0, 0], [3840, 2160], 2.0)]);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
        windows.root_info(ViewportInfo { native_pixels_per_point: Some(main), ..ViewportInfo::default() });
        let took = RefCell::new(Took::default());
        let mut shapes = Vec::new();
        for _ in 0..3 {
            // Given anew each frame: the kit's window reports a place once it was sized.
            windows.child_info(ViewportInfo { inner_rect: place, outer_rect: place, native_pixels_per_point: scale, ..ViewportInfo::default() });
            let out = windows.frame(vec![], vec![], |ui| {
                let props = ContainerProps::new().mount(Mount::viewport(Overlay::floating())).header(HeaderRegion::new().rule(true));
                let header = Some(Vec2::new(100.0, 20.0));
                let window = Regioned { common: Common::new(), props, header, end: Vec2::ZERO, footer: Vec2::ZERO, rows: 1, took: &took };
                window.label("Window").id_salt("window").show(ui, |ui, cx| {
                    took.borrow_mut().body = Some(cx.rect);
                    allocate(ui, Vec2::new(100.0, 40.0));
                });
            });
            shapes = out.shapes;
        }
        let rule = shapes.iter().filter(|(id, _)| *id != ViewportId::ROOT).flat_map(|(_, shapes)| shapes).find_map(|shape| match shape {
            Shape::LineSegment { stroke, .. } => Some(stroke.width),
            _ => None,
        });
        let took = took.into_inner();
        let (header, body) = (took.header.expect("the header ran"), took.body.expect("the body ran"));
        (body.top() - header.bottom(), rule.expect("the window paints the rule"))
    };
    let reports = [
        ("its place and scale", 2.0, at, Some(1.0)),
        ("its place and scale", 1.0, at, Some(2.0)),
        ("its scale alone", 2.0, None, Some(1.0)),
        ("its scale alone", 1.0, None, Some(2.0)),
        ("its place alone", 1.0, at, None),
        ("its place alone", 2.0, at, None),
    ];
    let off: Vec<String> = reports
        .into_iter()
        .filter_map(|(report, main, place, scale)| {
            let (band, rule) = band_and_rule(main, place, scale);
            let window = format!("a window that reports {report} ({scale:?}), beside a main window at {main}x");
            ((band - rule).abs() > 1e-3).then(|| format!("{window}: a band of {band} pt for a rule of {rule} pt"))
        })
        .collect();
    assert!(off.is_empty(), "{off:#?}");
}

/// What a `RuledHeader` took: its header's block and its trailing controls' block, and the room its header hook read
/// (`BodyCx::header_room`).
#[derive(Clone, Copy, Default)]
struct HeaderTook {
    header: Option<Rect>,
    controls: Option<Rect>,
    room: Option<f32>,
}

/// A container whose header fills a block of `header`'s size and whose trailing controls, when `controls` is not
/// zero, fill one of that size.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct RuledHeader<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    header: Vec2,
    controls: Vec2,
    took: &'a RefCell<HeaderTook>,
}

impl Component for RuledHeader<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RuledHeaderStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for RuledHeader<'_> {
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let mut took = self.took.borrow_mut();
        took.header = Some(allocate(ui, self.header));
        took.room = cx.header_room();
    }

    fn controls(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if self.controls != Vec2::ZERO {
            self.took.borrow_mut().controls = Some(allocate(ui, self.controls));
        }
    }
}

/// Shows a filling `RuledHeader` at `AREA` with `props` for two idle frames and one painted frame: what its header and
/// controls took in that last frame, and the top of the rule under the header.
fn ruled_header(props: ContainerProps, header: Vec2, controls: Vec2) -> (HeaderTook, f32) {
    let took = RefCell::new(HeaderTook::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        RuledHeader { common: Common::new(), props: props.clone(), header, controls, took: &took }.show_at(ui, AREA, |_, _| ());
    };
    frames.idle(2, &mut show);
    let shapes = frames.frame_shapes(&mut show);
    let took = *took.borrow();
    let row_bottom = took.header.into_iter().chain(took.controls).map(|rect| rect.bottom()).fold(f32::NEG_INFINITY, f32::max);
    let rule = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points: [a, b], stroke } if (a.y - b.y).abs() < 1e-3 && a.y >= row_bottom - EDGE_SLACK => {
                Some(a.y - stroke.width / 2.0)
            }
            _ => None,
        })
        .fold(f32::INFINITY, f32::min);
    assert!(rule.is_finite(), "the rule under the header draws");
    (took, rule)
}

/// A ruled header stands centered between the container's top edge and its rule by the padding the container really
/// has above its regions: with its padding on the start and end edges only there is none, so the header neither rises
/// past the top edge nor keeps room under its row. The padding is on those edges only when the props ask for it, and
/// when the container centers an unwrapped row body in the fixed height it is shown at.
#[trial]
fn a_ruled_header_without_padding_above_keeps_no_room_round_its_row() {
    use craft_ui::contract::{BodyLayout, HeaderRoom, Pad, PadEdges};
    for room in [HeaderRoom::Half, HeaderRoom::Full] {
        let header = HeaderRegion::new().rule(true).room(room);
        let padded = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::Regular).header(header);
        for (case, props) in [("inline edges", padded.clone().pad_edges(PadEdges::Inline)), ("centered row", padded.layout(BodyLayout::row()))] {
            let (took, rule) = ruled_header(props, Vec2::new(100.0, 20.0), Vec2::ZERO);
            let header = took.header.expect("the header took its block");
            let (above, below) = (header.top() - AREA.top(), rule - header.bottom());
            assert!(above >= -EDGE_SLACK, "{room:?}, {case}: the header stays inside the container: {above} above its top edge");
            assert!(
                (above - below).abs() <= EDGE_SLACK,
                "{room:?}, {case}: the header stands centered between the top edge and the rule: {above} above, {below} below"
            );
            assert_eq!(took.room, Some(0.0), "{room:?}, {case}: the header hook reads no room round its row");
        }
    }
}

/// A `HeaderRoom::Full` header keeps its whole room while the container's rect holds the header with that room and a
/// body shorter than a control row at its own height, and keeps `HeaderRoom::Half`'s room in a rect too short for that.
#[trial]
fn a_full_room_header_keeps_its_room_while_a_short_body_fits() {
    use craft_ui::contract::{HeaderRoom, Pad};
    let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::Regular).header(HeaderRegion::new().rule(true).room(HeaderRoom::Full));
    let (tall, rule) = ruled_header(props.clone(), Vec2::new(100.0, 20.0), Vec2::ZERO);
    let full = tall.room.expect("a ruled header has a room");
    // The empty body adds nothing: the container needs its header, the rule and its bottom padding.
    let needs = rule - AREA.top() + 1.0 + full;
    // An empty body, and one a few points high: both are shorter than a control row and count at their own height.
    for body in [0.0, 6.0] {
        let room_at = |height: f32| header_room_in(&props, height, body);
        let kept = (0..=AREA.height() as usize).map(|height| height as f32).find(|&height| room_at(height) >= full - 0.01);
        let kept = kept.expect("the header keeps its whole room in some rect");
        let fits = needs + body;
        assert!((kept - fits).abs() <= 1.0, "a body {body} high: the header keeps its whole room from {kept}, where it fits from {fits}");
        let short = room_at(kept - 1.0);
        assert!((short - full / 2.0).abs() < 0.01, "a body {body} high: a shorter rect leaves the header half its room: {short} against {full}");
    }
    let kept = (needs + 1.0).ceil();
    // A collapsed body counts for nothing, however tall its content: the header keeps its whole room at that height.
    let collapsed = props.clone().collapse(craft_ui::contract::Collapse::new().initially_open(false).animated(false));
    let collapsed_room = header_room_in(&collapsed, kept, 3.0 * full + 100.0);
    assert!((collapsed_room - full).abs() < 0.01, "a collapsed body leaves the header its whole room: {collapsed_room} against {full}");
}

/// A shortened header can release more room than a scrolling body's content needs. The real view, including
/// its horizontal bar, ends at the body line above the footer; taller content still uses all released room.
#[trial]
fn a_shortened_header_keeps_a_capped_scroll_view_above_the_footer() {
    use craft_ui::contract::{HeaderRoom, Pad, Scroll};
    let shown = |height: f32, content: f32, width: f32, scroll: Scroll, footer: f32| {
        let took = RefCell::new(Took::default());
        let view = RefCell::new(Rect::NOTHING);
        let visible = RefCell::new(0.0);
        let props = ContainerProps::new()
            .sizing(Sizing::Content)
            .pad(Pad::Roomy)
            .header(HeaderRegion::new().rule(true).room(HeaderRoom::Full))
            .footer(FooterRegion::new())
            .scroll(scroll);
        let mut frames = Frames::new();
        frames.idle(4, |ui| {
            Regioned {
                common: Common::new(),
                props: props.clone(),
                header: Some(Vec2::new(100.0, 20.0)),
                end: Vec2::ZERO,
                footer: Vec2::new(70.0, footer),
                rows: 1,
                took: &took,
            }
            .show_at(ui, Rect::from_min_size(AREA.min, Vec2::new(AREA.width(), height)), |ui, cx| {
                if !ui.is_sizing_pass() {
                    *view.borrow_mut() = cx.rect;
                    *visible.borrow_mut() = craft_ui::testing::layout::scroll_view(ui).expect("the body has a scrolling view").height();
                }
                allocate(ui, Vec2::new(width, content));
            });
        });
        let took = took.into_inner();
        (took.header.unwrap(), view.into_inner(), took.footer.unwrap(), visible.into_inner())
    };
    for scroll in [Scroll::both(), Scroll::vertical(), Scroll::horizontal(), Scroll::both().overlay(), Scroll::both().strips()] {
        let (full, _, _, _) = shown(200.0, 15.0, 600.0, scroll, 20.0);
        for content in [0.0, 15.0, 25.0, 200.0] {
            let height = if content == 0.0 { 88.0 } else { 99.0 };
            let (header, view, footer, _) = shown(height, content, 600.0, scroll, 20.0);
            assert!(header.top() < full.top() - EDGE_SLACK, "the short container releases header room: {header:?}, {full:?}");
            assert!(view.bottom() <= footer.top() + EDGE_SLACK, "the entire scroll view stays above the footer: {view:?}, {footer:?}");
            assert!((view.bottom() - footer.top()).abs() <= EDGE_SLACK, "the view uses the whole body line: {view:?}, {footer:?}");
            if content > height {
                let bottom_pad = AREA.top() + height - footer.bottom();
                let top_pad = full.top() - AREA.top();
                assert!((bottom_pad - top_pad).abs() <= EDGE_SLACK, "overflowing content uses all released room: {bottom_pad} against {top_pad}");
            }
        }
        // With a footer shorter than the released room, narrow and horizontally overflowing content can fit. The lane
        // belongs to the body line too; otherwise it takes height away from content that could all be visible.
        for width in [100.0, 600.0] {
            for height in [74.0, 79.0, 84.0, 89.0, 94.0, 99.0, 104.0] {
                let (_, _, _, available) = shown(height, 200.0, width, scroll, 6.0);
                for content in [6.0, 15.0, 20.0] {
                    if available < content {
                        continue;
                    }
                    let (header, view, footer, visible) = shown(height, content, width, scroll, 6.0);
                    if header.top() >= full.top() - EDGE_SLACK {
                        continue;
                    }
                    assert!(
                        visible >= content - EDGE_SLACK,
                        "fitting content stays fully visible beside its horizontal lane: {scroll:?}, {width}, {height}, content {content}, {view:?}, visible {visible}"
                    );
                    assert!(view.bottom() <= footer.top() + EDGE_SLACK, "the fitting view and its lane stay above the footer");
                }
            }
        }
        let (_, empty_view, footer, _) = shown(40.0, 200.0, 600.0, scroll, 20.0);
        assert!(empty_view.is_finite() && empty_view.height() == 0.0, "no available body room leaves a finite empty view: {empty_view:?}");
        assert!(empty_view.bottom() <= footer.top() + EDGE_SLACK, "even an empty view stops above the footer");
        let (_, short, _, _) = shown(99.0, 200.0, 600.0, scroll, 20.0);
        let (_, tall, _, _) = shown(200.0, 200.0, 600.0, scroll, 20.0);
        assert!(tall.height() > short.height(), "the full header still leaves the taller container a larger view");
    }
}

/// The room the header hook of a filling `RuledHeader` with `props` reads, shown at `AREA`'s top left `height` high for
/// three idle frames with a body `body` high (none for zero).
fn header_room_in(props: &ContainerProps, height: f32, body: f32) -> f32 {
    let took = RefCell::new(HeaderTook::default());
    let at = Rect::from_min_size(AREA.min, Vec2::new(AREA.width(), height));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let header = RuledHeader { common: Common::new(), props: props.clone(), header: Vec2::new(100.0, 20.0), controls: Vec2::ZERO, took: &took };
        header.show_at(ui, at, |ui, _| {
            if body > 0.0 {
                ui.allocate_space(Vec2::new(50.0, body));
            }
        });
    };
    frames.idle(3, &mut show);
    took.into_inner().room.expect("a ruled header has a room")
}

/// The header hook reads the room a ruled header keeps round its row: as much as the header has above it, and none
/// for a header with no rule.
#[trial]
fn the_header_hook_reads_the_room_round_a_ruled_header() {
    use craft_ui::contract::{HeaderRoom, Pad};
    for room in [HeaderRoom::Half, HeaderRoom::Full] {
        let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::Regular).header(HeaderRegion::new().rule(true).room(room));
        let (took, _) = ruled_header(props, Vec2::new(100.0, 20.0), Vec2::ZERO);
        let above = took.header.expect("the header took its block").top() - AREA.top();
        let read = took.room.expect("a ruled header has a room");
        assert!(read > 0.0 && (read - above).abs() <= EDGE_SLACK, "{room:?}: the hook reads the room above the row: {read} against {above}");
    }
    let took = RefCell::new(HeaderTook::default());
    let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::Regular).header(HeaderRegion::new());
    let mut frames = Frames::new();
    frames.idle(2, &mut |ui: &mut Ui| {
        RuledHeader { common: Common::new(), props: props.clone(), header: Vec2::new(100.0, 20.0), controls: Vec2::ZERO, took: &took }.show_at(
            ui,
            AREA,
            |_, _| (),
        );
    });
    let took = *took.borrow();
    assert!(took.header.is_some(), "the unruled header shows");
    assert_eq!(took.room, None, "a header with no rule has no room");
}

/// A trailing control taller than the header's content stands in the header's row: the room a ruled header keeps under
/// its row lies under the control too, so the control does not reach the rule and the row stays centered between the
/// top edge and the rule.
#[trial]
fn a_tall_trailing_control_keeps_the_room_under_a_ruled_header() {
    use craft_ui::contract::Pad;
    let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::Regular).header(HeaderRegion::new().rule(true).trailing(true));
    let (took, rule) = ruled_header(props, Vec2::new(100.0, 20.0), Vec2::new(30.0, 40.0));
    let (header, controls) = (took.header.expect("the header took its block"), took.controls.expect("the controls took their block"));
    let top = header.top().min(controls.top());
    let (above, below) = (top - AREA.top(), rule - controls.bottom());
    assert!(below > EDGE_SLACK, "the control stands off the rule: {below} between them");
    assert!((above - below).abs() <= EDGE_SLACK, "the row stands centered between the top edge and the rule: {above} above, {below} below");
}

#[trial]
fn a_padded_header_keeps_its_upper_rule_above_its_content() {
    use craft_ui::contract::Pad;
    let took = RefCell::new(HeaderTook::default());
    let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::Regular).header(HeaderRegion::new().rule(true).rule_above(true));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        RuledHeader { common: Common::new(), props: props.clone(), header: Vec2::new(100.0, 20.0), controls: Vec2::ZERO, took: &took }.show_at(
            ui,
            AREA,
            |_, _| (),
        );
    };
    frames.idle(2, &mut show);
    let shapes = frames.frame_shapes(&mut show);
    let header = took.borrow().header.expect("the header took its block");
    let rules: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points: [a, b], stroke } if (a.y - b.y).abs() < 1e-3 => Some((a.y, stroke.width)),
            _ => None,
        })
        .collect();
    assert_eq!(rules.len(), 2, "both header rules are painted");
    let upper = rules.iter().min_by(|a, b| a.0.total_cmp(&b.0)).expect("the upper rule");
    assert!(upper.0 + upper.1 / 2.0 <= header.top() + EDGE_SLACK, "the upper rule {upper:?} stays above the header {header:?}");
}
