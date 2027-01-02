//! [`NavigateBar`]: the options of the Zoom, Rotate View and Hand tools, as members of the app's options bar.

use super::NavigationOptions;
use crate::buttons::Button;
use crate::canvas::{CanvasWords, ViewCommands, ViewTarget};
use crate::choice::{Checkbox, Segmented};
use crate::contract::{Bind, BodyCx, Entry, Gap, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel};
use crate::display::Divider;
use crate::form::Field;
use crate::layout_components::Row;
use crate::runtime::env::{Env, UnitKind};
use crate::text::{InvalidZoom, NumberField, ZoomField};
use craft_behavior::{CanvasView, EditEvents, IconId, Mixed, NumberCodec};
use egui::{Response, Ui};

/// What the navigate bar reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct NavigateBarOutput {
    /// The strip's response.
    pub response: Response,
    /// The view changes of this pass from the Zoom and Angle fields, for a binding that does not write through.
    pub view: EditEvents<CanvasView>,
    /// The zoom field's refused entry of this pass, for the app's alert; `None` when the field took its input.
    pub invalid_zoom: Option<InvalidZoom>,
}

impl Outcome for NavigateBarOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The members of one tool's bar.
#[allow(clippy::large_enum_variant, reason = "built once per frame and matched at once; boxing the Zoom variant would allocate every frame")]
enum Members<'a> {
    Zoom {
        view: Bind<'a, CanvasView>,
        target: ViewTarget,
        options: &'a mut NavigationOptions,
        out: Bind<'a, bool>,
        all_windows: Option<Bind<'a, bool>>,
    },
    RotateView {
        view: Bind<'a, CanvasView>,
        options: Option<&'a mut NavigationOptions>,
    },
    Hand {
        options: &'a mut NavigationOptions,
    },
}

/// The options of a navigation tool (Zoom, Rotate View, Hand), shown as children of the app's options bar, as in
/// Photoshop.
///
/// The members:
///
/// - **Zoom:** Zoom In and Zoom Out as icon segments over the tool's direction, the Zoom field, then Resize Windows to
///   Fit, an optional app-bound Zoom All Windows, and Scrubby Zoom, then 100%, Fit Screen and Fill Screen.
/// - **Rotate View:** the Rotation Angle field and its dial, then Reset View and, with
///   [`rotation_options`](Self::rotation_options), Rotate All Windows.
/// - **Hand:** Scroll All Windows, then 100%, Fit Screen and Fill Screen.
///
/// The fields edit the bound view: Zoom is the canvas view's zoom field (percent, the document's range widened to the
/// current zoom, ladder steps, the centre kept); Angle is in degrees from -180 to 180. The buttons are the
/// [`ViewCommands`]: they act on the canvas that holds the key focus (else the one that held it last), which applies
/// them with its document and eases them under Animated Zoom; their enabled state comes from that canvas. The check
/// boxes write into the [`NavigationOptions`], except the optional app-owned Zoom All Windows binding.
#[must_use = "show the bar's children with `show`"]
#[derive(crate::contract::Pattern)]
pub struct NavigateBar<'a> {
    members: Members<'a>,
}

impl<'a> NavigateBar<'a> {
    /// The Zoom tool's options over `view`, the user's `options` and the tool's direction `out` (Zoom Out picked).
    /// `target` is the document the view shows, the one the canvas is given ([`Canvas::document`](crate::canvas::Canvas::document)).
    pub fn zoom(view: Bind<'a, CanvasView>, target: impl Into<ViewTarget>, options: &'a mut NavigationOptions, out: Bind<'a, bool>) -> Self {
        NavigateBar { members: Members::Zoom { view, target: target.into(), options, out, all_windows: None } }
    }

    /// Adds the app-owned Zoom All Windows option after Resize Windows to Fit. Absent by default,
    /// so apps that do not synchronize document views keep their existing bar. The app owns the
    /// option's default and persistence; this control changes no view or document.
    pub fn zoom_all_windows(mut self, value: Bind<'a, bool>) -> Self {
        if let Members::Zoom { all_windows, .. } = &mut self.members {
            *all_windows = Some(value);
        }
        self
    }

    /// The Rotate View tool's options over `view`.
    pub fn rotate_view(view: Bind<'a, CanvasView>) -> Self {
        NavigateBar { members: Members::RotateView { view, options: None } }
    }

    /// Binds the Rotate View bar's Rotate All Windows checkbox to the user's navigation options.
    pub fn rotation_options(mut self, options: &'a mut NavigationOptions) -> Self {
        if let Members::RotateView { options: held, .. } = &mut self.members {
            *held = Some(options);
        }
        self
    }

    /// The Hand tool's options over the user's `options`.
    pub fn hand(options: &'a mut NavigationOptions) -> Self {
        NavigateBar { members: Members::Hand { options } }
    }

    /// Shows the bar's children.
    pub fn show(self, ui: &mut Ui) -> NavigateBarOutput {
        let NavigateBar { members } = self;
        let env = Env::of(ui);
        let words = env.words::<CanvasWords>();
        let mut events = EditEvents::new();
        let mut invalid_zoom = None;
        let row = Row::new().gap(Gap::Item);
        let shown = match members {
            Members::Zoom { mut view, target, options, mut out, mut all_windows } => row.show(ui, |ui, cx| {
                let directions = [
                    Entry::new(false, words.navigate_zoom_in.clone()).icon(IconId::new("zoom_in")),
                    Entry::new(true, words.navigate_zoom_out.clone()).icon(IconId::new("zoom_out")),
                ];
                Segmented::new(words.navigate_direction.clone(), out.reborrowed(), &directions).show(ui);
                if let Some(Mixed::Same(current)) = view.reborrow().read(cx) {
                    let field = ZoomField::new(words.navigate_zoom.clone(), Some(current), target.document).stepper(true).show(ui);
                    invalid_zoom = field.invalid_zoom;
                    events = write(&mut view, cx, field.view);
                }
                Divider::vertical().show(ui);
                Checkbox::new(Bind::bound(&mut options.zoom_resizes_windows)).label(words.navigate_resize_windows.clone()).show(ui);
                if let Some(value) = all_windows.as_mut() {
                    Checkbox::new(value.reborrowed()).label(words.navigate_zoom_all.clone()).tooltip(words.navigate_zoom_all_tip.clone()).show(ui);
                }
                Checkbox::new(Bind::bound(&mut options.scrubby_zoom))
                    .label(words.navigate_scrubby_zoom.clone())
                    .tooltip(words.navigate_scrubby_zoom_tip.clone())
                    .show(ui);
                Divider::vertical().show(ui);
                view_buttons(ui, &words);
            }),
            Members::RotateView { mut view, mut options } => row.show(ui, |ui, cx| {
                if let Some(Mixed::Same(current)) = view.reborrow().read(cx) {
                    let angle = Field::new(words.navigate_angle.clone()).side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                        let reader = Env::of(ui).units().reader(Some(UnitKind::Degrees));
                        let exponent_reader = reader.clone();
                        let codec = NumberCodec::new(reader, 0).absolute_plus().or_parse(move |text| {
                            let (base, exponent) = text.split_once(['e', 'E'])?;
                            let base = exponent_reader.read(base, None).ok()?;
                            let exponent = exponent.parse::<i32>().ok()?;
                            let value = base * 10f64.powi(exponent);
                            value.is_finite().then_some(value)
                        });
                        NumberField::new(words.navigate_angle.clone(), Bind::given(Some(current.rotation)))
                            .unit_kind(UnitKind::Degrees)
                            .codec(codec)
                            .commit_decimals(0)
                            .range(-180.0..=180.0)
                            .scrub_by_label()
                            // The framework's rate is per point; this control counts physical screen pixels.
                            .scrub_step(f64::from(ui.ctx().pixels_per_point()))
                            .show(ui)
                    });
                    let at = |angle: f64| {
                        let mut turned = current;
                        // The field and the dial already bound their values. Normalizing would fold the clamped -180
                        // endpoint to +180.
                        turned.rotation = angle;
                        turned
                    };
                    if let Some(field) = angle.inner {
                        // A field left empty keeps the angle.
                        events = write(&mut view, cx, field.edit.events.filter_map_or_cancel(|angle| angle).map(at));
                    }
                    // The needle points to the image's top: up at 0 degrees, clockwise for positive angles. A press
                    // sets the angle to the pointer's direction and a drag follows it in whole degrees, also outside
                    // the dial; Shift does not snap here (it does on the canvas), as in the reference application.
                    // The small dial fits the bar's height: a standard one is taller than the options bar, which clips it.
                    let small = |overrides: &mut crate::runtime::env::Overrides| {
                        overrides.values.set(crate::value_drag::DialSize::Small);
                    };
                    let dial = crate::runtime::env::with_env(ui, small, |ui| {
                        crate::value_drag::AngleDial::new(Bind::given(current.rotation))
                            .range(current.rotation.min(-180.0)..=current.rotation.max(180.0))
                            .orientation(crate::value_drag::AngleOrientation::Clockwise)
                            .shift_snap(false)
                            .label(words.navigate_rotation_dial.clone())
                            .show(ui)
                    });
                    events.extend(write(&mut view, cx, dial.events.map(at)));
                }
                Button::command(ViewCommands::ResetRotation).label(words.navigate_reset_view.clone()).show(ui);
                if let Some(options) = options.as_deref_mut() {
                    Checkbox::new(Bind::bound(&mut options.rotate_all_windows))
                        .label(words.navigate_rotate_all.clone())
                        .tooltip(words.navigate_rotate_all_tip.clone())
                        .show(ui);
                }
            }),
            Members::Hand { options } => row.show(ui, |ui, _| {
                Checkbox::new(Bind::bound(&mut options.scroll_all_windows))
                    .label(words.navigate_scroll_all.clone())
                    .tooltip(words.navigate_scroll_all_tooltip.clone())
                    .show(ui);
                Divider::vertical().show(ui);
                view_buttons(ui, &words);
            }),
        };
        NavigateBarOutput { response: shown.output, view: events, invalid_zoom }
    }
}

/// Writes the field's view `edits` through `view` and returns them.
fn write(view: &mut Bind<'_, CanvasView>, cx: &mut BodyCx<'_>, edits: EditEvents<CanvasView>) -> EditEvents<CanvasView> {
    for edit in edits.iter() {
        view.reborrow().write(cx, edit);
    }
    edits
}

/// 100%, Fit Screen and Fill Screen: the view commands the Zoom and Hand bars share.
fn view_buttons(ui: &mut Ui, words: &CanvasWords) {
    Button::command(ViewCommands::ActualPixels).show(ui);
    Button::command(ViewCommands::FitOnScreen).label(words.navigate_fit_screen.clone()).show(ui);
    Button::command(ViewCommands::FillScreen).label(words.navigate_fill_screen.clone()).show(ui);
}
