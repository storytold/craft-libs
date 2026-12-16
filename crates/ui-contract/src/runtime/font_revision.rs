//! A scalar key for cache inputs that depend on egui's live font definitions.

use crate::runtime::egui::memory;
use egui::Context;

#[derive(Clone)]
struct FontRevisionEpoch {
    revision: egui::epaint::text::FontCacheRevision,
    epoch: u64,
}

/// Marks fonts used and returns a context-local generation that changes whenever `set_fonts` changes definitions.
pub fn generation(ctx: &Context) -> u64 {
    let revision = ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used());
    let key = memory::unique("craft-ui-font-revision-epoch");
    memory::locked(ctx, |data| {
        let mut state = data.get_temp::<FontRevisionEpoch>(key).unwrap_or_else(|| FontRevisionEpoch { revision: revision.clone(), epoch: 0 });
        if state.revision != revision {
            state.revision = revision;
            state.epoch = state.epoch.wrapping_add(1);
        }
        let epoch = state.epoch;
        data.insert_temp(key, state);
        epoch
    })
}
