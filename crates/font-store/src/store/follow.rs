//! Following the latest signed index record: the font list a build shows moves to the newest
//! record the maintainers signed, without a new build.
//!
//! [`FontStore::current_indexes`] reads without a request: the last accepted record's indexes
//! from the cache, else the bundled ones. [`FontStore::update_indexes`] and
//! [`FontStore::refresh_indexes`] ask for a newer record first of the preview service, then of
//! the index repository's latest GitHub release, check it ([`SignedIndex::accept_record`]),
//! download `sources.json` and the indexes at its commit (the sha chain checks them) and save
//! the record last. Every failure is a [`SourceProblem`] of the returned index; the list in use
//! stays the last good one.

use std::time::SystemTime;

use super::{Cancel, Error, FetchError, FontStore, INDEX_CACHE, Index, ProblemKind, SourceProblem, io, read_limited};
use crate::signed::{
    Accepted, KEY_LIST, MAX_ENVELOPE_BYTES, MAX_KEY_LIST_BYTES, MAX_RECORD_BYTES, PIN_RECORD, SIGNATURE_SUFFIX, SignedError, SignedRecord, Trust,
};

/// How long [`FontStore::update_indexes`] waits after a successful check before it asks again.
pub const CHECK_INTERVAL: u64 = 24 * 3600;

/// When the last successful check ended, in Unix seconds, in `indexes/`.
const CHECKED: &str = "index-checked";
/// The preview service's path for the signed files.
const SERVICE_PATH: &str = "v1";
const RECORD_NAME: &str = "font list";

/// Where the signed files are asked for.
struct Origin {
    base: String,
    service: bool,
    name: &'static str,
}

enum Got {
    Pair(Vec<u8>, Vec<u8>),
    /// The server has no such file (HTTP 404).
    Missing,
    Failed(String),
}

enum Outcome {
    /// A record was accepted (or is the one in use).
    Done,
    /// This origin has nothing usable; the next one may.
    Next,
    /// Stop: the newer list couldn't be downloaded.
    Stop,
}

/// The folder, in the store, of the indexes of the record whose `sources.json` has
/// `sources_sha256`. It is apart from the files [`FontStore::fetch_indexes`] saves: an app on the
/// same store folder that fetches another list, as one built before the signed records does, would
/// replace them.
fn record_folder(sources_sha256: &str) -> String {
    format!("{INDEX_CACHE}/{sources_sha256}")
}

/// What went wrong while following, for [`Index::problems`].
#[derive(Default)]
struct Report {
    problems: Vec<SourceProblem>,
    unreachable: Vec<String>,
}

impl Report {
    fn add(&mut self, kind: ProblemKind, error: String) {
        self.problems.push(SourceProblem { source: PIN_RECORD.into(), name: RECORD_NAME.into(), error, kind });
    }

    fn signed(&mut self, origin: &Origin, e: &SignedError) {
        self.add(problem_kind(e), format!("{}: {e}", origin.name));
    }

    /// The problems to show: network failures as one, and, when a record was accepted after
    /// all, only those that say a file didn't verify, that a newer font list needs an app
    /// update, or that a list couldn't be saved.
    fn finish(mut self, accepted: bool) -> Vec<SourceProblem> {
        if accepted {
            self.problems.retain(|p| matches!(p.kind, ProblemKind::NotVerified | ProblemKind::NeedsNewerApp | ProblemKind::Incomplete));
            return self.problems;
        }
        if !self.unreachable.is_empty() {
            let reasons = self.unreachable.join("; ");
            self.add(ProblemKind::Unreachable, format!("couldn't check for a newer font list: {reasons}"));
        }
        self.problems
    }
}

/// How a refused signed file is shown.
fn problem_kind(e: &SignedError) -> ProblemKind {
    match e {
        SignedError::Rollback { .. } | SignedError::KeyListRollback { .. } => ProblemKind::Rollback,
        SignedError::NewerReader(_) => ProblemKind::NeedsNewerApp,
        _ => ProblemKind::NotVerified,
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl FontStore {
    /// The built-in font list without a request: the indexes of the last accepted signed record
    /// from the cache, else the bundled ones (with the `bundled-index` feature), with the
    /// sources the user added as last fetched. [`Index::issued`] is the record's date.
    pub fn current_indexes(&self, trust: &Trust) -> Index {
        let (builtin, issued, problems) = self.current_builtin(trust);
        let (users, user_problems) = self.cached_user_indexes();
        Index::merge(std::iter::once(builtin).chain(users)).with_problems(problems).with_problems(user_problems).with_issued(issued)
    }

    /// Moves to the latest signed font list when the last successful check is a day old or
    /// more, else returns [`FontStore::current_indexes`] without a request. Needs the network
    /// on ([`Error::NetworkOff`]). See [`FontStore::refresh_indexes`].
    pub fn update_indexes(&self, trust: &Trust, cancel: &Cancel) -> Result<Index, Error> {
        self.follow(trust, cancel, false)
    }

    /// Moves to the latest signed font list now, for the user's own Refresh, and fetches the
    /// sources the user added. Needs the network on ([`Error::NetworkOff`]).
    ///
    /// It asks for the record of the preview service ([`FontStore::preview_service`]) first,
    /// then of the index repository's latest release; the first that verifies and is newer than
    /// the list in use wins. A newer record's `sources.json` and indexes are downloaded only when
    /// its `sources_sha256` isn't the saved one's, and the record is saved after they check out.
    /// A record that is bad, old, for a newer format, or whose files can't be had keeps the
    /// current list and is reported in [`Index::problems`]. [`Error::Cancelled`] is the only error.
    pub fn refresh_indexes(&self, trust: &Trust, cancel: &Cancel) -> Result<Index, Error> {
        self.follow(trust, cancel, true)
    }

    fn follow(&self, trust: &Trust, cancel: &Cancel, force: bool) -> Result<Index, Error> {
        self.require_network()?;
        let now = now_secs();
        if !force && self.checked_within_interval(now) {
            return Ok(self.current_indexes(trust));
        }
        let mut report = Report::default();
        let mut accepted = false;
        for origin in self.origins(trust) {
            match self.ask(&origin, trust, cancel, now, &mut report)? {
                Outcome::Done => {
                    accepted = true;
                    break;
                }
                Outcome::Next => {}
                Outcome::Stop => break,
            }
        }
        if accepted {
            // Not fatal: without the stamp the next check simply runs again.
            let stamp = std::fs::create_dir_all(self.dir.join(INDEX_CACHE))
                .map_err(io("creating the index folder"))
                .and_then(|()| self.write_file(&format!("{INDEX_CACHE}/{CHECKED}"), now.to_string().as_bytes()));
            if let Err(e) = stamp {
                log::warn!("can't save the time of the font list check: {e}");
            }
        }
        let (builtin, issued, mut problems) = self.current_builtin(trust);
        let mut reported = report.finish(accepted);
        if problems.iter().any(|p| p.kind == ProblemKind::BuiltinInUse) {
            // The accepted list isn't in use, so "the list in use is kept" doesn't hold.
            reported.retain(|p| p.kind != ProblemKind::Incomplete);
        }
        problems.extend(reported);
        let mut parts = vec![builtin];
        for user in self.user_sources() {
            match self.fetch_user(&user, cancel) {
                Ok(index) => parts.push(index),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => {
                    problems.push(SourceProblem { source: user.url.clone(), name: user.url.clone(), error: e.to_string(), kind: ProblemKind::Source })
                }
            }
        }
        Ok(Index::merge(parts).with_problems(problems).with_issued(issued))
    }

    fn checked_within_interval(&self, now: u64) -> bool {
        let checked = read_limited(&self.dir.join(INDEX_CACHE).join(CHECKED), 32)
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| t.trim().parse::<u64>().ok());
        // A check dated ahead of the clock (it was set back) doesn't count.
        checked.is_some_and(|t| t <= now && now - t < CHECK_INTERVAL)
    }

    fn origins(&self, trust: &Trust) -> Vec<Origin> {
        let mut origins = Vec::new();
        if let Some(service) = self.preview_service() {
            origins.push(Origin { base: format!("{service}/{SERVICE_PATH}"), service: true, name: "the preview service" });
        }
        origins.push(Origin { base: format!("https://github.com/{}/releases/latest/download", trust.repo()), service: false, name: "GitHub" });
        origins
    }

    /// The built-in sources in use, the date of their record, and why a saved file was dropped.
    fn current_builtin(&self, trust: &Trust) -> (Index, Option<u64>, Vec<SourceProblem>) {
        let (signed, errors) = self.signed_index(trust);
        let problem = |kind, error: String| SourceProblem { source: PIN_RECORD.into(), name: RECORD_NAME.into(), error, kind };
        let mut problems: Vec<SourceProblem> =
            errors.iter().map(|e| problem(problem_kind(e), format!("the saved font list was dropped: {e}"))).collect();
        if let Some(record) = signed.record() {
            let sha256 = &record.value.sources_sha256;
            // An earlier build saved a record's indexes beside the pinned ones.
            if let Some(index) = self.cached_builtin(&record_folder(sha256), sha256).or_else(|| self.cached_builtin(INDEX_CACHE, sha256)) {
                return (index, Some(record.value.issued), problems);
            }
            problems.push(problem(ProblemKind::BuiltinInUse, "the saved font list is incomplete, so the built-in one is used".into()));
        }
        let builtin = self.bundled_builtin(&mut problems);
        (builtin, Some(trust.floor()).filter(|f| *f > 0), problems)
    }

    #[cfg(feature = "bundled-index")]
    fn bundled_builtin(&self, problems: &mut Vec<SourceProblem>) -> Index {
        Index::bundled().unwrap_or_else(|e| {
            problems.push(SourceProblem {
                source: "sources.json".into(),
                name: "Built-in sources".into(),
                error: e.to_string(),
                kind: ProblemKind::Source,
            });
            Index::default()
        })
    }

    #[cfg(not(feature = "bundled-index"))]
    fn bundled_builtin(&self, _problems: &mut Vec<SourceProblem>) -> Index {
        Index::default()
    }

    fn get_pair(&self, origin: &Origin, name: &str, max: usize, cancel: &Cancel) -> Result<Got, Error> {
        let get = |url: String, max: usize| {
            if origin.service {
                self.client.get_from_service(&url, max as u64, cancel, &mut |_| {})
            } else {
                self.client.get(&url, max as u64, cancel, &mut |_| {})
            }
        };
        let mut pair = Vec::new();
        for (file, max) in [(name.to_string(), max), (format!("{name}{SIGNATURE_SUFFIX}"), MAX_ENVELOPE_BYTES)] {
            match get(format!("{}/{file}", origin.base), max) {
                Ok(bytes) => pair.push(bytes),
                Err(FetchError::Cancelled) => return Err(Error::Cancelled),
                Err(FetchError::Failed(m)) if m == "HTTP 404" => return Ok(Got::Missing),
                Err(e) => return Ok(Got::Failed(format!("{}: {e}", origin.name))),
            }
        }
        let signature = pair.pop().unwrap_or_default();
        Ok(Got::Pair(pair.pop().unwrap_or_default(), signature))
    }

    /// Asks one origin for its key list and record.
    fn ask(&self, origin: &Origin, trust: &Trust, cancel: &Cancel, now: u64, report: &mut Report) -> Result<Outcome, Error> {
        // The key list is optional: a release has one only after the root issued it. A network
        // failure shows with the record's.
        if let Got::Pair(bytes, signature) = self.get_pair(origin, KEY_LIST, MAX_KEY_LIST_BYTES, cancel)? {
            match self.save_key_list(trust, &bytes, &signature) {
                // A mirror that is behind.
                Ok(_) | Err(Error::Signed(SignedError::KeyListRollback { .. })) => {}
                Err(Error::Signed(e)) => report.signed(origin, &e),
                Err(e) => report.add(ProblemKind::Incomplete, e.to_string()),
            }
        }
        // A release can land between the two requests, so a record and signature that don't
        // match are fetched once more.
        for attempt in 0..2 {
            let (bytes, signature) = match self.get_pair(origin, PIN_RECORD, MAX_RECORD_BYTES, cancel)? {
                Got::Pair(bytes, signature) => (bytes, signature),
                // Nothing is published here (yet): the origin answered, so it isn't a failure.
                Got::Missing => return Ok(Outcome::Next),
                Got::Failed(reason) => {
                    report.unreachable.push(reason);
                    return Ok(Outcome::Next);
                }
            };
            let (mut signed, _) = self.signed_index(trust);
            let replaced = signed.record().map(|r| r.value.sources_sha256.clone());
            match signed.accept_record(trust, &bytes, &signature, now) {
                Ok(Accepted::Unchanged) => {
                    // The record in use, but its files may have been lost.
                    return match signed.record().filter(|_| replaced.is_some()) {
                        Some(record) => self.ensure_files(&record.value, cancel, report),
                        None => Ok(Outcome::Done),
                    };
                }
                Ok(Accepted::Newer) => {
                    let Some(record) = signed.record() else { return Ok(Outcome::Next) };
                    let fetched = record.value.sources_sha256.clone();
                    let outcome = self.ensure_files(&record.value, cancel, report)?;
                    if !matches!(outcome, Outcome::Done) {
                        return Ok(outcome);
                    }
                    let outcome = match self.save_record(trust, &bytes, &signature, now) {
                        Ok(Accepted::Newer) => {
                            self.remove_replaced(trust, replaced.as_deref());
                            return Ok(Outcome::Done);
                        }
                        Ok(_) => Outcome::Done,
                        // Another app saved a newer record meanwhile.
                        Err(Error::Signed(SignedError::Rollback { .. })) => {
                            self.remove_replaced(trust, Some(&fetched));
                            Outcome::Done
                        }
                        Err(e) => {
                            report.add(ProblemKind::Incomplete, format!("the new font list couldn't be saved: {e}"));
                            Outcome::Stop
                        }
                    };
                    // The files just written belong to this record, which may not be the one saved
                    // now: make sure the saved record has its own.
                    let (current, _) = self.signed_index(trust);
                    return match current.record() {
                        Some(saved) => match self.ensure_files(&saved.value, cancel, report)? {
                            Outcome::Done => Ok(outcome),
                            other => Ok(other),
                        },
                        None => Ok(outcome),
                    };
                }
                Err(e) if attempt == 0 && matches!(e, SignedError::NotSigned | SignedError::Envelope(_)) => {}
                // A preview service that is behind is skipped quietly.
                Err(SignedError::Rollback { .. }) if origin.service => return Ok(Outcome::Next),
                Err(e) => {
                    report.signed(origin, &e);
                    return Ok(Outcome::Next);
                }
            }
        }
        Ok(Outcome::Next)
    }

    /// Downloads and saves the indexes `record` names unless the cache holds them already.
    fn ensure_files(&self, record: &SignedRecord, cancel: &Cancel, report: &mut Report) -> Result<Outcome, Error> {
        let folder = record_folder(&record.sources_sha256);
        if self.cached_builtin(&folder, &record.sources_sha256).is_some() {
            return Ok(Outcome::Done);
        }
        let failed = |report: &mut Report, why: String| {
            report.add(ProblemKind::Incomplete, format!("the newer font list couldn't be downloaded: {why}"));
            Ok(Outcome::Stop)
        };
        let set = match self.fetch_builtin_set(&record.repo, &record.commit, &record.sources_sha256, cancel) {
            Ok(set) => set,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => return failed(report, e.to_string()),
        };
        if let Some(problem) = set.parts.iter().find_map(|(_, p)| p.as_ref()) {
            return failed(report, format!("{}: {}", problem.name, problem.error));
        }
        match self.write_builtin_set(&folder, &set.sources, &set.files) {
            Ok(()) => Ok(Outcome::Done),
            Err(e) => failed(report, e.to_string()),
        }
    }

    /// Removes the indexes of a record a newer one replaced, unless the saved record names the same.
    fn remove_replaced(&self, trust: &Trust, sources_sha256: Option<&str>) {
        let (saved, _) = self.signed_index(trust);
        let Some(old) = sources_sha256.filter(|old| saved.record().is_some_and(|r| r.value.sources_sha256 != *old)) else { return };
        let folder = self.dir.join(record_folder(old));
        match std::fs::remove_dir_all(&folder) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => log::warn!("can't remove {}: {e}", folder.display()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
