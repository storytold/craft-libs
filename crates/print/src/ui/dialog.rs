//! `PrintDialog`: Photoshop's Print Settings (the preview pane, the printer panel and the app's
//! sections), and `HostedPrint`, the same dialog owned by a `DialogHost`.

use std::sync::Arc;
use std::sync::mpsc::Receiver;

use craft_behavior::{CursorIcon, EditEvent, EditEvents, IconId, Metrics, Mixed, PartKey, PointerButton, PressPhase, Sense, Value, keyed};
use craft_theme::variant::Tone;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Segmented;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, Input, LabelScheme, MeasureCx, Name, NoValue, Outcome, PaintUi,
    PartsCx, Pointer as _, Politeness, Props as _, Remember as _, Role, Scroll, Show as _, ShowContainer as _, Validity, WordSetCx as _, announce,
    clicked,
};
use craft_ui::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, HoldsOk, StackDialog, dialog_id};
use craft_ui::display::{Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout::{RowAlign, SectionGroup};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ListRow;
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::patterns::form_dialogs::{
    DialogFields, FieldValue, FormDialog, HostRequests, PagerStep, PanePager, Param, ParamKind, ParamRows, SectionList, set_color_field,
    set_param_field,
};
use craft_ui::patterns::presets::{
    NameCheck, NameRefuses, NamedPresetEvent, NamedPresetRow, Naming, PickerField, PresetError, PresetPicker, PresetRow, PresetSource, PresetState,
    PresetWords,
};
use craft_ui::primitives::{ContentPainterCx, StrokeWidth, TextRun, Wrap, fill_polygon};
use craft_ui::runtime::env::{Env, EnvView, Label, Message, UnitKind};
use craft_ui::runtime::focus::{ActivateKeys, Initial, KeepKeys, KeyUse};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::requests::HostAnswer;
use craft_ui::sections::{DialogRole, FooterButton, HeaderStrength, Section};
use craft_ui::style::{ComponentStyle, Corners, DataColor, RuleKind, RuleLook, StyleColor, StyleCx, SurfaceKind, TypeRole};
use craft_ui::text::TextField;
use egui::load::SizedTexture;
use egui::{Color32, Mesh, Pos2, Rect, Response, Shape, TextureId, Ui, Vec2, pos2, vec2};

use super::panel::{Destinations, DriverControls, MOST_COPIES, PrintPanel, PrintPanelLayout, PrintWords};
use super::views::{self, Detail, DetailRows, OverflowLook, PrintPreviewView};
use super::{Destination, Duplex, Printer, Settings, State};

craft_ui::words! {
    /// The words of the print dialog.
    pub struct PrintDialogWords {
        title: "printDialog.title" = "Print Settings";
        title_document: "printDialog.titleDocument" = "Print";
        print: "printDialog.print" = "Print";
        done: "printDialog.done" = "Done";
        preview: "printDialog.preview" = "Print preview image";
        printer_setup: "printDialog.printerSetup" = "Printer Setup";
        image_box: "printDialog.imageBox" = "Image box";
        sections: "printDialog.sections" = "Sections";
        preset: "printDialog.preset" = "Print Preset";
        custom: "printDialog.custom" = "[Custom]";
        preset_name: "printDialog.presetName" = "Preset name";
        save_preset: "printDialog.savePreset" = "Save Preset";
        define: "printDialog.define" = "Define…";
        previous: "printDialog.previous" = "Previous";
        next: "printDialog.next" = "Next";
        sheet_of: template "printDialog.sheetOf" = "{n} of {count}";
        overflow: "printDialog.overflow" = "Does not fit the paper";
        overflow_printable: "printDialog.overflowPrintable" = "Outside the printable area";
        preview_view: "printDialog.previewView" = "Preview view";
        view_standard: "printDialog.viewStandard" = "Standard";
        view_text: "printDialog.viewText" = "Text";
        view_paper: "printDialog.viewPaper" = "Paper";
        no_details: "printDialog.noDetails" = "No details";
        paper_unknown: "printDialog.paperUnknown" = "The paper size is not known";
        paper_width: "printDialog.paperWidth" = "Paper width";
        paper_height: "printDialog.paperHeight" = "Paper height";
        margin_left: "printDialog.marginLeft" = "Left margin";
        margin_right: "printDialog.marginRight" = "Right margin";
        margin_top: "printDialog.marginTop" = "Top margin";
        margin_bottom: "printDialog.marginBottom" = "Bottom margin";
    }
}

/// The index `FormOutput::picked` gives the Print button: Print is 0, Cancel 1, and the extra buttons start at 2.
const PRINT_BUTTON: usize = 0;

/// The index `FormOutput::picked` gives the Done button of the `Image` layout, its one extra button.
const DONE_BUTTON: usize = 2;

/// The image box of the preview.
const IMAGE: PartKey = PartKey::new("image");

/// The message a preview shows instead of a sheet.
const MESSAGE: PartKey = PartKey::new("message");

/// The whole preview, where a click steps the view.
const DRAWING: PartKey = PartKey::new("drawing");

/// One text of the Text or Paper view.
const DETAIL: PartKey = PartKey::new("detail");

/// How far, in paper points, an area may pass the paper's edge by rounding alone.
const PAPER_TOLERANCE: f32 = 0.01;

/// How opaque the fill of an area that does not fit is, of 255: the page shows through it.
const OVERFLOW_FILL_ALPHA: u8 = 72;

/// How far a crop or registration mark stands from the image box, and how long it is, in screen points.
const MARK_GAP: f32 = 4.0;
const MARK_LEN: f32 = 10.0;

/// The fewest control rows the folding region of `PrintLayout::Panes` scrolls in; with less height left beside the
/// preview, the sections stand in full.
const FOLDING_LEAST_ROWS: f32 = 3.0;

/// Which marks the preview draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PrintMarks {
    /// Corner crop marks.
    pub corner_crop: bool,
    /// Center crop marks.
    pub center_crop: bool,
    /// Registration marks.
    pub registration: bool,
    /// The description.
    pub description: bool,
    /// The labels.
    pub labels: bool,
}

/// How the print dialog is arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrintLayout {
    /// The preview at the start edge, the printer panel and the sections at the end edge.
    #[default]
    Image,
    /// Printer Setup and the app's sections in a scrolling column, then the sheet preview, its pager, the readout and
    /// the notes at the end edge; no Done button.
    Document,
    /// The preset row, the printer row and the header rows above a list of sections beside the shown one, with the
    /// preview under the list.
    Sections,
    /// The preview filling the start half; at the end half Printer Setup in two columns
    /// ([`PrintPanelLayout::Columns`]) holding the rows of the sections marked [`PrintSection::in_printer_setup`],
    /// the fixed sections under it, then the folding sections in a region that scrolls.
    Panes,
}

/// What the sheet preview shows on the paper.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SheetContent {
    /// One image box holding a picture; the box can be dragged.
    #[non_exhaustive]
    Image {
        /// The image box on the paper.
        image: egui::Rect,
        /// The picture of the document.
        picture: SizedTexture,
    },
    /// The pages placed on the sheet, clipped to the paper.
    Pages(Vec<SheetPage>),
    /// A message centred in the preview, with no paper.
    Message(Label),
}

/// One page placed on a sheet.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SheetPage {
    /// The page's corners on the paper, in paper points.
    pub corners: [Pos2; 4],
    /// The page's picture; none draws a muted stand-in with `number` centred.
    pub picture: Option<TextureId>,
    /// The part of the picture to draw.
    pub uv: egui::Rect,
    /// The page's number, shown on the stand-in.
    pub number: String,
}

impl SheetPage {
    /// A page at `corners` with no picture, numbered `number`.
    pub fn new(corners: [Pos2; 4], number: impl Into<String>) -> Self {
        SheetPage { corners, picture: None, uv: Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), number: number.into() }
    }

    /// The page's picture `id` and the part `uv` of it to draw.
    #[must_use]
    pub fn picture(mut self, id: TextureId, uv: egui::Rect) -> Self {
        self.picture = Some(id);
        self.uv = uv;
        self
    }
}

/// What the app's layout says for this pass, in points.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PrintSheet {
    /// The paper's size.
    pub paper: egui::Vec2,
    /// The paper behind the image or pages, in the document preview's colors.
    paper_color: Option<Color32>,
    /// The printable area of the paper, when the printer says.
    pub printable: Option<egui::Rect>,
    /// The marks to draw, around the image box or the pages.
    pub marks: PrintMarks,
    /// The readout under the preview.
    pub readout: Label,
    /// How many sheets the document prints on; 1 for a document that fits one.
    pub count: usize,
    /// The outline of each sheet on the paper, in paper points, for a document that prints on several.
    pub outlines: Vec<egui::Rect>,
    /// What the sheet shows on the paper.
    pub content: SheetContent,
    /// The borders drawn around the pages, in paper points.
    pub borders: Vec<egui::Rect>,
    /// The cut lines, in paper points.
    pub cuts: Vec<[Pos2; 2]>,
    /// The notes under the readout.
    pub notes: Vec<Label>,
    /// The areas of the sheet's content that do not fit, in paper points.
    overflow: Vec<egui::Rect>,
    /// The slug areas, in paper points.
    slugs: Vec<egui::Rect>,
    /// Whether the band outside the printable area is hatched.
    hatch_unprintable: bool,
    /// The rows of the Text view.
    rows: Vec<(Label, Label)>,
    /// The rows under the drawing in the Paper view.
    paper_rows: Vec<(Label, Label)>,
    /// The unit of the Paper view's dimensions.
    dimension_unit: UnitKind,
    /// What to read out.
    announce: Option<Label>,
    /// The accessible name of the drawing.
    name: Option<Label>,
}

/// The `areas` whose place is known: one with a coordinate that is no number is left out, before any arithmetic on it. An
/// infinite area is known, and reaches past every edge.
fn known(areas: &[Rect]) -> impl Iterator<Item = Rect> {
    areas.iter().copied().filter(|area| !area.any_nan())
}

/// What the content of a sheet that does not fit misses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Missed {
    /// Every area lies on the paper, where the printer does not reach.
    PrintableArea,
    /// Some area leaves the paper.
    Paper,
}

impl Missed {
    /// What the dialog says of it, and how grave it is.
    fn said(self, words: &PrintDialogWords) -> (&Label, Tone) {
        match self {
            Missed::PrintableArea => (&words.overflow_printable, Tone::Warn),
            Missed::Paper => (&words.overflow, Tone::Bad),
        }
    }
}

impl PrintSheet {
    /// A sheet of `paper` with the image box `image` holding `picture`, `readout` under the preview, no printable area
    /// and no marks.
    pub fn new(paper: egui::Vec2, image: egui::Rect, picture: SizedTexture, readout: Label) -> Self {
        Self::of(paper, SheetContent::Image { image, picture }, readout)
    }

    /// A sheet of `paper` holding `pages`, with `readout` under the preview.
    pub fn pages(paper: Vec2, pages: Vec<SheetPage>, readout: Label) -> Self {
        Self::of(paper, SheetContent::Pages(pages), readout)
    }

    /// A preview showing `message` instead of a sheet, with `readout` under it. `paper` keeps the preview the size the
    /// sheets around it take.
    pub fn message(paper: Vec2, message: Label, readout: Label) -> Self {
        Self::of(paper, SheetContent::Message(message), readout)
    }

    /// A sheet of `paper` showing `content`, with no printable area, no marks, borders, cuts or notes.
    fn of(paper: Vec2, content: SheetContent, readout: Label) -> Self {
        PrintSheet {
            paper,
            paper_color: None,
            printable: None,
            marks: PrintMarks::default(),
            readout,
            count: 1,
            outlines: Vec::new(),
            content,
            borders: Vec::new(),
            cuts: Vec::new(),
            notes: Vec::new(),
            overflow: Vec::new(),
            slugs: Vec::new(),
            hatch_unprintable: false,
            rows: Vec::new(),
            paper_rows: Vec::new(),
            dimension_unit: UnitKind::Points,
            announce: None,
            name: None,
        }
    }

    /// The colour of the paper.
    fn paper_fill(&self) -> Color32 {
        // Physical paper keeps its color in every theme, including behind and between the page pictures.
        // design: allow[raw-colour/const](the colour of printed paper, not of the interface)
        self.paper_color.unwrap_or(Color32::WHITE)
    }

    /// Whether the paper's size is known: two positive, finite sides of a proportion that can be drawn.
    fn knows_paper(&self) -> bool {
        let Vec2 { x, y } = self.paper;
        x > 0.0 && y > 0.0 && (x / y).is_finite() && (y / x).is_finite()
    }

    /// The printable area, when it is known.
    fn printable_area(&self) -> Option<Rect> {
        self.printable.filter(|area| !area.any_nan())
    }

    /// What the areas that do not fit miss; `None` while everything fits, and on a paper of unknown size, against which
    /// nothing can be judged.
    fn missed(&self) -> Option<Missed> {
        if !self.knows_paper() {
            return None;
        }
        let paper = Rect::from_min_size(Pos2::ZERO, self.paper).expand(PAPER_TOLERANCE);
        let mut areas = known(&self.overflow).filter(|area| area.is_positive()).peekable();
        areas.peek()?;
        Some(if areas.all(|area| paper.contains_rect(area)) { Missed::PrintableArea } else { Missed::Paper })
    }

    /// The image box of an `Image` sheet; none for pages or a message.
    pub(super) fn image_box(&self) -> Option<Rect> {
        match &self.content {
            SheetContent::Image { image, .. } => Some(*image),
            SheetContent::Pages(_) | SheetContent::Message(_) => None,
        }
    }

    /// The borders drawn around the pages.
    #[must_use]
    pub fn borders(mut self, borders: Vec<egui::Rect>) -> Self {
        self.borders = borders;
        self
    }

    /// The cut lines.
    #[must_use]
    pub fn cuts(mut self, cuts: Vec<[Pos2; 2]>) -> Self {
        self.cuts = cuts;
        self
    }

    /// Sets the physical paper color, behind the image or pages. The default is white in every theme.
    #[must_use]
    pub fn paper_color(mut self, color: Color32) -> Self {
        self.paper_color = Some(color);
        self
    }

    /// The notes under the readout.
    #[must_use]
    pub fn notes(mut self, notes: Vec<Label>) -> Self {
        self.notes = notes;
        self
    }

    /// The printable area of the paper.
    #[must_use]
    pub fn printable(mut self, area: egui::Rect) -> Self {
        self.printable = Some(area);
        self
    }

    /// The marks to draw.
    #[must_use]
    pub fn marks(mut self, marks: PrintMarks) -> Self {
        self.marks = marks;
        self
    }

    /// How many sheets the document prints on.
    #[must_use]
    pub fn count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// The outline of each sheet on the paper, in paper points.
    #[must_use]
    pub fn outlines(mut self, outlines: Vec<egui::Rect>) -> Self {
        self.outlines = outlines;
        self
    }

    /// The areas where the sheet's content does not fit, in paper points: filled in red with a cross hatch, cut at the
    /// paper's edges. While there is one the print dialog says so under the readout, and the accessible description of the
    /// preview says it too: "Does not fit the paper" when an area leaves the paper, "Outside the printable area" when every
    /// area lies on it. Nothing is said while the paper's size is unknown (a side that is zero, infinite or no number).
    #[must_use]
    pub fn overflow(mut self, areas: Vec<egui::Rect>) -> Self {
        self.overflow = areas;
        self
    }

    /// The slug areas, in paper points, outlined in dots as far as they lie on the paper.
    #[must_use]
    pub fn slugs(mut self, areas: Vec<egui::Rect>) -> Self {
        self.slugs = areas;
        self
    }

    /// Hatches the band between the paper's edges and the printable area. Off by default; nothing is hatched while the
    /// sheet has no printable area.
    #[must_use]
    pub fn hatch_unprintable(mut self, on: bool) -> Self {
        self.hatch_unprintable = on;
        self
    }

    /// The sheet's details, a label and a value each: the list [`PrintPreviewView::Text`] shows. The other views say
    /// them in the preview's accessible description.
    #[must_use]
    pub fn rows(mut self, rows: Vec<(Label, Label)>) -> Self {
        self.rows = rows;
        self
    }

    /// What there is to say of the paper beside its dimensions (the largest size a printer takes, a feed offset), a label
    /// and a value each: [`PrintPreviewView::Paper`] lists them under the drawing, as the Text view lists its rows. The
    /// other views leave them out.
    #[must_use]
    pub fn paper_rows(mut self, rows: Vec<(Label, Label)>) -> Self {
        self.paper_rows = rows;
        self
    }

    /// The unit of the dimensions [`PrintPreviewView::Paper`] draws; points by default, and for a unit that is no length.
    #[must_use]
    pub fn dimension_unit(mut self, unit: UnitKind) -> Self {
        self.dimension_unit = unit;
        self
    }

    /// The accessible name of the preview for this sheet, in every view ("Preview: sheet 2 of 5"), in place of the
    /// preview's label, which the print dialog sets to "Print preview image". It is used as given: what does not fit stays
    /// in the accessible description ([`overflow`](PrintSheet::overflow)).
    #[must_use]
    pub fn name(mut self, name: impl Into<Label>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Reads `text` out politely, for a change the user made away from the preview (the page no longer fits the paper, a
    /// new sheet shows). The print dialog says it once, when it differs from what the sheet of the pass before asked for,
    /// so a sheet that keeps it from pass to pass does not repeat it. A sheet without one allows the same text again.
    #[must_use]
    pub fn announce(mut self, text: impl Into<Label>) -> Self {
        self.announce = Some(text.into());
        self
    }
}

/// What the print dialog is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrintMode {
    /// Print the document.
    #[default]
    Print,
    /// Edit a print preset: a name field with its refusal in place of the printer and the job.
    PresetEditor,
    /// Edit the settings of the app's sections: the sections, and the header rows with [`PrintLayout::Sections`], with OK
    /// and Cancel. There is no printer, no preset row, no name field and no preview. OK is enabled while the dialog is
    /// [`ready`](PrintDialog::ready), which here says that the settings can be kept, and answers
    /// [`PrintFinish::Done`].
    Settings,
}

/// The id the preset row's Define… button files with `HostRequests::request_action`.
const DEFINE_PRESETS: &str = "presetsDefine";

impl PrintMode {
    /// How the dialog finishes with its OK button: the settings alone are kept, with nothing printed.
    fn accepts_as(self) -> PrintFinish {
        match self {
            PrintMode::Print | PrintMode::PresetEditor => PrintFinish::Print,
            PrintMode::Settings => PrintFinish::Done,
        }
    }
}

/// The print presets a [`PrintDialog`] lists in its preset row.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PrintPresets<'a> {
    /// The presets, as the preset picker's rows.
    pub rows: &'a [PresetRow<String>],
    /// The preset the settings started from or were last filled from.
    pub held: Option<String>,
    /// The names of the built-in presets, which a typed name may not take.
    pub built_in: &'a [String],
    /// The built-in names a typed name may take all the same.
    overridable: &'a [String],
    /// Whether the row has a Define… button.
    define: bool,
}

impl<'a> PrintPresets<'a> {
    /// The presets `rows`, the `held` one and the `built_in` names.
    pub fn new(rows: &'a [PresetRow<String>], held: Option<String>, built_in: &'a [String]) -> Self {
        PrintPresets { rows, held, built_in, overridable: &[], define: false }
    }

    /// The built-in names a typed name may take all the same, for a preset of the user's that stands in for a built-in
    /// one. The row lets such a name through, in any case, where the dialog's name check says it is taken, and the Create or
    /// Rename event carries it; the host decides what it replaces. A name refused for another reason stays refused. None by
    /// default.
    #[must_use]
    pub fn overridable(mut self, names: &'a [String]) -> Self {
        self.overridable = names;
        self
    }

    /// Shows a Define… button after the row, for the host's list of all its presets. A press is filed as
    /// `HostRequests::request_action("presetsDefine")`. Off by default.
    #[must_use]
    pub fn define(mut self, on: bool) -> Self {
        self.define = on;
        self
    }

    /// Whether `name` is a built-in name a preset of the user's may take.
    fn may_take(&self, name: &str) -> bool {
        self.overridable.iter().any(|taken| taken.to_lowercase() == name.trim().to_lowercase())
    }
}

/// One titled section of the app's rows (Color Management, Position and Size, Printing Marks,
/// Functions, Save as PDF).
#[non_exhaustive]
pub struct PrintSection {
    /// The section's title.
    pub title: Label,
    /// Its rows.
    pub params: Vec<Param>,
    /// Whether the section can fold, and whether it starts open; `None` is a fixed section.
    folded: Option<bool>,
    /// The title-row buttons: the id a press files, the label and whether the button is enabled.
    buttons: Vec<(String, Label, bool)>,
    /// The rows stand without the section's heading in a document dialog (`PrintLayout::Document`).
    untitled: bool,
    /// The rows stand in Printer Setup (`PrintLayout::Panes`).
    in_setup: bool,
}

impl PrintSection {
    /// The section titled `title` with its `params` rows.
    pub fn new(title: impl Into<Label>, params: Vec<Param>) -> Self {
        Self { title: title.into(), params, folded: None, buttons: Vec::new(), untitled: false, in_setup: false }
    }

    /// Collapses the section when `open` is false, through `Section::initially_open`.
    #[must_use]
    pub fn folded(mut self, open: bool) -> Self {
        self.folded = Some(open);
        self
    }

    /// In a document dialog (`PrintLayout::Document`) the section's rows follow the ones above with no heading of their
    /// own, as production's Paper rows follow Two-sided.
    #[must_use]
    pub fn untitled(mut self) -> Self {
        self.untitled = true;
        self
    }

    /// With `PrintLayout::Panes` the section's rows stand in Printer Setup, under the Printer row, with no heading of
    /// their own; the other layouts show the section as usual.
    #[must_use]
    pub fn in_printer_setup(mut self) -> Self {
        self.in_setup = true;
        self
    }

    /// A title-row button; a press is filed as `HostRequests::request_action(id)`.
    #[must_use]
    pub fn button(mut self, id: impl Into<String>, label: impl Into<Label>, enabled: bool) -> Self {
        self.buttons.push((id.into(), label.into(), enabled));
        self
    }

    /// Shows the section with its rows over `values`, as `marks` says. Its rows' requests and a title button's press go into
    /// `requests`.
    fn show(&self, ui: &mut Ui, at: usize, inline: bool, marks: RowMarks<'_>, values: &mut DialogFields, requests: &mut HostRequests) {
        // Declared before `section`, whose controls closure borrows it.
        let mut pressed = None;
        // A document dialog's rows: the captions at the row start, the heading a small caption over them.
        let rows = |ui: &mut Ui, values: &mut DialogFields, requests: &mut HostRequests| {
            let rows = marks.on(ParamRows::new(self.title.clone(), &self.params, Bind::bound(&mut *values))).heading(self.title.clone());
            let mut rows = if inline { rows.labels(LabelScheme::Inline) } else { rows }.show(ui);
            requests.absorb(&mut rows);
        };
        if inline && self.untitled && self.buttons.is_empty() {
            rows(ui, values, requests);
            return;
        }
        let mut section = match self.folded {
            Some(open) => Section::new(self.title.clone()).initially_open(open),
            None => Section::fixed(self.title.clone()),
        };
        if !self.buttons.is_empty() {
            let buttons = &self.buttons;
            let pressed = &mut pressed;
            section = section.controls(move |ui, _| {
                for (id, label, enabled) in buttons {
                    let button = Button::new(label.clone()).enabled(*enabled).id_salt(id.as_str()).show(ui);
                    if clicked(&button) {
                        *pressed = Some(id.clone());
                    }
                }
            });
        }
        if inline {
            section = section.strength(HeaderStrength::Overline);
        }
        section.id_salt(("section", at)).show(ui, |ui, _| rows(ui, values, requests));
        if let Some(id) = pressed {
            requests.request_action(id);
        }
    }
}

/// What the host says of the app's rows in this pass.
#[derive(Clone, Copy, Default)]
struct RowMarks<'r> {
    /// The key of the row to focus.
    focus: Option<&'r str>,
    /// The rows whose values the host refuses, by key, with the reasons.
    refusals: &'r [(String, Label)],
}

impl<'r> RowMarks<'r> {
    fn on<'a>(self, rows: ParamRows<'a>) -> ParamRows<'a>
    where
        'r: 'a,
    {
        let rows = rows.field_refusals(self.refusals);
        match self.focus {
            Some(key) => rows.focus_row(key),
            None => rows,
        }
    }
}

/// The app's sections with what the host says of their rows.
#[derive(Clone, Copy)]
struct MarkedSections<'r> {
    sections: &'r [PrintSection],
    marks: RowMarks<'r>,
}

/// How a print dialog finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrintFinish {
    /// Print the document.
    Print,
    /// Close, keeping the settings: Done, or OK in [`PrintMode::Settings`].
    Done,
}

/// The margin round the paper in the preview's well, as a share of the well's width (production's is about 4%).
const PAPER_INSET: f32 = 0.04;

/// Where the paper stands in the preview's room: the paper's top-left corner and the screen points per paper point.
#[derive(Clone, Copy)]
struct Placement {
    origin: Pos2,
    scale: f32,
}

impl Placement {
    /// The screen rect of `paper`, a rect in paper points.
    fn rect(self, paper: Rect) -> Rect {
        Rect::from_min_size(self.point(paper.min), paper.size() * self.scale)
    }

    /// The screen rect of `area`, which may be infinite: each corner of such an area is placed by itself, as an infinite
    /// size has no corner to add to.
    fn area(self, area: Rect) -> Rect {
        if area.is_finite() { self.rect(area) } else { Rect::from_min_max(self.point(area.min), self.point(area.max)) }
    }

    /// The screen point of `at`, a point in paper points.
    fn point(self, at: Pos2) -> Pos2 {
        self.origin + at.to_vec2() * self.scale
    }
}

/// The style of the preview: the room it asks for, the stand-in of a page with no picture and the text it shows.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PrintPreviewStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The fill of a page with no picture.
    stand_in: StyleColor,
    /// A stand-in's number and the message shown instead of a sheet.
    ink: StyleColor,
    /// The hatch of the band outside the printable area.
    unprintable: StyleColor,
    /// The areas that do not fit.
    overflow: OverflowLook,
    /// The dotted outline of a slug area.
    slug: RuleLook,
    /// Between the lines of a hatch.
    hatch: f32,
    /// Between the texts of the Text and Paper views, and between a dimension, its line and what it measures.
    gap: f32,
}

/// What a grayscale job's pictures are multiplied by: the light grey of production's preview. The vertex colour only
/// scales the picture's channels; the picture itself is rendered grey by the app.
const GRAYSCALE_TINT: Color32 = Color32::from_gray(235);

/// The textured quad of a page: `corners` (screen points) are the picture's top-left, top-right, bottom-right and
/// bottom-left, paired in that order with `uv`'s corners, so a turned placement turns the picture with it.
fn page_quad(texture: TextureId, corners: [Pos2; 4], uv: Rect, tint: Color32) -> Mesh {
    let mut mesh = Mesh::with_texture(texture);
    let uvs = [uv.left_top(), uv.right_top(), uv.right_bottom(), uv.left_bottom()];
    for (pos, uv) in corners.into_iter().zip(uvs) {
        // White leaves the picture's own colours: the vertex colour multiplies the texture.
        mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: tint });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

/// Paints `run` centred on `centre`.
fn centred_text(painter: &ContentPainterCx<'_>, run: &TextRun<'_>, centre: Pos2, width: f32) {
    painter.with_draw(|draw| {
        let layout = draw.layout(run, width);
        draw.galley(centre - layout.size() / 2.0, &layout);
    });
}

/// Paints `page` at `place`: its picture as a textured quad, or a stand-in with its number centred.
fn paint_page(painter: &ContentPainterCx<'_>, style: &PrintPreviewStyle, place: Placement, page: &SheetPage, tint: Color32) {
    let corners = page.corners.map(|corner| place.point(corner));
    match page.picture {
        Some(texture) => painter.data_shapes([Shape::mesh(page_quad(texture, corners, page.uv, tint))]),
        None => {
            painter.data_shapes([Shape::mesh(fill_polygon(&corners, style.stand_in.egui(), 0.0))]);
            let centre = Pos2::ZERO + corners.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0;
            let run = TextRun::new(page.number.as_str()).role(TypeRole::Caption).color(style.ink);
            centred_text(painter, &run, centre, f32::INFINITY);
        }
    }
}

/// The paper, its printable area, the picture in its box and the marks. The value is where the image box's top-left
/// corner stands on the paper, in paper points; a drag of the image box reports the positions it moves the box to as
/// one gesture, and a host check can refuse a position.
///
/// The print dialog shows it over its sheet; a dialog of the app's own shows a [`PrintSheet`] with it. It draws the sheet
/// alone: the readout, the notes, the step through several sheets and the text for content that does not fit are the
/// dialog's.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct PrintPreview<'a> {
    #[common]
    common: Common,
    sheet: &'a PrintSheet,
    /// The image box's top-left corner on the paper, in paper points.
    position: Bind<'a, Pos2>,
    /// The preview of a job that prints in grayscale (`on`): the pictures stand tinted grey, as production's do.
    #[prop]
    grayscale: bool,
    /// The preview is a dialog column wide (`size.dialog.wrap`, `PrintLayout::Panes`) instead of the theme's plot
    /// width, so the paper stands about as tall as the settings beside it.
    #[prop]
    wide: bool,
    /// The view to show. A click on the drawing then reports the view after it in the output.
    #[prop]
    view: Option<PrintPreviewView>,
    /// The view a click asked for this pass.
    stepped: Option<PrintPreviewView>,
    /// The texts of the Text or Paper view as painted this pass.
    details: Vec<Detail>,
}

impl<'a> PrintPreview<'a> {
    /// The preview of `sheet`, named `label`, with the top-left corner of its image box at `position`: the box's own corner
    /// for a sheet with one, and any point for pages or a message, which have nothing to drag.
    pub fn new(label: impl Into<Label>, sheet: &'a PrintSheet, position: Bind<'a, Pos2>) -> Self {
        PrintPreview { common: Common::new(), sheet, position, grayscale: false, wide: false, view: None, stepped: None, details: Vec::new() }
            .label(label)
    }

    /// The view shown.
    fn shown_view(&self) -> PrintPreviewView {
        self.view.unwrap_or_default()
    }

    /// The colour the pictures are multiplied by.
    fn tint(&self) -> Color32 {
        // design: allow[raw-colour/const](a white tint leaves the page picture's own colours unchanged)
        if self.grayscale { GRAYSCALE_TINT } else { Color32::WHITE }
    }

    /// Where the paper stands in the preview `rect`.
    fn place(&self, rect: Rect) -> Option<Placement> {
        self.place_in(inset(rect))
    }

    /// Where the paper stands, as large as `room` allows and centred in it.
    fn place_in(&self, room: Rect) -> Option<Placement> {
        if !self.sheet.knows_paper() {
            return None;
        }
        let paper = self.sheet.paper;
        let scale = (room.width() / paper.x).min(room.height() / paper.y);
        if !(scale.is_finite() && scale > 0.0) {
            return None;
        }
        Some(Placement { origin: room.center() - paper * scale / 2.0, scale })
    }

    /// `image`, the sheet's image box, with its top-left corner where the value puts it: during a drag, ahead of the sheet.
    fn placed(image: Rect, cx: &Cx<'_, Self>) -> Rect {
        Rect::from_min_size(cx.value().copied().unwrap_or(image.min), image.size())
    }

    /// Paints the hatched band outside the printable area, the slug areas and the areas that do not fit, over the
    /// pictures. `paper` is the paper on screen.
    fn paint_areas(&self, painter: &ContentPainterCx<'_>, style: &PrintPreviewStyle, place: Placement, paper: Rect) {
        let sheet = self.sheet;
        if let Some(printable) = sheet.printable_area().filter(|_| sheet.hatch_unprintable) {
            views::paint_unprintable(painter, paper, place.area(printable), style.hatch, style.unprintable);
        }
        for slug in known(&sheet.slugs) {
            views::paint_dotted(painter, place.area(slug), paper, &style.slug);
        }
        for area in known(&sheet.overflow) {
            views::paint_overflow(painter, place.area(area), paper, style.hatch, style.overflow);
        }
    }

    /// What the preview says beyond its name: that the content does not fit, and the sheet's details unless the Text view
    /// lists them.
    fn description(&self, words: &PrintDialogWords, env: &EnvView<'_>) -> Option<String> {
        let mut said: Vec<String> = Vec::new();
        if let Some(missed) = self.sheet.missed() {
            said.push(missed.said(words).0.as_str().to_owned());
        }
        if self.shown_view() != PrintPreviewView::Text {
            said.extend(texts(&self.sheet.rows, env).iter().map(|(label, value)| views::spoken(label, value)));
        }
        (!said.is_empty()).then(|| said.join(". "))
    }

    /// The height of the preview `width` wide, whose drawing is `drawing` tall: the Text view shows its rows in the
    /// drawing's place, the Paper view under it.
    fn height_with_rows(&self, cx: &MeasureCx<'_, Self>, width: f32, drawing: f32) -> f32 {
        let margin = width * PAPER_INSET;
        let height = |rows: &[(Label, Label)]| {
            let rows = texts(rows, &cx.env);
            DetailRows::new(&rows, width - 2.0 * margin, cx.style.gap, |run, width| cx.layout_at(run, width).size()).height()
        };
        match self.shown_view() {
            PrintPreviewView::Standard => drawing,
            PrintPreviewView::Text => drawing.max(height(&self.sheet.rows) + 2.0 * margin),
            PrintPreviewView::Paper if self.sheet.paper_rows.is_empty() => drawing,
            PrintPreviewView::Paper => drawing + height(&self.sheet.paper_rows) + margin,
        }
    }

    /// Paints `text` centred in `rect` and keeps it as one of the view's details.
    fn paint_note(&mut self, painter: &ContentPainterCx<'_>, cx: &Cx<'_, Self>, rect: Rect, text: &Label) {
        let run = TextRun::new(text.as_str()).wrap(Wrap::Wrap).color(cx.style.ink);
        centred_text(painter, &run, rect.center(), inset(rect).width());
        self.details.push(Detail { text: text.as_str().to_owned(), rect });
    }

    /// Paints the Text view: the sheet's details as two columns.
    fn paint_rows(&mut self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painter = ui.content_painter(cx);
        painter.surface(cx.rect, SurfaceKind::Well, Corners::None);
        let rows = texts(&self.sheet.rows, &cx.env);
        if rows.is_empty() {
            self.paint_note(&painter, cx, cx.rect, &cx.words::<PrintDialogWords>().no_details);
            return;
        }
        let room = inset(cx.rect);
        let columns = painter.with_draw(|draw| DetailRows::new(&rows, room.width(), cx.style.gap, |run, width| draw.layout(run, width).size()));
        self.details = columns.paint(&painter, &rows, room, cx.style.ink, cx.flow.is_rtl());
    }

    /// Paints the Paper view: the dimensions, and under them what else there is to say of the paper.
    fn paint_paper(&mut self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painter = ui.content_painter(cx);
        painter.surface(cx.rect, SurfaceKind::Well, Corners::None);
        let rows = texts(&self.sheet.paper_rows, &cx.env);
        let room = inset(cx.rect);
        let mut drawing = cx.rect;
        let listed = (!rows.is_empty()).then(|| {
            let columns = painter.with_draw(|draw| DetailRows::new(&rows, room.width(), cx.style.gap, |run, width| draw.layout(run, width).size()));
            let top = room.max.y - columns.height();
            drawing.max.y = top;
            columns.paint(&painter, &rows, Rect::from_min_max(pos2(room.min.x, top), room.max), cx.style.ink, cx.flow.is_rtl())
        });
        self.paint_dimensions(ui, cx, drawing);
        self.details.extend(listed.into_iter().flatten());
    }

    /// Paints in `rect` the paper with its width above it and its height at its left, the outlines of what prints on it,
    /// and the four margins outside the printable area, each number just inside the edge it measures to.
    fn paint_dimensions(&mut self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, rect: Rect) {
        let sheet = self.sheet;
        let (words, units, style) = (cx.words::<PrintDialogWords>(), cx.env.units(), cx.style);
        let painter = ui.content_painter(cx);
        if !sheet.knows_paper() {
            self.paint_note(&painter, cx, rect, &words.paper_unknown);
            return;
        }
        let show = |points: f32| views::length(&units, sheet.dimension_unit, points);
        let size = |text: &str| painter.with_draw(|draw| draw.layout(&views::number(text), f32::INFINITY).size());
        let (width, height) = (show(sheet.paper.x), show(sheet.paper.y));
        let (width_size, height_size) = (size(&width), size(&height));
        let mut room = inset(rect);
        room.min += vec2(height_size.x + style.gap * 2.0, width_size.y + style.gap * 2.0);
        // A preview too small for the drawing still reads its dimensions out.
        let Some(place) = self.place_in(room) else {
            let sides = [(&words.paper_width, &width), (&words.paper_height, &height)];
            self.details = sides.map(|(name, value)| Detail { text: views::spoken(name.as_str(), value), rect }).into();
            return;
        };
        let paper = place.rect(Rect::from_min_size(Pos2::ZERO, sheet.paper));
        let fill = sheet.paper_fill();
        painter.data_shapes([Shape::rect_filled(paper, 0.0, fill)]);
        let on_paper = ui.with_style(cx.resolved.variant, |style| style.ink_on(DataColor::new(fill)));
        self.paint_areas_of_paper(&painter, cx, place, paper, on_paper);

        let mut details = Vec::new();
        let mut dimension = |name: &Label, value: &str, (from, to): (Pos2, Pos2), centre: Pos2, ink: StyleColor| {
            painter.with_draw(|draw| views::dimension_line(draw, from, to, style.gap, ink));
            centred_text(&painter, &views::number(value).color(ink), centre, f32::INFINITY);
            details.push(Detail { text: views::spoken(name.as_str(), value), rect: Rect::from_center_size(centre, size(value)) });
        };
        let above = paper.min.y - style.gap;
        let beside = paper.min.x - style.gap;
        let centre = pos2(paper.center().x, above - style.gap - width_size.y / 2.0);
        dimension(&words.paper_width, &width, (pos2(paper.min.x, above), pos2(paper.max.x, above)), centre, style.ink);
        let centre = pos2(beside - style.gap - height_size.x / 2.0, paper.center().y);
        dimension(&words.paper_height, &height, (pos2(beside, paper.min.y), pos2(beside, paper.max.y)), centre, style.ink);
        if let Some(area) = sheet.printable_area() {
            let seen = place.area(area).intersect(paper);
            let middle = seen.center();
            let sides = [
                (&words.margin_left, area.min.x, pos2(paper.min.x, middle.y), seen.left_center(), Vec2::X),
                (&words.margin_right, sheet.paper.x - area.max.x, pos2(paper.max.x, middle.y), seen.right_center(), -Vec2::X),
                (&words.margin_top, area.min.y, pos2(middle.x, paper.min.y), seen.center_top(), Vec2::Y),
                (&words.margin_bottom, sheet.paper.y - area.max.y, pos2(middle.x, paper.max.y), seen.center_bottom(), -Vec2::Y),
            ];
            for (name, margin, from, to, inward) in sides.into_iter().filter(|_| seen.is_positive()) {
                // An area that reaches past the paper leaves no margin there.
                let value = show(margin.max(0.0));
                let centre = to + inward * (size(&value) / 2.0 + Vec2::splat(style.gap));
                dimension(name, &value, (from, to), centre, on_paper);
            }
        }
        self.details = details;
    }

    /// Paints the areas of the Paper view: the outline of what prints, the printable area and the paper's edge.
    fn paint_areas_of_paper(&self, painter: &ContentPainterCx<'_>, cx: &Cx<'_, Self>, place: Placement, paper: Rect, ink: StyleColor) {
        let (sheet, style) = (self.sheet, cx.style);
        let outlines: Vec<[Pos2; 4]> = match &sheet.content {
            SheetContent::Image { image, .. } => {
                let image = Self::placed(*image, cx);
                vec![[image.left_top(), image.right_top(), image.right_bottom(), image.left_bottom()]]
            }
            SheetContent::Pages(pages) => pages.iter().map(|page| page.corners).collect(),
            SheetContent::Message(_) => Vec::new(),
        };
        painter.clipped(paper, |painter| {
            painter.with_draw(|draw| {
                for corners in outlines {
                    let [first, ..] = corners;
                    let path = corners.into_iter().chain([first]).map(|corner| place.point(corner)).collect();
                    draw.stroke_path(path, StrokeWidth::Thin, ink);
                }
            });
        });
        if let Some(printable) = sheet.printable_area() {
            if sheet.hatch_unprintable {
                views::paint_unprintable(painter, paper, place.area(printable), style.hatch, style.unprintable);
            }
            let seen = place.area(printable).intersect(paper);
            if seen.is_positive() {
                outline(painter, RuleKind::Grid, seen);
            }
        }
        outline(painter, RuleKind::Edge, paper);
    }
}

/// `rows` in the scope's language.
fn texts(rows: &[(Label, Label)], env: &EnvView<'_>) -> Vec<(String, String)> {
    let text = |label: &Label| env.resolve(label).as_str().to_owned();
    rows.iter().map(|(label, value)| (text(label), text(value))).collect()
}

/// The room inside the preview `rect`: the paper stands inset in its well, as production's does, with a margin of the
/// well's own colour round it.
fn inset(rect: Rect) -> Rect {
    rect.shrink(rect.width() * PAPER_INSET)
}

/// Paints the four edges of `rect` as rules of `kind`.
fn outline(painter: &ContentPainterCx<'_>, kind: RuleKind, rect: Rect) {
    let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
    painter.with_draw(|draw| {
        for (from, to) in corners.into_iter().zip(corners.into_iter().skip(1)) {
            draw.rule(kind, from, to);
        }
    });
}

/// Whether `phase` is a click of the primary button.
fn primary_click(phase: &PressPhase) -> bool {
    matches!(phase, PressPhase::Release { start, click: true, .. } if start.button == PointerButton::Primary)
}

impl Component for PrintPreview<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    /// One image box: its position has no mixed state.
    const SINGLE_VALUE: bool = true;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = PrintPreviewStyle;
    type Output = PrintPreviewOutput;

    fn style(cx: &StyleCx<'_>, _: PrintPreviewStyleKey) -> PrintPreviewStyle {
        let tokens = cx.tokens;
        let bad = tokens.color.status.bad.solid;
        PrintPreviewStyle {
            metrics: Metrics::new(),
            stand_in: cx.color(tokens.color.surface.sunken),
            ink: cx.color(tokens.color.text.muted),
            unprintable: cx.color(tokens.color.overlay.grid),
            overflow: OverflowLook { fill: cx.color(bad.with_alpha(OVERFLOW_FILL_ALPHA)), line: cx.color(bad) },
            slug: cx.rule(RuleKind::Edge),
            hatch: tokens.space.gap.item,
            gap: tokens.space.gap.tight,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let plot = cx.tokens.size.plot.width;
        let paper = self.sheet.paper;
        let aspect = if self.sheet.knows_paper() { paper.y / paper.x } else { 1.0 };
        let width =
            if self.wide { cx.tokens.size.dialog.wrap.min(cx.room.unwrap_or(f32::INFINITY)).max(plot) } else { cx.room.unwrap_or(plot).min(plot) }
                .max(1.0);
        // A message takes the lines it wraps to at this width, so a larger text size grows the part instead of
        // overflowing it.
        let message = match &self.sheet.content {
            SheetContent::Message(message) => cx.layout_at(&TextRun::new(cx.env.resolve(message).as_str()).wrap(Wrap::Wrap), width).size().y,
            _ => 0.0,
        };
        let inner = width * (1.0 - 2.0 * PAPER_INSET);
        let height = (inner * aspect + width * 2.0 * PAPER_INSET).max(message);
        let shows_sheet = !matches!(self.sheet.content, SheetContent::Message(_));
        Vec2::new(width, if shows_sheet { self.height_with_rows(cx, width, height) } else { height })
    }

    fn bind(&mut self) -> Option<BindMut<'_, Pos2>> {
        Some(self.position.reborrow())
    }

    /// The image box stays where the sheet puts it while it is dragged: the picture follows the pointer, the part does
    /// not, so the press keeps its hit. Only an `Image` sheet has the part: pages and a message are not dragged. With a
    /// view to step the whole preview takes a click, the image box above it included.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let mut sense = Sense::DRAG;
        if self.view.is_some() {
            cx.part(DRAWING, rect).sense(Sense::CLICK).pointer_only("the view buttons choose the view");
            sense |= Sense::CLICK;
        }
        if self.shown_view() != PrintPreviewView::Standard {
            return;
        }
        let Some(image) = self.sheet.image_box() else { return };
        let Some(place) = self.place(rect) else { return };
        let part = cx.part(IMAGE, place.rect(image)).sense(sense).pointer_only("the Position and Size rows place the image");
        let part = if self.view.is_some() { part.stacking(1) } else { part };
        part.cursor(CursorIcon::Move);
    }

    /// Every phase of a press carries the press point and the gesture keeps the position it began from, so the drag
    /// reads both, keeping nothing across passes. Only a running drag takes the release: a part that senses no click
    /// reports `click: false` within the slop too.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(view) = self.view {
            let click = [DRAWING, IMAGE].into_iter().any(|part| cx.part_if_declared(part).is_some_and(|result| primary_click(&result.press.phase)));
            self.stepped = click.then(|| view.next());
        }
        let Some(place) = self.place(cx.rect) else { return };
        let Some(result) = cx.part_if_declared(IMAGE) else { return };
        let phase = result.press.phase;
        let moved = |cx: &Cx<'_, Self>, start: craft_behavior::PressStart, pos: Pos2| match cx.gesture_before()? {
            Mixed::Same(from) => Some(from + (pos - start.origin) / place.scale),
            Mixed::Mixed => None,
        };
        match phase {
            PressPhase::DragStart { start, pos, .. } if start.button == PointerButton::Primary => {
                cx.begin();
                if let Some(at) = moved(cx, start, pos) {
                    cx.propose(at);
                }
            }
            PressPhase::Drag { start, pos, .. } | PressPhase::Release { start, pos, .. } if start.button == PointerButton::Primary => {
                if let Some(at) = moved(cx, start, pos) {
                    cx.propose(at);
                    if matches!(phase, PressPhase::Release { .. }) {
                        cx.commit();
                    }
                }
            }
            _ => {}
        }
    }

    /// The image box is a button; a message standing in for the sheet is a text node with the message, and so is each
    /// text of the Text and Paper views.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<PrintDialogWords>();
        if let Some(name) = &self.sheet.name {
            access.name(Name::Text(cx.env.resolve(name).as_str().to_owned()));
        }
        if let Some(text) = self.description(&words, &cx.env) {
            access.description(text);
        }
        if let SheetContent::Message(message) = &self.sheet.content {
            let node = access.node(MESSAGE, Role::LABEL);
            node.name = Name::Text(cx.env.resolve(message).as_str().to_owned());
            node.bounds(cx.rect);
            return;
        }
        for (at, detail) in self.details.iter().enumerate() {
            let node = access.node(DETAIL.at(at as u64), Role::LABEL);
            node.name = Name::Text(detail.text.clone());
            node.bounds(detail.rect);
        }
        if self.shown_view() != PrintPreviewView::Standard || self.sheet.image_box().is_none() {
            return;
        }
        let node = access.node(IMAGE, Role::BUTTON);
        node.name = Name::Text(words.image_box.as_str().to_owned());
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let sheet = self.sheet;
        let style = &cx.style;
        // A message stands in for the whole sheet: no paper, the text centred in the room the sheets take.
        if let SheetContent::Message(message) = &sheet.content {
            let painter = ui.content_painter(cx);
            painter.surface(cx.rect, SurfaceKind::Well, Corners::None);
            let shown = cx.env.resolve(message);
            let run = TextRun::new(shown.as_str()).wrap(Wrap::Wrap).color(style.ink);
            centred_text(&painter, &run, cx.rect.center(), cx.rect.width());
            return;
        }
        match self.shown_view() {
            PrintPreviewView::Standard => {}
            PrintPreviewView::Text => return self.paint_rows(ui, cx),
            PrintPreviewView::Paper => return self.paint_paper(ui, cx),
        }
        let Some(place) = self.place(cx.rect) else { return };
        let tint = self.tint();
        let paper = place.rect(Rect::from_min_size(Pos2::ZERO, sheet.paper));
        {
            let painter = ui.content_painter(cx);
            painter.surface(cx.rect, SurfaceKind::Well, Corners::None);
            painter.data_shapes([Shape::rect_filled(paper, 0.0, sheet.paper_fill())]);
        }
        // The box the marks stand around: the image box, or the pages' extent.
        let marked = match &sheet.content {
            SheetContent::Image { image, picture } => {
                let image = place.rect(Self::placed(*image, cx));
                let visible = image.intersect(paper);
                if image.width() > 0.0 && image.height() > 0.0 && visible.width() > 0.0 && visible.height() > 0.0 {
                    let uv = Rect::from_min_max(
                        pos2((visible.min.x - image.min.x) / image.width(), (visible.min.y - image.min.y) / image.height()),
                        pos2((visible.max.x - image.min.x) / image.width(), (visible.max.y - image.min.y) / image.height()),
                    );
                    ui.content_painter(cx).data_shapes([Shape::mesh(page_quad(
                        picture.id,
                        [visible.left_top(), visible.right_top(), visible.right_bottom(), visible.left_bottom()],
                        uv,
                        tint,
                    ))]);
                }
                Some(image)
            }
            SheetContent::Pages(pages) => {
                // A page placed past the paper's edge prints cut there, so the preview cuts it too.
                ui.clipped(paper, |ui| {
                    let painter = ui.content_painter(cx);
                    for page in pages {
                        paint_page(&painter, style, place, page, tint);
                    }
                });
                let corners = pages.iter().flat_map(|page| page.corners.map(|corner| place.point(corner)));
                Some(Rect::from_points(&corners.collect::<Vec<_>>()).intersect(paper)).filter(|extent| extent.is_positive())
            }
            SheetContent::Message(_) => None,
        };
        let painter = ui.content_painter(cx);
        self.paint_areas(&painter, style, place, paper);
        let rule = |kind: RuleKind, from: Pos2, to: Pos2| painter.with_draw(|draw| draw.rule(kind, from, to));
        let outline = |kind: RuleKind, rect: Rect| outline(&painter, kind, rect);
        // An infinite area has only the edges it ends at.
        let outline_area = |kind: RuleKind, area: Rect| match place.area(area) {
            area if area.is_finite() => outline(kind, area),
            area => views::edges_within(area, cx.rect).into_iter().for_each(|[from, to]| rule(kind, from, to)),
        };
        for border in known(&sheet.borders) {
            outline_area(RuleKind::Edge, border);
        }
        for [from, to] in &sheet.cuts {
            rule(RuleKind::Grid, place.point(*from), place.point(*to));
        }
        if let Some(area) = sheet.printable_area() {
            outline_area(RuleKind::Grid, area);
        }
        for sheet_outline in known(&sheet.outlines) {
            outline_area(RuleKind::Grid, sheet_outline);
        }
        outline(RuleKind::Edge, paper);
        let Some(image) = marked else { return };
        if sheet.image_box().is_some() {
            outline(RuleKind::DropMark, image);
        }

        let marks = sheet.marks;
        let sides = [
            (image.center_top(), vec2(0.0, -1.0)),
            (image.center_bottom(), vec2(0.0, 1.0)),
            (image.left_center(), vec2(-1.0, 0.0)),
            (image.right_center(), vec2(1.0, 0.0)),
        ];
        if marks.corner_crop {
            let corners =
                [(image.left_top(), -1.0, -1.0), (image.right_top(), 1.0, -1.0), (image.left_bottom(), -1.0, 1.0), (image.right_bottom(), 1.0, 1.0)];
            for (corner, sx, sy) in corners {
                rule(RuleKind::Edge, corner + vec2(sx * MARK_GAP, 0.0), corner + vec2(sx * (MARK_GAP + MARK_LEN), 0.0));
                rule(RuleKind::Edge, corner + vec2(0.0, sy * MARK_GAP), corner + vec2(0.0, sy * (MARK_GAP + MARK_LEN)));
            }
        }
        if marks.center_crop {
            for (middle, out) in sides {
                rule(RuleKind::Edge, middle + out * MARK_GAP, middle + out * (MARK_GAP + MARK_LEN));
            }
        }
        if marks.registration {
            let half = MARK_LEN / 2.0;
            for (middle, out) in sides {
                let at = middle + out * (MARK_GAP * 2.0 + MARK_LEN * 1.5);
                rule(RuleKind::Edge, at - vec2(half, 0.0), at + vec2(half, 0.0));
                rule(RuleKind::Edge, at - vec2(0.0, half), at + vec2(0.0, half));
            }
        }
        // The description and the labels are text of the printed page; the preview shows where each stands.
        if marks.description {
            let from = paper.left_bottom() + vec2(MARK_GAP, -MARK_GAP);
            // design: allow[literal-size/vec2](printer's marks are page geometry in points, not UI sizes)
            rule(RuleKind::Edge, from, from + vec2(MARK_LEN * 3.0, 0.0));
        }
        if marks.labels {
            let from = paper.left_top() + vec2(MARK_GAP, MARK_GAP);
            // design: allow[literal-size/vec2](printer's marks are page geometry in points, not UI sizes)
            rule(RuleKind::Edge, from, from + vec2(MARK_LEN * 3.0, 0.0));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PrintPreviewOutput {
        let scale = cx.env.scale().0;
        let paper_px = match &self.sheet.content {
            SheetContent::Message(_) => None,
            // The other views draw no picture, so there is no size to render one at.
            _ if self.shown_view() != PrintPreviewView::Standard => None,
            _ => self.place(cx.rect).map(|place| {
                let size = place.rect(Rect::from_min_size(Pos2::ZERO, self.sheet.paper)).size();
                // A float to integer cast saturates and maps NaN to zero, so an odd size cannot wrap.
                [(size.x * scale).round() as u32, (size.y * scale).round() as u32]
            }),
        };
        PrintPreviewOutput { edit: cx.edit_response(), paper_px, view: self.stepped }
    }
}

/// What the preview reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PrintPreviewOutput {
    /// The image box drag: `Begin` at the first move past the click slop, `Update` with the image box's position on the
    /// paper in paper points, `Commit` at the release.
    pub edit: EditResponse<Pos2>,
    /// The page box as drawn this pass, in physical pixels (its rect times `pixels_per_point`, rounded, saturating).
    /// `None` before the preview is drawn, while the paper has no area, for a message in place of a sheet and in the
    /// Text and Paper views, which draw no picture.
    pub paper_px: Option<[u32; 2]>,
    /// The view a click on the drawing asked for this pass: the one after the view shown.
    pub view: Option<PrintPreviewView>,
}

impl Outcome for PrintPreviewOutput {
    type Value = Pos2;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// What the dialog keeps between passes for the values the host does not bind.
#[derive(Clone, Debug, Default)]
struct Own {
    section: String,
    sheet: usize,
    name: String,
    picker: PresetState<String>,
    /// What the sheet of the pass before asked to read out.
    announced: Option<String>,
}

/// What the preview reports in one run of the dialog's body.
#[derive(Debug)]
struct Drawn {
    moved: EditEvents<Pos2>,
    stepped: Option<usize>,
    paper_px: Option<[u32; 2]>,
}

impl Drawn {
    fn new() -> Self {
        Drawn { moved: EditEvents::new(), stepped: None, paper_px: None }
    }
}

/// The view of the preview, when the host bound one, and the view picked in this run of the dialog's body.
struct ViewChoice<'b> {
    bind: Option<Bind<'b, PrintPreviewView>>,
    picked: Option<PrintPreviewView>,
}

impl ViewChoice<'_> {
    /// Whether the host bound the view.
    fn is_bound(&self) -> bool {
        self.bind.is_some()
    }

    /// The view shown; `None` when the host bound none.
    fn current(&mut self) -> Option<PrintPreviewView> {
        self.bind.as_mut().map(|bind| read(bind).unwrap_or_default())
    }

    /// Shows `view` from here on and reports it.
    fn pick(&mut self, view: PrintPreviewView) {
        if let Some(bind) = self.bind.as_mut() {
            write(bind, view);
            self.picked = Some(view);
        }
    }

    /// The control over the views, when the host bound the view, and the preview of `sheet` under it. A click on the
    /// drawing steps the view.
    fn preview(
        &mut self,
        ui: &mut Ui,
        words: &PrintDialogWords,
        sheet: &PrintSheet,
        look: impl FnOnce(PrintPreview<'_>) -> PrintPreview<'_>,
    ) -> PrintPreviewOutput {
        if let Some(view) = self.current() {
            let entries = PrintPreviewView::ALL.map(|view| {
                let name = match view {
                    PrintPreviewView::Standard => &words.view_standard,
                    PrintPreviewView::Text => &words.view_text,
                    PrintPreviewView::Paper => &words.view_paper,
                };
                Entry::new(view, name.clone())
            });
            let picked = Segmented::new(words.preview_view.clone(), Bind::given(view), &entries).id_salt("preview-view").show(ui).value().copied();
            if let Some(view) = picked {
                self.pick(view);
            }
        }
        let position = sheet.image_box().map_or(Pos2::ZERO, |image| image.min);
        let preview = look(PrintPreview::new(words.preview.clone(), sheet, Bind::given(position)));
        let preview = match self.current() {
            Some(view) => preview.view(view),
            None => preview,
        };
        let shown = preview.show(ui);
        if let Some(view) = shown.view {
            self.pick(view);
        }
        shown
    }
}

/// The value `bind` holds this pass; `None` while it holds none (a kept or mixed binding).
fn read<T: Value>(bind: &mut Bind<'_, T>) -> Option<T> {
    match bind.reborrow().get() {
        Some(Mixed::Same(value)) => Some(value),
        _ => None,
    }
}

/// Writes `value` through `bind` as one step. A given binding keeps its value: the host takes the dialog's reports.
// PLAN: form_dialogs' `read_bind` and `write_bind` (form.rs) do the same and are `pub(crate)`; the form_dialogs owner makes them public so this copy goes.
fn write<T: Value>(bind: &mut Bind<'_, T>, value: T) {
    let before = bind.reborrow().get().unwrap_or(Mixed::Mixed);
    let _ = bind.reborrow().apply(&EditEvent::set(before, value, Arc::from(""), None));
}

/// The host's binding when it gave one, else the dialog's own memory.
fn bound_or<'b, T: Value>(host: &'b mut Option<Bind<'_, T>>, own: &'b mut T) -> Bind<'b, T> {
    match host {
        Some(bind) => bind.reborrowed(),
        None => Bind::bound(own),
    }
}

/// Whether a preset name can be saved: it says something and the host's check lets it through. The one rule for the
/// dialog's OK and the hosted dialog's `confirm`.
fn usable_name(name: &str, refused: Option<PresetError>) -> bool {
    !name.trim().is_empty() && refused.is_none()
}

/// Reads out what `sheet` asks for when it differs from `announced`, what the pass before asked for.
fn announce_change(ui: &Ui, env: &Env, sheet: Option<&PrintSheet>, announced: &mut Option<String>) {
    // A measuring run says nothing, so it must not count as having said it.
    if craft_ui::runtime::measure::active(ui.ctx()) {
        return;
    }
    let text = sheet.and_then(|sheet| sheet.announce.as_ref()).map(|label| env.view().resolve(label).as_str().to_owned());
    let text = text.filter(|text| !text.is_empty());
    if text == *announced {
        return;
    }
    if let Some(text) = &text {
        announce(ui.ctx(), text.clone(), Politeness::Polite);
    }
    *announced = text;
}

/// The preview with its readout and, for a document of several sheets, the step row; with no sheet, the host's message.
/// With a bound view the notes stand under the readout and the page box is reported too.
fn preview_room(
    ui: &mut Ui,
    words: &PrintDialogWords,
    sheet: Option<&PrintSheet>,
    message: Option<&Label>,
    index: &mut Bind<'_, usize>,
    drawn: &mut Drawn,
    views: &mut ViewChoice<'_>,
) {
    let Some(sheet) = sheet else {
        if let Some(message) = message {
            Text::new(message.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }
        return;
    };
    let preview = views.preview(ui, words, sheet, |preview| preview);
    drawn.moved.extend(preview.edit.events);
    Text::new(sheet.readout.clone()).show(ui);
    overflow_note(ui, words, sheet);
    if views.is_bound() {
        drawn.paper_px = preview.paper_px;
        for note in &sheet.notes {
            Text::new(note.clone()).shade(Shade::Muted).show(ui);
        }
    }
    if sheet.count > 1 {
        step_row(ui, words, sheet.count, index, &mut drawn.stepped);
    }
}

/// Says under the readout what the sheet's content does not fit, so the red hatch is not the only sign of it.
fn overflow_note(ui: &mut Ui, words: &PrintDialogWords, sheet: &PrintSheet) {
    if let Some(missed) = sheet.missed() {
        let (text, tone) = missed.said(words);
        Text::new(text.clone()).tone(tone).show(ui);
    }
}

/// Previous, "{n} of {count}" and Next. A step writes the index and reports it for this pass.
fn step_row(ui: &mut Ui, words: &PrintDialogWords, count: usize, index: &mut Bind<'_, usize>, stepped: &mut Option<usize>) {
    let last = count.saturating_sub(1);
    let shown = read(index).unwrap_or(0).min(last);
    let mut to = None;
    Row::new().show(ui, |ui, _| {
        if clicked(&IconButton::new(IconId::new("chevron_left")).label(words.previous.clone()).enabled(shown > 0).show(ui)) {
            to = Some(shown - 1);
        }
        let place = words.sheet_of.fill(&[("n", (shown + 1).to_string().as_str()), ("count", count.to_string().as_str())]);
        Text::new(Label::from(place)).show(ui);
        if clicked(&IconButton::new(IconId::new("chevron_right")).label(words.next.clone()).enabled(shown < last).show(ui)) {
            to = Some(shown + 1);
        }
    });
    if let Some(to) = to {
        write(index, to);
        *stepped = Some(to);
    }
}

/// The preset row and, with `define`, the button after it, whose press goes into `requests`.
fn preset_rows(
    ui: &mut Ui,
    words: &PrintDialogWords,
    presets: &PrintPresets<'_>,
    check: Option<&NameRefuses<'_>>,
    picker: &mut PresetState<String>,
    events: &mut Vec<NamedPresetEvent<String>>,
    requests: &mut HostRequests,
) {
    if !presets.define {
        preset_row(ui, words, presets, check, picker, events);
        return;
    }
    Row::new().show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| preset_row(ui, words, presets, check, picker, events));
        if clicked(&Button::new(words.define.clone()).id_salt(DEFINE_PRESETS).show(ui)) {
            requests.request_action(DEFINE_PRESETS.to_owned());
        }
    });
}

/// The preset row: the picker over the host's presets, `[Custom]` while the settings match none, and the row's events.
fn preset_row(
    ui: &mut Ui,
    words: &PrintDialogWords,
    presets: &PrintPresets<'_>,
    check: Option<&NameRefuses<'_>>,
    picker: &mut PresetState<String>,
    events: &mut Vec<NamedPresetEvent<String>>,
) {
    let refuses = |name: &str| match check?(name) {
        Some(PresetError::NameTaken) if presets.may_take(name) => None,
        refusal => refusal,
    };
    let source = PresetSource::listed(presets.rows);
    let mut pick = PresetPicker::new(words.preset.clone(), Bind::given(presets.held.clone()), &source, Bind::bound(picker)).field(PickerField::Name);
    if presets.held.is_none() {
        pick = pick.placeholder(words.custom.clone());
    }
    let mut row = NamedPresetRow::new(words.preset.clone(), pick).built_in(|key: &String| presets.built_in.contains(key));
    if check.is_some() {
        row = row.check_name(NameCheck::of_host(&refuses));
    }
    events.extend(row.show(ui).events);
}

/// The preset editor's name field with the host's refusal under it. Returns whether the name can be saved.
fn name_row(ui: &mut Ui, words: &PrintDialogWords, check: Option<&NameRefuses<'_>>, name: &mut Bind<'_, String>) -> bool {
    let preset_words = Env::of(ui).words::<PresetWords>();
    let current = read(name).unwrap_or_default();
    let host = check.map(NameCheck::of_host);
    let naming = Naming::new(host.as_ref(), &preset_words.name_taken, &preset_words.name_invalid);
    let mut typed = None;
    Field::new(words.preset_name.clone()).id_salt("name").show(ui, |ui, _| {
        let checked = Bind::given(current.clone()).check_with(&naming, |naming, text| match naming.problem(text) {
            Some(message) => Validity::Refuse(Message::new(message)),
            None => Validity::Ok,
        });
        typed = TextField::new(words.preset_name.clone(), checked).id_salt("name-text").select_on_focus().show(ui).value().cloned();
    });
    let shown = match typed {
        Some(text) => {
            write(name, text.clone());
            text
        }
        None => current,
    };
    usable_name(&shown, check.and_then(|check| check(&shown)))
}

/// The automation keys of what [`PrintMode::Settings`] does not show: the printer, the job, the preset row, the preview, the
/// preset's name and Done. An app's own row with one of them is a row like any other there.
const HIDDEN_KEYS: [&str; 11] = ["printer", "copies", "duplex", "grayscale", "collate", "sheet", "sheets", "preset", "previewView", "name", "choice"];

/// The rows that show `Settings` key `key` (`copies`, `duplex`, `grayscale`) in place of the printer panel: in the
/// sections layout the panel shows only the printer, and an app's section or header row with the key is the one the user
/// sees, so automation sets and lists that row.
fn row_of_setting<'p>(layout: PrintLayout, sections: &'p [PrintSection], header: &'p [Param], key: &str) -> Option<&'p [Param]> {
    if layout != PrintLayout::Sections || !matches!(key, "copies" | "duplex" | "grayscale") {
        return None;
    }
    let mut rows = sections.iter().map(|section| section.params.as_slice()).chain([header]);
    rows.find(|params| params.iter().any(|param| param.key == key))
}

/// The app's rows [`PrintMode::Settings`] shows: the sections', and the header's in the sections layout.
fn rows_of_settings<'p>(layout: PrintLayout, sections: &'p [PrintSection], header: &'p [Param]) -> impl Iterator<Item = &'p [Param]> {
    sections.iter().map(|section| section.params.as_slice()).chain((layout == PrintLayout::Sections).then_some(header))
}

/// The list of `sections` beside the rows of the one `shown` names, or the first, with `foot` under the list; `foot`
/// alone without sections. A pick is written to `shown`.
fn section_list(
    ui: &mut Ui,
    words: &PrintDialogWords,
    MarkedSections { sections, marks }: MarkedSections<'_>,
    shown: &mut Bind<'_, String>,
    foot: Option<&mut dyn FnMut(&mut Ui)>,
    values: &mut DialogFields,
    requests: &mut HostRequests,
) {
    let titles: Vec<String> = sections.iter().map(|section| section.title.as_str().to_owned()).collect();
    let current = read(shown).filter(|title| titles.contains(title)).or_else(|| titles.first().cloned());
    let Some(current) = current else {
        if let Some(foot) = foot {
            foot(ui);
        }
        return;
    };
    let source = keyed(&titles, |title: &String| title.clone());
    let list = SectionList::new(words.sections.clone(), &source, current.clone());
    let list = match foot {
        Some(foot) => list.foot(foot),
        None => list,
    };
    let picked = list.show(
        ui,
        |title| ListRow::new(Label::from(title.clone())),
        |ui| {
            if let Some(section) = sections.iter().find(|section| section.title.as_str() == current) {
                param_rows(ui, requests, &section.title, &section.params, marks, values);
            }
        },
    );
    if let Some(title) = picked {
        write(shown, title);
    }
}

/// The host's refusal of the held OK, which stays until a setting or a value changes.
fn refusal_notice(ui: &mut Ui, settings: &mut Bind<'_, Settings>, values: &DialogFields, refusal: Option<&(Label, Settings, DialogFields)>) {
    let now = settings.reborrow().get();
    let refused = refusal.filter(|(_, refused, fields)| *fields == *values && matches!(&now, Some(Mixed::Same(now)) if now == refused));
    if let Some((reason, ..)) = refused {
        Notice::new(Tone::Bad, reason.clone()).layout(NoticeLayout::Inline).show(ui);
    }
}

/// `params` as rows over `values`, as `marks` says; the colour, path and eyedropper requests they file go to `requests`.
fn param_rows(ui: &mut Ui, requests: &mut HostRequests, title: &Label, params: &[Param], marks: RowMarks<'_>, values: &mut DialogFields) {
    let mut rows = marks.on(ParamRows::new(title.clone(), params, Bind::bound(values))).show(ui);
    requests.absorb(&mut rows);
}

/// Photoshop's Print Settings: the preview at the start edge (paper, printable area, image box,
/// marks, readout), the printer panel and the sections at the end edge, and Print, Cancel and Done
/// in the footer. With [`PrintLayout::Sections`] the preset row, the printer row and the header rows
/// stand above a list of sections beside the shown one, and the preview sits under the list.
///
/// - [`PrintLayout::Document`] puts Printer Setup and the sections in a scrolling column, then the sheet preview with
///   the pager centred under it, the readout and the notes at the end edge. It has no Done button, the printer list
///   ends with Save as PDF, and Print reads Save as PDF while that is chosen. A pager press is filed with
///   `HostRequests::request_preview_step`.
/// - A section's title buttons and its custom rows' buttons are filed with `HostRequests::request_action`.
#[must_use = "show the dialog with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct PrintDialog<'a> {
    settings: Bind<'a, Settings>,
    printers: &'a [Printer],
    fields: Bind<'a, DialogFields>,
    /// This pass's layout, from the app; without one the dialog shows no preview, and `message` in its place.
    #[prop]
    sheet: Option<&'a PrintSheet>,
    /// The app's sections under the printer panel.
    #[prop]
    sections: &'a [PrintSection],
    /// Binds the open state.
    #[prop]
    opened: Option<Bind<'a, bool>>,
    /// A job is running.
    #[prop]
    busy: bool,
    /// Printer discovery is running.
    #[prop]
    discovering: bool,
    /// A job can start: the caller's `State::ready`, the one rule for it. Print is disabled while it is false, and so is OK
    /// in [`PrintMode::Settings`], where it says that the settings can be kept.
    #[prop]
    ready: bool,
    /// The host's answers to the dialog's requests.
    #[prop]
    answers: Vec<HostAnswer>,
    /// Binds the number of the sheet the preview shows, for a document that prints on several.
    #[prop]
    sheet_index: Option<Bind<'a, usize>>,
    /// Binds the view of the preview and shows the control over the views above it: Standard, Text and Paper, one of them
    /// chosen, with the arrow keys, Space and Enter. A click on the drawing shows the next view. The sheet's notes then
    /// stand under the readout, and [`PrintDialogOutput::paper_px`] is reported, in every layout. Without a binding the
    /// preview is the Standard view and there is no control.
    #[prop]
    preview_view: Option<Bind<'a, PrintPreviewView>>,
    /// A line of the host's under the preview.
    #[prop(into)]
    message: Option<Label>,
    /// The dialog's title in place of "Print Settings" ("Print" with [`PrintLayout::Document`]).
    #[prop(into)]
    title: Option<Label>,
    /// How the dialog is arranged.
    #[prop]
    layout: PrintLayout,
    /// Binds the shown section, with [`PrintLayout::Sections`].
    #[prop]
    section: Option<Bind<'a, String>>,
    /// The print presets the preset row lists, with [`PrintLayout::Sections`].
    #[prop]
    presets: Option<PrintPresets<'a>>,
    /// Rows above the sections, with [`PrintLayout::Sections`].
    #[prop]
    header: &'a [Param],
    /// Moves the focus to the row of a section or of the header with this key in this pass, as after a refusal of its
    /// value; a dialog that opens in this pass opens on that row. Give it in the passes of one frame only. A key no shown
    /// row has, and a disabled row, leave the focus where it is, and the initial focus of a dialog that opens.
    #[prop]
    focus_field: Option<&'a str>,
    /// The values the host refuses, by row key: each row shows its reason under its control in the error tone, and the
    /// control reads invalid. The value stands, and so does the accepting button: `ready` turns that off.
    #[prop]
    field_refusals: &'a [(String, Label)],
    /// What the dialog is for.
    #[prop]
    mode: PrintMode,
    /// Binds the preset editor's name.
    #[prop]
    preset_name: Option<Bind<'a, String>>,
    /// Whether a typed preset name may be used, in the preset editor.
    #[prop(boxed = "Fn(&str) -> Option<PresetError> + 'a")]
    check_name: Option<Box<NameRefuses<'a>>>,
    /// The printer-driver controls the panel offers.
    #[prop]
    driver: DriverControls,
    /// The driver's paper in points, as the host last took it: with `DriverControls::Page`, Portrait or Landscape is
    /// enabled for the turn it does not have yet.
    #[prop(quantity = "paper size the printer driver reports, in points")]
    page: Option<egui::Vec2>,
    /// The layout sets two-sided printing: the Two-sided row is left out.
    #[prop]
    duplex_by_layout: bool,
    /// The pager under the sheet preview in the `Document` layout.
    #[prop]
    preview_pager: Option<PanePager>,
    /// The printer list searches a long fleet ([`PrintPanel::printer_search`]).
    #[prop]
    printer_search: bool,
    /// The dialog opens with the focus on the printer list instead of the first text or number field. In a mode without a
    /// printer it opens as it does without this.
    #[prop]
    opens_on_printer: bool,
    /// Shows the dialog in an OS window of its own (`Dialog::viewport`), and in the window it is shown in where the platform
    /// has none to give.
    #[prop]
    own_window: bool,
    /// Whether the user can resize the dialog; the size it is left at is kept (`Dialog::resizable`).
    #[prop]
    resizable: bool,
    /// Makes Print keep the dialog open and report its press in `PrintDialogOutput::held`.
    #[prop(vis = "pub(crate)")]
    hold_ok: bool,
    /// Disables Done while a held answer waits for the app.
    #[prop(vis = "pub(crate)")]
    ok_waits: bool,
    /// Closes the dialog as Print in this pass: the host accepted the held answer.
    #[prop(vis = "pub(crate)")]
    finish_held: bool,
    /// Shows the reason under the rows while the settings and the values are the refused ones.
    #[prop(vis = "pub(crate)")]
    refusal: Option<(Label, Settings, DialogFields)>,
}

/// What [`PrintDialog::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies what the dialog reports"]
pub struct PrintDialogOutput {
    /// The dialog.
    pub response: Response,
    /// How the dialog closed this pass.
    pub closed: Option<CloseReason>,
    /// Print or Done was chosen.
    pub finish: Option<PrintFinish>,
    /// The image box drag as the box's top-left corner on the paper, in paper points.
    pub moved: EditEvents<egui::Pos2>,
    /// The panel's Refresh was pressed.
    pub refresh: bool,
    /// The panel's Properties… was pressed.
    pub(crate) settings_clicked: bool,
    /// The dialog's requests of the host.
    pub requests: HostRequests,
    /// What the user did to the print presets this pass (Create, Rename, Delete).
    pub presets: Vec<NamedPresetEvent<String>>,
    /// The sheet the user stepped to this pass.
    pub sheet: Option<usize>,
    /// Print Settings… was pressed this pass: the host opens the driver's own dialog.
    pub setup: bool,
    /// Portrait (`false`) or Landscape (`true`) was pressed this pass (`DriverControls::Page`): the host turns the
    /// driver settings.
    pub turned: Option<bool>,
    /// The preview's page box as drawn this pass, in physical pixels: the size to render previews at. `None` before it
    /// is drawn.
    pub paper_px: Option<[u32; 2]>,
    /// The pager press made this pass.
    pub preview_step: Option<PagerStep>,
    /// The view of the preview picked this pass, by the control or a click on the drawing.
    pub preview_view: Option<PrintPreviewView>,
    /// The destination the user picked in the panel this pass.
    pub(crate) printer_chosen: Option<Destination>,
    /// Print was pressed on a dialog that holds its OK: the host files the answer.
    pub(crate) held: bool,
    /// The dialog's body ran for real, not only to be measured.
    pub(crate) rows_shown: bool,
}

impl Outcome for PrintDialogOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<'a> PrintDialog<'a> {
    /// The dialog over `settings`, the `printers` found and the sections' `fields`.
    pub fn new(settings: Bind<'a, Settings>, printers: &'a [Printer], fields: Bind<'a, DialogFields>) -> Self {
        PrintDialog {
            settings,
            printers,
            fields,
            sheet: None,
            sections: &[],
            opened: None,
            busy: false,
            discovering: false,
            ready: false,
            answers: Vec::new(),
            sheet_index: None,
            preview_view: None,
            message: None,
            title: None,
            layout: PrintLayout::default(),
            section: None,
            presets: None,
            header: &[],
            focus_field: None,
            field_refusals: &[],
            mode: PrintMode::default(),
            preset_name: None,
            check_name: None,
            driver: DriverControls::None,
            page: None,
            duplex_by_layout: false,
            preview_pager: None,
            printer_search: false,
            opens_on_printer: false,
            own_window: false,
            resizable: false,
            hold_ok: false,
            ok_waits: false,
            finish_held: false,
            refusal: None,
        }
    }

    /// Draws the dialog. The body reports the drag events, the Refresh, Setup, pager and section button presses, the
    /// preset events, the sheet step and the destination picked of its last run only, so a measuring run adds none; a
    /// second pass of a frame has no new input and reports none.
    pub fn show(self, ui: &mut Ui) -> PrintDialogOutput {
        let PrintDialog {
            mut settings,
            printers,
            fields,
            sheet,
            sections,
            opened,
            busy,
            discovering,
            ready,
            answers,
            mut sheet_index,
            mut preview_view,
            message,
            title,
            layout,
            mut section,
            presets,
            header,
            focus_field,
            field_refusals,
            mode,
            mut preset_name,
            check_name,
            driver,
            page,
            duplex_by_layout,
            preview_pager,
            printer_search,
            opens_on_printer,
            own_window,
            resizable,
            hold_ok,
            ok_waits,
            finish_held,
            refusal,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<PrintDialogWords>();
        let editor = mode == PrintMode::PresetEditor;
        let settings_only = mode == PrintMode::Settings;
        let document = layout == PrintLayout::Document;
        let grayscale = matches!(settings.reborrow().get(), Some(Mixed::Same(Settings { grayscale: true, .. })));
        let to_file = matches!(settings.reborrow().get(), Some(Mixed::Same(Settings { destination: Destination::File, .. })));
        let title = title.unwrap_or_else(|| if document && !settings_only { words.title_document.clone() } else { words.title.clone() });
        // The settings alone keep the form's own OK.
        let ok = if editor {
            Some(words.save_preset.clone())
        } else if settings_only {
            None
        } else if document && to_file {
            Some(env.words::<PrintWords>().save_as_pdf.clone())
        } else {
            Some(words.print.clone())
        };
        let destinations = if document { Destinations::PrintersAndFile } else { Destinations::Printers };
        let can_accept = ready && (settings_only || !busy);
        let marks = RowMarks { focus: focus_field, refusals: field_refusals };
        let marked = MarkedSections { sections, marks };
        let mut form = FormDialog::new(title, fields).ok_enabled(editor || can_accept).accept_stays_open(hold_ok).answers(answers);
        if let Some(ok) = ok {
            form = form.ok_label(ok);
        }
        if !editor && !settings_only && !document {
            form = form.extra_buttons([FooterButton::new(words.done.clone(), DialogRole::Other).stays_open(true).enabled(!ok_waits)]);
        }
        if opens_on_printer && mode == PrintMode::Print {
            form = form.initial_focus(Initial::Default);
        }
        if own_window || resizable {
            form = form.shaped(move |dialog| {
                let dialog = if resizable { dialog.resizable(true) } else { dialog };
                if own_window { dialog.viewport() } else { dialog }
            });
        }
        if let Some(opened) = opened {
            form = form.opened(opened);
        }
        let mut drawn = Drawn::new();
        let mut view_picked = None;
        let mut refresh = false;
        let mut setup = false;
        let mut preset_events: Vec<NamedPresetEvent<String>> = Vec::new();
        let mut settings_clicked = false;
        let mut preview_step = None;
        let mut printer_chosen = None;
        let mut turned = None;
        let mut rows_shown = false;
        let shown = form.show(ui, |ui, form, values| {
            rows_shown |= !craft_ui::runtime::measure::active(ui.ctx());
            drawn = Drawn::new();
            view_picked = None;
            refresh = false;
            setup = false;
            preset_events.clear();
            settings_clicked = false;
            preview_step = None;
            printer_chosen = None;
            turned = None;
            // A measuring run closes nothing: the real run of the same pass makes the close.
            if finish_held && !craft_ui::runtime::measure::active(ui.ctx()) {
                form.request_close_as(CloseReason::Activated);
            }
            for answer in form.take_answers() {
                match answer {
                    HostAnswer::Color { key, color } | HostAnswer::Eyedropper { key, color } => {
                        for params in sections.iter().map(|section| section.params.as_slice()).chain([header]) {
                            set_color_field(params, values, &key, color);
                        }
                    }
                    HostAnswer::Path { key, path } => values.set(&key, FieldValue::Text(path.to_string_lossy().into_owned())),
                    _ => {}
                }
            }
            let mut own = form.memory::<Own>().clone();
            let accepted = {
                let Own { section: own_section, sheet: own_sheet, name: own_name, picker, announced } = &mut own;
                let mut section_bind = bound_or(&mut section, own_section);
                let mut index_bind = bound_or(&mut sheet_index, own_sheet);
                let mut name_bind = bound_or(&mut preset_name, own_name);
                if editor {
                    name_row(ui, &words, check_name.as_deref(), &mut name_bind)
                } else if settings_only {
                    Stack::new().show(ui, |ui, _| {
                        if layout != PrintLayout::Sections {
                            for (at, section) in sections.iter().enumerate() {
                                section.show(ui, at, document, marks, values, form.requests());
                            }
                            return;
                        }
                        if !header.is_empty() {
                            param_rows(ui, form.requests(), &words.title, header, marks, values);
                        }
                        section_list(ui, &words, marked, &mut section_bind, None, values, form.requests());
                    });
                    refusal_notice(ui, &mut settings, values, refusal.as_ref());
                    can_accept
                } else {
                    announce_change(ui, &env, sheet, announced);
                    let mut views = ViewChoice { bind: preview_view.as_mut().map(|bind| bind.reborrowed()), picked: None };
                    // Printer Setup and the app's sections.
                    let mut printer_setup = |ui: &mut Ui, values: &mut DialogFields, requests: &mut HostRequests| {
                        let mut printer = |ui: &mut Ui| {
                            let panel = PrintPanel::new(settings.reborrowed(), printers)
                                .discovering(discovering)
                                .busy(busy)
                                .driver(driver)
                                .destinations(destinations)
                                .duplex_by_layout(duplex_by_layout)
                                .inline(document)
                                .printer_search(printer_search)
                                .printer_default_stop(opens_on_printer);
                            let panel = match page {
                                Some(page) => panel.page(page),
                                None => panel,
                            }
                            .show(ui);
                            refresh |= panel.refresh;
                            settings_clicked |= panel.settings_clicked;
                            turned = panel.turned.or(turned);
                            if panel.printer_chosen.is_some() {
                                printer_chosen = panel.printer_chosen;
                            }
                        };
                        // A document dialog's printer rows head the dialog with no heading of their own, as production's.
                        if document {
                            printer(ui);
                        } else {
                            Section::fixed(words.printer_setup.clone()).id_salt("printer").show(ui, |ui, _| printer(ui));
                        }
                        for (at, section) in sections.iter().enumerate() {
                            section.show(ui, at, document, marks, values, requests);
                        }
                    };
                    // The sheet preview, the pager under it in the `Document` layout, the readout and the notes.
                    let sheet_column = |ui: &mut Ui, drawn: &mut Drawn, views: &mut ViewChoice<'_>| {
                        let Some(sheet) = sheet else {
                            if let Some(message) = message.as_ref() {
                                Text::new(message.clone()).show(ui);
                            }
                            return None;
                        };
                        let preview = views.preview(ui, &words, sheet, |preview| preview.grayscale(grayscale).wide(layout == PrintLayout::Panes));
                        drawn.moved.extend(preview.edit.events);
                        drawn.paper_px = preview.paper_px;
                        let mut step = None;
                        if let Some(pager) = preview_pager.as_ref().filter(|_| document) {
                            Row::new().align(RowAlign::Center).fill_width().show(ui, |ui, _| step = pager.clone().show(ui));
                        }
                        Text::new(sheet.readout.clone()).show(ui);
                        overflow_note(ui, &words, sheet);
                        for note in &sheet.notes {
                            Text::new(note.clone()).shade(Shade::Muted).show(ui);
                        }
                        if let Some(message) = message.as_ref() {
                            Text::new(message.clone()).show(ui);
                        }
                        step
                    };
                    match layout {
                        PrintLayout::Image => {
                            Row::new().show(ui, |ui, _| {
                                Stack::new().show(ui, |ui, _| {
                                    if preview_pager.is_none() && sheet.is_some_and(|s| s.count > 1) {
                                        preview_room(ui, &words, sheet, message.as_ref(), &mut index_bind, &mut drawn, &mut views);
                                    } else {
                                        preview_step = sheet_column(ui, &mut drawn, &mut views);
                                    }
                                });
                                Stack::new().show(ui, |ui, _| printer_setup(ui, values, form.requests()));
                            });
                        }
                        PrintLayout::Panes => {
                            // The group hands the preview's and the upper settings' heights to the folding region, in
                            // the measuring run too.
                            Row::new().show(ui, |ui, _| {
                                SectionGroup::scope(ui, "panes", |ui| {
                                    // The wide preview keeps its paper size, grayscale and notes with several sheets too; the
                                    // step row follows it.
                                    let preview = Stack::new().show(ui, |ui, _| {
                                        preview_step = sheet_column(ui, &mut drawn, &mut views);
                                        if let Some(sheet) = sheet.filter(|sheet| preview_pager.is_none() && sheet.count > 1) {
                                            step_row(ui, &words, sheet.count, &mut index_bind, &mut drawn.stepped);
                                        }
                                    });
                                    SectionGroup::report_shown(ui, "preview", &preview.output);
                                    Stack::new().show(ui, |ui, _| {
                                        let requests = form.requests();
                                        let (folding, fixed): (Vec<_>, Vec<_>) = sections
                                            .iter()
                                            .enumerate()
                                            .filter(|(_, section)| !section.in_setup)
                                            .partition(|(_, section)| section.folded.is_some());
                                        let above = Stack::new().show(ui, |ui, _| {
                                            Section::fixed(words.printer_setup.clone()).id_salt("printer").show(ui, |ui, _| {
                                                let mut host_rows = |ui: &mut Ui| {
                                                    for section in sections.iter().filter(|section| section.in_setup) {
                                                        param_rows(ui, requests, &section.title, &section.params, marks, values);
                                                    }
                                                };
                                                let panel = PrintPanel::new(settings.reborrowed(), printers)
                                                    .layout(PrintPanelLayout::Columns)
                                                    .host_rows(&mut host_rows)
                                                    .discovering(discovering)
                                                    .busy(busy)
                                                    .driver(driver)
                                                    .destinations(destinations)
                                                    .duplex_by_layout(duplex_by_layout)
                                                    .printer_search(printer_search)
                                                    .printer_default_stop(opens_on_printer);
                                                let panel = match page {
                                                    Some(page) => panel.page(page),
                                                    None => panel,
                                                }
                                                .show(ui);
                                                refresh |= panel.refresh;
                                                settings_clicked |= panel.settings_clicked;
                                                turned = panel.turned.or(turned);
                                                if panel.printer_chosen.is_some() {
                                                    printer_chosen = panel.printer_chosen;
                                                }
                                            });
                                            for &(at, section) in &fixed {
                                                section.show(ui, at, false, marks, values, requests);
                                            }
                                        });
                                        SectionGroup::report_shown(ui, "above", &above.output);
                                        // The folding sections scroll in the height left beside the preview, so Printer Setup
                                        // and the fixed sections stay in view; with less than a few rows left there, they
                                        // stand in full and the dialog's own scroll carries them.
                                        let left = SectionGroup::height(ui, "preview")
                                            .zip(SectionGroup::height(ui, "above"))
                                            .map(|(beside, above)| beside - above);
                                        let room = left.filter(|left| *left >= env.tokens.size.control.sm * FOLDING_LEAST_ROWS);
                                        let region = Stack::new().fill_width();
                                        let region = if let Some(room) = room { region.room_height(room) } else { region };
                                        region.show(ui, |ui, _| {
                                            Stack::new().fill_width().scroll(Scroll::vertical()).show(ui, |ui, _| {
                                                for &(at, section) in &folding {
                                                    section.show(ui, at, false, marks, values, requests);
                                                }
                                            });
                                        });
                                    });
                                })
                            });
                        }
                        PrintLayout::Document => {
                            ui.columns_const(|[left, right]| {
                                let (options, preview) = if env.direction.is_rtl() { (right, left) } else { (left, right) };
                                Stack::new().fill_width().scroll(Scroll::both()).show(options, |ui, _| printer_setup(ui, values, form.requests()));
                                Stack::new().fill_width().show(preview, |ui, _| preview_step = sheet_column(ui, &mut drawn, &mut views));
                            });
                        }
                        PrintLayout::Sections => {
                            let mut preview =
                                |ui: &mut Ui| preview_room(ui, &words, sheet, message.as_ref(), &mut index_bind, &mut drawn, &mut views);
                            Stack::new().show(ui, |ui, _| {
                                FieldGroup::new(words.title.clone()).show(ui, |ui, _| {
                                    if let Some(presets) = &presets {
                                        preset_rows(ui, &words, presets, check_name.as_deref(), picker, &mut preset_events, form.requests());
                                    }
                                    let panel = PrintPanel::new(settings.reborrowed(), printers)
                                        .layout(PrintPanelLayout::PrinterOnly)
                                        .driver(driver)
                                        .discovering(discovering)
                                        .busy(busy)
                                        .joined(true)
                                        .printer_default_stop(opens_on_printer)
                                        .show(ui);
                                    refresh |= panel.refresh;
                                    setup |= panel.settings_clicked;
                                    if !header.is_empty() {
                                        let rows = marks.on(ParamRows::new(words.title.clone(), header, Bind::bound(&mut *values))).joined(true);
                                        form.requests().absorb(&mut rows.show(ui));
                                    }
                                });
                                section_list(ui, &words, marked, &mut section_bind, Some(&mut preview), values, form.requests());
                            });
                        }
                    }
                    view_picked = views.picked;
                    if let Some(step) = preview_step {
                        form.requests().request_preview_step(step);
                    }
                    refusal_notice(ui, &mut settings, values, refusal.as_ref());
                    can_accept
                }
            };
            *form.memory::<Own>() = own;
            accepted
        });
        let finish = if shown.accepted.is_some() {
            Some(mode.accepts_as())
        } else if !document && shown.picked == Some(DONE_BUTTON) {
            Some(PrintFinish::Done)
        } else {
            None
        };
        // `picked` is this pass's press: a second pass of the frame has none, so a held Print is reported once.
        let held = hold_ok && shown.picked == Some(PRINT_BUTTON);
        PrintDialogOutput {
            response: shown.response,
            closed: shown.closed,
            finish,
            moved: drawn.moved,
            refresh,
            settings_clicked,
            requests: shown.requests,
            presets: preset_events,
            sheet: drawn.stepped,
            setup,
            turned,
            paper_px: drawn.paper_px,
            preview_step,
            preview_view: view_picked,
            printer_chosen,
            held,
            rows_shown,
        }
    }
}

/// What a finished [`HostedPrint`] gives the app.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PrintAnswer {
    /// Print or Done.
    pub finish: PrintFinish,
    /// The job settings.
    pub settings: Settings,
    /// The sections' values.
    pub fields: DialogFields,
}

/// The preset rows the host listed, the one the settings started from and the built-in names.
struct HeldPresets {
    rows: Vec<PresetRow<String>>,
    held: Option<String>,
    built_in: Vec<String>,
}

/// A row the host asked to focus. Every pass of the first frame that shows the rows asks for it, so a pass egui discards
/// does not lose it, and no later frame does, so the user can move on.
struct AskedRow {
    key: String,
    /// The frame that first showed the rows.
    frame: Option<u64>,
}

/// The check on a typed preset name, as the host gave it.
type NameFn = dyn Fn(&str) -> Option<PresetError> + Send;

/// The print dialog owned by a `DialogHost` (not registered). It polls its [`State`] each pass,
/// asks the app for a printer list with [`take_refresh`](Self::take_refresh) and takes the list
/// with [`listen`](Self::listen).
///
/// With [`held_ok`](Self::held_ok), Print and Done file their answer for the app ([`take_ok`](Self::take_ok)). Both
/// buttons are disabled while the answer waits. With [`answer_ok`](Self::answer_ok), `Ok` closes the dialog with the
/// held answer at the next pass and `Err` shows the reason under the rows until a setting or a value changes.
/// A refusal or a call to [`release_ok`](Self::release_ok) enables Done again.
pub struct HostedPrint {
    id: DialogId,
    state: State,
    fields: DialogFields,
    sections: Vec<PrintSection>,
    sheet: Option<PrintSheet>,
    moves: Vec<EditEvent<egui::Pos2>>,
    refresh: bool,
    /// The panel's Properties… press, not taken yet.
    settings_clicked: bool,
    /// The driver's paper in points, for Portrait and Landscape.
    page: Option<egui::Vec2>,
    /// The Portrait or Landscape press, not taken yet.
    turned: Option<bool>,
    /// The page box the preview drew, in physical pixels, not taken yet.
    paper_px: Option<[u32; 2]>,
    requests: HostRequests,
    json_form: Option<Box<JsonForm>>,
    layout: PrintLayout,
    mode: PrintMode,
    header: Vec<Param>,
    /// The row to focus.
    focus_field: Option<AskedRow>,
    /// The rows whose values the host refuses, by key, with the reasons.
    field_refusals: Vec<(String, Label)>,
    check_name: Option<Box<NameFn>>,
    presets: Option<HeldPresets>,
    preset_events: Vec<NamedPresetEvent<String>>,
    /// The built-in preset names a typed name may take.
    overridable_presets: Vec<String>,
    /// Whether the preset row has a Define… button.
    define_presets: bool,
    message: Option<Label>,
    /// The dialog's title in place of the default.
    title: Option<Label>,
    /// The title of the shown section; one the list does not have shows the first.
    section: String,
    sheet_index: usize,
    /// The view of the preview, when the host shows the control over the views.
    preview_view: Option<PrintPreviewView>,
    preset_name: String,
    driver: DriverControls,
    setup: bool,
    duplex_by_layout: bool,
    preview_pager: Option<PanePager>,
    printer_search: bool,
    /// Whether the dialog opens with the focus on the printer list.
    opens_on_printer: bool,
    /// Whether the dialog shows in an OS window of its own.
    own_window: bool,
    /// Whether the user can resize the dialog.
    resizable: bool,
    /// The destination the user picked, or automation set, not taken yet.
    printer_chosen: Option<Destination>,
    /// `choice: "done"` came in: the next `confirm` answers Done.
    done_chosen: bool,
    /// Whether Print files its answer for the app instead of closing.
    hold: bool,
    /// The Print the app holds back until it answers, and its refusal.
    held: HeldAnswer<PrintAnswer>,
    /// The app's say on whether the settings can print (a page range that names no page cannot): Print is disabled while
    /// it is false, on top of the state's own readiness.
    settings_valid: bool,
}

/// Adds the app's own keys to the automation listing of the sections' values.
type JsonForm = dyn Fn(&DialogFields, &mut serde_json::Map<String, serde_json::Value>) + Send;

impl HostedPrint {
    /// The dialog over `state`, the sections' `fields` and the `sections`.
    pub fn new(state: State, fields: DialogFields, sections: Vec<PrintSection>) -> Self {
        HostedPrint {
            id: dialog_id("print"),
            state,
            fields,
            sections,
            sheet: None,
            moves: Vec::new(),
            refresh: true,
            settings_clicked: false,
            page: None,
            turned: None,
            paper_px: None,
            requests: HostRequests::new(),
            json_form: None,
            layout: PrintLayout::default(),
            mode: PrintMode::default(),
            header: Vec::new(),
            focus_field: None,
            field_refusals: Vec::new(),
            check_name: None,
            presets: None,
            preset_events: Vec::new(),
            overridable_presets: Vec::new(),
            define_presets: false,
            message: None,
            title: None,
            section: String::new(),
            sheet_index: 0,
            preview_view: None,
            preset_name: String::new(),
            driver: DriverControls::None,
            setup: false,
            duplex_by_layout: false,
            preview_pager: None,
            printer_search: false,
            opens_on_printer: false,
            own_window: false,
            resizable: false,
            printer_chosen: None,
            done_chosen: false,
            hold: false,
            held: HeldAnswer::new(),
            settings_valid: true,
        }
    }

    /// What the dialog is for.
    #[must_use]
    pub fn mode(mut self, mode: PrintMode) -> Self {
        self.mode = mode;
        self
    }

    /// The dialog's title in place of "Print Settings" ("Print" with [`PrintLayout::Document`]).
    #[must_use]
    pub fn title(mut self, title: impl Into<Label>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Rows above the sections.
    #[must_use]
    pub fn header(mut self, header: Vec<Param>) -> Self {
        self.header = header;
        self
    }

    /// Whether a typed preset name may be used, in the preset editor.
    #[must_use]
    pub fn check_name(mut self, check: impl Fn(&str) -> Option<PresetError> + Send + 'static) -> Self {
        self.check_name = Some(Box::new(check));
        self
    }

    /// Shows the driver's controls in the printer row.
    #[must_use]
    pub fn driver(mut self, driver: DriverControls) -> Self {
        self.driver = driver;
        self
    }

    /// The print presets the preset row lists, the one the settings started from, and the built-in names.
    pub fn set_presets(&mut self, rows: Vec<PresetRow<String>>, held: Option<String>, built_in: Vec<String>) {
        self.presets = Some(HeldPresets { rows, held, built_in });
    }

    /// The built-in preset names a typed name may take all the same ([`PrintPresets::overridable`]).
    #[must_use]
    pub fn overridable_presets(mut self, names: Vec<String>) -> Self {
        self.overridable_presets = names;
        self
    }

    /// Shows a Define… button after the preset row ([`PrintPresets::define`]); its press is `"presetsDefine"` from
    /// [`take_action`](Self::take_action).
    #[must_use]
    pub fn define_presets(mut self, on: bool) -> Self {
        self.define_presets = on;
        self
    }

    /// What the user did to the print presets since the last call.
    pub fn take_preset_events(&mut self) -> Vec<NamedPresetEvent<String>> {
        std::mem::take(&mut self.preset_events)
    }

    /// A line of the host's under the preview.
    pub fn set_message(&mut self, message: Option<Label>) {
        self.message = message;
    }

    /// The number of the sheet the preview shows.
    pub fn sheet_index(&self) -> usize {
        self.sheet_index
    }

    /// Shows the control over the preview's views, starting at `view` ([`PrintDialog::preview_view`]). The dialog keeps
    /// the view the user picks; automation lists and sets it as `previewView`.
    #[must_use]
    pub fn preview_view(mut self, view: PrintPreviewView) -> Self {
        self.preview_view = Some(view);
        self
    }

    /// The view of the preview; `None` without the control over the views.
    pub fn shown_preview_view(&self) -> Option<PrintPreviewView> {
        self.preview_view
    }

    /// The preset editor's name.
    pub fn preset_name(&self) -> &str {
        &self.preset_name
    }

    /// The sections' values.
    pub fn fields(&self) -> &DialogFields {
        &self.fields
    }

    /// Sets the section value `key`, unchecked: the app writes a value its own custom row holds.
    pub fn set_field(&mut self, key: impl Into<String>, value: FieldValue) {
        let key: String = key.into();
        self.fields.set(&key, value);
    }

    /// Moves the focus, in the next frame that shows the rows, to the row with the key `key` of the sections or the header:
    /// the row a refusal is about. Asked for before the dialog opens, the row takes the place of the dialog's initial focus.
    /// It is asked for once. Only a row that shows then takes the focus, so with [`PrintLayout::Sections`] the app shows the
    /// row's section first (`set_json_field("section", ..)`); a key no shown row has, or a disabled row, does nothing.
    pub fn focus_field(&mut self, key: impl Into<String>) {
        self.focus_field = Some(AskedRow { key: key.into(), frame: None });
    }

    /// `Some`: the host refuses the value of the row `key`, which shows `reason` under its control in the error tone, and
    /// its control reads invalid until the host ends the refusal with `None`. The value stands, so the user corrects it in
    /// place. The focus stays where it is ([`focus_field`](Self::focus_field) moves it), and so does Print's state
    /// ([`set_settings_valid`](Self::set_settings_valid) turns Print off).
    pub fn refuse_field(&mut self, key: &str, reason: Option<Label>) {
        self.field_refusals.retain(|(refused, _)| refused != key);
        if let Some(reason) = reason {
            self.field_refusals.push((key.to_owned(), reason));
        }
    }

    /// Print Settings… was pressed since the last call: the host opens the driver's own dialog.
    pub fn take_setup(&mut self) -> bool {
        std::mem::take(&mut self.setup)
    }

    /// Tells the dialog whether the settings the app owns are valid (they are until told otherwise). While they are not,
    /// Print is disabled and Enter prints nothing.
    pub fn set_settings_valid(&mut self, valid: bool) {
        self.settings_valid = valid;
    }

    /// Lists keys the sections' values do not show as they are: `form` gets the values and the listing, and may replace or
    /// add entries (a custom paper as `[width, height]`). It runs after the `Settings` keys are added.
    #[must_use]
    pub fn json_form(mut self, form: impl Fn(&DialogFields, &mut serde_json::Map<String, serde_json::Value>) + Send + 'static) -> Self {
        self.json_form = Some(Box::new(form));
        self
    }

    /// Whether the app should send a printer list: once on the first pass and on each Refresh. It answers once: a
    /// second pass of the same frame gets `false`, the app having answered in the first.
    pub fn take_refresh(&mut self) -> bool {
        std::mem::take(&mut self.refresh)
    }

    /// Whether the panel's Properties… was pressed since the last call: the app opens the driver's options. The press is
    /// filed in the pass that receives it and taken once.
    pub fn take_settings_clicked(&mut self) -> bool {
        std::mem::take(&mut self.settings_clicked)
    }

    /// The Portrait (`false`) or Landscape (`true`) press since the last call (`DriverControls::Page`): the app turns
    /// the driver settings and sets the new page with [`set_page`](Self::set_page). Taken once.
    pub fn take_turned(&mut self) -> Option<bool> {
        self.turned.take()
    }

    /// The driver's paper in points, as the app last took it, for Portrait and Landscape (`DriverControls::Page`).
    pub fn set_page(&mut self, page: Option<egui::Vec2>) {
        self.page = page;
    }

    /// The page box the preview drew, in physical pixels (width, height), for the app to render the preview at. It is
    /// filed in the pass that drew the preview and taken once: `None` until the next pass that draws it, and while the
    /// preview shows a message or a paper with no area.
    pub fn take_paper_px(&mut self) -> Option<[u32; 2]> {
        self.paper_px.take()
    }

    /// Asks for a printer list again on the next pass, as Refresh does: the list the app sent was not the system's
    /// (its spooler was busy).
    pub fn request_refresh(&mut self) {
        self.refresh = true;
    }

    /// Takes the printer list the app sends; `false` while a discovery or a job runs.
    pub fn listen(&mut self, printers: Receiver<Vec<Printer>>) -> bool {
        self.state.listen(printers)
    }

    /// This pass's layout, from the app; `None` shows the dialog without a preview, and the message in its place.
    pub fn set_sheet(&mut self, sheet: impl Into<Option<PrintSheet>>) {
        self.sheet = sheet.into();
    }

    /// The image box drags since the last call.
    pub fn take_moves(&mut self) -> EditEvents<egui::Pos2> {
        std::mem::take(&mut self.moves).into_iter().collect()
    }

    /// The sections' values, for the app to read and write.
    pub fn fields_mut(&mut self) -> &mut DialogFields {
        &mut self.fields
    }

    /// The colour, Browse and eyedropper requests the sections filed, and where the app answers them.
    pub fn requests_mut(&mut self) -> &mut HostRequests {
        &mut self.requests
    }

    /// The dialog's arrangement.
    #[must_use]
    pub fn layout(mut self, layout: PrintLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Replaces the rows above the sections.
    pub fn set_header(&mut self, header: Vec<Param>) {
        self.header = header;
    }

    /// Replaces the app's sections.
    pub fn set_sections(&mut self, sections: Vec<PrintSection>) {
        self.sections = sections;
    }

    /// The printer state.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// The printer state, for the app to change.
    pub fn state_mut(&mut self) -> &mut State {
        &mut self.state
    }

    /// The printer-driver controls the panel offers.
    pub fn set_driver(&mut self, driver: DriverControls) {
        self.driver = driver;
    }

    /// Whether the layout sets two-sided printing, leaving out the Two-sided row.
    pub fn set_duplex_by_layout(&mut self, on: bool) {
        self.duplex_by_layout = on;
    }

    /// The pager under the sheet preview in the `Document` layout.
    pub fn set_preview_pager(&mut self, pager: Option<PanePager>) {
        self.preview_pager = pager;
    }

    /// Whether the printer list searches a long fleet ([`PrintPanel::printer_search`]).
    pub fn set_printer_search(&mut self, on: bool) {
        self.printer_search = on;
    }

    /// Whether the dialog opens with the focus on the printer list instead of the first text or number field.
    #[must_use]
    pub fn opens_on_printer(mut self, on: bool) -> Self {
        self.opens_on_printer = on;
        self
    }

    /// Whether the dialog shows in an OS window of its own ([`PrintDialog::own_window`]).
    #[must_use]
    pub fn own_window(mut self, on: bool) -> Self {
        self.own_window = on;
        self
    }

    /// Whether the user can resize the dialog ([`PrintDialog::resizable`]).
    #[must_use]
    pub fn resizable(mut self, on: bool) -> Self {
        self.resizable = on;
        self
    }

    /// The pager press since the last call.
    pub fn take_preview_step(&mut self) -> Option<PagerStep> {
        self.requests.take_preview_step()
    }

    /// The id of the section button pressed since the last call.
    pub fn take_action(&mut self) -> Option<String> {
        self.requests.take_action()
    }

    /// The destination the user picked in the panel, or a `set_json_field("printer", ..)` write, once; `State::poll`'s
    /// replacement of an unlisted name is not reported.
    pub fn take_printer_chosen(&mut self) -> Option<Destination> {
        self.printer_chosen.take()
    }

    /// Withdraws a waiting answer and enables Done again. The dialog keeps its values and shows no refusal.
    /// Print is enabled when a job can start.
    pub fn release_ok(&mut self) {
        self.held.withdraw();
    }

    /// The dialog holds OK until the app answers it with `answer_ok`.
    #[must_use]
    pub fn held_ok(mut self) -> Self {
        self.hold = true;
        self
    }

    /// Holds OK until the app answers it with `answer_ok`.
    pub fn hold_ok(&mut self) {
        self.hold = true;
    }

    /// The held OK's answer when OK was pressed, once.
    pub fn take_ok(&mut self) -> Option<PrintAnswer> {
        self.held.take()
    }

    /// Answers the held OK: `Ok` closes the dialog, `Err` keeps it open and shows the refusal. Without a held OK it does
    /// nothing.
    pub fn answer_ok(&mut self, answer: Result<(), Label>) {
        if self.held.answer(answer)
            && let Some((reason, _)) = self.held.refusal()
        {
            log::warn!("Print dialog refused the request: {}", reason.as_str());
        }
    }

    /// The answer of the dialog as it stands.
    fn answer(&self, finish: PrintFinish) -> PrintAnswer {
        PrintAnswer { finish, settings: self.state.settings.clone(), fields: self.fields.clone() }
    }

    /// Whether the dialog's OK can answer now: a job can start, or in the editor the name can be saved.
    fn can_answer(&self) -> bool {
        match self.mode {
            PrintMode::Print => self.state.ready(),
            PrintMode::Settings => true,
            PrintMode::PresetEditor => usable_name(&self.preset_name, self.check_name.as_ref().and_then(|check| check(&self.preset_name))),
        }
    }

    /// Answers with `finish`: the answer itself, or none while the host holds OK and takes it from `take_ok`.
    fn conclude(&mut self, finish: PrintFinish) -> Option<PrintAnswer> {
        let answer = self.answer(finish);
        if self.hold {
            self.held.file(answer);
            None
        } else {
            Some(answer)
        }
    }

    /// Lists what the dialog has beside the app's rows and [`PrintMode::Settings`] does not show: the settings no app's row shows, the sheet, the view and the preset.
    fn list_print_keys(&self, map: &mut serde_json::Map<String, serde_json::Value>) {
        let settings = &self.state.settings;
        let printer = match &settings.destination {
            Destination::Printer(name) => name.clone().into(),
            Destination::File => serde_json::Value::Null,
        };
        map.insert("printer".to_owned(), printer);
        for (key, value) in [
            ("copies", settings.copies.into()),
            ("duplex", duplex_json(settings.duplex)),
            ("grayscale", settings.grayscale.into()),
            ("collate", settings.collate.into()),
        ] {
            if row_of_setting(self.layout, &self.sections, &self.header, key).is_none() {
                map.insert(key.to_owned(), value);
            }
        }
        if let Some(pager) = &self.preview_pager {
            map.insert("sheet".to_owned(), pager.shown.into());
            map.insert("sheets".to_owned(), pager.count.into());
        } else {
            map.insert("sheet".to_owned(), self.sheet_index.into());
        }
        if let Some(view) = self.preview_view.filter(|_| self.mode == PrintMode::Print) {
            map.insert("previewView".to_owned(), view.key().into());
        }
        let held = self.presets.as_ref().and_then(|presets| presets.held.clone());
        map.insert("preset".to_owned(), held.map_or(serde_json::Value::Null, Into::into));
    }

    /// Sets `field` in [`PrintMode::Settings`], as an edit of the user's, through the row that [owns it](Param::owns_field):
    /// of several, one that [keeps](Param::keeps_value) a value before read-only text, then one that is visible
    /// and enabled by its own conditions, then one with that key or unit key before one that has it as a companion or
    /// picked colour, then the first.
    /// Without one it is refused: as inactive when it names something the mode does not show, else as unknown.
    fn set_settings_row(&mut self, field: &str, value: serde_json::Value) -> Result<(), String> {
        let rows = rows_of_settings(self.layout, &self.sections, &self.header).flat_map(|params| params.iter().map(move |row| (params, row)));
        let found = rows.filter(|(_, row)| row.owns_field(field)).min_by_key(|(_, row)| {
            let takes_input = row.visible(&self.fields) && row.enabled(&self.fields);
            let by_key = row.key == field || row.unit_key() == Some(field);
            (!row.keeps_value(field), !takes_input, !by_key)
        });
        let Some((params, row)) = found else {
            let missing = if HIDDEN_KEYS.contains(&field) { FieldRefusal::Inactive } else { FieldRefusal::Unknown };
            return Err(missing.message(field));
        };
        // The setter takes the first row that owns the field, so it gets this one alone; what the write changed in the
        // rows beside it is reported from the whole list.
        let before = self.fields.clone();
        set_param_field(std::slice::from_ref(row), &mut self.fields, field, value)?;
        self.requests.request_set(params, &before, &self.fields);
        self.requests.request_named([field.to_owned()]);
        Ok(())
    }

    /// The title of the shown section: the one named, else the first.
    fn shown_section(&self) -> Option<&str> {
        let named = self.sections.iter().map(|section| section.title.as_str()).find(|title| *title == self.section);
        named.or_else(|| self.sections.first().map(|section| section.title.as_str()))
    }
}

impl HoldsOk for HostedPrint {
    type Answer = PrintAnswer;

    fn held_ok(self) -> Self {
        HostedPrint::held_ok(self)
    }

    fn take_ok(&mut self) -> Option<PrintAnswer> {
        HostedPrint::take_ok(self)
    }

    fn answer_ok(&mut self, answer: Result<(), Label>) {
        HostedPrint::answer_ok(self, answer);
    }
}

/// The automation name of a duplex mode.
fn duplex_json(duplex: Option<Duplex>) -> serde_json::Value {
    match duplex {
        None => serde_json::Value::Null,
        Some(Duplex::Off) => "off".into(),
        Some(Duplex::LongEdge) => "long_edge".into(),
        Some(Duplex::ShortEdge) => "short_edge".into(),
    }
}

/// The duplex mode an automation value names; `None` when it names none.
fn duplex_from_json(value: &serde_json::Value) -> Option<Option<Duplex>> {
    match value {
        serde_json::Value::Null => Some(None),
        serde_json::Value::String(name) => match name.as_str() {
            "off" => Some(Some(Duplex::Off)),
            "long_edge" => Some(Some(Duplex::LongEdge)),
            "short_edge" => Some(Some(Duplex::ShortEdge)),
            _ => None,
        },
        _ => None,
    }
}

impl StackDialog for HostedPrint {
    type Result = PrintAnswer;

    fn id(&self) -> DialogId {
        self.id
    }

    /// Polls the state, shows the dialog over the sheet the app set (the message without one), and keeps the drags, the
    /// Refresh, pager, Setup and button presses, the preset events, the destination picked and the sections' requests
    /// for the app.
    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<PrintAnswer>> {
        self.state.poll(ui.ctx());
        // A measuring run takes nothing: the real run of the pass does.
        let measuring = craft_ui::runtime::measure::active(ui.ctx());
        let answers = if measuring { Vec::new() } else { self.requests.take_answers() };
        let frame = ui.ctx().cumulative_frame_nr();
        if !measuring && self.focus_field.as_ref().is_some_and(|asked| asked.frame.is_some_and(|shown| shown != frame)) {
            self.focus_field = None;
        }
        let focus = self.focus_field.as_ref().filter(|_| !measuring).map(|asked| asked.key.clone());
        let finish_held = self.held.is_accepted();
        let ok_waits = self.held.is_waiting();
        // The settings alone need no printer.
        let ready = (self.mode == PrintMode::Settings || self.state.ready()) && self.settings_valid && !ok_waits;
        let (busy, discovering) = (self.state.busy(), self.state.discovering());
        let refusal = self.held.refusal().map(|(reason, refused)| (reason.clone(), refused.settings.clone(), refused.fields.clone()));
        let mut dialog = PrintDialog::new(Bind::bound(&mut self.state.settings), &self.state.printers, Bind::bound(&mut self.fields))
            .sections(&self.sections)
            .busy(busy)
            .discovering(discovering)
            .ready(ready)
            .answers(answers)
            .layout(self.layout)
            .mode(self.mode)
            .header(&self.header)
            .field_refusals(&self.field_refusals)
            .driver(self.driver)
            .duplex_by_layout(self.duplex_by_layout)
            .printer_search(self.printer_search)
            .opens_on_printer(self.opens_on_printer)
            .own_window(self.own_window)
            .resizable(self.resizable)
            .hold_ok(self.hold)
            .ok_waits(ok_waits)
            .finish_held(finish_held)
            .sheet_index(Bind::bound(&mut self.sheet_index))
            .section(Bind::bound(&mut self.section))
            .preset_name(Bind::bound(&mut self.preset_name));
        if let Some(sheet) = &self.sheet {
            dialog = dialog.sheet(sheet);
        }
        if let Some(key) = &focus {
            dialog = dialog.focus_field(key);
        }
        if let Some(view) = &mut self.preview_view {
            dialog = dialog.preview_view(Bind::bound(view));
        }
        if let Some(page) = self.page {
            dialog = dialog.page(page);
        }
        if let Some(message) = &self.message {
            dialog = dialog.message(message.clone());
        }
        if let Some(title) = &self.title {
            dialog = dialog.title(title.clone());
        }
        if let Some(pager) = self.preview_pager.clone() {
            dialog = dialog.preview_pager(pager);
        }
        if let Some(refusal) = refusal {
            dialog = dialog.refusal(refusal);
        }
        if let Some(held) = &self.presets {
            let presets = PrintPresets::new(&held.rows, held.held.clone(), &held.built_in);
            dialog = dialog.presets(presets.overridable(&self.overridable_presets).define(self.define_presets));
        }
        if let Some(check) = &self.check_name {
            dialog = dialog.check_name(move |name| check(name));
        }
        let shown = dialog.show(ui);
        let PrintDialogOutput {
            closed,
            finish,
            moved,
            refresh,
            settings_clicked,
            paper_px,
            requests,
            presets,
            setup,
            turned,
            printer_chosen,
            held,
            rows_shown,
            ..
        } = shown;
        if let Some(asked) = self.focus_field.as_mut().filter(|_| rows_shown) {
            asked.frame.get_or_insert(frame);
        }
        self.moves.extend(moved);
        if paper_px.is_some() {
            self.paper_px = paper_px;
        }
        self.refresh |= refresh;
        self.setup |= setup;
        self.preset_events.extend(presets);
        self.settings_clicked |= settings_clicked;
        self.turned = turned.or(self.turned);
        if printer_chosen.is_some() {
            self.printer_chosen = printer_chosen;
        }
        if self.held.refusal().is_some_and(|(_, refused)| refused.settings != self.state.settings || refused.fields != self.fields) {
            self.held.clear_refusal();
        }
        if held {
            self.held.file(self.answer(self.mode.accepts_as()));
        }
        self.requests.extend(requests);
        match (finish, closed) {
            (_, Some(CloseReason::Activated)) if finish_held => Some(self.held.finish().map_or(DialogResult::Cancel, DialogResult::Ok)),
            (Some(PrintFinish::Done), Some(_)) if self.hold => Some(DialogResult::Cancel),
            // A held dialog files Done for the app, as `choice: "done"` does, and closes once the app accepts it.
            (Some(PrintFinish::Done), _) if self.hold => {
                if !self.held.is_waiting() {
                    self.held.file(self.answer(PrintFinish::Done));
                }
                None
            }
            (Some(finish), _) => Some(DialogResult::Ok(self.answer(finish))),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirms_accepted(&self) -> bool {
        true
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    /// Answers Done after `choice: "done"`, else as the OK button does ([`PrintMode::Settings`] answers Done): none while
    /// a job cannot start (in the preset editor, while the name cannot be saved). A held dialog files the answer for the
    /// app, as its button does, and answers none; once the app accepted the held answer, it answers that.
    fn confirm(&mut self, _: &egui::Context) -> Option<PrintAnswer> {
        if self.held.is_accepted() {
            return self.held.finish();
        }
        if self.held.is_waiting() {
            return None;
        }
        let finish = if std::mem::take(&mut self.done_chosen) {
            PrintFinish::Done
        } else if self.settings_valid && self.can_answer() {
            self.mode.accepts_as()
        } else {
            return None;
        };
        self.conclude(finish)
    }

    /// The `Settings` keys (`printer`, `copies`, `duplex`, `grayscale`, `collate`), each section parameter's value as
    /// [`DialogFields`] serializes it, and the dialog's own: `section` (the shown section), `sheet`, `sheets`, `notes`,
    /// `preset` (the held preset), `previewView` while the dialog shows the control over the views and, in the preset
    /// editor, `name`. A `Settings` key an app's row shows in the sections layout lists the row's value.
    /// [`PrintMode::Settings`] lists `section`, `notes` and the values its rows keep, the sections' and, with
    /// [`PrintLayout::Sections`], the header's: it shows none of the others, and a value no row keeps any more is not listed.
    /// In every mode the value of a row its conditions hide stays listed, as it stays in the answer. Setting it is refused,
    /// unless in [`PrintMode::Settings`] another row that takes input owns it.
    fn json_fields(&self) -> Option<serde_json::Value> {
        let mut map = match serde_json::to_value(&self.fields).ok()? {
            serde_json::Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        if self.mode == PrintMode::Settings {
            map.retain(|key, _| rows_of_settings(self.layout, &self.sections, &self.header).flatten().any(|param| param.keeps_value(key)));
        } else {
            self.list_print_keys(&mut map);
        }
        map.insert("section".to_owned(), self.shown_section().map_or(serde_json::Value::Null, Into::into));
        if self.mode == PrintMode::PresetEditor {
            map.insert("name".to_owned(), self.preset_name.clone().into());
        }
        let notes = self.sections.iter().flat_map(|section| &section.params);
        let notes = notes.filter(|param| matches!(param.kind, ParamKind::ReadOnlyText { .. }) && param.visible(&self.fields));
        map.insert("notes".to_owned(), notes.map(|param| serde_json::Value::from(param.key.clone())).collect());
        if let Some(form) = &self.json_form {
            form(&self.fields, &mut map);
        }
        Some(serde_json::Value::Object(map))
    }

    /// Sets a `Settings` key, the dialog's own (`section`, `sheet`, `previewView`, `name`, `preset`, and `choice` =
    /// `"done"`), or a section parameter through the shared parameter-field rule. A `Settings` key an app's row shows in
    /// the sections layout sets the row. `printer` takes a listed printer's name, or `null` for Save as PDF where the
    /// layout offers it; the write is a choice the app takes with
    /// [`take_printer_chosen`](HostedPrint::take_printer_chosen). A section parameter's set is recorded as an edit of its
    /// row, as the user's is ([`HostRequests::set_field`]).
    /// [`PrintMode::Settings`] takes the fields its rows [own](Param::owns_field) and `section`, and nothing else; the header
    /// rows and `section` with [`PrintLayout::Sections`] only. `section` and `notes` are the dialog's in every mode, so no
    /// row should have them as its key. The preset editor takes no `previewView`: it shows none.
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        // The mode shows the app's rows and the list of sections only.
        if self.mode == PrintMode::Settings && field != "section" {
            return self.set_settings_row(field, value);
        }
        if let Some(params) = row_of_setting(self.layout, &self.sections, &self.header, field) {
            return set_param_field(params, &mut self.fields, field, value);
        }
        match field {
            "printer" => {
                let destination = match &value {
                    serde_json::Value::Null if self.layout == PrintLayout::Document => Some(Destination::File),
                    serde_json::Value::String(name) if self.state.printers.iter().any(|printer| printer.name == *name) => {
                        Some(Destination::Printer(name.clone()))
                    }
                    _ => None,
                };
                let destination = destination.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                self.state.settings.destination = destination.clone();
                self.printer_chosen = Some(destination);
            }
            "copies" => {
                let copies = value.as_u64().and_then(|copies| u32::try_from(copies).ok()).filter(|copies| (1..=MOST_COPIES).contains(copies));
                self.state.settings.copies = copies.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
            }
            "duplex" => self.state.settings.duplex = duplex_from_json(&value).ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?,
            "grayscale" => self.state.settings.grayscale = value.as_bool().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?,
            "collate" => self.state.settings.collate = value.as_bool().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?,
            "choice" => {
                if self.mode != PrintMode::Print {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                if value.as_str() != Some("done") {
                    return Err(FieldRefusal::Rejects(&value).message(field));
                }
                self.done_chosen = true;
            }
            "section" => {
                if self.layout != PrintLayout::Sections {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                let title = value.as_str().filter(|title| self.sections.iter().any(|section| section.title.as_str() == *title));
                self.section = title.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?.to_owned();
            }
            "sheet" => {
                let count = self.sheet.as_ref().map(|sheet| sheet.count).filter(|count| *count > 0);
                let count = count.ok_or_else(|| FieldRefusal::Inactive.message(field))?;
                let index = value.as_u64().and_then(|index| usize::try_from(index).ok());
                self.sheet_index = index.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?.min(count - 1);
            }
            "previewView" if self.preview_view.is_some() => {
                if self.mode != PrintMode::Print {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                let view = value.as_str().and_then(PrintPreviewView::from_key);
                self.preview_view = Some(view.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?);
            }
            "name" => {
                if self.mode != PrintMode::PresetEditor {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                self.preset_name = value.as_str().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?.to_owned();
            }
            "preset" => {
                // A row's key, else its name in any case ("proofs" applies the saved "Proofs").
                let rows =
                    self.presets.as_ref().map(|presets| presets.rows.iter().filter(|row| !row.is_group()).collect::<Vec<_>>()).unwrap_or_default();
                let key = value.as_str().and_then(|name| {
                    rows.iter()
                        .find(|row| row.key == name)
                        .or_else(|| rows.iter().find(|row| row.label.eq_ignore_ascii_case(name)))
                        .map(|row| row.key.clone())
                });
                let key = key.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                self.preset_events.push(NamedPresetEvent::Apply(key));
            }
            _ => {
                let section =
                    self.sections.iter().find(|section| section.params.iter().any(|param| param.key == field || param.unit_key() == Some(field)));
                let section = section.ok_or_else(|| FieldRefusal::Unknown.message(field))?;
                return self.requests.set_field(&section.params, &mut self.fields, field, value);
            }
        }
        Ok(())
    }
}
