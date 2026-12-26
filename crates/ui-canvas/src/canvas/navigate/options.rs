//! `NavigationOptions`: the user's navigation choices (Photoshop's Preferences, General, Tools and Enhanced Controls
//! rows), which the app owns and hands to the navigation pieces and the view tools.

use super::PageKey;

pub use craft_behavior::MiddleButton;

/// The navigation choices, with Photoshop's defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct NavigationOptions {
    /// General, Animated Zoom: a zoom command, a Zoom tool click and a Navigator zoom ease on the canvas, and a held Zoom
    /// tool press zooms continuously; the wheel and a pinch follow the input at once. On.
    pub animated_zoom: bool,
    /// General, Zoom Resizes Windows (also the Zoom tool's Resize Windows to Fit). Off.
    pub zoom_resizes_windows: bool,
    /// General, Zoom Clicked Point to Center: a Zoom tool click centres the clicked point. Off.
    pub zoom_clicked_point_to_center: bool,
    /// A Zoom tool zoom-out click at the minimum steps up once. Off.
    pub zoom_out_click_toggles_minimum: bool,
    /// Tools, Enable Flick Panning: a Hand drag released while moving glides on. On.
    pub flick_panning: bool,
    /// Tools, Overscroll: the view may scroll the document past the canvas edge. Off.
    pub overscroll: bool,
    /// The Zoom tool's Scrubby Zoom option: a Zoom tool drag zooms continuously instead of drawing a rectangle. On.
    pub scrubby_zoom: bool,
    /// A zoom rectangle fills the view, as Shift held at its release does, instead of fitting in it. Off.
    pub zoom_rectangle_fills: bool,
    /// The Hand tool's Scroll All Windows option: a Hand drag scrolls every open document's view by the same amount. Off.
    pub scroll_all_windows: bool,
    /// Rotate View, Rotate All Windows: a rotation drag turns every open document to the same absolute angle. Off.
    pub rotate_all_windows: bool,
    /// Holding H below Fit shows a temporary fitted view with no overview frame. Off.
    pub birds_eye_below_fit: bool,
    /// Enhanced Controls, Zoom with Trackpad Pinch. On.
    pub pinch_zooms: bool,
    /// Enhanced Controls, Rotate View with Trackpad: a trackpad rotation turns the view about the pointer, and with
    /// `touch_gestures` a twist of touch fingers about their middle, once the gesture has turned 5°. Off.
    pub trackpad_rotate: bool,
    /// Enhanced Controls, Enable Gestures: a touch screen's two-finger pinch and twist. On.
    pub touch_gestures: bool,
    /// What a plain and a modified wheel do. `Scroll`.
    pub wheel: WheelScheme,
    /// Under the `Scroll` and `Zoom` schemes, a Cmd/Ctrl mouse wheel scrolls sideways by whole notches instead of
    /// zooming; a trackpad and motion finer than a notch still zoom. Off.
    pub ctrl_wheel_sideways: bool,
    /// Under Scroll on Windows/Linux, Ctrl+Shift and a discrete vertical mouse wheel pan one view width minus
    /// 16 screen points. Independent of `ctrl_wheel_sideways`; other gestures retain their existing behavior. Off.
    pub ctrl_shift_wheel_pages: bool,
    /// How many points a wheel line moves the view. 16.
    pub wheel_line: f32,
    /// How many points a key move of the view steps. 10 (the number of [`PageKey::SMALL_STEP`], which the canvas's
    /// own Shift + page keys take as document pixels).
    pub key_line: f32,
    /// A wheel pan eases to its target through the wheel service instead of jumping. Off.
    pub eased_wheel: bool,
    /// A mouse wheel's zoom notch eases to its factor over the passes after the notch, as egui eases a wheel, instead of
    /// zooming at once: a zoom-modifier notch, an Alt + wheel notch under the Scroll scheme and a plain notch under the
    /// Zoom scheme. A pinch and a trackpad's small steps still zoom at once. Off.
    pub eased_wheel_zoom: bool,
    /// A touchpad's scroll glides on after the fingers lift. Off.
    pub touchpad_glide: bool,
    /// What the middle button does over the canvas background. `Pan`.
    pub middle_button: craft_behavior::MiddleButton,
    /// Whose a middle press on the canvas background is: the canvas's own navigation, or the tool's. `Canvas`.
    pub middle_press: MiddlePress,
    /// The middle-button scroll runs the other way. Off.
    pub invert_middle: bool,
    /// Wheel and pinch zoom run the other way, on a canvas without a view too. Off.
    pub invert_wheel_zoom: bool,
    /// How a middle-button autoscroll feels under [`MiddleButton::AutoScroll`]. [`MiddleAutoscrollFeel::Edge`].
    pub middle_autoscroll: MiddleAutoscrollFeel,
    /// A wheel or pinch zoom with the pointer off the document (on the pasteboard) keeps the point under the pointer
    /// still instead of the document's nearest point. Off.
    pub zoom_at_pointer_off_document: bool,
}

/// Whose a middle press on a canvas with a view is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MiddlePress {
    /// The canvas's: a middle drag pans the view or the press latches an autoscroll, as [`NavigationOptions::middle_button`]
    /// says, and the tool never sees it.
    #[default]
    Canvas,
    /// The canvas's as under [`Canvas`](Self::Canvas), and a middle drag also pans the view where it begins on a control
    /// over the artwork that would hold the press, such as a guide: for an app whose controls there do nothing with the
    /// middle button (one that does would act while the view pans). While a drag of the primary or secondary button holds a
    /// part under the pointer, the view stays, as under `Canvas`. Scroll bars keep the press, and under
    /// [`MiddleButton::AutoScroll`](craft_behavior::MiddleButton::AutoScroll) nothing changes. A single shape leaves the
    /// middle button to what is under it with [`Sense::PASSES_MIDDLE`](craft_behavior::Sense::PASSES_MIDDLE) instead.
    CanvasOverControls,
    /// The tool's: the canvas neither pans nor autoscrolls on the middle button, and the tool host offers the press to
    /// the tool (`CanvasTool::takes`) like any other, as on a canvas without a view (an app whose middle drag zooms
    /// on one platform: TextureCraft's 2D view on macOS).
    Tool,
}

impl MiddlePress {
    /// Whether the press is the canvas's, not the tool's.
    pub(in crate::canvas) fn is_canvas(self) -> bool {
        self != MiddlePress::Tool
    }
}

/// How a middle-button autoscroll runs: its speed, what its release does and what ends it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MiddleAutoscrollFeel {
    /// The canvas's one autoscroll rule (`Autoscroll::step`) on the pointer's offset past the dead zone; letting go
    /// after a drag past the drag threshold ends the run.
    #[default]
    Edge,
    /// A document reader's (PdfCraft): the speed grows as the pointer's whole distance from the mark raised to the
    /// power 2.2, times 0.04, in points per second; letting go ends the run only after the held pointer rested past
    /// the dead zone for two stepped passes (a shorter hold is a click, which keeps it); and the run ends when the
    /// canvas loses the focus (a modal over it, another control taking the keys).
    Reader,
}

/// What a plain and a modified wheel do over a canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WheelScheme {
    /// The wheel scrolls; Alt and the zoom modifiers zoom.
    #[default]
    Scroll,
    /// The wheel zooms; Alt scrolls.
    Zoom,
    /// Cmd or Ctrl zooms about the pointer by [`ACROBAT_NOTCH`](Self::ACROBAT_NOTCH) per line; Shift scrolls sideways.
    Acrobat,
    /// A document's: Ctrl/Cmd+wheel zooms by zoom ladder rungs and Shift+wheel scrolls sideways.
    Document,
}

impl WheelScheme {
    /// The zoom factor of one wheel line under [`Acrobat`](Self::Acrobat).
    pub const ACROBAT_NOTCH: f64 = 1.221_402_758;
}

impl Default for NavigationOptions {
    fn default() -> Self {
        Self {
            animated_zoom: true,
            zoom_resizes_windows: false,
            zoom_clicked_point_to_center: false,
            zoom_out_click_toggles_minimum: false,
            flick_panning: true,
            overscroll: false,
            scrubby_zoom: true,
            zoom_rectangle_fills: false,
            scroll_all_windows: false,
            rotate_all_windows: false,
            birds_eye_below_fit: false,
            pinch_zooms: true,
            trackpad_rotate: false,
            touch_gestures: true,
            wheel: WheelScheme::default(),
            ctrl_wheel_sideways: false,
            ctrl_shift_wheel_pages: false,
            wheel_line: 16.0,
            key_line: PageKey::SMALL_STEP,
            eased_wheel: false,
            eased_wheel_zoom: false,
            touchpad_glide: false,
            middle_button: craft_behavior::MiddleButton::default(),
            middle_press: MiddlePress::Canvas,
            invert_middle: false,
            invert_wheel_zoom: false,
            middle_autoscroll: MiddleAutoscrollFeel::Edge,
            zoom_at_pointer_off_document: false,
        }
    }
}
