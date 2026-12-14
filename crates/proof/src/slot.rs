//! The installed Hunspell dictionary of a proofing language, in one shape for every language:
//! found on first use, replaced with [`DictSlot::install`] and forgotten with [`DictSlot::reload`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::affix::AffixDict;

/// A dictionary a language reads: the affix engine's ([`AffixDict`]) or Turkish's own.
pub(crate) trait Dictionary: Default + Send + Sync {
    /// The installed `.aff` and `.dic` files, read.
    fn load(aff: &Path, dic: &Path) -> Result<Self, String>;
    /// Hunspell `.aff` and `.dic` text (decoded to UTF-8), parsed.
    fn parse(aff: &str, dic: &str) -> Result<Self, String>;
    /// No words: the language has no spelling marks.
    fn is_empty(&self) -> bool;
}

impl Dictionary for AffixDict {
    fn load(aff: &Path, dic: &Path) -> Result<Self, String> {
        crate::hunspell::load(aff, dic)
    }

    fn parse(aff: &str, dic: &str) -> Result<Self, String> {
        AffixDict::from_hunspell(aff, dic, &[])
    }

    fn is_empty(&self) -> bool {
        AffixDict::is_empty(self)
    }
}

/// What every language's slot answers, whatever its dictionary type (the language table in
/// lib.rs holds them side by side).
pub(crate) trait Slot: Sync {
    /// See [`DictSlot::name`].
    fn name(&self) -> &'static str;
    /// See [`DictSlot::installed_path`].
    fn installed_path(&self) -> Option<PathBuf>;
    /// See [`DictSlot::has_dictionary`].
    fn has_dictionary(&self) -> bool;
    /// See [`DictSlot::reload`].
    fn reload(&self);
    /// See [`DictSlot::names`].
    #[cfg(test)]
    fn names(&self) -> &'static [&'static str];
}

impl<D: Dictionary> Slot for DictSlot<D> {
    fn name(&self) -> &'static str {
        DictSlot::name(self)
    }

    fn installed_path(&self) -> Option<PathBuf> {
        DictSlot::installed_path(self)
    }

    fn has_dictionary(&self) -> bool {
        DictSlot::has_dictionary(self)
    }

    fn reload(&self) {
        DictSlot::reload(self);
    }

    #[cfg(test)]
    fn names(&self) -> &'static [&'static str] {
        DictSlot::names(self)
    }
}

/// The dictionary in use and whether it came from [`DictSlot::install`] rather than a file on
/// disk (it then has no file to report, even if a matching file also happens to exist): one lock,
/// so a reload and an install can't interleave their two fields.
struct State<D> {
    dict: Option<Arc<D>>,
    in_memory: bool,
    /// Counts reloads, so a load that started before one is not kept.
    reloads: u64,
}

/// One language's dictionary.
pub(crate) struct DictSlot<D> {
    /// File names the dictionary may have, the usual one first (also the key of its load error).
    names: &'static [&'static str],
    /// The language's English name, for the log.
    english: &'static str,
    state: RwLock<State<D>>,
}

impl<D: Dictionary> DictSlot<D> {
    pub(crate) const fn new(names: &'static [&'static str], english: &'static str) -> Self {
        DictSlot { names, english, state: RwLock::new(State { dict: None, in_memory: false, reloads: 0 }) }
    }

    fn read(&self) -> RwLockReadGuard<'_, State<D>> {
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, State<D>> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// The Hunspell name the dictionary is known by (`pl_PL`): the first of its file names.
    pub(crate) fn name(&self) -> &'static str {
        self.names.first().copied().unwrap_or_default()
    }

    /// The file names the dictionary may have, the usual one first.
    #[cfg(test)]
    pub(crate) fn names(&self) -> &'static [&'static str] {
        self.names
    }

    /// The dictionary: the installed one (read on first use), one given with [`Self::install`], or
    /// an empty one when none is available (the language's spelling is off then).
    pub(crate) fn get(&self) -> Arc<D> {
        let reloads = {
            let s = self.read();
            if let Some(d) = s.dict.as_ref() {
                return d.clone();
            }
            s.reloads
        };
        let (loaded, registered) = self.load_installed();
        self.keep(reloads, Arc::new(loaded), registered)
    }

    /// Keep a dictionary loaded after `reloads` reloads (`in_memory`: it is a registered pair, with
    /// no file). If the folder was reloaded since, the load may have read the old folder: it serves
    /// this one check and the next one loads again.
    fn keep(&self, reloads: u64, loaded: Arc<D>, in_memory: bool) -> Arc<D> {
        let mut s = self.write();
        if s.reloads != reloads {
            return s.dict.clone().unwrap_or(loaded);
        }
        // Another thread (or an install) may have filled it meanwhile: that one wins.
        if let Some(d) = s.dict.as_ref() {
            return d.clone();
        }
        s.dict = Some(loaded.clone());
        s.in_memory = in_memory;
        loaded
    }

    /// The dictionary found for the language now, and whether it is a registered pair (which has
    /// no file): the dictionaries folders first, then a registered pair, then the packs and the
    /// system's folders.
    fn load_installed(&self) -> (D, bool) {
        use crate::registered::Located;
        let name = self.name();
        let failed = |e: String| {
            log::warn!("{} spelling: {e}", self.english);
            D::default()
        };
        match crate::registered::locate(self.names) {
            Located::File(aff, dic) => (crate::hunspell::note_load(name, &dic, D::load(&aff, &dic)).unwrap_or_else(failed), false),
            Located::Registered(pair) => match crate::hunspell::note_load(name, &pair.label, D::parse(&pair.aff, &pair.dic)) {
                Ok(d) => (d, true),
                // The next source serves the language, and the pair's error stays reported.
                Err(e) => {
                    log::warn!("{} spelling: {e}; trying the next dictionary", self.english);
                    let next = crate::registered::behind_registered(self.names).map(|(aff, dic)| D::load(&aff, &dic).unwrap_or_else(failed));
                    (next.unwrap_or_default(), false)
                }
            },
            Located::Missing => {
                crate::hunspell::clear_load_error(name);
                log::info!("{} spelling: no Hunspell {name} dictionary installed", self.english);
                (D::default(), false)
            }
        }
    }

    /// Use this dictionary from now on (Hunspell `.aff` and `.dic` text, decoded to UTF-8), for
    /// example one the user picked. On error the current dictionary stays.
    pub(crate) fn install(&self, aff: &str, dic: &str) -> Result<(), String> {
        let d = D::parse(aff, dic)?;
        let mut slot = self.write();
        slot.dict = Some(Arc::new(d));
        slot.in_memory = true;
        Ok(())
    }

    /// Forget the dictionary, so the next check looks for an installed one again (after
    /// [`crate::hunspell::set_dictionary_dir`] or a dictionary was installed).
    pub(crate) fn reload(&self) {
        let mut slot = self.write();
        slot.dict = None;
        slot.in_memory = false;
        slot.reloads = slot.reloads.wrapping_add(1);
    }

    /// The `.dic` file of the installed dictionary, searching the dictionaries folder and the
    /// system locations now (File › Options › Proofing shows it); `None` when there is none, or
    /// when the dictionary in use was given with [`Self::install`] or registered
    /// ([`crate::register_dictionary`]) and so has no file.
    pub(crate) fn installed_path(&self) -> Option<PathBuf> {
        if self.read().in_memory {
            return None;
        }
        match crate::registered::locate(self.names) {
            crate::registered::Located::File(_, dic) => Some(dic),
            // A pair that did not parse gave way to the files behind it.
            crate::registered::Located::Registered(pair) if crate::hunspell::load_error(self.name()).is_some_and(|(p, _)| p == pair.label) => {
                crate::registered::behind_registered(self.names).map(|(_, dic)| dic)
            }
            _ => None,
        }
    }

    /// Is a dictionary available (spelling is checked)?
    pub(crate) fn has_dictionary(&self) -> bool {
        !self.get().is_empty()
    }
}
