//! What ends a plot that was sent only in part: the bytes of the file that still go out, and the
//! closing instructions after them.

use craft_plotter::hpgl::ending::{Ending, LOOKAHEAD, PlotFollower};
use craft_plotter::hpgl::plot::Shape;
use craft_plotter::hpgl::read::read;
use craft_plotter::hpgl::write::{Pen, write_hpgl2};
use kurbo::PathEl;

use crate::hpgl_read::pe_number;

const EXIT: &str = "\x1b%-12345X";

fn ending(sent: &[u8], next: &[u8]) -> Ending {
    let mut plot = PlotFollower::new();
    plot.read(sent);
    plot.ending(next)
}

fn shapes(file: &[u8]) -> Vec<Shape> {
    read(file).map(|drawing| drawing.shapes).unwrap_or_default()
}

/// Each row: the bytes sent, the bytes of the file after them, how many characters of those still go
/// out, and the closing bytes.
fn assert_rows(rows: &[(&str, &str, &str, &str)]) {
    for (sent, next, more, closing) in rows {
        let end = ending(sent.as_bytes(), next.as_bytes());
        let got = next.as_bytes().get(..end.more as usize).map(String::from_utf8_lossy);
        assert_eq!(got.as_deref(), Some(*more), "{sent:?} then {next:?}");
        assert_eq!(String::from_utf8_lossy(&end.closing), *closing, "{sent:?} then {next:?}");
    }
}

#[test]
fn the_open_instruction_ends_before_the_pen_lifts() {
    assert_rows(&[
        ("", "IN;SP1;", "", ""),
        ("IN;SP1;", "PU0,0;", "", "PU;SP0;"),
        ("IN;S", "P12;PD1,2;", "P12", ";PU;SP0;"),
        ("IN;SP1", "PD1,2;", "", ";PU;SP0;"),
        // Coordinates stop after a whole pair, not in a number or after a comma.
        ("IN;PD", "409,732,142,88;", "409,732", ";PU;SP0;"),
        ("IN;PD409,7", "32,142,88;", "32", ";PU;SP0;"),
        ("IN;PD409,732", ",142,88;", "", ";PU;SP0;"),
        ("IN;PD409,732,", "142,88,3,4;", "142,88", ";PU;SP0;"),
        ("IN;PR1,-", "2,3,4;", "2", ";PU;SP0;"),
        ("IN;PD1,2", ".5,6,7;", ".5", ";PU;SP0;"),
        ("IN;PD1,2.5", " 6 7;", "", ";PU;SP0;"),
        // Curves stop after six numbers, other instructions at their end.
        ("IN;BZ1,2,3,4,5,6", ",7,8,9,10,11,12;", "", ";PU;SP0;"),
        ("IN;BR1,2,3,4,5,6,7", ",8,9,10,11,12,13,14;", ",8,9,10,11,12", ";PU;SP0;"),
        ("IN;AA1,2", ",90;PU;", ",90", ";PU;SP0;"),
        // Text.
        ("IN;LBPD1,", "2;\x03PU;", "", "\x03PU;SP0;"),
        ("IN;DT*,1;LBab", "c*;", "", "*PU;SP0;"),
        ("IN;DT*;DT;LBab", "c", "", "\x03PU;SP0;"),
        ("IN;DT*;IN;LBab", "c", "", "\x03PU;SP0;"),
        ("IN;DT", "*;LBab*", "", ";PU;SP0;"),
        // In mode 0 the terminator is drawn, so it goes out only where the file has it.
        ("IN;DT*,0;LBa", "bc*;PU;", "bc*", "PU;SP0;"),
        ("IN;DT*,0;LBabc*", ";PU;", "", "PU;SP0;"),
        ("IN;DT*,0LBa", "b*;PU;", "b*", "PU;SP0;"),
        ("IN;DT*,", "0;LBab*", "0", ";PU;SP0;"),
        // Another DT, the defaults and a DT without a mode end mode 0, and SM has no mode.
        ("IN;DT*,0;DT*;LBa", "b*", "", "*PU;SP0;"),
        ("IN;DT*,0;DT#,1;LBa", "b#", "", "#PU;SP0;"),
        ("IN;DT*,0;DT;LBa", "b\x03", "", "\x03PU;SP0;"),
        ("IN;DT*,0;IN;LBa", "b\x03", "", "\x03PU;SP0;"),
        ("IN;SM*,0;LBa", "b\x03", "", "\x03PU;SP0;"),
        ("IN;CO\"PD1,", "2\";PU;", "", "\";PU;SP0;"),
        // Polygon mode, which ignores SP.
        ("IN;PM0;PD1,2;", "PD3,4;PM2;FP;", "", "PM2;PU;SP0;"),
        ("IN;PM;PD1,2;PM", "1;PD3,4;", "1", ";PM2;PU;SP0;"),
        ("IN;PM0;PD1,2;PM", "2;FP;", "2", ";PU;SP0;"),
        ("IN;PM0;PD1,2;IN;", "PD3,4;", "", "PU;SP0;"),
        // Its parameter is rounded, and other values change nothing.
        ("IN;PM0;PD1,2;PM-2;", "PD3,4;", "", "PM2;PU;SP0;"),
        ("IN;PM0;PD1,2;PM2.9;", "PD3,4;", "", "PM2;PU;SP0;"),
        ("IN;PM0;PD1,2;PM1.5,7;", "FP;", "", "PU;SP0;"),
        ("IN;PM0;PD1,2;PM000000000000000001.5;", "PD3,4;", "", "PM2;PU;SP0;"),
        ("IN;PM-.5;PD1,2;", "PD3,4;", "", "PU;SP0;"),
        ("IN;PM-.49;PD1,2;", "PD3,4;", "", "PM2;PU;SP0;"),
        // It ignores DT.
        ("IN;PM0;DT*;LBab", "c\x03", "", "\x03PM2;PU;SP0;"),
        ("IN;PM0;DT*,0;LBab", "c\x03", "", "\x03PM2;PU;SP0;"),
        ("IN;DT*,0;PM0;DT#,1;LBab", "c*", "c*", "PM2;PU;SP0;"),
        // A file that stops inside a mnemonic or an escape sequence.
        ("IN;P", "", "", ";PU;SP0;"),
        ("IN;\x1b", "", "", ";PU;SP0;"),
    ]);
}

#[test]
fn a_closed_quoted_parameter_is_complete_at_eof() {
    let end = ending(b"BP1,\"Example artwork\"", b"");
    assert!(end.complete);
    assert_eq!(end.more, 0);
    assert_eq!(end.closing, b";PU;SP0;");

    assert!(!ending(b"BP1,\"Example artwork\",", b"").complete);
}

#[test]
fn a_printer_file_ends_with_the_universal_exit() {
    let pen_up = format!("PU;SP0;{EXIT}");
    let job = format!("{EXIT}@PJL EOJ\r\n{EXIT}");
    let long_job = format!("{EXIT}@pjl job NAME=\"{}", "a".repeat(300));
    let closed_job = format!("{EXIT}@PJL JOB\r\n@PJL EOJ\r\n");
    assert_rows(&[
        ("\x1b%-12", "345X@PJL\r\n", "345X", EXIT),
        ("\x1b%-12345X@PJL SET PAPER", "LENGTH=100\r\n@PJL X\r\n", "LENGTH=100\r\n", EXIT),
        ("\x1b%-12345X@PJL SET PAPER", "", "", &format!("\r\n{EXIT}")),
        ("\x1b%-12345X@PJL ENTER LANG", "UAGE=HPGL2\r\nIN;", "UAGE=HPGL2\r\n", &pen_up),
        (&long_job, "b\"\r\n@PJL\r\n", "b\"\r\n", &job),
        (&closed_job, "@PJL\r\n", "", EXIT),
        ("\x1bE\x1b%0BIN;PD1,2;", "PD3,4;", "", &pen_up),
        // The exit gives back the label terminator and its mode.
        ("\x1b%0BDT*,0;\x1b%-12345X\x1b%0BLBa", "b\x03", "", &format!("\x03{pen_up}")),
        // Raster data is whole before anything else is sent, and PCL takes no HP-GL.
        ("\x1b%0A\x1b*b5Wab", "cde\x1b*b5Wabcde", "cde", EXIT),
        ("\x1b%0A\x1b*b", "5WabcdePU;", "5Wabcde", EXIT),
    ]);
    // The data goes on past the bytes that are known, or the file ends inside it.
    for (known, more, complete) in [(LOOKAHEAD, 4998, true), (LOOKAHEAD - 1, 1023, false), (2, 2, false), (0, 0, false)] {
        let end = ending(b"\x1b%0A\x1b*b5000Wab", &vec![b'c'; known]);
        assert_eq!((end.more, &end.closing[..], end.complete), (more, EXIT.as_bytes(), complete), "{known} bytes are known");
    }
}

#[test]
fn leading_zeros_do_not_change_what_ends_a_plot() {
    // More zeros than the digits of a number that count, and more than the follower keeps.
    for zeros in ["0".repeat(18), "0".repeat(2000)] {
        let count = |digits: &str| format!("\x1b%0A\x1b*b{zeros}{digits}");
        let polygon = |mode: &str| format!("IN;PM0;PD5,5;PM{zeros}{mode};");
        assert_rows(&[
            (&count("5Wab"), "cdefg", "cde", EXIT),
            (&count("12Wab"), "cdefghijklmn", "cdefghijkl", EXIT),
            (&count("0Wab"), "cde", "", EXIT),
            (&count(&format!("2m{zeros}5Wab")), "cdefg", "cde", EXIT),
            (&polygon("2"), "PU;", "", "PU;SP0;"),
            (&polygon("1"), "PU;", "", "PM2;PU;SP0;"),
        ]);
    }
}

#[test]
fn encoded_data_ends_after_a_whole_pair() {
    for seven_bit in [false, true] {
        let number = |v| pe_number(v, seven_bit);
        let start: &[u8] = if seven_bit { b"IN;SP1;PE7" } else { b"IN;SP1;PE" };
        let (x, y) = (number(100_000), number(-70_000));
        assert!(x.len() > 1 && y.len() > 1, "the numbers can be cut");
        let pair = [&b"<="[..], &x, &y].concat();
        let file = [start, &pair, &number(5), &number(6), b";PU;SP0;"].concat();
        let first = start.len() + pair.len();
        assert_eq!(ending(start, &file[start.len()..]).more, 0, "no pair is open yet");
        // From the flags to the last byte of the pair, the pair is finished.
        for cut in start.len() + 1..=first {
            let end = ending(&file[..cut], &file[cut..]);
            assert_eq!(cut + end.more as usize, first, "cut at {cut}");
            assert_eq!(end.closing, b";PU;SP0;");
        }
    }
    // Data that can't be decoded ends at once.
    assert_eq!(ending(b"IN;PE#", b"PD5,5;").more, 0);
}

/// Whole plots with labels, a changed terminator, encoded data, polygons and printer data. The pen
/// is up wherever a file leaves HP-GL.
fn files() -> Vec<Vec<u8>> {
    let pens = [Pen { number: 1, rgb: [0, 0, 0] }, Pen { number: 2, rgb: [255, 0, 0] }];
    let paths = [vec![vec![(0, 0), (4000, 0), (4000, -3000)], vec![(100, 100), (90, 2000)]], vec![vec![(500, 500), (-7000, 800)]]];
    let encoded = write_hpgl2(&pens, &paths);
    let mut seven_bit = b"IN;SP1;PE7<=".to_vec();
    for v in [1016, 20, 3000, -4000, 5, 600] {
        seven_bit.extend(pe_number(v, true));
    }
    seven_bit.extend(b"9");
    for v in [10, 10, 700, 800] {
        seven_bit.extend(pe_number(v, true));
    }
    seven_bit.extend(b";PU;SP0;");
    vec![
        b"IN;SP1;PU0,0;PD409,732,142.5,-88 7,+9;PR;PD10,20,30,40;PU;CI50;PA0,0;AA100,0,90;SP0;".to_vec(),
        b"IN;SP1;PU0,0;PD100,0;LBa;PD5;\x03PD200,0;DT*,1;LBb\x03;PD6*;PU;SM*;CO\"x;LBno\";PD300,300;SM;DT#,0;LBc;PD7#;PD400,0;PU;SP0;".to_vec(),
        b"BP5,\"a;b\";IN;SP2;PM0;PD2000,0,2000,2000;PM1;PD10,10,500,20;PM2;FP;EP;BZ1,2,3,4,500,6,7,8,9,10,11,900;PU;".to_vec(),
        b"IN;SP1;PM0;PD100,0;PM-2;DT*;LBa;\x03PM2.9;PD0,200;PM1.5;EP;PU0,0;PD300,300;PU;".to_vec(),
        encoded.clone(),
        seven_bit,
        [
            &b"\x1b%-12345X@PJL JOB NAME=\"a\"\r\n@PJL ENTER LANGUAGE=HPGL2\r\n"[..],
            &encoded,
            b"\x1b%0A\x1b*r1A\x1b*b3m6WPD;LB;\x1b*rC\x1b%0BSP1;PD700,700;PU;\x1b%-12345X@PJL EOJ\r\n\x1b%-12345X",
        ]
        .concat(),
    ]
}

#[test]
fn a_plot_cut_at_any_byte_draws_only_lines_of_the_file_and_leaves_the_pen_up() {
    for file in files() {
        let whole = shapes(&file);
        assert!(!whole.is_empty());
        for cut in 1..=file.len() {
            let (sent, next) = file.split_at(cut);
            let end = ending(sent, next);
            assert!(end.complete, "cut at {cut} of {:?}", String::from_utf8_lossy(&file));
            let more = usize::try_from(end.more).unwrap();
            let plot = [sent, &next[..more], &end.closing].concat();
            let shown = String::from_utf8_lossy(&plot).into_owned();

            let drawn = shapes(&plot);
            assert!(drawn.len() <= whole.len(), "{shown:?}");
            for (part, all) in drawn.iter().zip(&whole) {
                let (part, all): (Vec<PathEl>, Vec<PathEl>) = (part.path.iter().collect(), all.path.iter().collect());
                assert!(all.starts_with(&part), "{shown:?}: {part:?} is not the start of {all:?}");
            }
            // The next instructions are read as instructions, and only PD draws.
            let after = |next: &[u8]| shapes(&[&plot[..], next].concat()).len();
            assert_eq!(after(b"SP1;PA9000,9000;PU;"), drawn.len(), "the pen is down after {shown:?}");
            assert_eq!(after(b"SP1;PD9000,9000;PU;"), drawn.len() + 1, "an instruction is open after {shown:?}");

            for size in [1, 7] {
                let mut pieces = PlotFollower::new();
                sent.chunks(size).for_each(|piece| pieces.read(piece));
                assert_eq!(pieces.ending(next), end, "pieces of {size} bytes, {shown:?}");
            }
        }
    }
}

#[test]
fn an_endless_instruction_ends_after_the_lookahead() {
    for (digits, more, complete) in [(LOOKAHEAD - 1, LOOKAHEAD - 1, true), (LOOKAHEAD, LOOKAHEAD, true), (LOOKAHEAD + 1, LOOKAHEAD, false)] {
        let next = format!("{},5,6;", "1".repeat(digits));
        let end = ending(b"IN;PD5,", next.as_bytes());
        assert_eq!((end.more, &end.closing[..]), (more as u64, &b";PU;SP0;"[..]), "{digits} digits");
        assert_eq!(end.complete, complete, "{digits} digits");
    }
    // The known bytes end in a number that can go on.
    assert!(!ending(b"IN;PD5,", &[b'1'; LOOKAHEAD]).complete);
    assert!(ending(b"IN;PD5,", &[b'1'; LOOKAHEAD - 1]).complete, "the file ends after the number");
    // A label whose terminator is drawn: the terminator is the last byte that is read, or the one after.
    for (text, more, closing, complete) in
        [(LOOKAHEAD - 1, LOOKAHEAD, "PU;SP0;", true), (LOOKAHEAD, LOOKAHEAD, "*PU;SP0;", false), (LOOKAHEAD + 1, LOOKAHEAD, "*PU;SP0;", false)]
    {
        let next = format!("{}*;PU;", "a".repeat(text));
        let end = ending(b"IN;DT*,0;LB", next.as_bytes());
        assert_eq!((end.more, &end.closing[..], end.complete), (more as u64, closing.as_bytes(), complete), "{text} characters");
    }
    // The file ends with a whole step, or inside one.
    for (file, complete) in [
        ("IN;PD1,2", true),
        ("IN;PU", true),
        ("IN;PD10,", false),
        ("IN;PD1,2,3", false),
        ("IN;BZ1,2,3,4", false),
        ("IN;AA1,2,", false),
        ("IN;DT*;LBa", true),
        ("IN;DT*,0;LBa", false),
    ] {
        assert_eq!(ending(file.as_bytes(), b"").complete, complete, "{file}");
    }
    // A long number in an escape sequence, and a count of data larger than any file.
    let long = [&b"IN;\x1b*b"[..], &[b'0'; 3 * LOOKAHEAD]].concat();
    assert!(ending(&long, b"").closing.ends_with(b"PU;SP0;"));
    let end = ending(b"IN;\x1b*b99999999999999999999999W", &[b'a'; LOOKAHEAD]);
    assert_eq!((end.more, &end.closing[..]), (u64::MAX, &b"PU;SP0;"[..]));
    // A long fraction keeps the count before it.
    let long = [&b"IN;\x1b*b5."[..], &[b'0'; 2 * LOOKAHEAD], b"Wab"].concat();
    assert_eq!(ending(&long, b"cdePU;").more, 3);
}
