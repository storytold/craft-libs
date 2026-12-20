//! Rendering intents.

/// How a colour-managed reader maps colours into the output colour space
/// (ISO 32000-1:2008, section 8.6.5.8).
#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
#[allow(missing_docs)]
pub enum RenderingIntent {
    Perceptual,
    RelativeColorimetric,
    Saturation,
    AbsoluteColorimetric,
}

impl RenderingIntent {
    #[cfg(feature = "raster-images")]
    pub(crate) fn to_pdf(self) -> pdf_writer::types::RenderingIntent {
        match self {
            RenderingIntent::Perceptual => pdf_writer::types::RenderingIntent::Perceptual,
            RenderingIntent::RelativeColorimetric => {
                pdf_writer::types::RenderingIntent::RelativeColorimetric
            }
            RenderingIntent::Saturation => pdf_writer::types::RenderingIntent::Saturation,
            RenderingIntent::AbsoluteColorimetric => {
                pdf_writer::types::RenderingIntent::AbsoluteColorimetric
            }
        }
    }
}
