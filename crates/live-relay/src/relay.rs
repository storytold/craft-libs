//! A relay that speaks [`Session`] over a journal.
//!
//! One relay serves one document. It is the server half the shared contract
//! deliberately leaves to a deployment: it sequences submissions, holds scope
//! locks with a TTL, grants replica identities, journals every accepted body
//! before acknowledging it, and replays the tail after a peer's sequence. It
//! never opens a socket and never looks inside a payload.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use craft_live::{
    Body, DocumentId, Entry, Join, JoinRequest, Joined, Lock, Peer, PeerId, PeerPresence, Presence, PresenceError, RelayId, ReplicaId, Role, Scope,
    Sequence, Session, SessionError, SessionId,
};

use crate::journal::{Journal, MemoryJournal};
use crate::wire::{Envelope, WireError};

/// The base of the process generation, sampled once from the wall clock. A
/// restart therefore seeds a later range, while a single process hands out a
/// monotonic counter from it.
static GENERATION_BASE: OnceLock<u64> = OnceLock::new();
/// Handed out once per relay to keep concurrent constructors apart.
static GENERATION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A process-unique generation, folded into every session and replica id the
/// relay grants. A journal keeps no session table, so after a restart the
/// counters start from zero again; scoping the ids to the generation means a
/// stale session names no new peer and a new peer never reuses a replica id
/// that already appears in the retained history.
///
/// The wall clock is read exactly once per process and the only per-constructor
/// input is the atomic counter, so concurrent constructors are injective by
/// construction: two of them can never observe the same generation. (Adding a
/// freshly sampled clock to a counter could, because the two samples race and
/// the sum can repeat.)
fn generation() -> u64 {
    let base = *GENERATION_BASE.get_or_init(|| SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_nanos() as u64).unwrap_or(0));
    base.wrapping_add(GENERATION_COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Why a relay could not be built from its journal.
#[derive(Debug, PartialEq, Eq)]
pub enum RelayError {
    Wire(WireError),
    Journal(String),
    /// The journal's envelopes are not a contiguous sequence from 1; carries
    /// the position that broke it.
    Sequence(u64),
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RelayError::Wire(error) => write!(f, "journal envelope: {error}"),
            RelayError::Journal(error) => write!(f, "journal read: {error}"),
            RelayError::Sequence(position) => write!(f, "journal is not contiguous at sequence {position}"),
        }
    }
}

impl std::error::Error for RelayError {}

impl From<WireError> for RelayError {
    fn from(error: WireError) -> Self {
        Self::Wire(error)
    }
}

#[derive(Clone)]
struct LockRecord {
    session: SessionId,
    expires_at_ms: u64,
}

struct State {
    relay: RelayId,
    generation: u64,
    now_ms: u64,
    next_session: u64,
    next_replica: u64,
    sequence: Sequence,
    entries: Vec<Entry>,
    sessions: HashMap<SessionId, Peer>,
    replicas: HashMap<SessionId, ReplicaId>,
    locks: HashMap<Scope, LockRecord>,
    presence: HashMap<SessionId, HashMap<String, Vec<u8>>>,
}

impl State {
    fn purge_locks(&mut self) {
        let now = self.now_ms;
        self.locks.retain(|_, lock| lock.expires_at_ms > now);
    }

    fn require_session(&self, session: &SessionId) -> Result<(), SessionError> {
        if self.sessions.contains_key(session) { Ok(()) } else { Err(SessionError::UnknownSession) }
    }

    fn peer_id(&self, session: &SessionId) -> PeerId {
        self.sessions.get(session).map(|peer| peer.id.clone()).unwrap_or_else(|| PeerId::new(session.as_str()))
    }

    fn held_locks(&self, session: &SessionId) -> Vec<Lock> {
        let now = self.now_ms;
        let mut locks: Vec<Lock> = self
            .locks
            .iter()
            .filter(|(_, lock)| lock.session == *session)
            .map(|(scope, lock)| Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: lock.expires_at_ms.saturating_sub(now) })
            .collect();
        locks.sort_by(|left, right| left.scope.cmp(&right.scope));
        locks
    }

    fn resume(&self, session: &SessionId) -> Result<Joined, SessionError> {
        let peer = self.sessions.get(session).cloned().ok_or(SessionError::UnknownSession)?;
        let replica = self.replicas.get(session).copied().ok_or(SessionError::UnknownSession)?;
        Ok(Joined {
            session: session.clone(),
            peer,
            relay: self.relay.clone(),
            sequence: self.sequence,
            replica,
            resumed: true,
            tail: Vec::new(),
            locks: self.held_locks(session),
        })
    }

    fn open(&mut self, request: &JoinRequest, tail: Vec<Entry>) -> Joined {
        let session = SessionId::new(format!("session-{}-{}", self.generation, self.next_session));
        self.next_session += 1;
        let replica = ReplicaId(self.generation.wrapping_add(self.next_replica));
        self.next_replica += 1;
        let peer = Peer { id: PeerId::new(session.as_str()), display: request.display.clone(), role: request.role, at: None };
        self.sessions.insert(session.clone(), peer.clone());
        self.replicas.insert(session.clone(), replica);
        Joined { session, peer, relay: self.relay.clone(), sequence: self.sequence, replica, resumed: false, tail, locks: Vec::new() }
    }
}

/// One document's relay: an in-memory room over a durable journal.
pub struct Relay {
    document: DocumentId,
    journal: Arc<dyn Journal>,
    state: Mutex<State>,
}

impl Relay {
    /// A relay over a fresh in-memory journal.
    pub fn new(document: DocumentId) -> Self {
        let state = State::empty(document.clone());
        Self::from_parts(document, Arc::new(MemoryJournal::new()), state)
    }

    /// A relay that replays `journal` before accepting anything new. The same
    /// journal passed to a second relay is a restart.
    pub fn with_journal(document: DocumentId, journal: Arc<dyn Journal>) -> Result<Self, RelayError> {
        let encoded = journal.read_all().map_err(RelayError::Journal)?;
        let mut entries = Vec::with_capacity(encoded.len());
        let mut sequence = 0u64;
        for raw in encoded {
            let envelope = Envelope::decode(&raw)?;
            let expected = sequence + 1;
            if envelope.sequence.0 != expected {
                return Err(RelayError::Sequence(envelope.sequence.0));
            }
            sequence = expected;
            entries.push(Entry { sequence: envelope.sequence, body: envelope.body });
        }
        let state = State { sequence: Sequence(sequence), entries, ..State::empty(document.clone()) };
        Ok(Self::from_parts(document, journal, state))
    }

    fn from_parts(document: DocumentId, journal: Arc<dyn Journal>, state: State) -> Self {
        Self { document, journal, state: Mutex::new(state) }
    }

    /// The durable journal, for a restart or a host that owns the bytes.
    pub fn journal(&self) -> Arc<dyn Journal> {
        Arc::clone(&self.journal)
    }

    /// The persistent counter, without joining.
    pub fn sequence(&self) -> Sequence {
        self.lock().sequence
    }

    /// Every accepted envelope, oldest first, for a transport that replays
    /// bytes rather than entries.
    pub fn history(&self) -> Vec<Envelope> {
        self.lock().entries.iter().map(|entry| Envelope::new(entry.sequence, entry.body.clone())).collect()
    }

    /// Move the logical clock; locks expire against it.
    pub fn advance_ms(&self, ms: u64) {
        let mut state = self.lock();
        state.now_ms = state.now_ms.saturating_add(ms);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn check_document(&self, document: &DocumentId) -> Result<(), SessionError> {
        if document == &self.document { Ok(()) } else { Err(SessionError::Absent) }
    }

    fn check_presence_document(&self, document: &DocumentId) -> Result<(), PresenceError> {
        if document == &self.document { Ok(()) } else { Err(PresenceError::Absent) }
    }
}

impl State {
    fn empty(document: DocumentId) -> Self {
        Self {
            relay: RelayId::new(format!("relay:{document}")),
            generation: generation(),
            now_ms: 0,
            next_session: 0,
            next_replica: 0,
            sequence: Sequence(0),
            entries: Vec::new(),
            sessions: HashMap::new(),
            replicas: HashMap::new(),
            locks: HashMap::new(),
            presence: HashMap::new(),
        }
    }
}

impl Session for Relay {
    fn join(&self, document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError> {
        self.check_document(document)?;
        let mut state = self.lock();
        state.purge_locks();
        match &request.resume {
            Join::Session(session) => state.resume(session),
            Join::New => {
                let tail = state.entries.clone();
                Ok(state.open(request, tail))
            }
            Join::After(sequence) => {
                if sequence.0 > state.sequence.0 {
                    return Err(SessionError::SequenceAhead);
                }
                let tail = state.entries.iter().filter(|entry| entry.sequence > *sequence).cloned().collect();
                Ok(state.open(request, tail))
            }
        }
    }

    fn acquire(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        self.check_document(document)?;
        let mut state = self.lock();
        state.require_session(session)?;
        state.purge_locks();
        if let Some(lock) = state.locks.get(scope)
            && lock.session != *session
        {
            return Err(SessionError::Locked { scope: scope.clone(), holder: state.peer_id(&lock.session) });
        }
        let now = state.now_ms;
        state.locks.insert(scope.clone(), LockRecord { session: session.clone(), expires_at_ms: now.saturating_add(ttl_ms) });
        Ok(Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: ttl_ms })
    }

    fn refresh(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        self.check_document(document)?;
        let mut state = self.lock();
        state.require_session(session)?;
        state.purge_locks();
        match state.locks.get(scope) {
            Some(lock) if lock.session == *session => {}
            Some(lock) => return Err(SessionError::Locked { scope: scope.clone(), holder: state.peer_id(&lock.session) }),
            None => return Err(SessionError::LockRequired(scope.clone())),
        }
        let now = state.now_ms;
        state.locks.insert(scope.clone(), LockRecord { session: session.clone(), expires_at_ms: now.saturating_add(ttl_ms) });
        Ok(Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: ttl_ms })
    }

    fn release(&self, document: &DocumentId, session: &SessionId, scope: &Scope) -> Result<(), SessionError> {
        self.check_document(document)?;
        let mut state = self.lock();
        state.require_session(session)?;
        state.purge_locks();
        if let Some(lock) = state.locks.get(scope)
            && lock.session != *session
        {
            return Err(SessionError::Locked { scope: scope.clone(), holder: state.peer_id(&lock.session) });
        }
        state.locks.remove(scope);
        Ok(())
    }

    fn submit(&self, document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError> {
        self.check_document(document)?;
        let mut state = self.lock();
        state.require_session(session)?;
        let role = state.sessions.get(session).map(|peer| peer.role).ok_or(SessionError::UnknownSession)?;
        if role == Role::View {
            return Err(SessionError::ReadOnly);
        }
        if let Body::Command { scope, .. } = &body {
            state.purge_locks();
            match state.locks.get(scope) {
                Some(lock) if lock.session == *session => {}
                Some(lock) => return Err(SessionError::Locked { scope: scope.clone(), holder: state.peer_id(&lock.session) }),
                None => return Err(SessionError::LockRequired(scope.clone())),
            }
        }
        let sequence = Sequence(state.sequence.0.checked_add(1).ok_or_else(|| SessionError::Invalid("sequence is exhausted".to_owned()))?);
        let envelope = Envelope::new(sequence, body);
        let encoded = envelope.encode().map_err(|error| SessionError::Invalid(error.to_string()))?;
        self.journal.append(&encoded).map_err(|error| SessionError::Invalid(format!("journal: {error}")))?;
        state.sequence = sequence;
        state.entries.push(Entry { sequence, body: envelope.body });
        Ok(sequence)
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), SessionError> {
        self.check_document(document)?;
        let mut state = self.lock();
        state.require_session(session)?;
        state.sessions.remove(session);
        state.replicas.remove(session);
        state.presence.remove(session);
        state.locks.retain(|_, lock| lock.session != *session);
        Ok(())
    }
}

impl Presence for Relay {
    fn publish(&self, document: &DocumentId, session: &SessionId, kind: &str, payload: Vec<u8>) -> Result<(), PresenceError> {
        self.check_presence_document(document)?;
        let mut state = self.lock();
        if !state.sessions.contains_key(session) {
            return Err(PresenceError::UnknownSession);
        }
        state.presence.entry(session.clone()).or_default().insert(kind.to_owned(), payload);
        Ok(())
    }

    fn snapshot(&self, document: &DocumentId) -> Result<Vec<PeerPresence>, PresenceError> {
        self.check_presence_document(document)?;
        let state = self.lock();
        let mut out = Vec::new();
        for (session, kinds) in &state.presence {
            let Some(peer) = state.sessions.get(session) else {
                continue;
            };
            for (kind, payload) in kinds {
                out.push(PeerPresence { peer: peer.clone(), kind: kind.clone(), payload: payload.clone() });
            }
        }
        Ok(out)
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), PresenceError> {
        self.check_presence_document(document)?;
        let mut state = self.lock();
        state.presence.remove(session);
        Ok(())
    }
}
