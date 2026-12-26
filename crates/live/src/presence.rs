use std::fmt;

use crate::ids::{DocumentId, PeerId, SessionId};

/// What a participant may do. The app enforces it; presence only reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Edit,
    Comment,
    View,
}

/// Somebody else in the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub id: PeerId,
    pub display: String,
    pub role: Role,
    /// Where they are working, when the app can say (a page, a cell).
    pub at: Option<String>,
}

/// One kind of ephemeral state. The app chooses the name; the relay stores the
/// latest value per peer and kind and nothing else.
pub const CURSOR: &str = "cursor";
pub const SELECTION: &str = "selection";
pub const CAMERA: &str = "camera";

/// The latest value of one peer's ephemeral state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerPresence {
    pub peer: Peer,
    pub kind: String,
    pub payload: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PresenceError {
    Absent,
    UnknownSession,
}

impl fmt::Display for PresenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PresenceError::Absent => f.write_str("no live backend is connected"),
            PresenceError::UnknownSession => f.write_str("unknown session"),
        }
    }
}

impl std::error::Error for PresenceError {}

/// Who else is in the document, right now.
///
/// Latest-wins per peer and kind, handed to a joining peer, allowed without
/// edit permission, never persisted and never part of the document. A session
/// whose role is [`Role::View`] can still publish.
pub trait Presence {
    /// Replace this session's value for one kind.
    fn publish(&self, document: &DocumentId, session: &SessionId, kind: &str, payload: Vec<u8>) -> Result<(), PresenceError>;

    /// Everyone's latest values, for a joining or reconnecting peer.
    fn snapshot(&self, document: &DocumentId) -> Result<Vec<PeerPresence>, PresenceError>;

    /// Drop this session's presence. The document and the sequence do not move.
    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), PresenceError>;
}
