//! Integration tests, built into the library's own test executable.

mod cancellation;
mod contracts;
#[path = "cos/main.rs"]
mod cos;
#[path = "crypt/main.rs"]
mod crypt;
#[path = "filters/main.rs"]
mod filters;
mod font_tables;
mod hard_edges;
mod image_alpha_is_shape;
mod image_default_spaces;
mod image_smoothing;
mod image_soft_masks;
mod interpretation;
mod knockout;
mod knockout_backdrop;
mod knockout_shape;
#[path = "optional_content/main.rs"]
mod optional_content;
mod plates;
mod print_color;
mod settings;
mod structure_types;
mod svg_writing;
mod testing_pdf;
mod text_fill_stroke;
mod unicode_writing;
mod upstream_compatibility;
mod upstream_raster;
mod writing;
