//! Interface fonts.

pub(crate) mod document;
pub(crate) mod face_run;
#[cfg(all(feature = "system_fonts", any(target_os = "linux", target_os = "freebsd")))]
pub(crate) mod installed;
pub(crate) mod on_demand;
pub(crate) mod packed;
pub(crate) mod served;
pub(crate) mod stack;

/// Builds a minimal SFNT font mapping `glyphs` (`(codepoint, has_outline)`) under `family`.
/// When `colr` is `true`, every mapped glyph also carries a COLRv0 record (and a `CPAL` table)
/// so colour-font handling can be tested even with empty `glyf` outlines.
pub(super) fn synthetic_ttf(family: &str, glyphs: &[(char, bool)], colr: bool) -> Vec<u8> {
    synthetic_ttf_with(family, glyphs, colr, &[])
}

pub(super) fn synthetic_ttf_with(family: &str, glyphs: &[(char, bool)], colr: bool, extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut sorted: Vec<(u32, bool)> = glyphs.iter().map(|&(c, outline)| (u32::from(c), outline)).collect();
    sorted.sort_by_key(|&(code, _)| code);

    let be16 = |v: &mut Vec<u8>, x: i32| v.extend((x as u16).to_be_bytes());
    let be32 = |v: &mut Vec<u8>, x: u32| v.extend(x.to_be_bytes());

    let mut boxed = Vec::new();
    for x in [1, 50, 0, 550, 700, 3, 0] {
        be16(&mut boxed, x);
    }
    boxed.extend([1u8; 4]);
    for x in [50, 0, 500, 0, 0, 700, 0, -700] {
        be16(&mut boxed, x);
    }
    boxed.extend([0, 0]);

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    // Glyph 0 (.notdef): empty outline.
    be32(&mut loca, 0);
    be32(&mut loca, 0);
    for &(_, has_outline) in &sorted {
        if has_outline {
            glyf.extend_from_slice(&boxed);
        }
        be32(&mut loca, glyf.len() as u32);
    }
    let layer_gid = (1 + sorted.len()) as i32;
    if colr {
        // Dedicated layer glyph with outline data so base glyphs can stay empty.
        glyf.extend_from_slice(&boxed);
        be32(&mut loca, glyf.len() as u32);
    }

    let num_glyphs = (1 + sorted.len() + usize::from(colr)) as i32;
    let mut head = Vec::new();
    for x in [0x0001_0000, 0x0001_0000, 0, 0x5F0F_3CF5] {
        be32(&mut head, x);
    }
    for x in [0x000B, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, -200, 600, 800, 0, 8, 2, 1, 0] {
        be16(&mut head, x);
    }

    let mut hhea = Vec::new();
    be32(&mut hhea, 0x0001_0000);
    for x in [800, -200, 0, 600, 0, 0, 550, 1, 0, 0, 0, 0, 0, 0, 0, num_glyphs] {
        be16(&mut hhea, x);
    }

    let mut maxp = Vec::new();
    be32(&mut maxp, 0x0001_0000);
    for x in [num_glyphs, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
        be16(&mut maxp, x);
    }

    let mut hmtx = Vec::new();
    for _ in 0..num_glyphs {
        be16(&mut hmtx, 600);
        be16(&mut hmtx, 50);
    }

    let mut cmap = Vec::new();
    for x in [0, 1, 3, 10] {
        be16(&mut cmap, x);
    }
    be32(&mut cmap, 12);
    for x in [12, 0] {
        be16(&mut cmap, x);
    }
    be32(&mut cmap, 16 + 12 * sorted.len() as u32);
    be32(&mut cmap, 0);
    be32(&mut cmap, sorted.len() as u32);
    for (i, &(code, _)) in sorted.iter().enumerate() {
        be32(&mut cmap, code);
        be32(&mut cmap, code);
        be32(&mut cmap, (i + 1) as u32);
    }

    let utf16: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut name = Vec::new();
    for x in [0, 1, 18, 3, 1, 0x0409, 1, utf16.len() as i32, 0] {
        be16(&mut name, x);
    }
    name.extend(utf16);

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    if colr {
        let count = sorted.len() as u32;
        let mut colr_table = Vec::new();
        be16(&mut colr_table, 0);
        be16(&mut colr_table, count as i32);
        be32(&mut colr_table, 14);
        be32(&mut colr_table, 14 + 6 * count);
        be16(&mut colr_table, count as i32);
        for i in 0..count {
            let gid = (i + 1) as i32;
            be16(&mut colr_table, gid);
            be16(&mut colr_table, i as i32);
            be16(&mut colr_table, 1);
        }
        for _ in 0..count {
            be16(&mut colr_table, layer_gid);
            be16(&mut colr_table, 0);
        }
        let mut cpal = Vec::new();
        for x in [0, 1, 1, 1] {
            be16(&mut cpal, x);
        }
        be32(&mut cpal, 14);
        be16(&mut cpal, 0);
        cpal.extend([0xFF, 0x00, 0x00, 0xFF]);
        tables.push((b"COLR", colr_table));
        tables.push((b"CPAL", cpal));
    }
    tables.extend([
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name),
    ]);
    for (tag, data) in extra {
        tables.retain(|(existing, _)| existing != tag);
        tables.push((*tag, data.clone()));
    }
    tables.sort_by_key(|(tag, _)| *tag);

    let n = tables.len() as u16;
    let entry_selector = n.ilog2() as u16;
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = n * 16 - search_range;

    let mut font = Vec::new();
    be32(&mut font, 0x0001_0000);
    for x in [n, search_range, entry_selector, range_shift] {
        be16(&mut font, i32::from(x));
    }
    let mut offset = 12 + 16 * u32::from(n);
    for (tag, data) in &tables {
        font.extend(*tag);
        be32(&mut font, 0);
        be32(&mut font, offset);
        be32(&mut font, data.len() as u32);
        offset += (data.len() as u32).next_multiple_of(4);
    }
    for (_, data) in &tables {
        font.extend(data);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    font
}

/// Builds a font for `c` with an empty `glyf` outline and a `COLR` table whose `layerRecordsOffset`
/// points past the end of the table, or whose layer points to an empty glyph when `empty_layer` is `true`.
pub(super) fn synthetic_bad_colr_ttf(family: &str, c: char, empty_layer: bool) -> Vec<u8> {
    let mut colr = Vec::new();
    colr.extend(0u16.to_be_bytes());
    colr.extend(1u16.to_be_bytes());
    colr.extend(14u32.to_be_bytes());
    if empty_layer {
        colr.extend(20u32.to_be_bytes());
        colr.extend(1u16.to_be_bytes());
        // Base glyph 1: firstLayerIndex = 0, numLayers = 1.
        colr.extend(1u16.to_be_bytes());
        colr.extend(0u16.to_be_bytes());
        colr.extend(1u16.to_be_bytes());
        // Layer 0 points back to glyph 1 (which has an empty outline).
        colr.extend(1u16.to_be_bytes());
        colr.extend(0u16.to_be_bytes());
    } else {
        // Point layerRecordsOffset past the end of the table.
        colr.extend(0xFFFFu32.to_be_bytes());
        colr.extend(1u16.to_be_bytes());
        colr.extend(1u16.to_be_bytes());
        colr.extend(0u16.to_be_bytes());
        colr.extend(1u16.to_be_bytes());
    }
    let mut cpal = Vec::new();
    for x in [0u16, 1, 1, 1] {
        cpal.extend(x.to_be_bytes());
    }
    cpal.extend(14u32.to_be_bytes());
    cpal.extend(0u16.to_be_bytes());
    cpal.extend([0xFF, 0x00, 0x00, 0xFF]);
    synthetic_ttf_with(family, &[(c, false)], false, &[(b"COLR", colr), (b"CPAL", cpal)])
}

/// Builds a font for `c` with an empty `glyf` outline and a valid `SVG ` table containing `payload`.
pub(super) fn synthetic_svg_ttf(family: &str, c: char, payload: &[u8]) -> Vec<u8> {
    let mut svg = Vec::new();
    svg.extend(0u16.to_be_bytes());
    svg.extend(10u32.to_be_bytes());
    svg.extend(0u32.to_be_bytes());
    // SVGDocumentList at offset 10 (entry's svgDocOffset 14 is relative to SVGDocumentList):
    svg.extend(1u16.to_be_bytes());
    svg.extend(1u16.to_be_bytes());
    svg.extend(1u16.to_be_bytes());
    svg.extend(14u32.to_be_bytes());
    svg.extend(u32::try_from(payload.len()).expect("len").to_be_bytes());
    svg.extend_from_slice(payload);
    synthetic_ttf_with(family, &[(c, false)], false, &[(b"SVG ", svg)])
}

/// Which COLRv1 paint graph [`synthetic_colr_v1_ttf`] builds for the mapped glyph.
pub(super) enum ColrV1Kind {
    EmptyLayers,
    EmptyGlyph,
    Drawable,
}

/// Builds a font for `c` with an empty `glyf` outline and a COLRv1 table whose paint graph
/// has empty layers, points to an empty glyph, or paints a drawable outline glyph.
pub(super) fn synthetic_colr_v1_ttf(family: &str, c: char, kind: ColrV1Kind) -> Vec<u8> {
    let mut colr = Vec::new();
    colr.extend(1u16.to_be_bytes());
    colr.extend(0u16.to_be_bytes());
    colr.extend(0u32.to_be_bytes());
    colr.extend(0u32.to_be_bytes());
    colr.extend(0u16.to_be_bytes());
    // baseGlyphListOffset = 34; layerListOffset / clipListOffset / varIndexMapOffset / itemVariationStoreOffset = 0.
    colr.extend(34u32.to_be_bytes());
    colr.extend([0u8; 16]);
    // BaseGlyphList at offset 34: numBaseGlyphPaintRecords = 1, glyphID = 1, paintOffset = 10.
    colr.extend(1u32.to_be_bytes());
    colr.extend(1u16.to_be_bytes());
    colr.extend(10u32.to_be_bytes());
    match kind {
        ColrV1Kind::EmptyLayers => {
            colr.push(1);
            colr.push(0);
            colr.extend(0u32.to_be_bytes());
        }
        ColrV1Kind::EmptyGlyph | ColrV1Kind::Drawable => {
            let gid = match kind {
                ColrV1Kind::EmptyGlyph => 1u16,
                ColrV1Kind::Drawable => 2u16,
                ColrV1Kind::EmptyLayers => unreachable!(),
            };
            // PaintGlyph (format 10, paintOffset = 6) followed immediately by PaintSolid (format 2).
            colr.push(10);
            colr.extend([0, 0, 6]);
            colr.extend(gid.to_be_bytes());
            colr.push(2);
            colr.extend(0u16.to_be_bytes());
            colr.extend(0x4000u16.to_be_bytes());
        }
    }
    let mut cpal = Vec::new();
    for x in [0u16, 1, 1, 1] {
        cpal.extend(x.to_be_bytes());
    }
    cpal.extend(14u32.to_be_bytes());
    cpal.extend(0u16.to_be_bytes());
    cpal.extend([0xFF, 0x00, 0x00, 0xFF]);
    synthetic_ttf_with(family, &[(c, false)], true, &[(b"COLR", colr), (b"CPAL", cpal)])
}

/// Builds a font for `c` with an empty `glyf` outline and an 8bpp 1x1 `EBLC`/`EBDT` bitmap glyph.
pub(super) fn synthetic_bitmap_ttf(family: &str, c: char) -> Vec<u8> {
    let mut ebdt = Vec::new();
    ebdt.extend(0x0002_0000u32.to_be_bytes());
    ebdt.extend([1, 1, 0, 1, 1, 0xFF]);

    let mut eblc = Vec::new();
    eblc.extend(0x0002_0000u32.to_be_bytes());
    eblc.extend(1u32.to_be_bytes());
    // BitmapSize (48 bytes):
    eblc.extend(56u32.to_be_bytes());
    eblc.extend(24u32.to_be_bytes());
    eblc.extend(1u32.to_be_bytes());
    eblc.extend(0u32.to_be_bytes());
    eblc.extend([0u8; 24]);
    eblc.extend(1u16.to_be_bytes());
    eblc.extend(1u16.to_be_bytes());
    eblc.extend([16, 16, 8, 1]);
    // IndexSubtableRecord (8 bytes):
    eblc.extend(1u16.to_be_bytes());
    eblc.extend(1u16.to_be_bytes());
    eblc.extend(8u32.to_be_bytes());
    // IndexSubtable1 (16 bytes):
    eblc.extend(1u16.to_be_bytes());
    eblc.extend(1u16.to_be_bytes());
    eblc.extend(4u32.to_be_bytes());
    eblc.extend(0u32.to_be_bytes());
    eblc.extend(6u32.to_be_bytes());

    synthetic_ttf_with(family, &[(c, false)], false, &[(b"EBLC", eblc), (b"EBDT", ebdt)])
}

/// Builds a font for `c` whose `glyf` glyph has a single collapsed contour (two identical points
/// at `(5, 5)`), producing `move_to(5, 5)`, `line_to(5, 5)`, `close()` with zero drawable area.
pub(super) fn synthetic_collapsed_ttf(family: &str, c: char) -> Vec<u8> {
    let mut glyf = Vec::new();
    for x in [1i16, 5, 5, 5, 5, 1, 0] {
        glyf.extend(x.to_be_bytes());
    }
    glyf.extend([0x01u8, 0x01]);
    for x in [5i16, 0, 5, 0] {
        glyf.extend(x.to_be_bytes());
    }
    let mut loca = Vec::new();
    for off in [0u32, 0, glyf.len() as u32] {
        loca.extend(off.to_be_bytes());
    }
    synthetic_ttf_with(family, &[(c, false)], false, &[(b"glyf", glyf), (b"loca", loca)])
}

/// Builds a font for `c` whose `glyf` glyph has a single 2-point contour from `(50, 50)` to
/// `(50 + dx, 50 + dy)`, producing a degenerate 1D outline with zero width or height when one
/// delta is zero.
pub(super) fn synthetic_flat_ttf(family: &str, c: char, dx: i16, dy: i16) -> Vec<u8> {
    let mut glyf = Vec::new();
    let (x_min, x_max) = (50i16.min(50 + dx), 50i16.max(50 + dx));
    let (y_min, y_max) = (50i16.min(50 + dy), 50i16.max(50 + dy));
    for x in [1i16, x_min, y_min, x_max, y_max, 1, 0] {
        glyf.extend(x.to_be_bytes());
    }
    glyf.extend([0x01u8, 0x01]);
    for x in [50i16, dx, 50, dy] {
        glyf.extend(x.to_be_bytes());
    }
    let mut loca = Vec::new();
    for off in [0u32, 0, glyf.len() as u32] {
        loca.extend(off.to_be_bytes());
    }
    synthetic_ttf_with(family, &[(c, false)], false, &[(b"glyf", glyf), (b"loca", loca)])
}

/// Builds a font for a space and a boxed `A` whose space has a glyph record without contours: the record's header and
/// then `rest`, which starts with the length of the instructions.
pub(super) fn synthetic_empty_record_ttf(family: &str, rest: &[u8]) -> Vec<u8> {
    let glyphs = [(' ', false), ('A', true)];
    let plain = synthetic_ttf(family, &glyphs, false);
    let letter = skrifa::raw::FontRef::new(&plain).expect("the font").table_data(skrifa::Tag::new(b"glyf")).expect("the letter");
    // The number of contours and the bounds are zero.
    let mut glyf = vec![0u8; 10];
    glyf.extend(rest);
    let space_end = glyf.len();
    glyf.extend(letter.as_bytes());
    let loca = [0, 0, space_end, glyf.len()].iter().flat_map(|&at| (at as u32).to_be_bytes()).collect();
    synthetic_ttf_with(family, &glyphs, false, &[(b"glyf", glyf), (b"loca", loca)])
}

/// Where the record of the first variation axis starts in `font`: its tag, the minimum, the default and the maximum,
/// each of four bytes.
pub(super) fn first_axis(font: &[u8]) -> usize {
    use skrifa::raw::TableProvider as _;

    let font = skrifa::raw::FontRef::new(font).expect("the variable font");
    let record = font.table_directory.table_records().iter().find(|r| r.tag() == skrifa::Tag::new(b"fvar")).expect("fvar");
    record.offset() as usize + font.fvar().expect("fvar").axis_instance_arrays_offset().to_u32() as usize
}

/// `font` with the minimum and the maximum of its first variation axis exchanged.
pub(super) fn with_backward_axis(font: &[u8]) -> Vec<u8> {
    let axis = first_axis(font);
    let mut bytes = font.to_vec();
    bytes[axis + 4..axis + 8].copy_from_slice(&font[axis + 12..axis + 16]);
    bytes[axis + 12..axis + 16].copy_from_slice(&font[axis + 4..axis + 8]);
    bytes
}

/// Builds a 2-glyph variable font for `c` with a `wght` axis (`100.0` default .. `400.0` max),
/// where glyph 1 is a 4-point square contour starting at `(50, 50)` with side `base_extent` at
/// `wght = 100` and changing by `peak_delta` in both width and height at `wght = 400`.
pub(super) fn synthetic_variable_wght_ttf(family: &str, c: char, base_extent: i16, peak_delta: i16) -> Vec<u8> {
    let mut glyf = Vec::new();
    let min = 50i16.min(50 + base_extent);
    let max = 50i16.max(50 + base_extent);
    for x in [1i16, min, min, max, max, 3, 0] {
        glyf.extend(x.to_be_bytes());
    }
    glyf.extend([0x01u8; 4]);
    for x in [50i16, 0, base_extent, 0, 50, base_extent, 0, -base_extent] {
        glyf.extend(x.to_be_bytes());
    }
    glyf.extend([0, 0]);
    let mut loca = Vec::new();
    for off in [0u32, 0, glyf.len() as u32] {
        loca.extend(off.to_be_bytes());
    }

    let mut fvar = Vec::new();
    for x in [1u16, 0, 16, 2, 1, 20, 0, 8] {
        fvar.extend(x.to_be_bytes());
    }
    fvar.extend(b"wght");
    fvar.extend((100u32 << 16).to_be_bytes());
    fvar.extend((100u32 << 16).to_be_bytes());
    fvar.extend((400u32 << 16).to_be_bytes());
    fvar.extend(0u16.to_be_bytes());
    fvar.extend(256u16.to_be_bytes());

    let mut serialized_deltas = vec![0u8];
    for deltas in [[0, 0, peak_delta, peak_delta, 0, 0, 0, 0], [0, peak_delta, peak_delta, 0, 0, 0, 0, 0]] {
        serialized_deltas.push(0x47);
        for d in deltas {
            serialized_deltas.extend(d.to_be_bytes());
        }
    }
    let mut glyph1_var = Vec::new();
    glyph1_var.extend(1u16.to_be_bytes());
    glyph1_var.extend(10u16.to_be_bytes());
    glyph1_var.extend((serialized_deltas.len() as u16).to_be_bytes());
    glyph1_var.extend(0xA000u16.to_be_bytes());
    glyph1_var.extend(0x4000i16.to_be_bytes());
    glyph1_var.extend_from_slice(&serialized_deltas);

    let mut gvar = Vec::new();
    gvar.extend(1u16.to_be_bytes());
    gvar.extend(0u16.to_be_bytes());
    gvar.extend(1u16.to_be_bytes());
    gvar.extend(0u16.to_be_bytes());
    gvar.extend(32u32.to_be_bytes());
    gvar.extend(2u16.to_be_bytes());
    gvar.extend(1u16.to_be_bytes());
    gvar.extend(32u32.to_be_bytes());
    for off in [0u32, 0u32, glyph1_var.len() as u32] {
        gvar.extend(off.to_be_bytes());
    }
    gvar.extend_from_slice(&glyph1_var);

    synthetic_ttf_with(family, &[(c, false)], false, &[(b"glyf", glyf), (b"loca", loca), (b"fvar", fvar), (b"gvar", gvar)])
}

/// The font size, in points, [`row_and_ink`] lays text out at.
pub(crate) const ROW_PROBE_SIZE: f32 = 14.0;

/// Where `text` sits in the row egui lays it out in, in the proportional family at [`ROW_PROBE_SIZE`]: the row's
/// height, and how far the middle of its first glyph's ink is below the middle of the row. Text centered in a
/// control is drawn that far below the control's middle.
pub(crate) fn row_and_ink(ctx: &egui::Context, text: &str) -> (f32, f32) {
    row_and_ink_in(ctx, text, egui::FontFamily::Proportional)
}

/// [`row_and_ink`] in `family`.
pub(crate) fn row_and_ink_in(ctx: &egui::Context, text: &str, family: egui::FontFamily) -> (f32, f32) {
    let font = egui::FontId::new(ROW_PROBE_SIZE, family);
    let galley = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE));
    let row = &galley.rows.first().expect("the text lays out in a row").row;
    let glyph = row.glyphs.first().expect("the row has a glyph");
    let ink = glyph.pos.y + glyph.uv_rect.offset.y + 0.5 * glyph.uv_rect.size.y;
    (row.size.y, ink - 0.5 * row.size.y)
}

/// Where `text`'s first glyph sits in `family` at [`ROW_PROBE_SIZE`]: the height of its row, the row height of the
/// family's first face, and how far the middle of its ink is above that face's baseline. A face that sits on the
/// family's baseline draws a glyph the same distance above it in every family.
pub(crate) fn row_and_baseline_in(ctx: &egui::Context, text: &str, family: egui::FontFamily) -> (f32, f32, f32) {
    let font = egui::FontId::new(ROW_PROBE_SIZE, family);
    let galley = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE));
    let row = &galley.rows.first().expect("the text lays out in a row").row;
    let glyph = row.glyphs.first().expect("the row has a glyph");
    let ink = glyph.pos.y + glyph.uv_rect.offset.y + 0.5 * glyph.uv_rect.size.y;
    (row.size.y, glyph.font_height, glyph.font_ascent - ink)
}
