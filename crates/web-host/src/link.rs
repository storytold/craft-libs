//! App-neutral envelopes and links between two windows of the same app.

/// The state of a link to a second window of the same app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkState {
    /// The link is closed.
    Closed,
    /// The second window is opening and has not completed its ready handshake.
    Opening,
    /// The second window has completed its ready handshake.
    Open,
    /// The browser blocked the second window.
    Blocked,
}

/// A failure to open a second window or send app text through its link.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkError {
    /// The browser blocked the second window.
    Blocked,
    /// The link is closed.
    Closed,
    /// The payload exceeds the link's size limit.
    TooLarge,
    /// The browser reported a failure.
    Failed(String),
}

/// Bounds on the app text received, sent and queued by a second-window link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkLimits {
    /// The maximum number of bytes in an incoming payload.
    pub max_in: usize,
    /// The maximum number of bytes in an outgoing payload.
    pub max_out: usize,
    /// The maximum number of incoming payloads queued for the app.
    pub max_queued: usize,
}

impl Default for LinkLimits {
    fn default() -> Self {
        Self { max_in: 1024 * 1024, max_out: 1024 * 1024, max_queued: 64 }
    }
}

/// An object-safe link carrying app text to a second window of the same app.
pub trait WindowLink {
    /// Opens the second window, reporting when the browser blocks it.
    fn open(&mut self) -> Result<(), LinkError>;

    /// Reports the current state of the link.
    fn state(&self) -> LinkState;

    /// Sends app text within the link's outgoing size limit.
    fn post(&mut self, payload: &str) -> Result<(), LinkError>;

    /// Takes the app text queued from the other window.
    /// A second call in the same frame sees only messages received since the first call.
    fn take(&mut self) -> Vec<String>;

    /// Takes the ready flag set by every accepted peer handshake, including reloads.
    /// The peer that posts ready always returns false.
    fn take_ready(&mut self) -> bool;

    /// Closes the link to the second window.
    fn close(&mut self);
}

/// The URL fragment prefix identifying a second window's link token.
pub const ROLE_PREFIX: &str = "#craft-link=";

/// Reads the second-window token from a URL fragment, rejecting absent or invalid tokens.
pub fn role_token(hash: &str) -> Option<&str> {
    let token = hash.strip_prefix(ROLE_PREFIX)?;
    (!token.is_empty() && token.len() < 128).then_some(token)
}

/// An app-text or ready envelope carried by a second-window link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Envelope<'a> {
    /// The token shared by the two windows.
    pub token: &'a str,
    /// Whether the envelope carries a ready handshake or app text.
    pub kind: EnvelopeKind,
    /// The app text, when the envelope carries a message.
    pub payload: Option<&'a str>,
}

/// The ready handshake or app-text kind of a link envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvelopeKind {
    /// The peer is ready, including after a reload.
    Ready,
    /// The envelope carries app text.
    Message,
}

impl EnvelopeKind {
    /// The kind field used by both envelope writers and readers.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Message => "message",
        }
    }
}

impl Envelope<'_> {
    /// Checks a received envelope's app message type, token, kind and payload limit.
    /// Only accepted ready envelopes set the link's ready flag.
    pub fn accept(
        app: &str,
        token: &str,
        limits: &LinkLimits,
        message_type: &str,
        sent_token: &str,
        kind: &str,
        payload: Option<&str>,
    ) -> Option<EnvelopeKind> {
        if message_type != crate::message_type(app, "link") || sent_token != token {
            return None;
        }
        if kind == EnvelopeKind::Ready.as_str() {
            Some(EnvelopeKind::Ready)
        } else if kind == EnvelopeKind::Message.as_str() && payload.is_some_and(|text| text.len() <= limits.max_in) {
            Some(EnvelopeKind::Message)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Envelope, EnvelopeKind, LinkLimits, ROLE_PREFIX, role_token};

    #[test]
    fn a_message_from_another_app_token_or_kind_or_over_the_limit_is_dropped() {
        let app = "link-boundary-test";
        let token = "session-token";
        let payload = "é";
        let limits = LinkLimits { max_in: payload.len(), ..LinkLimits::default() };
        let message_type = crate::message_type(app, "link");
        let accept = |message_type: &str, sent_token: &str, kind: &str, payload: Option<&str>| {
            Envelope::accept(app, token, &limits, message_type, sent_token, kind, payload)
        };
        assert_eq!(accept(&message_type, token, "message", Some(payload)), Some(EnvelopeKind::Message));
        assert!(accept(&crate::message_type("another-app", "link"), token, "message", Some(payload)).is_none());
        assert!(accept(&message_type, "another-token", "message", Some(payload)).is_none());
        assert!(accept(&message_type, token, "unknown-kind", Some(payload)).is_none());
        assert!(accept(&message_type, token, "message", None).is_none());
        assert!(accept(&message_type, token, "message", Some(&format!("{payload}x"))).is_none());
        assert_eq!(accept(&message_type, token, "ready", None), Some(EnvelopeKind::Ready));
        assert_eq!(accept(&message_type, token, "ready", Some(payload)), Some(EnvelopeKind::Ready));
        assert!(accept(&message_type, "another-token", "ready", None).is_none());

        assert_eq!(role_token(&format!("{ROLE_PREFIX}{token}")), Some(token));
        assert!(role_token(ROLE_PREFIX).is_none());
        assert!(role_token("").is_none());
        assert!(role_token(token).is_none());
        let longest = "t".repeat(127);
        assert_eq!(role_token(&format!("{ROLE_PREFIX}{longest}")), Some(longest.as_str()));
        assert!(role_token(&format!("{ROLE_PREFIX}{longest}t")).is_none());
    }
}
