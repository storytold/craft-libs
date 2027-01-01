//! `Env::folder` and `Env::collator`: the text folding and the sort order of the interface's language.

use super::{Env, EnvView, Scoped};
use craft_i18n::{Collator, Folder};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

impl Scoped {
    /// The language code of the host's interface language, English without a host or a catalog.
    fn language_code(&self) -> &str {
        self.host.as_ref().map_or("en", |host| host.language_code())
    }

    /// The folder of the host's interface language.
    fn language_folder(&self) -> Folder {
        Folder::new(self.language_code())
    }

    /// The collator of the host's interface language, built once per language.
    fn language_collator(&self) -> Arc<Collator> {
        static BUILT: OnceLock<Mutex<HashMap<String, Arc<Collator>>>> = OnceLock::new();
        let code = self.language_code();
        let mut built = BUILT.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(built.entry(code.to_owned()).or_insert_with_key(|code| Arc::new(Collator::new(code))))
    }
}

impl Env {
    /// [`folder`](Self::folder) for the running viewport, whose host every scope in it shares: for a text layout, which
    /// has no scope.
    pub(crate) fn folder_of(ctx: &egui::Context) -> Folder {
        Self::host_of(ctx).map_or_else(|| Folder::new("en"), |host| Folder::new(host.language_code()))
    }

    /// Folds text for search in the interface's language, the host's, also in a scope with words of its own: case and
    /// accents ignored, dotted and dotless i by locale. Texts in capitals follow the same language.
    pub fn folder(&self) -> Folder {
        self.language_folder()
    }

    /// Orders text in the interface's language, with runs of digits by value (`Layer 2` before `Layer 10`).
    pub fn collator(&self) -> Arc<Collator> {
        self.language_collator()
    }
}

impl EnvView<'_> {
    /// [`Env::folder`] for the env a component's context reads.
    pub fn folder(&self) -> Folder {
        self.scoped.language_folder()
    }

    /// [`Env::collator`] for the env a component's context reads.
    pub fn collator(&self) -> Arc<Collator> {
        self.scoped.language_collator()
    }
}
