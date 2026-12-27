#[path = "support/containers.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/native.rs"]
mod native_fixture;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: native_containers OUTPUT_DIRECTORY")?;
    std::fs::create_dir_all(&path)?;
    std::fs::write(std::path::Path::new(&path).join("NativeContainer.frm"), fixture::frm(0))?;
    std::fs::write(std::path::Path::new(&path).join("NativeContainer.frx"), fixture::frx(24, 0)?)?;
    Ok(())
}
