//! The crate's integration tests, linked into one test binary.

// The shared French dictionary fixture refers to the affix module through the crate root.
use craft_proof::affix;

mod affix_compatibility;
mod dictionaries;
mod french_dictionary;
mod french_packs;
mod liturgical_latin;

/// Held by each test that sets the packs folder, which is shared by the whole process.
fn packs_lock() -> std::sync::MutexGuard<'static, ()> {
    static PACKS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    PACKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
