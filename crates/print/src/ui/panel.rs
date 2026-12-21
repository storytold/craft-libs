//! `PrintPanel`: the destination, copies, collate, grayscale and two-sided choices of one print job.

use super::{Destination, Duplex, Printer, Settings, shown_names};
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, Entry, FieldLayout, Held, LabelScheme, LeastWidth, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::text::NumberField;
use egui::{Id, Response, Ui};
use std::cell::RefCell;

/// The most copies one job may ask for.
pub(super) const MOST_COPIES: u32 = 999;

craft_ui::words! {
    /// The words of the print panel.
    pub struct PrintWords {
        title: "printPanel.title" = "Print settings";
        printer: "printPanel.printer" = "Printer";
        select_printer: "printPanel.selectPrinter" = "Select a printer";
        refresh: "printPanel.refresh" = "Refresh";
        copies: "printPanel.copies" = "Copies";
        printer_default: "printPanel.printerDefault" = "Printer default";
        duplex: "printPanel.duplex" = "Two-sided";
        one_sided: "printPanel.oneSided" = "One-sided";
        long_edge: "printPanel.longEdge" = "Long edge";
        short_edge: "printPanel.shortEdge" = "Short edge";
        grayscale: "printPanel.grayscale" = "Grayscale";
        print_in_grayscale: "printPanel.printInGrayscale" = "Print in grayscale";
        print_settings: "printPanel.printSettings" = "Print Settings…";
        orientation: "printPanel.orientation" = "Orientation";
        portrait: "printPanel.portrait" = "Portrait";
        landscape: "printPanel.landscape" = "Landscape";
        page_in_driver: "printPanel.pageInDriver" = "set in Print Settings…";
        setup: "printPanel.setup" = "Setup…";
        collate: "printPanel.collate" = "Collate";
        properties: "printPanel.properties" = "Properties…";
        save_as_pdf: "printPanel.saveAsPdf" = "Save as PDF";
        default_mark: "printPanel.defaultMark" = "(default)";
        finding: "printPanel.finding" = "Finding printers…";
        search_printers: "printPanel.searchPrinters" = "Search printers";
        no_printers_match: "printPanel.noPrintersMatch" = "No printers match.";
        printer_help: "printPanel.printerHelp" = "Choose the printer that receives this job.";
        refresh_help: "printPanel.refreshHelp" = "Look for available printers again.";
        copies_help: "printPanel.copiesHelp" = "Set how many copies of the document to print.";
        collate_help: "printPanel.collateHelp" = "Keep the pages of each copy together.";
        grayscale_help: "printPanel.grayscaleHelp" = "Print the document without color.";
        duplex_help: "printPanel.duplexHelp" = "Choose whether and how the sheet is printed on both sides.";
        driver_help: "printPanel.driverHelp" = "Open the selected printer's own settings.";
        portrait_help: "printPanel.portraitHelp" = "Place the shorter paper edge across the top.";
        landscape_help: "printPanel.landscapeHelp" = "Place the longer paper edge across the top.";
    }
}

fn explained<T: craft_ui::contract::Props>(control: T, descriptions: bool, help: &Label) -> T {
    if descriptions { control.tooltip(help.clone()) } else { control }
}

#[derive(Default)]
struct ControlHelp {
    hovered: Option<(Id, Label)>,
    focused: Option<(Id, Label)>,
}

fn note_help<T: Outcome>(shown: &T, descriptions: bool, text: &Label, help: &RefCell<ControlHelp>) {
    let response = shown.response();
    if !descriptions || craft_ui::runtime::measure::active(&response.ctx) {
        return;
    }
    if response.contains_pointer() {
        help.borrow_mut().hovered = Some((response.id, text.clone()));
    }
    if craft_ui::runtime::focus::is_focused(&response.ctx, response.id) {
        help.borrow_mut().focused = Some((response.id, text.clone()));
    }
}

/// Which printer-driver controls the panel offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DriverControls {
    /// None.
    #[default]
    None,
    /// Properties… after Refresh; its press is `settings_clicked`.
    Properties,
    /// Print Settings…, Portrait and Landscape and the page line.
    Page,
}

/// Which destinations the printer list offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Destinations {
    /// The printers only.
    #[default]
    Printers,
    /// The printers, then Save as PDF at the end of the list.
    PrintersAndFile,
}

/// What the print panel reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PrintPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// The Refresh button was pressed this pass: the caller starts printer discovery again.
    pub refresh: bool,
    /// A destination was chosen this pass: the printer, or Save as PDF. The caller takes the paper from the new
    /// printer's driver.
    pub printer_chosen: Option<Destination>,
    /// Print Settings… or Properties… was pressed this pass: the caller opens the driver's own dialog.
    pub settings_clicked: bool,
    /// Portrait (`false`) or Landscape (`true`) was pressed this pass: the caller turns the driver settings.
    pub turned: Option<bool>,
    /// The hovered control and its help, only when descriptions are enabled.
    pub hovered_help: Option<(Id, Label)>,
    pub(super) focused_help: Option<(Id, Label)>,
}

impl Outcome for PrintPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Which controls the print panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrintPanelLayout {
    /// Printer, copies, two-sided mode and grayscale.
    #[default]
    Full,
    /// The printer choice and its Refresh and Print Settings… buttons only.
    PrinterOnly,
    /// Every control in two columns: Printer; the host's rows ([`PrintPanel::host_rows`]) and Copies, with Collate
    /// and Grayscale in a column beside them; Two-sided. Refresh and Properties… stand in a column at the end edge.
    Columns,
}

/// The destination choice with a Refresh button, the number of copies, collation, the grayscale option and the
/// two-sided mode of one print job, over the job's [`Settings`].
///
/// - The list shows each printer's label, or its name, the default marked, and edits [`Settings::destination`]; with
///   `Destinations::PrintersAndFile`, Save as PDF follows the printers.
/// - Refresh is disabled while printers are being found, and the whole panel while a job runs.
/// - Copies, Collate and Grayscale share one row. Copies step with the arrow keys, by ten with Shift.
/// - While the chosen printer has its own dialog ([`Printer::own_dialog`]), Copies, Collate, Grayscale and Two-sided
///   are disabled and its note shows under them.
/// - `DriverControls::Properties` puts Properties… after Refresh; `DriverControls::Page` shows Print Settings…,
///   Portrait/Landscape and the page line with `page` and `page_error`, which the caller keeps. Their presses go into
///   the output.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct PrintPanel<'a> {
    settings: Bind<'a, Settings>,
    /// Exposes control help for a containing dialog's Description area; off by default.
    #[prop]
    descriptions: bool,
    printers: &'a [Printer],
    /// Printers are being found: Refresh is disabled.
    #[prop]
    discovering: bool,
    /// A job is running: the panel is disabled.
    #[prop]
    busy: bool,
    /// Which printer-driver controls are shown: Properties…, or Print Settings… with Portrait and Landscape and the page
    /// line, for a caller that can ask a printer driver for its page.
    #[prop]
    driver: DriverControls,
    /// Which destinations the list offers.
    #[prop]
    destinations: Destinations,
    /// The layout sets two-sided printing: the Two-sided row is left out.
    #[prop]
    duplex_by_layout: bool,
    /// A document dialog's compact rows, as production's: each caption stands at the row start with its control right
    /// after it, Refresh is left out (the printers are found as the dialog opens) and Grayscale reads "Print in
    /// grayscale".
    #[prop]
    inline: bool,
    /// The driver's paper in points, as the caller last took it.
    #[prop(quantity = "paper size the printer driver reports, in points")]
    page: Option<egui::Vec2>,
    /// Why the driver gave no page.
    #[prop]
    page_error: Option<String>,
    /// Which controls the panel shows.
    #[prop]
    layout: PrintPanelLayout,
    /// The printer list is for a long fleet: a "Search printers" field heads it, focused as it opens, and narrows the
    /// printers by their names (case and accents ignored) while Save as PDF stays at the end; typing changes no choice,
    /// only a pick does, and the open list is wide enough for long names (PRINTER_LIST_WIDTH, within the screen).
    #[prop]
    printer_search: bool,
    /// The captions share the label column of the field group around the panel ([`FieldGroup::joined`]).
    #[prop]
    joined: bool,
    /// With `PrintPanelLayout::Columns`, the host's own rows (a paper choice) under the Printer row.
    #[prop]
    host_rows: Option<&'a mut dyn FnMut(&mut Ui)>,
}

/// Print Settings…, Portrait and Landscape and the page line of `DriverControls::Page`; the presses go into
/// `settings_clicked` and `turned`.
fn page_rows(
    ui: &mut Ui,
    words: &PrintWords,
    page: (Option<egui::Vec2>, Option<&str>),
    settings_clicked: &mut bool,
    turned: &mut Option<bool>,
    descriptions: bool,
    help: &RefCell<ControlHelp>,
) {
    let (page, page_error) = page;
    Field::new(words.print_settings.clone()).id_salt("driver").show(ui, |ui, _| {
        let button = explained(Button::new(words.print_settings.clone()).id_salt("print-settings"), descriptions, &words.driver_help).show(ui);
        note_help(&button, descriptions, &words.driver_help, help);
        *settings_clicked |= clicked(&button);
    });
    Field::new(words.orientation.clone()).id_salt("orientation").show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let wide = page.is_some_and(|paper| paper.x > paper.y);
            for (landscape, word) in [(false, &words.portrait), (true, &words.landscape)] {
                let text = if landscape { &words.landscape_help } else { &words.portrait_help };
                let button = explained(Button::new(word.clone()).enabled(wide != landscape).id_salt(word.as_str()), descriptions, text).show(ui);
                note_help(&button, descriptions, text, help);
                if clicked(&button) {
                    *turned = Some(landscape);
                }
            }
        });
        if let Some(paper) = page {
            let mm = |points: f32| points / 72.0 * 25.4;
            let line = format!("{:.0} × {:.0} mm · {}", mm(paper.x), mm(paper.y), words.page_in_driver.as_str());
            Text::new(line).show(ui);
        }
        if let Some(error) = page_error {
            Text::new(error.to_owned()).show(ui);
        }
    });
}

/// How wide a searchable printer list opens, in points: room for a long network queue's name.
pub const PRINTER_LIST_WIDTH: f32 = 430.0;

impl<'a> PrintPanel<'a> {
    /// The panel over `settings`, offering `printers`.
    pub fn new(settings: Bind<'a, Settings>, printers: &'a [Printer]) -> Self {
        PrintPanel {
            settings,
            descriptions: false,
            printers,
            discovering: false,
            busy: false,
            driver: DriverControls::None,
            destinations: Destinations::Printers,
            duplex_by_layout: false,
            inline: false,
            page: None,
            page_error: None,
            layout: PrintPanelLayout::default(),
            printer_search: false,
            joined: false,
            host_rows: None,
        }
    }

    /// Shows the panel.
    pub fn show(self, ui: &mut Ui) -> PrintPanelOutput {
        let PrintPanel {
            settings,
            descriptions,
            printers,
            discovering,
            busy,
            driver,
            destinations,
            duplex_by_layout,
            inline,
            page,
            page_error,
            layout,
            printer_search,
            joined,
            mut host_rows,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<PrintWords>();
        let mut queues: Vec<Entry<Destination>> = printers
            .iter()
            .zip(shown_names(printers))
            .map(|(printer, shown)| {
                let shown = if printer.default { format!("{shown} {}", words.default_mark.as_str()) } else { shown };
                Entry::new(Destination::Printer(printer.name.clone()), shown)
            })
            .collect();
        if destinations == Destinations::PrintersAndFile {
            queues.push(Entry::separator());
            queues.push(Entry::new(Destination::File, words.save_as_pdf.clone()));
        }
        let placeholder = if discovering && printers.is_empty() { &words.finding } else { &words.select_printer };
        let duplexes: [Entry<Option<Duplex>>; 4] = [
            Entry::new(None, words.printer_default.clone()),
            Entry::new(Some(Duplex::Off), words.one_sided.clone()),
            Entry::new(Some(Duplex::LongEdge), words.long_edge.clone()),
            Entry::new(Some(Duplex::ShortEdge), words.short_edge.clone()),
        ];
        let mut held = Held::new(settings);
        let help = RefCell::new(ControlHelp::default());
        let mut refresh = false;
        let mut printer_chosen = None;
        let mut settings_clicked = false;
        let mut turned = None;
        let group = FieldGroup::new(words.title.clone()).joined(joined).enabled(!busy);
        let group = if inline { group.labels(LabelScheme::Inline) } else { group };
        // The printer list: a pick other than the shown printer is reported as chosen.
        let pick_printer = |ui: &mut Ui, now: &mut Settings, chosen: &mut Option<Destination>| {
            let select =
                Select::new(words.printer.clone(), Bind::given(now.destination.clone()), &queues).placeholder(placeholder.clone()).id_salt("queue");
            let select = if printer_search {
                select
                    .searchable()
                    .search_label(words.search_printers.clone())
                    .no_matches(words.no_printers_match.clone())
                    .search_kept(|destination: &Destination| *destination == Destination::File)
                    .list_width(PRINTER_LIST_WIDTH)
            } else {
                select
            };
            let shown = explained(select, descriptions, &words.printer_help).show(ui);
            note_help(&shown, descriptions, &words.printer_help, &help);
            if let Some(destination) = shown.value() {
                if *destination != now.destination {
                    *chosen = Some(destination.clone());
                }
                now.destination.clone_from(destination);
            }
        };
        let mut shown = group.show(ui, |ui, cx| {
            let before = held.read(cx)?;
            let mut now = before.clone();
            if layout == PrintPanelLayout::Columns {
                Row::new().show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        Field::new(words.printer.clone()).id_salt("printer").show(ui, |ui, _| pick_printer(ui, &mut now, &mut printer_chosen));
                        // After the pick, so the job controls and the note describe the same printer.
                        let free = own_dialog(printers, &now.destination).is_none();
                        Row::new().show(ui, |ui, _| {
                            Stack::new().show(ui, |ui, _| {
                                if let Some(rows) = host_rows.as_mut() {
                                    rows(ui);
                                }
                                Field::new(words.copies.clone()).id_salt("copies").show(ui, |ui, _| {
                                    let copies =
                                        explained(copies_field(&words.copies, now.copies).enabled(free), descriptions, &words.copies_help).show(ui);
                                    note_help(&copies, descriptions, &words.copies_help, &help);
                                    if let Some(copies) = copies.value().copied().flatten() {
                                        now.copies = (copies.round() as u32).clamp(1, MOST_COPIES);
                                    }
                                });
                            });
                            Stack::new().show(ui, |ui, _| {
                                let collate = explained(
                                    Checkbox::new(Bind::given(now.collate)).label(words.collate.clone()).enabled(free).id_salt("collate"),
                                    descriptions,
                                    &words.collate_help,
                                )
                                .show(ui);
                                note_help(&collate, descriptions, &words.collate_help, &help);
                                if let Some(on) = collate.value().copied() {
                                    now.collate = on;
                                }
                                let grayscale = explained(
                                    Checkbox::new(Bind::given(now.grayscale)).label(words.grayscale.clone()).enabled(free).id_salt("grayscale"),
                                    descriptions,
                                    &words.grayscale_help,
                                )
                                .show(ui);
                                note_help(&grayscale, descriptions, &words.grayscale_help, &help);
                                if let Some(on) = grayscale.value().copied() {
                                    now.grayscale = on;
                                }
                            });
                        });
                        if !duplex_by_layout {
                            Field::new(words.duplex.clone()).id_salt("duplex").show(ui, |ui, _| {
                                let picked = explained(
                                    Select::new(words.duplex.clone(), Bind::given(now.duplex), &duplexes).enabled(free).id_salt("duplex"),
                                    descriptions,
                                    &words.duplex_help,
                                )
                                .show(ui);
                                note_help(&picked, descriptions, &words.duplex_help, &help);
                                if let Some(duplex) = picked.value().copied() {
                                    now.duplex = duplex;
                                }
                            });
                        }
                        if let Some(note) = own_dialog(printers, &now.destination) {
                            Text::new(note).shade(Shade::Muted).show(ui);
                        }
                    });
                    Stack::new().least_width(LeastWidth::DialogSideButton).show(ui, |ui, _| {
                        if !inline {
                            let button = explained(
                                Button::new(words.refresh.clone()).enabled(!discovering).sizing(Sizing::FillWidth).id_salt("refresh"),
                                descriptions,
                                &words.refresh_help,
                            )
                            .show(ui);
                            note_help(&button, descriptions, &words.refresh_help, &help);
                            refresh |= clicked(&button);
                        }
                        if driver == DriverControls::Properties {
                            let queue = matches!(&now.destination, Destination::Printer(name) if !name.is_empty());
                            let button = explained(
                                Button::new(words.properties.clone()).enabled(queue).sizing(Sizing::FillWidth).id_salt("properties"),
                                descriptions,
                                &words.driver_help,
                            )
                            .show(ui);
                            note_help(&button, descriptions, &words.driver_help, &help);
                            settings_clicked |= clicked(&button);
                        }
                    });
                });
                if driver == DriverControls::Page {
                    page_rows(ui, &words, (page, page_error.as_deref()), &mut settings_clicked, &mut turned, descriptions, &help);
                }
                return (now != before).then_some((before, now));
            }
            Field::new(words.printer.clone()).id_salt("printer").show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    pick_printer(ui, &mut now, &mut printer_chosen);
                    if !inline {
                        let button =
                            explained(Button::new(words.refresh.clone()).enabled(!discovering).id_salt("refresh"), descriptions, &words.refresh_help)
                                .show(ui);
                        note_help(&button, descriptions, &words.refresh_help, &help);
                        refresh |= clicked(&button);
                    }
                    if driver == DriverControls::Properties {
                        let queue = matches!(&now.destination, Destination::Printer(name) if !name.is_empty());
                        let button =
                            explained(Button::new(words.properties.clone()).enabled(queue).id_salt("properties"), descriptions, &words.driver_help)
                                .show(ui);
                        note_help(&button, descriptions, &words.driver_help, &help);
                        settings_clicked |= clicked(&button);
                    }
                    if layout == PrintPanelLayout::PrinterOnly && driver == DriverControls::Page {
                        let button = explained(Button::new(words.setup.clone()).id_salt("setup"), descriptions, &words.driver_help).show(ui);
                        note_help(&button, descriptions, &words.driver_help, &help);
                        settings_clicked |= clicked(&button);
                    }
                });
            });
            if layout == PrintPanelLayout::PrinterOnly {
                return (now != before).then_some((before, now));
            }
            // The chosen printer's own dialog decides the job controls: they show the settings, disabled, with its note.
            let own_dialog = own_dialog(printers, &now.destination);
            let free = own_dialog.is_none();
            Field::new(words.copies.clone()).id_salt("copies").show(ui, |ui, _| {
                Row::new().show(ui, |ui, cx| {
                    let copies = explained(copies_field(&words.copies, now.copies).enabled(free), descriptions, &words.copies_help).show(ui);
                    note_help(&copies, descriptions, &words.copies_help, &help);
                    if let Some(copies) = copies.value().copied().flatten() {
                        now.copies = (copies.round() as u32).clamp(1, MOST_COPIES);
                    }
                    // The Field's label names the copies field, so each check box shows its own text through the label step.
                    let after = SideLabel::new().layout(FieldLayout::After);
                    let collate = cx.labelled(
                        ui,
                        "collate",
                        words.collate.clone(),
                        after.clone(),
                        explained(Checkbox::new(Bind::given(now.collate)).enabled(free), descriptions, &words.collate_help),
                    );
                    note_help(&collate, descriptions, &words.collate_help, &help);
                    if let Some(on) = collate.value().copied() {
                        now.collate = on;
                    }
                    let grayscale = cx.labelled(
                        ui,
                        "grayscale",
                        if inline { words.print_in_grayscale.clone() } else { words.grayscale.clone() },
                        after,
                        explained(Checkbox::new(Bind::given(now.grayscale)).enabled(free), descriptions, &words.grayscale_help),
                    );
                    note_help(&grayscale, descriptions, &words.grayscale_help, &help);
                    if let Some(on) = grayscale.value().copied() {
                        now.grayscale = on;
                    }
                });
            });
            if !duplex_by_layout {
                Field::new(words.duplex.clone()).id_salt("duplex").show(ui, |ui, _| {
                    let picked = explained(
                        Select::new(words.duplex.clone(), Bind::given(now.duplex), &duplexes).enabled(free).id_salt("duplex"),
                        descriptions,
                        &words.duplex_help,
                    )
                    .show(ui);
                    note_help(&picked, descriptions, &words.duplex_help, &help);
                    if let Some(duplex) = picked.value().copied() {
                        now.duplex = duplex;
                    }
                });
            }
            if let Some(note) = own_dialog {
                Text::new(note).shade(Shade::Muted).show(ui);
            }
            if driver == DriverControls::Page {
                page_rows(ui, &words, (page, page_error.as_deref()), &mut settings_clicked, &mut turned, descriptions, &help);
            }
            (now != before).then_some((before, now))
        });
        // Once per pass, after the real run: the edit the body decided is written.
        shown.settle(|cx, edit| {
            if let Some((before, now)) = edit.take() {
                held.write(cx, &before, now, words.title.as_str());
            }
        });
        let ControlHelp { hovered, focused } = help.into_inner();
        PrintPanelOutput { response: shown.output, refresh, printer_chosen, settings_clicked, turned, hovered_help: hovered, focused_help: focused }
    }
}

/// The note of `destination`'s own dialog, when that dialog decides the job controls.
fn own_dialog(printers: &[Printer], destination: &Destination) -> Option<String> {
    match destination {
        Destination::Printer(name) => printers.iter().find(|printer| printer.name == *name).and_then(|printer| printer.own_dialog.clone()),
        Destination::File => None,
    }
}

/// The whole-number copies field.
fn copies_field(name: &Label, copies: u32) -> NumberField<'static> {
    NumberField::new(name.clone(), Bind::given(Some(f64::from(copies)))).step(1.0).range(1.0..=f64::from(MOST_COPIES)).commit_decimals(0)
}
