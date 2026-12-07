//! Sets `no_dwg_bridge` on the targets built without acadrust (see Cargo.toml): the DWG functions
//! there return an error that says to use DXF. Sets `dwg_in_process_only` where acadrust builds
//! but a worker process can't run (the web build): the worker functions then call the bridge in
//! the caller's own thread.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(no_dwg_bridge)");
    println!("cargo::rustc-check-cfg=cfg(dwg_in_process_only)");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os == "freebsd" && arch == "aarch64" {
        println!("cargo::rustc-cfg=no_dwg_bridge");
    } else if arch == "wasm32" {
        println!("cargo::rustc-cfg=dwg_in_process_only");
    }
}
