use crate::{
    CookContext,
    atomic::{BlurExecutor, MaterialImage, check_cancel},
};
use std::sync::atomic::AtomicBool;

/// What one cook of a pattern node reads, and the device that can draw it.
#[derive(Clone, Copy)]
pub(super) struct PatternInputs<'a> {
    pub context: &'a CookContext<'a>,
    /// Whether each image port has only its base level, in port order.
    pub base_level_only: &'a [bool],
    /// The image under the stamps, for a context without one.
    pub background: Option<&'a MaterialImage>,
    /// The device images of the ports, for those without an image in the context.
    pub device_inputs: &'a [Option<&'a MaterialImage>],
    pub executor: Option<&'a dyn BlurExecutor>,
    pub cancel: Option<&'a AtomicBool>,
}

impl PatternInputs<'_> {
    pub fn check_cancel(&self) -> Result<(), String> {
        check_cancel(self.cancel)
    }
}
