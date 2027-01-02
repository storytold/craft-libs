//! A drawn job settled with a stand-in driver and sent into a stand-in spooler job.

use super::*;
use crate::DriverSettings;
use crate::submission::NativeStatus;
use crate::windows_route::{COLOR_MODE_KEPT, COLOR_UNKNOWN, GREY_PAGES_COLOR_UNKNOWN, PAGES_IN_COLOR};
use craft_ui::testing::trial;

const LETTER: (f64, f64) = (612.0, 792.0);

/// A PDF whose pages have these sizes.
fn pdf(pages: &[(f64, f64)]) -> Vec<u8> {
    pdf_with(pages, "")
}

/// The same with `entries` in every page's dictionary.
fn pdf_with(pages: &[(f64, f64)], entries: &str) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 3 + i)).collect();
    let mut objects =
        vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned(), format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len())];
    objects.extend(pages.iter().map(|(w, h)| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << >> {entries} >>")));
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", offsets.len() + 1).as_bytes());
    for offset in &offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

fn word(settings: &rgb::DevMode, at: usize) -> i16 {
    let bytes = settings.as_bytes();
    i16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn fields(settings: &rgb::DevMode) -> u32 {
    let bytes = settings.as_bytes();
    u32::from_le_bytes([bytes[72], bytes[73], bytes[74], bytes[75]])
}

/// Settings with these `dmFields` and 16-bit members, eight private bytes at the end.
fn settings(flags: u32, words: &[(usize, i16)]) -> rgb::DevMode {
    let mut bytes = vec![0u8; 228];
    bytes[68..70].copy_from_slice(&220u16.to_le_bytes());
    bytes[70..72].copy_from_slice(&8u16.to_le_bytes());
    bytes[72..76].copy_from_slice(&flags.to_le_bytes());
    for &(at, value) in words {
        bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    bytes[220..].fill(0xA5);
    rgb::DevMode::from_bytes(bytes).unwrap()
}

/// A driver whose own paper is 24 × 12 in, as an engraver's bed is. It takes Letter by number and,
/// when `custom`, any size by its sides; for other papers it answers with its own.
struct Engraver {
    custom: bool,
    /// A member it answers with, whatever is asked: its `dmFields` bit, its place and its value.
    forced: Option<(u32, usize, i16)>,
    /// The number of the paper on which nothing is forced.
    unforced_on: i16,
    /// The paper numbers it fails to answer for.
    refuses: &'static [i16],
    /// The papers it takes by number.
    papers: &'static [rgb::Paper],
    /// The left and right margins, in points.
    margin: f64,
}

/// The choices the stand-in driver keeps in the last private byte of its settings, which only its
/// ticket names. Any other value is no choice.
const STAPLED: u8 = 1;
const BOOKLET: u8 = 2;
const TWO_PAGES_A_SHEET: u8 = 3;
const NOTHING_JOINED: u8 = 4;
const BOTH_SIDES: u8 = 5;
const NO_TICKET: u8 = 6;

/// `settings` with the private choice `choice`.
fn choosing(settings: &rgb::DevMode, choice: u8) -> rgb::DevMode {
    let mut bytes = settings.as_bytes().to_vec();
    *bytes.last_mut().unwrap() = choice;
    rgb::DevMode::from_bytes(bytes).unwrap()
}

const ENGRAVER: Engraver =
    Engraver { custom: true, forced: None, unforced_on: -1, refuses: &[], papers: &[rgb::Paper { number: 1, size: (2159, 2794) }], margin: 18.0 };

impl Driver for Engraver {
    fn settings(&self) -> rgb::Result<rgb::DevMode> {
        Ok(settings(0, &[]))
    }
    fn merged(&self, asked: &rgb::DevMode) -> rgb::Result<rgb::DevMode> {
        let paper = if fields(asked) & 2 != 0 { word(asked, 78) } else { 0 };
        if self.refuses.contains(&paper) {
            return Err(rgb::PrintError::System(format!("paper {paper} refused")));
        }
        let Some((flag, at, value)) = self.forced.filter(|_| paper != self.unforced_on) else { return Ok(asked.clone()) };
        let mut bytes = asked.as_bytes().to_vec();
        bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
        bytes[72..76].copy_from_slice(&(fields(asked) | flag).to_le_bytes());
        rgb::DevMode::from_bytes(bytes)
    }
    fn page(&self, settings: &rgb::DevMode) -> rgb::Result<rgb::Page> {
        let set = fields(settings);
        let by_sides = set & 0xC == 0xC && self.custom;
        let (w, h) = if by_sides {
            (f64::from(word(settings, 82)) * 72.0 / 254.0, f64::from(word(settings, 80)) * 72.0 / 254.0)
        } else if let Some(paper) = self.papers.iter().find(|p| set & 2 != 0 && p.number == word(settings, 78)) {
            (f64::from(paper.size.0) * 72.0 / 254.0, f64::from(paper.size.1) * 72.0 / 254.0)
        } else {
            (1728.0, 864.0)
        };
        let bed = (w, h) == (1728.0, 864.0);
        let turned = set & 1 != 0 && word(settings, 76) == 2 && !bed;
        let paper = if turned { (h, w) } else { (w, h) };
        Ok(rgb::Page { paper, printable: (self.margin, 9.0, paper.0 - 2.0 * self.margin, paper.1 - 18.0), dpi: (600, 600) })
    }
    fn papers(&self) -> rgb::Result<Vec<rgb::Paper>> {
        if self.papers.is_empty() { Err(rgb::PrintError::Unsupported) } else { Ok(self.papers.to_vec()) }
    }
    fn ticket(&self, settings: &rgb::DevMode) -> Result<String, Error> {
        let feature = |name: &str, option: &str| format!(r#"<psf:Feature name="psk:{name}"><psf:Option name="psk:{option}"/></psf:Feature>"#);
        let features = match settings.as_bytes().last().copied() {
            Some(STAPLED) => feature("JobStapleAllDocuments", "StapleTopLeft"),
            Some(BOOKLET) => feature("JobBindAllDocuments", "Booklet"),
            Some(TWO_PAGES_A_SHEET) => {
                let pages = r#"<psf:ScoredProperty name="psk:PagesPerSheet"><psf:Value xsi:type="xsd:integer">2</psf:Value></psf:ScoredProperty>"#;
                format!(r#"<psf:Feature name="psk:JobNUpAllDocumentsContiguously"><psf:Option>{pages}</psf:Option></psf:Feature>"#)
            }
            Some(NOTHING_JOINED) => feature("JobStapleAllDocuments", "None") + &feature("JobBindAllDocuments", "None"),
            Some(BOTH_SIDES) => feature("JobDuplexAllDocumentsContiguously", "TwoSidedLongEdge"),
            Some(NO_TICKET) => return Err(Error::Spool("the driver gave no ticket".into())),
            _ => String::new(),
        };
        Ok(format!(
            r#"<psf:PrintTicket version="1" xmlns:psf="{}" xmlns:psk="{}" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema">{features}</psf:PrintTicket>"#,
            crate::ticket::NS_PSF,
            crate::ticket::NS_PSK
        ))
    }
}

fn ready(sheets: &[(f64, f64)], job: &Job, driver: &Engraver) -> Result<Ready, Failure> {
    prepare(&pdf(sheets), job, "Engraver", driver, true)
}

fn refusal(result: Result<Ready, Failure>) -> String {
    match result {
        Err(Failure::NotSubmitted { message, .. }) => message,
        other => panic!("{other:?}"),
    }
}

#[trial]
fn an_exact_job_gets_paper_of_the_sheets_size_or_is_refused() {
    let page = |ready: &Ready| ENGRAVER.page(&ready.settings).unwrap().paper;
    // The user's own paper, a standard paper turned, and a size only its sides can name.
    for sheet in [(1728.0, 864.0), (792.0, 612.0), (400.0, 300.0), (300.0, 400.0)] {
        let paper = page(&ready(&[sheet], &Job::default(), &ENGRAVER).unwrap());
        assert!((paper.0 - sheet.0).abs() < 0.5 && (paper.1 - sheet.1).abs() < 0.5, "{sheet:?} on {paper:?}");
    }
    let fixed = Engraver { custom: false, ..ENGRAVER };
    let message = refusal(ready(&[(400.0, 300.0)], &Job::default(), &fixed));
    assert!(message.contains("5.56 × 4.17 in") && message.contains("nothing was sent"), "{message}");
    // A side longer than a DEVMODE holds is never cut to one that fits.
    let message = refusal(ready(&[(20_000.0, 300.0)], &Job::default(), &ENGRAVER));
    assert!(message.contains("no paper of 277.78"), "{message}");
}

#[trial]
fn a_paper_only_the_drivers_list_names_is_used_as_the_sheet_needs_it() {
    // 16 × 12 in, wide when upright.
    let named = Engraver { custom: false, papers: &[rgb::Paper { number: 300, size: (4064, 3048) }], ..ENGRAVER };
    for (sheet, orientation) in [((1152.0, 864.0), 1), ((864.0, 1152.0), 2)] {
        let sent = ready(&[sheet], &Job::default(), &named).unwrap();
        assert!(same_paper(sent.page.paper, sheet), "{:?}", sent.page.paper);
        assert_eq!((word(&sent.settings, 78), word(&sent.settings, 76)), (300, orientation));
    }
    // A driver that lists nothing can still take the size by its sides.
    let unlisted = Engraver { papers: &[], ..ENGRAVER };
    assert!(same_paper(ready(&[LETTER], &Job::default(), &unlisted).unwrap().page.paper, LETTER));
    // A roll longer than a DEVMODE's own size fields hold.
    let roll = Engraver { papers: &[rgb::Paper { number: 400, size: (6096, 38_100) }], ..ENGRAVER };
    let sent = ready(&[(1728.0, 10_800.0)], &Job::default(), &roll).unwrap();
    assert_eq!(word(&sent.settings, 78), 400);
}

#[trial]
fn every_paper_of_the_sheets_size_is_tried_before_the_job_is_refused() {
    const LETTERS: &[rgb::Paper] = &[rgb::Paper { number: 1, size: (2159, 2794) }, rgb::Paper { number: 2, size: (2159, 2794) }];
    let job = Job { duplex: Some(Duplex::LongEdge), ..Job::default() };
    let simplex = Some((0x1000, 94, 1));
    // The first Letter drops the two-sided setting and the second keeps it.
    let second = Engraver { custom: false, forced: simplex, unforced_on: 2, papers: LETTERS, ..ENGRAVER };
    assert_eq!(word(&ready(&[LETTER], &job, &second).unwrap().settings, 78), 2);
    // The driver fails to answer for the first one.
    let failing = Engraver { custom: false, refuses: &[1], papers: LETTERS, ..ENGRAVER };
    assert_eq!(word(&ready(&[LETTER], &job, &failing).unwrap().settings, 78), 2);
    // It answers for no paper at all, and its own error is the reason.
    let message = refusal(ready(&[LETTER], &job, &Engraver { refuses: &[0, 1, 2, 256], ..failing }));
    assert_eq!(message, "paper 256 refused");
}

#[trial]
fn annotations_that_print_differently_than_they_show_are_refused() {
    let hidden = pdf_with(&[LETTER], "/Annots [<< /Type /Annot /F 2 >>]");
    let message = refusal(prepare(&hidden, &Job::default(), "Engraver", &ENGRAVER, true));
    assert!(message.contains("annotation"), "{message}");
}

#[trial]
fn shrink_to_fit_puts_a_larger_sheet_on_the_users_paper() {
    let fixed = Engraver { custom: false, ..ENGRAVER };
    let job = Job { scaling: Scaling::ShrinkToFit, ..Job::default() };
    let ready = ready(&[(3000.0, 2000.0)], &job, &fixed).unwrap();
    let read = sheets::read(&ready.pdf).unwrap();
    assert_eq!(read.sheets[0].size(), (1728.0, 864.0));
    let message = refusal(prepare(&pdf(&[(3000.0, 2000.0)]), &job, "Engraver", &Engraver { margin: 432.0, ..fixed }, true));
    assert!(message.contains("no room"), "{message}");
}

#[trial]
fn the_jobs_choices_replace_the_dialogs_and_private_settings_stay() {
    // The dialog's settings: 50 %, a named form, two pages a sheet by the driver, two-sided, color,
    // three collated copies.
    let dialog = settings(0x0001_9950, &[(84, 50), (86, 3), (92, 2), (94, 2), (100, 1), (180, 1)]);
    let job = Job {
        printer: Some("Engraver".into()),
        duplex: Some(Duplex::Off),
        grayscale: true,
        driver_settings: Some(DriverSettings::new("Engraver", dialog.clone())),
        ..Job::default()
    };
    let sent = ready(&[LETTER], &job, &ENGRAVER).unwrap().settings;
    assert_eq!((word(&sent, 84), word(&sent, 180)), (100, 2), "full size, one page on each sheet");
    assert_eq!((word(&sent, 86), word(&sent, 100)), (1, 0), "the application draws the copies");
    assert_eq!((dev_mode::grey(&sent), dev_mode::duplex(&sent)), (Some(true), Some(Duplex::Off)));
    assert_eq!(fields(&sent) & 0x0001_0000, 0, "the dialog's form does not name the job's paper");
    assert_eq!(sent.as_bytes()[220..], dialog.as_bytes()[220..]);

    // Settings from before DEVMODE had these members keep their private part where they would be.
    let mut old = vec![0xA5u8; 84];
    old[68..70].copy_from_slice(&76u16.to_le_bytes());
    old[70..72].copy_from_slice(&8u16.to_le_bytes());
    old[72..76].copy_from_slice(&0u32.to_le_bytes());
    let old = rgb::DevMode::from_bytes(old).unwrap();
    for request in dev_mode::paper_requests(&dev_mode::with_duplex(&old, Duplex::LongEdge), LETTER, ENGRAVER.papers) {
        assert_eq!(request.as_bytes()[76..], old.as_bytes()[76..]);
    }
}

#[trial]
fn a_driver_that_drops_the_sides_or_the_color_or_scales_the_job_is_refused() {
    const DUPLEX: (u32, usize) = (0x1000, 94);
    const COLOR: (u32, usize) = (0x800, 92);
    let answers = |(flag, at): (u32, usize), value| Engraver { forced: Some((flag, at, value)), ..ENGRAVER };
    let sided = |duplex| Job { duplex: Some(duplex), ..Job::default() };
    let message = refusal(ready(&[LETTER], &Job::default(), &answers(DUPLEX, 9)));
    assert!(message.contains("two-sided"), "a setting that is no DMDUP value: {message}");
    for (asked, answered) in [(Duplex::LongEdge, 1), (Duplex::LongEdge, 3), (Duplex::Off, 2)] {
        let message = refusal(ready(&[LETTER], &sided(asked), &answers(DUPLEX, answered)));
        assert!(message.contains("two-sided"), "{asked:?}: {message}");
    }
    assert!(ready(&[LETTER], &sided(Duplex::ShortEdge), &answers(DUPLEX, 3)).unwrap().copies.two_sided);

    let mut color = Job::default();
    color.set_output_color(Some(OutputColor::Color));
    let message = refusal(ready(&[LETTER], &color, &answers(COLOR, 1)));
    assert!(message.contains("color setting"), "{message}");
    let message = refusal(ready(&[LETTER], &color, &answers(COLOR, 0)));
    assert!(message.contains("color setting"), "a color mode the driver does not name: {message}");
    assert!(ready(&[LETTER], &color, &answers(COLOR, 2)).is_ok());
    assert!(ready(&[LETTER], &Job::default(), &answers(COLOR, 1)).is_ok(), "the job asks for no color");

    let message = refusal(ready(&[LETTER], &Job::default(), &answers((0x10, 84), 50)));
    assert!(message.contains("100%"), "{message}");
    assert!(ready(&[LETTER], &Job::default(), &answers((0x10, 84), 100)).is_ok());

    let gray = Job { grayscale: true, ..Job::default() };
    let message = refusal(ready(&[LETTER], &gray, &answers(COLOR, 2)));
    assert!(message.contains("grayscale"), "{message}");
    assert!(ready(&[LETTER], &Job { grey_pages: true, ..gray }, &answers(COLOR, 2)).is_ok(), "the pages are grey already");
}

/// What a stand-in spooler job was asked to do, and the call that fails.
#[derive(Default)]
struct Log {
    /// The sheet drawn on each page, `None` for a blank one.
    pages: Vec<Option<usize>>,
    cancelled: bool,
    finished: bool,
}

/// A call on a page. A failed `Begin` or `End` closes the job; after a failed `Paint` it is open.
#[derive(Clone, Copy, PartialEq)]
enum Call {
    Begin,
    Paint,
    End,
}

struct Job7<'a> {
    log: &'a mut Log,
    /// The page and the call that fails.
    fails_at: Option<(usize, Call)>,
    /// The error of cancelling or ending the job.
    end_error: Option<rgb::PrintError>,
}

impl Job7<'_> {
    /// The answer of `call` on the page begun last.
    fn answer(&mut self, call: Call) -> rgb::Result<()> {
        if self.fails_at != Some((self.log.pages.len() - 1, call)) {
            return Ok(());
        }
        if call != Call::Paint {
            self.end_error = Some(rgb::PrintError::Invalid("the print job has already ended".into()));
        }
        Err(rgb::PrintError::System("the call failed".into()))
    }
}

impl Pages for Job7<'_> {
    fn id(&self) -> u32 {
        7
    }
    fn begin(&mut self) -> rgb::Result<rgb::Page> {
        self.log.pages.push(None);
        self.answer(Call::Begin)?;
        ENGRAVER.page(&settings(0, &[]))
    }
    fn paint(&mut self, _: &mut dyn SheetPainter, sheet: &DrawnSheet) -> Result<(), Error> {
        self.answer(Call::Paint).map_err(|_| Error::Spool("the sheet could not be drawn".into()))?;
        let page = self.log.pages.len() - 1;
        self.log.pages[page] = Some(sheet.index);
        Ok(())
    }
    fn end(&mut self) -> rgb::Result<()> {
        self.answer(Call::End)
    }
    fn cancel(self) -> rgb::Result<()> {
        self.log.cancelled = true;
        self.end_error.map_or(Ok(()), Err)
    }
    fn finish(self) -> rgb::Result<()> {
        self.log.finished = true;
        self.end_error.map_or(Ok(()), Err)
    }
}

/// A painter, and its answer to `open`.
struct Painter(Result<(), Error>);

impl SheetPainter for Painter {
    fn open(&mut self, _: &[u8]) -> Result<(), Error> {
        self.0.clone()
    }
    fn paint(&mut self, _: &DrawnSheet, _: &mut rgb::Document) -> Result<(), Error> {
        Ok(())
    }
}

/// Three Letter sheets sent as two copies.
fn send_copies(
    two_sided: bool,
    collate: bool,
    fails_at: Option<(usize, Call)>,
    end_error: Option<rgb::PrintError>,
) -> (Outcome, Log, Vec<(usize, usize)>) {
    let duplex = Some(if two_sided { Duplex::LongEdge } else { Duplex::Off });
    let ready = ready(&[LETTER; 3], &Job { copies: 2, collate, duplex, ..Job::default() }, &ENGRAVER).unwrap();
    let (mut log, mut progress) = (Log::default(), Vec::new());
    let document = Job7 { log: &mut log, fails_at, end_error };
    let outcome = send(document, &ready, &mut Painter(Ok(())), &mut |sent, total| progress.push((sent, total)));
    (outcome, log, progress)
}

#[trial]
fn copies_are_drawn_in_order_with_blank_backs_between_two_sided_ones() {
    let drawn = |two_sided, collate| {
        let (outcome, log, progress) = send_copies(two_sided, collate, None, None);
        assert_eq!(outcome.unwrap().job_id, Some(JobId::Windows(7)));
        assert!(log.finished && !log.cancelled);
        assert_eq!((progress[0], progress.last().copied()), ((0, log.pages.len()), Some((log.pages.len(), log.pages.len()))));
        log.pages
    };
    assert_eq!(drawn(false, true), [0, 1, 2, 0, 1, 2].map(Some));
    assert_eq!(drawn(false, false), [0, 0, 1, 1, 2, 2].map(Some));
    assert_eq!(drawn(true, true), [Some(0), Some(1), Some(2), None, Some(0), Some(1), Some(2)]);
    assert_eq!(drawn(true, false), [Some(0), Some(1), Some(0), Some(1), Some(2), None, Some(2)]);
}

#[trial]
fn copies_the_drivers_private_settings_would_join_are_refused() {
    let job = |copies, choice| Job {
        copies,
        printer: Some("Engraver".into()),
        driver_settings: Some(DriverSettings::new("Engraver", choosing(&settings(0, &[]), choice))),
        ..Job::default()
    };
    let two_sided = |copies, choice| ready(&[LETTER], &job(copies, choice), &ENGRAVER).unwrap().copies.two_sided;
    for choice in [STAPLED, BOOKLET, TWO_PAGES_A_SHEET] {
        assert_eq!(refusal(ready(&[LETTER], &job(2, choice), &ENGRAVER)), JOINED_COPIES, "choice {choice}");
        assert!(!two_sided(1, choice), "one copy prints as the user set it");
    }
    let message = refusal(ready(&[LETTER], &job(2, NO_TICKET), &ENGRAVER));
    assert!(message.contains("could not be read; nothing was sent") && message.contains("the driver gave no ticket"), "{message}");
    assert!(!two_sided(1, NO_TICKET), "one copy needs no ticket");
    assert!(!two_sided(2, NOTHING_JOINED));
    assert!(two_sided(2, BOTH_SIDES), "each copy starts on a new sheet");
}

#[trial]
fn copies_are_refused_when_the_driver_joins_them_in_its_last_settings() {
    let start_with = |copies, choice| {
        let mut log = Log::default();
        let document = Job7 { log: &mut log, fails_at: None, end_error: None };
        let start = |ready: &Ready, check: Check<'_>| {
            let settings = choosing(&ready.settings, choice);
            check(&settings, &ENGRAVER.page(&settings)?).map(|()| document)
        };
        let job = Job { copies, ..Job::default() };
        let outcome = draw_on(&ENGRAVER, "Engraver", &pdf(&[LETTER]), &job, &mut Painter(Ok(())), &Cancel::new(), start, &mut |_, _| {}, true);
        (outcome.map(|receipt| receipt.job_id), log.pages.len())
    };
    let refused = |message: &str| (Err(not_sent(rgb::PrintError::Invalid(message.to_owned()))), 0);
    assert_eq!(start_with(2, STAPLED), refused(JOINED_COPIES));
    assert_eq!(start_with(2, BOTH_SIDES), refused(CHANGED), "the copies were ordered for one side");
    assert_eq!(start_with(2, NOTHING_JOINED), (Ok(Some(JobId::Windows(7))), 2));
    assert_eq!(start_with(1, STAPLED), (Ok(Some(JobId::Windows(7))), 1));
}

#[trial]
fn a_job_with_too_many_pages_is_refused() {
    let one = Repeat { copies: 1, two_sided: true, collate: true };
    assert_eq!(page_count(3, one), Some(3), "a single copy needs no blank back");
    assert_eq!(page_count(usize::MAX - 1, Repeat { copies: 2, ..one }), None);
    let job = Job { copies: 999, ..Job::default() };
    let message = refusal(ready(&vec![LETTER; MAX_DRAWN_PAGES / 999 + 1], &job, &ENGRAVER));
    assert!(message.contains("more than 1000000 pages"), "{message}");
}

#[trial]
fn a_failure_inside_the_job_cancels_it_and_names_it() {
    let failed_on = |two_sided, fails_at, end_error| {
        let (outcome, log, _) = send_copies(two_sided, true, fails_at, end_error);
        match outcome {
            Err(Failure::OutcomeUnknown { message, receipt: Some(receipt), .. }) => {
                assert_eq!(receipt.job_id, Some(JobId::Windows(7)));
                (message, log)
            }
            other => panic!("{other:?}"),
        }
    };
    let failed = |fails_at, end_error| failed_on(false, fails_at, end_error);
    let (message, log) = failed(Some((4, Call::Paint)), None);
    assert_eq!(message, "Copy 2 of 2: Page 2: the sheet could not be drawn; the job was cancelled");
    assert!(log.cancelled && !log.finished);
    assert_eq!(log.pages.len(), 5, "no page after the failed one");

    // These calls have closed the job, so nothing is said about cancelling it here.
    for call in [Call::Begin, Call::End] {
        let (message, log) = failed(Some((1, call)), None);
        assert_eq!(message, "Copy 1 of 2: Page 2: the call failed");
        assert_eq!(log.pages.len(), 2);
    }
    let (message, _) = failed_on(true, Some((3, Call::End)), None);
    assert_eq!(message, "Copy 1 of 2, the blank back of page 3: the call failed");

    let refused = rgb::PrintError::Job { id: 7, outcome: rgb::JobOutcome::CancelFailed, detail: "access denied".into() };
    let (message, _) = failed(Some((0, Call::Paint)), Some(refused.clone()));
    assert!(message.ends_with("cancelling the job failed: access denied"), "{message}");
    // Ending the job can fail after every page was taken.
    let (_, log) = failed(None, Some(refused));
    assert!(log.finished && !log.cancelled);
}

#[trial]
fn a_job_starts_only_with_the_settings_the_driver_accepted() {
    let job = Job { duplex: Some(Duplex::LongEdge), ..Job::default() };
    // Starts the job with the settings `last` makes of the accepted ones.
    let starts = |painter: Result<(), Error>, cancel: &Cancel, last: &dyn Fn(&rgb::DevMode) -> rgb::DevMode| {
        let mut log = Log::default();
        let document = Job7 { log: &mut log, fails_at: None, end_error: None };
        let start = |ready: &Ready, check: Check<'_>| {
            let settings = last(&ready.settings);
            check(&settings, &ENGRAVER.page(&settings)?).map(|()| document)
        };
        let outcome = draw_on(&ENGRAVER, "Engraver", &pdf(&[LETTER]), &job, &mut Painter(painter), cancel, start, &mut |_, _| {}, true);
        (outcome, log.pages.len())
    };
    let same = |settings: &rgb::DevMode| settings.clone();
    let cancel = Cancel::new();
    let (outcome, pages) = starts(Ok(()), &cancel, &same);
    assert!(outcome.is_ok() && pages == 1, "{outcome:?}");
    assert!(!cancel.cancel(), "the job is in the spooler");

    let refused = |outcome: Outcome, pages, text: &str| {
        assert!(matches!(&outcome, Err(Failure::NotSubmitted { message, .. }) if message.contains(text)), "{outcome:?}");
        assert_eq!(pages, 0);
    };
    let simplex = |settings: &rgb::DevMode| dev_mode::with_duplex(settings, Duplex::Off);
    let turned = |settings: &rgb::DevMode| dev_mode::with_orientation(settings, true);
    for (last, text) in [(&simplex as &dyn Fn(&rgb::DevMode) -> rgb::DevMode, "two-sided"), (&turned, "paper, margins or sides")] {
        let cancel = Cancel::new();
        let (outcome, pages) = starts(Ok(()), &cancel, last);
        refused(outcome, pages, text);
        assert!(cancel.cancel(), "nothing is being sent");
    }
    let (outcome, pages) = starts(Err(Error::Spool("not a drawing".into())), &Cancel::new(), &same);
    refused(outcome, pages, "not a drawing");
    // The user cancels while the driver completes the settings for the last time.
    let cancel = Cancel::new();
    let cancels = |settings: &rgb::DevMode| {
        assert!(cancel.cancel());
        settings.clone()
    };
    let (outcome, pages) = starts(Ok(()), &cancel, &cancels);
    refused(outcome, pages, "cancelled");

    // Copies arranged for the user's two-sided default, which the driver then drops, and a sheet
    // shrunk inside margins that then grow.
    let two_sided = Engraver { forced: Some((0x1000, 94, 2)), ..ENGRAVER };
    let changed = |job: &Job, last: &dyn Fn(&rgb::DevMode) -> rgb::DevMode, margin| {
        let start = |ready: &Ready, check: Check<'_>| -> rgb::Result<Job7<'_>> {
            let settings = last(&ready.settings);
            check(&settings, &Engraver { margin, ..ENGRAVER }.page(&settings)?)?;
            panic!("the job started");
        };
        draw_on(&two_sided, "Engraver", &pdf(&[LETTER]), job, &mut Painter(Ok(())), &Cancel::new(), start, &mut |_, _| {}, true)
    };
    refused(changed(&Job { copies: 2, ..Job::default() }, &simplex, ENGRAVER.margin), 0, "paper, margins or sides");
    refused(changed(&Job { scaling: Scaling::ShrinkToFit, ..Job::default() }, &same, 50.0), 0, "paper, margins or sides");
}

#[trial]
fn grey_pages_in_a_drivers_color_mode_say_so_in_the_receipt() {
    let job = Job { grayscale: true, grey_pages: true, ..Job::default() };
    for (mode, noted) in [(2, true), (1, false)] {
        let mut log = Log::default();
        let document = Job7 { log: &mut log, fails_at: None, end_error: None };
        let driver = Engraver { forced: Some((0x800, 92, mode)), ..ENGRAVER };
        let outcome =
            draw_on(&driver, "Engraver", &pdf(&[LETTER]), &job, &mut Painter(Ok(())), &Cancel::new(), |_, _| Ok(document), &mut |_, _| {}, true);
        assert_eq!(outcome.unwrap().message.ends_with(COLOR_MODE_KEPT), noted);
    }
}

#[trial]
fn a_dropped_grayscale_request_is_refused_only_with_the_rewrites() {
    let gray = Job { grayscale: true, ..Job::default() };
    let colour = settings(0x800, &[(92, 2)]);
    let mono = settings(0x800, &[(92, 1)]);
    // Without the `pdf-rewrite` feature the colour the driver keeps prints and the receipt says so.
    assert_eq!(keeps(&gray, &colour, false), Ok(()), "no rewrites: the job is not refused for its colour");
    assert!(keeps(&gray, &colour, true).is_err(), "with the rewrites a colour that stays is refused");
    assert_eq!(keeps(&gray, &mono, true), Ok(()), "a driver that keeps grey");
    // Grey pages are grey already, and a job with no grey request is not refused for colour either.
    let grey_pages = Job { grey_pages: true, ..gray.clone() };
    assert_eq!(keeps(&grey_pages, &colour, true), Ok(()), "grey pages");
    assert_eq!(keeps(&Job::default(), &colour, true), Ok(()), "no grey request");
}

#[trial]
fn the_receipt_follows_the_colour_the_driver_printed() {
    // The receipt's note is read from the DEVMODE the driver finally printed with, not the request.
    // `accepted` is dmColor as the driver accepted it, `last` as it completed it (`None` when it left
    // dmColor out). A refused row starts nothing. Each row runs with the `pdf-rewrite` feature on
    // and off (`rewrites`), whatever this build compiles, so both builds' receipts are tested.
    let gray = Job { grayscale: true, ..Job::default() };
    let grey_pages = Job { grey_pages: true, ..gray.clone() };
    let mut colour = Job::default();
    colour.set_output_color(Some(OutputColor::Color));
    let cases: [(bool, &Job, i16, Option<i16>, Option<&str>); 22] = [
        (true, &grey_pages, 1, Some(2), Some(COLOR_MODE_KEPT)),
        (true, &grey_pages, 2, Some(1), Some("")),
        (true, &grey_pages, 1, None, Some(GREY_PAGES_COLOR_UNKNOWN)),
        (true, &grey_pages, 1, Some(1), Some("")),
        (true, &grey_pages, 2, Some(2), Some(COLOR_MODE_KEPT)),
        (true, &gray, 1, Some(1), Some("")),
        (true, &gray, 1, Some(2), None),
        (true, &gray, 1, None, None),
        (true, &colour, 2, Some(2), Some("")),
        (true, &colour, 2, Some(1), None),
        (true, &colour, 2, None, None),
        (false, &grey_pages, 1, Some(2), Some(COLOR_MODE_KEPT)),
        (false, &grey_pages, 2, Some(1), Some("")),
        (false, &grey_pages, 1, None, Some(GREY_PAGES_COLOR_UNKNOWN)),
        (false, &grey_pages, 1, Some(1), Some("")),
        (false, &grey_pages, 2, Some(2), Some(COLOR_MODE_KEPT)),
        (false, &gray, 1, Some(1), Some("")),
        (false, &gray, 1, Some(2), Some(PAGES_IN_COLOR)),
        (false, &gray, 1, None, Some(COLOR_UNKNOWN)),
        (false, &colour, 2, Some(2), Some("")),
        (false, &colour, 2, Some(1), None),
        (false, &colour, 2, None, None),
    ];
    let notes = [COLOR_MODE_KEPT, GREY_PAGES_COLOR_UNKNOWN, COLOR_UNKNOWN, PAGES_IN_COLOR];
    for (rewrites, job, accepted, last, expected) in cases {
        let mut log = Log::default();
        let document = Job7 { log: &mut log, fails_at: None, end_error: None };
        let driver = Engraver { forced: Some((0x800, 92, accepted)), ..ENGRAVER };
        let start = |ready: &Ready, check: Check<'_>| {
            assert_eq!(word(&ready.settings, 92), accepted);
            let mut bytes = ready.settings.as_bytes().to_vec();
            let flags = if last.is_some() { fields(&ready.settings) } else { fields(&ready.settings) & !0x800 };
            bytes[72..76].copy_from_slice(&flags.to_le_bytes());
            bytes[92..94].copy_from_slice(&last.unwrap_or(accepted).to_le_bytes());
            let settings = rgb::DevMode::from_bytes(bytes)?;
            check(&settings, &ENGRAVER.page(&settings)?).map(|()| document)
        };
        let outcome = draw_on(&driver, "Engraver", &pdf(&[LETTER]), job, &mut Painter(Ok(())), &Cancel::new(), start, &mut |_, _| {}, rewrites);
        let case = format!("rewrites {rewrites}, {accepted} then {last:?}");
        match expected {
            Some(note) => {
                let message = outcome.unwrap_or_else(|e| panic!("{case}: refused: {e}")).message;
                assert!(message.ends_with(note), "{case}: {message}");
                if note.is_empty() {
                    assert!(!notes.iter().any(|n| message.ends_with(n)), "{case}: no note expected: {message}");
                }
            }
            None => assert!(outcome.is_err(), "{case}: the driver's colour is refused, not noted"),
        }
    }
}

#[trial]
fn only_a_job_that_was_never_sent_is_drawn_after_a_refusal() {
    let refused = || Failure::not_submitted("no XPS");
    let sent = || Ok(Receipt { message: "drawn".into(), job_id: Some(JobId::Windows(7)), status: None });
    let not_drawn = |_| -> Outcome { panic!("the job was drawn") };
    let engraver = || Some("Engraver".to_owned());

    let on_engraver = |printer: String| {
        assert_eq!(printer, "Engraver", "the printer whose driver was asked about");
        sent()
    };
    assert_eq!(after_refusal(refused(), &Cancel::new(), engraver, on_engraver), sent());
    let unknown = Failure::unknown("the spooler stopped answering");
    assert_eq!(after_refusal(unknown.clone(), &Cancel::new(), engraver, not_drawn), Err(unknown));
    assert_eq!(after_refusal(refused(), &Cancel::new(), || None, not_drawn), Err(refused()));
    let cancelled = Cancel::new();
    cancelled.cancel();
    let not_asked = || -> Option<String> { panic!("the driver was asked") };
    assert_eq!(after_refusal(refused(), &cancelled, not_asked, not_drawn), Err(refused()));
    // The refused submission had started sending; the user cancels while the driver is asked.
    let sending = Cancel::new();
    sending.start_sending().unwrap();
    let cancels = || {
        assert!(sending.cancel());
        engraver()
    };
    assert_eq!(after_refusal(refused(), &sending, cancels, not_drawn), Err(refused()));

    let status = Some(NativeStatus::WindowsHResult(5));
    let first = Failure::NotSubmitted { message: "no XPS".into(), status };
    let both = after_refusal(first, &Cancel::new(), engraver, |_| Err(Failure::not_submitted("no paper")));
    let message = "no XPS. Drawing the job through GDI failed too: no paper".to_owned();
    assert_eq!(both, Err(Failure::NotSubmitted { message, status }), "the first refusal's code is kept");
    assert_eq!(after_refusal(refused(), &Cancel::new(), engraver, |_| Err(refused())), Err(refused()));
}

#[cfg(not(windows))]
#[trial]
fn a_drawn_job_needs_windows() {
    let refused = submit_drawn(&pdf(&[LETTER]), &Job::default(), &mut Painter(Ok(())), None, &mut |_, _| {}, &Cancel::new());
    assert!(matches!(refused, Err(Failure::NotSubmitted { .. })), "{refused:?}");
}
