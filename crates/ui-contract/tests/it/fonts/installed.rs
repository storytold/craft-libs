//! The index of the installed fonts.

use std::process::Command;

use craft_ui::fonts::system_ui_face;
use craft_ui::testing::trial;

const CHILD: &str = "CRAFT_UI_CONTRACT_NO_FONTS_TEST";

/// Each case runs in its own process because fontconfig reads its configuration once. The cases are no font, a static
/// font, a variable font, and that font with the minimum of its weight axis above the maximum and a weight class of 600,
/// which its default of 400 does not match.
#[trial]
fn the_index_reflects_fontconfigs_fonts() {
    if craft_font_os_fontconfig::has_fonts().is_none() {
        eprintln!("Skipping the_index_reflects_fontconfigs_fonts: fontconfig is missing.");
        return;
    }
    if let Ok(case) = std::env::var(CHILD) {
        // The weight that the semibold face draws at: 400 when it is the regular face or the axis takes no weight.
        let semibold = match case.as_str() {
            "none" => None,
            "static" | "backward" => Some(400),
            "variable" => Some(600),
            other => panic!("there is no case {other}"),
        };
        assert_eq!(craft_font_os_fontconfig::has_fonts(), Some(semibold.is_some()));
        assert_eq!(system_ui_face().map(|face| face.semibold_weight), semibold);
        return;
    }
    run_child("none", None);
    run_child("static", Some(include_bytes!("../../fonts/NotoSans-test.ttf")));
    let variable = include_bytes!("../../../../font-subset/tests/data/orbitron/Orbitron[wght].ttf");
    run_child("variable", Some(variable));
    run_child("backward", Some(&with_weight_class(super::with_backward_axis(variable), 600)));
}

/// `font` with `weight` as the weight class of its `OS/2` table.
fn with_weight_class(mut font: Vec<u8>, weight: u16) -> Vec<u8> {
    let tables = skrifa::raw::FontRef::new(&font).expect("the font").table_directory;
    let record = tables.table_records().iter().find(|r| r.tag() == skrifa::Tag::new(b"OS/2")).expect("OS/2");
    // The version and the average width, of two bytes each, come before the weight class.
    let at = record.offset() as usize + 4;
    font[at..at + 2].copy_from_slice(&weight.to_be_bytes());
    font
}

fn run_child(case: &str, font: Option<&[u8]>) {
    let root = std::env::temp_dir().join(format!("craft-ui-contract-fonts-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    if let Some(font) = font {
        let fonts = root.join("fonts");
        std::fs::create_dir(&fonts).unwrap();
        std::fs::write(fonts.join("test.ttf"), font).unwrap();
    }
    let config = root.join("fonts.conf");
    let dir = root.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
    let text = format!("<?xml version=\"1.0\"?><fontconfig><dir>{dir}/fonts</dir><cachedir>{dir}/cache</cachedir></fontconfig>");
    std::fs::write(&config, text).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fonts::installed::the_index_reflects_fontconfigs_fonts"])
        .env(CHILD, case)
        .env("FONTCONFIG_FILE", &config)
        .env_remove("FONTCONFIG_SYSROOT")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success() && stdout.contains("1 passed"), "{case}: {stdout}{stderr}");
    assert!(!stderr.contains("Skipping"), "{case}: {stderr}");
    assert!(!stderr.contains("panicked") && !stderr.contains("index failed"), "{case}: {stderr}");
}
