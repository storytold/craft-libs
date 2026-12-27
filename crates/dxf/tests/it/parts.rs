//! `parts`: a drawing read piece by piece holds what the whole tag list holds.

use std::cell::Cell;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::ops::ControlFlow;

use craft_dxf::model::Document;
use craft_dxf::parts::{Part, PartError, PartOptions, PartProgress, PartReader};
use craft_dxf::{DxfError, Tag, parse, parse_recovering, write_ascii, write_ascii_in, write_binary, write_binary_in};

/// Two blocks, entities with followers, sections in an unusual order, a second ENTITIES section,
/// records outside any section, and one section the model has no place for.
fn drawing(code_page: &str, name: &str) -> Vec<Tag> {
    let text = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$DWGCODEPAGE\n3\n{code_page}\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n3\n{name}\n350\nD\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\n{name}\n62\n3\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n10\n1.5\n0\nLINE\n8\n{name}\n0\nENDBLK\n0\nBLOCK\n2\nB\n0\nCIRCLE\n40\n2.0\n0\nENDBLK\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n{name}\n0\nPOLYLINE\n66\n1\n0\nVERTEX\n10\n1.0\n0\nVERTEX\n10\n2.0\n0\nSEQEND\n8\n0\n\
         0\nINSERT\n2\nA\n66\n1\n0\nATTRIB\n1\n壁\n0\nSEQEND\n0\nPOINT\n10\n3.0\n0\nENDSEC\n\
         0\nSTRAY\n8\n0\n0\nSECTION\n2\nTHUMBNAILIMAGE\n90\n1\n310\nFF00\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nVERTEX\n10\n9.0\n0\nLINE\n8\nlast\n0\nENDSEC\n0\nEOF\n"
    );
    parse(text.as_bytes()).unwrap()
}

/// Batches of one block or one entity.
fn smallest() -> PartOptions {
    let mut options = PartOptions::default();
    options.batch_bytes = 0;
    options
}

fn go_on(_: PartProgress) -> ControlFlow<()> {
    ControlFlow::Continue(())
}

fn parts(file: &[u8], options: PartOptions) -> Result<(Vec<Part>, Option<usize>), PartError> {
    let mut reader = PartReader::open(Cursor::new(file), options, go_on)?;
    let mut parts = Vec::new();
    while let Some(part) = reader.next_part()? {
        parts.push(part);
    }
    Ok((parts, reader.damaged()))
}

/// Everything a drawing's records hold, to compare the whole with its parts.
fn records<'a>(documents: impl IntoIterator<Item = Document<'a>>) -> Vec<Vec<String>> {
    let mut all = vec![Vec::new(); 8];
    for d in documents {
        all[0].extend(d.header.vars.iter().map(|v| format!("{v:?}")));
        all[1].extend(d.classes.iter().map(|r| format!("{r:?}")));
        all[2].extend(d.tables.iter().map(|r| format!("{r:?}")));
        all[3].extend(d.objects.iter().map(|r| format!("{r:?}")));
        all[4].extend(d.other_sections.iter().map(|s| format!("{s:?}")));
        all[5].extend(d.blocks.iter().map(|b| format!("{b:?}")));
        all[6].extend(d.entities.iter().map(|e| format!("{e:?}")));
        all[7].extend(d.skipped.iter().map(|s| format!("{s:?}")));
    }
    all[7].sort();
    all
}

#[track_caller]
fn same_as_whole(file: &[u8], what: &str) {
    let (whole, damaged) = parse_recovering(file).unwrap();
    for options in [smallest(), PartOptions::default()] {
        let (parts, damage) = parts(file, options).unwrap();
        assert_eq!(damage, damaged, "{what}");
        let read = records(parts.iter().map(|p| Document::read(p.tags())));
        assert_eq!(read, records([Document::read(&whole)]), "{what}, batches of {}", options.batch_bytes);
    }
}

#[test]
fn the_parts_hold_what_the_whole_file_holds() {
    let plain = drawing("ANSI_1252", "walls");
    same_as_whole(write_ascii(&plain).as_bytes(), "ASCII");
    same_as_whole(write_ascii(&plain).replace("\r\n", "\r").as_bytes(), "ASCII with lone CRs");
    same_as_whole(format!("\u{feff}\n\n{}", write_ascii(&plain).replace("ENDSEC\r\n", "ENDSEC\r\n \r\n\r\n")).as_bytes(), "blank lines and a mark");
    same_as_whole(&write_binary(&plain, false).unwrap(), "binary");
    // Text in the file's code page: one byte a character, and two bytes. In Shift-JIS the layer's
    // name happens to be valid UTF-8 and the attribute's text is not.
    for (code_page, name) in [("ANSI_1251", "стены"), ("ANSI_932", "ﾂｱ")] {
        let tags = drawing(code_page, name);
        same_as_whole(&write_ascii_in(&tags, code_page), code_page);
        same_as_whole(&write_binary_in(&tags, code_page).unwrap(), code_page);
    }
    // Pad the code after the code page name and the section ends with Shift-JIS spaces.
    let mut spaced = Vec::new();
    let mut pad_code = false;
    for line in write_ascii_in(&drawing("ANSI_932", "壁"), "ANSI_932").split_inclusive(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r\n").unwrap();
        spaced.extend(line);
        spaced.extend(if pad_code || line == b"ENDSEC" { &b"\x81\x40\r\n"[..] } else { b"\r\n" });
        pad_code = line == b"ANSI_932";
    }
    same_as_whole(&spaced, "wide spaces");
    let raw = write_ascii(&plain).replace("walls", "50%").replace("ANSI_1252", "DOS864");
    assert!(raw.is_ascii());
    same_as_whole(raw.as_bytes(), "an ASCII file in DOS 864, whose percent sign is another character");
}

/// The binary layout of R12 has group codes of one byte, and three for those from 255.
#[test]
fn an_r12_binary_file_is_read_in_parts() {
    let mut file = b"AutoCAD Binary DXF\r\n\x1a\0".to_vec();
    for tag in parse(b"0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nx\n1000\ny\n0\nPOINT\n8\nz\n0\nENDSEC\n0\nEOF\n").unwrap() {
        match u8::try_from(tag.code) {
            Ok(code) if code < 255 => file.push(code),
            _ => {
                file.push(255);
                file.extend(i16::try_from(tag.code).unwrap().to_le_bytes());
            }
        }
        file.extend(tag.str_ref().unwrap().as_bytes());
        file.push(0);
    }
    same_as_whole(&file, "R12 binary");
    assert_eq!(parts(&file, smallest()).unwrap().0.len(), 4);
}

/// The text of a binary file is decoded by the last code page before it, wherever the header is.
#[test]
fn a_later_header_does_not_change_the_text_before_it() {
    let page = |name: &str| format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$DWGCODEPAGE\n3\n{name}\n0\nENDSEC\n");
    let text = |section: &str, kind: &str| format!("0\nSECTION\n2\n{section}\n0\n{kind}\n8\nÀ\n2\nx\n0\nENDSEC\n");
    let file = [page("ANSI_1252"), text("ENTITIES", "LINE"), page("ANSI_1251"), text("BLOCKS", "BLOCK"), text("OBJECTS", "GROUP"), "0\nEOF\n".into()];
    same_as_whole(&write_binary_in(&parse(file.concat().as_bytes()).unwrap(), "ANSI_1252").unwrap(), "two headers");
}

#[test]
fn the_drawing_comes_first_and_a_batch_ends_between_blocks_or_entities() {
    let file = write_ascii(&drawing("ANSI_1252", "walls"));
    let (parts, _) = parts(file.as_bytes(), smallest()).unwrap();
    let kinds: Vec<(&str, usize)> = parts
        .iter()
        .map(|p| match p {
            Part::Drawing(tags) => ("drawing", Document::read(tags).objects.len()),
            Part::Blocks(tags) => ("blocks", Document::read(tags).blocks.len()),
            Part::Entities(tags) => ("entities", Document::read(tags).entities.len()),
            _ => ("other", 0),
        })
        .collect();
    // The objects come before the blocks wherever the file has them, and followers stay with their
    // entity. The stray vertex that starts the last section goes with the line after it or alone.
    assert_eq!(kinds[..3], [("drawing", 1), ("blocks", 1), ("blocks", 1)]);
    assert!(kinds[3..].iter().all(|(kind, n)| *kind == "entities" && *n <= 1), "{kinds:?}");
    let document = Document::read(parts[4].tags());
    assert_eq!((document.entities[0].kind, document.entities[0].followers.len()), ("POLYLINE", 2));
}

#[test]
fn a_damaged_file_gives_the_parts_before_the_damage() {
    let whole = write_ascii(&drawing("ANSI_1252", "walls"));
    let cut = whole.find("POINT").unwrap();
    same_as_whole(&whole.as_bytes()[..cut], "cut in a section");
    same_as_whole(format!("{}<<garbage>>\r\nmore\r\n", &whole[..cut - 5]).as_bytes(), "garbage in a section");
    // What parse_recovering refuses is refused.
    assert!(matches!(parts(b"not a drawing\n", smallest()), Err(PartError::Dxf(DxfError::BadCode { line: 1, .. }))));
    assert!(matches!(parts(b"", smallest()), Err(PartError::Dxf(DxfError::NotDxf))));
    let binary = write_binary(&drawing("ANSI_1252", "walls"), false).unwrap();
    assert!(matches!(parts(&binary[..binary.len() - 3], smallest()), Err(PartError::Dxf(DxfError::Eof))));
}

#[test]
fn a_damaged_code_line_does_not_change_utf8_text() {
    let intact = "0\nSECTION\n2\nHEADER\n9\n$DWGCODEPAGE\n3\nANSI_932\n0\nENDSEC\n\
                  0\nSECTION\n2\nENTITIES\n0\nTEXT\n1\n壁\n0\nENDSEC\n";
    let mut file = intact.as_bytes().to_vec();
    file.extend_from_slice(b"\xff\n");

    let (parts, damaged) = parts(&file, smallest()).unwrap();
    assert_eq!(damaged, Some(intact.lines().count() + 1));
    let text = parts.iter().flat_map(Part::tags).find(|tag| tag.code == 1).and_then(Tag::str_ref);
    assert_eq!(text, Some("壁"));
}

#[test]
fn ascii_group_codes_keep_their_scan_decoding_on_the_second_read() {
    let tail = b"\nSECTION\n2\nENTITIES\n0\nTEXT\n1\n\x95\xc7\n0\nENDSEC\n0\nEOF\n";
    // Windows-1252 supplies the first space before the declaration. The other
    // space is UTF-8 even though values in this file come from Shift-JIS.
    for (opening, body) in [(&b"0\xa0"[..], &b"0"[..]), (&b"0"[..], "0\u{3000}".as_bytes())] {
        let file = [opening, b"\nSECTION\n2\nHEADER\n9\n$DWGCODEPAGE\n3\nANSI_932\n0\nENDSEC\n", body, tail].concat();
        let (parts, damaged) = parts(&file, smallest()).unwrap();
        assert_eq!(damaged, None);
        let value = parts.iter().flat_map(Part::tags).find(|tag| tag.code == 1).and_then(Tag::str_ref);
        assert_eq!(value, Some("壁"));
    }
}

/// An R13 binary file with the groups of an ASCII file whose values are all strings.
fn binary_of(ascii: &[u8]) -> Vec<u8> {
    let mut file = b"AutoCAD Binary DXF\r\n\x1a\0".to_vec();
    let lines: Vec<&[u8]> = ascii.split(|b| *b == b'\n').collect();
    for [code, value] in lines.as_chunks::<2>().0 {
        let code: i16 = std::str::from_utf8(code).unwrap().parse().unwrap();
        file.extend(code.to_le_bytes());
        file.extend(*value);
        file.push(0);
    }
    file
}

/// A header that names the simplified Chinese code page.
const CHINESE: &[u8] = b"0\nSECTION\n2\nHEADER\n9\n$DWGCODEPAGE\n3\nANSI_936\n0\nENDSEC\n";

/// The layers in the parts, sorted.
fn layers(file: &[u8]) -> Vec<String> {
    let (parts, _) = parts(file, smallest()).unwrap();
    let mut layers: Vec<String> =
        parts.iter().flat_map(Part::tags).filter(|tag| tag.code == 8).filter_map(Tag::str_ref).map(str::to_string).collect();
    layers.sort();
    layers
}

/// A Shift-JIS space on a line of its own is the only text that is not valid UTF-8.
#[test]
fn a_blank_line_counts_for_the_encoding() {
    let file = b"0\nSECTION\n2\nHEADER\n9\n$DWGCODEPAGE\n3\nANSI_932\n0\nENDSEC\n\x81\x40\n\
                 0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n\xc2\xb1\n0\nENDSEC\n0\nEOF\n";
    same_as_whole(file, "a wide space between groups");
    assert_eq!(layers(file), ["ﾂｱ"]);
}

/// The bytes of a no-break space in UTF-8 are a Chinese character in the code page, so the words
/// before them are only known once the encoding is.
#[test]
fn section_words_are_read_in_the_encoding_of_the_file() {
    let start = &b"0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n"[..];
    let other = &b"\xb1\xda"[..];
    for word in [&b"0\nEOF"[..], b"0\nENDSEC", b"0\nENDSEC\n0\nSECTION\n2\nENTITIES"] {
        let first = [CHINESE, start, other, b"\n", word, b"\xc2\xa0\n0\nLINE\n8\nafter\n0\nENDSEC\n0\nEOF\n"].concat();
        same_as_whole(&first, "ASCII in the code page");
        same_as_whole(&binary_of(&first), "binary in the code page");
        assert_eq!(layers(&first), ["after", "壁"]);
        assert_eq!(layers(&binary_of(&first)), ["after", "壁"]);
        let utf8 = [CHINESE, start, "壁".as_bytes(), b"\n", word, b"\xc2\xa0\n0\nLINE\n8\nafter\n0\nENDSEC\n0\nEOF\n"].concat();
        same_as_whole(&utf8, "ASCII in UTF-8");
        same_as_whole(&binary_of(&utf8), "binary in UTF-8");
    }
    // The text that is not UTF-8 comes after the word.
    let later = [CHINESE, start, b"x\n0\nEOF\xc2\xa0\n0\nLINE\n8\n", other, b"\n0\nENDSEC\n0\nEOF\n"].concat();
    same_as_whole(&later, "text of the code page after the word");
    assert_eq!(layers(&later), ["x", "壁"]);
    // In UTF-8 the record ends the file, and what follows it is not damage.
    let ended = [start, b"x\n0\nEOF\xc2\xa0\n0\nLINE\n8\nafter\ngarbage\n"].concat();
    same_as_whole(&ended, "the record in UTF-8");
    assert_eq!(layers(&ended), ["x"]);
}

/// The entities are not counted as part of the drawing while the words around them are uncertain.
#[test]
fn uncertain_section_words_do_not_exceed_the_limits() {
    let lines = b"0\nLINE\n8\na\n".repeat(40);
    let utf8 = ["0\nSECTION\u{a0}\n2\nENTITIES\n".as_bytes(), &lines, b"0\nENDSEC\n0\nEOF\n"].concat();
    let chinese = [CHINESE, b"0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n\xb1\xda\n0\nENDSEC\xc2\xa0\n", &lines, b"0\nENDSEC\n0\nEOF\n"].concat();
    let mut options = smallest();
    options.max_tags = 12;
    for file in [utf8.clone(), binary_of(&utf8), chinese.clone(), binary_of(&chinese)] {
        let (parts, damaged) = parts(&file, options).unwrap();
        let count = parts.iter().flat_map(Part::tags).filter(|tag| tag.str_ref() == Some("LINE")).count();
        assert_eq!((count, damaged), (40, None));
    }
    // A line over the limit is an error in the drawing and not after its end.
    options.max_bytes = 64;
    let text = |layer: &[u8]| [b"0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n", layer, b"\n0\nEOF\xc2\xa0\n", &b"y".repeat(200)].concat();
    assert_eq!(parts(&text(b"x"), options).unwrap().1, None);
    let chinese = [CHINESE, &text(b"\xb1\xda")].concat();
    options.max_bytes = 128;
    assert!(matches!(parts(&chinese, options), Err(PartError::TooLarge { limit: 128 })));
}

/// The first bytes that are not UTF-8 can be in a line over the limit, or after it. They decide whether
/// an earlier record ends the drawing.
#[test]
fn a_line_over_the_limit_counts_for_the_encoding() {
    let file = |layer: &[u8], after: &[u8]| {
        let start = &b"0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\nx\n0\nEOF\xc2\xa0\n0\nLINE\n8\n"[..];
        [CHINESE, start, layer, b"\n", after, b"0\nENDSEC\n0\nEOF\n"].concat()
    };
    let mut options = smallest();
    options.max_bytes = 128;
    let long = b"y".repeat(200);
    for chinese in [file(&[b"\xb1\xda", &long[..]].concat(), b""), file(&long, b"0\nLINE\n8\n\xb1\xda\n")] {
        assert!(matches!(parts(&chinese, options), Err(PartError::TooLarge { limit: 128 })));
    }
    // The line over the limit has the name of the code page, or comes before the variable.
    let spaces = b" ".repeat(129);
    let start = &b"0\nSECTION\n2\nHEADER\n0\nEOF\xc2\xa0\n9\n"[..];
    let named = [start, b"$DWGCODEPAGE\n3\nANSI_936", &spaces].concat();
    let later = [start, b"$OTHER\n1\n", &spaces, b"\n9\n$dwgcodepage\n3\nANSI_936"].concat();
    for header in [named, later] {
        let file = |layer: &[u8]| [&header, &b"\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n"[..], layer, b"\n0\nENDSEC\n0\nEOF\n"].concat();
        assert!(matches!(parts(&file(b"\xb1\xda"), options), Err(PartError::TooLarge { limit: 128 })));
        assert!(parts(&file("壁".as_bytes()), options).is_ok());
    }
    // No line names a code page, so the record ends the drawing before the long line.
    let ended = [&b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nx\n0\nENDSEC\xc2\xa0\n0\nEOF\xc2\xa0\n"[..], &long, b"\xff\n"].concat();
    assert_eq!(parts(&ended, options).unwrap().1, None);
    // In UTF-8 the record ends the drawing. The line is longer than the reader's buffer, which cuts
    // one of its characters for some of these starts.
    for start in ["", "y", "yy"] {
        let utf8 = file((start.to_string() + &"壁".repeat(400_000)).as_bytes(), b"");
        let (parts, damaged) = parts(&utf8, options).unwrap();
        let count = |name: &str| parts.iter().flat_map(Part::tags).filter(|tag| tag.str_ref() == Some(name)).count();
        assert_eq!((count("TEXT"), count("LINE"), damaged), (1, 0, None), "{start:?}");
    }
}

#[test]
fn the_limits_are_for_one_part_and_not_for_the_file() {
    let mut text = "0\nSECTION\n2\nENTITIES\n".to_string();
    text.push_str(&"0\nLINE\n8\nwalls\n".repeat(50));
    text.push_str("0\nENDSEC\n0\nEOF\n");
    // More group codes and bytes than one part may have, in batches that fit.
    let mut options = smallest();
    options.max_tags = 6;
    options.max_bytes = 40;
    assert_eq!(parts(text.as_bytes(), options).unwrap().0.len(), 51);
    // The tags that make a batch a section of its own count too.
    options.max_tags = 4;
    assert!(matches!(parts(text.as_bytes(), options), Err(PartError::Dxf(DxfError::TooLarge { limit: 4, .. }))));
    // The same in one batch does not fit, by either limit.
    options.batch_bytes = u64::MAX;
    options.max_tags = usize::MAX;
    assert!(matches!(parts(text.as_bytes(), options), Err(PartError::TooLarge { limit: 40 })));
    options.max_tags = 6;
    options.max_bytes = u64::MAX;
    assert!(matches!(parts(text.as_bytes(), options), Err(PartError::Dxf(DxfError::TooLarge { limit: 6, .. }))));
    // Many small sections: what is around them is held to the limit before the first part is read.
    let sections = "0\nSECTION\n2\nENTITIES\n0\nLINE\n0\nENDSEC\n".repeat(3);
    assert!(matches!(PartReader::open(Cursor::new(sections), options, go_on).err(), Some(PartError::Dxf(DxfError::TooLarge { limit: 6, .. }))));
    // One value longer than a part may be is refused before it is held.
    options.max_bytes = 40;
    let long = format!("0\nSECTION\n2\n{}\n", "x".repeat(41));
    assert!(matches!(parts(long.as_bytes(), options), Err(PartError::TooLarge { limit: 40 })));
}

/// A source that gives a few bytes at a time, so every group is cut somewhere.
struct Trickle(Cursor<Vec<u8>>);

impl Read for Trickle {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let n = out.len().min(3);
        self.0.read(&mut out[..n])
    }
}

impl Seek for Trickle {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn a_reading_reports_progress_and_stops_when_it_is_canceled() {
    let tags = drawing("ANSI_1252", "walls");
    // The third file's sections are looked for twice.
    let twice = write_ascii(&tags).replacen("OBJECTS", "OBJECTS\u{a0}", 1);
    assert!(!twice.is_ascii() && twice.contains("OBJECTS\u{a0}"));
    for file in [write_ascii(&tags).into_bytes(), write_binary(&tags, false).unwrap(), twice.into_bytes()] {
        let mut seen: Vec<PartProgress> = Vec::new();
        let mut reader = PartReader::open(Trickle(Cursor::new(file.clone())), smallest(), |p| {
            seen.push(p);
            ControlFlow::Continue(())
        })
        .unwrap();
        let mut read = Vec::new();
        while let Some(part) = reader.next_part().unwrap() {
            read.push(part);
        }
        drop(reader);
        assert_eq!(read, parts(&file, smallest()).unwrap().0, "the pieces a source gives do not matter");
        assert!(seen.windows(2).all(|w| w[0].done <= w[1].done), "{seen:?}");
        assert!(seen.iter().all(|p| p.done <= p.total && p.total == 2 * file.len() as u64), "{seen:?}");
        // Stopped in the first reading, and in the second one.
        for stop in [3, file.len() as u64 + 3] {
            let watch = |p: PartProgress| if p.done >= stop { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
            let stopped = PartReader::open(Trickle(Cursor::new(file.clone())), smallest(), watch).and_then(|mut reader| {
                assert!(stop > 3, "the first reading was not stopped");
                let error = reader.next_part();
                assert!(matches!(reader.next_part(), Ok(None)), "nothing follows an error");
                error
            });
            assert!(matches!(stopped, Err(PartError::Canceled)), "{stop}: {stopped:?}");
        }
    }
}

#[test]
fn a_buffered_reading_can_be_canceled_between_parts() {
    let file = b"0\nSECTION\n2\nENTITIES\n0\nLINE\n0\nENDSEC\n0\nEOF\n";
    let canceled = Cell::new(false);
    let watch = |_| if canceled.get() { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
    let mut reader = PartReader::open(Cursor::new(file), smallest(), watch).unwrap();

    assert!(matches!(reader.next_part(), Ok(Some(Part::Drawing(_)))));
    canceled.set(true);
    assert!(matches!(reader.next_part(), Err(PartError::Canceled)));
    assert!(matches!(reader.next_part(), Ok(None)));
}
