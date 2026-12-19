use std::fmt;

use crate::ids::{DocumentId, PeerId, RelayId, ReplicaId, Scope, Sequence, SessionId};
use crate::presence::{Peer, Role};

/// Bytes the relay never reads. `Debug` prints only the length, so a frame
/// cannot leak into a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame(Vec<u8>);

impl Frame {
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Frame({} bytes)", self.0.len())
    }
}

/// What a session asks the relay to sequence. The relay parses the envelope,
/// never the payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// A non-commuting command, submitted under a held scope lock.
    Command { scope: Scope, payload: Vec<u8> },
    /// A lock-free text operation. `kind` is the app's, not the relay's.
    Crdt { kind: String, payload: Vec<u8> },
    /// Bytes passed through unparsed.
    Frame(Frame),
}

/// One sequenced operation, as a joining peer receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub sequence: Sequence,
    pub body: Body,
}

/// A scope lock the relay holds for a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock {
    pub scope: Scope,
    pub session: SessionId,
    pub expires_in_ms: u64,
}

/// Why a session wants to join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Join {
    /// A new connection with no state of its own.
    New,
    /// A connection with state up to this sequence, asking for the tail.
    After(Sequence),
    /// A reconnecting peer, keyed on its session rather than a socket.
    Session(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRequest {
    pub display: String,
    pub role: Role,
    pub resume: Join,
}

/// The relay's answer to a join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    pub session: SessionId,
    pub peer: Peer,
    pub relay: RelayId,
    /// The persistent counter after the last acknowledged operation.
    pub sequence: Sequence,
    /// Granted by the relay, never self-assigned.
    pub replica: ReplicaId,
    pub resumed: bool,
    /// Operations after the caller's state, oldest first.
    pub tail: Vec<Entry>,
    /// Locks currently held for this session.
    pub locks: Vec<Lock>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionError {
    Absent,
    UnknownSession,
    SequenceAhead,
    Locked { scope: Scope, holder: PeerId },
    LockRequired(Scope),
    ReadOnly,
    Invalid(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Absent => f.write_str("no live backend is connected"),
            SessionError::UnknownSession => f.write_str("unknown session"),
            SessionError::SequenceAhead => f.write_str("the requested sequence is ahead of the relay's persistent counter"),
            SessionError::Locked { scope, holder } => write!(f, "scope {scope} is locked by {holder}"),
            SessionError::LockRequired(scope) => {
                write!(f, "command in scope {scope} needs that scope locked by this session first")
            }
            SessionError::ReadOnly => f.write_str("this connection may watch but not write"),
            SessionError::Invalid(message) => write!(f, "invalid request: {message}"),
        }
    }
}

impl std::error::Error for SessionError {}

/// Ordered submission with opaque scope locks, and a lock-free CRDT path. One
/// relay serves one document; an acknowledgment means the operation is durable
/// against the persistent counter, which a reconnect reads instead of zero.
pub trait Session {
    fn join(&self, document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError>;

    fn acquire(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError>;

    fn refresh(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError>;

    fn release(&self, document: &DocumentId, session: &SessionId, scope: &Scope) -> Result<(), SessionError>;

    /// Submit one operation; the answer is its durable sequence position.
    fn submit(&self, document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError>;

    /// Drop the connection: presence and locks go, the sequence stays.
    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), SessionError>;
}
