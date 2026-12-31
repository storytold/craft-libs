//! The panes of Save for Web: the view tabs, the animation row, the zoom row and the preview panes with their captions.

use super::{
    Animation, Live, SaveForWebOptions, SaveForWebWords, WEB_SPEEDS, WebFormat, WebPictures, WebPixel, WebSlice, WebVariant, WebView, ZOOM_RANGE,
    download_seconds, four_up_variants,
};
use crate::buttons::Button;
use crate::choice::Segmented;
use crate::contract::{Bind, Entry, Gap, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, TooltipSpec, clicked};
use crate::display::{Shade, Text};
use crate::layout_components::{Row, Stack};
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

craft_ui::words! {
    /// The readout of the encoded pixel under the pointer, below the panes.
    struct ReadoutWords {
        /// Red, green, blue and alpha (0 to 255), the colour as six hexadecimal digits and its colour table entry.
        readout: template "saveForWeb.pixelReadout" = "R: {r}  G: {g}  B: {b}  Alpha: {alpha}  Hex: {hex}  Index: {index}";
        /// A value of the readout while the pointer is not over an encoded picture.
        no_value: "saveForWeb.pixelReadoutNone" = "--";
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
    /// How the pane grid takes its room: `Fill` for the height left below the zoom row, `FillWidth` for the height of
    /// its panes in a body that scrolls as one.
    pub(super) sizing: Sizing,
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
    clicked: Option<WebPane>,
    variant: Option<VariantChoice>,
    refit: bool,
    slice: Option<SliceClick>,
    /// The encoded pane under the pointer and the point of its picture there.
    hovered: Option<(usize, Pos2)>,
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
    pane_grid(ui, panes, live, slice)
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
            live.shared = PreviewView::fitting().zoom_range(ZOOM_RANGE);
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
/// With [`Panes::sizing`] `Fill` the rows share the height the dialog has below the zoom row, and scroll when they do not
/// fit it.
fn pane_grid(ui: &mut Ui, panes: &Panes<'_>, live: &mut Live, slice: &mut Option<SliceClick>) -> Option<VariantChoice> {
    let list = live.view.panes();
    let mut reported = Reported::default();
    Stack::new().sizing(panes.sizing).gap(Gap::Stack).scroll(Scroll::vertical()).id_salt("panes").show(ui, |ui, _| {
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
        && let Some(view) = reported.moved.or(reported.shown)
    {
        live.shared = view;
    }
    if reported.refit {
        live.pending_variant = None;
    }
    readout_row(ui, panes, reported.hovered);
    reported.variant
}

/// The readout of the encoded pixel under the pointer: red, green, blue, alpha, hex and colour table entry, each `--`
/// while the pointer is off every encoded picture (Original included) or the app gave no pixels for the pane. The
/// entry is `--` for a format without a colour table.
fn readout_row(ui: &mut Ui, panes: &Panes<'_>, hovered: Option<(usize, Pos2)>) {
    let pixel = hovered.and_then(|(index, point)| pixel_under(panes, index, point));
    let words = Env::of(ui).words::<ReadoutWords>();
    let none = words.no_value.as_str().to_owned();
    let channel = |at: usize| pixel.map_or_else(|| none.clone(), |pixel| pixel.rgba[at].to_string());
    let hex = pixel.map_or_else(|| none.clone(), |WebPixel { rgba: [r, g, b, _], .. }| format!("{r:02X}{g:02X}{b:02X}"));
    let index = pixel.and_then(|pixel| pixel.index).map_or_else(|| none.clone(), |index| index.to_string());
    let text = words.readout.fill(&[
        ("r", channel(0).as_str()),
        ("g", channel(1).as_str()),
        ("b", channel(2).as_str()),
        ("alpha", channel(3).as_str()),
        ("hex", hex.as_str()),
        ("index", index.as_str()),
    ]);
    Text::new(Label::from(text)).role(TypeRole::Caption).id_salt("pixel-readout").show(ui);
}

/// The encoded pixel of pane `index` under `point` of its picture, from the pixels the app gave with it.
fn pixel_under(panes: &Panes<'_>, index: usize, point: Pos2) -> Option<WebPixel> {
    let variant = panes.pictures.variants.get(index)?.as_ref()?;
    let texture = variant.picture.as_ref().ok()?;
    variant.pixels.as_ref()?.under(point, texture.size)
}

/// One pane with its two caption lines.
fn one_pane(ui: &mut Ui, panes: &Panes<'_>, live: &Live, pane: WebPane, at: usize, reported: &mut Reported) {
    let (first, second) = captions(panes, live, pane);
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
        let mut preview = PreviewPane::state(name.clone(), state.clone(), &live.shared)
            .click_centres(false)
            .report_hover(matches!(pane, WebPane::Encoded(_)))
            .sizing(Sizing::Fill)
            .id_salt("pane");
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
        reported.refit |= shown.double_clicked;
        if let (WebPane::Encoded(index), Some(point)) = (pane, shown.hovered) {
            reported.hovered = Some((index, point));
        }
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
        if shown.response.rect.is_positive() {
            reported.shown.get_or_insert(shown.shown);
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

/// The pane's two caption lines: format, size and proxy mark; download time and colour count. The format is of the
/// dialog's settings, so it is left out while the encode shown is from before this pane's format changed: its revision is
/// an earlier one, or the format changed since the last report and the revision moves only at the end of this pass.
fn captions(panes: &Panes<'_>, live: &Live, pane: WebPane) -> (String, String) {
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
            let size = panes.units.file_size(variant.bytes);
            let asked = live.preview_options.as_ref().is_none_or(|asked| pane_format(asked, index) == format);
            let current = live.formats_since.get(index).is_some_and(|since| (*since..=live.revision).contains(&variant.revision));
            let mut first = if asked && current {
                words.encoded_caption.fill(&[("format", format.extension().to_uppercase().as_str()), ("size", size.as_str())])
            } else {
                size
            };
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

/// The formats the encoded panes are encoded in with `options`.
pub(super) fn pane_formats(options: &SaveForWebOptions) -> [WebFormat; 3] {
    [0, 1, 2].map(|index| pane_format(options, index))
}

/// The format the encoded pane `index` is encoded in.
fn pane_format(options: &SaveForWebOptions, index: usize) -> WebFormat {
    match index {
        0 => options.format,
        _ => four_up_variants(options)[(index - 1).min(1)].format,
    }
}
