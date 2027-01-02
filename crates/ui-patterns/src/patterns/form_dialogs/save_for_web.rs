//! `SaveForWebDialog`: the Save for Web dialog on `Dialog`, and `HostedSaveForWeb`, the same dialog owned by a
//! `DialogHost`. The app encodes: the dialog asks for the panes it shows with a revision, and the app answers each
//! with a [`WebVariant`].

use super::form::{FormDialog, FormReset};
use super::host_requests::{HostRequests, PreviewRequest};
use super::preview::PreviewView;
use super::size_model::LinkedSize;
use super::sizing::{Resample, SizingWords};
use crate::patterns::presets::PresetState;
use crate::runtime::requests::{HostAnswer, PathFilter, PathRequest};
use crate::sections::{DialogRole, FooterButton};

use crate::contract::{Bind, Gap, Held, NoValue, Outcome, Politeness, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, WrapWidth};

use crate::display::Text;
use crate::layout_components::{Row, Stack};
use crate::style::TypeRole;

use crate::runtime::env::{Env, Label};

use crate::runtime::memory::{Remember as _, SaveKey, with_shown};

use crate::runtime::motion::Animate;
use crate::runtime::overlay::CloseReason;
use craft_behavior::{PixelSize, Selection};
use craft_keymap::{Chord, Key, Mods};

use craft_theme::{Rgba, variant::Tone};

use egui::load::SizedTexture;
use egui::{Response, Ui};

use serde::{Deserialize, Serialize};

use std::path::{Path, PathBuf};

mod options;
mod panes;

#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use panes::{BrowserPreview, WebPane};

mod hosted;
mod model;

pub use hosted::HostedSaveForWeb;
use model::reduction_drops_edits;
pub use model::{
    Animation, ColorTable, ColorTableEdit, ColorTableEvent, Dither, OptimizeAnswer, OptimizeRequest, OptimizeScope, OptimizeStart, SaveForWebOptions,
    SaveForWebResult, TableMarks, TableOrder, WEB_SPEEDS, WantedVariant, WebAntiAlias, WebDocument, WebFormat, WebMatte, WebMetadata, WebPixel,
    WebPixels, WebPreset, WebPresetEvent, WebPreviewColor, WebSlice, WebSlices, WebVariant, WebView,
};

/// The key of the matte colour request the dialog files.
pub const MATTE_COLOR_KEY: &str = "web.matte";

/// The key of the colour request the dialog files for an edited palette entry.
pub const PALETTE_COLOR_KEY: &str = "web.palette";

/// The key of the eyedropper answer: the colour of the pixel an Eyedropper click landed on
/// ([`SaveForWebOutput::eyedropper`]), which [`HostedSaveForWeb::answer_eyedropper`] gives back.
pub const EYEDROPPER_KEY: &str = "web.eyedropper";

/// The key of the path request Save… files.
pub const SAVE_PATH_KEY: &str = "web.save";

/// The resample methods the size row lists: Photoshop's Save for Web offers these five.
const RESAMPLE_METHODS: [Resample; 5] =
    [Resample::NearestNeighbor, Resample::Bilinear, Resample::Bicubic, Resample::BicubicSmoother, Resample::BicubicSharper];

/// The Color Table list the dialog offers unless the host gives its own.
const COLOR_TABLES: [ColorTable; 7] = [
    ColorTable::Perceptual,
    ColorTable::Selective,
    ColorTable::Adaptive,
    ColorTable::Restrictive,
    ColorTable::Exact,
    ColorTable::BlackWhite,
    ColorTable::Grayscale,
];

/// Whether `edit` changes the colours of the table, which makes it the Custom table. Locking, sorting, restoring and the
/// file actions leave the colours as they are; a loaded table arrives from the host, which sets Custom itself.
fn edits_colors(edit: &ColorTableEdit) -> bool {
    matches!(
        edit,
        ColorTableEdit::Transparent
            | ColorTableEdit::WebShift
            | ColorTableEdit::Shift(_)
            | ColorTableEdit::Unshift
            | ColorTableEdit::UnshiftAll
            | ColorTableEdit::Delete
    )
}

/// The download speed the Download select opens at, in kilobits per second.
const OPENING_SPEED: f64 = WEB_SPEEDS[1];

/// The Desired File Size the Optimize rows open at, in K.
const DEFAULT_OPTIMIZE_K: f64 = 32.0;

/// The index `FormOutput::picked` gives Done: Save… is 0, Cancel 1, and the extra buttons start at 2.
const DONE_BUTTON: usize = 2;

/// The frame rate of an animation whose timeline gives none.
const DEFAULT_FPS: f32 = 30.0;

/// The longest the next pass of a playing animation waits, in seconds.
const LONGEST_WAIT: f64 = 1.0;

/// The widest percent the Percent row allows, as in the reference application.
const MAX_PERCENT: f64 = 4096.0;

/// The least percent the Percent row allows, as in the reference application (the least its two decimals show).
const LEAST_PERCENT: f64 = 0.01;

/// The greatest side Save for Web writes, in pixels, as in the reference application. Lower than the
/// [`MAX_DOCUMENT_SIDE`](super::MAX_DOCUMENT_SIDE) the other size dialogs keep.
const MAX_SIDE: f64 = 8192.0;

/// The zoom range of the panes, as fractions of the picture's size.
const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.0001..=32.0;

/// The size the dialog opens at until the user resizes it, in points; a view with fewer panes keeps it. Wide enough
/// that the four-up comparison takes half of it beside the tool strip and the settings column.
const OPEN_SIZE: egui::Vec2 = egui::vec2(1152.0, 760.0);

/// The least size the user can resize the dialog to, in points; a smaller window makes the dialog smaller.
const LEAST_SIZE: egui::Vec2 = egui::vec2(720.0, 520.0);

/// The least width of the dialog's body with the settings column beside the panes, in widths of a medium field
/// (`size.length.field.md`), which most settings rows are made of. In a narrower body the settings go below the panes.
const BESIDE_LEAST: f32 = 3.75;

craft_ui::words! {
    /// The words of Save for Web, beside the common OK and Cancel.
    pub struct SaveForWebWords {
        title: "saveForWeb.title" = "Save for Web (Legacy)";
        view: "saveForWeb.view" = "Preview";
        settings: "saveForWeb.settings" = "Settings";
        format: "saveForWeb.format" = "Format";
        zoom: "saveForWeb.zoom" = "Zoom";
        unnamed: "saveForWeb.unnamed" = "[Unnamed]";
        save: "saveForWeb.save" = "Save…";
        done: "saveForWeb.done" = "Done";
        remember: "saveForWeb.remember" = "Remember";
        original: "saveForWeb.original" = "Original";
        optimized: "saveForWeb.optimized" = "Optimized";
        two_up: "saveForWeb.twoUp" = "2-Up";
        four_up: "saveForWeb.fourUp" = "4-Up";
        preset: "saveForWeb.preset" = "Preset";
        new_preset_name: "saveForWeb.newPresetName" = "New Preset";
        color_table: "saveForWeb.colorTable" = "Color Table";
        perceptual: "saveForWeb.perceptual" = "Perceptual";
        selective: "saveForWeb.selective" = "Selective";
        adaptive: "saveForWeb.adaptive" = "Adaptive";
        restrictive: "saveForWeb.restrictive" = "Restrictive";
        exact: "saveForWeb.exact" = "Exact";
        black_white: "saveForWeb.blackWhite" = "Black - White";
        grayscale: "saveForWeb.grayscale" = "Grayscale";
        colors: "saveForWeb.colors" = "Colors";
        dither: "saveForWeb.dither" = "Dither";
        no_dither: "saveForWeb.noDither" = "No Dither";
        diffusion: "saveForWeb.diffusion" = "Diffusion";
        pattern: "saveForWeb.pattern" = "Pattern";
        noise: "saveForWeb.noise" = "Noise";
        amount: "saveForWeb.amount" = "Amount";
        transparency: "saveForWeb.transparency" = "Transparency";
        transparency_dither: "saveForWeb.transparencyDither" = "Transparency Dither";
        no_transparency_dither: "saveForWeb.noTransparencyDither" = "No Transparency Dither";
        transparency_amount: "saveForWeb.transparencyAmount" = "Transparency Amount";
        interlaced: "saveForWeb.interlaced" = "Interlaced";
        web_snap: "saveForWeb.webSnap" = "Web Snap";
        lossy: "saveForWeb.lossy" = "Lossy";
        quality: "saveForWeb.quality" = "Quality";
        progressive: "saveForWeb.progressive" = "Progressive";
        optimized_box: "saveForWeb.optimizedBox" = "Optimized";
        lossless: "saveForWeb.lossless" = "Lossless";
        embed_profile: "saveForWeb.embedProfile" = "Embed Color Profile";
        matte: "saveForWeb.matte" = "Matte";
        matte_hex: "saveForWeb.matteHex" = "Matte color";
        convert_srgb: "saveForWeb.convertSrgb" = "Convert to sRGB";
        metadata: "saveForWeb.metadata" = "Metadata";
        metadata_none: "saveForWeb.metadataNone" = "None";
        metadata_copyright: "saveForWeb.metadataCopyright" = "Copyright";
        metadata_contact: "saveForWeb.metadataContact" = "Copyright and Contact Info";
        metadata_all_except_camera: "saveForWeb.metadataAllExceptCameraInfo" = "All Except Camera Info";
        metadata_all: "saveForWeb.metadataAll" = "All";
        image_size: "saveForWeb.imageSize" = "Image Size";
        width: "saveForWeb.width" = "Width";
        height: "saveForWeb.height" = "Height";
        constrain: "saveForWeb.constrainProportions" = "Constrain proportions";
        size_unit: "saveForWeb.sizeUnit" = "Unit";
        percent: "saveForWeb.percent" = "Percent";
        anti_alias: "saveForWeb.antiAlias" = "Anti-aliasing";
        anti_alias_none: "saveForWeb.antiAliasNone" = "None";
        anti_alias_art: "saveForWeb.antiAliasArt" = "Art Optimized";
        anti_alias_type: "saveForWeb.antiAliasType" = "Type Optimized";
        clip_to_artboard: "saveForWeb.clipToArtboard" = "Clip to Artboard";
        include_artboard_fill: "saveForWeb.includeArtboardFill" = "Include Artboard Fill";
        artboard: "saveForWeb.artboard" = "Artboard";
        output: "saveForWeb.output" = "Output";
        output_images: "saveForWeb.outputImages" = "Images";
        output_html: "saveForWeb.outputHtml" = "HTML and Images";
        fit: "saveForWeb.fit" = "Fit";
        actual: "saveForWeb.actual" = "100%";
        download_speed: "saveForWeb.downloadSpeed" = "Download";
        /// `{n}`: a speed under a megabit.
        speed_kbps: template "saveForWeb.speedKbps" = "{n} Kbps";
        /// `{n}`: a speed of a megabit or more.
        speed_mbps: template "saveForWeb.speedMbps" = "{n} Mbps";
        preview_browser: "saveForWeb.previewBrowser" = "Preview in Browser";
        /// `{modifier}`: the key held with the wheel to zoom (Ctrl, or Cmd on macOS).
        pan_hint: template "saveForWeb.panHint" = "Drag to pan · {modifier}+scroll to zoom · Double-click to fit";
        play: "saveForWeb.play" = "Play";
        pause: "saveForWeb.pause" = "Pause";
        /// `{frame}` of `{total}` animation frames.
        frame: template "saveForWeb.frame" = "{frame} / {total}";
        /// `{name}`, `{width}` and `{height}`: the Original pane's second caption line.
        original_caption: template "saveForWeb.originalCaption" = "{name}  ·  {width} × {height} px";
        /// `{format}` and `{size}`: an encoded pane's first caption line ("JPG  48.2K").
        encoded_caption: template "saveForWeb.encodedCaption" = "{format}  {size}";
        /// `{seconds}` and `{speed}`: an encoded pane's second caption line.
        download: template "saveForWeb.download" = "{seconds} sec @ {speed}";
        /// `{count}`: appended to the second line for indexed formats.
        color_count: template "saveForWeb.colorCount" = "  ·  {count} colors";
        /// Appended to the first line when the pane shows a reduced proxy.
        proxy: "saveForWeb.proxy" = "  ·  Proxy preview";
        /// `{name}` and `{number}`: the name of the 4-Up variant panes after the first.
        optimized_variant: template "saveForWeb.optimizedVariant" = "{name} {number}";
        /// `{pane}`, `{first}` and `{second}`: the accessible name of a pane.
        pane_name: template "saveForWeb.paneName" = "{pane}: {first}, {second}";
        /// The pane waits for the app's encode.
        pane_pending: "saveForWeb.panePending" = "Encoding";
        slices: "saveForWeb.slices" = "Slices";
        all_slices: "saveForWeb.allSlices" = "All Slices";
        user_slices: "saveForWeb.userSlices" = "All User Slices";
        selected_slices: "saveForWeb.selectedSlices" = "Selected Slices";
        save_html: "saveForWeb.saveHtml" = "Save HTML and Images";
        web_shift: "saveForWeb.webShift" = "Shift to Web Palette";
        unshift: "saveForWeb.unshift" = "Unshift Colors";
        lock: "saveForWeb.lock" = "Lock Colors";
        make_transparent: "saveForWeb.makeTransparent" = "Map Colors to Transparent";
        delete_color: "saveForWeb.deleteColor" = "Delete Color";
        table_menu: "saveForWeb.tableMenu" = "Color Table Menu";
        unshift_all: "saveForWeb.unshiftAll" = "Unshift All Colors";
        order_unsorted: "saveForWeb.orderUnsorted" = "Order: Unsorted";
        order_hue: "saveForWeb.orderHue" = "Order: Hue";
        order_luminance: "saveForWeb.orderLuminance" = "Order: Luminance";
        order_popularity: "saveForWeb.orderPopularity" = "Order: Popularity";
        table_failed: "saveForWeb.tableFailed" = "The color table is not available because the preview could not be encoded.";
        restore_table: "saveForWeb.restoreTable" = "Restore Generated Table";
        optimize_open: "saveForWeb.optimizeOpen" = "Optimize to File Size…";
        optimize_size: "saveForWeb.optimizeSize" = "Desired File Size (K)";
        optimize_start: "saveForWeb.optimizeStart" = "Start With";
        start_current: "saveForWeb.startCurrent" = "Current Settings";
        start_auto: "saveForWeb.startAuto" = "Auto Select GIF/JPEG";
        optimize_use: "saveForWeb.optimizeUse" = "Use";
        scope_each: "saveForWeb.scopeEach" = "Each Slice";
        scope_current: "saveForWeb.scopeCurrent" = "Current Slice";
        optimize_ok: "saveForWeb.optimizeOk" = "OK";
        optimize_cancel: "saveForWeb.optimizeCancel" = "Cancel Optimize";
        /// `{size}` and `{target}`: the size the search reached and the size asked for.
        optimize_reached: template "saveForWeb.optimizeReached" = "Optimized to {size} for a target of {target}";
        /// `{size}` and `{target}`: the closest size the search found and the size asked for.
        optimize_missed: template "saveForWeb.optimizeMissed" = "Closest found: {size} for a target of {target}";
    }
}

/// What the dialog remembers under its key: the last view and the last confirmed settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Last {
    view: WebView,
    options: SaveForWebOptions,
}

/// The state of the Optimize to File Size… rows.
#[derive(Clone, Default)]
struct OptimizeRows {
    /// The rows are open.
    open: bool,
    /// The Desired File Size in K; `None` until the host answers the opening size or the user types one.
    k: Option<f64>,
    start: OptimizeStart,
    scope: OptimizeScope,
    /// The host's last answer, for the result line.
    answer: Option<OptimizeAnswer>,
    /// Why the host refused the last search; the rows stay open with it.
    refused: Option<Label>,
}

impl OptimizeRows {
    /// Opens the rows; the host answers the opening size.
    fn open(&mut self) {
        self.open = true;
        self.k = None;
        self.refused = None;
    }

    /// Closes the rows and forgets the size they opened at.
    fn close(&mut self) {
        self.open = false;
        self.k = None;
        self.refused = None;
    }

    /// The Desired File Size in K the rows show.
    fn desired_k(&self) -> f64 {
        self.k.unwrap_or(DEFAULT_OPTIMIZE_K)
    }

    /// The search the rows ask for over `options`.
    fn request(&self, options: &SaveForWebOptions) -> OptimizeRequest {
        OptimizeRequest { desired_k: self.desired_k(), start: self.start, scope: self.scope, options: options.clone() }
    }

    /// The host's answer: found options replace the settings and the rows close; a refusal keeps them open with its
    /// reason. The matte of found options is settled for the host's `foreground` and `background`, so the result line
    /// compares what the settings hold. The preview colour stays the current one: it is how the panes look, not what
    /// the search found, and the user may have picked another while the host searched.
    fn answered(
        &mut self,
        answer: &Result<OptimizeAnswer, Label>,
        options: &mut SaveForWebOptions,
        foreground: Option<[u8; 3]>,
        background: Option<[u8; 3]>,
    ) {
        match answer {
            Ok(found) => {
                self.close();
                let mut found = found.clone();
                if let Some(taken) = &mut found.options {
                    taken.settle_matte(foreground, background);
                    *options = SaveForWebOptions { preview_color: options.preview_color, ..taken.clone() };
                }
                self.answer = Some(found);
            }
            Err(reason) => self.refused = Some(reason.clone()),
        }
    }

    /// The host's opening size in bytes: the rows open at it unless the user already typed a size. An answer to rows
    /// that are closed opens them, which is how a story starts them open.
    fn started(&mut self, bytes: u64) {
        if self.k.is_none() {
            self.open = true;
            self.k = Some(bytes as f64 / 1024.0);
        }
    }

    /// What the host handed in this pass: its answer, its opening size, and whether to forget the last answer.
    fn hosted(
        &mut self,
        answer: Option<&Result<OptimizeAnswer, Label>>,
        start: Option<u64>,
        forget: bool,
        options: &mut SaveForWebOptions,
        foreground: Option<[u8; 3]>,
        background: Option<[u8; 3]>,
    ) {
        if let Some(answer) = answer {
            self.answered(answer, options, foreground, background);
        }
        if let Some(bytes) = start {
            self.started(bytes);
        }
        if forget {
            self.answer = None;
        }
    }
}

/// A value automation sets on the dialog's own state, handed in once through the host.
#[derive(Clone, Debug, PartialEq)]
enum WebInput {
    Speed(f64),
    /// `None` fits the pictures.
    Zoom(Option<f32>),
    /// The colours of the Color Table's cells to select.
    Selection(Vec<[u8; 3]>),
    OptimizeOpen,
    OptimizeK(f64),
    OptimizeStart(OptimizeStart),
    OptimizeUse(OptimizeScope),
    OptimizeGo,
    /// The tool strip's active tool.
    Tool(panes::WebTool),
    /// Whether the slice outlines and numbers show.
    SlicesVisible(bool),
    /// A hosted setter moved the palette's reduction since the last pass, wherever the settings stand now.
    ReductionMoved,
    /// Quality or a preset was set: the quality is the app's, even where it equals the one the quality name list shows.
    QualitySet,
    /// Picks a preset by name. `None` clears the pick when a settings change restores the generated table.
    Preset(Option<String>),
    /// Remember, as the footer's button.
    Remember,
}

/// What the dialog keeps in its root container's slot besides the settings.
#[derive(Clone)]
struct Live {
    started: bool,
    link: LinkedSize,
    view: WebView,
    shared: PreviewView,
    selected: WebPane,
    frame: u32,
    playing: bool,
    clock: f64,
    revision: u64,
    reported: u64,
    preview_options: Option<SaveForWebOptions>,
    pending_variant: Option<PendingVariant>,
    /// The selection of the Color Table's cells.
    table: Selection<usize>,
    /// The Shift and Unshift focus targets from the table's last frame.
    table_actions: [Option<egui::Id>; 2],
    /// Restore focus on the next frame if a palette action disappeared while focused.
    recover_table_focus: bool,
    /// The palette entry whose colour request is out.
    editing: Option<Editing>,
    /// The Download speed of the captions in Kbps; not remembered.
    speed: f64,
    /// The Preset row's picker.
    preset: PresetState<String>,
    /// The preset picked last, which the Preset row names while the settings are its own: another preset can have the
    /// same settings and another color table. `None` once a `Restore` event drops its table.
    picked_preset: Option<String>,
    /// The new name of the picked preset after a Rename, until the host lists the preset under it.
    renamed_preset: Option<String>,
    optimize: OptimizeRows,
    /// The tool strip's active tool; Hand when the dialog opens.
    tool: panes::WebTool,
    /// The colour the eyedropper last took; black until it takes one.
    eyedropper: [u8; 3],
    /// Toggle Slices Visibility hid the slice outlines and numbers.
    slices_hidden: bool,
    /// JPEG's quality from before the quality name list's running gesture, which a cancel puts back, and the quality
    /// that gesture last left: any other quality by then is the app's, and stays. Automation setting Quality or a preset
    /// drops it, whatever the quality.
    quality_before: Option<(u8, u8)>,
    /// The name Save Settings… is asking for, while its rows are open.
    save_settings: Option<options::SettingsDraft>,
    /// Repopulate Views was chosen: the shown panes are asked for again once no Four-Up choice is waiting.
    repopulate: bool,
    /// The settings Remember stored while the dialog is open: Reset returns to them instead of the opening ones. The
    /// footer writes them here after the body of the pass (`show`), under the dialog's owner, so they end with it.
    remembered: Option<SaveForWebOptions>,
}

/// The footer picks that wait for a pending variant selection.
#[derive(Clone, Copy, Default)]
struct Deferred {
    /// Save… or Done; the first pick stays.
    finish: Option<FinishAction>,
    /// Remember was picked; it does not replace a waiting Save… or Done, and they do not drop it.
    remember: bool,
}

/// A palette entry waiting for the colour the host was asked for.
#[derive(Clone)]
struct Editing {
    /// The entry's colour when the request went out.
    color: [u8; 3],
    /// The reduction the request went out under.
    asked_under: (WebFormat, ColorTable, u16, bool),
    /// Whether the settings have left that reduction since, even if they came back to it.
    superseded: bool,
}

impl Editing {
    /// Records the settings as they are now. A pass reads them after each step that can move the reduction, since a
    /// later step of the same pass can move it back. Any move counts, a switch to Custom too: the request's answer
    /// must not take the list back from a later pick after a detour through Custom.
    fn sees(&mut self, options: &SaveForWebOptions) {
        self.superseded |= self.asked_under != options.reduction();
    }
}

#[derive(Clone)]
struct PendingVariant {
    index: usize,
    revision: u64,
    deadline: f64,
    select_optimized: bool,
}

#[derive(Clone, Copy)]
enum FinishAction {
    Save,
    Done,
}

impl Default for Live {
    fn default() -> Self {
        Live {
            started: false,
            link: LinkedSize::new(PixelSize::new(1, 1)),
            view: WebView::default(),
            shared: PreviewView::fitting().zoom_range(ZOOM_RANGE),
            selected: WebPane::Encoded(0),
            frame: 0,
            playing: false,
            clock: 0.0,
            revision: 1,
            reported: 0,
            preview_options: None,
            pending_variant: None,
            table: Selection::default(),
            table_actions: [None; 2],
            recover_table_focus: false,
            editing: None,
            speed: OPENING_SPEED,
            preset: PresetState::new(),
            picked_preset: None,
            renamed_preset: None,
            optimize: OptimizeRows::default(),
            tool: panes::WebTool::default(),
            eyedropper: [0, 0, 0],
            slices_hidden: false,
            quality_before: None,
            save_settings: None,
            repopulate: false,
            remembered: None,
        }
    }
}

impl Live {
    /// Records the settings as they are now for a colour request that is out; see [`Editing::sees`].
    fn editing_sees(&mut self, options: &SaveForWebOptions) {
        if let Some(editing) = self.editing.as_mut() {
            editing.sees(options);
        }
    }

    /// The state of a dialog that opens now: the document `size` and, when saved, the last view.
    fn open(size: PixelSize, saved: Option<&Last>) -> Self {
        Live { started: true, link: web_link(size), view: saved.map_or_else(WebView::default, |last| last.view), ..Live::default() }
    }

    /// Puts back the size from when the dialog opened and asks for new encodes.
    fn reset(&mut self) {
        self.link = web_link(self.link.original());
        self.revision += 1;
    }

    /// The Four-Up choice whose encode is ready and whose delay has passed; one still waiting stays for a later pass.
    fn take_ready_variant(&mut self, cx: &impl Animate, pictures: &WebPictures) -> Option<PendingVariant> {
        let pending = self.pending_variant.take()?;
        let ready = pictures.variants[pending.index].as_ref().is_some_and(|variant| variant.revision == pending.revision && variant.picture.is_ok());
        if pending.revision != self.revision || !ready {
            return None;
        }
        if cx.now() >= pending.deadline {
            return Some(pending);
        }
        cx.wake_at(pending.deadline);
        self.pending_variant = Some(pending);
        None
    }

    /// Moves the playing animation on by the time that has passed and asks for the pass of the next frame.
    fn advance(&mut self, cx: &impl Animate, animation: Option<Animation>) {
        let Some(Animation { frames, fps }) = animation.filter(|animation| animation.frames >= 2) else { return };
        let now = cx.now();
        self.frame = self.frame.min(frames - 1);
        if !self.playing {
            self.clock = now;
            return;
        }
        let (frame, clock) = advance_frame(self.frame, frames, fps, self.clock, now);
        self.frame = frame;
        self.clock = clock;
        let rate = f64::from(frame_rate(fps));
        cx.wake_at(now + (1.0 / rate - (now - clock)).clamp(0.0, LONGEST_WAIT));
    }

    /// Applies what automation set; `palette` resolves a colour selection to the shown table's cells.
    fn apply(&mut self, inputs: &[WebInput], palette: Option<&[[u8; 3]]>, options: &SaveForWebOptions, asked: &mut options::Asked) {
        for input in inputs {
            match input {
                WebInput::Speed(kbps) => self.speed = *kbps,
                WebInput::Zoom(None) => self.shared = PreviewView::fitting().zoom_range(ZOOM_RANGE),
                WebInput::Zoom(Some(scale)) => self.shared = self.shared.zoomed_to(*scale),
                WebInput::Tool(tool) => self.tool = *tool,
                WebInput::SlicesVisible(visible) => self.slices_hidden = !visible,
                WebInput::Selection(colors) => {
                    let cells: Vec<usize> = palette
                        .map(|palette| colors.iter().filter_map(|color| palette.iter().position(|shown| shown == color)).collect())
                        .unwrap_or_default();
                    let last = cells.last().copied();
                    self.table = Selection::new(cells, last, last);
                }
                WebInput::OptimizeOpen => {
                    self.optimize.open();
                    asked.optimize_open = true;
                }
                WebInput::OptimizeK(k) => self.optimize.k = Some(*k),
                WebInput::OptimizeStart(start) => self.optimize.start = *start,
                WebInput::OptimizeUse(scope) => self.optimize.scope = *scope,
                WebInput::OptimizeGo => asked.optimize_request = Some(self.optimize.request(options)),
                // Read where the pass looks at the colour request that is out.
                WebInput::ReductionMoved => {}
                WebInput::QualitySet => self.quality_before = None,
                WebInput::Preset(name) => self.pick_preset(name.clone()),
                WebInput::Remember => asked.remember = true,
            }
        }
    }

    /// Reports a reduction change and a preset pick at the point where they replace the current table.
    fn apply_table_pick(&mut self, asked: &mut options::Asked, restore: bool, mut at: usize) {
        if restore {
            asked.table.insert(at, ColorTableEvent { edit: ColorTableEdit::Restore, colors: Vec::new() });
            at += 1;
        }
        if asked.table.iter().any(|event| matches!(event.edit, ColorTableEdit::Restore)) {
            self.picked_preset = None;
        }
        if let Some(name) = asked.picked_preset.take() {
            self.pick_preset(Some(name.clone()));
            asked.table.insert(at, ColorTableEvent { edit: ColorTableEdit::Preset(name), colors: Vec::new() });
        }
    }

    /// Tracks the pick and clears any pending variant selection. A pick requests new encodes for its table.
    fn pick_preset(&mut self, name: Option<String>) {
        if name.is_some() {
            self.revision += 1;
        }
        self.picked_preset = name;
        self.renamed_preset = None;
        self.pending_variant = None;
    }

    /// Keeps the pick on a listed preset: a renamed one goes on under its new name once `names` lists it in place of the
    /// old one, and a pick that is not listed is dropped.
    fn follow_pick(&mut self, names: &[String]) {
        if self.picked_preset.as_ref().is_some_and(|name| !names.contains(name)) {
            self.picked_preset = self.renamed_preset.take().filter(|name| names.contains(name));
        }
    }

    /// The colours of the selected cells of the shown table.
    fn selected_colors(&self, palette: Option<&[[u8; 3]]>) -> Vec<[u8; 3]> {
        let Some(palette) = palette else { return Vec::new() };
        self.table.items.iter().filter_map(|at| palette.get(*at).copied()).collect()
    }
}

/// What the dialog reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct SaveForWebOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open. A path answer closes the dialog as
    /// `CloseReason::Activated`.
    pub closed: Option<CloseReason>,
    /// The completed Save or Done action (`path` is `None` for Done). While a variant selection is pending, the
    /// owner keeps showing the dialog and consumes the result after the selection resolves.
    pub result: Option<SaveForWebResult>,
    /// The settings Remember (Done while Alt is held, in a dialog with
    /// [`remember_button`](SaveForWebDialog::remember_button)) stored in this pass, with no path: the dialog stays open,
    /// and the owner remembers them as it does Done's ([`SaveForWebResult::remember`]), writing no file.
    pub remembered: Option<SaveForWebResult>,
    /// The panes to encode, when the settings, the size, the view or the frame changed: every pane the view shows,
    /// with the revision to answer with.
    pub wanted_variants: Vec<WantedVariant>,
    /// What the dialog asks of the host: the colour picker for the matte (keyed [`MATTE_COLOR_KEY`]) or for a
    /// palette entry (keyed [`PALETTE_COLOR_KEY`]) and, after Save…, the file dialog (keyed [`SAVE_PATH_KEY`]). The
    /// host answers with
    /// [`HostRequests::answer_color`] and [`HostRequests::answer_path`] and gives the answers back through
    /// [`SaveForWebDialog::answers`].
    pub requests: HostRequests,
    /// The settings after the pass.
    pub options: SaveForWebOptions,
    /// The output size after the pass.
    pub size: PixelSize,
    /// The frame the panes show; the app encodes this frame.
    pub frame: u32,
    /// The active preview pane. Adopting an alternative makes Optimized current unless a newer pane click selected another.
    pub selected: WebPane,
    pub(super) variant_pending: bool,
    /// A press of Save, Done or Remember waits for the pending variant.
    pub(super) finish_pending: bool,
    /// This pass's colour table edits.
    pub table: Vec<ColorTableEvent>,
    /// This pass's preset row events.
    pub preset_events: Vec<WebPresetEvent>,
    /// Preview in Browser was pressed in this pass.
    pub browser_preview: bool,
    /// Output Settings… was pressed in this pass.
    pub output_settings: bool,
    /// The Optimize rows opened in this pass: the host answers the opening size.
    pub optimize_open: bool,
    /// The search the Optimize rows filed in this pass.
    pub optimize_request: Option<OptimizeRequest>,
    /// While the Optimize rows are open: the Desired File Size in K, the start and the scope.
    pub optimize_state: Option<(f64, OptimizeStart, OptimizeScope)>,
    /// The Download speed of the captions, in Kbps.
    pub speed: f64,
    /// The panes' zoom as a fraction of the picture's size; `None` while they fit.
    pub zoom: Option<f32>,
    /// The colours of the selected Color Table cells.
    pub selection: Vec<[u8; 3]>,
    /// The pane and the point of its picture (in the picture's pixels from its top-left corner) an Eyedropper click
    /// landed on this pass. The host answers the pixel's colour under [`EYEDROPPER_KEY`]
    /// ([`HostRequests::answer_eyedropper`]); the answer becomes the eyedropper colour.
    pub eyedropper: Option<(WebPane, egui::Pos2)>,
    /// The colour the eyedropper last took; black until it takes one.
    pub eyedropper_color: [u8; 3],
    /// The tool strip's active tool.
    tool: panes::WebTool,
    /// Toggle Slices Visibility hid the slices.
    slices_hidden: bool,
}

impl Outcome for SaveForWebOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The picture the Original pane shows and the answers of the app for the encoded panes.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct WebPictures {
    /// The Original pane's picture, drawn at the document's size in pixels.
    pub original: Option<SizedTexture>,
    /// The encoded panes by index.
    pub variants: [Option<WebVariant>; 3],
}

impl WebPictures {
    /// No pictures yet: every pane waits.
    pub fn new() -> Self {
        Self::default()
    }

    /// The picture of the Original pane.
    #[must_use]
    pub fn original(mut self, original: SizedTexture) -> Self {
        self.original = Some(original);
        self
    }

    /// Takes `variant` for its pane; an index past the third pane is ignored.
    pub fn set(&mut self, variant: WebVariant) {
        if let Some(slot) = self.variants.get_mut(variant.index) {
            *slot = Some(variant);
        }
    }
}

/// The Save for Web dialog: the view tabs over a row of preview panes that share one view, the zoom row, the
/// animation row, and the settings. The settings sit below the previews in a narrow body and beside them in a wide
/// body. It is a [`FormDialog`] over [`SaveForWebOptions`].
///
/// - Keys: Tab walks the controls, Enter is Save… unless a field owns it, Escape cancels. Holding Alt turns Cancel
///   into Reset, which restores the settings and the size from when the dialog opened. In a dialog with
///   [`remember_button`](SaveForWebDialog::remember_button), Alt also turns Done into Remember, which reports the
///   settings in [`SaveForWebOutput::remembered`] and keeps the dialog open; after Remember, Reset restores the
///   remembered settings. Ctrl+Z steps the dialog's own settings. While the Optimize rows are open Save…
///   cannot be accepted, so Enter is the rows' OK.
/// - Panes: a drag pans every pane and Ctrl with the wheel zooms about the pointer. With Hand or Slice Select a double
///   click fits, a plain click on a ready 4-Up alternative adopts its settings unless it hits an explicit slice, other
///   slice clicks select the slice, and Shift adds or removes it. With Zoom or Eyedropper every click, a quick second
///   one too, zooms in a step about the point (Alt with it zooms out) or samples that pixel, and no double click fits.
///   Their hint says so. The arrow keys move the tool's sample point by one picture pixel, ten with Shift, to any pixel
///   up to the picture's edges, and Space or the pane's Click action zooms or samples at it; the pane marks the point and
///   names it. A host's Eyedropper answer is announced politely with the colour's name
///   and hexadecimal value. The zoom row has Fit, 100%, Download speed and optional Preview in Browser.
/// - Color Table: an indexed format whose shown pane carries a palette lists it in a multi-select table with the
///   host's [`TableMarks`]; the icon buttons, the table menu and the Delete key file [`ColorTableEvent`]s on the
///   selected colours, and opening an entry files a colour request keyed [`PALETTE_COLOR_KEY`], whose answer becomes a
///   `Shift` event. A change of format, colour count or palette method, or adoption of a variant, files a `Restore`
///   event, except a switch to [`ColorTable::Custom`], which is the host's edits and files none. When the host lists
///   `ColorTable::Custom`, a Transparent, Web Shift, Shift, Unshift, Unshift All or Delete edit of the table's colours
///   switches the list to Custom; a host that loads a table sets Custom itself. A preset pick files a `Preset` event after any `Restore` from the pick's settings. A host answer
///   applies in the pass that takes it; a second pass of the same frame sees none.
/// - Encoding is the app's: [`SaveForWebOutput::wanted_variants`] lists the panes to encode; the app answers with
///   [`WebVariant`]s in `pictures`, and the dialog drops none: the owner of the pictures drops stale ones
///   ([`HostedSaveForWeb::set_variant`]).
/// - Save… and Done wait for a pending variant selection. Save… then files a path request in [`SaveForWebOutput::requests`] (keyed [`SAVE_PATH_KEY`]); the dialog stays open
///   while the host's file dialog is up (`saving` disables Save…). The host's path answer, given through `answers`,
///   closes the dialog as `CloseReason::Activated` and makes `result` the answer. Done makes `result` the settings with
///   no path.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct SaveForWebDialog<'a> {
    name: String,
    size: PixelSize,
    pictures: WebPictures,
    options: Bind<'a, SaveForWebOptions>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// The Preset list.
    #[prop]
    presets: Vec<WebPreset>,
    /// The document is an animation: the play row shows and the frame advances while playing.
    #[prop]
    animation: Option<Animation>,
    /// Remembers the last view and, through [`SaveForWebResult::remember`], the last settings under `key`. A
    /// remembered set replaces the bound settings when the dialog opens.
    #[prop]
    remember: Option<SaveKey>,
    /// Whether the host's file dialog is open: Save… waits, and holding Alt leaves Cancel in the footer.
    #[prop]
    saving: bool,
    /// The host's answers to earlier requests: the matte colour and the path of the file to write.
    #[prop]
    answers: Vec<HostAnswer>,
    /// The document's slices, for the Slices choice.
    #[prop]
    slices: &'a [WebSlice],
    /// A notice from the host about slices omitted from the preview and export.
    #[prop]
    slice_warning: Option<Label>,
    /// Binds the view tab to `view`: the dialog shows the bound view and writes the tab the user picks, so the host
    /// and the dialog share one value.
    #[prop]
    view: Option<Bind<'a, WebView>>,
    /// Binds the animation frame the panes show to `frame`: the dialog shows the bound frame and writes the frame Play
    /// moves to, so the host and the dialog share one value.
    #[prop]
    frame: Option<Bind<'a, u32>>,
    /// Picks the variant: a raster or a vector document.
    #[prop]
    document: WebDocument,
    /// The formats the host encodes, in list order.
    #[prop]
    formats: &'a [WebFormat],
    /// The Color Table list the host offers.
    #[prop]
    color_tables: &'a [ColorTable],
    /// What the host's colour table says, for the cell marks.
    #[prop]
    marks: Option<&'a TableMarks>,
    /// Shows "Optimize to File Size…" under the Preset row.
    #[prop(flag)]
    optimize: bool,
    /// Shows Save Color Table… and Load Color Table… in the table menu; each files a [`ColorTableEvent`].
    #[prop(flag)]
    table_files: bool,
    /// Shows the preview colour list below Convert to sRGB. The host applies
    /// [`SaveForWebOptions::preview_color`] to every pane it supplies, the Original included: a pick asks for new
    /// encoded previews, but the Original is the host's own picture, so the host reads the options for it.
    #[prop(flag)]
    preview_color: bool,
    /// Greys Embed Color Profile in every format that shows it: the document has no profile the host writes into a
    /// web file.
    #[prop(flag)]
    profile_unavailable: bool,
    /// Shows Output Settings… after the output rows; pressing it reports [`SaveForWebOutput::output_settings`], and the
    /// host opens its own settings.
    #[prop(flag)]
    output_settings: bool,
    /// Shows the Blur field under the JPEG quality. Off by default: the field only sets [`SaveForWebOptions::blur`], so
    /// an app turns it on once its encoder applies that blur to the preview and the saved file.
    #[prop(flag)]
    blur: bool,
    /// Whether the zoom row has Preview in Browser.
    #[prop]
    browser_preview: BrowserPreview,
    /// The Desired File Size in bytes the host answered the Optimize rows' opening with; the rows open at it.
    #[prop]
    optimize_start: Option<u64>,
    /// The host's answer to the Optimize search.
    #[prop]
    optimize_answer: Option<Result<OptimizeAnswer, Label>>,
    /// Drops the Optimize result line: the art changed.
    #[prop(flag)]
    optimize_forget: bool,
    /// The label of the confirming button; Save… unless the host names another.
    #[prop]
    ok_label: Option<Label>,
    /// Holding Alt turns Done into Remember, for a host that stores [`SaveForWebOutput::remembered`]. Without it Done
    /// stays Done whatever the Alt state.
    #[prop(flag)]
    remember_button: bool,
    /// The host's foreground colour, for the Matte list's Foreground Color; without it that entry is disabled, and
    /// settings that name it hold their colour as a picked one.
    #[prop]
    foreground: Option<[u8; 3]>,
    /// The host's background colour, for the Matte list's Background Color; without it that entry is disabled, and
    /// settings that name it hold their colour as a picked one.
    #[prop]
    background: Option<[u8; 3]>,
    /// What automation sets on the dialog's own state, applied once.
    inputs: Vec<WebInput>,
    /// Whether the settings and the view already start from the remembered ones, so the first pass recalls nothing: a
    /// hosted dialog recalls before any pass, and automation may have set a field since.
    recalled: bool,
    /// Where [`HostedSaveForWeb`] keeps Reset.
    hosted_reset: Option<&'a mut FormReset<SaveForWebOptions>>,
}

impl<'a> SaveForWebDialog<'a> {
    /// A dialog for the document `name` of `size` pixels with the app's `pictures`, editing the settings in `options`.
    pub fn new(name: impl Into<String>, size: PixelSize, pictures: WebPictures, options: Bind<'a, SaveForWebOptions>) -> Self {
        SaveForWebDialog {
            name: name.into(),
            size,
            pictures,
            options,
            open: None,
            presets: Vec::new(),
            animation: None,
            remember: None,
            saving: false,
            answers: Vec::new(),
            slices: &[],
            slice_warning: None,
            view: None,
            frame: None,
            document: WebDocument::default(),
            formats: &WebFormat::ALL,
            color_tables: &COLOR_TABLES,
            marks: None,
            optimize: false,
            table_files: false,
            preview_color: false,
            profile_unavailable: false,
            output_settings: false,
            blur: false,
            browser_preview: BrowserPreview::default(),
            optimize_start: None,
            optimize_answer: None,
            optimize_forget: false,
            ok_label: None,
            remember_button: false,
            foreground: None,
            background: None,
            inputs: Vec::new(),
            recalled: false,
            hosted_reset: None,
        }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> SaveForWebOutput {
        self.show_with_bound_restore(ui, true)
    }

    fn show_with_bound_restore(self, ui: &mut Ui, restore_bound_reduction: bool) -> SaveForWebOutput {
        let SaveForWebDialog {
            name,
            size,
            pictures,
            options,
            open,
            presets,
            animation,
            remember,
            saving,
            answers,
            slices,
            slice_warning,
            view,
            frame,
            document,
            formats,
            color_tables,
            marks,
            optimize,
            table_files,
            preview_color,
            profile_unavailable,
            output_settings,
            blur,
            browser_preview,
            optimize_start,
            optimize_answer,
            optimize_forget,
            ok_label,
            remember_button,
            foreground,
            background,
            inputs,
            recalled,
            hosted_reset,
        } = self;
        let mut view_held = view.map(Held::new);
        let mut frame_held = frame.map(Held::new);
        let env = Env::of(ui);
        let words = env.words::<SaveForWebWords>();
        let sizing = env.words::<SizingWords>();
        let units = env.units();
        // Alt turns Done into Remember, as the footer turns Cancel into Reset; the button's name follows its label.
        let done_remembers = remember_button && crate::runtime::pointer::mods(ui.ctx()).alt;
        let done_label = if done_remembers { words.remember.clone() } else { words.done.clone() };

        // PLAN: `FormDialog::enter_confirms` is fixed before the body runs, so it cannot follow the Optimize rows' state,
        // which lives in the body's memory slot; the body's validity gives the same result: while the rows are open the
        // dialog cannot be accepted and Enter is the rows' OK.
        let mut form = FormDialog::new(words.title.clone(), options)
            .ok_label(ok_label.unwrap_or_else(|| words.save.clone()))
            .ok_enabled(!saving)
            .alt_resets(!saving)
            .extra_buttons([FooterButton::new(done_label, DialogRole::Other).stays_open(true)])
            // The content supplies scrolling: the shared body scrolls in a narrow layout, and the previews and
            // settings scroll separately in a wide layout.
            .collection_body(true)
            .outer_gesture(true)
            .answers(answers)
            .on_reset(|cx| cx.memory::<Live>().reset())
            // After Remember, Reset returns to the remembered settings, and is offered only while the settings differ from them.
            .reset_with(|_, opened, cx| cx.memory::<Live>().remembered.clone().unwrap_or_else(|| opened.clone()))
            .edited_with(|values, opened, cx| cx.memory::<Live>().remembered.as_ref().unwrap_or(opened) != values)
            .accept_stays_open(true)
            .shaped(|dialog| dialog.resizable(true).overlay(|overlay| overlay.size(OPEN_SIZE).min_size(LEAST_SIZE)));
        if let Some(open) = open {
            form = form.opened(open);
        }
        if let Some(reset) = hosted_reset {
            form = form.hosted_reset(reset);
        }

        let mut after = Live::default();
        let mut wanted = Vec::new();
        let mut chosen = None;
        let mut finished = SaveForWebOptions::default();
        let mut reported = options::Asked::default();
        let mut browser_pressed = false;
        let mut eyedropper = None;
        let mut body_id = None;
        let shown = form.show(ui, |ui, cx, options| {
            body_id = Some(cx.id);
            let mut live = cx.memory::<Live>().clone();
            let mut restored = false;
            let mut asked = options::Asked::default();
            if !live.started {
                let saved = remember.as_ref().and_then(|key| cx.saved::<Option<Last>>(key).clone());
                live = Live::open(size, saved.as_ref());
                if let Some(last) = saved.as_ref().filter(|_| !recalled) {
                    *options = last.options.remembered();
                    // A dialog without the list cannot show or reset a colour an opted-in build remembered.
                    if !preview_color {
                        options.preview_color = WebPreviewColor::default();
                    }
                    restored = true;
                }
            }
            let before = (options.clone(), live.link.pixels(), live.view, live.frame);
            let bound_changed = live.preview_options.as_ref().is_some_and(|requested| requested != options);
            // A measuring run reads the view but never writes it, as `FormDialog` does for its own bind.
            let measuring = crate::runtime::measure::active(ui.ctx());
            if let Some(held) = view_held.as_mut()
                && let Some(bound) = held.read(&mut **cx)
            {
                if restored {
                    if !measuring {
                        held.write(&mut **cx, &bound, live.view, "view");
                    }
                } else {
                    live.view = bound;
                }
            }
            // A reduction the settings moved to while a colour request is out supersedes it, whatever they hold when
            // the answer comes: the host's setters report a move between two passes, which may have come back since.
            if let Some(editing) = live.editing.as_mut() {
                editing.superseded |= inputs.contains(&WebInput::ReductionMoved);
                editing.sees(options);
            }
            let mut answered_edit = false;
            for answer in cx.take_answers() {
                match answer {
                    HostAnswer::Color { key, color } if key == MATTE_COLOR_KEY => {
                        let Rgba([r, g, b, _]) = color.to_rgba();
                        options.matte = [r, g, b];
                        options.matte_kind = WebMatte::Other;
                    }
                    HostAnswer::Color { key, color } if key == PALETTE_COLOR_KEY => {
                        if let Some(editing) = live.editing.take() {
                            // An answer for a table the settings have since left shifts its entry, as it always did,
                            // but does not take the list back from the newer pick; nor does the colour the entry had.
                            let Rgba([r, g, b, _]) = color.to_rgba();
                            answered_edit |= !editing.superseded && [r, g, b] != editing.color;
                            asked.table.push(ColorTableEvent { edit: ColorTableEdit::Shift([r, g, b]), colors: vec![editing.color] });
                        }
                    }
                    HostAnswer::Eyedropper { key, color } if key == EYEDROPPER_KEY => {
                        let Rgba([r, g, b, _]) = color.to_rgba();
                        live.eyedropper = [r, g, b];
                        // The sample is taken from the focused pane, away from the swatch that shows it.
                        crate::runtime::access::announce(ui.ctx(), panes::eyedropper_announcement(&env, [r, g, b]), Politeness::Polite);
                    }
                    HostAnswer::Path { key, path } if key == SAVE_PATH_KEY => {
                        chosen = Some(path);
                        cx.request_close_as(CloseReason::Activated);
                    }
                    _ => {}
                }
            }
            // The events from here on are this pass's own edits; the ones before are the answers'.
            let answered = asked.table.len();
            options.apply_size(&mut live.link);
            // A frame the host set is a change from the one the last pass showed: the panes are encoded again.
            if let Some(bound) = frame_held.as_mut().and_then(|held| held.read(&mut **cx)) {
                live.frame = bound;
            }
            let frame_before = live.frame;
            live.advance(&**cx, animation);
            let view_before = live.view;

            live.optimize.hosted(optimize_answer.as_ref(), optimize_start, optimize_forget, options, foreground, background);
            if optimize_answer.is_some() {
                // The settings the answer brings count for a colour request that is out, whatever the rows pick after.
                live.editing_sees(options);
            }
            let palette = palette_of(&pictures, live.selected);
            live.apply(&inputs, palette, options, &mut asked);

            let mut slice_click = None;
            let mut sample = None;
            let mut adopted_variant = false;
            let failed = failed_of(&pictures, live.selected);
            let below = ui.available_width() < BESIDE_LEAST * Env::of(ui).tokens.size.length.field.md;
            // Beside each other the panes and the settings each fill the height and scroll on their own. One below the
            // other they take their own heights and the body around them scrolls. Both arrangements have the same
            // containers, so a control keeps its id, and with it the focus, when the dialog's width changes.
            let (preview_sizing, settings_sizing) = if below { (Sizing::FillWidth, Sizing::FillWidth) } else { (Sizing::Fill, Sizing::FillHeight) };
            let height = ui.available_height();
            let mut columns = |ui: &mut Ui| {
                let mut variant_click = None;
                panes::tool_strip(ui, &mut live, !slices.is_empty(), below);
                // The hint names what a click does with the tool the strip has just made active.
                let hint = zoom_hint(&env, &words, live.tool);
                Stack::new().sizing(preview_sizing).gap(Gap::Stack).id_salt("preview").show(ui, |ui, _| {
                    let reads = panes::Panes {
                        words: &words,
                        units: &units,
                        name: &name,
                        size,
                        pictures: &pictures,
                        animation,
                        hint: &hint,
                        options: &*options,
                        slices,
                        chosen: options.slices.selected(),
                        browser: &browser_preview,
                        speed: live.speed,
                        sizing: preview_sizing,
                    };
                    variant_click = panes::show(ui, &reads, &mut live, &mut slice_click, &mut sample, &mut browser_pressed);
                    if let Some(warning) = &slice_warning {
                        Text::new(warning.clone()).role(TypeRole::Caption).tone(Tone::Warn).show(ui);
                    }
                });
                // The ready panes were encoded before this pass. A host answer can change the settings
                // before a click is handled, and a later pass can invalidate a queued click.
                if bound_changed
                    || saving
                    || (&*options, live.link.pixels(), live.view, live.frame) != (&before.0, before.1, before.2, before.3)
                    || live.view != WebView::FourUp
                {
                    live.pending_variant = None;
                } else if !measuring && let Some(choice) = variant_click {
                    let delay = if choice.wait_for_refit { craft_behavior::press::MULTI_CLICK_TIME } else { 0.0 };
                    live.pending_variant =
                        Some(PendingVariant { index: choice.index, revision: live.revision, deadline: cx.now() + delay, select_optimized: true });
                }
                let variant = if measuring { None } else { live.take_ready_variant(&**cx, &pictures) };
                if let Some(variant) = variant {
                    let [half, quarter] = four_up_variants(options);
                    let selected = if variant.index == 1 { half } else { quarter };
                    if variant.select_optimized {
                        live.selected = WebPane::Encoded(0);
                    }
                    if selected != *options {
                        *options = selected;
                        adopted_variant = true;
                        live.editing_sees(options);
                    }
                }
                Stack::new().sizing(settings_sizing).scroll(Scroll::vertical()).id_salt("settings").show(ui, |ui, _| {
                    let kit = options::Kit {
                        words: &words,
                        sizing: &sizing,
                        units: &units,
                        presets: &presets,
                        palette,
                        failed,
                        marks,
                        formats,
                        color_tables,
                        document: &document,
                        optimize,
                        table_files,
                        preview_color,
                        profile_unavailable,
                        output_settings,
                        blur,
                        has_slices: !slices.is_empty(),
                        foreground,
                        background,
                    };
                    options::show(ui, &kit, options, &mut live, &mut asked)
                });
            };
            Stack::new().fill().scroll(Scroll::vertical()).id_salt("body").show(ui, |ui, _| {
                // The settings column is as wide as its rows, so none is cut at its edge; the panes take the rest. In a row
                // that wraps, each is a line of its own.
                let row = Row::new().fill_width().gap(Gap::Section);
                let row = if below { row.wrap(true).wrap_width(WrapWidth::Room) } else { row.room_height(height) };
                row.id_salt("columns").show(ui, |ui, _| columns(ui));
            });
            if let Some(panes::SliceClick { number, add }) = slice_click {
                options.slices.select(number, add);
            }

            // The reduction as this pass picked it, before a hand edit makes the table Custom. Whatever moved it (an
            // Optimize answer, an adopted encode, a preset or the rows above the table) did so before the table's own
            // edits of this pass and after the answers'.
            let picked = options.reduction();
            // A table picked in this pass supersedes a colour request that is out, as one picked between passes does.
            live.editing_sees(options);
            let picked_in_pass = reduction_drops_edits(before.0.reduction(), picked);
            // Choosing another encode or changing the reduction drops the host's edits of the generated table; a switch
            // to the Custom table, which is those edits, keeps them.
            let bound_reduction_changed = restore_bound_reduction
                && live.preview_options.as_ref().is_some_and(|requested| reduction_drops_edits(requested.reduction(), picked));
            let dropped = adopted_variant || picked_in_pass || bound_reduction_changed;
            // Changing the table's colours by hand makes it the Custom table, where the host lists one. An edit made in
            // this pass is an edit of the table as picked. A reduction change or preset pick takes precedence over
            // an earlier colour answer in this pass, and superseded answers leave the pick in place.
            // Unshift All changes nothing in a table the host reports no web-shifted colour of; a host that does not
            // report that state may have some.
            let none_shifted = marks
                .and_then(|marks| marks.web_shifted.as_deref())
                .zip(palette)
                .is_some_and(|(shifted, palette)| !palette.iter().any(|color| shifted.contains(color)));
            let edited = asked
                .table
                .iter()
                .skip(answered)
                .any(|event| edits_colors(&event.edit) && !(none_shifted && event.edit == ColorTableEdit::UnshiftAll));
            let answered_current = answered_edit && !picked_in_pass && asked.picked_preset.is_none();
            let customized = color_tables.contains(&ColorTable::Custom) && (edited || answered_current);
            // Install the picked table before applying a hand edit that makes it Custom.
            let at = if customized && edited { answered } else { asked.table.len() };
            live.apply_table_pick(&mut asked, dropped, at);
            if customized {
                options.color_table = ColorTable::Custom;
            }
            if bound_changed || (options.clone(), live.link.pixels(), live.view, live.frame) != before {
                live.revision += 1;
            }
            // Repopulate Views asks the host for every shown pane again, from the current settings. A new revision
            // drops a waiting Four-Up choice, and a held Save or Done with it, so the choice resolves first.
            if live.repopulate && live.pending_variant.is_none() {
                live.repopulate = false;
                live.revision += 1;
            }
            if live.frame != frame_before
                && !measuring
                && let Some(held) = frame_held.as_mut()
            {
                held.write(&mut **cx, &frame_before, live.frame, "frame");
            }
            if live.view != view_before {
                if !measuring && let Some(held) = view_held.as_mut() {
                    held.write(&mut **cx, &view_before, live.view, "view");
                }
                if let Some(key) = &remember {
                    let saved = cx.saved::<Option<Last>>(key);
                    let kept = saved.as_ref().map_or_else(|| options.remembered(), |last| last.options.clone());
                    *saved = Some(Last { view: live.view, options: kept });
                }
            }
            if let Some(request) = asked.color.take() {
                cx.requests().request_color(request);
            }
            wanted = Self::wanted(&live, options);
            if live.reported != live.revision {
                live.preview_options = Some(options.clone());
                live.reported = live.revision;
            }
            *cx.memory::<Live>() = live.clone();
            let accepts = !live.optimize.open;
            if !measuring {
                eyedropper = sample;
            }
            after = live;
            finished = options.clone();
            reported = asked;
            accepts
        });

        let live = after;
        let pixels = live.link.pixels();
        let mut requests = shown.requests;
        let picked = match shown.picked {
            Some(0) => Some(FinishAction::Save),
            Some(DONE_BUTTON) if !done_remembers => Some(FinishAction::Done),
            _ => None,
        };
        // Automation's Remember is the button's.
        let picked_remember = (done_remembers && shown.picked == Some(DONE_BUTTON)) || (remember_button && reported.remember);
        let mut finish_pending = false;
        let (action, remembers) = if crate::runtime::measure::active(ui.ctx()) {
            (None, false)
        } else {
            // The footer reports its pick after the body has returned, so remember the pick under the dialog.
            let owner = shown.response.id;
            with_shown(ui.ctx(), owner, owner.with("save-for-web-finish"), |deferred: &mut Deferred| {
                if shown.closed.is_some() {
                    *deferred = Deferred::default();
                    return (None, false);
                }
                if let Some(picked) = picked {
                    deferred.finish.get_or_insert(picked);
                }
                deferred.remember |= picked_remember;
                if live.pending_variant.is_some() {
                    finish_pending = deferred.finish.is_some() || deferred.remember;
                    return (None, false);
                }
                let action = deferred.finish.take().filter(|action| {
                    if matches!(action, FinishAction::Save) && live.optimize.open {
                        crate::runtime::frame::refuse(ui.ctx());
                    }
                    !matches!(action, FinishAction::Save) || (!saving && !live.optimize.open)
                });
                (action, std::mem::take(&mut deferred.remember))
            })
        };
        if matches!(action, Some(FinishAction::Save)) {
            requests.request_path(save_request(&name, finished.format));
        }
        let finish = if let (Some(accepted), Some(path)) = (shown.accepted, chosen) {
            Some((accepted, Some(path)))
        } else if matches!(action, Some(FinishAction::Done)) {
            Some((finished.clone(), None))
        } else {
            None
        };
        // Remember stores the settings for the next passes' Reset and reports them; the dialog stays open.
        let remembered = match body_id {
            Some(body) if remembers => {
                // A Done that finishes in this pass closes the dialog: no later pass reads the settings.
                if !matches!(action, Some(FinishAction::Done)) {
                    // The footer reports its pick after the body, so the settings go into the body's `Live` slot, which
                    // the body wrote back this pass. Its owner is the dialog's component, as the body's own write-back
                    // records it, so the settings go with the dialog when it is removed, read or not.
                    with_shown(ui.ctx(), shown.response.id, body, |live: &mut Live| live.remembered = Some(finished.clone()));
                    crate::runtime::frame::request_repaint(ui.ctx());
                }
                Some(result_of(finished.clone(), None, pixels, live.view, remember.clone()))
            }
            _ => None,
        };
        let result = finish.map(|(accepted, path)| result_of(accepted, path, pixels, live.view, remember));
        let palette = palette_of(&pictures, live.selected);
        SaveForWebOutput {
            response: shown.response,
            closed: shown.closed,
            result,
            remembered,
            wanted_variants: wanted,
            requests,
            options: finished,
            size: pixels,
            frame: live.frame,
            selected: live.selected,
            variant_pending: live.pending_variant.is_some(),
            finish_pending,
            table: reported.table,
            preset_events: reported.presets,
            browser_preview: browser_pressed,
            output_settings: reported.output_settings,
            optimize_open: reported.optimize_open,
            optimize_request: reported.optimize_request,
            optimize_state: live.optimize.open.then(|| (live.optimize.desired_k(), live.optimize.start, live.optimize.scope)),
            speed: live.speed,
            zoom: (!live.shared.fit).then_some(live.shared.transform.scale),
            selection: live.selected_colors(palette),
            eyedropper,
            eyedropper_color: live.eyedropper,
            tool: live.tool,
            slices_hidden: live.slices_hidden,
        }
    }
}

/// The answer of a confirmed dialog: the settings, the file (none for Done), the output size, and what the next open
/// remembers (the settings without the slices and the artboard, which belong to one document, and with the default
/// table in place of Custom, which is one document's edits).
fn result_of(options: SaveForWebOptions, path: Option<PathBuf>, size: PixelSize, view: WebView, remember: Option<SaveKey>) -> SaveForWebResult {
    SaveForWebResult {
        options: options.clone(),
        path,
        width: size.width,
        height: size.height,
        table_events: Vec::new(),
        remember: remember.map(|key| (key, Last { view, options: options.remembered() })),
    }
}

/// The palette of the encoded pane `pane`; an Original pane has none.
fn palette_of(pictures: &WebPictures, pane: WebPane) -> Option<&[[u8; 3]]> {
    let WebPane::Encoded(index) = pane else { return None };
    pictures.variants.get(index)?.as_ref()?.palette.as_deref()
}

/// Whether the encode of the pane `pane` failed.
fn failed_of(pictures: &WebPictures, pane: WebPane) -> bool {
    let WebPane::Encoded(index) = pane else { return false };
    matches!(pictures.variants.get(index), Some(Some(WebVariant { picture: Err(_), .. })))
}

/// `color` as `#rrggbb`.
fn hex(color: [u8; 3]) -> String {
    let [r, g, b] = color;
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The colour `#rrggbb` names.
fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.chars().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// The Width and Height of a document of `size`, which stop at [`MAX_SIDE`].
fn web_link(size: PixelSize) -> LinkedSize {
    LinkedSize::new(size).max_side(MAX_SIDE)
}

/// The percent a document of `original` is written at when `percent` is asked: the percent held to
/// [`LEAST_PERCENT`] to [`MAX_PERCENT`] (100 for one that is not a number) and lowered until no side is over
/// [`MAX_SIDE`]. A document larger than that opens at the largest percent that fits.
fn web_percent(original: PixelSize, percent: f64) -> f64 {
    let percent = if percent.is_finite() { percent.clamp(LEAST_PERCENT, MAX_PERCENT) } else { 100.0 };
    let longer = f64::from(original.width.max(original.height).max(1));
    percent.min(MAX_SIDE / longer * 100.0)
}

/// The output size at `percent` of `original`: both sides at [`web_percent`], each rounded and at least 1 pixel.
fn web_size_at(original: PixelSize, percent: f64) -> PixelSize {
    let percent = web_percent(original, percent);
    // Multiply before dividing, as a percent replays elsewhere (`LinkedSize`): percent / 100 is not exact in binary.
    let side = |pixels: u32| (f64::from(pixels.max(1)) * percent / 100.0).round().clamp(1.0, MAX_SIDE) as u32;
    PixelSize::new(side(original.width), side(original.height))
}

/// The percent the Percent row shows for `size`. A size set by percent shows the percent it is written at
/// ([`web_percent`]), not one measured back from the rounded pixels: Percent 0 reads 0.01 %, and a document over
/// [`MAX_SIDE`] reads its fitted percent however narrow it is. A size set by its sides shows the width's percent of
/// the opening width.
fn shown_percent(options: &SaveForWebOptions, size: PixelSize, original: PixelSize) -> f64 {
    if options.size.is_some() {
        return percent_of(size, original);
    }
    (web_percent(original, options.percent) * 100.0).round() / 100.0
}

/// The percent `size` is of `original`, rounded to two decimals.
fn percent_of(size: PixelSize, original: PixelSize) -> f64 {
    (f64::from(size.width) / f64::from(original.width.max(1)) * 10_000.0).round() / 100.0
}

/// The file dialog request for `name` in `format`: the document's name without its extension, with the format's.
fn save_request(name: &str, format: WebFormat) -> PathRequest {
    let stem = Path::new(name).file_stem().map_or_else(|| name.to_owned(), |stem| stem.to_string_lossy().into_owned());
    let extension = format.extension();
    PathRequest::save(SAVE_PATH_KEY, format!("{stem}.{extension}"), [PathFilter::new(format.name(), &[extension])])
}

/// The pan and zoom hint of `tool`, naming the key the wheel zooms with on this platform. Zoom and Eyedropper take every
/// click, so their hints say what a click and Space do, not that a double click fits; Hand and Slice Select keep the
/// double-click fit.
fn zoom_hint(env: &Env, words: &SaveForWebWords, tool: panes::WebTool) -> Label {
    let view = env.view();
    let keys_of = |mods: Mods| {
        let mut keys = Chord::new(mods, Key::Plus).parts_for(view.shell().os, view.keyboard_layout());
        keys.pop();
        keys.join("+")
    };
    let modifier = keys_of(Mods::CMD);
    panes::tool_hint(env, tool, &modifier, &keys_of(Mods::ALT))
        .unwrap_or_else(|| Label::from(words.pan_hint.fill(&[("modifier", modifier.as_str())])))
}

/// The frame rate to use: `fps`, or the default for one that is not a positive number.
fn frame_rate(fps: f32) -> f32 {
    if fps.is_finite() && fps > 0.0 { fps } else { DEFAULT_FPS }
}

/// `frame` after the time from `last` to `now`, and the clock to carry on from; the fraction of a frame that has not
/// yet passed is kept.
pub(crate) fn advance_frame(frame: u32, frames: u32, fps: f32, last: f64, now: f64) -> (u32, f64) {
    let frames = frames.max(1);
    let frame = frame.min(frames - 1);
    if !now.is_finite() {
        return (frame, last);
    }
    if !last.is_finite() || now < last {
        return (frame, now);
    }
    let fps = f64::from(frame_rate(fps));
    let elapsed = (now - last) * fps;
    if !elapsed.is_finite() {
        return (frame, now);
    }
    let steps = elapsed.floor();
    if steps < 1.0 {
        return (frame, last);
    }
    let delta = ((steps % f64::from(frames)) as u32) % frames;
    ((frame + delta) % frames, now - (elapsed - steps) / fps)
}

/// 4-Up's two extra panes: a GIF that dithers (a dither other than None, at an amount above 0 %) as the current
/// settings and the same settings with a dither amount of 0 %; JPEG and lossy WebP at half and a quarter of the
/// quality; a GIF that does not dither and PNG-8 at half and a quarter of the colours; any other format as PNG-8 at
/// 128 colours and GIF at 64 colours. A variant's count is never automatic, so the host reduces to it.
pub(crate) fn four_up_variants(settings: &SaveForWebOptions) -> [SaveForWebOptions; 2] {
    if settings.format == WebFormat::Gif && settings.dither != Dither::None && settings.dither_amount > 0 {
        let mut undithered = settings.clone();
        undithered.dither_amount = 0;
        return [settings.clone(), undithered];
    }
    [2u16, 4].map(|divisor| {
        let mut variant = settings.clone();
        match settings.format {
            WebFormat::Jpeg | WebFormat::WebP if !(settings.format == WebFormat::WebP && settings.lossless) => {
                variant.quality = (f64::from(settings.quality) / f64::from(divisor)).round().max(1.0) as u8;
            }
            WebFormat::Gif | WebFormat::Png8 => {
                variant.colors = (f64::from(settings.colors) / f64::from(divisor)).round().max(2.0) as u16;
                variant.auto_colors = false;
            }
            _ => {
                variant.format = if divisor == 2 { WebFormat::Png8 } else { WebFormat::Gif };
                variant.colors = 256 / divisor;
                variant.auto_colors = false;
            }
        }
        variant
    })
}

/// Seconds to download `bytes` at `kbps` kilobits per second, rounded up.
pub(crate) fn download_seconds(bytes: u64, kbps: f64) -> u64 {
    (bytes as f64 * 8.0 / (kbps * 1000.0)).ceil() as u64
}

impl SaveForWebDialog<'_> {
    /// The panes to encode when the revision changed since the last report.
    fn wanted(live: &Live, options: &SaveForWebOptions) -> Vec<WantedVariant> {
        if live.revision == live.reported {
            return Vec::new();
        }
        let revision = live.revision;
        let mut wanted = Vec::new();
        if live.view != WebView::Original {
            wanted.push(WantedVariant { index: 0, request: PreviewRequest::new(revision, options.clone()) });
        }
        if live.view == WebView::FourUp {
            let [half, quarter] = four_up_variants(options);
            wanted.push(WantedVariant { index: 1, request: PreviewRequest::new(revision, half) });
            wanted.push(WantedVariant { index: 2, request: PreviewRequest::new(revision, quarter) });
        }
        wanted
    }
}
