//! System-wide hotkeys: chords that run a command while another application has the keyboard.
//!
//! [`GlobalHotkeys`] registers chords with the operating system: `RegisterHotKey` on Windows, a
//! Carbon hotkey on macOS and a key grab on the X11 root window on Linux and the BSDs.
//! [`GlobalHotkeys::poll`] returns each press and each release as a [`GlobalEvent`] naming the
//! command. A Wayland session is refused with [`GlobalError::Wayland`]: an X11 grab there sees
//! only keys typed into X11 windows. Other systems are refused with [`GlobalError::Unsupported`].
//!
//! The thread that calls [`GlobalHotkeys::new`] matters. On Windows the hotkey messages go to that
//! thread, which must run a message loop (the UI thread of a winit or eframe app does). On macOS it
//! must be the main thread. On X11 any thread works.

use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock, PoisonError};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::chord::{Chord, Key, Platform};
use crate::command::CommandRef;

/// The most chords one [`GlobalHotkeys`] holds.
pub const MAX_GLOBAL: usize = 128;

/// The most key events kept between two [`GlobalHotkeys::poll`] calls. Older events are dropped
/// first.
pub const MAX_QUEUED: usize = 256;

/// The most events waiting for [`GlobalHotkeys::poll`] before presses are dropped without their
/// releases: [`MAX_QUEUED`], and one press still held and one release of an earlier press for
/// each of [`MAX_GLOBAL`] chords.
pub const MAX_PENDING: usize = MAX_QUEUED + 2 * MAX_GLOBAL;

/// Whether a [`GlobalEvent`] is the key going down or coming back up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyState {
    /// The chord went down.
    Pressed,
    /// The chord came back up.
    Released,
}

/// A press or a release of a registered chord.
#[derive(Clone, Debug, PartialEq)]
pub struct GlobalEvent {
    /// The command the chord runs.
    pub command: CommandRef,
    /// The chord that was pressed or released.
    pub chord: Chord,
    /// Whether the chord went down or came up.
    pub state: KeyState,
}

/// Why a chord was not registered, or why [`GlobalHotkeys::new`] failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GlobalError {
    /// The operating system is not Windows, macOS, Linux or a BSD.
    Unsupported,
    /// The desktop session is Wayland, where X11 key grabs miss keys typed into Wayland windows.
    Wayland,
    /// No X11 display could be opened. Holds the connection error.
    NoDisplay(String),
    /// Another [`GlobalHotkeys`] is open in this process.
    AlreadyOpen,
    /// The key has no physical key of its own (`+`, `:`, `|`, `?`, `!`, `{`, `}`), or the system
    /// cannot grab it (`'` on X11). On X11 a key is also refused when the current layout types its
    /// character only with AltGr (`[` on German): the grab would go to the key that types it
    /// (Ctrl+8 for Ctrl+[). A symbol the layout types with Shift is refused with Shift in the chord
    /// (Ctrl+Shift+. on French AZERTY), since the keymap writes that press without Shift (Ctrl+.).
    /// A key is also refused when another layout group types a different key a chord can name.
    /// This X11 check covers the first two layout groups. For Windows punctuation the installed
    /// layouts must agree on one virtual key and modifier mask, without AltGr.
    Unbindable(Chord),
    /// A chord without Cmd, Ctrl or Alt whose key is not F1 to F35: it would take the key from
    /// typing in every application.
    TypingKey(Chord),
    /// On Windows, a chord with Ctrl and Alt on a letter, digit, symbol or Space key. Windows reports
    /// AltGr as Ctrl+Alt, so the chord would take a character from typing in every application on
    /// layouts with AltGr (Ctrl+Alt+E types `€` on German).
    AltGr(Chord),
    /// This set already holds the chord, or a chord the platform treats as the same one (`Cmd+K`
    /// and `Ctrl+K` off macOS; on X11, two keys the layout types on one key, such as Ctrl+- and
    /// Ctrl+6 on French AZERTY).
    Duplicate(Chord),
    /// The operating system or another application holds the chord. On X11 also a chord whose
    /// earlier grab this set could not release after a keyboard layout change moved its key.
    Taken(Chord),
    /// The set already holds [`MAX_GLOBAL`] chords.
    TooMany,
    /// [`GlobalHotkeys::unregister`] was given a chord the set does not hold.
    NotRegistered(Chord),
    /// The operating system refused. Holds its message.
    Os(String),
}

impl fmt::Display for GlobalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GlobalError::Unsupported => f.write_str("system-wide hotkeys are not available on this operating system"),
            GlobalError::Wayland => f.write_str("system-wide hotkeys are not available in a Wayland session"),
            GlobalError::NoDisplay(e) => write!(f, "no X11 display: {e}"),
            GlobalError::AlreadyOpen => f.write_str("system-wide hotkeys are already open in this process"),
            GlobalError::Unbindable(c) => write!(f, "{c} has no key of its own"),
            GlobalError::TypingKey(c) => write!(f, "{c} needs Cmd, Ctrl or Alt to work system-wide"),
            GlobalError::AltGr(c) => write!(f, "{c} is AltGr on Windows, which types characters on many keyboard layouts"),
            GlobalError::Duplicate(c) => write!(f, "{c} is already registered"),
            GlobalError::Taken(c) => write!(f, "{c} is in use by the system or another application"),
            GlobalError::TooMany => write!(f, "more than {MAX_GLOBAL} system-wide hotkeys"),
            GlobalError::NotRegistered(c) => write!(f, "{c} is not registered"),
            GlobalError::Os(e) => write!(f, "the system refused the hotkey: {e}"),
        }
    }
}

impl std::error::Error for GlobalError {}

/// A binding [`GlobalHotkeys::replace`] could not register.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    /// The command of the binding.
    pub command: CommandRef,
    /// The chord of the binding.
    pub chord: Chord,
    /// Why the chord was not registered.
    pub error: GlobalError,
}

type Waker = Arc<dyn Fn() + Send + Sync>;

/// Events from the operating system, waiting for [`GlobalHotkeys::poll`].
struct Shared {
    inbox: Mutex<Inbox>,
    waker: Mutex<Option<Waker>>,
}

#[derive(Default)]
struct Inbox {
    queue: Queue,
    /// IDs of Windows registrations in progress or live. Late events for retired IDs
    /// must stay out of the bounded queue, where they could evict live events.
    windows_ids: BTreeSet<u32>,
    /// Process-wide because the backend's detached release polls can outlive the manager.
    next_windows_id: u32,
}

impl Inbox {
    fn register_windows(&mut self, mut hotkey: HotKey) -> Result<HotKey, GlobalError> {
        if self.next_windows_id >= WINDOWS_ID_LIMIT {
            return Err(GlobalError::Os("Windows hotkey registration IDs are exhausted for this process".into()));
        }
        hotkey.id = self.next_windows_id;
        self.next_windows_id += 1;
        self.windows_ids.insert(hotkey.id());
        Ok(hotkey)
    }

    fn push(&mut self, event: GlobalHotKeyEvent, platform: Platform) -> bool {
        if platform == Platform::Windows && !self.windows_ids.contains(&event.id) {
            return false;
        }
        push_bounded(&mut self.queue, event);
        true
    }

    fn retire_windows(&mut self, id: u32) {
        self.windows_ids.remove(&id);
        self.queue.events.retain(|event| event.id != id);
    }
}

#[derive(Default)]
struct Queue {
    events: VecDeque<GlobalHotKeyEvent>,
    /// Events were dropped since the last drain, so which chords are down is unknown.
    overflowed: bool,
}

impl Queue {
    /// A failed X11 batch can have grabbed some keys before rollback. Events from those
    /// registrations belong to the abandoned grab, even if the same id is registered on retry.
    fn discard_rolled_back(&mut self, hotkeys: &[HotKey], entries: &[Entry]) {
        let abandoned: Vec<_> =
            hotkeys.iter().map(HotKey::id).filter(|&id| !entries.iter().any(|entry| !entry.retired && entry.hotkey.id() == id)).collect();
        self.events.retain(|event| !abandoned.contains(&event.id));
    }

    fn discard_rejected(&mut self, id: u32, entries: &[Entry]) {
        if !entries.iter().any(|entry| !entry.retired && entry.hotkey.id() == id) {
            self.events.retain(|event| event.id != id || event.state != HotKeyState::Pressed);
        }
    }

    /// Clear queued presses for IDs a backend with chord-derived IDs can reuse.
    fn discard_before_registration(&mut self, hotkeys: &[HotKey]) {
        self.events.retain(|event| event.state != HotKeyState::Pressed || !hotkeys.iter().any(|hotkey| hotkey.id() == event.id));
    }
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared { inbox: Mutex::new(Inbox::default()), waker: Mutex::new(None) })
}

fn inbox() -> std::sync::MutexGuard<'static, Inbox> {
    shared().inbox.lock().unwrap_or_else(PoisonError::into_inner)
}

fn push(event: GlobalHotKeyEvent) {
    if !inbox().push(event, Platform::current()) {
        return;
    }
    // Called outside the inbox lock, so a waker that polls at once does not wait on it.
    let waker = shared().waker.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(wake) = waker {
        wake();
    }
}

fn push_bounded(queue: &mut Queue, event: GlobalHotKeyEvent) {
    if queue.events.len() >= MAX_QUEUED {
        queue.events.pop_front();
        queue.overflowed = true;
    }
    queue.events.push_back(event);
}

fn take_queue() -> Queue {
    std::mem::take(&mut inbox().queue)
}

static OPEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
struct Entry {
    hotkey: HotKey,
    chord: Chord,
    command: CommandRef,
    down: bool,
    /// Release callbacks still expected from presses of this Windows registration.
    release_polls: usize,
    /// The key and modifiers the system grabs ([`KeyMap::grab`]). No two entries share a slot.
    slot: u64,
    /// The entry is leaving the set, and an entry that stays may now hold its hotkey id
    /// ([`GlobalHotkeys::regrab`]): no event goes to it.
    retired: bool,
}

/// System-wide hotkeys, one set per process.
///
/// On Windows, each registration attempt uses a fresh native ID. After 49,152 attempts,
/// new registrations return an error until the process restarts.
///
/// ```no_run
/// use craft_keymap::global::{GlobalHotkeys, KeyState};
/// use craft_keymap::Chord;
///
/// let mut hotkeys = GlobalHotkeys::new()?;
/// hotkeys.register("record.toggle", Chord::parse("Cmd+Shift+F9").unwrap())?;
/// // An egui app passes `move || ctx.request_repaint()`, so a press arrives while it is idle.
/// hotkeys.set_waker(|| {});
/// // Once a frame:
/// for event in hotkeys.poll() {
///     if event.state == KeyState::Pressed {
///         println!("run {}", event.command.key());
///     }
/// }
/// # Ok::<(), craft_keymap::global::GlobalError>(())
/// ```
pub struct GlobalHotkeys {
    manager: GlobalHotKeyManager,
    platform: Platform,
    entries: Vec<Entry>,
    pending: Vec<GlobalEvent>,
    session: Session,
    /// Grabs (hotkey and slot) that may still be registered after a release. Each later change
    /// tries again.
    stuck: Vec<(HotKey, u64)>,
}

impl GlobalHotkeys {
    /// Opens the process's set of system-wide hotkeys. Fails with [`GlobalError::AlreadyOpen`]
    /// while another set is open, with [`GlobalError::Wayland`] or [`GlobalError::NoDisplay`]
    /// where no X11 grab can work, and with [`GlobalError::Unsupported`] on other systems than
    /// Windows, macOS, Linux and the BSDs.
    /// `GlobalHotkeys` must be the only user of global-hotkey's events in the process. It installs
    /// global-hotkey's process-wide event handler once. In global-hotkey 0.9.0, an event sent before
    /// that handler is installed sets the handler cell to `None`. If that happens or other code
    /// installs its own handler first, no events reach [`poll`](Self::poll). Reading the default
    /// channel does not set the handler cell.
    pub fn new() -> Result<GlobalHotkeys, GlobalError> {
        let session = check_session()?;
        if OPEN.swap(true, Ordering::AcqRel) {
            return Err(GlobalError::AlreadyOpen);
        }
        static HANDLER: Once = Once::new();
        HANDLER.call_once(|| GlobalHotKeyEvent::set_event_handler(Some(push)));
        take_queue();
        match GlobalHotKeyManager::new().map_err(|e| GlobalError::Os(e.to_string())).and_then(|manager| check_worker(&manager).map(|()| manager)) {
            Ok(manager) => {
                Ok(GlobalHotkeys { manager, platform: Platform::current(), entries: Vec::new(), pending: Vec::new(), session, stuck: Vec::new() })
            }
            Err(e) => {
                OPEN.store(false, Ordering::Release);
                Err(e)
            }
        }
    }

    /// Calls `wake` from the thread that receives each key event, so an app that draws only on
    /// input can poll. It replaces an earlier waker.
    pub fn set_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        *shared().waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(wake));
    }

    /// Removes the waker.
    pub fn clear_waker(&mut self) {
        *shared().waker.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Registers `chord` to run `command`.
    pub fn register(&mut self, command: impl Into<CommandRef>, chord: Chord) -> Result<(), GlobalError> {
        if self.entries.len() >= MAX_GLOBAL {
            return Err(GlobalError::TooMany);
        }
        let hotkey = hotkey(chord, self.platform)?;
        let keys = registration_mapping(self.platform, [chord], || KeyMap::read(&self.session));
        let (hotkey, slot) = registration_grab(self.platform, mapping_ref(&keys), hotkey, chord)?;
        let _ = self.release(keys.as_ref().ok().and_then(Option::as_ref), [], ReleaseMode::Batch);
        // With chord-derived event IDs, a layout change can put the same ID on different slots.
        // With Windows registration IDs, a layout change can move a chord to a different slot.
        registration_available(&self.entries, &self.stuck, (hotkey, slot), chord, self.platform)?;
        if self.platform != Platform::Windows {
            inbox().queue.discard_before_registration(&[hotkey]);
        }
        let hotkey = self.register_one(hotkey, chord).inspect_err(|_| {
            if self.platform != Platform::Windows {
                self.discard_rejected(hotkey.id());
            }
        })?;
        let keys = registration_mapping(self.platform, [chord], || KeyMap::read(&self.session));
        if let Err(error) = confirm_registration(self.platform, mapping_ref(&keys), (hotkey, slot), chord) {
            self.rollback_registration(keys.as_ref().ok().and_then(Option::as_ref), (hotkey, slot));
            if self.platform != Platform::Windows {
                self.discard_rejected(hotkey.id());
            }
            return Err(error);
        }
        self.entries.push(Entry { hotkey, chord, command: command.into(), down: false, release_polls: 0, slot, retired: false });
        Ok(())
    }

    /// Unregisters `chord` and returns the command it ran. A chord that is held down gets its
    /// release from the next [`poll`](GlobalHotkeys::poll). The chord leaves the set also when
    /// the system reports an error. Cleanup retries for earlier removals have their own outcome.
    /// On X11, an unreadable mapping or one with no key that can release the grab returns an error
    /// and leaves the grab for a later change to release.
    pub fn unregister(&mut self, chord: &Chord) -> Result<CommandRef, GlobalError> {
        // Compared by the chord's own hotkey: the one registered may add Shift ([`KeyMap::grab`]).
        let id = |chord: Chord| hotkey(chord, self.platform).ok().map(|h| h.id());
        let Some(index) = id(*chord).and_then(|wanted| self.entries.iter().position(|e| id(e.chord) == Some(wanted))) else {
            return Err(GlobalError::NotRegistered(*chord));
        };
        let keys = self.read_release_mapping();
        let grab = (self.entries[index].hotkey, self.entries[index].slot);
        let result = self
            .release(keys.as_ref().ok().and_then(Option::as_ref), [grab], ReleaseMode::ReportRequested)
            .map_err(|e| os_error(e, *chord))
            .and(keys.map(|_| ()))
            .and_then(|()| release_result(grab, &self.stuck, *chord));
        // Events the system sent until the chord was unregistered (on X11 the grab thread sends them
        // before `unregister` returns) still go to this command.
        self.flush();
        // Found again by its slot: an entry before it may have left the set ([`GlobalHotkeys::regrab`]).
        let Some(index) = self.entries.iter().position(|e| e.slot == grab.1) else {
            return Err(GlobalError::NotRegistered(*chord));
        };
        let entry = self.entries.remove(index);
        self.entry_removed(&entry);
        result.map(|()| entry.command)
    }

    /// Replaces the registered chords with `bindings`, and returns those that were refused. A
    /// binding that was already registered for the same command stays registered, so a chord held
    /// down through the change is not released. If the initial keyboard mapping read fails,
    /// affected bindings are refused. If there are independent Windows bindings to apply, the
    /// old grabs matching the effective Windows chords refused by the read failure stay registered
    /// with their old commands, and omitted chords are released. Otherwise the set stays as it is.
    /// An empty list always clears the set. On X11 an unreadable mapping defers native releases
    /// until a later change.
    pub fn replace(&mut self, bindings: impl IntoIterator<Item = (CommandRef, Chord)>) -> Vec<Refused> {
        let bindings: Vec<_> = bindings.into_iter().collect();
        let keys = registration_mapping(self.platform, bindings.iter().map(|&(_, chord)| chord), || KeyMap::read(&self.session));
        let (wanted, mut refused) = match resolve(bindings, &keys, self.platform, &self.entries) {
            Ok(resolved) => resolved,
            Err(refused) => return refused,
        };
        let keep = kept(&self.entries, &wanted);
        let gone: Vec<(HotKey, u64)> = self.entries.iter().zip(&keep).filter(|(_, kept)| kept.is_none()).map(|(e, _)| (e.hotkey, e.slot)).collect();
        let _ = self.release(keys.as_ref().ok().and_then(Option::as_ref), gone, ReleaseMode::Batch);
        // Matched again: an entry may have left the set ([`GlobalHotkeys::regrab`]).
        let keep = kept(&self.entries, &wanted);
        // Events the system sent for these chords until they were unregistered go to the
        // commands they ran.
        self.flush();
        let mut slots: Vec<Option<Entry>> = wanted.iter().map(|_| None).collect();
        for (entry, kept) in std::mem::take(&mut self.entries).into_iter().zip(keep) {
            match kept {
                Some(slot) => slots[slot] = Some(entry),
                None => self.entry_removed(&entry),
            }
        }
        // The new bindings, checked against the kept ones and each other, so the batch below never
        // holds a key that a kept entry or another new one grabs.
        let kept_ids: Vec<u64> = slots.iter().flatten().map(|e| e.slot).collect();
        let (mut new, new_ids) = new_entries(&slots, &wanted, self.platform);
        self.entries.extend(slots.iter().flatten().cloned());
        for result in &mut new {
            if let Ok(entry) = result
                && has_stuck_grab(&self.stuck, (entry.hotkey, entry.slot), self.platform)
            {
                *result = Err(GlobalError::Taken(entry.chord));
            }
        }
        // Registered in rounds that fill the room left under `MAX_GLOBAL`, so a chord the system
        // refuses leaves its place to the next one.
        let candidates: Vec<usize> = (0..new.len()).filter(|&i| new[i].is_ok()).collect();
        let room = MAX_GLOBAL.saturating_sub(slots.iter().flatten().count());
        let mut held = kept_ids.clone();
        let left = in_rounds(&candidates, room, |round| {
            self.register_many(&mut new, round, &mut held);
            round.iter().filter(|&&i| new[i].is_ok()).count()
        });
        for &i in left {
            new[i] = Err(GlobalError::TooMany);
        }
        // A second copy of a chord that no copy registered gets the first copy's refusal.
        for i in 0..new.len() {
            let Err(GlobalError::Duplicate(chord)) = new[i] else { continue };
            if !kept_ids.contains(&new_ids[i])
                && let Some(error) = first_refusal(&new, &new_ids, new_ids[i])
            {
                new[i] = Err(error.for_chord(chord));
            }
        }
        // The set in the order of `bindings`, the kept entries in their places.
        let mut registered = std::mem::take(&mut self.entries);
        let mut new = new.into_iter();
        for (slot, (command, chord, _, _)) in slots.into_iter().zip(wanted) {
            let result = match slot {
                Some(entry) => Ok(entry),
                None => new.next().unwrap_or(Err(GlobalError::TooMany)),
            };
            match result {
                Ok(entry) => match registered.iter().position(|current| current.slot == entry.slot) {
                    Some(index) => self.entries.push(registered.remove(index)),
                    None => refused.push(Refused {
                        command,
                        chord,
                        error: GlobalError::Os(format!("the keyboard mapping could not restore the grab for {chord}")),
                    }),
                },
                Err(error) => refused.push(Refused { command, chord, error }),
            }
        }
        refused
    }

    /// Unregisters every chord.
    pub fn clear(&mut self) {
        let keys = self.read_release_mapping().ok().flatten();
        let grabs: Vec<(HotKey, u64)> = self.entries.iter().map(|e| (e.hotkey, e.slot)).collect();
        let _ = self.release(keys.as_ref(), grabs, ReleaseMode::Batch);
        // Every event the system sent for these chords goes to the commands they ran.
        self.flush();
        for entry in std::mem::take(&mut self.entries) {
            self.entry_removed(&entry);
        }
    }

    /// Releases a partial X11 batch by physical slot under the current layout. A new layout
    /// can map the same keysym onto a slot the batch never owned.
    fn rollback_batch(
        &mut self,
        new: &[Result<Entry, GlobalError>],
        at: &[usize],
        hotkeys: &[HotKey],
        held: &mut Vec<u64>,
    ) -> Result<KeyMap, GlobalError> {
        let keys = KeyMap::read(&self.session);
        let grabs = at.iter().filter_map(|&i| new[i].as_ref().ok()).map(|entry| (entry.hotkey, entry.slot));
        let releases = batch_releases(keys.as_ref().ok(), grabs, held);
        let _ = self.release(keys.as_ref().ok(), releases, ReleaseMode::Batch);
        held.retain(|slot| self.entries.iter().any(|entry| !entry.retired && entry.slot == *slot));
        inbox().queue.discard_rolled_back(hotkeys, &self.entries);
        keys.and_then(|_| KeyMap::read(&self.session))
    }

    /// Registers the entries of `new` at the positions `at` and reports the system's refusals.
    /// On X11 a failed request can leave some grabs. Roll those back before retrying the entries
    /// one by one under the current mapping.
    fn register_many(&mut self, new: &mut [Result<Entry, GlobalError>], at: &[usize], held: &mut Vec<u64>) {
        for &i in at {
            if let Ok(entry) = &new[i]
                && let Err(error) = registration_available(&self.entries, &self.stuck, (entry.hotkey, entry.slot), entry.chord, self.platform)
            {
                new[i] = Err(error);
            }
        }
        let hotkeys: Vec<HotKey> = at.iter().filter_map(|&i| new[i].as_ref().ok().map(|e| e.hotkey)).collect();
        if hotkeys.is_empty() {
            return;
        }
        if self.platform != Platform::Windows {
            inbox().queue.discard_before_registration(&hotkeys);
        }
        if !(BATCH && self.manager.register_all(&hotkeys).is_ok()) {
            let retry_keys = BATCH.then(|| self.rollback_batch(new, at, &hotkeys, held));
            for &i in at {
                let result = &mut new[i];
                let Ok(entry) = result else { continue };
                let (hotkey, chord) = (entry.hotkey, entry.chord);
                if let Some(keys) = &retry_keys
                    && let Err(error) =
                        confirm_registration(self.platform, keys.as_ref().map(Some).map_err(Clone::clone), (hotkey, entry.slot), chord)
                            .and_then(|()| registration_available(&self.entries, &self.stuck, (hotkey, entry.slot), chord, self.platform))
                {
                    *result = Err(error);
                    continue;
                }
                match self.register_one(hotkey, chord) {
                    Ok(registered) => entry.hotkey = registered,
                    Err(error) => *result = Err(error),
                }
            }
        }
        held.extend(at.iter().filter_map(|&i| new[i].as_ref().ok().map(|entry| entry.slot)));
        let registered_chords = at.iter().filter_map(|&i| new[i].as_ref().ok().map(|entry| entry.chord));
        let keys = registration_mapping(self.platform, registered_chords, || KeyMap::read(&self.session));
        let mut rejected = Vec::new();
        for &i in at {
            if let Ok(entry) = &new[i] {
                if let Err(error) = confirm_registration(self.platform, mapping_ref(&keys), (entry.hotkey, entry.slot), entry.chord) {
                    rejected.push((entry.hotkey, entry.slot));
                    held.retain(|&slot| slot != entry.slot);
                    new[i] = Err(error);
                } else {
                    self.entries.push(entry.clone());
                }
            }
        }
        for grab in rejected {
            self.rollback_registration(keys.as_ref().ok().and_then(Option::as_ref), grab);
        }
        if self.platform != Platform::Windows {
            for hotkey in hotkeys {
                self.discard_rejected(hotkey.id());
            }
        }
        for result in new.iter_mut() {
            if let Ok(entry) = result
                && held.contains(&entry.slot)
            {
                match self.entries.iter().find(|current| current.slot == entry.slot) {
                    Some(current) => *entry = current.clone(),
                    None => {
                        held.retain(|&slot| slot != entry.slot);
                        *result = Err(GlobalError::Os(format!("the keyboard mapping could not restore the grab for {}", entry.chord)));
                    }
                }
            }
        }
    }

    fn rollback_registration(&mut self, keys: Option<&KeyMap>, grab: Grab) {
        if self.platform == Platform::Windows {
            self.discard_rejected(grab.0.id());
        }
        let held: Vec<u64> = self.entries.iter().filter(|entry| !entry.retired).map(|entry| entry.slot).collect();
        for grab in registration_releases(keys, grab, &held) {
            let _ = self.release(keys, [grab], ReleaseMode::Batch);
        }
    }

    fn register_one(&self, mut hotkey: HotKey, chord: Chord) -> Result<HotKey, GlobalError> {
        if self.platform == Platform::Windows {
            hotkey = inbox().register_windows(hotkey)?;
        }
        if let Err(error) = self.manager.register(hotkey) {
            if self.platform == Platform::Windows {
                self.discard_rejected(hotkey.id());
            }
            return Err(os_error(error, chord));
        }
        Ok(hotkey)
    }

    fn discard_rejected(&self, id: u32) {
        if self.platform == Platform::Windows {
            inbox().retire_windows(id);
        } else {
            inbox().queue.discard_rejected(id, &self.entries);
        }
    }

    fn read_release_mapping(&self) -> Result<Option<KeyMap>, GlobalError> {
        (self.platform != Platform::Windows).then(|| KeyMap::read(&self.session)).transpose()
    }

    /// Releases `grabs` and retries any stuck grabs. Windows releases by the registered ID.
    /// X11 needs the mapping to find a hotkey for each physical slot. An unreadable mapping or
    /// missing key leaves the grab in `stuck`. If the mapping changes during release, retry the
    /// affected grabs and restore entries a release may have removed ([`GlobalHotkeys::regrab`]).
    fn release(&mut self, keys: Option<&KeyMap>, grabs: impl IntoIterator<Item = Grab>, mode: ReleaseMode) -> Result<(), global_hotkey::Error> {
        if self.platform == Platform::Windows {
            return release_windows(&mut self.stuck, grabs, |hotkey| self.manager.unregister(hotkey));
        }
        let held: Vec<u64> = self.entries.iter().filter(|e| !e.retired).map(|e| e.slot).collect();
        let grabs: Vec<(HotKey, u64)> = grabs.into_iter().collect();
        let leaving: Vec<u64> = grabs.iter().map(|&(_, slot)| slot).collect();
        let (mut hotkeys, mut sent, mut stuck) = to_release(keys, std::mem::take(&mut self.stuck), [], &held);
        let (requested, sent_requested, stuck_requested) = to_release(keys, Vec::new(), grabs, &held);
        stuck.extend(stuck_requested);
        self.stuck = stuck;
        let Some(keys) = keys else { return Ok(()) };
        let retry_count = hotkeys.len();
        hotkeys.extend(requested);
        let result = unregister_mapped(&hotkeys, retry_count, mode, |batch| self.unregister_many(batch));
        sent.extend(sent_requested);
        if sent.is_empty() {
            return result;
        }
        let now = KeyMap::read(&self.session).ok();
        self.stuck.extend(unconfirmed(sent, keys, now.as_ref()));
        let Some(now) = now.filter(|now| now != keys) else { return result };
        // The entries that stay hold their slots; those leaving may share a stuck grab's slot.
        let staying: Vec<u64> = held.into_iter().filter(|slot| !leaving.contains(slot)).collect();
        let (again, sent, stuck) = to_release(Some(&now), std::mem::take(&mut self.stuck), [], &staying);
        self.stuck = stuck;
        let mut after = None;
        if !sent.is_empty() {
            let _ = self.unregister_many(&again);
            let read = KeyMap::read(&self.session).ok();
            self.stuck.extend(unconfirmed(sent, &now, read.as_ref()));
            after = read.filter(|after| *after != now);
            hotkeys.extend(again);
        }
        // When the mapping changed again meanwhile, the releases may have been looked up in either.
        let maps: Vec<&KeyMap> = std::iter::once(&now).chain(after.as_ref()).collect();
        self.regrab(&maps, &hotkeys, &leaving);
        result
    }

    /// Grabs again the entries (other than those whose slot is in `leaving`) whose grab one of
    /// `released` leads to in one of the mappings `maps`: when global-hotkey looked a release up in
    /// that mapping, it removed the entry's grab. Each is registered through the hotkey that leads
    /// to its key in the last of `maps` ([`KeyMap::release`]), which becomes its hotkey. When the
    /// release was looked up in another mapping, the grab is still there, global-hotkey refuses the
    /// new one as registered, and the entry keeps its hotkey. global-hotkey gives the same error
    /// when another client grabbed the key in between, which this cannot tell apart. An entry that
    /// cannot be grabbed again (no key leads there, or its hotkey id is a staying entry's or a
    /// stuck grab's) leaves the set, and its grab goes to `stuck`.
    fn regrab(&mut self, maps: &[&KeyMap], released: &[HotKey], leaving: &[u64]) {
        let Some(&now) = maps.last() else { return };
        let mut hits: Vec<usize> = maps.iter().flat_map(|map| hit(&self.entries, released, leaving, map)).collect();
        hits.sort_unstable();
        hits.dedup();
        if !hits.is_empty() {
            // Events that came under the entries' hotkeys so far go to them before the ids change.
            self.flush();
            // An entry below may take the hotkey id of one leaving, whose grab is gone. Its later
            // events, until the leaving one is removed, go to it.
            retire(&mut self.entries, leaving);
        }
        for i in hits.into_iter().rev() {
            let entry = &self.entries[i];
            let free = |id: u32| {
                !self.stuck.iter().any(|(stuck, _)| stuck.id() == id)
                    && !self.entries.iter().enumerate().any(|(j, e)| j != i && !leaving.contains(&e.slot) && e.hotkey.id() == id)
            };
            let hotkey = now.release(entry.hotkey, entry.slot).filter(|hotkey| free(hotkey.id()));
            match hotkey.map(|hotkey| (hotkey, self.manager.register(hotkey))) {
                Some((hotkey, Ok(()))) => {
                    let entry = &mut self.entries[i];
                    entry.hotkey = hotkey;
                    // The removed grab sends no release of a press under the old hotkey.
                    if entry.down {
                        entry.down = false;
                        let event = GlobalEvent { command: entry.command.clone(), chord: entry.chord, state: KeyState::Released };
                        push_pending(&mut self.pending, event);
                    }
                }
                Some((_, Err(global_hotkey::Error::AlreadyRegistered(_)))) => {}
                _ => {
                    let entry = self.entries.remove(i);
                    self.stuck.push((entry.hotkey, entry.slot));
                    self.entry_removed(&entry);
                }
            }
        }
    }

    /// Unregisters `hotkeys` from the system, in one request on X11. The entries go whether or
    /// not the system confirms: the app asked for them to go. Returns the last error.
    fn unregister_many(&self, hotkeys: &[HotKey]) -> Result<(), global_hotkey::Error> {
        if hotkeys.is_empty() {
            return Ok(());
        }
        if BATCH {
            return self.manager.unregister_all(hotkeys);
        }
        let mut result = Ok(());
        for &hotkey in hotkeys {
            if let Err(error) = self.manager.unregister(hotkey) {
                result = Err(error);
            }
        }
        result
    }

    /// The registered chords and their commands, in registration order.
    pub fn bindings(&self) -> impl Iterator<Item = (&CommandRef, Chord)> {
        self.entries.iter().map(|e| (&e.command, e.chord))
    }

    /// The presses and releases since the last call, in order. A chord held down is pressed once;
    /// a release without its press is left out. When the system event queue overflows,
    /// every chord that was down is released first. When more than
    /// [`MAX_QUEUED`] events wait here, the oldest press whose release also waits is dropped with
    /// that release. Past [`MAX_PENDING`] events the oldest press is dropped; releases never are.
    pub fn poll(&mut self) -> Vec<GlobalEvent> {
        self.flush();
        std::mem::take(&mut self.pending)
    }

    /// Moves the system's events into `pending`, matched to the current entries.
    fn flush(&mut self) {
        let queue = take_queue();
        drain(&mut self.entries, queue, &mut self.pending, self.platform);
    }

    /// Gives `entry`, which has left the set, its release when it is held.
    fn entry_removed(&mut self, entry: &Entry) {
        if self.platform == Platform::Windows {
            inbox().retire_windows(entry.hotkey.id());
        }
        if entry.down {
            push_pending(&mut self.pending, GlobalEvent { command: entry.command.clone(), chord: entry.chord, state: KeyState::Released });
        }
    }
}

/// The code the backend grabs for `code`, or `None` when it cannot grab the key. global-hotkey's
/// X11 backend grabs `IntlBackslash` and `Backslash` as the one `backslash` keysym, so both chords
/// get one hotkey id there and the second is refused as a duplicate. It looks `Quote` up as the
/// `leftsinglequotemark` keysym, which the `'` key does not type.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn backend_code(code: Code) -> Option<Code> {
    match code {
        Code::IntlBackslash => Some(Code::Backslash),
        Code::Quote => None,
        code => Some(code),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
fn backend_code(code: Code) -> Option<Code> {
    Some(code)
}

/// The X11 connection [`KeyMap::read`] reads the keyboard mapping through.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
type Session = x11rb::rust_connection::RustConnection;

#[cfg(not(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
struct Session;

/// The keyboard mapping of the X11 display: for each key code from `min_keycode` on,
/// `per_keycode` keysyms. XKB lists group 1 levels 1 and 2, then group 2 levels 1 and 2, then
/// the higher levels (AltGr) and groups; a layout with one group repeats it as group 2.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
#[derive(PartialEq)]
struct KeyMap {
    min_keycode: u8,
    per_keycode: usize,
    keysyms: Vec<u32>,
}

#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
impl KeyMap {
    fn read(display: &Session) -> Result<KeyMap, GlobalError> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::ConnectionExt;
        let setup = display.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let os = |e: &dyn fmt::Display| GlobalError::Os(format!("cannot read the keyboard mapping: {e}"));
        let reply = display.get_keyboard_mapping(min, max.saturating_sub(min).saturating_add(1)).map_err(|e| os(&e))?.reply().map_err(|e| os(&e))?;
        Ok(KeyMap { min_keycode: min, per_keycode: usize::from(reply.keysyms_per_keycode), keysyms: reply.keysyms })
    }

    /// The hotkey to register for `chord` (whose own hotkey is `hotkey`), and the key code and
    /// modifiers global-hotkey grabs for it as one number. It grabs the first key code whose
    /// keysyms hold the key's keysym. The chord is refused when that key types the keysym only at
    /// a third or later level (AltGr): the grab would then go to another key than the one `chord`
    /// names. A letter may also be in group 2 when the key types no letter, digit or other key a
    /// chord names in group 1. Letters and digits may be at level 2 (`A` is the
    /// shifted letter, and French AZERTY types digits with Shift). A symbol at level 2 is the
    /// press with Shift, which the keymap writes without Shift (Ctrl+. for Ctrl+Shift+; on French
    /// AZERTY): the hotkey adds Shift, and the chord is refused when it holds Shift itself. Other
    /// keys must be at level 1. Other groups must not type a different key a chord names at the
    /// level selected by the registered modifiers. Letters are compared without case. Digits match
    /// either level in the other group. A missing shifted keysym repeats the group's first keysym,
    /// uppercased for ASCII Latin letters, before the groups are compared. When the other group's
    /// keysym at that level names no key (`:` with Shift), the keymap writes the press as Shift
    /// plus that group's first keysym, so that keysym is compared instead.
    fn grab(&self, hotkey: HotKey, chord: Chord) -> Result<(HotKey, u64), GlobalError> {
        let keysym = x11_keysym(hotkey.key).ok_or(GlobalError::Unbindable(chord))?;
        let (keycode, keysyms) = self.first_key(keysym).ok_or(GlobalError::Unbindable(chord))?;
        let position = keysyms.iter().position(|&k| k == keysym).ok_or(GlobalError::Unbindable(chord))?;
        let group = position / 2;
        let level = match position {
            0 => 1,
            1 => 2,
            // The second pair is group 2 of a layout with two groups (US after Russian), or, in a
            // mapping set through the core protocol, the levels Mode_switch selects, as AltGr
            // does. Only a Latin letter counts there, on a key that types no key a chord names at
            // levels 1 and 2 (a Cyrillic letter): the grab would otherwise take that key's chord
            // (with US and French, A is on the US Q key).
            2 | 3 if chord.key.is_letter() && !keysyms.iter().take(2).any(|&k| names_a_key(k)) => 1,
            _ => return Err(GlobalError::Unbindable(chord)),
        };
        let grabbed = if level == 1 || chord.key.is_letter() || chord.key.is_digit() {
            hotkey
        } else if chord.key.is_symbol() && !hotkey.mods.contains(Modifiers::SHIFT) {
            HotKey::new(Some(hotkey.mods | Modifiers::SHIFT), hotkey.key)
        } else {
            return Err(GlobalError::Unbindable(chord));
        };
        let selected = usize::from(grabbed.mods.contains(Modifiers::SHIFT));
        let at_level = |group: usize| {
            let k = keysyms.get(group * 2 + selected).copied().unwrap_or(0);
            // Core mappings use NoSymbol (0) for an implicit shifted symbol. Resolve it in
            // both groups so a symbol is compared with what the registered grab selects.
            if selected == 1 && k == 0 { latin_uppercase(keysyms.get(group * 2).copied().unwrap_or(0)) } else { k }
        };
        if keysyms.chunks(2).take(2).enumerate().any(|(other, pair)| {
            let shifted = at_level(other);
            // A shifted symbol (`:` or `<`) names no key. The keymap writes the press as Shift plus
            // the base key, so the other group's base keysym (`;`, `,`) is the key it types.
            let k = if names_a_key(shifted) { shifted } else { pair.first().copied().unwrap_or(0) };
            other != group
                && names_a_key(k)
                && if chord.key.is_letter() {
                    latin_uppercase(k) != latin_uppercase(keysym)
                } else if chord.key.is_digit() {
                    !pair.contains(&keysym)
                } else if k == shifted {
                    at_level(group) != k
                } else {
                    keysym != k
                }
        }) {
            return Err(GlobalError::Unbindable(chord));
        }
        Ok((grabbed, (keycode << 32) | u64::from(grabbed.mods.bits())))
    }

    /// The hotkey that makes global-hotkey release the grab of `hotkey` recorded as `slot`. Its
    /// `unregister` looks the key code up again in the current mapping, so when a layout change
    /// moved `hotkey`'s key it is the hotkey with the same modifiers on a key whose keysym now
    /// leads to the grabbed key code. `None` when no key global-hotkey knows leads there.
    fn release(&self, hotkey: HotKey, slot: u64) -> Option<HotKey> {
        let keycode = slot >> 32;
        let leads_there = |key: Code| x11_keysym(key).and_then(|keysym| self.first_key(keysym)).is_some_and(|(at, _)| at == keycode);
        if leads_there(hotkey.key) {
            return Some(hotkey);
        }
        Key::ALL
            .iter()
            .filter_map(|&key| code(key).and_then(backend_code))
            .find(|&key| leads_there(key))
            .map(|key| HotKey::new(Some(hotkey.mods), key))
    }

    /// The slot global-hotkey registers or releases for `hotkey` as it is: the first key code whose
    /// keysyms hold its key's keysym, and its modifiers.
    fn lands(&self, hotkey: HotKey) -> Option<u64> {
        let (keycode, _) = self.first_key(x11_keysym(hotkey.key)?)?;
        Some((keycode << 32) | u64::from(hotkey.mods.bits()))
    }

    /// The first key code whose keysyms hold `keysym`, as global-hotkey looks it up, and its keysyms.
    fn first_key(&self, keysym: u32) -> Option<(u64, &[u32])> {
        let (index, keysyms) = self.keysyms.chunks(self.per_keycode.max(1)).enumerate().find(|(_, k)| k.contains(&keysym))?;
        Some((u64::from(self.min_keycode) + index as u64, keysyms))
    }
}

/// On Windows, the resolved key and modifiers identify the slot, and the native registration
/// gets a separate ID. On other non-X11 platforms the hotkey ID identifies the slot.
#[cfg(not(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
#[derive(PartialEq)]
struct KeyMap(#[cfg(windows)] craft_win32::keyboard::Layouts);

#[cfg(not(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
impl KeyMap {
    fn read(_session: &Session) -> Result<KeyMap, GlobalError> {
        Ok(KeyMap(
            #[cfg(windows)]
            craft_win32::keyboard::Layouts::read().map_err(|error| GlobalError::Os(error.to_string()))?,
        ))
    }

    fn grab(&self, hotkey: HotKey, _chord: Chord) -> Result<(HotKey, u64), GlobalError> {
        #[cfg(windows)]
        let hotkey = match punctuation_symbol(_chord.key) {
            Some(symbol) => windows_punctuation(_chord, hotkey, self.0.character(symbol))?,
            _ => hotkey,
        };
        Ok((hotkey, u64::from(hotkey.id())))
    }

    fn release(&self, hotkey: HotKey, _slot: u64) -> Option<HotKey> {
        Some(hotkey)
    }

    fn lands(&self, hotkey: HotKey) -> Option<u64> {
        Some(u64::from(HotKey::new(Some(hotkey.mods), hotkey.key).id()))
    }
}

/// The character of a punctuation key. IntlBackslash is named by its physical position.
fn punctuation_symbol(key: Key) -> Option<u16> {
    match key.name().as_bytes() {
        [symbol] if symbol.is_ascii_punctuation() => Some(u16::from(*symbol)),
        _ => None,
    }
}

/// A system-wide virtual key cannot follow each foreground app's layout. Register a symbol
/// only if all the layouts use the same key and modifiers for it.
#[cfg(any(test, windows))]
fn windows_punctuation(chord: Chord, hotkey: HotKey, mut mappings: impl Iterator<Item = Option<(u8, u8)>>) -> Result<HotKey, GlobalError> {
    let Some((virtual_key, shift)) = mappings.next().flatten() else { return Err(GlobalError::Unbindable(chord)) };
    if shift > 1 || (shift == 1 && hotkey.mods.contains(Modifiers::SHIFT)) || mappings.any(|mapping| mapping != Some((virtual_key, shift))) {
        return Err(GlobalError::Unbindable(chord));
    }
    let key = windows_hotkey_code(virtual_key).ok_or(GlobalError::Unbindable(chord))?;
    let mods = if shift == 1 { hotkey.mods | Modifiers::SHIFT } else { hotkey.mods };
    Ok(HotKey::new(Some(mods), key))
}

/// The virtual-key codes global-hotkey registers for its letter, digit and OEM codes on Windows.
#[cfg(any(test, windows))]
fn windows_hotkey_code(key: u8) -> Option<Code> {
    Some(match key {
        b'0'..=b'9' | b'A'..=b'Z' => code(Key::from_char(char::from(key))?)?,
        0xba => Code::Semicolon,
        0xbb => Code::Equal,
        0xbc => Code::Comma,
        0xbd => Code::Minus,
        0xbe => Code::Period,
        0xbf => Code::Slash,
        0xc0 => Code::Backquote,
        0xdb => Code::BracketLeft,
        0xdc => Code::Backslash,
        0xdd => Code::BracketRight,
        0xde => Code::Quote,
        0xe2 => Code::IntlBackslash,
        _ => return None,
    })
}

/// The keysym global-hotkey 0.9.0 looks up for each code [`code`] and [`backend_code`] return
/// (its `keycode_to_x11_keysym`), from X11's `keysymdef.h`.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn x11_keysym(code: Code) -> Option<u32> {
    const LETTERS: [Code; 26] = [
        Code::KeyA,
        Code::KeyB,
        Code::KeyC,
        Code::KeyD,
        Code::KeyE,
        Code::KeyF,
        Code::KeyG,
        Code::KeyH,
        Code::KeyI,
        Code::KeyJ,
        Code::KeyK,
        Code::KeyL,
        Code::KeyM,
        Code::KeyN,
        Code::KeyO,
        Code::KeyP,
        Code::KeyQ,
        Code::KeyR,
        Code::KeyS,
        Code::KeyT,
        Code::KeyU,
        Code::KeyV,
        Code::KeyW,
        Code::KeyX,
        Code::KeyY,
        Code::KeyZ,
    ];
    const DIGITS: [Code; 10] =
        [Code::Digit0, Code::Digit1, Code::Digit2, Code::Digit3, Code::Digit4, Code::Digit5, Code::Digit6, Code::Digit7, Code::Digit8, Code::Digit9];
    const FUNCTION: [Code; 35] = [
        Code::F1,
        Code::F2,
        Code::F3,
        Code::F4,
        Code::F5,
        Code::F6,
        Code::F7,
        Code::F8,
        Code::F9,
        Code::F10,
        Code::F11,
        Code::F12,
        Code::F13,
        Code::F14,
        Code::F15,
        Code::F16,
        Code::F17,
        Code::F18,
        Code::F19,
        Code::F20,
        Code::F21,
        Code::F22,
        Code::F23,
        Code::F24,
        Code::F25,
        Code::F26,
        Code::F27,
        Code::F28,
        Code::F29,
        Code::F30,
        Code::F31,
        Code::F32,
        Code::F33,
        Code::F34,
        Code::F35,
    ];
    let at = |list: &[Code], first: u32| list.iter().position(|&c| c == code).map(|i| first + i as u32);
    // `A` (0x41) to `Z`, `0` (0x30) to `9`, `F1` (0xffbe) to `F35`.
    if let Some(keysym) = at(&LETTERS, 0x41).or_else(|| at(&DIGITS, 0x30)).or_else(|| at(&FUNCTION, 0xffbe)) {
        return Some(keysym);
    }
    Some(match code {
        Code::Escape => 0xff1b,
        Code::Tab => 0xff09,
        Code::ContextMenu => 0xff67,
        Code::Backspace => 0xff08,
        Code::Enter => 0xff0d,
        Code::Space => 0x20,
        Code::Insert => 0xff63,
        Code::Delete => 0xffff,
        Code::Home => 0xff50,
        Code::End => 0xff57,
        Code::PageUp => 0xff55,
        Code::PageDown => 0xff56,
        Code::ArrowUp => 0xff52,
        Code::ArrowDown => 0xff54,
        Code::ArrowLeft => 0xff51,
        Code::ArrowRight => 0xff53,
        Code::Minus => 0x2d,
        Code::Equal => 0x3d,
        Code::BracketLeft => 0x5b,
        Code::BracketRight => 0x5d,
        Code::Backslash => 0x5c,
        Code::Semicolon => 0x3b,
        Code::Backquote => 0x60,
        Code::Comma => 0x2c,
        Code::Period => 0x2e,
        Code::Slash => 0x2f,
        _ => return None,
    })
}

/// Whether `keysym` is the keysym of a key a chord can name, or a lowercase Latin letter.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn names_a_key(keysym: u32) -> bool {
    (0x61..=0x7a).contains(&keysym)
        || Key::ALL.iter().filter_map(|&key| code(key).and_then(backend_code)).any(|code| x11_keysym(code) == Some(keysym))
}

#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn latin_uppercase(keysym: u32) -> u32 {
    if (0x61..=0x7a).contains(&keysym) { keysym - 0x20 } else { keysym }
}

/// Whether hotkeys are registered in batches: global-hotkey's X11 key-grab thread handles one
/// request every 50 ms, while `RegisterHotKey` and the Carbon calls return at once.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
const BATCH: bool = true;
#[cfg(not(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
const BATCH: bool = false;

// RegisterHotKey reserves 0xC000 and above for shared DLLs.
const WINDOWS_ID_LIMIT: u32 = 0xC000;

/// A binding [`GlobalHotkeys::replace`] can register: its command and chord, the hotkey to
/// register and its slot ([`KeyMap::grab`]).
type Wanted = (CommandRef, Chord, HotKey, u64);

/// A registered hotkey and its slot ([`KeyMap::grab`]).
type Grab = (HotKey, u64);

/// Checks again after releases, which can rename a surviving entry or leave a stuck grab.
fn registration_available(entries: &[Entry], stuck: &[Grab], grab: Grab, chord: Chord, platform: Platform) -> Result<(), GlobalError> {
    if entries.iter().any(|entry| {
        !entry.retired
            && (entry.slot == grab.1
                || (platform != Platform::Windows && entry.hotkey.id() == grab.0.id())
                || (platform == Platform::Windows && entry.chord.effective(platform) == chord.effective(platform)))
    }) {
        return Err(GlobalError::Duplicate(chord));
    }
    if has_stuck_grab(stuck, grab, platform) {
        return Err(GlobalError::Taken(chord));
    }
    Ok(())
}

fn has_stuck_grab(stuck: &[Grab], grab: Grab, platform: Platform) -> bool {
    if platform == Platform::Windows {
        stuck.iter().any(|(_, slot)| *slot == grab.1)
    } else {
        stuck.iter().any(|(hotkey, _)| hotkey.id() == grab.0.id())
    }
}

fn needs_registration_mapping(platform: Platform, chord: Chord) -> bool {
    platform != Platform::Windows || punctuation_symbol(chord.key).is_some()
}

fn registration_mapping(
    platform: Platform,
    chords: impl IntoIterator<Item = Chord>,
    read: impl FnOnce() -> Result<KeyMap, GlobalError>,
) -> Result<Option<KeyMap>, GlobalError> {
    (platform != Platform::Windows || chords.into_iter().any(|chord| needs_registration_mapping(platform, chord) && hotkey(chord, platform).is_ok()))
        .then(read)
        .transpose()
}

fn mapping_ref(keys: &Result<Option<KeyMap>, GlobalError>) -> Result<Option<&KeyMap>, GlobalError> {
    keys.as_ref().map(Option::as_ref).map_err(Clone::clone)
}

fn registration_grab(platform: Platform, keys: Result<Option<&KeyMap>, GlobalError>, hotkey: HotKey, chord: Chord) -> Result<Grab, GlobalError> {
    if !needs_registration_mapping(platform, chord) {
        return Ok((hotkey, u64::from(hotkey.id())));
    }
    keys?.ok_or(GlobalError::Unbindable(chord))?.grab(hotkey, chord)
}

fn confirm_registration(platform: Platform, keys: Result<Option<&KeyMap>, GlobalError>, grab: Grab, chord: Chord) -> Result<(), GlobalError> {
    if !needs_registration_mapping(platform, chord) {
        return Ok(());
    }
    let mapped = keys?.and_then(|keys| hotkey(chord, platform).and_then(|hotkey| keys.grab(hotkey, chord)).ok());
    if mapped.is_some_and(|(hotkey, slot)| slot == grab.1 && hotkey.key == grab.0.key && hotkey.mods == grab.0.mods) {
        Ok(())
    } else {
        Err(GlobalError::Os(format!("the keyboard mapping changed while registering {chord}")))
    }
}

fn registration_grabs(keys: Option<&KeyMap>, grab: Grab) -> Vec<Grab> {
    let mut grabs = vec![grab];
    if let Some(slot) = keys.and_then(|keys| keys.lands(grab.0))
        && slot != grab.1
    {
        grabs.push((grab.0, slot));
    }
    grabs
}

fn registration_releases(keys: Option<&KeyMap>, grab: Grab, held: &[u64]) -> Vec<Grab> {
    registration_grabs(keys, grab).into_iter().filter(|(_, slot)| !held.contains(slot)).collect()
}

fn batch_releases(keys: Option<&KeyMap>, grabs: impl IntoIterator<Item = Grab>, held: &[u64]) -> Vec<Grab> {
    let mut releases: Vec<Grab> = grabs.into_iter().flat_map(|grab| registration_releases(keys, grab, held)).collect();
    releases.sort_by_key(|&(_, slot)| slot);
    releases.dedup_by_key(|&mut (_, slot)| slot);
    releases
}

fn release_result(grab: Grab, stuck: &[Grab], chord: Chord) -> Result<(), GlobalError> {
    if stuck.contains(&grab) { Err(GlobalError::Os(format!("the keyboard mapping cannot release the grab for {chord}"))) } else { Ok(()) }
}

enum ReleaseMode {
    /// Send retries and current removals together when the caller discards the result.
    Batch,
    /// Send retries separately so the backend can report the requested release's result.
    ReportRequested,
}

fn unregister_mapped(
    hotkeys: &[HotKey],
    retry_count: usize,
    mode: ReleaseMode,
    mut unregister: impl FnMut(&[HotKey]) -> Result<(), global_hotkey::Error>,
) -> Result<(), global_hotkey::Error> {
    match mode {
        ReleaseMode::Batch => unregister(hotkeys),
        ReleaseMode::ReportRequested => {
            let (retries, requested) = hotkeys.split_at(retry_count);
            let _ = unregister(retries);
            unregister(requested)
        }
    }
}

/// Release registered Windows IDs, retaining failures and returning errors for the requested IDs.
fn release_windows(
    stuck: &mut Vec<Grab>,
    grabs: impl IntoIterator<Item = Grab>,
    mut unregister: impl FnMut(HotKey) -> Result<(), global_hotkey::Error>,
) -> Result<(), global_hotkey::Error> {
    stuck.retain(|(hotkey, _)| unregister(*hotkey).is_err());
    let mut result = Ok(());
    for grab in grabs {
        if let Err(error) = unregister(grab.0) {
            stuck.push(grab);
            result = Err(error);
        }
    }
    result
}

/// Returns the bindings to apply and any refusals. When applying independent Windows bindings
/// after a failed mapping read, keep existing entries for the effective chords that failed that read.
fn resolve(
    bindings: Vec<(CommandRef, Chord)>,
    keys: &Result<Option<KeyMap>, GlobalError>,
    platform: Platform,
    entries: &[Entry],
) -> Result<(Vec<Wanted>, Vec<Refused>), Vec<Refused>> {
    if let Err(error) = keys
        && platform != Platform::Windows
        && !bindings.is_empty()
    {
        return Err(bindings.into_iter().map(|(command, chord)| Refused { command, chord, error: error.clone() }).collect());
    }
    let mut wanted = Vec::new();
    let mut refused = Vec::new();
    for (command, chord) in bindings {
        match hotkey(chord, platform).and_then(|hotkey| registration_grab(platform, mapping_ref(keys), hotkey, chord)) {
            Ok((hotkey, slot)) => wanted.push((command, chord, hotkey, slot)),
            Err(error) => refused.push(Refused { command, chord, error }),
        }
    }
    if let Err(error) = keys
        && platform == Platform::Windows
        && !refused.is_empty()
    {
        if wanted.is_empty() {
            return Err(refused);
        }
        wanted.extend(
            entries
                .iter()
                .filter(|entry| {
                    let chord = entry.chord.effective(platform);
                    refused.iter().any(|item| &item.error == error && item.chord.effective(platform) == chord)
                })
                .map(|entry| (entry.command.clone(), entry.chord, entry.hotkey, entry.slot)),
        );
    }
    Ok((wanted, refused))
}

/// The hotkeys [`GlobalHotkeys::release`] sends to release `grabs` and the grabs in `stuck`, the
/// grabs they release, and the grabs that stay stuck. A stuck grab on a slot in `held` (the slots
/// entries hold) is dropped ([`still_held`]). Without a mapping `keys`, nothing is sent.
fn to_release(keys: Option<&KeyMap>, stuck: Vec<Grab>, grabs: impl IntoIterator<Item = Grab>, held: &[u64]) -> (Vec<HotKey>, Vec<Grab>, Vec<Grab>) {
    let Some(keys) = keys else {
        let mut stuck = stuck;
        stuck.extend(grabs);
        return (Vec::new(), Vec::new(), stuck);
    };
    let mut hotkeys = Vec::new();
    let mut sent = Vec::new();
    let mut left = Vec::new();
    for (hotkey, slot) in still_held(stuck, held).into_iter().chain(grabs) {
        match keys.release(hotkey, slot) {
            Some(release) => {
                hotkeys.push(release);
                sent.push((hotkey, slot));
            }
            None => left.push((hotkey, slot)),
        }
    }
    (hotkeys, sent, left)
}

/// The grabs of `stuck` that may still be held: those whose slot is not in `held`, the slots
/// entries hold.
fn still_held(mut stuck: Vec<(HotKey, u64)>, held: &[u64]) -> Vec<(HotKey, u64)> {
    stuck.retain(|(_, slot)| !held.contains(slot));
    stuck
}

/// The grabs of `sent`, released through hotkeys looked up in `before`, that may still be held:
/// all of them when the mapping read afterwards (`after`, `None` when it could not be read)
/// differs, since global-hotkey may have looked the key codes up in another mapping.
fn unconfirmed(sent: Vec<(HotKey, u64)>, before: &KeyMap, after: Option<&KeyMap>) -> Vec<(HotKey, u64)> {
    if after == Some(before) { Vec::new() } else { sent }
}

/// The positions in `entries` of those whose slot one of the hotkeys in `released` leads to in
/// the mapping `now`, other than those whose slot is in `leaving`.
fn hit(entries: &[Entry], released: &[HotKey], leaving: &[u64], now: &KeyMap) -> Vec<usize> {
    let slots: Vec<u64> = released.iter().filter_map(|&hotkey| now.lands(hotkey)).collect();
    (0..entries.len()).filter(|&i| slots.contains(&entries[i].slot) && !leaving.contains(&entries[i].slot)).collect()
}

/// Marks the entries whose slot is in `leaving` as retired, so [`event_entry`] gives no event to
/// them.
fn retire(entries: &mut [Entry], leaving: &[u64]) {
    for entry in entries.iter_mut().filter(|e| leaving.contains(&e.slot)) {
        entry.retired = true;
    }
}

/// For each binding in `wanted` that has no kept entry in `slots`, a new entry, or
/// [`GlobalError::Duplicate`] when a kept entry or an earlier binding grabs the same key or
/// registers the same hotkey ID on backends with chord-derived event IDs. Also returns each slot.
fn new_entries(slots: &[Option<Entry>], wanted: &[Wanted], platform: Platform) -> (Vec<Result<Entry, GlobalError>>, Vec<u64>) {
    let mut taken: Vec<u64> = slots.iter().flatten().map(|e| e.slot).collect();
    let mut hotkey_ids: Vec<u32> = slots.iter().flatten().map(|e| e.hotkey.id()).collect();
    let mut new = Vec::new();
    let mut new_ids = Vec::new();
    for (kept, (command, chord, hotkey, slot)) in slots.iter().zip(wanted) {
        if kept.is_some() {
            continue;
        }
        let result = if taken.contains(slot) || (platform != Platform::Windows && hotkey_ids.contains(&hotkey.id())) {
            Err(GlobalError::Duplicate(*chord))
        } else {
            taken.push(*slot);
            hotkey_ids.push(hotkey.id());
            Ok(Entry { hotkey: *hotkey, chord: *chord, command: command.clone(), down: false, release_polls: 0, slot: *slot, retired: false })
        };
        new.push(result);
        new_ids.push(*slot);
    }
    (new, new_ids)
}

/// The refusal of the first binding in `new` with slot `id`, when none with that slot registered.
fn first_refusal(new: &[Result<Entry, GlobalError>], ids: &[u64], id: u64) -> Option<GlobalError> {
    let mut same = new.iter().zip(ids).filter(|(_, i)| **i == id).map(|(r, _)| r);
    match same.next()? {
        Ok(_) => None,
        Err(GlobalError::Duplicate(_)) => None,
        Err(error) => (!same.any(|r| r.is_ok())).then(|| error.clone()),
    }
}

impl GlobalError {
    /// The same refusal for another chord.
    fn for_chord(self, chord: Chord) -> GlobalError {
        match self {
            GlobalError::Unbindable(_) => GlobalError::Unbindable(chord),
            GlobalError::TypingKey(_) => GlobalError::TypingKey(chord),
            GlobalError::AltGr(_) => GlobalError::AltGr(chord),
            GlobalError::Duplicate(_) => GlobalError::Duplicate(chord),
            GlobalError::Taken(_) => GlobalError::Taken(chord),
            GlobalError::NotRegistered(_) => GlobalError::NotRegistered(chord),
            other => other,
        }
    }
}

/// Hands `candidates` to `register` in rounds no larger than the room left, where `register`
/// returns how many of a round it registered, and returns the candidates no round took.
fn in_rounds(candidates: &[usize], mut room: usize, mut register: impl FnMut(&[usize]) -> usize) -> &[usize] {
    let mut at = 0;
    while at < candidates.len() && room > 0 {
        let round = &candidates[at..(at + room).min(candidates.len())];
        room -= register(round).min(round.len());
        at += round.len();
    }
    &candidates[at..]
}

/// For each entry, the index of the binding in `wanted` it already registers (same chord, same
/// command), or `None` when the entry is to go. Each binding keeps at most one entry.
fn kept(entries: &[Entry], wanted: &[Wanted]) -> Vec<Option<usize>> {
    let mut taken = vec![false; wanted.len()];
    entries
        .iter()
        .map(|entry| {
            let slot = wanted
                .iter()
                .zip(&taken)
                .position(|((command, chord, _, id), taken)| !taken && *id == entry.slot && *chord == entry.chord && *command == entry.command)?;
            taken[slot] = true;
            Some(slot)
        })
        .collect()
}

impl Drop for GlobalHotkeys {
    fn drop(&mut self) {
        self.clear();
        self.clear_waker();
        take_queue();
        OPEN.store(false, Ordering::Release);
    }
}

fn os_error(error: global_hotkey::Error, chord: Chord) -> GlobalError {
    match error {
        global_hotkey::Error::AlreadyRegistered(_) => GlobalError::Taken(chord),
        other => GlobalError::Os(other.to_string()),
    }
}

/// Matches a drained queue to live registrations. After an overflow, releases any held
/// chords and resets the callback counts because some of the pairs may have been dropped.
fn drain(entries: &mut [Entry], queue: Queue, out: &mut Vec<GlobalEvent>, platform: Platform) {
    if queue.overflowed {
        for entry in entries.iter_mut() {
            entry.release_polls = 0;
            if let Some(event) = transition(entry, HotKeyState::Released) {
                push_pending(out, event);
            }
        }
    }
    for event in queue.events {
        let Some(entry) = event_entry(entries, event.id) else { continue };
        if platform == Platform::Windows {
            match event.state {
                HotKeyState::Pressed => {
                    entry.release_polls = entry.release_polls.saturating_add(1);
                    // MOD_NOREPEAT means a second press proves there was a key-up, even
                    // when the backend polls all observe the next key-up together.
                    if let Some(release) = transition(entry, HotKeyState::Released) {
                        push_pending(out, release);
                    }
                }
                HotKeyState::Released => {
                    // Callbacks within one registration are indistinguishable. End the
                    // hold when all outstanding polls have reported, in any order.
                    entry.release_polls = entry.release_polls.saturating_sub(1);
                    if entry.release_polls > 0 {
                        continue;
                    }
                }
            }
        }
        if let Some(translated) = transition(entry, event.state) {
            push_pending(out, translated);
        }
    }
}

/// Appends to the events waiting for [`GlobalHotkeys::poll`]. Beyond [`MAX_QUEUED`] it drops the
/// oldest press whose release also waits, together with that release. A press still held and a
/// release of a press the app already has are kept, so every press the app gets has its release.
/// Each chord has at most one of each, so the list holds at most [`MAX_PENDING`] events; past
/// that the oldest press is dropped. A release is never dropped.
fn push_pending(pending: &mut Vec<GlobalEvent>, event: GlobalEvent) {
    if pending.len() >= MAX_QUEUED {
        if let Some((i, j)) = oldest_pair(pending) {
            pending.remove(j);
            pending.remove(i);
        } else if pending.len() >= MAX_PENDING
            && let Some(i) = pending.iter().position(|e| e.state == KeyState::Pressed)
        {
            pending.remove(i);
        }
    }
    pending.push(event);
}

/// The positions of the oldest press and its release in `pending`.
fn oldest_pair(pending: &[GlobalEvent]) -> Option<(usize, usize)> {
    pending.iter().enumerate().filter(|(_, e)| e.state == KeyState::Pressed).find_map(|(i, pressed)| {
        let j = pending[i + 1..].iter().position(|e| e.chord == pressed.chord && e.command == pressed.command)?;
        let release = &pending[i + 1 + j];
        (release.state == KeyState::Released).then_some((i, i + 1 + j))
    })
}

fn event_entry(entries: &mut [Entry], id: u32) -> Option<&mut Entry> {
    entries.iter_mut().find(|entry| !entry.retired && entry.hotkey.id() == id)
}

/// Updates the held state, dropping repeated presses and releases without a press.
fn transition(entry: &mut Entry, state: HotKeyState) -> Option<GlobalEvent> {
    let state = match state {
        HotKeyState::Pressed if !entry.down => KeyState::Pressed,
        HotKeyState::Released if entry.down => KeyState::Released,
        HotKeyState::Pressed | HotKeyState::Released => return None,
    };
    entry.down = state == KeyState::Pressed;
    Some(GlobalEvent { command: entry.command.clone(), chord: entry.chord, state })
}

/// The system hotkey for `chord` on `platform`.
fn hotkey(chord: Chord, platform: Platform) -> Result<HotKey, GlobalError> {
    let code = code(chord.key).and_then(backend_code).ok_or(GlobalError::Unbindable(chord))?;
    let mods = chord.mods.effective(platform);
    if !(mods.cmd || mods.ctrl || mods.alt) && !chord.key.is_function_key() {
        return Err(GlobalError::TypingKey(chord));
    }
    let types = chord.key.is_letter() || chord.key.is_digit() || chord.key.is_symbol() || chord.key == Key::Space;
    if platform == Platform::Windows && (mods.cmd || mods.ctrl) && mods.alt && types {
        return Err(GlobalError::AltGr(chord));
    }
    let mut out = Modifiers::empty();
    if mods.cmd {
        out |= if platform.is_mac() { Modifiers::META } else { Modifiers::CONTROL };
    }
    if mods.ctrl {
        out |= Modifiers::CONTROL;
    }
    if mods.alt {
        out |= Modifiers::ALT;
    }
    if mods.shift {
        out |= Modifiers::SHIFT;
    }
    Ok(HotKey::new(Some(out), code))
}

/// The key code for `key`, named by its position on a US keyboard. Keys typed with Shift (`+`,
/// `:`) have none. On Windows and X11 the system grabs a letter at the key that types it in the
/// current layout; on macOS it grabs the key at the US position.
fn code(key: Key) -> Option<Code> {
    use Key::*;
    Some(match key {
        A => Code::KeyA,
        B => Code::KeyB,
        C => Code::KeyC,
        D => Code::KeyD,
        E => Code::KeyE,
        F => Code::KeyF,
        G => Code::KeyG,
        H => Code::KeyH,
        I => Code::KeyI,
        J => Code::KeyJ,
        K => Code::KeyK,
        L => Code::KeyL,
        M => Code::KeyM,
        N => Code::KeyN,
        O => Code::KeyO,
        P => Code::KeyP,
        Q => Code::KeyQ,
        R => Code::KeyR,
        S => Code::KeyS,
        T => Code::KeyT,
        U => Code::KeyU,
        V => Code::KeyV,
        W => Code::KeyW,
        X => Code::KeyX,
        Y => Code::KeyY,
        Z => Code::KeyZ,
        Num0 => Code::Digit0,
        Num1 => Code::Digit1,
        Num2 => Code::Digit2,
        Num3 => Code::Digit3,
        Num4 => Code::Digit4,
        Num5 => Code::Digit5,
        Num6 => Code::Digit6,
        Num7 => Code::Digit7,
        Num8 => Code::Digit8,
        Num9 => Code::Digit9,
        F1 => Code::F1,
        F2 => Code::F2,
        F3 => Code::F3,
        F4 => Code::F4,
        F5 => Code::F5,
        F6 => Code::F6,
        F7 => Code::F7,
        F8 => Code::F8,
        F9 => Code::F9,
        F10 => Code::F10,
        F11 => Code::F11,
        F12 => Code::F12,
        F13 => Code::F13,
        F14 => Code::F14,
        F15 => Code::F15,
        F16 => Code::F16,
        F17 => Code::F17,
        F18 => Code::F18,
        F19 => Code::F19,
        F20 => Code::F20,
        F21 => Code::F21,
        F22 => Code::F22,
        F23 => Code::F23,
        F24 => Code::F24,
        F25 => Code::F25,
        F26 => Code::F26,
        F27 => Code::F27,
        F28 => Code::F28,
        F29 => Code::F29,
        F30 => Code::F30,
        F31 => Code::F31,
        F32 => Code::F32,
        F33 => Code::F33,
        F34 => Code::F34,
        F35 => Code::F35,
        Escape => Code::Escape,
        Tab => Code::Tab,
        Menu => Code::ContextMenu,
        Backspace => Code::Backspace,
        Enter => Code::Enter,
        Space => Code::Space,
        Insert => Code::Insert,
        Delete => Code::Delete,
        Home => Code::Home,
        End => Code::End,
        PageUp => Code::PageUp,
        PageDown => Code::PageDown,
        Up => Code::ArrowUp,
        Down => Code::ArrowDown,
        Left => Code::ArrowLeft,
        Right => Code::ArrowRight,
        Minus => Code::Minus,
        Equals => Code::Equal,
        OpenBracket => Code::BracketLeft,
        CloseBracket => Code::BracketRight,
        Backslash => Code::Backslash,
        Semicolon => Code::Semicolon,
        Quote => Code::Quote,
        Backtick => Code::Backquote,
        Comma => Code::Comma,
        Period => Code::Period,
        Slash => Code::Slash,
        IntlBackslash => Code::IntlBackslash,
        Plus | Colon | Pipe | Questionmark | Exclamationmark | OpenCurlyBracket | CloseCurlyBracket => return None,
    })
}

#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn check_session() -> Result<Session, GlobalError> {
    if is_wayland(std::env::var_os("WAYLAND_DISPLAY").as_deref(), std::env::var_os("XDG_SESSION_TYPE").as_deref()) {
        return Err(GlobalError::Wayland);
    }
    open_display(None)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn check_session() -> Result<Session, GlobalError> {
    Ok(Session)
}

/// global-hotkey has no backend for other systems (Android, iOS): it accepts every chord there
/// and never reports a key.
#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
)))]
fn check_session() -> Result<Session, GlobalError> {
    Err(GlobalError::Unsupported)
}

/// Checks that global-hotkey's X11 key-grab thread is running. The thread exits when the display
/// lacks the XKEYBOARD extension, and `register` then returns `Ok` for every chord without grabbing
/// it. A running thread refuses a key it has no keysym for (`Fn`), and an exited one leaves the
/// request unanswered, which `register` reports as `Ok`.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn check_worker(manager: &GlobalHotKeyManager) -> Result<(), GlobalError> {
    let probe = HotKey::new(None, Code::Fn);
    match manager.register(probe) {
        Err(_) => Ok(()),
        Ok(()) => {
            let _ = manager.unregister(probe);
            Err(GlobalError::Os("the X11 key-grab thread is not running; the display may lack the XKEYBOARD extension".to_string()))
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
fn check_worker(_manager: &GlobalHotKeyManager) -> Result<(), GlobalError> {
    Ok(())
}

/// Whether the session is Wayland, from `WAYLAND_DISPLAY` and `XDG_SESSION_TYPE`.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn is_wayland(wayland_display: Option<&std::ffi::OsStr>, session_type: Option<&std::ffi::OsStr>) -> bool {
    wayland_display.is_some_and(|d| !d.is_empty()) || session_type.is_some_and(|t| t.eq_ignore_ascii_case("wayland"))
}

/// Opens a connection to the X11 display `name` (`DISPLAY` when `None`). The key-grab thread
/// reports no error of its own when it cannot connect, and every registration would then look
/// successful.
#[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn open_display(name: Option<&str>) -> Result<Session, GlobalError> {
    Session::connect(name).map(|(display, _screen)| display).map_err(|e| GlobalError::NoDisplay(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chord::Mods;

    fn chord(text: &str) -> Chord {
        match Chord::parse(text) {
            Ok(c) => c,
            Err(e) => panic!("{text}: {e}"),
        }
    }

    fn hk(text: &str, platform: Platform) -> HotKey {
        match hotkey(chord(text), platform) {
            Ok(h) => h,
            Err(e) => panic!("{text}: {e}"),
        }
    }

    // The `code` values of the W3C UI Events KeyboardEvent code Values specification
    // (https://www.w3.org/TR/uievents-code/), sections 3.1.1 to 3.1.3, 3.2 and 3.4 to 3.5, for the
    // key at each position on a US keyboard.
    const SPEC: &[(Key, &str)] = &[
        (Key::A, "KeyA"),
        (Key::M, "KeyM"),
        (Key::Z, "KeyZ"),
        (Key::Num0, "Digit0"),
        (Key::Num5, "Digit5"),
        (Key::Num9, "Digit9"),
        (Key::Backtick, "Backquote"),
        (Key::Minus, "Minus"),
        (Key::Equals, "Equal"),
        (Key::OpenBracket, "BracketLeft"),
        (Key::CloseBracket, "BracketRight"),
        (Key::Backslash, "Backslash"),
        (Key::Semicolon, "Semicolon"),
        (Key::Quote, "Quote"),
        (Key::Comma, "Comma"),
        (Key::Period, "Period"),
        (Key::Slash, "Slash"),
        (Key::IntlBackslash, "IntlBackslash"),
        (Key::Backspace, "Backspace"),
        (Key::Enter, "Enter"),
        (Key::Space, "Space"),
        (Key::Tab, "Tab"),
        (Key::Insert, "Insert"),
        (Key::Delete, "Delete"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::Up, "ArrowUp"),
        (Key::Down, "ArrowDown"),
        (Key::Left, "ArrowLeft"),
        (Key::Right, "ArrowRight"),
        (Key::Escape, "Escape"),
        (Key::F1, "F1"),
        (Key::F12, "F12"),
        (Key::F24, "F24"),
    ];

    #[test]
    fn keys_map_to_the_spec_code_for_their_position() {
        for &(key, name) in SPEC {
            assert_eq!(code(key).map(|c| c.to_string()).as_deref(), Some(name), "{key:?}");
        }
    }

    #[test]
    fn every_key_with_a_position_maps_to_a_distinct_code() {
        let mut seen = std::collections::HashMap::new();
        let mut missing = Vec::new();
        for &key in Key::ALL {
            match code(key) {
                Some(c) => {
                    if let Some(other) = seen.insert(c, key) {
                        panic!("{key:?} and {other:?} both map to {c}");
                    }
                }
                None => missing.push(key),
            }
        }
        assert_eq!(
            missing,
            [Key::Plus, Key::Colon, Key::Pipe, Key::Questionmark, Key::Exclamationmark, Key::OpenCurlyBracket, Key::CloseCurlyBracket]
        );
        assert_eq!(seen.len() + missing.len(), Key::ALL.len());
    }

    #[test]
    fn modifiers_follow_the_platform() {
        assert_eq!(hk("Cmd+Shift+K", Platform::Mac).mods, Modifiers::META | Modifiers::SHIFT);
        assert_eq!(hk("Cmd+Shift+K", Platform::Windows).mods, Modifiers::CONTROL | Modifiers::SHIFT);
        assert_eq!(hk("Cmd+Shift+K", Platform::Linux).mods, Modifiers::CONTROL | Modifiers::SHIFT);
        assert_eq!(hk("Ctrl+K", Platform::Mac).mods, Modifiers::CONTROL);
        assert_eq!(hk("Cmd+Ctrl+Alt+K", Platform::Mac).mods, Modifiers::META | Modifiers::CONTROL | Modifiers::ALT);
        // Off macOS Ctrl folds into Cmd, so both chords are one hotkey.
        assert_eq!(hk("Ctrl+K", Platform::Windows), hk("Cmd+K", Platform::Windows));
        assert_ne!(hk("Ctrl+K", Platform::Mac), hk("Cmd+K", Platform::Mac));
        assert_eq!(hk("Alt+F4", Platform::Linux).key, Code::F4);
    }

    #[test]
    fn typing_keys_need_a_command_modifier() {
        for text in ["A", "Shift+A", "Space", "Shift+Up", "Enter", "5", "Escape"] {
            assert_eq!(hotkey(chord(text), Platform::Windows), Err(GlobalError::TypingKey(chord(text))), "{text}");
        }
        for text in ["F9", "Shift+F13", "F35", "Alt+A", "Ctrl+Space", "Cmd+5"] {
            assert!(hotkey(chord(text), Platform::Mac).is_ok(), "{text}");
        }
        let plus = Chord { mods: Mods::CMD, key: Key::Plus };
        assert_eq!(hotkey(plus, Platform::Linux), Err(GlobalError::Unbindable(plus)));
    }

    #[test]
    fn windows_refuses_ctrl_alt_on_keys_altgr_types_with() {
        for text in ["Ctrl+Alt+E", "Cmd+Alt+Q", "Ctrl+Alt+Shift+7", "Ctrl+Alt+[", "Ctrl+Alt+-", "Ctrl+Alt+Space"] {
            assert_eq!(hotkey(chord(text), Platform::Windows), Err(GlobalError::AltGr(chord(text))), "{text}");
        }
        // Keys that type nothing, and the same chords where AltGr is not Ctrl+Alt.
        for text in ["Ctrl+Alt+F9", "Ctrl+Alt+Home", "Ctrl+Alt+Enter", "Ctrl+Shift+E", "Alt+E"] {
            assert!(hotkey(chord(text), Platform::Windows).is_ok(), "{text}");
        }
        for platform in [Platform::Mac, Platform::Linux] {
            assert!(hotkey(chord("Ctrl+Alt+E"), platform).is_ok(), "{platform:?}");
        }
    }

    fn entry(text: &str, command: &str) -> Entry {
        let hotkey = hk(text, Platform::Windows);
        Entry { hotkey, chord: chord(text), command: command.into(), down: false, release_polls: 0, slot: u64::from(hotkey.id()), retired: false }
    }

    fn event(entry: &Entry, state: HotKeyState) -> GlobalHotKeyEvent {
        GlobalHotKeyEvent { id: entry.hotkey.id(), state }
    }

    #[test]
    fn aborted_batch_events_do_not_reach_a_successful_retry() {
        let retried = entry("Ctrl+F9", "record.toggle");
        let kept = entry("Ctrl+Shift+M", "mic.mute");
        let mut queue = Queue::default();
        push_bounded(&mut queue, event(&retried, HotKeyState::Pressed));
        push_bounded(&mut queue, event(&retried, HotKeyState::Released));
        push_bounded(&mut queue, event(&kept, HotKeyState::Pressed));

        queue.discard_rolled_back(&[retried.hotkey, kept.hotkey], std::slice::from_ref(&kept));
        push_bounded(&mut queue, event(&retried, HotKeyState::Pressed));
        let mut entries = [retried, kept];
        let mut delivered = Vec::new();
        drain(&mut entries, queue, &mut delivered, Platform::Linux);
        let commands = delivered.iter().map(|e| (e.command.key(), e.state)).collect::<Vec<_>>();
        assert_eq!(commands, [("mic.mute".to_owned(), KeyState::Pressed), ("record.toggle".to_owned(), KeyState::Pressed)]);
    }

    #[test]
    fn rejected_registration_events_do_not_reach_a_later_binding() {
        let rejected = entry("Ctrl+F9", "record.toggle");
        let kept = entry("Ctrl+Shift+M", "mic.mute");
        let mut queue = Queue::default();
        for event in [event(&rejected, HotKeyState::Pressed), event(&kept, HotKeyState::Pressed), event(&rejected, HotKeyState::Released)] {
            push_bounded(&mut queue, event);
        }
        queue.discard_rejected(rejected.hotkey.id(), std::slice::from_ref(&kept));
        assert_eq!(queue.events.len(), 2);
        assert_eq!(queue.events[0].id, kept.hotkey.id());
        let mut entries = [rejected, kept];
        let mut pending = Vec::new();
        drain(&mut entries, queue, &mut pending, Platform::Linux);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].command.key(), "mic.mute");
        assert!(!entries[0].down);
    }

    #[test]
    fn rejected_registration_events_stay_when_a_current_entry_holds_the_id() {
        let mut entries = [entry("Ctrl+F9", "record.toggle")];
        let mut queue = Queue::default();
        push_bounded(&mut queue, event(&entries[0], HotKeyState::Pressed));
        queue.overflowed = true;
        queue.discard_rejected(entries[0].hotkey.id(), &entries);
        assert_eq!(queue.events.len(), 1);
        assert!(queue.overflowed);
        entries[0].retired = true;
        queue.discard_rejected(entries[0].hotkey.id(), &entries);
        assert!(queue.events.is_empty());
        assert!(queue.overflowed);
        queue.discard_rejected(entries[0].hotkey.id(), &[]);
        assert!(queue.events.is_empty());
    }

    #[test]
    fn a_hold_gives_one_press_and_one_release() {
        let mut entries = vec![entry("Ctrl+F9", "record.toggle"), entry("Ctrl+Shift+M", "mic.mute")];
        let record = event(&entries[0], HotKeyState::Pressed);
        let record_up = event(&entries[0], HotKeyState::Released);
        let mute = event(&entries[1], HotKeyState::Pressed);
        let states: Vec<_> = [record_up, record, record, mute, record_up, record_up]
            .into_iter()
            .filter_map(|e| event_entry(&mut entries, e.id).and_then(|entry| transition(entry, e.state)))
            .map(|e| (e.command.key(), e.state))
            .collect();
        assert_eq!(
            states,
            [
                ("record.toggle".to_string(), KeyState::Pressed),
                ("mic.mute".to_string(), KeyState::Pressed),
                ("record.toggle".to_string(), KeyState::Released),
            ]
        );
    }

    #[test]
    fn replace_keeps_bindings_that_do_not_change() {
        let entries = vec![entry("Ctrl+F9", "record.toggle"), entry("Ctrl+F10", "mic.mute"), entry("Ctrl+F11", "scene.next")];
        let want = |text: &str, command: &str| {
            let hotkey = hk(text, Platform::Windows);
            (CommandRef::from(command), chord(text), hotkey, u64::from(hotkey.id()))
        };
        let wanted = vec![
            want("Ctrl+F11", "scene.next"),
            // Same chord, another command: registered again.
            want("Ctrl+F10", "scene.prev"),
            want("Ctrl+F9", "record.toggle"),
            // A second copy is not kept, so registering it reports the duplicate.
            want("Ctrl+F9", "record.toggle"),
        ];
        assert_eq!(kept(&entries, &wanted), [Some(2), None, Some(0)]);
        assert_eq!(kept(&entries, &[]), [None, None, None]);
    }

    #[test]
    fn a_refused_chord_leaves_its_room_to_the_next() {
        let candidates: Vec<usize> = (0..10).collect();
        // Room for 4: the first round refuses 1 and 3, so a second round takes 4 and 5.
        let mut rounds = Vec::new();
        let left = in_rounds(&candidates, 4, |round| {
            rounds.push(round.to_vec());
            round.iter().filter(|&&i| i != 1 && i != 3).count()
        });
        assert_eq!(rounds, [vec![0, 1, 2, 3], vec![4, 5]]);
        assert_eq!(left, [6, 7, 8, 9]);
        // No room: nothing is registered.
        assert_eq!(in_rounds(&candidates, 0, |_| panic!("registered with no room")), &candidates[..]);
        // Every chord refused: each is tried once.
        let mut tried = 0;
        let left = in_rounds(&candidates, 4, |round| {
            tried += round.len();
            0
        });
        assert!(left.is_empty());
        assert_eq!(tried, 10);
    }

    #[test]
    fn a_second_copy_of_a_refused_chord_gets_its_refusal() {
        let f9 = entry("Ctrl+F9", "record.toggle");
        let id = f9.slot;
        let taken = vec![Err(GlobalError::Taken(chord("Ctrl+F9"))), Err(GlobalError::Duplicate(chord("Ctrl+F9")))];
        assert_eq!(first_refusal(&taken, &[id, id], id), Some(GlobalError::Taken(chord("Ctrl+F9"))));
        assert_eq!(GlobalError::Taken(chord("Ctrl+F9")).for_chord(chord("Ctrl+F10")), GlobalError::Taken(chord("Ctrl+F10")));
        // When the first copy registered, the second is a duplicate.
        let registered = vec![Ok(f9), Err(GlobalError::Duplicate(chord("Ctrl+F9")))];
        assert_eq!(first_refusal(&registered, &[id, id], id), None);
        assert_eq!(first_refusal(&registered, &[id, id], id + 1), None);
    }

    #[test]
    fn a_new_binding_on_a_kept_or_earlier_key_is_a_duplicate() {
        // Two chords the system grabs on one key: the kept one stays, the new ones are refused
        // before they reach the system.
        let mut six = entry("Ctrl+6", "zoom.fit");
        six.slot = 7;
        let slots = vec![Some(six), None, None, None];
        let want = |command: &str, text: &str, slot| (CommandRef::from(command), chord(text), hk(text, Platform::Windows), slot);
        let wanted =
            vec![want("zoom.fit", "Ctrl+6", 7), want("zoom.out", "Ctrl+-", 7), want("zoom.in", "Ctrl+F7", 8), want("view.reset", "Ctrl+F8", 8)];
        let (new, ids) = new_entries(&slots, &wanted, Platform::Linux);
        assert_eq!(ids, [7, 8, 8]);
        assert!(matches!(&new[0], Err(GlobalError::Duplicate(c)) if *c == chord("Ctrl+-")), "{:?}", new[0].as_ref().err());
        assert!(matches!(&new[1], Ok(e) if e.chord == chord("Ctrl+F7") && e.slot == 8));
        assert!(matches!(&new[2], Err(GlobalError::Duplicate(c)) if *c == chord("Ctrl+F8")));
    }

    #[test]
    fn a_new_binding_with_the_hotkey_id_of_another_is_a_duplicate() {
        // Ctrl+. was grabbed as Ctrl+Shift+. on one key; after a layout change Ctrl+Shift+. is the
        // same hotkey on another key, and events carry only the id.
        let mut dot = entry("Ctrl+Shift+.", "zoom.in");
        dot.chord = chord("Ctrl+.");
        dot.slot = 59;
        let shift_dot = dot.hotkey;
        let slots = vec![Some(dot), None, None, None, None];
        let want = |command: &str, text: &str, slot| (CommandRef::from(command), chord(text), hk(text, Platform::Windows), slot);
        let wanted = vec![
            (CommandRef::from("zoom.in"), chord("Ctrl+."), shift_dot, 59),
            want("view.big", "Ctrl+Shift+.", 60),
            want("zoom.in", "Ctrl+F7", 61),
            want("zoom.out", "Ctrl+F8", 62),
            want("view.reset", "Ctrl+F8", 63),
        ];
        let (new, ids) = new_entries(&slots, &wanted, Platform::Linux);
        assert_eq!(ids, [60, 61, 62, 63]);
        assert!(matches!(&new[0], Err(GlobalError::Duplicate(c)) if *c == chord("Ctrl+Shift+.")), "{:?}", new[0].as_ref().err());
        assert!(matches!(&new[1], Ok(e) if e.slot == 61));
        assert!(matches!(&new[2], Ok(e) if e.slot == 62));
        assert!(matches!(&new[3], Err(GlobalError::Duplicate(c)) if *c == chord("Ctrl+F8")));
    }

    #[test]
    fn without_a_keyboard_mapping_grabs_stay_stuck_and_nothing_is_sent() {
        let f9 = entry("Ctrl+F9", "record.toggle");
        let f10 = entry("Ctrl+F10", "mic.mute");
        let stuck = vec![(f10.hotkey, f10.slot)];
        let (hotkeys, sent, left) = to_release(None, stuck, [(f9.hotkey, f9.slot)], &[]);
        assert!(hotkeys.is_empty());
        assert!(sent.is_empty());
        assert_eq!(left, [(f10.hotkey, f10.slot), (f9.hotkey, f9.slot)]);
    }

    #[test]
    fn windows_registration_reads_layouts_only_for_supported_punctuation() {
        let error = GlobalError::Os("could not read the keyboard layouts".to_string());
        let independent = [chord("Ctrl+F9"), chord("Ctrl+A"), chord("Ctrl+IntlBackslash"), chord("Ctrl+Alt+;")];
        assert!(matches!(registration_mapping(Platform::Windows, [], || panic!("empty replacement")), Ok(None)));
        assert!(matches!(registration_mapping(Platform::Windows, independent, || panic!("no punctuation mapping needed")), Ok(None)));
        let punctuation = chord("Ctrl+;");
        assert!(matches!(
            registration_mapping(Platform::Windows, [independent[0], punctuation], || Err(error.clone())),
            Err(actual) if actual == error
        ));
        assert!(matches!(
            registration_mapping(Platform::Linux, [independent[0]], || Err(error.clone())),
            Err(actual) if actual == error
        ));
    }

    #[test]
    fn windows_initial_grab_checks_layout_errors_only_for_punctuation() {
        let error = GlobalError::Os("could not read the keyboard layouts".to_string());
        let function = chord("Ctrl+F9");
        let hotkey = hk("Ctrl+F9", Platform::Windows);
        let grab = (hotkey, u64::from(hotkey.id()));
        for keys in [Ok(None), Err(error.clone())] {
            assert_eq!(registration_grab(Platform::Windows, keys, hotkey, function), Ok(grab));
        }

        let punctuation = chord("Ctrl+;");
        let hotkey = hk("Ctrl+;", Platform::Windows);
        assert_eq!(registration_grab(Platform::Windows, Err(error.clone()), hotkey, punctuation), Err(error));
        assert_eq!(registration_grab(Platform::Windows, Ok(None), hotkey, punctuation), Err(GlobalError::Unbindable(punctuation)));
    }

    #[test]
    fn windows_confirmation_checks_layout_errors_only_for_punctuation() {
        let error = GlobalError::Os("could not read the keyboard layouts".to_string());
        let mut inbox = Inbox::default();
        let f9 = windows_entry(&mut inbox, "Ctrl+F9", "record.toggle");
        let punctuation = windows_entry(&mut inbox, "Ctrl+;", "mic.mute");
        for keys in [Ok(None), Err(error.clone())] {
            assert_eq!(confirm_registration(Platform::Windows, keys, (f9.hotkey, f9.slot), f9.chord), Ok(()));
        }
        let grab = (punctuation.hotkey, punctuation.slot);
        let punctuation = punctuation.chord;
        assert_eq!(confirm_registration(Platform::Windows, Err(error.clone()), grab, punctuation), Err(error));
        assert!(confirm_registration(Platform::Windows, Ok(None), grab, punctuation).is_err());
    }

    #[test]
    fn windows_replace_applies_independent_bindings_when_a_punctuation_read_fails() {
        let mut inbox = Inbox::default();
        let existing = [
            windows_entry(&mut inbox, "Ctrl+/", "old"),
            windows_entry(&mut inbox, "Ctrl+;", "omit.punctuation"),
            windows_entry(&mut inbox, "Ctrl+F10", "omit.function"),
        ];
        let punctuation = (CommandRef::from("new"), chord("Ctrl+/"));
        let independent = ("record.toggle".into(), chord("Ctrl+F9"));
        let error = GlobalError::Os("could not read the keyboard layouts".to_string());
        let failed = Err(error.clone());
        let Ok((wanted, refused)) = resolve(vec![punctuation.clone(), independent], &failed, Platform::Windows, &existing) else {
            panic!("the function key should still be applied");
        };
        assert_eq!(wanted[0].1, chord("Ctrl+F9"));
        assert_eq!(kept(&existing, &wanted), [Some(1), None, None]);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].command, punctuation.0);
        assert_eq!(refused[0].chord, punctuation.1);
        assert_eq!(refused[0].error, error);

        assert!(matches!(resolve(vec![punctuation], &failed, Platform::Windows, &existing), Err(refused) if refused.len() == 1));
        assert!(
            matches!(resolve(Vec::new(), &Ok(None), Platform::Windows, &existing), Ok((wanted, refused)) if wanted.is_empty() && refused.is_empty())
        );
    }

    #[test]
    fn windows_replace_preserves_a_punctuation_alias_when_the_layout_read_fails() {
        let mut inbox = Inbox::default();
        let existing = [windows_entry(&mut inbox, "Cmd+/", "old"), windows_entry(&mut inbox, "Cmd+Shift+/", "omit")];
        let requested = chord("Ctrl+/");
        let independent = chord("Ctrl+F9");
        let error = GlobalError::Os("could not read the keyboard layouts".to_string());
        let Ok((wanted, refused)) =
            resolve(vec![("new".into(), requested), ("record.toggle".into(), independent)], &Err(error.clone()), Platform::Windows, &existing)
        else {
            panic!("the function key should still be applied");
        };

        assert_eq!(wanted[0].1, independent);
        assert_eq!(kept(&existing, &wanted), [Some(1), None]);
        let old = &existing[0];
        assert_eq!(wanted[1], (old.command.clone(), old.chord, old.hotkey, old.slot));
        assert_eq!(refused, [Refused { command: "new".into(), chord: requested, error }]);
    }

    #[test]
    fn windows_rollback_releases_recorded_ids_after_confirmation_read_fails() {
        let error = GlobalError::Os("could not read the keyboard layouts".to_string());
        let keys = Err(error.clone());
        let requested = chord("Ctrl+;");
        let mapped = hk("Ctrl+Shift+,", Platform::Windows);
        let mut inbox = Inbox::default();
        let grabs = std::array::from_fn::<_, 2, _>(|_| (inbox.register_windows(mapped).unwrap(), u64::from(mapped.id())));
        let mut stuck = Vec::new();
        let mut released = Vec::new();
        for grab in grabs {
            assert_eq!(confirm_registration(Platform::Windows, mapping_ref(&keys), grab, requested), Err(error.clone()));
            let releases = registration_releases(None, grab, &[]);
            release_windows(&mut stuck, releases, |hotkey| {
                released.push(hotkey);
                Ok(())
            })
            .expect("release by registered ID");
        }
        assert_eq!(released, grabs.map(|grab| grab.0));
        assert!(stuck.is_empty());
    }

    #[test]
    fn mapped_release_reports_the_requested_batch_when_a_retry_fails() {
        let earlier = hk("Ctrl+F9", Platform::Linux);
        let requested = hk("Ctrl+F10", Platform::Linux);
        let mut attempted = Vec::new();
        let result = unregister_mapped(&[earlier, requested], 1, ReleaseMode::ReportRequested, |batch| {
            attempted.extend_from_slice(batch);
            if batch.contains(&earlier) { Err(global_hotkey::Error::FailedToUnRegister(earlier)) } else { Ok(()) }
        });
        assert_eq!(attempted, [earlier, requested]);
        result.expect("the requested hotkey was released");

        let result = unregister_mapped(&[earlier, requested], 1, ReleaseMode::ReportRequested, |batch| {
            let failed = if batch.contains(&earlier) { earlier } else { requested };
            Err(global_hotkey::Error::FailedToUnRegister(failed))
        });
        assert!(matches!(result, Err(global_hotkey::Error::FailedToUnRegister(hotkey)) if hotkey == requested));
    }

    #[test]
    fn mapped_bulk_release_sends_retries_and_requested_hotkeys_in_one_batch() {
        let earlier = hk("Ctrl+F9", Platform::Linux);
        let requested = hk("Ctrl+F10", Platform::Linux);
        let mut batches = Vec::new();
        let result = unregister_mapped(&[earlier, requested], 1, ReleaseMode::Batch, |batch| {
            batches.push(batch.to_vec());
            if batch.contains(&earlier) { Err(global_hotkey::Error::FailedToUnRegister(earlier)) } else { Ok(()) }
        });

        assert_eq!(batches, [vec![earlier, requested]]);
        assert!(matches!(result, Err(global_hotkey::Error::FailedToUnRegister(hotkey)) if hotkey == earlier));
    }

    #[test]
    fn windows_release_reports_the_requested_result_when_a_retry_fails() {
        let earlier = hk("Ctrl+F9", Platform::Windows);
        let requested = hk("Ctrl+F10", Platform::Windows);
        let earlier_grab = (earlier, u64::from(earlier.id()));
        let requested_grab = (requested, u64::from(requested.id()));
        let mut stuck = vec![earlier_grab];
        let mut attempted = Vec::new();

        let result = release_windows(&mut stuck, [requested_grab], |hotkey| {
            attempted.push(hotkey);
            if hotkey == earlier { Err(global_hotkey::Error::FailedToUnRegister(hotkey)) } else { Ok(()) }
        });

        assert_eq!(attempted, [earlier, requested]);
        assert_eq!(stuck, [earlier_grab]);
        result.expect("the requested hotkey was released");
    }

    #[test]
    fn windows_release_retries_a_failed_id_and_keeps_only_failed_grabs() {
        let f9 = hk("Ctrl+F9", Platform::Windows);
        let f10 = hk("Ctrl+F10", Platform::Windows);
        let f11 = hk("Ctrl+F11", Platform::Windows);
        let f9_grab = (f9, u64::from(f9.id()));
        let f10_grab = (f10, u64::from(f10.id()));
        let f11_grab = (f11, u64::from(f11.id()));
        let mut stuck = vec![f9_grab];
        let mut released = Vec::new();
        let result = release_windows(&mut stuck, [f10_grab, f11_grab], |hotkey| {
            released.push(hotkey);
            if hotkey == f10 { Err(global_hotkey::Error::FailedToUnRegister(hotkey)) } else { Ok(()) }
        });
        assert!(matches!(result, Err(global_hotkey::Error::FailedToUnRegister(hotkey)) if hotkey == f10));
        assert_eq!(released, [f9, f10, f11]);
        assert_eq!(stuck, [f10_grab]);

        release_windows(&mut stuck, [], |hotkey| {
            released.push(hotkey);
            Ok(())
        })
        .expect("retry the failed ID");
        assert_eq!(released, [f9, f10, f11, f10]);
        assert!(stuck.is_empty());
    }

    fn windows_entry(inbox: &mut Inbox, text: &str, command: &str) -> Entry {
        let mut entry = entry(text, command);
        entry.hotkey = inbox.register_windows(entry.hotkey).expect("allocate native ID");
        entry
    }

    #[test]
    fn windows_press_posted_before_cleanup_cannot_reach_the_replacement() {
        let mut inbox = Inbox::default();
        let removed = windows_entry(&mut inbox, "Ctrl+F9", "record.toggle");
        let grab = (removed.hotkey, removed.slot);
        let mut stuck = Vec::new();
        assert!(release_windows(&mut stuck, [grab], |hotkey| Err(global_hotkey::Error::FailedToUnRegister(hotkey))).is_err());
        inbox.retire_windows(removed.hotkey.id());
        assert_eq!(
            registration_available(&[], &stuck, (hk("Ctrl+F9", Platform::Windows), removed.slot), removed.chord, Platform::Windows),
            Err(GlobalError::Taken(removed.chord))
        );
        release_windows(&mut stuck, [], |hotkey| {
            assert_eq!(hotkey, removed.hotkey);
            Ok(())
        })
        .expect("retry by native ID");
        assert!(stuck.is_empty());

        let replacement = windows_entry(&mut inbox, "Ctrl+F9", "scene.next");
        // Model WM_HOTKEY being dispatched only after the new grab is registered.
        inbox.push(event(&removed, HotKeyState::Pressed), Platform::Windows);
        let mut entries = [replacement];
        let mut out = Vec::new();
        drain(&mut entries, std::mem::take(&mut inbox.queue), &mut out, Platform::Windows);
        assert!(out.is_empty(), "the queued native message must not run the replacement command");

        assert!(inbox.push(event(&entries[0], HotKeyState::Pressed), Platform::Windows));
        drain(&mut entries, inbox.queue, &mut out, Platform::Windows);
        assert_eq!(out.iter().map(|event| event.command.key()).collect::<Vec<_>>(), ["scene.next"]);
        assert!(entries[0].down);
    }

    #[test]
    fn windows_release_order_cannot_end_or_extend_the_replacement_hold() {
        for replacement_first in [true, false] {
            let mut inbox = Inbox::default();
            let abandoned = windows_entry(&mut inbox, "Ctrl+F9", "record.toggle");
            assert!(inbox.push(event(&abandoned, HotKeyState::Pressed), Platform::Windows));
            inbox.retire_windows(abandoned.hotkey.id());

            // Closing and reopening a manager drains the queue and keeps the allocator.
            std::mem::take(&mut inbox.queue);
            let mut entries = [windows_entry(&mut inbox, "Ctrl+F9", "scene.next")];
            let replacement_up = event(&entries[0], HotKeyState::Released);
            let abandoned_up = event(&abandoned, HotKeyState::Released);
            assert!(inbox.push(event(&entries[0], HotKeyState::Pressed), Platform::Windows));
            let mut out = Vec::new();
            drain(&mut entries, std::mem::take(&mut inbox.queue), &mut out, Platform::Windows);
            assert_eq!(out.iter().map(|event| event.state).collect::<Vec<_>>(), [KeyState::Pressed]);

            let releases = if replacement_first { [replacement_up, abandoned_up] } else { [abandoned_up, replacement_up] };
            for (i, release) in releases.into_iter().enumerate() {
                // Test ID matching even if the callback was already queued for delivery.
                push_bounded(&mut inbox.queue, release);
                drain(&mut entries, std::mem::take(&mut inbox.queue), &mut out, Platform::Windows);
                let held = i == 0 && !replacement_first;
                assert_eq!(entries[0].down, held);
                assert_eq!(out.len(), if held { 1 } else { 2 });
            }
            assert_eq!(out[1].state, KeyState::Released);
            assert_eq!(out[1].command.key(), "scene.next");
        }
    }

    #[test]
    fn windows_rejected_press_leaves_room_for_a_live_event() {
        let mut inbox = Inbox::default();
        let mut held = windows_entry(&mut inbox, "Ctrl+F8", "mic.talk");
        held.down = true;
        let first = windows_entry(&mut inbox, "Ctrl+F9", "mic.mute");
        let rejected = windows_entry(&mut inbox, "Ctrl+F10", "scene.previous");
        let filler = windows_entry(&mut inbox, "Ctrl+F11", "record.toggle");
        assert!(inbox.push(event(&first, HotKeyState::Pressed), Platform::Windows));
        assert!(inbox.push(event(&rejected, HotKeyState::Pressed), Platform::Windows));
        for _ in 2..MAX_QUEUED {
            assert!(inbox.push(event(&filler, HotKeyState::Released), Platform::Windows));
        }
        inbox.retire_windows(rejected.hotkey.id());
        assert_eq!(inbox.queue.events.len(), MAX_QUEUED - 1);
        for state in [HotKeyState::Pressed, HotKeyState::Released] {
            assert!(!inbox.push(event(&rejected, state), Platform::Windows));
        }
        let replacement = windows_entry(&mut inbox, "Ctrl+F10", "scene.next");
        assert!(inbox.push(event(&replacement, HotKeyState::Pressed), Platform::Windows));
        assert!(!inbox.queue.overflowed);

        let mut entries = [held, first, replacement];
        let mut out = Vec::new();
        drain(&mut entries, inbox.queue, &mut out, Platform::Windows);
        let commands: Vec<_> = out.iter().map(|e| (e.command.key(), e.state)).collect();
        assert_eq!(commands, [("mic.mute".to_owned(), KeyState::Pressed), ("scene.next".to_owned(), KeyState::Pressed)]);
        assert!(entries.iter().all(|entry| entry.down));
    }

    #[test]
    fn windows_batch_compares_slots_without_confusing_them_with_native_ids() {
        let candidate = entry("F9", "scene.next");
        let mut inbox = Inbox { next_windows_id: candidate.hotkey.id(), ..Inbox::default() };
        let kept = windows_entry(&mut inbox, "Ctrl+F10", "mic.mute");
        let wanted = [
            (kept.command.clone(), kept.chord, hk("Ctrl+F10", Platform::Windows), kept.slot),
            (candidate.command.clone(), candidate.chord, candidate.hotkey, candidate.slot),
        ];
        assert!(
            registration_available(std::slice::from_ref(&kept), &[], (candidate.hotkey, candidate.slot), candidate.chord, Platform::Windows).is_ok()
        );
        let (new, _) = new_entries(&[Some(kept), None], &wanted, Platform::Windows);
        assert!(matches!(&new[..], [Ok(entry)] if entry.chord == candidate.chord));
    }

    #[test]
    fn windows_registration_refuses_to_recycle_exhausted_ids() {
        let mut inbox = Inbox { next_windows_id: WINDOWS_ID_LIMIT - 1, ..Inbox::default() };
        let last = windows_entry(&mut inbox, "Ctrl+F9", "record.toggle");
        assert!(last.hotkey.id() < WINDOWS_ID_LIMIT);
        inbox.retire_windows(last.hotkey.id());
        for _ in 0..2 {
            assert!(matches!(inbox.register_windows(last.hotkey), Err(GlobalError::Os(_))));
        }
        assert!(inbox.windows_ids.is_empty());
    }

    #[test]
    fn a_batch_discards_old_presses_only_for_ids_it_will_register() {
        let first = entry("Ctrl+F9", "scene.next");
        let second = entry("Ctrl+F10", "scene.previous");
        let kept = entry("Ctrl+F11", "mic.mute");
        let mut queue = Queue::default();
        for entry in [&first, &kept, &second] {
            push_bounded(&mut queue, event(entry, HotKeyState::Pressed));
        }

        queue.discard_before_registration(&[first.hotkey, second.hotkey]);
        push_bounded(&mut queue, event(&second, HotKeyState::Pressed));
        let mut delivered = Vec::new();
        drain(&mut [first, second, kept], queue, &mut delivered, Platform::Linux);
        let commands: Vec<_> = delivered.iter().map(|e| e.command.key()).collect();
        assert_eq!(commands, ["mic.mute", "scene.previous"]);
    }

    #[test]
    fn windows_punctuation_uses_the_layouts_virtual_key_and_implicit_shift() {
        let requested = chord("Ctrl+;");
        let original = hk("Ctrl+;", Platform::Windows);
        // The US layout types semicolon directly, and the German layout types it with Shift+Comma.
        let us = Some((0xba, 0));
        let german = Some((0xbc, 1));
        assert_eq!(windows_punctuation(requested, original, [us].into_iter()), Ok(original));
        assert_eq!(windows_punctuation(requested, original, [us, us].into_iter()), Ok(original));
        assert_eq!(
            windows_punctuation(requested, original, [german].into_iter()),
            Ok(HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Comma))
        );
        for (virtual_key, key) in [(b'8', Code::Digit8), (b'M', Code::KeyM)] {
            assert_eq!(
                windows_punctuation(requested, original, [Some((virtual_key, 1))].into_iter()),
                Ok(HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), key))
            );
        }
        assert_eq!(windows_punctuation(requested, original, [us, german].into_iter()), Err(GlobalError::Unbindable(requested)));
        assert_eq!(windows_punctuation(requested, original, [german, Some((0xbc, 0))].into_iter()), Err(GlobalError::Unbindable(requested)));
        assert_eq!(windows_punctuation(requested, original, [None].into_iter()), Err(GlobalError::Unbindable(requested)));
        assert_eq!(windows_punctuation(requested, original, [].into_iter()), Err(GlobalError::Unbindable(requested)));
        assert_eq!(windows_punctuation(requested, original, [us, None].into_iter()), Err(GlobalError::Unbindable(requested)));
        assert_eq!(windows_punctuation(requested, original, [Some((0xff, 0))].into_iter()), Err(GlobalError::Unbindable(requested)));

        let alt_gr = chord("Ctrl+[");
        assert_eq!(windows_punctuation(alt_gr, hk("Ctrl+[", Platform::Windows), [Some((b'8', 6))].into_iter()), Err(GlobalError::Unbindable(alt_gr)));
        let extra_shift = chord("Ctrl+Shift+;");
        let shifted = hk("Ctrl+Shift+;", Platform::Windows);
        assert_eq!(windows_punctuation(extra_shift, shifted, [us].into_iter()), Ok(shifted));
        assert_eq!(
            windows_punctuation(extra_shift, hk("Ctrl+Shift+;", Platform::Windows), [german].into_iter()),
            Err(GlobalError::Unbindable(extra_shift))
        );
    }

    #[test]
    fn windows_rapid_repress_delivers_two_holds_when_release_polling_misses_the_gap() {
        let mut entries = vec![entry("Ctrl+Shift+F9", "mic.talk")];
        let press = event(&entries[0], HotKeyState::Pressed);
        let release = event(&entries[0], HotKeyState::Released);
        let mut out = Vec::new();
        let drain_windows = |entries: &mut [Entry], out: &mut Vec<GlobalEvent>, events| {
            drain(entries, Queue { events, ..Queue::default() }, out, Platform::Windows);
        };
        drain_windows(&mut entries, &mut out, VecDeque::from([press, press]));
        assert_eq!(out.iter().map(|e| e.state).collect::<Vec<_>>(), [KeyState::Pressed, KeyState::Released, KeyState::Pressed]);
        drain_windows(&mut entries, &mut out, VecDeque::from([release]));
        assert!(entries[0].down, "a delayed release must not end the new hold");
        drain_windows(&mut entries, &mut out, VecDeque::from([release]));
        assert_eq!(out.iter().map(|e| e.state).collect::<Vec<_>>(), [KeyState::Pressed, KeyState::Released, KeyState::Pressed, KeyState::Released]);
        assert!(!entries[0].down);
        assert_eq!(entries[0].release_polls, 0);
    }

    #[test]
    fn windows_rapid_repress_tracks_more_delayed_releases_than_registered_chords() {
        let mut entries = vec![entry("Ctrl+F9", "mic.talk")];
        let press = event(&entries[0], HotKeyState::Pressed);
        let release = event(&entries[0], HotKeyState::Released);
        let mut out = Vec::new();
        let events = std::iter::repeat_n(press, MAX_GLOBAL + 2).collect();
        drain(&mut entries, Queue { events, ..Queue::default() }, &mut out, Platform::Windows);
        out.clear();

        let events = std::iter::repeat_n(release, MAX_GLOBAL + 1).collect();
        drain(&mut entries, Queue { events, ..Queue::default() }, &mut out, Platform::Windows);
        assert!(out.is_empty(), "all releases from the earlier holds are accounted for");
        assert!(entries[0].down);
        let events = VecDeque::from([release]);
        drain(&mut entries, Queue { events, ..Queue::default() }, &mut out, Platform::Windows);
        assert_eq!(out.iter().map(|e| e.state).collect::<Vec<_>>(), [KeyState::Released]);
    }

    #[test]
    fn events_for_other_ids_are_ignored() {
        let mut entries = vec![entry("Ctrl+F9", "record.toggle")];
        let other = hk("Ctrl+F10", Platform::Windows);
        assert!(event_entry(&mut entries, other.id()).is_none());
        assert!(event_entry(&mut [], other.id()).is_none());
    }

    #[test]
    fn an_entry_grabbed_again_under_the_hotkey_id_of_one_leaving_gets_its_events() {
        // Ctrl+Q leaves the set; Ctrl+A stays and is grabbed again through Ctrl+Q's hotkey after a
        // layout change, while the Ctrl+Q entry is still in the set until its removal.
        let quit = entry("Ctrl+Q", "app.quit");
        let mut select = entry("Ctrl+A", "select.all");
        select.hotkey = quit.hotkey;
        let leaving = [quit.slot];
        let mut entries = vec![quit, select];
        retire(&mut entries, &leaving);
        assert!(entries[0].retired);
        assert!(!entries[1].retired);
        let press = event(&entries[1], HotKeyState::Pressed);
        let release = event(&entries[1], HotKeyState::Released);
        let mut out = Vec::new();
        drain(&mut entries, Queue { events: VecDeque::from([press, release]), ..Queue::default() }, &mut out, Platform::Linux);
        let states: Vec<_> = out.iter().map(|e| (e.command.key(), e.state)).collect();
        assert_eq!(states, [("select.all".to_string(), KeyState::Pressed), ("select.all".to_string(), KeyState::Released)]);
        assert!(!entries[0].down);
    }

    #[test]
    fn replace_leaves_the_set_alone_when_the_keyboard_mapping_cannot_be_read() {
        let failed: Result<Option<KeyMap>, GlobalError> = Err(GlobalError::Os("cannot read the keyboard mapping".to_string()));
        let bindings = vec![(CommandRef::from("record.toggle"), chord("Ctrl+F9")), (CommandRef::from("mic.mute"), chord("Ctrl+F10"))];
        match resolve(bindings, &failed, Platform::Linux, &[]) {
            Err(refused) => {
                let chords: Vec<_> = refused.iter().map(|r| (r.chord, r.error.clone())).collect();
                let error = GlobalError::Os("cannot read the keyboard mapping".to_string());
                assert_eq!(chords, [(chord("Ctrl+F9"), error.clone()), (chord("Ctrl+F10"), error)]);
            }
            Ok(_) => panic!("bindings were resolved without a keyboard mapping"),
        }
        // An empty replacement clears the set without the mapping.
        assert!(matches!(resolve(Vec::new(), &failed, Platform::Linux, &[]), Ok((wanted, refused)) if wanted.is_empty() && refused.is_empty()));
    }

    #[test]
    fn the_queue_keeps_the_newest_events() {
        let mut queue = Queue::default();
        for id in 0..MAX_QUEUED as u32 {
            push_bounded(&mut queue, GlobalHotKeyEvent { id, state: HotKeyState::Pressed });
        }
        assert!(!queue.overflowed);
        for id in MAX_QUEUED as u32..(MAX_QUEUED as u32 + 10) {
            push_bounded(&mut queue, GlobalHotKeyEvent { id, state: HotKeyState::Pressed });
        }
        assert!(queue.overflowed);
        assert_eq!(queue.events.len(), MAX_QUEUED);
        assert_eq!(queue.events.front().map(|e| e.id), Some(10));
        assert_eq!(queue.events.back().map(|e| e.id), Some(MAX_QUEUED as u32 + 9));
    }

    #[test]
    fn an_overflow_releases_the_chords_that_were_down() {
        let mut entries = vec![entry("Ctrl+F9", "record.toggle"), entry("Ctrl+F10", "mic.mute")];
        let mut out = Vec::new();
        let press = event(&entries[0], HotKeyState::Pressed);
        drain(&mut entries, Queue { events: VecDeque::from([press]), ..Queue::default() }, &mut out, Platform::Linux);
        assert_eq!(out.len(), 1);
        // The release was among the dropped events; the next press of the chord still counts.
        let mute = event(&entries[1], HotKeyState::Pressed);
        drain(&mut entries, Queue { events: VecDeque::from([mute, press]), overflowed: true }, &mut out, Platform::Linux);
        let states: Vec<_> = out.iter().map(|e| (e.command.key(), e.state)).collect();
        assert_eq!(
            states,
            [
                ("record.toggle".to_string(), KeyState::Pressed),
                ("record.toggle".to_string(), KeyState::Released),
                ("mic.mute".to_string(), KeyState::Pressed),
                ("record.toggle".to_string(), KeyState::Pressed),
            ]
        );
    }

    #[test]
    fn pending_events_are_capped() {
        let tap = |n: usize, state| GlobalEvent { command: CommandRef::new(n.to_string()), chord: chord("Ctrl+F9"), state };
        let mut pending = Vec::new();
        for n in 0..MAX_QUEUED {
            push_pending(&mut pending, tap(n, KeyState::Pressed));
            push_pending(&mut pending, tap(n, KeyState::Released));
        }
        assert!(pending.len() <= MAX_QUEUED + 1, "{}", pending.len());
        // The oldest taps went first, each press with its release.
        assert_eq!(pending.last(), Some(&tap(MAX_QUEUED - 1, KeyState::Released)));
        assert_eq!(pending[0].state, KeyState::Pressed);
        assert_eq!(pending[0].command, pending[1].command);
    }

    #[test]
    fn a_full_queue_keeps_presses_and_releases_without_their_pair() {
        let talk = |state| GlobalEvent { command: "mic.talk".into(), chord: chord("Ctrl+F9"), state };
        let tap = |state| GlobalEvent { command: "scene.next".into(), chord: chord("Ctrl+F10"), state };
        // The app saw `mic.talk` go down before this queue started, and `record.toggle` is held.
        let held = GlobalEvent { command: "record.toggle".into(), chord: chord("Ctrl+F11"), state: KeyState::Pressed };
        let mut pending = vec![talk(KeyState::Released), held.clone()];
        while pending.len() < MAX_QUEUED {
            pending.push(tap(KeyState::Pressed));
            pending.push(tap(KeyState::Released));
        }
        push_pending(&mut pending, tap(KeyState::Pressed));
        assert_eq!(pending[..2], [talk(KeyState::Released), held]);
        assert_eq!(pending.len(), MAX_QUEUED - 1);
        // With no pair left to drop, the list grows instead of losing half of one.
        let mut presses: Vec<GlobalEvent> =
            (0..MAX_QUEUED).map(|n| GlobalEvent { command: CommandRef::new(n.to_string()), ..tap(KeyState::Pressed) }).collect();
        push_pending(&mut presses, tap(KeyState::Released));
        assert_eq!(presses.len(), MAX_QUEUED + 1);
        // Past `MAX_PENDING` the oldest press goes.
        while presses.len() < MAX_PENDING {
            presses.push(tap(KeyState::Released));
        }
        push_pending(&mut presses, tap(KeyState::Pressed));
        assert_eq!(presses.len(), MAX_PENDING);
        assert_eq!(presses[0].command.key(), "1");
        // Releases are never dropped.
        let mut releases = vec![tap(KeyState::Released); MAX_PENDING];
        push_pending(&mut releases, tap(KeyState::Released));
        assert_eq!(releases.len(), MAX_PENDING + 1);
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_merges_the_iso_key_with_backslash_and_refuses_quote() {
        let id = |key| match hotkey(Chord { mods: Mods::CMD, key }, Platform::Linux) {
            Ok(h) => h.id(),
            Err(e) => panic!("{key:?}: {e}"),
        };
        assert_eq!(id(Key::IntlBackslash), id(Key::Backslash));
        assert_ne!(id(Key::Slash), id(Key::Backslash));
        let quote = Chord { mods: Mods::CMD, key: Key::Quote };
        assert_eq!(hotkey(quote, Platform::Linux), Err(GlobalError::Unbindable(quote)));
    }

    /// A core keyboard mapping from key code 8 with six keysyms per key code: group 1 levels 1 and
    /// 2, group 2 levels 1 and 2, and group 1 levels 3 and 4 (AltGr). A layout with one group is
    /// given as `[l1, l2, l1, l2, l3, l4]`, as the X server repeats it.
    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    fn key_map(keys: &[(u8, [u32; 6])]) -> KeyMap {
        let mut keysyms = vec![0; 6 * 248];
        for &(keycode, syms) in keys {
            let at = 6 * usize::from(keycode - 8);
            keysyms[at..at + 6].copy_from_slice(&syms);
        }
        KeyMap { min_keycode: 8, per_keycode: 6, keysyms }
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    fn grab(map: &KeyMap, text: &str) -> Result<(HotKey, u64), GlobalError> {
        map.grab(hk(text, Platform::Linux), chord(text))
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    fn slot(map: &KeyMap, text: &str) -> Result<u64, GlobalError> {
        grab(map, text).map(|(_, slot)| slot)
    }

    // Keysyms from X11's keysymdef.h, at the evdev key codes of the keys in xkeyboard-config's `us`,
    // `de`, `fr` and `ru` layouts.
    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    const PARENLEFT: u32 = 0x28;
    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    const UDIAERESIS: u32 = 0xfc;
    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    const TRADEMARK: u32 = 0xac9;
    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    const CYRILLIC_EF: [u32; 2] = [0x6c6, 0x6e6];
    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    const CYRILLIC_HA: [u32; 2] = [0x6c8, 0x6e8];

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_refuses_a_key_the_layout_types_only_with_altgr() {
        // German: `[` is AltGr+8, and the key at the US `[` position types `ü`.
        let de = key_map(&[
            (17, [0x38, PARENLEFT, 0x38, PARENLEFT, 0x5b, TRADEMARK]),
            (34, [UDIAERESIS, 0xdc, UDIAERESIS, 0xdc, 0, 0]),
            (38, [0x61, 0x41, 0x61, 0x41, 0, 0]),
        ]);
        assert_eq!(slot(&de, "Ctrl+["), Err(GlobalError::Unbindable(chord("Ctrl+["))));
        assert!(slot(&de, "Ctrl+8").is_ok());
        assert!(slot(&de, "Ctrl+A").is_ok());
        // US: `[` has a key of its own.
        let us = key_map(&[(17, [0x38, 0x2a, 0x38, 0x2a, 0, 0]), (34, [0x5b, 0x7b, 0x5b, 0x7b, 0, 0])]);
        assert!(slot(&us, "Ctrl+[").is_ok());
        assert_ne!(slot(&us, "Ctrl+["), slot(&us, "Ctrl+8"));
        // A key the layout lacks is refused.
        assert_eq!(slot(&us, "Ctrl+]"), Err(GlobalError::Unbindable(chord("Ctrl+]"))));
        // Every key the backend can grab has a keysym here.
        for &key in Key::ALL {
            if let Ok(hotkey) = hotkey(Chord { mods: Mods::CMD, key }, Platform::Linux) {
                assert!(x11_keysym(hotkey.key).is_some(), "{key:?}");
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_chords_on_one_key_share_a_slot() {
        // French AZERTY types `-` and, with Shift, `6` on one key.
        let fr = key_map(&[(15, [0x2d, 0x36, 0x2d, 0x36, 0, 0]), (17, [0x5f, 0x38, 0x5f, 0x38, 0, 0])]);
        assert_eq!(slot(&fr, "Ctrl+-"), slot(&fr, "Ctrl+6"));
        assert!(slot(&fr, "Ctrl+6").is_ok());
        assert_ne!(slot(&fr, "Ctrl+6"), slot(&fr, "Ctrl+Shift+6"));
        assert_ne!(slot(&fr, "Ctrl+6"), slot(&fr, "Ctrl+8"));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_grabs_a_symbol_typed_with_shift_as_the_keymap_writes_it() {
        // French AZERTY types `;` and, with Shift, `.` on one key. The keymap writes that press
        // with Shift as Ctrl+., so the grab adds Shift, and Ctrl+Shift+. never matches it.
        let fr = key_map(&[(59, [0x3b, 0x2e, 0x3b, 0x2e, 0, 0])]);
        match grab(&fr, "Ctrl+.") {
            Ok((hotkey, _)) => assert_eq!(hotkey.mods, Modifiers::CONTROL | Modifiers::SHIFT),
            Err(e) => panic!("Ctrl+.: {e}"),
        }
        assert_eq!(slot(&fr, "Ctrl+Shift+."), Err(GlobalError::Unbindable(chord("Ctrl+Shift+."))));
        assert_eq!(slot(&fr, "Ctrl+."), slot(&fr, "Ctrl+Shift+;"));
        assert_ne!(slot(&fr, "Ctrl+."), slot(&fr, "Ctrl+;"));
        // A symbol at level 1 keeps the chord's own modifiers, Shift included.
        assert_eq!(grab(&fr, "Ctrl+Shift+;").map(|(h, _)| h), Ok(hk("Ctrl+Shift+;", Platform::Linux)));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_refuses_symbols_swapped_between_shift_levels_in_another_group() {
        let map = key_map(&[(59, [0x3b, 0x2e, 0x2e, 0x3b, 0, 0])]);
        for text in ["Ctrl+.", "Ctrl+;"] {
            assert_eq!(slot(&map, text), Err(GlobalError::Unbindable(chord(text))));
        }
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_chords_holding_shift_compare_the_grabbed_level_in_other_groups() {
        let map = key_map(&[(59, [0x3b, 0x2e, 0x3b, 0x2c, 0, 0])]);
        assert!(slot(&map, "Ctrl+;").is_ok(), "both groups give semicolon without Shift");
        assert_eq!(slot(&map, "Ctrl+Shift+;"), Err(GlobalError::Unbindable(chord("Ctrl+Shift+;"))));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_resolves_missing_shifted_letters_before_comparing_groups() {
        for other in [0x61, 0x41] {
            let map = key_map(&[(24, [0x71, 0x51, other, 0, 0, 0])]);
            assert_eq!(slot(&map, "Ctrl+Shift+Q"), Err(GlobalError::Unbindable(chord("Ctrl+Shift+Q"))));
        }
        let explicit = key_map(&[(24, [0x71, 0x51, 0x61, 0x51, 0, 0])]);
        assert!(slot(&explicit, "Ctrl+Shift+Q").is_ok());
        assert_eq!(slot(&explicit, "Ctrl+Q"), Err(GlobalError::Unbindable(chord("Ctrl+Q"))));
        let same = key_map(&[(24, [0x71, 0x51, 0x71, 0, 0, 0])]);
        assert!(slot(&same, "Ctrl+Shift+Q").is_ok());
        let empty = key_map(&[(24, [0x71, 0x51, 0, 0, 0, 0])]);
        assert!(slot(&empty, "Ctrl+Shift+Q").is_ok());
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_resolves_missing_shifted_symbols_in_both_groups() {
        let same = key_map(&[(59, [0x3b, 0, 0x3b, 0x3b, 0, 0])]);
        assert!(slot(&same, "Ctrl+Shift+;").is_ok());
        let same = key_map(&[(59, [0x3b, 0x3b, 0x3b, 0, 0, 0])]);
        assert!(slot(&same, "Ctrl+Shift+;").is_ok());
        let different = key_map(&[(59, [0x3b, 0x2e, 0x2c, 0, 0, 0])]);
        for text in ["Ctrl+Shift+;", "Ctrl+."] {
            assert_eq!(slot(&different, text), Err(GlobalError::Unbindable(chord(text))));
        }
        let same = key_map(&[(59, [0x3b, 0x2e, 0x2e, 0, 0, 0])]);
        assert!(slot(&same, "Ctrl+.").is_ok());
        let empty = key_map(&[(59, [0x3b, 0, 0, 0, 0, 0])]);
        assert!(slot(&empty, "Ctrl+Shift+;").is_ok());
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_refuses_a_shift_chord_whose_other_group_shifted_symbol_names_no_key() {
        // US Z next to Dvorak `;` and `:`: Ctrl+Shift+; in group 2 would run Ctrl+Shift+Z.
        let us_dvorak = key_map(&[(52, [0x7a, 0x5a, 0x3b, 0x3a, 0, 0])]);
        assert_eq!(slot(&us_dvorak, "Ctrl+Shift+Z"), Err(GlobalError::Unbindable(chord("Ctrl+Shift+Z"))));
        // The same key with the same letter in both groups stays bindable.
        let same = key_map(&[(52, [0x7a, 0x5a, 0x7a, 0x5a, 0, 0])]);
        assert!(slot(&same, "Ctrl+Shift+Z").is_ok());
        // US W next to Dvorak `,` and `<`: Ctrl+Shift+, in group 2 would run Ctrl+Shift+W.
        let us_dvorak_w = key_map(&[(25, [0x77, 0x57, 0x2c, 0x3c, 0, 0])]);
        assert_eq!(slot(&us_dvorak_w, "Ctrl+Shift+W"), Err(GlobalError::Unbindable(chord("Ctrl+Shift+W"))));
        // French `-` and `6` next to US `6` and `^`: US Ctrl+Shift+6 would run Ctrl+Shift+-.
        let fr_us = key_map(&[(12, [0x2d, 0x36, 0x36, 0x5e, 0, 0])]);
        assert_eq!(slot(&fr_us, "Ctrl+Shift+-"), Err(GlobalError::Unbindable(chord("Ctrl+Shift+-"))));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_resolves_missing_shifted_digits_before_comparing_groups() {
        let same = key_map(&[(15, [0x2d, 0x36, 0x36, 0, 0, 0])]);
        assert!(slot(&same, "Ctrl+Shift+6").is_ok());
        let different = key_map(&[(15, [0x2d, 0x36, 0x37, 0, 0, 0])]);
        assert_eq!(slot(&different, "Ctrl+Shift+6"), Err(GlobalError::Unbindable(chord("Ctrl+Shift+6"))));
        let empty = key_map(&[(15, [0x2d, 0x36, 0, 0, 0, 0])]);
        assert!(slot(&empty, "Ctrl+Shift+6").is_ok());
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_grabs_a_digit_at_either_level_in_another_group() {
        for other in [[0x36, 0x5e], [0x5e, 0x36]] {
            let map = key_map(&[(15, [0x2d, 0x36, other[0], other[1], 0, 0])]);
            assert_eq!(grab(&map, "Ctrl+6").map(|(hotkey, _)| hotkey), Ok(hk("Ctrl+6", Platform::Linux)));
        }
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_refuses_a_digit_when_another_group_names_a_different_key() {
        let map = key_map(&[(15, [0x2d, 0x36, 0x37, 0x26, 0, 0])]);
        assert_eq!(slot(&map, "Ctrl+6"), Err(GlobalError::Unbindable(chord("Ctrl+6"))));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_ignores_the_unused_shift_level_in_another_group() {
        let map = key_map(&[(51, [0x5c, 0x7c, 0x5c, 0x2f, 0, 0])]);
        assert_eq!(grab(&map, "Ctrl+Backslash").map(|(hotkey, _)| hotkey), Ok(hk("Ctrl+Backslash", Platform::Linux)));
        let shifted = key_map(&[(59, [0x3b, 0x2e, 0x2f, 0x2e, 0, 0])]);
        assert_eq!(grab(&shifted, "Ctrl+.").map(|(hotkey, _)| hotkey.mods), Ok(Modifiers::CONTROL | Modifiers::SHIFT));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_reads_the_second_group_as_its_own_layout() {
        // Russian as group 1 and US as group 2: the Latin letters are the second pair.
        let ru_us = key_map(&[(34, [CYRILLIC_HA[0], CYRILLIC_HA[1], 0x5b, 0x7b, 0, 0]), (38, [CYRILLIC_EF[0], CYRILLIC_EF[1], 0x61, 0x41, 0, 0])]);
        assert_eq!(slot(&ru_us, "Ctrl+A").map(|s| s >> 32), Ok(38));
        // A symbol there may be one Mode_switch types, as AltGr does, so it is refused.
        assert_eq!(slot(&ru_us, "Ctrl+["), Err(GlobalError::Unbindable(chord("Ctrl+["))));
        let mode_switch = key_map(&[(17, [0x38, PARENLEFT, 0x5b, 0, 0, 0])]);
        assert_eq!(slot(&mode_switch, "Ctrl+["), Err(GlobalError::Unbindable(chord("Ctrl+["))));
        // The AltGr levels come after the second group.
        let de = key_map(&[(17, [0x38, PARENLEFT, 0x38, PARENLEFT, 0x5b, TRADEMARK])]);
        assert_eq!(slot(&de, "Ctrl+["), Err(GlobalError::Unbindable(chord("Ctrl+["))));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_releases_a_grab_after_the_layout_moved_its_key() {
        // Ctrl+Q grabbed key code 24 on US. On AZERTY key 24 types A and Q is on key 38, so the
        // grab at 24 is released through Ctrl+A, which leads global-hotkey to key code 24.
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let (q, slot_us) = match grab(&us, "Ctrl+Q") {
            Ok(grab) => grab,
            Err(e) => panic!("Ctrl+Q: {e}"),
        };
        assert_eq!(us.release(q, slot_us), Some(q));
        let fr = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        assert_eq!(fr.release(q, slot_us), Some(hk("Ctrl+A", Platform::Linux)));
        assert_ne!(slot(&fr, "Ctrl+Q"), Ok(slot_us));
        // With no key global-hotkey knows at key code 24, the grab cannot be released yet.
        let ru = key_map(&[(24, [0x6ca, 0x6ea, 0x6ca, 0x6ea, 0, 0])]);
        assert_eq!(ru.release(q, slot_us), None);
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_reports_an_unreleased_grab_for_the_removed_chord() {
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let q = grab(&us, "Ctrl+Q").unwrap();
        let a = grab(&us, "Ctrl+A").unwrap();
        let ru = key_map(&[(24, [0x6ca, 0x6ea, 0x6ca, 0x6ea, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let (hotkeys, sent, stuck) = to_release(Some(&ru), Vec::new(), [q, a], &[]);
        assert_eq!(hotkeys, [a.0]);
        assert_eq!(sent, [a]);
        assert_eq!(stuck, [q]);
        assert!(matches!(release_result(q, &stuck, chord("Ctrl+Q")), Err(GlobalError::Os(_))));
        assert_eq!(release_result(a, &stuck, chord("Ctrl+A")), Ok(()));
        let (hotkeys, sent, stuck) = to_release(Some(&ru), Vec::new(), [q], &[]);
        assert!(hotkeys.is_empty());
        assert!(sent.is_empty());
        assert!(release_result(q, &stuck, chord("Ctrl+Q")).is_err());
        let (_, _, stuck) = to_release(None, Vec::new(), [q], &[]);
        assert!(release_result(q, &stuck, chord("Ctrl+Q")).is_err());
        assert_eq!(release_result(q, &[], chord("Ctrl+Q")), Ok(()));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_rolls_back_registration_when_the_grab_moves() {
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let fr = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        let wanted =
            resolve(vec![("record.toggle".into(), chord("Ctrl+Q")), ("select.all".into(), chord("Ctrl+A"))], &Ok(Some(us)), Platform::Linux, &[])
                .unwrap()
                .0;
        let (new, _) = new_entries(&[None, None], &wanted, Platform::Linux);
        for entry in new.iter().map(|e| e.as_ref().unwrap()) {
            assert!(matches!(confirm_registration(Platform::Linux, Ok(Some(&fr)), (entry.hotkey, entry.slot), entry.chord), Err(GlobalError::Os(_))));
            let grabs = registration_grabs(Some(&fr), (entry.hotkey, entry.slot));
            let (released, sent, stuck) = to_release(Some(&fr), Vec::new(), grabs.clone(), &[]);
            assert_eq!(sent, grabs);
            assert!(stuck.is_empty());
            assert_eq!(released.len(), 2);
            assert_eq!(fr.lands(released[0]), Some(entry.slot));
            assert_eq!(fr.lands(released[1]), fr.lands(entry.hotkey));
            assert_ne!(fr.lands(entry.hotkey), Some(entry.slot));
        }
        let q = grab(&fr, "Ctrl+Q").unwrap();
        assert_eq!(confirm_registration(Platform::Linux, Ok(Some(&fr)), q, chord("Ctrl+Q")), Ok(()));
        let native = Inbox::default().register_windows(q.0).unwrap();
        assert_eq!(confirm_registration(Platform::Linux, Ok(Some(&fr)), (native, q.1), chord("Ctrl+Q")), Ok(()));
        assert_eq!(registration_grabs(Some(&fr), q), [q]);
        let empty = key_map(&[]);
        assert!(confirm_registration(Platform::Linux, Ok(Some(&empty)), q, chord("Ctrl+Q")).is_err());
        let (released, sent, stuck) = to_release(Some(&empty), Vec::new(), registration_grabs(Some(&empty), q), &[]);
        assert!(released.is_empty());
        assert!(sent.is_empty());
        assert_eq!(stuck, [q]);
        let error = GlobalError::Os("cannot read the keyboard mapping".into());
        assert_eq!(confirm_registration(Platform::Linux, Err(error.clone()), q, chord("Ctrl+Q")), Err(error));
        assert_eq!(to_release(None, Vec::new(), registration_grabs(None, q), &[]).2, [q]);
        let symbols = key_map(&[(59, [0x3b, 0x2e, 0x3b, 0x2e, 0, 0])]);
        let period = grab(&symbols, "Ctrl+.").unwrap();
        assert_eq!(confirm_registration(Platform::Linux, Ok(Some(&symbols)), period, chord("Ctrl+.")), Ok(()));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_retry_rejects_a_survivors_renamed_event_id() {
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let fr = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        let q = grab(&us, "Ctrl+Q").unwrap();
        let mut kept = entry("Ctrl+A", "select.all");
        (kept.hotkey, kept.slot) = grab(&us, "Ctrl+A").unwrap();
        kept.hotkey = fr.release(kept.hotkey, kept.slot).unwrap();
        assert_ne!(kept.slot, q.1);
        assert_eq!(confirm_registration(Platform::Linux, Ok(Some(&us)), q, chord("Ctrl+Q")), Ok(()));
        assert_eq!(
            registration_available(std::slice::from_ref(&kept), &[], q, chord("Ctrl+Q"), Platform::Linux),
            Err(GlobalError::Duplicate(chord("Ctrl+Q")))
        );
        let mut entries = [kept];
        let delivered = transition(event_entry(&mut entries, q.0.id()).unwrap(), HotKeyState::Pressed).unwrap();
        assert_eq!(delivered.command.key(), "select.all");
        entries[0].retired = true;
        assert_eq!(registration_available(&entries, &[], q, chord("Ctrl+Q"), Platform::Linux), Ok(()));
    }

    #[test]
    fn registration_checks_live_slots() {
        let candidate = entry("Ctrl+F9", "record.toggle");
        let grab = (candidate.hotkey, candidate.slot);
        assert_eq!(registration_available(&[], &[], grab, candidate.chord, Platform::Linux), Ok(()));
        let mut other = entry("Ctrl+F10", "mic.mute");
        assert_eq!(registration_available(std::slice::from_ref(&other), &[], grab, candidate.chord, Platform::Linux), Ok(()));
        other.slot = candidate.slot;
        assert_eq!(registration_available(&[other], &[], grab, candidate.chord, Platform::Linux), Err(GlobalError::Duplicate(candidate.chord)));
    }

    #[test]
    fn windows_registration_refuses_an_existing_chord_after_it_moves_to_a_new_id() {
        let mut existing = entry("Ctrl+;", "record.toggle");
        let new = hk("Ctrl+Shift+,", Platform::Windows);
        let grab = (new, u64::from(new.id()));
        let requested = chord("Cmd+;");
        assert_ne!(existing.hotkey, new);
        assert_eq!(
            registration_available(std::slice::from_ref(&existing), &[], grab, requested, Platform::Windows),
            Err(GlobalError::Duplicate(requested))
        );
        assert_eq!(registration_available(std::slice::from_ref(&existing), &[], grab, chord("Alt+;"), Platform::Windows), Ok(()));
        existing.retired = true;
        assert_eq!(registration_available(&[existing], &[], grab, requested, Platform::Windows), Ok(()));
    }

    #[test]
    fn registration_rejects_unreleased_event_ids() {
        let candidate = entry("Ctrl+F9", "record.toggle");
        let grab = (candidate.hotkey, candidate.slot);
        assert_eq!(
            registration_available(&[], &[(candidate.hotkey, candidate.slot + 1)], grab, candidate.chord, Platform::Linux),
            Err(GlobalError::Taken(candidate.chord))
        );
        let unrelated = entry("Ctrl+F10", "mic.mute");
        assert_eq!(registration_available(&[], &[(unrelated.hotkey, unrelated.slot)], grab, candidate.chord, Platform::Linux), Ok(()));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_partial_batch_rollback_leaves_a_surviving_physical_key_grabbed() {
        let original = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0]), (40, [0x64, 0x44, 0x64, 0x44, 0, 0])]);
        let remapped = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0]), (40, [0x64, 0x44, 0x64, 0x44, 0, 0])]);
        let q = grab(&original, "Ctrl+Q").unwrap();
        let d = grab(&original, "Ctrl+D").unwrap();
        let surviving = grab(&original, "Ctrl+A").unwrap();
        assert_eq!(remapped.lands(q.0), Some(surviving.1), "unregistering the original keysym would release the surviving grab");
        let releases = batch_releases(Some(&remapped), [q, d], &[surviving.1]);
        let (keys, _, stuck) = to_release(Some(&remapped), Vec::new(), releases, &[surviving.1]);
        let released_slots = keys.into_iter().filter_map(|key| remapped.lands(key)).collect::<Vec<_>>();
        assert_eq!(released_slots, [q.1, d.1], "only the failed batch's physical keys are released");
        assert!(stuck.is_empty());
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_registration_rollback_skips_slots_held_by_current_entries() {
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let fr = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        let q = grab(&us, "Ctrl+Q").unwrap();
        let actual = grab(&fr, "Ctrl+Q").unwrap();
        let a = grab(&us, "Ctrl+A").unwrap();
        assert_eq!(actual.1, a.1);
        for (held, expected) in [(a.1, q), (q.1, actual)] {
            assert!(matches!(confirm_registration(Platform::Linux, Ok(Some(&fr)), q, chord("Ctrl+Q")), Err(GlobalError::Os(_))));
            let grabs = registration_releases(Some(&fr), q, &[held]);
            assert_eq!(grabs, [expected]);
            let (released, sent, stuck) = to_release(Some(&fr), Vec::new(), grabs, &[held]);
            assert_eq!(sent, [expected]);
            assert!(stuck.is_empty());
            assert_eq!(released.len(), 1);
            assert_eq!(fr.lands(released[0]), Some(expected.1));
            assert_eq!(unconfirmed(sent.clone(), &fr, None), sent);
        }
        assert!(registration_releases(Some(&fr), q, &[q.1, a.1]).is_empty());
        assert!(registration_releases(None, q, &[q.1]).is_empty());
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_registration_rollback_finds_an_existing_grab_removed_by_a_layout_change() {
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let fr = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        let q = grab(&us, "Ctrl+Q").unwrap();
        let a = grab(&us, "Ctrl+A").unwrap();
        let mut select = entry("Ctrl+A", "select.all");
        (select.hotkey, select.slot) = a;
        let entries = [select];
        assert!(matches!(confirm_registration(Platform::Linux, Ok(Some(&fr)), q, chord("Ctrl+Q")), Err(GlobalError::Os(_))));
        let grabs = registration_releases(Some(&fr), q, &[a.1]);
        assert_eq!(grabs, [q]);
        let (released, sent, stuck) = to_release(Some(&fr), Vec::new(), grabs, &[a.1]);
        assert!(stuck.is_empty());
        assert!(hit(&entries, &released, &[q.1], &fr).is_empty());
        assert_eq!(hit(&entries, &released, &[q.1], &us), [0]);
        assert_eq!(us.release(entries[0].hotkey, entries[0].slot), Some(a.0));
        assert_eq!(unconfirmed(sent, &fr, Some(&us)), [q]);
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_revalidates_a_registration_when_its_slot_stays_the_same() {
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        let us_fr = key_map(&[(24, [0x71, 0x51, 0x61, 0x41, 0, 0])]);
        let q = grab(&us, "Ctrl+Q").unwrap();
        assert_eq!(us_fr.lands(q.0), Some(q.1));
        assert!(matches!(confirm_registration(Platform::Linux, Ok(Some(&us_fr)), q, chord("Ctrl+Q")), Err(GlobalError::Os(_))));
        let (released, sent, stuck) = to_release(Some(&us_fr), Vec::new(), registration_grabs(Some(&us_fr), q), &[]);
        assert_eq!(released, [q.0]);
        assert_eq!(sent, [q]);
        assert!(stuck.is_empty());
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_keeps_a_release_unconfirmed_when_the_mapping_changed_meanwhile() {
        let us = || key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let fr = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        let q = hk("Ctrl+Q", Platform::Linux);
        let sent = vec![(q, (24 << 32) | u64::from(q.mods.bits()))];
        assert!(unconfirmed(sent.clone(), &us(), Some(&us())).is_empty());
        assert_eq!(unconfirmed(sent.clone(), &us(), Some(&fr)), sent);
        assert_eq!(unconfirmed(sent.clone(), &us(), None), sent);
        // A stuck grab whose slot an entry now holds is gone: the system let the entry grab it.
        let mut held = entry("Ctrl+A", "select.all");
        held.slot = sent[0].1;
        assert!(still_held(sent.clone(), &[held.slot]).is_empty());
        assert_eq!(still_held(sent.clone(), &[entry("Ctrl+A", "select.all").slot]), sent);
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_grabs_again_an_entry_a_release_looked_up_in_a_new_mapping_removed() {
        // Ctrl+Q at key code 24 and Ctrl+A at 38 were grabbed on US. Ctrl+Q is released through
        // Ctrl+Q, but by then AZERTY puts Q on key 38: the release removes Ctrl+A's grab.
        let us = key_map(&[(24, [0x71, 0x51, 0x71, 0x51, 0, 0]), (38, [0x61, 0x41, 0x61, 0x41, 0, 0])]);
        let fr = key_map(&[(24, [0x61, 0x41, 0x61, 0x41, 0, 0]), (38, [0x71, 0x51, 0x71, 0x51, 0, 0])]);
        let (q, q_slot) = match grab(&us, "Ctrl+Q") {
            Ok(grab) => grab,
            Err(e) => panic!("Ctrl+Q: {e}"),
        };
        let (a, a_slot) = match grab(&us, "Ctrl+A") {
            Ok(grab) => grab,
            Err(e) => panic!("Ctrl+A: {e}"),
        };
        let mut select = entry("Ctrl+A", "select.all");
        (select.hotkey, select.slot) = (a, a_slot);
        let mut other = entry("Ctrl+F9", "record.toggle");
        other.slot = (70 << 32) | u64::from(other.hotkey.mods.bits());
        let entries = [other, select];
        assert_eq!(us.release(q, q_slot), Some(q));
        assert!(hit(&entries, &[q], &[q_slot], &us).is_empty());
        assert_eq!(hit(&entries, &[q], &[q_slot], &fr), [1]);
        // An entry that leaves the set itself is not grabbed again.
        assert!(hit(&entries, &[q], &[q_slot, a_slot], &fr).is_empty());
        // Ctrl+Q's own grab at 24 is then stuck; tried again on AZERTY, it goes through Ctrl+A. The
        // slot of the leaving Ctrl+Q entry does not count as held.
        let (again, retried, left) = to_release(Some(&fr), vec![(q, q_slot)], [], &[a_slot]);
        assert_eq!((again, retried), (vec![a], vec![(q, q_slot)]));
        assert!(left.is_empty());
        // It is grabbed again through the key that leads to key code 38 on AZERTY.
        assert_eq!(fr.release(a, a_slot), Some(q));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_refuses_a_second_group_letter_on_a_key_another_chord_names() {
        // US as group 1 and French as group 2: A is first found on the US Q key, so a grab would
        // take Ctrl+Q.
        let us_fr = key_map(&[(24, [0x71, 0x51, 0x61, 0x41, 0, 0]), (38, [0x61, 0x41, 0x71, 0x51, 0, 0])]);
        assert_eq!(slot(&us_fr, "Ctrl+A"), Err(GlobalError::Unbindable(chord("Ctrl+A"))));
        assert_eq!(slot(&us_fr, "Ctrl+Q"), Err(GlobalError::Unbindable(chord("Ctrl+Q"))));
        // A core mapping with A at the Mode_switch level of the 8 key.
        let mode_switch = key_map(&[(17, [0x38, PARENLEFT, 0x41, 0, 0, 0])]);
        assert_eq!(slot(&mode_switch, "Ctrl+A"), Err(GlobalError::Unbindable(chord("Ctrl+A"))));
        // A key without a symbol in group 1 still takes the letter.
        let empty = key_map(&[(38, [0, 0, 0x61, 0x41, 0, 0])]);
        assert_eq!(slot(&empty, "Ctrl+A").map(|s| s >> 32), Ok(38));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn x11_refuses_a_first_group_key_that_names_another_key_in_group_two() {
        for other in [[0x61, 0x41], [0x61, 0], [0x31, 0x21], [0x3b, 0x3a]] {
            let map = key_map(&[(24, [0x71, 0x51, other[0], other[1], 0, 0])]);
            assert_eq!(slot(&map, "Ctrl+Q"), Err(GlobalError::Unbindable(chord("Ctrl+Q"))), "{other:?}");
        }
        // The grab holds no Shift, so a second group's level 2 alone does not change the key it takes.
        let shifted_only = key_map(&[(24, [0x71, 0x51, 0, 0x41, 0, 0])]);
        assert_eq!(slot(&shifted_only, "Ctrl+Q").map(|s| s >> 32), Ok(24));
        let same = key_map(&[(24, [0x71, 0x51, 0x51, 0x71, 0x61, 0x41])]);
        assert_eq!(slot(&same, "Ctrl+Q").map(|s| s >> 32), Ok(24));
        let unnamed = key_map(&[(24, [0x71, 0x51, CYRILLIC_EF[0], CYRILLIC_EF[1], 0, 0])]);
        assert_eq!(slot(&unnamed, "Ctrl+Q").map(|s| s >> 32), Ok(24));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn wayland_sessions_are_recognized() {
        use std::ffi::OsStr;
        assert!(is_wayland(Some(OsStr::new("wayland-0")), None));
        assert!(is_wayland(None, Some(OsStr::new("Wayland"))));
        assert!(is_wayland(Some(OsStr::new("wayland-1")), Some(OsStr::new("x11"))));
        assert!(!is_wayland(Some(OsStr::new("")), Some(OsStr::new("x11"))));
        assert!(!is_wayland(None, Some(OsStr::new("tty"))));
        assert!(!is_wayland(None, None));
    }

    #[cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    #[test]
    fn a_display_that_does_not_exist_is_reported() {
        assert!(matches!(open_display(Some(":4093")), Err(GlobalError::NoDisplay(_))));
        assert!(matches!(open_display(Some("not a display")), Err(GlobalError::NoDisplay(_))));
    }
}
