//! Build and load the example, or open a guide in a directory passed by the operator.

#[path = "../fixtures/example.rs"]
mod fixture;

use std::error::Error;

use cap_std::{ambient_authority, fs::Dir};

fn main() -> Result<(), Box<dyn Error>> {
    let temporary;
    let folder = if let Some(path) = std::env::args_os().nth(1) {
        Dir::open_ambient_dir(path, ambient_authority())?
    } else {
        temporary = tempfile::tempdir()?;
        let folder = Dir::open_ambient_dir(temporary.path(), ambient_authority())?;
        folder.write("style-guide.json", fixture::MANIFEST)?;
        folder.write("house.thmx", fixture::house_theme()?)?;
        folder
    };
    let guide = craft_style_guide::load(folder.open("style-guide.json")?, |name| folder.open(name))?;
    println!("{} · {}", guide.name, guide.theme_file);
    println!("Major font: {}", guide.theme.fonts.major.latin);
    println!("Minor font: {}", guide.theme.fonts.minor.latin);
    for (name, style) in &guide.styles {
        println!("{name}: page {:?} pt, slide {:?} pt", style.page.as_ref().map(|s| s.size_pt), style.slide.as_ref().map(|s| s.size_pt));
    }
    Ok(())
}
