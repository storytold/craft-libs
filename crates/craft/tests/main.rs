//! Integration tests, built into the library's own test executable.

mod common;
mod egui_fork;
mod families;
mod features;
#[cfg(all(feature = "docx", feature = "odf-text", feature = "wordmodel"))]
mod odf_docx;
