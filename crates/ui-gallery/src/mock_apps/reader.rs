//! Scene F, the reader (PdfCraft): page thumbnails, page view, find bar, comments, a form field.
//!
//! The columns follow Acrobat's Organize pages and Comments views: page thumbnails at the left, the page view with
//! its find bar in the centre, the Comments panel at the right. Every part is a shared component; the only mock
//! content is the document (the pages crate's demo pages), the threads and a form field made of ordinary controls
//! laid over a page.

use egui::Ui;

#[cfg(all(feature = "pages", feature = "review", feature = "text"))]
mod parts;

/// Shows the scene in the room `ui` gives it.
pub fn show(ui: &mut Ui) {
    #[cfg(all(feature = "pages", feature = "review", feature = "text"))]
    parts::show(ui);
    #[cfg(not(all(feature = "pages", feature = "review", feature = "text")))]
    {
        use craft_ui::contract::ShowContainer as _;
        craft_ui::layout_components::Stack::new().fill().show(ui, |_, _| {});
    }
}
