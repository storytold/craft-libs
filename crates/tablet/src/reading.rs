//! A numeric sample and its producer's rotation evidence, kept together.

use crate::Sample;

/// A pen reading with rotation provenance. The existing [`Sample`] remains source-compatible.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Reading {
    /// Numeric axes, in their existing units and with their existing fallback values.
    pub sample: Sample,
    /// A valid reading (including zero), known absence, or unavailable producer evidence.
    pub rotation_available: Option<bool>,
}

impl Reading {
    /// Pair the sample with evidence from the same producer update. An invalid angle is absent.
    pub fn new(sample: Sample, rotation_available: Option<bool>) -> Self {
        Self { rotation_available: if sample.rotation.is_finite() { rotation_available } else { Some(false) }, sample }
    }
}

impl From<Sample> for Reading {
    fn from(sample: Sample) -> Self {
        Self::new(sample, None)
    }
}

/// The same keep/clear distinction as [`crate::pen::Update`], retaining producer evidence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReadingUpdate {
    /// An unrelated event leaves the current reading unchanged.
    Keep,
    /// A new reading, or another pointer/the pen leaving.
    Set(Option<Reading>),
}

#[cfg(test)]
#[path = "reading/tests.rs"]
mod tests;
