//! Equations read from RTF math zones (storytold/wordcraft#7231). The zones are written by hand
//! from the RTF 1.9.1 specification's "Math" section: `{\mmath{\*\moMath …}{\mmathPict …}}`, with
//! the Office Math element names of ECMA-376 Part 1 §22.1 as control words.

use super::*;
use craft_math::math::{FracKind, MNode, parse_linear, to_linear};

/// A picture group, as the zone's `\mmathPict` holds one.
fn pict() -> Result<String, String> {
    let pixels = image::RgbaImage::from_pixel(1, 1, image::Rgba([40, 80, 160, 255]));
    let mut png = Vec::new();
    pixels.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let hex: String = png.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{{\\pict\\pngblip\\picwgoal1440\\pichgoal720 {hex}}}"))
}

/// A run as Word writes one: math italic, in the math font.
fn run(text: &str) -> String {
    format!("{{\\mr\\mscr0\\msty2 \\rtlch\\fcs1 \\af1 \\ltrch\\fcs0 \\i\\f1 {text}}}")
}

/// A document with one math zone between two words, with the zone's picture.
fn doc(math: &str, display: bool) -> Result<String, String> {
    let omath = format!("{{\\*\\moMath {math}}}");
    let zone = if display { format!("{{\\*\\moMathPara {{\\*\\moMathParaPr{{\\mjc centerGroup}}}}{omath}}}") } else { omath };
    Ok(format!(
        "{{\\rtf1\\ansi{{\\fonttbl{{\\f0 Arial;}}{{\\f1 Cambria Math;}}}}\\f0 Before {{\\mmath {zone}{{\\mmathPict {}}}}} after\\par}}",
        pict()?
    ))
}

/// An equation read: its tree and whether it is a display equation.
type Equation = (Vec<MNode>, bool);

/// The equations, the number of pictures and the text of the first paragraph.
fn read(src: &str) -> Result<(Vec<Equation>, usize, String), String> {
    let f = parse(src.as_bytes())?;
    let Some(FBlock::Para(p)) = f.blocks.first() else { return Err("no paragraph".into()) };
    let equations = p
        .inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Equation { linear, display } => Some((parse_linear(linear), *display)),
            _ => None,
        })
        .collect();
    let pictures = p.inlines.iter().filter(|i| matches!(i, Inline::Image(_))).count();
    Ok((equations, pictures, p.text()))
}

#[test]
fn a_math_zone_is_an_equation_not_its_picture() -> Result<(), String> {
    let fraction = format!("{{\\mf{{\\mfPr{{\\mtype bar}}{{\\mctrlPr\\f1 }}}}{{\\mnum{}}}{{\\mden{}}}}}", run("p"), run("q"));
    let radical = format!("{{\\mrad{{\\mradPr{{\\mdegHide on}}{{\\mctrlPr\\f1 }}}}{{\\mdeg}}{{\\me{}}}}}", run("x"));
    let row = |a: &str, b: &str| format!("{{\\mmr{{\\me{}}}{{\\me{}}}}}", run(a), run(b));
    let matrix = format!(
        "{{\\mm{{\\mmPr{{\\mmcs{{\\mmc{{\\mmcPr{{\\mcount 2}}{{\\mmcJc center}}}}}}}}{{\\mctrlPr\\f1 }}}}{}{}}}",
        row("a", "b"),
        row("c", "d")
    );
    for (math, display) in [(&fraction, false), (&radical, false), (&matrix, true)] {
        let (equations, pictures, text) = read(&doc(math, display)?)?;
        assert_eq!(pictures, 0, "the zone's picture repeats the equation: {math}");
        let [(nodes, shown)] = equations.as_slice() else { return Err(format!("one equation: {equations:?}")) };
        assert_eq!(*shown, display, "{math}");
        assert!(text.starts_with("Before ") && text.ends_with(" after"), "the text around the zone stays: {text:?}");
        match nodes.as_slice() {
            [MNode::Frac { kind: FracKind::Bar, num, den }] if math == &fraction => {
                assert_eq!((to_linear(num), to_linear(den)), ("p".into(), "q".into()))
            }
            [MNode::Rad { deg, e, .. }] if math == &radical => assert_eq!((to_linear(deg), to_linear(e)), (String::new(), "x".into())),
            [MNode::Matrix { rows, .. }] if math == &matrix => {
                let cells: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| to_linear(c)).collect()).collect();
                assert_eq!(cells, [["a", "b"], ["c", "d"]]);
            }
            other => return Err(format!("{math} read as {other:?}")),
        }
    }
    // The document model holds it as an equation object.
    let d = import(doc(&fraction, false)?.as_bytes())?;
    let p = d.body.iter().find_map(|b| b.as_para()).ok_or("a paragraph")?;
    assert!(p.objects.iter().any(|o| matches!(o, InlineObject::Equation { .. })), "{:?}", p.objects);
    assert!(!p.objects.iter().any(|o| matches!(o, InlineObject::Image { .. })), "{:?}", p.objects);
    Ok(())
}

/// The specification's own form: a property's value is its group's text, an argument's text
/// needs no `\mr`, and a math letter is a `\u` surrogate pair with its fallback characters.
#[test]
fn property_values_and_bare_argument_text_are_read() -> Result<(), String> {
    let math = r"{\md{\mdPr{\mbegChr [}{\mendChr \'5d}}{\me{\mr x}}}{\mr +}{\mf{\mfPr{\mctrlPr}{\mtype skw}} {\mnum\u-10187?\u-9138?} {\mden\u-10187?\u-9137?}}";
    let (equations, _, _) = read(&doc(math, false)?)?;
    let [(nodes, _)] = equations.as_slice() else { return Err(format!("one equation: {equations:?}")) };
    let [MNode::Delim { beg, end, .. }, MNode::Run(_), MNode::Frac { kind, num, den }] = nodes.as_slice() else { return Err(format!("{nodes:?}")) };
    assert_eq!(*kind, FracKind::Skewed);
    assert_eq!((to_linear(num), to_linear(den)), ("\u{1D44E}".into(), "\u{1D44F}".into()));
    assert_eq!((*beg, *end), (Some('['), Some(']')));
    Ok(())
}

/// Without an equation to read, the zone's picture is what the reader has of it.
#[test]
fn a_zone_without_a_readable_equation_keeps_its_picture() -> Result<(), String> {
    let huge = run(&"x".repeat(400_000));
    for math in [String::new(), r"{\mfPr{\mtype bar}}".to_owned(), huge] {
        let (equations, pictures, text) = read(&doc(&math, false)?)?;
        assert!(equations.is_empty(), "{equations:?}");
        assert_eq!(pictures, 1);
        assert!(text.starts_with("Before ") && text.ends_with(" after"), "{}", text.len());
    }
    Ok(())
}

/// Hostile zones: nested past the group limit, a zone inside a run, other destinations inside an
/// equation, properties out of range, unbalanced groups. None panics, and the text after a
/// balanced zone is still read.
#[test]
fn hostile_math_zones_are_harmless() -> Result<(), String> {
    let deep = format!("{}{}{}", r"{\me".repeat(700), run("x"), "}".repeat(700));
    let zones = [
        deep,
        r"{\mr a{\mmath{\*\moMath{\mr b}}}{\pict\pngblip 00}{\field{\*\fldinst PAGE}{\fldrslt 1}}{\*\bkmkstart b}\par c}".to_owned(),
        r"{\mr\msty99\mscr-4 a}{\msty}{\mr{\mrPr{\msty p}{\mnor}} b}\mf\mnum".to_owned(),
    ];
    for math in zones {
        let src = format!("{{\\rtf1\\ansi {{\\mmath{{\\*\\moMath {math}}}}}\\par Tail\\par}}");
        let f = parse(src.as_bytes())?;
        assert!(f.blocks.iter().any(|b| matches!(b, FBlock::Para(p) if p.text().contains("Tail"))), "{math}");
        // Cut anywhere, the file still reads.
        for cut in (0..src.len()).step_by(7) {
            parse(src.as_bytes().get(..cut).unwrap_or_default()).ok();
        }
    }
    Ok(())
}
/// The flow carries an equation in the linear format only. Where that format read back would be
/// another equation (a `2` before a fraction joins its numerator), the zone stays its picture
/// instead of becoming a wrong equation.
#[test]
fn an_equation_the_linear_format_would_change_stays_its_picture() -> Result<(), String> {
    let math = format!("{}{{\\mf{{\\mfPr}}{{\\mnum{}}}{{\\mden{}}}}}", run("2"), run("a"), run("b"));
    let (equations, pictures, _) = read(&doc(&math, false)?)?;
    match equations.as_slice() {
        [] => assert_eq!(pictures, 1),
        [(nodes, _)] => {
            let Some(MNode::Frac { num, .. }) = nodes.last() else { return Err(format!("{nodes:?}")) };
            assert_eq!((to_linear(num), pictures), ("a".into(), 0), "{nodes:?}");
        }
        more => return Err(format!("{more:?}")),
    }
    Ok(())
}
