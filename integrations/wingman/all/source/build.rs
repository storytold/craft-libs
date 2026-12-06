// Cargo supplies this proc-macro package its own OUT_DIR for projected sources.
// No target-specific configuration and no build-time downloads are necessary.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
}
