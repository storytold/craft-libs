//! What every app needs from a live session, and nothing about who provides it.
//!
//! RFC-0020 puts these contracts beside `craft-cloud`: vendor-neutral traits,
//! backends behind them and a clean absence when none is connected. The session
//! has two models and one sequence: structured commands are ordered and take an
//! opaque scope lock, while `crdt.*` operations are lock-free. Text lives behind
//! [`Texts`], so the engine is replaceable; presence is ephemeral latest-wins;
//! invites are one-time keys; conversations are optional.
//!
//! Nothing here opens a socket or names a provider. [`MockHub`] is the
//! in-process backend for conformance tests and early adapters.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod conversation;
mod ids;
mod invite;
mod mock;
mod presence;
mod session;
mod texts;

pub use conversation::{ConversationError, Conversations, Message};
pub use ids::{ConversationId, DocumentId, ElementId, GrantId, InviteId, PeerId, RelayId, ReplicaId, Scope, Sequence, SessionId, TextId};
pub use invite::{Access, Grant, Invite, InviteError, InviteKey, Invites, OpenOutcome, Preview};
pub use mock::MockHub;
pub use presence::{CAMERA, CURSOR, Peer, PeerPresence, Presence, PresenceError, Role, SELECTION};
pub use session::{Body, Entry, Frame, Join, JoinRequest, Joined, Lock, Session, SessionError};
pub use texts::{OracleFailure, RgaEngine, TextEngine, TextError, TextOp, TextState, Texts, differential};

/// One optional surface of a live deployment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    Session,
    Presence,
    Invites,
    Conversation,
    Texts,
}

/// Everything a connected live backend offers. An app asks
/// [`capability`](Live::capability) before drawing a control; a deployment with
/// no chat or invites shows nothing rather than a button that fails.
pub trait Live: Session + Presence + Invites + Conversations + Texts {
    fn capability(&self, capability: Capability) -> bool;
}

/// The backend an app uses when nobody configured a relay: every call answers
/// "no live backend is connected" and every capability is absent.
pub struct NoLive;

impl Live for NoLive {
    fn capability(&self, _capability: Capability) -> bool {
        false
    }
}

macro_rules! absent {
    ($trait:ident { $($method:ident($($arg:ident: $ty:ty),*) -> $ret:ty, $error:path;)* }) => {
        #[allow(unused_variables)]
        impl $trait for NoLive {
            $(fn $method(&self, $($arg: $ty),*) -> $ret {
                Err($error)
            })*
        }
    };
}

absent!(Session {
    join(document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError>, SessionError::Absent;
    acquire(document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError>, SessionError::Absent;
    refresh(document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError>, SessionError::Absent;
    release(document: &DocumentId, session: &SessionId, scope: &Scope) -> Result<(), SessionError>, SessionError::Absent;
    submit(document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError>, SessionError::Absent;
    leave(document: &DocumentId, session: &SessionId) -> Result<(), SessionError>, SessionError::Absent;
});

absent!(Presence {
    publish(document: &DocumentId, session: &SessionId, kind: &str, payload: Vec<u8>) -> Result<(), PresenceError>, PresenceError::Absent;
    snapshot(document: &DocumentId) -> Result<Vec<PeerPresence>, PresenceError>, PresenceError::Absent;
    leave(document: &DocumentId, session: &SessionId) -> Result<(), PresenceError>, PresenceError::Absent;
});

absent!(Invites {
    mint(document: &DocumentId, access: Access, expires_at_ms: Option<u64>) -> Result<(Invite, InviteKey), InviteError>, InviteError::Absent;
    arrive(key: &InviteKey) -> Result<Preview, InviteError>, InviteError::Absent;
    open(key: &InviteKey, redeemer: &str) -> Result<OpenOutcome, InviteError>, InviteError::Absent;
    revoke(invite: &InviteId) -> Result<(), InviteError>, InviteError::Absent;
    revoke_grant(grant: &GrantId) -> Result<(), InviteError>, InviteError::Absent;
});

impl Conversations for NoLive {}

absent!(Texts {
    create(document: &DocumentId, text: &TextId) -> Result<TextState, TextError>, TextError::Absent;
    apply(document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError>, TextError::Absent;
    state(document: &DocumentId, text: &TextId) -> Result<TextState, TextError>, TextError::Absent;
    text(document: &DocumentId, text: &TextId) -> Result<String, TextError>, TextError::Absent;
});
