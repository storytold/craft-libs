//! The index of the installed fonts.

use std::process::Command;

use craft_ui::fonts::system_ui_face;
use craft_ui::testing::trial;

const CHILD: &str = "CRAFT_UI_CONTRACT_NO_FONTS_TEST";

/// Each case runs in its own process because fontconfig reads its configuration once.
#[trial]
fn the_index_reflects_fontconfigs_fonts() {
    if craft_font_os_fontconfig::has_fonts().is_none() {
        eprintln!("Skipping the_index_reflects_fontconfigs_fonts: fontconfig is missing.");
        return;
    }
    if let Ok(case) = std::env::var(CHILD) {
        let has_font = case.parse::<bool>().unwrap();
        assert_eq!(craft_font_os_fontconfig::has_fonts(), Some(has_font));
        assert_eq!(system_ui_face().is_some(), has_font);
        return;
    }
    run_child(false);
    run_child(true);
}

fn run_child(has_font: bool) {
    let root = std::env::temp_dir().join(format!("craft-ui-contract-fonts-{}-{has_font}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    if has_font {
        let fonts = root.join("fonts");
        std::fs::create_dir(&fonts).unwrap();
        std::fs::write(fonts.join("NotoSans-test.ttf"), include_bytes!("../../fonts/NotoSans-test.ttf")).unwrap();
    }
    let config = root.join("fonts.conf");
    let dir = root.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
    let text = format!("<?xml version=\"1.0\"?><fontconfig><dir>{dir}/fonts</dir><cachedir>{dir}/cache</cachedir></fontconfig>");
    std::fs::write(&config, text).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fonts::installed::the_index_reflects_fontconfigs_fonts"])
        .env(CHILD, has_font.to_string())
        .env("FONTCONFIG_FILE", &config)
        .env_remove("FONTCONFIG_SYSROOT")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success() && stdout.contains("1 passed"), "{stdout}{stderr}");
    assert!(!stderr.contains("Skipping"), "{stderr}");
    assert!(!stderr.contains("panicked") && !stderr.contains("index failed"), "{stderr}");
}
