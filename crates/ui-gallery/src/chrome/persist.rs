//! What the viewer keeps between runs. On the desktop it is the gallery's `config.toml`; the web has no file system,
//! so the settings live in memory for the tab's lifetime.

use crate::viewer::GallerySettings;
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
mod store {
    use super::{GallerySettings, Instant};
    use craft_settings::{LoadReport, Location, SaveStatus, SettingsStore, Source};

    /// The settings file and what loading and saving it told the user.
    pub struct Persisted {
        store: SettingsStore<GallerySettings>,
        notes: Vec<String>,
        /// How many of `notes`, from the first, were shown or held a close.
        told: usize,
        save_error: Option<String>,
    }

    impl Persisted {
        /// The settings in the gallery's `config.toml`.
        pub fn open() -> Self {
            let (store, report) = SettingsStore::<GallerySettings>::open(Location::Auto);
            Persisted::new(store, &report)
        }

        /// `store`, which `report` describes.
        pub fn new(store: SettingsStore<GallerySettings>, report: &LoadReport) -> Self {
            Persisted { store, notes: load_notes(report), told: 0, save_error: None }
        }

        /// The settings now.
        pub fn get(&self) -> &GallerySettings {
            self.store.get()
        }

        /// Records `settings`; whether they changed.
        pub fn set(&mut self, settings: GallerySettings) -> bool {
            self.store.set(settings)
        }

        /// Writes the settings now. The notes then tell whether the save reset a setting or moved a damaged file aside.
        pub fn save(&mut self) {
            self.save_error = self.store.flush().err().map(|error| error.to_string());
            self.note_save();
        }

        /// Whether opening or saving the settings added a note since the last call. A failed save does not count.
        pub(in crate::chrome) fn take_untold(&mut self) -> bool {
            let told = std::mem::replace(&mut self.told, self.notes.len());
            told < self.notes.len()
        }

        /// Notes what the last save did to the file besides writing it.
        fn note_save(&mut self) {
            for moved in self.store.take_moved_aside() {
                self.notes.push(format!("A damaged settings file was moved aside to {}", moved.display()));
            }
            self.notes.extend(reset_note(self.store.take_reset_values().len()));
        }

        /// Saves what is due; the next time to tick, and the settings another process changed, if any.
        pub fn tick(&mut self, now: Instant) -> (Option<Instant>, Option<GallerySettings>) {
            let tick = self.store.tick(now);
            match tick.status {
                SaveStatus::Failed(error) => self.save_error = Some(error.to_string()),
                SaveStatus::Saved => self.save_error = None,
                _ => {}
            }
            self.note_save();
            (tick.next_deadline, self.take_merged_change())
        }

        /// Takes the merged settings after a save changed what the viewer should show.
        pub(in crate::chrome) fn take_merged_change(&mut self) -> Option<GallerySettings> {
            self.store.take_merged_change().then(|| self.store.get().clone())
        }

        /// What the status bar says about the settings.
        pub fn notes(&self) -> Vec<String> {
            let mut parts = self.notes.clone();
            parts.extend(self.save_error.iter().map(|error| format!("Settings were not saved: {error}")));
            parts
        }
    }

    /// What opening the settings told that the user should know.
    fn load_notes(report: &LoadReport) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(moved) = &report.broken_moved_to {
            notes.push(format!("A damaged settings file was moved aside to {}", moved.display()));
        }
        if let Some(backup) = &report.restored_from {
            notes.push(format!("The settings file could not be used, so its backup {} was read", backup.display()));
        }
        if let Some(reason) = &report.read_only {
            notes.push(format!("Settings are read-only: {reason}"));
        }
        if let Source::Legacy(from) = &report.source {
            notes.push(format!("Settings were imported from {}", from.display()));
        }
        notes.extend(reset_note(report.section_errors.len()));
        notes.extend(report.warning.iter().cloned());
        notes
    }

    /// The note for `count` settings that could not be read; none for zero.
    fn reset_note(count: usize) -> Option<String> {
        match count {
            0 => None,
            1 => Some("1 setting was reset to its default".to_owned()),
            _ => Some(format!("{count} settings were reset to their defaults")),
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod store {
    use super::{GallerySettings, Instant};

    /// The settings of this tab.
    pub struct Persisted {
        settings: GallerySettings,
    }

    impl Persisted {
        /// Settings at their defaults.
        pub fn open() -> Self {
            Persisted { settings: GallerySettings::default() }
        }

        /// The settings now.
        pub fn get(&self) -> &GallerySettings {
            &self.settings
        }

        /// Records `settings`; nothing waits to be saved, so this is always false.
        pub fn set(&mut self, settings: GallerySettings) -> bool {
            self.settings = settings;
            false
        }

        /// Nothing is written on the web.
        pub fn save(&mut self) {}

        /// The web has no notes about the settings.
        pub(in crate::chrome) fn take_untold(&mut self) -> bool {
            false
        }

        /// Nothing is due on the web.
        pub fn tick(&mut self, _now: Instant) -> (Option<Instant>, Option<GallerySettings>) {
            (None, None)
        }

        /// Settings on the web have no outside edits to merge.
        pub(in crate::chrome) fn take_merged_change(&mut self) -> Option<GallerySettings> {
            None
        }

        /// The web has nothing to report about the settings.
        pub fn notes(&self) -> Vec<String> {
            Vec::new()
        }
    }
}

pub use store::Persisted;
