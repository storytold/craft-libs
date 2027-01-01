//! The font store's consent setting, user-added sources and the cached and fetched indexes.

use super::{
    Caller, Cancel, Error, FontStore, INDEX_CACHE, Index, IndexError, IndexPin, MAX_INDEX_BYTES, MAX_SETTINGS_BYTES, MAX_SOURCES_BYTES,
    MAX_USER_SOURCES, Network, PREVIEW_SERVICE_ENV, PathBuf, PreviewServiceSource, ProblemKind, SETTINGS, SOURCES_CACHE, Settings, SourceEntry,
    SourceProblem, SourcesFile, SystemTime, UserSource, VerifyError, check_preview_service, io, is_source_address, read_limited,
    resolve_preview_source, same_source_address, sha256_hex, slug,
};

impl FontStore {
    // ----- consent

    /// The user's saved choice, else the host's default ([`FontStore::with_default_network`]),
    /// else [`Network::Off`]. A missing `settings.json` is no choice; one that can't be read or
    /// parsed is [`Network::Off`].
    pub fn network(&self) -> Network {
        self.settings().network.or(self.default_network).unwrap_or_default()
    }

    /// The saved settings: the defaults without a file, [`Settings::unreadable`] for a file that
    /// can't be read, is too large or doesn't parse.
    fn settings(&self) -> Settings {
        let path = self.dir.join(SETTINGS);
        if std::fs::metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return Settings::default();
        }
        read_limited(&path, MAX_SETTINGS_BYTES).and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).unwrap_or_else(Settings::unreadable)
    }

    /// Turns downloading on: call it only from the user's own action (a setting, an Install
    /// click). [`Error::NotAllowed`] for an agent.
    pub fn enable_network(&self) -> Result<(), Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        self.change_settings(|s| s.network = Some(Network::On))
    }

    /// The preview service's base URL, or `None` while there is none: [`PREVIEW_SERVICE_ENV`]
    /// environment variable when set and not empty, else the `preview_service` setting, else the
    /// host's default ([`FontStore::with_default_preview_service`]); no host default while
    /// `settings.json` can't be read or parsed. Installs of curated families
    /// ([`crate::Family::is_curated`]) try its mirror (`<service>/v1/files/<sha256>`,
    /// `<service>/v1/licences/<sha256>`) before the index's URLs. A value that is not a usable URL
    /// counts as unset.
    pub fn preview_service(&self) -> Option<String> {
        self.preview_service_and_source().0
    }

    /// Where [`FontStore::preview_service`] gets its value: the environment, the saved setting,
    /// the host's default, or nowhere. An unusable value counts as unset, as there.
    pub fn preview_service_source(&self) -> PreviewServiceSource {
        self.preview_service_and_source().1
    }

    fn preview_service_and_source(&self) -> (Option<String>, PreviewServiceSource) {
        #[cfg(test)]
        let env = self.preview_env.clone().unwrap_or_else(|| std::env::var(PREVIEW_SERVICE_ENV).ok());
        #[cfg(not(test))]
        let env = std::env::var(PREVIEW_SERVICE_ENV).ok();
        let settings = self.settings();
        let default = if settings.unreadable { None } else { self.default_preview_service.as_deref() };
        resolve_preview_source(env.as_deref(), settings.preview_service.as_deref(), default)
    }

    /// Sets (or with `None` clears) the preview service in `settings.json`, from the user's own
    /// action. Only https URLs are accepted, and http for a loopback host. The environment
    /// variable still takes precedence; while the setting is clear, the host's default applies.
    /// Installs and [`FontStore::legal_text`] ask the service only for curated families
    /// ([`crate::Family::is_curated`]), never with the hashes of files from the user's sources.
    /// [`Error::NotAllowed`] for an agent, [`Error::BadServiceUrl`] for an unusable URL.
    pub fn set_preview_service(&self, url: Option<&str>) -> Result<(), Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        let url = match url {
            Some(u) => Some(check_preview_service(u)?),
            None => None,
        };
        self.change_settings(|s| s.preview_service = url)
    }

    /// Turns downloading off. Anyone may.
    pub fn disable_network(&self) -> Result<(), Error> {
        self.change_settings(|s| s.network = Some(Network::Off))
    }

    /// Whether the app may fetch font previews from the preview service. On unless the user
    /// turned it off. It matters only while a service is set; it doesn't affect installs.
    pub fn previews_enabled(&self) -> bool {
        self.settings().previews
    }

    /// Turns previews from the preview service on or off, from the user's own action.
    /// [`Error::NotAllowed`] for an agent.
    pub fn set_previews_enabled(&self, enabled: bool) -> Result<(), Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        self.change_settings(|s| s.previews = enabled)
    }

    /// Whether the user keeps store fonts in Craft apps only by default. Off by default: the font
    /// manager then copies each family it installs into the OS user font folder
    /// ([`FontStore::make_available`]), so other apps can use it, unless the user chose otherwise
    /// for that family ([`crate::InstalledFamily::available_to_all`]).
    pub fn craft_apps_only(&self) -> bool {
        self.settings().craft_apps_only
    }

    /// Sets [`FontStore::craft_apps_only`], from the user's own action. It only records the choice;
    /// installed families keep theirs. [`Error::NotAllowed`] for an agent.
    pub fn set_craft_apps_only(&self, on: bool) -> Result<(), Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        self.change_settings(|s| s.craft_apps_only = on)
    }

    /// Records the user's choice for the installed family ([`crate::InstalledFamily::available_to_all`]).
    /// It only records it: the caller copies or withdraws the family. [`Error::NotAllowed`] for an
    /// agent, [`Error::NotInstalled`] for a family that isn't installed.
    pub fn set_available_to_all_choice(&self, source: &str, name: &str, on: bool) -> Result<(), Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        let _lock = self.lock()?;
        let mut manifest = self.read_manifest();
        let entry = manifest.families.iter_mut().find(|f| f.is(source, name)).ok_or_else(|| Error::NotInstalled(name.to_string()))?;
        entry.available_to_all = Some(on);
        self.write_manifest(&manifest)
    }

    fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<(), Error> {
        let _lock = self.lock()?;
        let mut settings = self.settings();
        change(&mut settings);
        self.write_settings(&settings)
    }

    /// The saved settings, or an error for a `settings.json` that can't be read or parsed, whose sources are unknown.
    fn readable_settings(&self) -> Result<Settings, Error> {
        let settings = self.settings();
        if settings.unreadable {
            return Err(io("reading settings.json")(std::io::Error::new(std::io::ErrorKind::InvalidData, "the settings file is unreadable")));
        }
        Ok(settings)
    }

    /// Saves the sources the user added as `change` leaves them; an error it returns saves nothing. The cached index of
    /// the source at `dropped`, which `change` takes out of the list, goes under the same lock: no download of a source
    /// added there again comes between the two. The index gets another name first, and its own again when the list
    /// can't be saved. When it can't be renamed, the list stays as it was: a source added there later would show the
    /// old index as its own.
    fn change_sources(&self, dropped: Option<&str>, change: impl FnOnce(&mut Vec<UserSource>) -> Result<(), Error>) -> Result<(), Error> {
        let _lock = self.lock()?;
        let mut settings = self.readable_settings()?;
        change(&mut settings.user_sources)?;
        let Some(url) = dropped else { return self.write_settings(&settings) };
        let cache = self.user_cache(url);
        let aside = cache.with_extension("old");
        match std::fs::rename(&cache, &aside) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return self.write_settings(&settings),
            renamed => renamed.map_err(io("removing the saved index of the font source"))?,
        }
        let saved = self.write_settings(&settings);
        // The next download saves an index that can't get its name back, and nothing reads one that stays aside.
        let cleared = if saved.is_ok() { std::fs::remove_file(&aside) } else { std::fs::rename(&aside, &cache) };
        if let Err(error) = cleared {
            log::warn!("cannot clear the saved index of a font source at {}: {error}", aside.display());
        }
        saved
    }

    /// Saves `settings`; the caller holds the store's lock.
    fn write_settings(&self, settings: &Settings) -> Result<(), Error> {
        let bytes = serde_json::to_vec_pretty(settings).map_err(|e| io("saving the setting")(std::io::Error::other(e)))?;
        self.write_file(SETTINGS, &bytes)
    }

    // ----- sources the user added

    /// The sources the user added, in the order added.
    pub fn user_sources(&self) -> Vec<UserSource> {
        self.settings().user_sources
    }

    /// Adds an index file at `url` as a source, from the user's own action; the next
    /// [`FontStore::fetch_indexes`] downloads it. Its families are never curated.
    /// [`Error::NotAllowed`] for an agent, [`Error::BadUrl`] for an invalid HTTPS address,
    /// [`Error::SourceListed`] for one already added ([`crate::same_source_address`]),
    /// [`Error::TooManySources`] for a full list and [`Error::Io`] when `settings.json`, which has
    /// the list, can't be read.
    pub fn add_user_source(&self, url: &str) -> Result<(), Error> {
        let source = self.new_user_source(url)?;
        self.change_sources(None, |sources| {
            if sources.iter().any(|u| same_source_address(&u.url, &source.url)) {
                return Err(Error::SourceListed(shown_url(&source.url)));
            }
            if sources.len() >= MAX_USER_SOURCES {
                return Err(Error::TooManySources(MAX_USER_SOURCES));
            }
            sources.push(source);
            Ok(())
        })
    }

    /// Gives the source the user added at `url` the address `new_url`, from the user's own action.
    /// If the trimmed `new_url` exactly matches the listed address, nothing changes. A different
    /// spelling of the same request, such as a different `#fragment`, is accepted. The source keeps
    /// its place in the list and is otherwise treated as newly added. Its old `last_sha256` is
    /// dropped, and so is its cached index. Families installed from it stay installed.
    ///
    /// [`Error::NotAllowed`] for an agent, [`Error::BadUrl`] for an invalid new HTTPS address,
    /// [`Error::SourceListed`] for one that another source has ([`crate::same_source_address`]),
    /// [`Error::SourceNotListed`] when `url` isn't in the list, and [`Error::Io`] when
    /// `settings.json`, which has the list, can't be read or the cached index can't be removed.
    /// The list stays as it was after each of them.
    pub fn replace_user_source(&self, url: &str, new_url: &str) -> Result<(), Error> {
        let source = self.new_user_source(new_url)?;
        if source.url == url {
            let listed = self.readable_settings()?.user_sources.iter().any(|u| u.url == url);
            return if listed { Ok(()) } else { Err(Error::SourceNotListed(shown_url(url))) };
        }
        self.change_sources(Some(url), |sources| {
            if sources.iter().any(|u| u.url != url && same_source_address(&u.url, &source.url)) {
                return Err(Error::SourceListed(shown_url(&source.url)));
            }
            let Some(old) = sources.iter_mut().find(|u| u.url == url) else {
                return Err(Error::SourceNotListed(shown_url(url)));
            };
            *old = source;
            Ok(())
        })
    }

    /// A source at `url` as added now, checked: only the user adds one, at an https address.
    fn new_user_source(&self, url: &str) -> Result<UserSource, Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        let url = url.trim();
        if !is_source_address(url) {
            return Err(Error::BadUrl(shown_url(url)));
        }
        let added_at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Ok(UserSource { url: url.to_string(), added_at, last_sha256: None })
    }

    /// Removes a source the user added, and its cached index, from the user's own action. Families
    /// installed from it stay installed. [`Error::NotAllowed`] for an agent, and [`Error::Io`] when
    /// `settings.json`, which has the list, can't be read or that index can't be removed. The source
    /// stays in the list after each of them.
    pub fn remove_user_source(&self, url: &str) -> Result<(), Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        self.change_sources(Some(url), |sources| {
            sources.retain(|u| u.url != url);
            Ok(())
        })
    }

    fn user_cache(&self, url: &str) -> PathBuf {
        let key: String = sha256_hex(url.as_bytes()).chars().take(16).collect();
        self.dir.join(INDEX_CACHE).join(format!("user-{key}"))
    }

    pub(crate) fn require_network(&self) -> Result<(), Error> {
        if self.network() == Network::On { Ok(()) } else { Err(Error::NetworkOff) }
    }

    // ----- index

    /// The indexes saved by the last [`FontStore::fetch_indexes`], when its `sources.json` is
    /// `pin`'s and every built-in index matches it, with the sources the user added.
    pub fn cached_indexes(&self, pin: &IndexPin) -> Option<Index> {
        let builtin = self.cached_builtin(pin.sha256)?;
        let (users, problems) = self.cached_user_indexes();
        Some(Index::merge(std::iter::once(builtin).chain(users)).with_problems(problems))
    }

    /// The built-in indexes saved in the cache, when the saved `sources.json` has `sha256` and
    /// every index matches it.
    pub(crate) fn cached_builtin(&self, sha256: &str) -> Option<Index> {
        let cache = self.dir.join(INDEX_CACHE);
        let bytes = read_limited(&cache.join(SOURCES_CACHE), MAX_SOURCES_BYTES as u64)?;
        if sha256_hex(&bytes) != sha256 {
            return None;
        }
        let sources = SourcesFile::from_json(&bytes).ok()?;
        let mut parts = Vec::new();
        for entry in &sources.indexes {
            let bytes = read_limited(&cache.join(builtin_cache_name(entry)), MAX_INDEX_BYTES as u64)?;
            parts.push(entry.read(&bytes, entry.gz().is_some()).ok()?);
        }
        Some(Index::merge(parts))
    }

    /// The indexes without a request: the built-in ones compiled in, with the sources the user
    /// added as last fetched.
    #[cfg(feature = "bundled-index")]
    pub fn offline_indexes(&self) -> Index {
        let (users, mut problems) = self.cached_user_indexes();
        let builtin = Index::bundled().unwrap_or_else(|e| {
            problems.insert(
                0,
                SourceProblem { source: "sources.json".into(), name: "Built-in sources".into(), error: e.to_string(), kind: ProblemKind::Source },
            );
            Index::default()
        });
        Index::merge(std::iter::once(builtin).chain(users)).with_problems(problems)
    }

    pub(crate) fn cached_user_indexes(&self) -> (Vec<Index>, Vec<SourceProblem>) {
        let mut indexes = Vec::new();
        let mut problems = Vec::new();
        for user in self.user_sources() {
            let problem = |error: String| SourceProblem { source: user.url.clone(), name: user.url.clone(), error, kind: ProblemKind::Source };
            let Some(bytes) = read_limited(&self.user_cache(&user.url), MAX_INDEX_BYTES as u64) else {
                problems.push(problem("not downloaded yet".into()));
                continue;
            };
            match user_index(&bytes, &user) {
                Ok(index) => indexes.push(index),
                Err(e) => problems.push(problem(e.to_string())),
            }
        }
        (indexes, problems)
    }

    /// Downloads `sources.json` as `pin` names it, every index it lists and every source the user
    /// added, checks them and saves them for [`FontStore::cached_indexes`]. Needs the network on.
    /// For the font list the signed records name, see [`FontStore::update_indexes`].
    ///
    /// An index that fails leaves the others usable: it is reported in [`Index::problems`]. Only
    /// a `sources.json` that can't be had fails the whole call.
    pub fn fetch_indexes(&self, pin: &IndexPin, cancel: &Cancel) -> Result<Index, Error> {
        self.require_network()?;
        let fetched = self.fetch_builtin_set(pin.repo, pin.commit, pin.sha256, cancel)?;
        let mut parts = Vec::new();
        let mut problems = Vec::new();
        std::fs::create_dir_all(self.dir.join(INDEX_CACHE)).map_err(io("creating the index folder"))?;
        // Each index is saved on its own: one that can't be written is that index's problem.
        let mut files = fetched.files.into_iter();
        for (index, problem) in fetched.parts {
            problems.extend(problem);
            let (Some(index), Some(file)) = (index, files.next()) else { continue };
            match self.write_file(&format!("{INDEX_CACHE}/{}", file.cache_name), &file.bytes) {
                Ok(()) => parts.push(index),
                Err(e) => problems.push(SourceProblem { source: file.source, name: file.name, error: e.to_string(), kind: ProblemKind::Source }),
            }
        }
        self.write_file(&format!("{INDEX_CACHE}/{SOURCES_CACHE}"), &fetched.sources)?;
        let (users, user_problems) = self.fetch_users(cancel)?;
        Ok(Index::merge(parts.into_iter().chain(users)).with_problems(problems).with_problems(user_problems))
    }

    /// Downloads `sources.json` of `repo` at `commit` (it must have `sha256`) and the built-in
    /// indexes it lists, without saving anything. An index that fails is a problem; the others
    /// are returned.
    pub(crate) fn fetch_builtin_set(&self, repo: &str, commit: &str, sha256: &str, cancel: &Cancel) -> Result<BuiltinSet, Error> {
        let check = |bytes: &[u8]| if sha256_hex(bytes) == sha256 { Ok(()) } else { Err(VerifyError::Sha256) };
        let urls = crate::pin::file_urls(repo, commit, "sources.json");
        let bytes = self.fetch(&urls, 0, MAX_SOURCES_BYTES as u64, "sources.json", cancel, &mut |_| {}, &check)?;
        let sources = SourcesFile::from_json(&bytes)?;
        let mut set = BuiltinSet { sources: bytes, files: Vec::new(), parts: Vec::new() };
        for entry in &sources.indexes {
            match self.fetch_builtin(repo, commit, entry, cancel) {
                Ok((index, bytes)) => {
                    set.files.push(BuiltinFile {
                        cache_name: builtin_cache_name(entry),
                        bytes,
                        source: entry.source.clone(),
                        name: entry.name.clone(),
                    });
                    set.parts.push((Some(index), None));
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => set.parts.push((
                    None,
                    Some(SourceProblem { source: entry.source.clone(), name: entry.name.clone(), error: e.to_string(), kind: ProblemKind::Source }),
                )),
            }
        }
        Ok(set)
    }

    /// Saves a fetched set for [`FontStore::cached_indexes`]: the indexes, then `sources.json`.
    pub(crate) fn write_builtin_set(&self, sources: &[u8], files: &[BuiltinFile]) -> Result<(), Error> {
        std::fs::create_dir_all(self.dir.join(INDEX_CACHE)).map_err(io("creating the index folder"))?;
        for file in files {
            self.write_file(&format!("{INDEX_CACHE}/{}", file.cache_name), &file.bytes)?;
        }
        self.write_file(&format!("{INDEX_CACHE}/{SOURCES_CACHE}"), sources)
    }

    fn fetch_builtin(&self, repo: &str, commit: &str, entry: &SourceEntry, cancel: &Cancel) -> Result<(Index, Vec<u8>), Error> {
        let (path, size, sha256) = entry.gz().unwrap_or((&entry.path, entry.size, &entry.sha256));
        let check = |bytes: &[u8]| {
            if bytes.len() as u64 != size {
                Err(VerifyError::Size { expected: size, actual: bytes.len() as u64 })
            } else if sha256_hex(bytes) != sha256 {
                Err(VerifyError::Sha256)
            } else {
                Ok(())
            }
        };
        let bytes = self.fetch(&crate::pin::file_urls(repo, commit, path), 0, size, &entry.name, cancel, &mut |_| {}, &check)?;
        let index = entry.read(&bytes, entry.gz().is_some())?;
        Ok((index, bytes))
    }

    /// Downloads the index of every source the user added: the indexes, and a problem for each that failed. A source
    /// that left the list before the last download ended has neither. [`Error::Cancelled`] is the only error.
    pub(crate) fn fetch_users(&self, cancel: &Cancel) -> Result<(Vec<Index>, Vec<SourceProblem>), Error> {
        let mut fetched = Vec::new();
        for user in self.user_sources() {
            match self.fetch_user(&user, cancel) {
                Ok(Some(index)) => fetched.push((user.url, Ok(index))),
                Ok(None) => {}
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => fetched.push((user.url, Err(e.to_string()))),
            }
        }
        // Another app can change the list while a later source downloads. A list that can't be read drops nothing.
        let settings = self.settings();
        let (mut indexes, mut problems) = (Vec::new(), Vec::new());
        for (url, result) in fetched {
            if !settings.unreadable && !settings.user_sources.iter().any(|u| u.url == url) {
                continue;
            }
            match result {
                Ok(index) => indexes.push(index),
                Err(error) => problems.push(SourceProblem { source: url.clone(), name: url, error, kind: ProblemKind::Source }),
            }
        }
        Ok((indexes, problems))
    }

    /// Downloads and saves the index of the source `user`; `None` when its address left the list meanwhile.
    pub(crate) fn fetch_user(&self, user: &UserSource, cancel: &Cancel) -> Result<Option<Index>, Error> {
        let bytes = self.fetch(std::slice::from_ref(&user.url), 0, MAX_INDEX_BYTES as u64, &user.url, cancel, &mut |_| {}, &|_| Ok(()));
        let fetched = bytes.and_then(|bytes| {
            let index = user_index(&bytes, user)?;
            Ok((bytes, index))
        });
        if matches!(fetched, Err(Error::Cancelled)) {
            return Err(Error::Cancelled);
        }
        let _lock = self.lock_with_cancel(Some(cancel))?;
        let mut settings = self.readable_settings()?;
        // Skip a download whose address left the list.
        let Some(saved) = settings.user_sources.iter_mut().find(|u| u.url == user.url) else { return Ok(None) };
        let (bytes, index) = fetched?;
        if let Some(name) = self.user_cache(&user.url).file_name().and_then(|n| n.to_str()) {
            self.write_file(&format!("{INDEX_CACHE}/{name}"), &bytes)?;
        }
        if user.last_sha256.is_none() && saved.last_sha256.is_none() {
            saved.last_sha256 = Some(sha256_hex(&bytes));
            self.write_settings(&settings)?;
        }
        Ok(Some(index))
    }
}

/// `url` as an error shows it: its first 200 characters.
fn shown_url(url: &str) -> String {
    url.chars().take(200).collect()
}

/// What [`FontStore::fetch_builtin_set`] downloaded.
pub(crate) struct BuiltinSet {
    /// `sources.json`.
    pub sources: Vec<u8>,
    /// Each downloaded index file, in the order of the `Some` entries of `parts`.
    pub files: Vec<BuiltinFile>,
    /// For each listed index, in order: the index, or why it couldn't be had.
    pub parts: Vec<(Option<Index>, Option<SourceProblem>)>,
}

/// A downloaded built-in index file.
pub(crate) struct BuiltinFile {
    /// Its name in the cache.
    pub cache_name: String,
    pub bytes: Vec<u8>,
    /// The index's source and name, for a problem.
    pub source: String,
    pub name: String,
}

fn builtin_cache_name(entry: &SourceEntry) -> String {
    format!("{}{}", slug(&entry.source), if entry.gz().is_some() { ".json.gz" } else { ".json" })
}

/// A user-added source's index from the bytes fetched from it.
fn user_index(bytes: &[u8], user: &UserSource) -> Result<Index, IndexError> {
    let mut index = Index::from_user_bytes(bytes, &user.url)?;
    if user.last_sha256.as_ref().is_some_and(|h| *h != sha256_hex(bytes)) {
        index.mark_changed();
    }
    Ok(index)
}
