//! Print a sheet of lines the application draws itself, through GDI (Windows).
//!
//! `cargo run -p craft-print --example draw_through_gdi -- "Printer name" [width height] [--copies N]
//! [--after-xps] [--file out.pdf]`
//!
//! The sheet is `width` by `height` inches, Letter without them. It has a frame half an inch inside
//! the edges and a line from the frame's top-left corner to its bottom-right one, all vector lines.
//! `--after-xps` sends the sheet through the standard route first and draws it only when that route
//! refuses it. `--file` prints to a file, for a printer that writes files.

use craft_print::{Cancel, DrawnSheet, Error, Job, SheetPainter, rgb};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    const USAGE: &str =
        "usage: draw_through_gdi <printer> [width height] [--copies N] [--after-xps] [--file out.pdf], sides from 2 to 200 in, up to 999 copies";
    if !cfg!(windows) {
        return Err("this example prints through GDI and needs Windows; nothing was sent".into());
    }
    let mut args = std::env::args().skip(1);
    let printer = args.next().ok_or(USAGE)?;
    let mut job = Job { printer: Some(printer), title: "Drawn sheet test".into(), ..Job::default() };
    let (mut sides, mut after_xps, mut file) = (Vec::new(), false, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--copies" => job.copies = args.next().and_then(|n| n.parse().ok()).filter(|n| (1..=999).contains(n)).ok_or(USAGE)?,
            "--after-xps" => after_xps = true,
            "--file" => file = Some(args.next().ok_or(USAGE)?),
            side => sides.push(side.parse::<f64>().map_err(|_| USAGE)?),
        }
    }
    let (width, height) = match sides[..] {
        [] => (8.5, 11.0),
        [width, height] if [width, height].iter().all(|side| (2.0..=200.0).contains(side)) => (width, height),
        _ => return Err(USAGE.into()),
    };
    if after_xps && file.is_some() {
        return Err("--file prints through GDI only; leave out --after-xps".into());
    }

    let sheet = test_sheet(width * 72.0, height * 72.0);
    let mut painter = Lines(width * 72.0, height * 72.0);
    let cancel = Cancel::new();
    let progress = &mut |sent: usize, total: usize| println!("{sent} of {total}");
    let outcome = if after_xps {
        craft_print::submit_cancellable_with_receipt(&sheet, &job, progress, &cancel).or_else(|refused| {
            println!("the standard route failed: {refused}");
            craft_print::draw_refused(refused, &sheet, &job, &mut painter, progress, &cancel)
        })
    } else {
        craft_print::submit_drawn(&sheet, &job, &mut painter, file.as_deref(), progress, &cancel)
    };
    let receipt = outcome.map_err(|failure| failure.to_string())?;
    println!("{}, job {:?}", receipt.message, receipt.job_id);
    Ok(())
}

/// Draws the lines of a test sheet of this width and height in points as one metafile on each page.
struct Lines(f64, f64);

impl SheetPainter for Lines {
    fn open(&mut self, pdf: &[u8]) -> Result<(), Error> {
        println!("the PDF to print has {} bytes", pdf.len());
        Ok(())
    }

    fn paint(&mut self, sheet: &DrawnSheet, document: &mut rgb::Document) -> Result<(), Error> {
        let (width, height) = sheet.page.paper;
        println!("sheet {} on {:.2} × {:.2} in at {:?} dpi", sheet.index + 1, width / 72.0, height / 72.0, sheet.page.dpi);
        document.play_metafile(&lines(self.0, self.1), (0.0, 0.0, self.0, self.1)).map_err(|e| Error::Spool(e.to_string()))
    }
}

/// An enhanced metafile ([MS-EMF]) of a `width` by `height` point sheet: a frame half an inch inside
/// its edges and one diagonal of the frame.
fn lines(width: f64, height: f64) -> Vec<u8> {
    // Logical units of a tenth of a point.
    let (right, bottom) = ((width * 10.0) as i32, (height * 10.0) as i32);
    let (left, top, inner_right, inner_bottom) = (360, 360, right - 360, bottom - 360);
    let hundredths = |points: f64| (points * 2540.0 / 72.0) as i32;
    let record = |kind: i32, body: &[i32]| {
        let size = 8 + 4 * body.len() as i32;
        [&[kind, size][..], body].concat()
    };
    let records = [
        // MM_ANISOTROPIC, then a window and a viewport of the sheet's units.
        record(17, &[8]),
        record(9, &[right, bottom]),
        record(11, &[right, bottom]),
        // The stock black pen and no fill.
        record(37, &[0x8000_0007_u32 as i32]),
        record(37, &[0x8000_0005_u32 as i32]),
        record(43, &[left, top, inner_right, inner_bottom]),
        record(27, &[left, top]),
        record(54, &[inner_right, inner_bottom]),
        // The end: no palette, then the record's own size.
        record(14, &[0, 0, 20]),
    ];
    let count = records.len() as i32 + 1;
    let body: Vec<i32> = records.concat();
    let header = [
        // Bounds in device units and the frame in hundredths of a millimeter.
        [0, 0, right, bottom],
        [0, 0, hundredths(width), hundredths(height)],
        // " EMF", version 1.0, the file's bytes, its records.
        [0x464D_4520, 0x0001_0000, 88 + 4 * body.len() as i32, count],
        // One handle, no description, no palette.
        [1, 0, 0, 0],
        // The reference device in pixels and in millimeters: 720 pixels to the inch.
        [7200, 7200, 254, 254],
    ]
    .concat();
    let header = record(1, &header);
    header.iter().chain(&body).flat_map(|word| word.to_le_bytes()).collect()
}

/// A one-page PDF of this size in points with the same lines.
fn test_sheet(width: f64, height: f64) -> Vec<u8> {
    let (right, bottom) = (width - 36.0, height - 36.0);
    let content = format!("0 0 0 RG 0 w 36 36 {} {} re S 36 {bottom} m {right} 36 l S", right - 36.0, bottom - 36.0);
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << >> /Contents 4 0 R >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", offsets.len() + 1).as_bytes());
    for offset in &offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    pdf
}
