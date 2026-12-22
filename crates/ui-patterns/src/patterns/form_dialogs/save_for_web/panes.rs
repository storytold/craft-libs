//! The panes of Save for Web: the view tabs, the animation row, the zoom row and the preview panes with their captions.

use super::{
    Animation, Live, SaveForWebOptions, SaveForWebWords, WEB_SPEEDS, WebFormat, WebPictures, WebSlice, WebVariant, WebView, ZOOM_MENU_RULES_AFTER,
    ZOOM_RANGE, ZOOM_STEPS, ZoomWords, download_seconds, four_up_variants,
};
use crate::buttons::Button;
use crate::choice::Segmented;
use crate::contract::{Bind, Entry, Gap, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, TooltipSpec, Trigger, clicked};
use crate::display::{Divider, Shade, Text};
use crate::layout_components::{Row, Stack};
use crate::menu::{Menu, MenuItem};
use crate::patterns::form_dialogs::{PreviewPane, PreviewState, PreviewView, PreviewZoom};
use crate::pickers::Select;
use crate::primitives::{ContentPainterCx, StrokeWidth, TextRun};
use crate::runtime::env::{Env, Label, Units};
use crate::style::TypeRole;
use craft_behavior::{CanvasTransform, PixelSize};
use egui::{Pos2, Rect, Ui, Vec2};

// Keep optional pane actions outside the public SaveForWebWords fields.
craft_ui::words! {
    /// The action that adopts an alternative preview's settings.
    struct VariantWords {
        /// `{pane}` is the name of the alternative preview to adopt.
        use_variant: template "saveForWeb.useVariant" = "Use {pane} settings";
    }
}

/// Whether the zoom row has Preview in Browser.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum BrowserPreview {
    /// No button.
    #[default]
    Hidden,
    /// The button works.
    Available,
    /// The button is disabled and the label is its reason.
    Unavailable(Label),
}

/// A pane of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WebPane {
    /// The document as it is.
    Original,
    /// The encode with the settings (index 0) or one of the 4-Up variants (1 and 2).
    Encoded(usize),
}

/// What the panes read besides the dialog's live state.
pub(super) struct Panes<'p> {
    pub(super) words: &'p SaveForWebWords,
    pub(super) units: &'p Units,
    pub(super) name: &'p str,
    pub(super) size: PixelSize,
    pub(super) pictures: &'p WebPictures,
    pub(super) animation: Option<Animation>,
    pub(super) hint: &'p Label,
    pub(super) options: &'p SaveForWebOptions,
    /// The document's slices, in the order they are drawn: a later one lies over an earlier one.
    pub(super) slices: &'p [WebSlice],
    /// The numbers of the selected slices.
    pub(super) chosen: &'p [u32],
    /// Whether the zoom row has Preview in Browser.
    pub(super) browser: &'p BrowserPreview,
    /// The Download speed of the captions, in Kbps.
    pub(super) speed: f64,
}

/// A click on a slice: its number and whether Shift was held (add to or remove from the selection).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SliceClick {
    pub(super) number: u32,
    pub(super) add: bool,
}

/// What the panes of one pass report.
#[derive(Default)]
struct Reported {
    moved: Option<PreviewView>,
    shown: Option<PreviewView>,
    /// Whether the pane that gave `shown` has a picture, so a fitting `shown` carries the fitted zoom.
    pictured: bool,
    clicked: Option<WebPane>,
    variant: Option<VariantChoice>,
    refit: bool,
    slice: Option<SliceClick>,
    /// A zoom picked in a pane's menu.
    zoom: Option<ZoomPick>,
}

/// A zoom the zoom list or a pane's zoom menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZoomPick {
    /// One of the steps, in percent.
    Percent(u16),
    /// The picture's pixels at one point each.
    Actual,
    /// The whole picture in the panes.
    FitInView,
    /// The whole picture in the panes; the list only.
    FitOnScreen,
    /// A zoom that is none of the steps, as its bits: the list's face shows it. Two such zooms differ, so a change from
    /// one to another reads as a change of the list's value.
    Unlisted(u32),
    /// A fit a pane has laid out, as the bits of its zoom: the list's face shows the zoom. It is no step, even at a
    /// step's zoom, so a pick of that step leaves the fit for the fixed zoom, and neither is the other's value.
    Fitted(u32),
    /// A fit with no picture laid out, which has no zoom yet: the list's face shows Fit in View.
    Fitting,
}

pub(super) struct VariantChoice {
    pub index: usize,
    pub wait_for_refit: bool,
}

/// The view tabs, the play and zoom rows and the panes; a click on a slice goes to `slice` and a press of Preview in
/// Browser sets `browser`. A plain click on a ready 4-Up alternative or its Use settings button returns its variant index.
pub(super) fn show(ui: &mut Ui, panes: &Panes<'_>, live: &mut Live, slice: &mut Option<SliceClick>, browser: &mut bool) -> Option<VariantChoice> {
    let words = panes.words;
    let tabs = [
        Entry::new(WebView::Original, words.original.clone()),
        Entry::new(WebView::Optimized, words.optimized.clone()),
        Entry::new(WebView::TwoUp, words.two_up.clone()),
        Entry::new(WebView::FourUp, words.four_up.clone()),
    ];
    if let Some(view) = Segmented::new(words.view.clone(), Bind::given(live.view), &tabs).show(ui).value().cloned() {
        live.view = view;
    }
    play_row(ui, panes, live);
    zoom_row(ui, panes, live, browser);
    let variant = pane_grid(ui, panes, live, slice);
    zoom_list(ui, panes, live);
    variant
}

/// The zoom `percent` as the zoom list and menu show it.
fn percent_label(words: &ZoomWords, units: &Units, percent: f64) -> Label {
    Label::from(words.zoom_percent.fill(&[("n", units.number(percent, 0..=1).as_str())]))
}

/// The view the panes share after `pick`, or none for a pick that names no zoom.
fn zoomed(shared: &PreviewView, pick: ZoomPick) -> Option<PreviewView> {
    match pick {
        ZoomPick::Percent(percent) => Some(shared.zoomed_to(step_zoom(percent))),
        ZoomPick::Actual => Some(PreviewView::new(CanvasTransform::new(1.0, Vec2::ZERO)).zoom_range(ZOOM_RANGE)),
        // Fit on Screen is not measured apart from Fit in View in this dialog: both fit the panes.
        ZoomPick::FitInView | ZoomPick::FitOnScreen => Some(PreviewView::fitting().zoom_range(ZOOM_RANGE)),
        ZoomPick::Unlisted(_) | ZoomPick::Fitted(_) | ZoomPick::Fitting => None,
    }
}

/// The zoom a pick of the step `percent` sets.
fn step_zoom(percent: u16) -> f32 {
    f32::from(percent) / 100.0
}

/// How far from a step, in percentage points, a zoom still steps as that step does.
const STEP_REACH: f32 = 0.01;

/// The step the panes' zoom is, `Unlisted` for any other zoom, `Fitted` for the zoom of a fit, or `Fitting` while the
/// panes have no zoom. Only the zoom a pick of a step sets is that step: a zoom beside it is another value, so a zoom
/// set there during a wheel run from the step reads as a change of the list's value and ends the run.
fn current_pick(zoom: Option<f32>, fit: bool) -> ZoomPick {
    let Some(zoom) = zoom else { return ZoomPick::Fitting };
    if fit {
        return ZoomPick::Fitted(zoom.to_bits());
    }
    ZOOM_STEPS.iter().copied().find(|step| step_zoom(*step).to_bits() == zoom.to_bits()).map_or(ZoomPick::Unlisted(zoom.to_bits()), ZoomPick::Percent)
}

/// The positions among the steps of the step below `zoom` and the step above it, where there is one. A zoom within
/// `STEP_REACH` of a step shows as that step, so it moves to the steps beside that one.
fn steps_around(zoom: f32) -> (Option<usize>, Option<usize>) {
    let percent = zoom * 100.0;
    let above = ZOOM_STEPS.iter().position(|step| f32::from(*step) > percent + STEP_REACH);
    let below = ZOOM_STEPS.iter().rposition(|step| f32::from(*step) < percent - STEP_REACH);
    (below, above)
}

/// The zoom list at the foot of the panes: the steps, a rule, Actual Pixels, Fit in View and Fit on Screen. A pick
/// zooms every pane, as they share one view.
fn zoom_list(ui: &mut Ui, panes: &Panes<'_>, live: &mut Live) {
    let words = &Env::of(ui).words::<ZoomWords>();
    let mut entries: Vec<Entry<ZoomPick>> =
        ZOOM_STEPS.iter().map(|step| Entry::new(ZoomPick::Percent(*step), percent_label(words, panes.units, f64::from(*step)))).collect();
    entries.push(Entry::separator());
    entries.push(Entry::new(ZoomPick::Actual, words.actual_pixels.clone()));
    entries.push(Entry::new(ZoomPick::FitInView, words.fit_in_view.clone()));
    entries.push(Entry::new(ZoomPick::FitOnScreen, words.fit_on_screen.clone()));
    let current = current_pick(live.zoom(), live.shared.fit);
    let (unlisted, (below, above)) = match live.zoom() {
        // The steps lead the entries, so a step's position among them is its entry's. A zoom between two steps moves
        // to the nearer step on each side, not to an end of the list.
        // The percent is the product the title shows, so the two round alike.
        Some(zoom) => (percent_label(words, panes.units, f64::from(zoom) * 100.0), steps_around(zoom)),
        None => (words.fit_in_view.clone(), (None, None)),
    };
    Row::new().id_salt("zoom-list").show(ui, |ui, _| {
        // Only a pick applies: the rows the keys pass in the open list are proposals, which Escape takes back.
        if let Some(pick) = Select::new(words.zoom_level.clone(), Bind::given(current), &entries)
            .unlisted_label(unlisted.clone())
            .unlisted_between(below, above)
            .lists_every_option()
            .id_salt("zoom-list")
            .show(ui)
            .events
            .committed()
            .copied()
            && let Some(view) = zoomed(&live.shared, pick)
        {
            live.view_to(view);
        }
    });
}

/// The zoom menu a context request on a pane opens: the steps with rules after 66 % and 100 %, a rule, Actual
/// Pixels and Fit in View. Returns the pick.
fn pane_menu(ui: &mut Ui, words: &ZoomWords, units: &Units, pane: &egui::Response) -> Option<ZoomPick> {
    let mut picked = None;
    let _ = Menu::new(words.zoom_menu.clone()).opened_by(pane, Trigger::Context).show(ui, |ui, _| {
        for step in ZOOM_STEPS {
            if MenuItem::new(percent_label(words, units, f64::from(step))).show(ui).ran {
                picked = Some(ZoomPick::Percent(step));
            }
            if ZOOM_MENU_RULES_AFTER.contains(&step) {
                Divider::horizontal().show(ui);
            }
        }
        Divider::horizontal().show(ui);
        for (label, pick) in [(&words.actual_pixels, ZoomPick::Actual), (&words.fit_in_view, ZoomPick::FitInView)] {
            if MenuItem::new(label.clone()).show(ui).ran {
                picked = Some(pick);
            }
        }
    });
    picked
}

/// Play or Pause and the frame readout, for an animation of two frames or more.
fn play_row(ui: &mut Ui, panes: &Panes<'_>, live: &mut Live) {
    let Some(Animation { frames, .. }) = panes.animation.filter(|animation| animation.frames >= 2) else { return };
    let words = panes.words;
    Row::new().id_salt("play").show(ui, |ui, _| {
        let label = if live.playing { words.pause.clone() } else { words.play.clone() };
        if clicked(&Button::new(label).id_salt("play").show(ui)) {
            live.playing = !live.playing;
        }
        let readout = words.frame.fill(&[("frame", (live.frame + 1).to_string().as_str()), ("total", frames.to_string().as_str())]);
        Text::new(Label::from(readout)).show(ui);
    });
}

/// The word of the download speed `kbps`: megabits from 1024 Kbps up.
fn speed_label(words: &SaveForWebWords, units: &Units, kbps: f64) -> String {
    let (word, n) = if kbps >= 1024.0 { (&words.speed_mbps, kbps / 1024.0) } else { (&words.speed_kbps, kbps) };
    word.fill(&[("n", units.number(n, 0..=1).as_str())])
}

/// Preview controls for the view the panes share, and a separate line for the navigation hint.
fn zoom_row(ui: &mut Ui, panes: &Panes<'_>, live: &mut Live, pressed: &mut bool) {
    let words = panes.words;
    Row::new().wrap(true).id_salt("zoom").show(ui, |ui, _| {
        if clicked(&Button::new(words.fit.clone()).id_salt("fit").show(ui)) {
            live.view_to(PreviewView::fitting().zoom_range(ZOOM_RANGE));
        }
        if let Some(view) = PreviewZoom::new(&live.shared).show(ui).view {
            live.shared = view;
        }
        if clicked(&Button::new(words.actual.clone()).id_salt("actual").show(ui)) {
            live.shared = PreviewView::new(CanvasTransform::new(1.0, Vec2::ZERO)).zoom_range(ZOOM_RANGE);
        }
        let speeds: Vec<Entry<usize>> =
            WEB_SPEEDS.iter().enumerate().map(|(at, kbps)| Entry::new(at, Label::from(speed_label(words, panes.units, *kbps)))).collect();
        let current = WEB_SPEEDS.iter().position(|kbps| *kbps == live.speed).unwrap_or(0);
        if let Some(at) = Select::new(words.download_speed.clone(), Bind::given(current), &speeds).id_salt("speed").show(ui).value().copied()
            && let Some(kbps) = WEB_SPEEDS.get(at)
        {
            live.speed = *kbps;
        }
        if !matches!(panes.browser, BrowserPreview::Hidden) {
            let mut button = Button::new(words.preview_browser.clone()).id_salt("browser");
            if let BrowserPreview::Unavailable(reason) = panes.browser {
                button = button.enabled(false).tooltip(TooltipSpec::new(words.preview_browser.clone()).disabled_text(reason.clone()));
            }
            if clicked(&button.show(ui)) {
                *pressed = true;
            }
        }
    });
    Text::new(panes.hint.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
}

/// The panes of the view, two to a row, over the one shared view: the first view any pane reports is applied to all.
/// The rows share the height the dialog has below the zoom row, and scroll when they do not fit it.
fn pane_grid(ui: &mut Ui, panes: &Panes<'_>, live: &mut Live, slice: &mut Option<SliceClick>) -> Option<VariantChoice> {
    let list = live.view.panes();
    let mut reported = Reported::default();
    Stack::new().fill().gap(Gap::Stack).scroll(Scroll::vertical()).id_salt("panes").show(ui, |ui, _| {
        for (line, row) in list.chunks(2).enumerate() {
            Row::new().fill().gap(Gap::Stack).id_salt(line).show(ui, |ui, _| {
                for (at, pane) in row.iter().enumerate() {
                    one_pane(ui, panes, live, *pane, line * 2 + at, &mut reported);
                }
            });
        }
    });
    if let Some(pane) = reported.clicked {
        live.selected = pane;
        if let Some(pending) = &mut live.pending_variant {
            pending.select_optimized = false;
        }
    }
    if reported.slice.is_some() {
        *slice = reported.slice;
    }
    // In a measuring run the panes are not at their size, so what they fitted to it is not what they show.
    if !crate::runtime::measure::active(ui.ctx())
        && let Some(view) = reported.moved.clone().or(reported.shown)
    {
        live.shared = view;
        // A view a gesture returned to fit is laid out in the next pass.
        live.fit_laid_out = reported.moved.is_none() && reported.pictured;
    }
    // A zoom picked in a pane's menu applies over the view the panes showed.
    if let Some(view) = reported.zoom.and_then(|pick| zoomed(&live.shared, pick)) {
        live.view_to(view);
    }
    if reported.refit {
        live.pending_variant = None;
    }
    reported.variant
}

/// One pane with its two caption lines.
fn one_pane(ui: &mut Ui, panes: &Panes<'_>, live: &Live, pane: WebPane, at: usize, reported: &mut Reported) {
    let (first, second) = captions(panes, pane);
    let name = Label::from(panes.words.pane_name.fill(&[
        ("pane", pane_title(panes.words, pane).as_str()),
        ("first", first.as_str()),
        ("second", second.as_str()),
    ]));
    let state = state_of(panes, pane);
    // Among four panes the one whose settings are the dialog's (Optimized, which a click on an alternative adopts into)
    // is outlined; Original never is, though a click selects it.
    let shade = if live.selected == pane { Shade::Normal } else { Shade::Muted };
    Stack::new().fill().id_salt(at).show(ui, |ui, _| {
        let mut preview = PreviewPane::state(name.clone(), state.clone(), &live.shared).click_centres(false).sizing(Sizing::Fill).id_salt("pane");
        if live.view == WebView::FourUp {
            preview = preview.selected(pane == WebPane::Encoded(0));
        }
        if !panes.slices.is_empty() {
            let (slices, chosen) = (panes.slices, panes.chosen);
            preview = preview.overlay(move |painter: &ContentPainterCx, view: CanvasTransform, picture: Rect| {
                paint_slices(painter, view, picture, slices, chosen);
            });
        }
        let shown = preview.show(ui);
        if let Some(pick) = pane_menu(ui, &Env::of(ui).words::<ZoomWords>(), panes.units, &shown.response) {
            reported.zoom = Some(pick);
        }
        reported.refit |= shown.double_clicked;
        let mods = crate::runtime::pointer::frame(ui.ctx()).click_mods;
        let add = mods.shift;
        if let (WebView::FourUp, WebPane::Encoded(index @ (1 | 2))) = (live.view, pane) {
            let adopts = !(add || mods.ctrl || mods.cmd || mods.alt) && shown.single_clicked && variant_ready(panes, live, index);
            if let Some(slice) = shown.clicked.and_then(|point| slice_at(panes.slices, point, adopts)) {
                reported.slice = Some(SliceClick { number: slice.number, add });
            } else if adopts {
                reported.variant = Some(VariantChoice { index, wait_for_refit: true });
            }
        } else {
            if clicked(&shown.response) {
                reported.clicked = Some(pane);
            }
            if let Some(slice) = shown.clicked.and_then(|point| slice_at(panes.slices, point, false)) {
                reported.slice = Some(SliceClick { number: slice.number, add });
            }
        }
        if reported.moved.is_none() {
            reported.moved = shown.view;
        }
        // The first pane with a picture gives the view; one that still waits gives it only while no pane has a picture.
        let pictured = matches!(state, PreviewState::Ready(_));
        if shown.response.rect.is_positive() && (reported.shown.is_none() || (pictured && !reported.pictured)) {
            reported.shown = Some(shown.shown);
            reported.pictured = pictured;
        }
        Stack::new().gap(Gap::Tight).id_salt("caption").show(ui, |ui, _| {
            Text::new(Label::from(first.clone())).role(TypeRole::Caption).shade(shade).id_salt("first").show(ui);
            Text::new(Label::from(second.clone())).role(TypeRole::Caption).shade(shade).id_salt("second").show(ui);
        });
        if let (WebView::FourUp, WebPane::Encoded(index @ (1 | 2))) = (live.view, pane) {
            let title = pane_title(panes.words, pane);
            let words = Env::of(ui).words::<VariantWords>();
            let label = Label::from(words.use_variant.fill(&[("pane", title.as_str())]));
            if clicked(&Button::new(label).enabled(variant_ready(panes, live, index)).id_salt("choose-variant").show(ui)) {
                reported.variant = Some(VariantChoice { index, wait_for_refit: false });
            }
        }
    });
}

/// The topmost slice containing the document point, skipping generated slices when `explicit_only` is set.
fn slice_at(slices: &[WebSlice], point: Pos2, explicit_only: bool) -> Option<&WebSlice> {
    slices.iter().rev().find(|slice| (!explicit_only || !slice.automatic) && slice.rect.contains(point))
}

/// Outlines each slice over the picture with its number; a selected slice has the thicker outline. `picture` is the
/// picture's rectangle on screen and `view` its scale, so the outlines follow the pane's own zoom and pan.
fn paint_slices(painter: &ContentPainterCx<'_>, view: CanvasTransform, picture: Rect, slices: &[WebSlice], chosen: &[u32]) {
    let ink = painter.ink();
    let (thin, thick) = (painter.stroke_width(StrokeWidth::Thin), painter.stroke_width(StrokeWidth::Thick));
    for slice in slices {
        let rect = Rect::from_min_max(picture.min + slice.rect.min.to_vec2() * view.scale, picture.min + slice.rect.max.to_vec2() * view.scale);
        let width = if chosen.contains(&slice.number) { thick } else { thin };
        let corners = vec![rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
        painter.painter.add(egui::Shape::closed_line(corners, egui::Stroke::new(width, ink)));
        let number = slice.number.to_string();
        let inset = painter.style_cx().tokens.space.gap.tight;
        painter.with_draw(|draw| {
            let run = TextRun::new(number.as_str()).role(TypeRole::Caption);
            let corner = rect.left_top() + Vec2::splat(inset);
            let layout = draw.layout(&run, f32::INFINITY);
            draw.galley(corner, &layout);
        });
    }
}

/// Whether the alternative has an encode for the current settings.
fn variant_ready(panes: &Panes<'_>, live: &Live, index: usize) -> bool {
    panes.pictures.variants[index].as_ref().is_some_and(|variant| variant.revision == live.revision && variant.picture.is_ok())
}

/// The pane's name in the accessible tree.
fn pane_title(words: &SaveForWebWords, pane: WebPane) -> String {
    match pane {
        WebPane::Original => words.original.as_str().to_owned(),
        WebPane::Encoded(0) => words.optimized.as_str().to_owned(),
        WebPane::Encoded(index) => words.optimized_variant.fill(&[("name", words.optimized.as_str()), ("number", (index + 1).to_string().as_str())]),
    }
}

/// What the pane's well shows.
fn state_of(panes: &Panes<'_>, pane: WebPane) -> PreviewState {
    match pane {
        WebPane::Original => panes.pictures.original.map_or(PreviewState::Pending(None), PreviewState::Ready),
        WebPane::Encoded(index) => match panes.pictures.variants.get(index).and_then(Option::as_ref) {
            Some(WebVariant { picture: Ok(texture), .. }) => PreviewState::Ready(*texture),
            Some(WebVariant { picture: Err(message), .. }) => PreviewState::Failed(message.clone()),
            None => PreviewState::Pending(None),
        },
    }
}

/// The pane's two caption lines: format, size and proxy mark; download time and colour count.
fn captions(panes: &Panes<'_>, pane: WebPane) -> (String, String) {
    let words = panes.words;
    match pane {
        WebPane::Original => {
            let second = words.original_caption.fill(&[
                ("name", panes.name),
                ("width", panes.size.width.to_string().as_str()),
                ("height", panes.size.height.to_string().as_str()),
            ]);
            (words.original.as_str().to_owned(), second)
        }
        WebPane::Encoded(index) => {
            let Some(variant) = panes.pictures.variants.get(index).and_then(Option::as_ref) else {
                return (words.pane_pending.as_str().to_owned(), String::new());
            };
            let format = pane_format(panes.options, index);
            let mut first = words
                .encoded_caption
                .fill(&[("format", format.extension().to_uppercase().as_str()), ("size", panes.units.file_size(variant.bytes).as_str())]);
            if variant.proxy {
                first.push_str(words.proxy.as_str());
            }
            let mut second = words.download.fill(&[
                ("seconds", download_seconds(variant.bytes, panes.speed).to_string().as_str()),
                ("speed", speed_label(words, panes.units, panes.speed).as_str()),
            ]);
            if let (Some(colors), true) = (variant.colors, format.indexed()) {
                second.push_str(&words.color_count.fill(&[("count", colors.to_string().as_str())]));
            }
            (first, second)
        }
    }
}

/// The format the encoded pane `index` is encoded in.
fn pane_format(options: &SaveForWebOptions, index: usize) -> WebFormat {
    match index {
        0 => options.format,
        _ => four_up_variants(options)[(index - 1).min(1)].format,
    }
}
