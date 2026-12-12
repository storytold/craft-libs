//! Integration tests, built into the library's own test executable.

mod common;
mod egui_fork;

#[cfg(all(feature = "docx", feature = "rtf-doc", feature = "wordmodel"))]
mod rtf_docx_columns;

mod families;
mod features;
