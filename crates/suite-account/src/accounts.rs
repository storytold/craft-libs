//! The accounts file: who has signed in and at which deployment.
//!
//! No token is in here. Every field is something a user interface shows, or something needed to
//! find the token in the keychain. See [`crate::store`] for the token itself.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::Error;

/// The format this code writes. A reader that does not recognise the number leaves the file alone.
pub const FORMAT: u32 = 1;

/// The largest accounts file that will be read. A suite account list is a few hundred bytes. A
/// megabyte is already far past anything legitimate.
pub(crate) const MAX_BYTES: u64 = 1 << 20;

/// One account, as the suite remembers it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    /// The handle for this account inside the suite. It is also the keychain entry's user name, or
    /// the end of it in a folder that keeps its own entries ([`crate::paths::keeps_own_entries`]).
    ///
    /// A digest of `service` and `user` (see [`handle`]). Signing in again as the same person at
    /// the same deployment therefore lands on the same keychain entry. No stale entry is left
    /// behind.
    pub id: String,
    /// The deployment this account signs in to, as a base URL with no trailing slash.
    pub service: String,
    /// The deployment's own identifier for this account: the OIDC subject, never an address.
    pub user: String,
    /// What to show a person. Never an identity: two people can share a display name.
    pub display: String,
    pub email: Option<String>,
    /// Unix seconds when this account was first stored here.
    pub added: i64,
    /// Unix seconds when an application last used it. The account a service uses has at least the
    /// latest time of any account there; see [`Accounts::refresh_in_place`].
    pub last_used: i64,
    /// Whether cloud storage is linked, as recorded by [`crate::NewAccount::linked`] at sign-in.
    /// For a user interface only; the deployment is the authority and is asked again on each
    /// start.
    pub linked: bool,
    /// Bumped every time this row's content changes: a sign-in that replaces the entry, or (per
    /// RFC-0025's cross-app lifecycle guarantees) a removal. A caller that read the account before
    /// one of those passes its generation back on a later write; [`crate::Store::update_token`]
    /// refuses a write made against a generation that is no longer current, so a refresh started
    /// before a change completes can never land after it and overwrite something newer.
    pub generation: u32,
}

/// What is left behind when an account is removed: the generation it reached, so a re-add or a
/// stale write can never land before it.
///
/// RFC-0025's "Cross-app lifecycle guarantees" (point 2): generations are monotonic across removal
/// and re-add. Without this, a removed-and-re-added account restarted at generation 0, so a stale
/// refresh from before the removal passed the generation check against the new session and
/// replaced its token; a refresh racing a removal could even put a keychain entry back after the
/// removal deleted it. See [`Located::Tombstoned`] and [`crate::Store::update_token`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tombstone {
    pub id: String,
    /// The generation the account reached, bumped once more by the removal itself. A write
    /// against any generation at or before this one is stale.
    pub generation: u32,
}

/// Where [`Accounts::locate`] found (or didn't find) an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Located<'a> {
    /// A row is on the list, and no removal of it has started.
    Active(&'a Account),
    /// A tombstone: the account was removed and holds this generation. Its row can still be on the
    /// list when the removal was cut short. A write against it is stale, never
    /// [`crate::Error::Unknown`]; see [`crate::Store::update_token`].
    Tombstoned(u32),
    /// Neither. This handle has never been on this list.
    Unknown,
}

/// The generations a list had for one account when a caller looked at it: see [`Accounts::seen`]. Every
/// sign-in, refresh and removal that ends changes at least one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    /// The row's, as [`Accounts::settled`] gives it.
    row: Option<u32>,
    /// The tombstone's.
    removed: Option<u32>,
}

impl Seen {
    /// The highest generation the account had reached, or 0 when it was never on the list.
    pub(crate) fn reached(self) -> u32 {
        self.row.max(self.removed).unwrap_or(0)
    }
}

/// The whole file.
///
/// `format` has no `#[serde(default)]` of its own, unlike every other field here. A container-
/// level default would fill a missing `format` key in from this struct's own `Default` impl,
/// which answers [`FORMAT`]: a file that never said what format it was would then read as
/// exactly the format this build understands. Requiring the key keeps a file that never
/// declared a format from passing as one that did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accounts {
    pub format: u32,
    #[serde(default)]
    pub accounts: Vec<Account>,
    /// The account an application should use when it does not ask for one service.
    #[serde(default)]
    pub active: Option<String>,
    /// The account in use at each service: the service's base URL (see [`normalise`]) and the
    /// account's handle.
    ///
    /// A build from before this field reads the file and drops the field when it writes.
    /// [`Accounts::current_for_service`] says what a service without an entry answers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub active_by_service: BTreeMap<String, String>,
    /// Removed accounts, holding the generation they reached. See [`Tombstone`]. The row of a removal
    /// that was cut short can still be in `accounts`; see [`Accounts::locate`].
    #[serde(default)]
    pub tombstones: Vec<Tombstone>,
}

impl Default for Accounts {
    fn default() -> Accounts {
        Accounts { format: FORMAT, accounts: Vec::new(), active: None, active_by_service: BTreeMap::new(), tombstones: Vec::new() }
    }
}

impl Accounts {
    pub fn get(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// The generation a tombstone for `id` holds, when there is one.
    pub fn tombstone_generation(&self, id: &str) -> Option<u32> {
        self.tombstones.iter().find(|t| t.id == id).map(|t| t.generation)
    }

    /// Finds `id` as an active row, a tombstone, or neither. The one lookup
    /// [`crate::Store::update_token`] needs to answer a write with the right error: a stale
    /// generation against a row that is still there, a stale generation against one that was
    /// removed, or a handle that was never on this list at all.
    ///
    /// A row with a tombstone at its generation or past it is one whose removal was cut short, and
    /// answers as removed. A sign-in drops the tombstone.
    pub fn locate(&self, id: &str) -> Located<'_> {
        match (self.get(id), self.tombstone_generation(id)) {
            (Some(account), Some(removed)) if removed >= account.generation => Located::Tombstoned(removed),
            (Some(account), _) => Located::Active(account),
            (None, Some(removed)) => Located::Tombstoned(removed),
            (None, None) => Located::Unknown,
        }
    }

    /// Whether the account's row is on the list with its removal started.
    pub(crate) fn is_leaving(&self, id: &str) -> bool {
        self.get(id).is_some() && matches!(self.locate(id), Located::Tombstoned(_))
    }

    /// The account's row, at the generation it had before a removal of it started.
    ///
    /// While a removal waits for the keychain, the row is at the generation of its tombstone. The list
    /// is put back when the keychain refuses, and the next change then reaches that generation again.
    /// A caller that is handed the account therefore gets the earlier one. A refresh made against it is
    /// stale unless the list is put back.
    pub(crate) fn settled(&self, id: &str) -> Option<Account> {
        let mut account = self.get(id)?.clone();
        if let Located::Tombstoned(removed) = self.locate(id) {
            account.generation = removed.saturating_sub(1);
        }
        Some(account)
    }

    /// Puts every row at the generation [`Accounts::settled`] gives it, and keeps the tombstones. For a
    /// list that is handed to a caller, never for one that is written.
    pub(crate) fn settle_removals(&mut self) {
        let mut removals = BTreeMap::new();
        for tombstone in &self.tombstones {
            removals.entry(tombstone.id.as_str()).or_insert(tombstone.generation);
        }
        for account in &mut self.accounts {
            if let Some(&removed) = removals.get(account.id.as_str())
                && removed >= account.generation
            {
                account.generation = removed.saturating_sub(1);
            }
        }
    }

    /// What the list says about `id` now, for a write that goes through only while it says the same.
    pub(crate) fn seen(&self, id: &str) -> Seen {
        Seen { row: self.settled(id).map(|account| account.generation), removed: self.tombstone_generation(id) }
    }

    /// The active account, when one is named and still on the list.
    ///
    /// An `active` naming an account that is gone gives the ordinary answer of `None`. A
    /// half-finished sign-out on another machine must not stop an application starting.
    pub fn current(&self) -> Option<&Account> {
        self.active.as_deref().and_then(|id| self.get(id))
    }

    /// The account in use at one service, whatever the other services use.
    ///
    /// A service with no entry in [`Accounts::active_by_service`], or whose entry names an account
    /// that is gone or belongs to another service, answers with `active` when that account is at
    /// the service. Otherwise it answers with its most recently used account, the first on the
    /// list among equals. That is the case after a build from before the field has written the
    /// file. When that build itself used or refreshed another account at a service `active` is
    /// not at, with a later time than the others there, that account is the most recently used
    /// one. A switch such a build made is known only while `active` names the account: a second
    /// switch, to another service, loses it unless this build wrote the file in between.
    pub fn current_for_service(&self, service: &str) -> Option<&Account> {
        let service = base(service);
        let here = |account: &&Account| base(&account.service) == service;
        let chosen = self.active_by_service.get(service).and_then(|id| self.get(id)).filter(here);
        chosen.or_else(|| self.current().filter(here)).or_else(|| self.last_used_at(service))
    }

    /// The most recently used account at a service, the first on the list among equals. `service` is as
    /// [`base`] gives it.
    fn last_used_at(&self, service: &str) -> Option<&Account> {
        self.accounts.iter().rev().filter(|a| base(&a.service) == service).max_by_key(|a| a.last_used)
    }

    /// Records the account each service uses now, so that a change to one service's rows leaves
    /// the answer for every other service as it was. Drops the entry of a service with no account.
    ///
    /// Every change to the list calls this first, because a build from before
    /// [`Accounts::active_by_service`] may have written the file last.
    fn settle_services(&mut self) {
        let services: BTreeSet<String> = self.accounts.iter().map(|a| normalise(&a.service)).collect();
        self.active_by_service = services
            .into_iter()
            .filter_map(|service| {
                let id = self.current_for_service(&service)?.id.clone();
                Some((service, id))
            })
            .collect();
        let chosen: Vec<String> = self.active_by_service.values().cloned().collect();
        for id in &chosen {
            self.place_first(id);
        }
    }

    /// Puts the account a service uses before that service's other rows, with a `last_used` no
    /// lower than theirs.
    ///
    /// A build from before [`Accounts::active_by_service`] drops the field when it writes and
    /// keeps the rows. The order and `last_used` then still say which account the service uses.
    /// When such a build signs out of the current account, it makes the first row on the list
    /// current, and that row is one its service uses.
    fn place_first(&mut self, id: &str) {
        let Some(at) = self.accounts.iter().position(|a| a.id == id) else { return };
        let mut account = self.accounts.remove(at);
        let here = |other: &&Account| base(&other.service) == base(&account.service);
        let latest = self.accounts.iter().filter(here).map(|a| a.last_used).max();
        let first = self.accounts.iter().position(|a| here(&a)).map_or(at, |first| first.min(at));
        account.last_used = latest.map_or(account.last_used, |latest| latest.max(account.last_used));
        self.accounts.insert(first, account);
    }

    /// Makes an account on the list the one its service uses. Answers whether it is on the list.
    ///
    /// `active` follows only when it already names an account at the same service. An application
    /// that does not ask for a service then keeps the service it was using.
    ///
    /// The account moves before the other accounts at its service, and its `last_used` is raised
    /// to the highest among them.
    pub fn select_for_service(&mut self, id: &str) -> bool {
        self.settle_services();
        self.choose(id)
    }

    /// [`Accounts::select_for_service`] on a list whose earlier choices are settled.
    fn choose(&mut self, id: &str) -> bool {
        let Some(service) = self.get(id).map(|a| normalise(&a.service)) else { return false };
        if self.current().is_some_and(|a| base(&a.service) == service) {
            self.active = Some(id.to_owned());
        }
        self.active_by_service.insert(service, id.to_owned());
        self.place_first(id);
        true
    }

    /// Adds or replaces an account. The account then becomes the active one, and the one its
    /// service uses.
    ///
    /// Clears any tombstone for this id: the account is current again, so nothing should still
    /// answer a write against it with "removed".
    ///
    /// For a sign-in. [`Store::set_active`] is the other caller allowed to move `active` to
    /// another service; a background refresh never should. See [`Accounts::refresh_in_place`].
    ///
    /// [`Store::set_active`]: crate::Store::set_active
    pub fn put(&mut self, account: Account) {
        let id = account.id.clone();
        self.put_for_service(account);
        self.active = Some(id);
    }

    /// Adds or replaces an account and makes it the one its service uses. Every other service
    /// keeps its account. See [`Accounts::select_for_service`] for `active`.
    ///
    /// Clears any tombstone for this id, as [`Accounts::put`] does.
    pub fn put_for_service(&mut self, account: Account) {
        let id = account.id.clone();
        // Before the row is added, so that the account it replaces is not given its `last_used`.
        self.settle_services();
        self.tombstones.retain(|t| t.id != id);
        match self.accounts.iter_mut().find(|a| a.id == id) {
            Some(existing) => *existing = account,
            None => self.accounts.push(account),
        }
        self.choose(&id);
    }

    /// Ends the removal of an account whose row is still on the list, with a new row in its place. The
    /// accounts in use stay as they are, as in [`Accounts::refresh_in_place`].
    pub(crate) fn put_back(&mut self, account: Account) {
        self.tombstones.retain(|t| t.id != account.id);
        self.refresh_in_place(&account.id.clone(), account);
    }

    /// Replaces an active row's content without touching which account is current, overall or at
    /// its service.
    ///
    /// For [`Store::update_token`]: a refresh is maintenance a person never asked for by name. It
    /// must not steal the selection away from whichever account they actually picked, the way
    /// [`Accounts::put`] would. Does nothing when `id` no longer names an active row; the caller
    /// has already confirmed it does, under the same lock, right before calling this.
    ///
    /// When the row is not the one its service uses and its `last_used` is now the later of the
    /// two, the account in use takes the same time. It would otherwise lose its place to this one
    /// once a build from before [`Accounts::active_by_service`] has written the file.
    ///
    /// [`Store::update_token`]: crate::Store::update_token
    pub fn refresh_in_place(&mut self, id: &str, account: Account) {
        self.settle_services();
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.id == id) {
            *existing = account;
        }
        self.settle_services();
    }

    /// Drops an account and leaves a tombstone holding its generation, bumped once more by the
    /// removal itself (RFC-0025 lifecycle guarantee 2).
    ///
    /// When the account was the one its service used, the remaining account there with the latest
    /// `last_used` takes its place, if there is one: the first on the list among equals, which is
    /// the one in use most recently. Every other service keeps its account.
    ///
    /// When the account was `active`, `active` becomes the account its service uses after the
    /// removal. When no account at that service is left, `active` goes on naming the removed one,
    /// so [`Accounts::current`] answers `None` until the same account signs in again.
    ///
    /// Refuses with [`Error::GenerationExhausted`] when `generation` is already `u32::MAX`.
    /// Wrapping past it would hand out a small number again. A stale caller's check against that
    /// small number would then pass. Monotonic generations exist to rule that out.
    pub fn remove_with_tombstone(&mut self, id: &str, generation: u32) -> Result<(), Error> {
        self.bury(id, generation)?;
        self.settle_services();
        let service = self.get(id).map(|a| a.service.clone());
        self.accounts.retain(|a| a.id != id);
        self.settle_services();
        if self.active.as_deref() == Some(id) {
            let next = service.and_then(|service| self.current_for_service(&service)).map(|a| a.id.clone());
            self.active = next.or_else(|| self.active.take());
        }
        Ok(())
    }

    /// Leaves the tombstone of a removal that starts, with the row still on the list. Every refresh of
    /// the account is stale from then on. See [`Accounts::locate`].
    ///
    /// The row moves to the tombstone's generation. A build that does not look at the tombstone of a
    /// listed account then refuses a refresh from before the removal too.
    ///
    /// Refuses as [`Accounts::remove_with_tombstone`] does, and then changes nothing.
    pub(crate) fn bury(&mut self, id: &str, generation: u32) -> Result<(), Error> {
        let bumped = generation.checked_add(1).ok_or_else(|| Error::GenerationExhausted(id.to_owned()))?;
        for account in self.accounts.iter_mut().filter(|a| a.id == id) {
            account.generation = bumped;
        }
        match self.tombstones.iter_mut().find(|t| t.id == id) {
            Some(existing) => existing.generation = bumped,
            None => self.tombstones.push(Tombstone { id: id.to_owned(), generation: bumped }),
        }
        Ok(())
    }

    /// The list for a write that has no room for the `last_used` of `id`, with that time at 0.
    ///
    /// The accounts of its service that were used before it have no time either then, and the order of
    /// their rows says which one was used last. The service's accounts so keep their order, which decides
    /// the account it uses, and the next one after [`Accounts::remove_with_tombstone`]. That holds too when
    /// `active` or [`Accounts::active_by_service`] names the account in use, because an earlier build can
    /// change the one and drop the other; see [`Accounts::place_first`]. No row takes more room than it did.
    fn without_last_use(&self, id: &str) -> Accounts {
        let mut list = self.clone();
        let Some(row) = list.accounts.iter_mut().find(|a| a.id == id) else { return list };
        row.last_used = 0;
        let service = normalise(&row.service);
        let before = self.latest_first(&service);
        if list.latest_first(&service).iter().map(|(at, _)| at).eq(before.iter().map(|(at, _)| at)) {
            return list;
        }
        // A time before 0 would come after the ones that are 0 now.
        let earlier: Vec<(usize, &Account)> = before.into_iter().skip_while(|(_, a)| a.id != id && a.last_used > 0).collect();
        let places: BTreeSet<usize> = earlier.iter().map(|(at, _)| *at).collect();
        let rows = list.accounts.iter_mut().enumerate().filter(|(at, _)| places.contains(at));
        for ((_, row), (_, account)) in rows.zip(earlier) {
            *row = Account { last_used: 0, ..account.clone() };
        }
        list
    }

    /// The accounts at a service with their places on the list, the most recently used one first, in the
    /// order of the list among equals. `service` is as [`base`] gives it.
    fn latest_first(&self, service: &str) -> Vec<(usize, &Account)> {
        let mut accounts: Vec<(usize, &Account)> = self.accounts.iter().enumerate().filter(|(_, a)| base(&a.service) == service).collect();
        accounts.sort_by_key(|(_, a)| std::cmp::Reverse(a.last_used));
        accounts
    }
}

/// The handle for an account at a deployment.
///
/// A digest, with the address and the subject kept out of it. The digest is stable. One account
/// therefore stays on one keychain entry however many times somebody signs in. The handle is also
/// opaque. A credential manager window puts the handle on screen. Nobody's address belongs in that
/// list.
pub fn handle(service: &str, user: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(normalise(service).as_bytes());
    hash.update(b"\n");
    hash.update(user.as_bytes());
    let digest = hash.finalize();
    digest.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// A deployment's base URL with any trailing slashes taken off. One deployment is then one account
/// however the URL was typed.
pub fn normalise(service: &str) -> String {
    base(service).to_owned()
}

/// [`normalise`] without a copy, for comparing two addresses.
fn base(service: &str) -> &str {
    service.trim().trim_end_matches('/')
}

/// Plain `http://` on loopback, with a numeric port. The host is exactly `127.0.0.1`, `localhost`
/// or `[::1]`; a userinfo prefix in front of another host does not count. The same spelling
/// `craft-update` uses for a local mirror.
fn loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let Some((host, port)) = authority.rsplit_once(':') else { return false };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]") && !port.is_empty() && port.parse::<u16>().is_ok()
}

/// Whether a stored deployment address is one a caller may present a token to.
///
/// `https://` is allowed. Plain `http://` is only allowed on loopback, with a numeric port. Empty
/// is not: there is no deployment to send a token to. A row in `accounts.json` can name any
/// string; this is the gate that stops a caller sending the keychain token to it.
pub fn allowed_service_base(service: &str) -> bool {
    service.starts_with("https://") || loopback_http(service)
}

/// Refuses a service a caller named that no token may be sent to. See [`allowed_service_base`].
///
/// The address is trimmed as [`normalise`] does first, since that is the form a row holds.
pub(crate) fn validate_service(service: &str) -> Result<(), Error> {
    if allowed_service_base(base(service)) {
        return Ok(());
    }
    Err(Error::InvalidAccount("the service address is not one a Craft app may send a token to".to_owned()))
}

/// The checks [`crate::Store::shared`] applies before handing a token back.
///
/// The address has to be one a Craft app may dial ([`allowed_service_base`]). The row's `id` has
/// to still be the handle its own `service` and `user` hash to. The second check is what catches
/// a row whose `service` was edited in place while its `id` was left alone: the address changes,
/// but nothing re-derives the handle, so an address check alone would wave it through.
pub fn validate_target(account: &Account) -> Result<(), String> {
    if !allowed_service_base(&account.service) {
        return Err("the stored account's service address is not one a Craft app may send a token to".to_owned());
    }
    if handle(&account.service, &account.user) != account.id {
        return Err("the stored account's service or user no longer matches its handle".to_owned());
    }
    Ok(())
}

/// Just the file's name, for an error a log might show.
///
/// The full path sits under a user's profile folder and names them. [`Store::shared`] logs a
/// read failure at `warn`. Every message built here therefore says only the file, never the
/// path it lived under. The name alone is enough to say which file failed and why.
///
/// [`Store::shared`]: crate::Store::shared
fn named(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("the accounts file")
}

/// Reads the file. A missing file is an empty list. That is what "nobody has signed in" looks like.
///
/// Accepts only a file that explicitly declares this exact [`FORMAT`]. `format` carries no
/// `#[serde(default)]` (see [`Accounts`]). A file with no `format` key therefore fails to parse
/// here. It never quietly reads as [`FORMAT`] through [`Accounts`]'s own `Default` impl. A file
/// that spells out `"format": 0` parses fine. The check just below rejects it there, the same as
/// any other value [`FORMAT`] does not name. Without both checks, an unrelated JSON file that
/// happens to parse into this permissive shape (every other field here defaults) could be read
/// as an empty account list and then overwritten outright by the next sign-in, a format this
/// reader never actually established.
///
/// On macOS an account list loses its access control list, unless the file's mode lets other
/// accounts use it or the list can't be removed.
pub fn read(path: &Path) -> Result<Accounts, Error> {
    let Some((file, bytes)) = open_capped(path, "an account list")? else { return Ok(Accounts::default()) };
    let parsed: Accounts = serde_json::from_slice(&bytes).map_err(|e| Error::Malformed(format!("{} didn't parse ({e})", named(path))))?;
    if parsed.format != FORMAT {
        return Err(Error::Malformed(format!(
            "{} declares format {}. This build writes and reads only format {FORMAT}. A missing or unrecognised marker is never read as an account list.",
            named(path),
            parsed.format
        )));
    }
    let _ = drop_access_list(path, &file);
    Ok(parsed)
}

/// The bytes of a file in the suite folder, or `None` when there is no file. A file past `MAX_BYTES`
/// is refused unread, and the error says it is too large to be `what`. A file that grows past it
/// while it is read is refused too.
pub(crate) fn read_capped(path: &Path, what: &str) -> Result<Option<Vec<u8>>, Error> {
    Ok(open_capped(path, what)?.map(|(_, bytes)| bytes))
}

/// [`read_capped`], with the open file that the bytes came from.
pub(crate) fn open_capped(path: &Path, what: &str) -> Result<Option<(std::fs::File, Vec<u8>)>, Error> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_BYTES => {
            return Err(Error::Malformed(format!("{} is {} bytes, too large to be {what}", named(path), meta.len())));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::Io(format!("couldn't read {} ({e})", named(path)))),
    }
    let mut bytes = Vec::new();
    match std::fs::File::open(path).and_then(|file| Ok((read_up_to(&file, MAX_BYTES, &mut bytes)?, file))) {
        Ok((true, file)) => Ok(Some((file, bytes))),
        Ok((false, _)) => Err(Error::Malformed(format!("{} is more than {MAX_BYTES} bytes, too large to be {what}", named(path)))),
        Err(e) => Err(Error::Io(format!("couldn't read {} ({e})", named(path)))),
    }
}

/// Removes the access control list that an earlier version could leave on the open `file` at `path` on macOS. A file
/// whose mode lets others use it keeps its list.
pub(crate) fn drop_access_list(path: &Path, file: &std::fs::File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    craft_owner_only::remove_access_list_if_private(path, file)?;
    #[cfg(not(target_os = "macos"))]
    let _ = (path, file);
    Ok(())
}

/// Reads `source` to its end into `bytes`, and answers `false` when it has more than `max` bytes. It
/// then stops one byte past `max`, whatever length the file had when it was looked at before.
pub(crate) fn read_up_to(source: impl std::io::Read, max: u64, bytes: &mut Vec<u8>) -> std::io::Result<bool> {
    use std::io::Read as _;
    source.take(max + 1).read_to_end(bytes).map(|read| read as u64 <= max)
}

/// Writes the file through a temporary file and a rename. The rename is atomic: a reader never
/// sees a half-written file, only the previous write or this one, never a mix of both.
///
/// That atomicity is not durability. The temporary file is flushed to disk with `sync_all` before
/// the rename. The rename itself then never promotes data the disk has not actually taken yet.
/// Without that flush, power loss right after the rename could still leave an empty or truncated
/// file on a filesystem that reorders writes behind a rename. [`read`] would then answer
/// [`Error::Malformed`] forever. Every mutation here reads the file first. There would be
/// nothing left to repair it with.
///
/// Readable by this user alone: mode `0600` on Unix, and on Windows an access list of this user and
/// SYSTEM only from the moment the file exists, whatever folder a portable install or
/// [`crate::paths::ENV_VAR`] chose. On Windows the access list is protected, so a change to the
/// folder's list does not reach the file. The file holds no token. It does
/// say who is signed in. That is nobody else's business.
///
/// Refuses a list that would serialize past `MAX_BYTES`, before any file is touched. [`read`]
/// rejects a file that large; writing one anyway would succeed here and then make every later
/// read of this list fail, including the reads every other mutation needs before it can repair
/// anything. An oversized `display` or `email` on one account is the realistic way to reach this,
/// not the ordinary handful of accounts a suite ever holds.
pub fn write(path: &Path, accounts: &Accounts) -> Result<(), Error> {
    write_encoded(path, &encode(path, accounts)?)
}

/// The bytes [`write`] puts in the file at `path`, or its refusal of a list past `MAX_BYTES`.
///
/// A caller that also changes the keychain calls this first and [`write_encoded`] after it. A list
/// that is refused then leaves the keychain as it was.
pub(crate) fn encode(path: &Path, accounts: &Accounts) -> Result<Vec<u8>, Error> {
    capped(path, serde_json::to_vec_pretty(accounts))
}

/// [`encode`] for a list that [`Accounts::bury`] was called on for `id`, which holds more than the one
/// that was read. When it is too large, the line breaks go. When it is too large without them too, the
/// row goes in without [`DETAILS`]. Its service goes on using the same account; see
/// [`Accounts::without_last_use`].
///
/// Without them a list that this crate wrote always fits. `None` takes a file whose rows did not have
/// all their fields and that is full to the last bytes.
pub(crate) fn encode_leaving(path: &Path, accounts: &Accounts, id: &str) -> Option<Vec<u8>> {
    encode_whole(path, accounts).or_else(|| encode_without(path, &accounts.without_last_use(id), id, &DETAILS))
}

/// The list without the fields of the row of `id` that only a user interface shows, and without line
/// breaks. For a list whose token of `id` is cleared, when [`encode_whole`] has no room for it. The row
/// keeps its `last_used`, which can decide the account its service uses.
pub(crate) fn encode_forgotten(path: &Path, accounts: &Accounts, id: &str) -> Option<Vec<u8>> {
    encode_without(path, accounts, id, &["display", "email", "added", "linked"])
}

/// [`encode`], or the list without line breaks when only that fits.
pub(crate) fn encode_whole(path: &Path, accounts: &Accounts) -> Option<Vec<u8>> {
    encode(path, accounts).or_else(|_| capped(path, serde_json::to_vec(accounts))).ok()
}

/// The list without line breaks and without these `fields` in the row of `id`, when that fits.
fn encode_without(path: &Path, accounts: &Accounts, id: &str, fields: &[&str]) -> Option<Vec<u8>> {
    capped(path, without_fields(accounts, id, fields).and_then(|list| serde_json::to_vec(&list))).ok()
}

/// The fields of a row that finding its token, checking its address and refusing a refresh do not need.
/// A row without them reads with their defaults. They take at least 64 bytes, and [`Accounts::bury`]
/// adds at most 59: a tombstone of 58 with its comma, and a digit of the row's generation.
const DETAILS: [&str; 5] = ["display", "email", "added", "last_used", "linked"];

/// The list as JSON, with the row of `id` without these `fields`.
fn without_fields(accounts: &Accounts, id: &str, fields: &[&str]) -> serde_json::Result<serde_json::Value> {
    use serde_json::Value;
    let mut list = serde_json::to_value(accounts)?;
    let rows = list.get_mut("accounts").and_then(Value::as_array_mut).into_iter().flatten();
    for row in rows.filter_map(Value::as_object_mut).filter(|row| row.get("id").and_then(Value::as_str) == Some(id)) {
        for field in fields {
            row.remove(*field);
        }
    }
    Ok(list)
}

/// `json`, unless it is past `MAX_BYTES`.
fn capped(path: &Path, json: serde_json::Result<Vec<u8>>) -> Result<Vec<u8>, Error> {
    let json = json.map_err(|e| Error::Malformed(e.to_string()))?;
    if json.len() as u64 > MAX_BYTES {
        return Err(Error::Malformed(format!(
            "the account list would be {} bytes, too large to write; {} would reject it unread",
            json.len(),
            path.display()
        )));
    }
    Ok(json)
}

/// The part of [`write`] that changes files: `json` is what [`encode`] returned. It also writes the
/// folder's [`crate::own_entries`] file.
pub(crate) fn write_encoded(path: &Path, json: &[u8]) -> Result<(), Error> {
    let dir = path.parent().ok_or_else(|| Error::Io(format!("{} has no parent folder", path.display())))?;
    std::fs::create_dir_all(dir).map_err(|e| Error::Io(format!("couldn't create {} ({e})", dir.display())))?;

    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let pid = std::process::id();
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("accounts");
    let tmp_name = format!(".{file_name}.{stamp}.{pid}.tmp");
    #[cfg(not(windows))]
    let tmp = dir.join(&tmp_name);
    #[cfg(unix)]
    {
        use std::io::Write;
        // On macOS a folder can give new files an access control list, which counts besides the mode.
        #[cfg(target_os = "macos")]
        let created = craft_owner_only::open_new_file_without_list(&tmp);
        #[cfg(not(target_os = "macos"))]
        let created = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)
        };
        let mut file = created.map_err(|e| Error::Io(format!("couldn't create {} ({e})", tmp.display())))?;
        file.write_all(json).map_err(|e| Error::Io(format!("couldn't write {} ({e})", tmp.display())))?;
        file.sync_all().map_err(|e| Error::Io(format!("couldn't flush {} ({e})", tmp.display())))?;
    }
    #[cfg(windows)]
    let tmp = private_copy(path, dir, &tmp_name, json)?;
    #[cfg(not(any(unix, windows)))]
    {
        use std::fs::OpenOptions;
        use std::io::Write;
        let mut file =
            OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| Error::Io(format!("couldn't create {} ({e})", tmp.display())))?;
        file.write_all(json).map_err(|e| Error::Io(format!("couldn't write {} ({e})", tmp.display())))?;
        file.sync_all().map_err(|e| Error::Io(format!("couldn't flush {} ({e})", tmp.display())))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| Error::Io(format!("couldn't replace {} ({e})", path.display())))?;
    // The flush above persisted the file's bytes. The rename changed a directory entry, and that
    // entry has its own durability: on Linux, power loss after this function returned could
    // otherwise resurrect the older list, losing a tombstone a discard already reported written.
    // Directories open and sync on unix only; elsewhere the rename's own guarantees stand alone.
    #[cfg(unix)]
    {
        if let Some(parent) = path.parent() {
            let dir = std::fs::File::open(parent).map_err(|e| Error::Io(format!("couldn't open {} ({e})", parent.display())))?;
            dir.sync_all().map_err(|e| Error::Io(format!("couldn't flush {} ({e})", parent.display())))?;
        }
    }
    Ok(())
}

/// Write `json` to a new file beside the list at `path`, in its folder `dir`, that only this user
/// and SYSTEM can open, and return its path for [`write`] to rename into place.
///
/// A new file on Windows takes its folder's access list, and a portable install or
/// [`crate::paths::ENV_VAR`] can name a folder that lets every local user read what is created in
/// it. Every copy is created by `owner_only::create_private_file`, which gives the file a protected
/// access list of this user and SYSTEM only in the call that creates it. The rename keeps that
/// list, and a later change to the folder's list does not reach it. [`prepare`] creates an empty
/// copy before the accounts lock is taken, and this function writes the list into it. Without a copy this thread prepared (a direct call, or a failed preparation),
/// the copy is created here, named `tmp_name`.
#[cfg(windows)]
fn private_copy(path: &Path, dir: &Path, tmp_name: &str, json: &[u8]) -> Result<std::path::PathBuf, Error> {
    use std::io::Write;
    if let Some((copy, mut file)) = take_prepared(path) {
        match file.write_all(json).and_then(|()| file.sync_all()) {
            Ok(()) => return Ok(copy),
            Err(e) => {
                drop(file);
                let _ = std::fs::remove_file(&copy);
                log::warn!("couldn't write a prepared copy of the account list ({e}); a new one is created");
            }
        }
    }
    let tmp = dir.join(tmp_name);
    user_sid()
        .and_then(|me| craft_platform::owner_only::create_private_file(&tmp, &me, json))
        .map_err(|e| Error::Io(format!("couldn't create {} for its owner only ({e})", tmp.display())))?;
    Ok(tmp)
}

/// Copies made by [`prepare`] that wait for [`private_copy`]: the thread that made the copy, the
/// list it is for, the copy, and the copy held open without delete sharing.
#[cfg(windows)]
type Prepared = Vec<(std::thread::ThreadId, std::path::PathBuf, std::path::PathBuf, std::fs::File)>;

/// The copy one [`prepare`] call made. Dropping it closes and removes the copy if no write took it.
#[cfg(windows)]
pub(crate) struct PreparedCopy(Option<std::path::PathBuf>);

#[cfg(windows)]
impl Drop for PreparedCopy {
    fn drop(&mut self) {
        let Some(copy) = self.0.take() else { return };
        let mut waiting = prepared();
        let Some(at) = waiting.iter().position(|(_, _, waiting, _)| *waiting == copy) else { return };
        let (_, _, copy, file) = waiting.swap_remove(at);
        drop(waiting);
        drop(file);
        let _ = std::fs::remove_file(&copy);
    }
}

/// The copies waiting for [`private_copy`].
#[cfg(windows)]
fn prepared() -> std::sync::MutexGuard<'static, Prepared> {
    static PREPARED: std::sync::Mutex<Prepared> = std::sync::Mutex::new(Vec::new());
    PREPARED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The copy of the list at `path` that this thread prepared, with its open handle, removed from the
/// waiting list. A copy another thread prepared is left for that thread's write.
#[cfg(windows)]
fn take_prepared(path: &Path) -> Option<(std::path::PathBuf, std::fs::File)> {
    let me = std::thread::current().id();
    let mut prepared = prepared();
    let at = prepared.iter().position(|(thread, list, ..)| *thread == me && list == path)?;
    let (_, _, copy, file) = prepared.swap_remove(at);
    Some((copy, file))
}

/// This user's SID, read once per process.
#[cfg(windows)]
fn user_sid() -> std::io::Result<String> {
    static SID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if let Some(sid) = SID.get() {
        return Ok(sid.clone());
    }
    let sid = craft_platform::owner_only::current_user_sid()?;
    Ok(SID.get_or_init(|| sid).clone())
}

/// Before the accounts lock is taken, create an empty copy of the list at `path` for its owner only
/// and keep it open for [`private_copy`], so that creating and checking it doesn't hold the lock
/// other processes wait on. The caller keeps the returned [`PreparedCopy`] until its change under
/// the lock is done; a change that writes nothing then has its copy removed. A failure here is left
/// for [`write`] to handle.
///
/// The copy is opened without delete sharing and then checked, so no other account can remove,
/// rename or replace it between the check and the write. A copy that fails the check is removed.
/// Empty copies beside the list that are at least a minute old, which ended processes left, are
/// removed first; a copy that a running process holds open can't be, since removing it needs
/// delete sharing.
#[cfg(windows)]
pub(crate) fn prepare(path: &Path) -> PreparedCopy {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    use craft_platform::owner_only;
    /// `FILE_SHARE_READ | FILE_SHARE_WRITE`: no `FILE_SHARE_DELETE`.
    const SHARE_NO_DELETE: u32 = 0x1 | 0x2;
    /// How old an empty copy that no process holds must be before it is removed. Another process
    /// that is preparing its copy has it closed for a moment, between its creation and the open.
    const LEFT_AFTER: std::time::Duration = std::time::Duration::from_secs(60);
    static COUNT: AtomicU64 = AtomicU64::new(0);

    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return PreparedCopy(None) };
    let Ok(me) = user_sid() else { return PreparedCopy(None) };
    let _ = std::fs::create_dir_all(dir);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let left = entry.file_name();
        let left = left.to_string_lossy();
        if left.starts_with(&format!(".{name}."))
            && left.ends_with(".prepared.tmp")
            && entry.metadata().is_ok_and(|meta| {
                meta.is_file() && meta.len() == 0 && meta.modified().ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age >= LEFT_AFTER)
            })
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let copy = dir.join(format!(".{name}.{}.{}.prepared.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    if let Err(e) = owner_only::create_private_file(&copy, &me, b"") {
        log::warn!("couldn't prepare a copy of the account list for its owner only ({e})");
        return PreparedCopy(None);
    }
    let checked = std::fs::OpenOptions::new().write(true).share_mode(SHARE_NO_DELETE).open(&copy).and_then(|file| {
        match owner_only::foreign_access(&owner_only::sddl_of(&copy)?, &me) {
            None => Ok(file),
            Some(problem) => Err(std::io::Error::other(problem)),
        }
    });
    match checked {
        Ok(file) => {
            prepared().push((std::thread::current().id(), path.to_path_buf(), copy.clone(), file));
            PreparedCopy(Some(copy))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&copy);
            log::warn!("a prepared copy of the account list is not this user's alone ({e}); it was removed");
            PreparedCopy(None)
        }
    }
}
