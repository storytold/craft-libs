//! [`HostedLayerStyle`]: the Layer Style dialog on the dialog host, framed with its buttons and Preview box.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use craft_behavior::{Metrics, Sense};
use craft_color_ui::gradient::GradientStops;
use craft_theme::Srgba;
use craft_ui::contract::{
    Bind, CanvasGesture, Common, Component, Cx, DisabledLook, Entry, MeasureCx, PaintUi, Props as _, Role, Sampler as _, Show as _,
};
use craft_ui::dialog::{Alert, ButtonPlace, ChildDialog, DialogId, DialogResult, DialogStack, FieldRefusal, HostedAlert, StackDialog, dialog_id};
use craft_ui::patterns::form_dialogs::{FormDialog, FormReset};
use craft_ui::patterns::presets::{PresetPicker, PresetSource};
use craft_ui::primitives::ContentPainterCx;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Context, Rect, Response, Ui, Vec2};

use super::contour::ContourSampler;
use super::gradient::{GradientAction, GradientPresetGroup, GradientRequest};
use super::labels::LayerStyleWords;
use super::{ContourAction, ContourRequest, LayerStyleDialog, LayerStyleOutput, PatternPickerFn};
use crate::layer_style::{
    Contour, EffectId, EffectKind, EffectSpec, FieldKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};

/// What the open Layer Style dialog asks of the app in a pass; [`HostedLayerStyle::take_asks`] hands them over in the
/// order they came.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum LayerStyleAsk {
    /// A colour well was pressed: the app opens its picker and answers with [`HostedLayerStyle::set_color`].
    PickColor(ColorRequest),
    /// A style preset was picked: the app replaces the draft's style with it ([`HostedLayerStyle::draft_mut`]).
    ApplyStyle(String),
    /// New Style… was pressed: the app asks for the name and saves the draft's style.
    NewStyle,
    /// Make Default on an effect page: the app stores the kind's parameters as its defaults.
    MakeDefault(EffectKind, StyleParams),
    /// Reset to Default on an effect page: the app writes its stored defaults into the instance.
    ResetToDefault(EffectId),
    /// A contour library request (load, replace, save, delete).
    Contour(ContourAction),
    /// A contour thumbnail was clicked: the app opens a [`ContourEditorDialog`](super::ContourEditorDialog) as a child
    /// of this dialog and answers with [`HostedLayerStyle::set_contour`].
    EditContour(ContourRequest),
    /// A gradient thumbnail was clicked (with [`HostedLayerStyle::gradient_dialog`]): the app opens its Gradient Editor
    /// as a child of this dialog and answers OK with [`HostedLayerStyle::set_gradient`]; Cancel leaves the gradient.
    EditGradient(GradientRequest),
    /// A gradient presets request from a gradient field's gear menu or New button.
    Gradient(GradientAction),
}

impl LayerStyleOutput {
    /// The asks of this pass, in the order [`LayerStyleAsk`] lists them.
    fn asks(self) -> impl Iterator<Item = LayerStyleAsk> {
        let LayerStyleOutput {
            pick_color,
            apply_style,
            make_default,
            reset_to_default,
            contour_action,
            edit_contour,
            edit_gradient,
            gradient_action,
            ..
        } = self;
        [
            pick_color.map(LayerStyleAsk::PickColor),
            apply_style.map(LayerStyleAsk::ApplyStyle),
            make_default.map(|(kind, params)| LayerStyleAsk::MakeDefault(kind, params)),
            reset_to_default.map(LayerStyleAsk::ResetToDefault),
            contour_action.map(LayerStyleAsk::Contour),
            edit_contour.map(LayerStyleAsk::EditContour),
            edit_gradient.map(LayerStyleAsk::EditGradient),
            gradient_action.map(LayerStyleAsk::Gradient),
        ]
        .into_iter()
        .flatten()
    }
}

/// What [`HostedLayerStyle`] answers at OK: the style to apply and the Name field's text.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LayerStyleAnswer {
    /// The style the dialog was left with: the app applies it to the layer.
    pub style: LayerStyle,
    /// The Name field's text at OK; `None` when the dialog showed no Name field ([`HostedLayerStyle::name`]). The app
    /// renames the layer when the text is not empty and differs from the layer's name.
    pub name: Option<String>,
}

impl LayerStyleAnswer {
    /// The answer of a dialog left with `draft`.
    fn of(draft: &LayerStyleDraft) -> Self {
        LayerStyleAnswer { style: draft.style.clone(), name: draft.name.clone() }
    }
}

/// Paints the preview swatch beside the footer buttons from the draft.
type PreviewPaint = dyn Fn(&ContentPainterCx, Rect, &LayerStyleDraft) + Send + Sync;

/// The style of the square preview under the dialog buttons.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PreviewSwatchStyle {
    /// The least size. The frame stands at the edge of the rect: a padding only makes the square larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The least side of the framed square: a side button with the frame and the gap round it. A wider gap makes it larger.
    pub side: f32,
    /// The gap between the frame and the picture.
    pub gap: f32,
}

/// The side of a frame round a picture as large as a side button, `gap` from it.
fn framed(tokens: &craft_ui::style::UiTokens, gap: f32) -> f32 {
    tokens.size.dialog.side_button + 2.0 * (gap + tokens.stroke.thin)
}

/// The preview swatch: the host's painting of the draft's style, in a square. It shows a picture and takes no input.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter, sample = PreviewSwatch::sample)]
struct PreviewSwatch<'a> {
    #[common]
    common: Common,
    paint: &'a PreviewPaint,
    draft: &'a LayerStyleDraft,
}

impl<'a> PreviewSwatch<'a> {
    /// A swatch named `label` that `paint` fills from `draft`.
    fn new(label: impl Into<Label>, paint: &'a PreviewPaint, draft: &'a LayerStyleDraft) -> Self {
        PreviewSwatch { common: Common::new(), paint, draft }.label(label)
    }
}

impl PreviewSwatch<'static> {
    /// A swatch of the default style, for the suite.
    fn sample() -> Self {
        static DRAFT: LazyLock<LayerStyleDraft> = LazyLock::new(LayerStyleDraft::default);
        static PAINT: LazyLock<Box<PreviewPaint>> = LazyLock::new(|| Box::new(|cx, rect, _| cx.checker(rect)));
        PreviewSwatch::new("Preview", &**PAINT, &DRAFT)
    }
}

impl Component for PreviewSwatch<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::IMAGE;
    const OVERLAYS: bool = false;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = PreviewSwatchStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: PreviewSwatchStyleKey) -> PreviewSwatchStyle {
        let gap = cx.tokens.space.gap.tight;
        PreviewSwatchStyle { metrics: Metrics::new(), side: framed(cx.tokens, gap), gap }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // The footer measures height before the button labels settle its width. A wider label must
        // not grow the square past the height the footer reserved on its first pass.
        let side = cx.style.side.max(framed(cx.tokens, cx.style.gap));
        cx.picture_size(side, side, |width| width)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painter = ui.content_painter(cx);
        let inside = painter.plot_frame(cx.rect).shrink(cx.style.gap);
        (self.paint)(&painter, inside, self.draft);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The Layer Style dialog the [`DialogHost`](craft_ui::dialog::DialogHost) owns: the [`LayerStyleDialog`] body over a
/// draft the host keeps, in a form dialog with OK and Cancel beside the body (Alt turns Cancel into Reset) and the
/// Preview box under them. Style edits, view changes and the Name field's text go into the draft; what the page asks of
/// the app waits in [`take_asks`](Self::take_asks). It answers at OK with a [`LayerStyleAnswer`]: the draft's style
/// and, with a [`name`](Self::name), the Name field's text.
///
/// ```ignore
/// host.open(HostedLayerStyle::new("Layer Style", LayerStyleDraft::new(style), channels).name(layer_name).blend_modes(modes));
/// // each pass: preview from host.get::<HostedLayerStyle>().map(HostedLayerStyle::draft);
/// // answer host.get_mut::<HostedLayerStyle>().take_asks();
/// if let Some(DialogResult::Ok(answer)) = host.take::<HostedLayerStyle>() { commit(answer.style, answer.name) }
/// ```
pub struct HostedLayerStyle {
    id: DialogId,
    label: Label,
    open: bool,
    draft: LayerStyleDraft,
    reset: FormReset<LayerStyleDraft>,
    channel_names: Vec<String>,
    blend_if_names: Option<Vec<String>>,
    blend_if_entries: Option<Vec<Entry<usize>>>,
    specs: Option<Vec<EffectSpec>>,
    blend_keys: Option<HashMap<String, String>>,
    blend_modes: Vec<Entry<String>>,
    blending_options_modes: Option<Vec<Entry<String>>>,
    patterns: Option<PresetSource<'static, String>>,
    pattern_picker: Option<Arc<PatternPickerFn<'static>>>,
    group_titles: Option<HashMap<EffectKind, Label>>,
    user_contours: Vec<Contour>,
    sampler: Option<ContourSampler>,
    styles: Option<PresetSource<'static, String>>,
    gradient_presets: Vec<(String, GradientStops)>,
    gradient_groups: Vec<GradientPresetGroup>,
    gradient_dialog: bool,
    blend_if_ramp_ends: Vec<Srgba>,
    canvas: Option<egui::Id>,
    preview_thumb: Option<Arc<PreviewPaint>>,
    asks: Vec<LayerStyleAsk>,
    comparing: bool,
    range_alert: Option<HostedAlert>,
    alert_return: Option<egui::Id>,
    #[cfg(feature = "screen-testing")]
    facts: craft_ui::testing::StoryOutput,
}

/// The key of the hosted Layer Style dialog.
const KEY: &str = "layer.style";

impl HostedLayerStyle {
    /// The dialog titled `label` over `draft`; `channel_names` are the document's colour channels, as
    /// [`LayerStyleDialog::new`] takes them.
    pub fn new(label: impl Into<Label>, draft: LayerStyleDraft, channel_names: Vec<String>) -> Self {
        HostedLayerStyle {
            id: dialog_id(KEY),
            label: label.into(),
            open: true,
            reset: FormReset::new(draft.clone()),
            draft,
            channel_names,
            blend_if_names: None,
            blend_if_entries: None,
            specs: None,
            blend_keys: None,
            blend_modes: Vec::new(),
            blending_options_modes: None,
            patterns: None,
            pattern_picker: None,
            group_titles: None,
            user_contours: Vec::new(),
            sampler: None,
            styles: None,
            gradient_presets: Vec::new(),
            gradient_groups: Vec::new(),
            gradient_dialog: false,
            blend_if_ramp_ends: Vec::new(),
            canvas: None,
            preview_thumb: None,
            asks: Vec::new(),
            comparing: false,
            range_alert: None,
            alert_return: None,
            #[cfg(feature = "screen-testing")]
            facts: craft_ui::testing::StoryOutput::default(),
        }
    }

    /// [`LayerStyleDialog::blend_if_names`].
    #[must_use]
    pub fn blend_if_names(mut self, names: Vec<String>) -> Self {
        self.blend_if_names = Some(names);
        self
    }

    /// [`LayerStyleDialog::blend_if_entries`].
    #[must_use]
    pub fn blend_if_entries(mut self, entries: Vec<Entry<usize>>) -> Self {
        self.blend_if_entries = Some(entries);
        self
    }

    /// [`LayerStyleDialog::specs`].
    #[must_use]
    pub fn specs(mut self, specs: Vec<EffectSpec>) -> Self {
        self.specs = Some(specs);
        self
    }

    /// [`LayerStyleDialog::blend_keys`].
    #[must_use]
    pub fn blend_keys(mut self, map: HashMap<String, String>) -> Self {
        self.blend_keys = Some(map);
        self
    }

    /// [`LayerStyleDialog::blend_modes`].
    #[must_use]
    pub fn blend_modes(mut self, modes: Vec<Entry<String>>) -> Self {
        self.blend_modes = modes;
        self
    }

    /// Overrides the blend-mode entries on the Blending Options page only.
    pub fn blending_options_modes(mut self, modes: Vec<Entry<String>>) -> Self {
        self.blending_options_modes = Some(modes);
        self
    }

    /// [`LayerStyleDialog::patterns`].
    #[must_use]
    pub fn patterns(mut self, patterns: PresetSource<'static, String>) -> Self {
        self.patterns = Some(patterns);
        self
    }

    /// [`LayerStyleDialog::pattern_picker`].
    #[must_use]
    pub fn pattern_picker(mut self, adjust: impl for<'p> Fn(PresetPicker<'p, String>) -> PresetPicker<'p, String> + Send + Sync + 'static) -> Self {
        self.pattern_picker = Some(Arc::new(adjust));
        self
    }

    /// [`LayerStyleDialog::group_titles`].
    #[must_use]
    pub fn group_titles(mut self, titles: HashMap<EffectKind, Label>) -> Self {
        self.group_titles = Some(titles);
        self
    }

    /// [`LayerStyleDialog::user_contours`].
    #[must_use]
    pub fn user_contours(mut self, contours: Vec<Contour>) -> Self {
        self.user_contours = contours;
        self
    }

    /// [`LayerStyleDialog::sampler`].
    #[must_use]
    pub fn sampler(mut self, sample: ContourSampler) -> Self {
        self.sampler = Some(sample);
        self
    }

    /// [`LayerStyleDialog::style_presets`].
    #[must_use]
    pub fn style_presets(mut self, presets: PresetSource<'static, String>) -> Self {
        self.styles = Some(presets);
        self
    }

    /// The canvas the dialog's offset drag works on: while the dialog is modal its pointer presses keep their canvas.
    #[must_use]
    pub fn canvas(mut self, canvas: egui::Id) -> Self {
        self.canvas = Some(canvas);
        self
    }

    /// [`LayerStyleDialog::gradient_presets`].
    #[must_use]
    pub fn gradient_presets(mut self, presets: Vec<(String, GradientStops)>) -> Self {
        self.gradient_presets = presets;
        self
    }

    /// [`LayerStyleDialog::gradient_groups`].
    #[must_use]
    pub fn gradient_groups(mut self, groups: Vec<GradientPresetGroup>) -> Self {
        self.gradient_groups = groups;
        self
    }

    /// [`LayerStyleDialog::gradient_dialog`]: the app answers [`LayerStyleAsk::EditGradient`].
    #[must_use]
    pub fn gradient_dialog(mut self, on: bool) -> Self {
        self.gradient_dialog = on;
        self
    }

    /// [`LayerStyleDialog::blend_if_ramp_ends`].
    #[must_use]
    pub fn blend_if_ramp_ends(mut self, colors: Vec<Srgba>) -> Self {
        self.blend_if_ramp_ends = colors;
        self
    }

    /// The painter of the preview swatch: `paint` draws the draft's style into the swatch rect. Without one the footer
    /// has no swatch.
    #[must_use]
    pub fn preview_thumb(mut self, paint: impl Fn(&ContentPainterCx, Rect, &LayerStyleDraft) + Send + Sync + 'static) -> Self {
        self.preview_thumb = Some(Arc::new(paint));
        self
    }

    /// Shows the Name field above the effect list on every page, holding `name` (the layer's): the draft's
    /// [`name`](LayerStyleDraft::name). The text at OK comes back in [`LayerStyleAnswer::name`]. Reset restores this text
    /// and leaves the rest of the draft it restores as it is.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        let mut opening = self.reset.opening().unwrap_or(&self.draft).clone();
        opening.name = Some(name.clone());
        self.reset = FormReset::new(opening);
        self.draft.name = Some(name);
        self
    }

    /// The draft the dialog shows: the app previews from it.
    pub fn draft(&self) -> &LayerStyleDraft {
        &self.draft
    }

    /// Whether the Preview box is ticked and held: the app shows the layer without the style while it is.
    pub fn is_comparing(&self) -> bool {
        self.comparing
    }

    /// The draft, for the app's answers to [`LayerStyleAsk`]s (an applied style preset, stored defaults). Every change is
    /// an edit, also before the first pass: Reset restores the draft given to [`new`](Self::new), with the text given to
    /// [`name`](Self::name).
    pub fn draft_mut(&mut self) -> &mut LayerStyleDraft {
        &mut self.draft
    }

    /// The values new effects of `kind` start from, after the app stored them for a [`LayerStyleAsk::MakeDefault`]: the
    /// open dialog uses them at once, as later openings do. Without [`specs`](Self::specs) from the app the dialog's
    /// own (Photoshop's) specs take them.
    pub fn set_defaults(&mut self, kind: EffectKind, defaults: StyleParams) {
        let specs = self.specs.get_or_insert_with(|| EffectKind::ALL.into_iter().map(EffectSpec::photoshop).collect());
        match specs.iter_mut().find(|spec| spec.kind == kind) {
            Some(spec) => spec.defaults = defaults,
            None => specs.push(EffectSpec { defaults, ..EffectSpec::photoshop(kind) }),
        }
    }

    /// The user's contour library, after the app changed it for a [`LayerStyleAsk::Contour`].
    pub fn set_user_contours(&mut self, contours: Vec<Contour>) {
        self.user_contours = contours;
    }

    /// The gradient presets, after the app changed them for a [`LayerStyleAsk::Gradient`].
    pub fn set_gradient_groups(&mut self, groups: Vec<GradientPresetGroup>) {
        self.gradient_groups = groups;
    }

    /// What the dialog asked of the app since the last call, in order.
    pub fn take_asks(&mut self) -> Vec<LayerStyleAsk> {
        std::mem::take(&mut self.asks)
    }

    /// Answers a [`LayerStyleAsk::PickColor`]: [`LayerStyleDialog::set_color`] on the draft.
    pub fn set_color(&mut self, key: &str, color: Srgba) -> bool {
        LayerStyleDialog::set_color(&mut self.draft, key, color)
    }

    /// Answers a [`LayerStyleAsk::EditContour`]: [`LayerStyleDialog::set_contour`] on the draft.
    pub fn set_contour(&mut self, key: &str, contour: Contour) -> bool {
        LayerStyleDialog::set_contour(&mut self.draft, key, contour)
    }

    /// Answers a [`LayerStyleAsk::EditGradient`]: [`LayerStyleDialog::set_gradient`] on the draft.
    pub fn set_gradient(&mut self, key: &str, stops: GradientStops) -> bool {
        LayerStyleDialog::set_gradient(&mut self.draft, key, stops)
    }
}

impl StackDialog for HostedLayerStyle {
    type Result = LayerStyleAnswer;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<LayerStyleAnswer>> {
        let HostedLayerStyle {
            id,
            label,
            open,
            draft,
            reset,
            channel_names,
            blend_if_names,
            blend_if_entries,
            specs,
            blend_keys,
            blend_modes,
            blending_options_modes,
            patterns,
            pattern_picker,
            group_titles,
            user_contours,
            sampler,
            styles,
            gradient_presets,
            gradient_groups,
            gradient_dialog,
            blend_if_ramp_ends,
            canvas,
            preview_thumb,
            asks,
            comparing,
            range_alert,
            alert_return,
            #[cfg(feature = "screen-testing")]
            facts,
            ..
        } = self;
        let new_style = Env::of(ui).words::<LayerStyleWords>().new_style.clone();
        // The footer paints beside the form's `&mut` draft, so it reads a copy taken at the start of the pass.
        let snapshot = preview_thumb.as_ref().map(|_| draft.clone());
        let swatch_label = label.clone();
        // The draft holds Preview: the box edits a copy, written back only when the box changed it, so a Reset that
        // restores the draft keeps the restored Preview.
        let previewing = draft.preview;
        let mut preview = previewing;
        let shown = FormDialog::new(label.clone(), Bind::bound(&mut *draft))
            .opened(Bind::bound(open))
            .hosted_reset(reset)
            .preview(Some(Bind::bound(&mut preview)))
            .button_place(ButtonPlace::Side)
            .extra_buttons([FooterButton::new(new_style, DialogRole::Other).stays_open(true)])
            .footer_extra(|ui| {
                if let (Some(paint), Some(draft)) = (preview_thumb.as_deref(), snapshot.as_ref()) {
                    PreviewSwatch::new(swatch_label.clone(), paint, draft).show(ui);
                }
            })
            .show(ui, |ui, cx, draft| {
                if let Some(canvas) = *canvas {
                    cx.keep_view_open(canvas);
                    if draft.drags_on_canvas() {
                        cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
                    }
                }
                let mut body = LayerStyleDialog::new(label.clone(), draft, channel_names.as_slice())
                    .blend_modes(blend_modes.as_slice())
                    .user_contours(user_contours.as_slice())
                    .gradient_presets(gradient_presets.as_slice())
                    .gradient_groups(gradient_groups.as_slice())
                    .gradient_dialog(*gradient_dialog)
                    .blend_if_ramp_ends(blend_if_ramp_ends.as_slice());
                if let Some(names) = blend_if_names.as_deref() {
                    body = body.blend_if_names(names);
                }
                if let Some(entries) = blend_if_entries.as_deref() {
                    body = body.blend_if_entries(entries);
                }
                if let Some(modes) = blending_options_modes.as_deref() {
                    body = body.blending_options_modes(modes);
                }
                if let Some(patterns) = patterns.as_ref() {
                    body = body.patterns(patterns);
                }
                if let Some(adjust) = pattern_picker.as_deref() {
                    body = body.pattern_picker(adjust);
                }
                if let Some(titles) = group_titles.as_ref() {
                    body = body.group_titles(titles);
                }
                if let Some(sampler) = *sampler {
                    body = body.sampler(sampler);
                }
                if let Some(specs) = specs.as_deref() {
                    body = body.specs(specs);
                }
                if let Some(map) = blend_keys.as_ref() {
                    body = body.blend_keys(map);
                }
                if let Some(presets) = styles.as_ref() {
                    body = body.style_presets(presets);
                }
                let mut out = body.show(ui);
                #[cfg(feature = "screen-testing")]
                {
                    *facts = craft_ui::contract::Outcome::story_facts(&out);
                }
                out.apply_view(draft);
                // A cancelled proposal (Escape in an open list, during a drag) puts back the style it started from.
                if let Some(style) = out.edit.landed() {
                    draft.style = style.clone();
                }
                if let Some((mut alert, field)) = out.range_alert.take() {
                    // These fields commit whole numbers. Use the unadorned integer range in the notice.
                    alert.whole = true;
                    alert.unit = None;
                    alert.unit_kind = None;
                    alert.decimals = 0..=0;
                    *range_alert = Some(HostedAlert::new(Alert::range(label.clone(), &alert, &Env::of(ui))));
                    *alert_return = Some(field);
                } else if let Some((mut alert, field)) = out.invalid_entry.take() {
                    // Opacity, the one field that reports an emptied entry, takes whole percent.
                    alert.whole = true;
                    alert.unit = None;
                    alert.unit_kind = None;
                    alert.decimals = 0..=0;
                    *range_alert = Some(HostedAlert::new(Alert::invalid_entry(label.clone(), &alert, &Env::of(ui))));
                    *alert_return = Some(field);
                }
                asks.extend(out.asks());
                // The same Enter may have committed the edit and asked the form to accept.
                range_alert.is_none()
            });
        // `picked` is this pass's own press: a second pass in the same frame sees none and queues nothing.
        if shown.picked == Some(2) {
            asks.push(LayerStyleAsk::NewStyle);
        }
        if preview != previewing {
            draft.preview = preview;
        }
        *comparing = shown.comparing;
        if range_alert.is_none()
            && stack.is_top(*id)
            && let Some(field) = *alert_return
            && focus::request(ui.ctx(), FocusTarget::Id(field))
        {
            *alert_return = None;
        }
        let accepted = shown.accepted.map(|draft| DialogResult::Ok(LayerStyleAnswer::of(&draft)));
        accepted.or(shown.closed.map(|_| DialogResult::Cancel))
    }

    fn take_child(&mut self) -> Option<ChildDialog> {
        self.range_alert.take().map(ChildDialog::new)
    }

    fn key(&self) -> Option<&str> {
        Some(KEY)
    }

    fn confirm(&mut self, _: &Context) -> Option<LayerStyleAnswer> {
        Some(LayerStyleAnswer::of(&self.draft))
    }

    fn can_reset(&self) -> bool {
        self.reset.can_reset(&self.draft)
    }

    fn reset(&mut self, ctx: &Context) -> bool {
        self.reset.reset(ctx, &mut self.draft)
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let page = match self.draft.page {
            LayerStylePage::Styles => "styles".to_owned(),
            LayerStylePage::Blending => "blendingOptions".to_owned(),
            LayerStylePage::Effect(id) => id.key(),
        };
        let effects: Vec<_> =
            self.draft.style.effects.iter().map(|e| serde_json::json!({ "id": e.id.key(), "kind": e.kind.key(), "on": e.on })).collect();
        let mut fields = serde_json::json!({ "page": page, "preview": self.draft.preview, "effects": effects });
        // The Name field is listed only while the dialog shows it.
        if let (Some(name), Some(fields)) = (&self.draft.name, fields.as_object_mut()) {
            fields.insert("name".to_owned(), serde_json::Value::String(name.clone()));
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _: &Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        let rejected = || Err(FieldRefusal::Rejects(&value).message(field));
        match field {
            "page" => {
                let Some(name) = value.as_str() else { return rejected() };
                match name {
                    "styles" => self.draft.page = LayerStylePage::Styles,
                    "blendingOptions" => self.draft.page = LayerStylePage::Blending,
                    _ => {
                        if let Some(id) = EffectId::from_key(name).filter(|id| self.draft.style.effect(*id).is_some()) {
                            self.draft.page = LayerStylePage::Effect(id);
                        } else if let Some(kind) = EffectKind::from_key(name) {
                            self.draft.open_on(kind);
                        } else {
                            return rejected();
                        }
                    }
                }
                self.draft.end_left_pattern_drag();
                Ok(())
            }
            "preview" => {
                let Some(on) = value.as_bool() else { return rejected() };
                self.draft.preview = on;
                Ok(())
            }
            // The Name field takes text only while the dialog shows it; without it `name` is no field of this dialog.
            "name" if self.draft.name.is_some() => {
                let Some(text) = value.as_str() else { return rejected() };
                self.draft.name = Some(text.to_owned());
                Ok(())
            }
            "editContour" | "editGradient" => {
                let id = value.get("effect").and_then(serde_json::Value::as_str).and_then(EffectId::from_key);
                let key = value.get("key").and_then(serde_json::Value::as_str);
                let (Some(id), Some(key)) = (id, key) else { return rejected() };
                // The ask comes only with `gradient_dialog`: a host that did not opt in does not answer it.
                if field == "editGradient" && !self.gradient_dialog {
                    return rejected();
                }
                let Some(instance) = self.draft.style.effect(id) else { return rejected() };
                let listed = self.specs.as_ref().map(|specs| specs.iter().any(|spec| spec.kind == instance.kind));
                // The page draws no controls for a kind the app's specs leave out: its gradient has no field to edit.
                if field == "editGradient" && listed == Some(false) {
                    return rejected();
                }
                let owned;
                let spec = match self.specs.as_ref().and_then(|specs| specs.iter().find(|spec| spec.kind == instance.kind)) {
                    Some(spec) => spec,
                    None => {
                        owned = EffectSpec::photoshop(instance.kind);
                        &owned
                    }
                };
                let gradient = field == "editGradient";
                let kind_fits =
                    |kind: &FieldKind| if gradient { matches!(kind, FieldKind::Gradient) } else { matches!(kind, FieldKind::Contour { .. }) };
                if !spec.field(key).is_some_and(|f| kind_fits(&f.kind)) {
                    return rejected();
                }
                let shown = instance.params.over(&spec.defaults);
                let request = format!("{}/{key}", id.key());
                let ask = if gradient {
                    let stops = match shown.get(key) {
                        Some(StyleValue::Gradient(stops)) => stops.clone(),
                        _ => GradientStops::default(),
                    };
                    LayerStyleAsk::EditGradient(GradientRequest::new(request, stops))
                } else {
                    let contour = match shown.get(key) {
                        Some(StyleValue::Contour(contour)) => contour.clone(),
                        _ => Contour::linear(),
                    };
                    LayerStyleAsk::EditContour(ContourRequest::new(request, contour))
                };
                self.asks.push(ask);
                Ok(())
            }
            "effects" => Err(FieldRefusal::ReadOnly.message(field)),
            _ => Err(FieldRefusal::Unknown.message(field)),
        }
    }

    /// Sets the fields in turn, each over the draft the ones before it left. A refusal puts back the draft as it was
    /// before the first, without an effect a `page` of the list added, and drops what the list asked of the app.
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let (draft, asked) = (self.draft.clone(), self.asks.len());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                self.draft = draft;
                self.asks.truncate(asked);
                return Err(refusal);
            }
        }
        Ok(())
    }

    fn cancelled(&mut self, _: &Context) {
        self.draft.end_drag();
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.facts.clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::runtime::env::{Overrides, with_env};
    use craft_ui::style::Adjust;
    use craft_ui::testing::relations::equals_token;
    use craft_ui::testing::{Fixture, trial};
    use std::cell::Cell;
    use std::rc::Rc;

    /// What `WIDE_GAP` adds to the gap on each side of the picture.
    const WIDER: f32 = 10.0;
    static WIDE_GAP: Adjust<PreviewSwatchStyle> = Adjust::new("test.preview-gap", |style, _| style.gap += WIDER);

    #[trial]
    fn a_wider_gap_makes_the_preview_square_larger_round_the_same_picture() {
        let side = |change: fn(&mut Overrides)| {
            let side = Rc::new(Cell::new(0.0));
            let seen = Rc::clone(&side);
            let mut fixture = Fixture::new(move |ui| {
                craft_ui::layout_components::Stack::new().show(ui, |ui, _| {
                    seen.set(with_env(ui, change, |ui| PreviewSwatch::sample().show(ui)).rect.height());
                });
            });
            fixture.settle();
            side.get()
        };
        let grown = side(|scope| _ = scope.adjust(&WIDE_GAP)) - side(|_| {});
        assert!(equals_token(grown, WIDER + WIDER), "the square grows by {grown}");
    }
}
