//! Original synthetic acceptance sheets with human-readable labels and vector page IDs.

use std::io::Write as _;

pub(super) fn pdf(pages: &[u8], plotter: bool) -> Vec<u8> {
    let (width, height) = if plotter { (1728, 2592) } else { (612, 792) };
    let kids: Vec<_> = (0..pages.len()).map(|i| format!("{} 0 R", 5 + 2 * i)).collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Count {} /Kids [{}] /MediaBox [0 0 {width} {height}] >>", pages.len(), kids.join(" ")).into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        if plotter { large_image() } else { b"null".to_vec() },
    ];
    let resources = if plotter { "/Font << /F 3 0 R >> /XObject << /Image 4 0 R >>" } else { "/Font << /F 3 0 R >>" };
    for (index, page) in pages.iter().enumerate() {
        let content_object = 6 + 2 * index;
        objects.push(format!("<< /Type /Page /Parent 2 0 R /Resources << {resources} >> /Contents {content_object} 0 R >>").into_bytes());
        objects.push(stream("", &design(*page, width, height, plotter)));
    }

    let mut output = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(output.len());
        let _ = writeln!(output, "{} 0 obj", i + 1);
        output.extend(object);
        output.extend(b"\nendobj\n");
    }
    let xref = output.len();
    let size = offsets.len() + 1;
    let _ = write!(output, "xref\n0 {size}\n0000000000 65535 f\r\n");
    for offset in offsets {
        let _ = write!(output, "{offset:010} 00000 n\r\n");
    }
    let _ = writeln!(output, "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF");
    output
}

fn design(page: u8, width: i32, height: i32, plotter: bool) -> Vec<u8> {
    let mut content = Vec::new();
    let center = width / 2;
    let lower = height - 250;
    let _ = writeln!(content, "0 g 36 {} 24 24 re f {} 36 24 24 re f", height - 60, width - 60);
    let _ = writeln!(content, "BT /F 24 Tf {} {} Td (TOP - page {page}) Tj ET", center - 80, height - 95);
    let _ = writeln!(content, "BT /F 18 Tf {} 100 Td (BOTTOM - page {page}) Tj ET", center - 90);
    let _ = writeln!(content, "1 0 0 rg {} {} 48 32 re f", center - 70, height - 147);
    let _ = writeln!(content, "0 0 1 rg {} {} 48 32 re f", center + 22, height - 147);
    // The top row locates the seven slots. Dark boxes in the lower row encode the page ID,
    // least significant bit first. Even a captured PDF with rasterized text retains the code.
    let _ = writeln!(content, "0 g");
    for bit in 0..7 {
        let x = center - 104 + 32 * bit;
        let _ = writeln!(content, "{x} {} 16 16 re f", height - 185);
        if page & (1 << bit) != 0 {
            let _ = writeln!(content, "{x} {} 16 16 re f", height - 215);
        }
    }
    if plotter {
        let edge = width - 144;
        let _ = writeln!(content, "q {edge} 0 0 {edge} 72 {} cm /Image Do Q", (height - edge) / 2 - 60);
    } else {
        // A two-inch scale bar for checking actual size on physical paper.
        let _ = writeln!(content, "{} {lower} 144 4 re f", center - 72);
    }
    content
}

fn large_image() -> Vec<u8> {
    const SIDE: usize = 4096;
    let mut bytes = vec![0; SIDE * SIDE / 8];
    for (row, pixels) in bytes.as_chunks_mut::<{ SIDE / 8 }>().0.iter_mut().enumerate() {
        for (col, value) in pixels.iter_mut().enumerate() {
            if (row / 512 + col / 64).is_multiple_of(2) {
                *value = u8::MAX;
            }
        }
    }
    stream("/Type /XObject /Subtype /Image /Width 4096 /Height 4096 /ColorSpace /DeviceGray /BitsPerComponent 1", &bytes)
}

fn stream(properties: &str, data: &[u8]) -> Vec<u8> {
    let mut object = format!("<< {properties} /Length {} >>\nstream\n", data.len()).into_bytes();
    object.extend(data);
    object.extend(b"\nendstream");
    object
}
