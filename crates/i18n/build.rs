//! Pack the existing locale data losslessly for browser builds; native providers stay static.

use std::io::Write as _;
use std::path::PathBuf;

fn main() {
    if let Err(error) = pack() {
        println!("cargo::error=packing locale data: {error}");
    }
}

fn pack() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is missing")?);
    let mut declarations = String::new();
    for name in ["numbers", "dates", "collation"] {
        let input = format!("data/{name}.postcard");
        println!("cargo::rerun-if-changed={input}");
        let bytes = std::fs::read(&input)?;
        if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
            return Err(format!("{input} is outside the browser locale-data size budget").into());
        }
        let mut compressed = Vec::new();
        {
            let mut encoder = brotli::CompressorWriter::new(&mut compressed, 4096, 11, 22);
            encoder.write_all(&bytes)?;
        }
        std::fs::write(out.join(format!("{name}.br")), compressed)?;
        if name == "collation" {
            declarations.push_str("#[cfg(any(test, feature = \"collate\"))]\n");
        }
        if name == "dates" {
            declarations.push_str("#[cfg(any(test, feature = \"dates\"))]\n");
        }
        declarations.push_str(&format!(
            "const {}: (&[u8], usize) = (include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{name}.br\")), {});\n",
            name.to_ascii_uppercase(),
            bytes.len()
        ));
    }
    std::fs::write(out.join("locale_blobs.rs"), declarations)?;
    Ok(())
}
