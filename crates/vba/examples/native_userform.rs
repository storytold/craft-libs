#[path = "support/native.rs"]
mod fixture;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("usage: native_userform output-vbaProject.bin")?;
    std::fs::write(path, fixture::project(std::env::args_os().any(|arg| arg == "--unsupported"))?)?;
    Ok(())
}
