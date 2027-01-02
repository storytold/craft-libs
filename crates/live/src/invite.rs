use std::fmt;

use crate::ids::{DocumentId, GrantId, InviteId};

/// What an invite grants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    View,
    Comment,
    Edit,
}

/// An invite as the inviter and the server see it. Carries no secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub id: InviteId,
    pub document: DocumentId,
    pub access: Access,
    /// Milliseconds since the Unix epoch, if the invite expires.
    pub expires_at_ms: Option<u64>,
}

/// The one-time secret. Opening the link previews it; only [`Invites::open`]
/// consumes it. `Debug` redacts it, so it cannot reach a log through a struct.
#[derive(Clone, PartialEq, Eq)]
pub struct InviteKey(String);

impl InviteKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for InviteKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InviteKey(<redacted>)")
    }
}

/// What a link shows before anyone redeems it. Never consumes the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub document: DocumentId,
    pub access: Access,
    pub expires_at_ms: Option<u64>,
    /// False for a redeemed, revoked or expired invite; the link still previews
    /// the document instead of becoming a dead end.
    pub redeemable: bool,
}

/// One redemption.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub id: GrantId,
    pub invite: InviteId,
    pub document: DocumentId,
    pub access: Access,
    pub redeemer: String,
}

/// The answer to a redemption. A retry by the same redeemer returns the same
/// grant as [`OpenOutcome::Replayed`], never a second one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenOutcome {
    Granted(Grant),
    Replayed(Grant),
}

#[derive(Debug, PartialEq, Eq)]
pub enum InviteError {
    Absent,
    Unknown,
    Expired,
    Revoked,
    AlreadyRedeemed,
    UnknownInviteOrGrant,
}

impl fmt::Display for InviteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InviteError::Absent => f.write_str("no live backend is connected"),
            InviteError::Unknown => f.write_str("no invite has this key"),
            InviteError::Expired => f.write_str("the invite has expired"),
            InviteError::Revoked => f.write_str("the invite was revoked"),
            InviteError::AlreadyRedeemed => f.write_str("the invite was already redeemed by somebody else"),
            InviteError::UnknownInviteOrGrant => f.write_str("no such invite or grant"),
        }
    }
}

impl std::error::Error for InviteError {}

/// One-time-key sharing.
///
/// Redemption is atomic: concurrent redeemers resolve to exactly one winner.
/// Previewing never consumes. A retry after a lost response is idempotent for
/// the same redeemer. Revoking an unredeemed invite kills its key; revoking an
/// invite does not end access already granted, which is its own operation.
pub trait Invites {
    fn mint(&self, document: &DocumentId, access: Access, expires_at_ms: Option<u64>) -> Result<(Invite, InviteKey), InviteError>;

    fn arrive(&self, key: &InviteKey) -> Result<Preview, InviteError>;

    fn open(&self, key: &InviteKey, redeemer: &str) -> Result<OpenOutcome, InviteError>;

    /// Kill an unredeemed key. Grants already issued survive.
    fn revoke(&self, invite: &InviteId) -> Result<(), InviteError>;

    /// End access granted through an invite.
    fn revoke_grant(&self, grant: &GrantId) -> Result<(), InviteError>;
}
