//! Integration tests, built into the library's own test executable.

#[cfg(all(feature = "docx", feature = "odf-text", feature = "wordmodel"))]
mod odf_relative_font_size;

mod common;
mod egui_fork;

#[cfg(all(feature = "docx", feature = "rtf-doc", feature = "wordmodel"))]
mod rtf_docx_columns;

#[cfg(all(feature = "doc-binary", feature = "rtf-doc", feature = "wordmodel"))]
mod rtf_doc_binary_styles;

mod families;
mod features;
mod font_subset;
mod lints;
#[cfg(all(feature = "docx", feature = "odf-text", feature = "wordmodel"))]
mod odf_docx;
mod wasm_javascript;
