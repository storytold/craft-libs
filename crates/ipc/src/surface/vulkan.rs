//! One shared Vulkan buffer per slot. Each direction registers a distinct
//! allocation, fresh slot and two logical completion counters at zero.
//! On a single native timeline signal ready at `2*g - 1`, done at `2*g` and
//! return `native_value / 2` from the completion callback for generation `g`.
//! The slot retires before `2*g` overflows. Wire values stay in logical units.
//! The native owner verifies the device, allocation and layout before binding,
//! synchronizes access and handles queue-family transfers. The wire format
//! carries neither OS handles nor pixels. Drop the slot on transport or device
//! failure. Use [`crate::bulk`] if a trusted native import is unavailable.

use crate::LinkError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BufferFormat {
    /// Linear RGB (sRGB primaries, D65), premultiplied alpha, four little-endian f32s.
    LinearRgba32fPremul,
}

/// A whole image at byte offset zero, rows top to bottom without padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Buffer {
    pub device_uuid: [u8; 16],
    pub width: u32,
    pub height: u32,
    pub format: BufferFormat,
}

impl Buffer {
    /// Required payload size. Native allocation requirements may be larger.
    pub fn byte_len(self) -> Result<u64, LinkError> {
        if self.device_uuid == [0; 16] || !(1..=16384).contains(&self.width) || !(1..=16384).contains(&self.height) {
            return Err(LinkError::Invalid("invalid Vulkan device UUID or buffer dimensions".into()));
        }
        let bytes = match self.format {
            BufferFormat::LinearRgba32fPremul => 16,
        };
        Ok(u64::from(self.width) * u64::from(self.height) * bytes)
    }
}

/// A request on this link. Ticks are signed 1/254016000000 seconds, never floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameKey {
    pub request: u64,
    pub revision: u64,
    pub tick: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum Message {
    #[serde(rename = "vulkan.bind.v1")]
    Bind { slot: String, buffer: Buffer },
    #[serde(rename = "vulkan.ready.v1")]
    Ready { slot: String, generation: u64, key: FrameKey },
    #[serde(rename = "vulkan.done.v1")]
    Done { slot: String, generation: u64, key: FrameKey },
}

impl Message {
    fn encode(self) -> Result<Value, LinkError> {
        serde_json::to_value(self).map_err(|e| LinkError::Invalid(e.to_string()))
    }

    fn decode(value: &Value) -> Result<Self, LinkError> {
        Self::deserialize(value).map_err(|_| LinkError::Invalid("invalid Vulkan slot message".into()))
    }
}

// A host can use consecutive ready and done values on a single timeline.
fn next(generation: u64) -> Result<u64, LinkError> {
    generation.checked_add(1).filter(|n| *n <= u64::MAX / 2).ok_or(LinkError::Closed)
}

#[derive(PartialEq, Eq)]
enum State {
    Idle,
    Published(FrameKey),
    Retired,
}

/// The producer owns the registered resource until the native owner retires it.
/// An in-flight frame keeps the writer locked even after preview cancellation.
pub struct Producer<R> {
    slot: String,
    resource: R,
    generation: u64,
    state: State,
}

impl<R> Producer<R> {
    /// Bind a locally verified resource to a fresh slot for this direction.
    /// The caller must keep native resources alive until queued work finishes,
    /// even if the transport fails and the slot is dropped.
    pub fn register(resource: R, buffer: Buffer) -> Result<(Self, Value), LinkError> {
        buffer.byte_len()?;
        let slot = crate::random_uuid()?;
        let binding = Message::Bind { slot: slot.clone(), buffer }.encode()?;
        Ok((Self { slot, resource, generation: 0, state: State::Idle }, binding))
    }

    /// Enqueue the write and signal the producer timeline at this generation.
    /// Any failed submission retires the slot.
    pub fn publish(&mut self, key: FrameKey, submit: impl FnOnce(&mut R, u64) -> Result<(), LinkError>) -> Result<Value, LinkError> {
        match self.state {
            State::Retired => return Err(LinkError::Closed),
            State::Published(_) => return Err(LinkError::Busy("shared resource still in use".into())),
            State::Idle => {}
        }
        self.state = State::Retired;
        self.generation = next(self.generation)?;
        submit(&mut self.resource, self.generation)?;
        self.state = State::Published(key);
        Message::Ready { slot: self.slot.clone(), generation: self.generation, key }.encode()
    }

    /// Require both the matching release and the locally observed reader
    /// completion. On NotReady retry with the same reply. If the device query
    /// fails, drop the slot without calling this method.
    pub fn reclaim(&mut self, reply: &Value, completed: impl FnOnce(&R) -> u64) -> Result<(), LinkError> {
        let Message::Done { slot, generation, key } = Message::decode(reply)? else {
            return Err(LinkError::Invalid("expected a Vulkan buffer release".into()));
        };
        if slot != self.slot || generation != self.generation || self.state != State::Published(key) {
            return Err(LinkError::Invalid("stale or foreign shared resource release".into()));
        }
        let value = completed(&self.resource);
        if value < generation {
            return Err(LinkError::NotReady("shared resource reader still running".into()));
        }
        if value != generation {
            self.state = State::Retired;
            return Err(LinkError::Invalid("reader timeline ahead of producer".into()));
        }
        self.state = State::Idle;
        Ok(())
    }
}

/// Reader for a single previously imported Vulkan buffer.
pub struct Consumer<R> {
    slot: String,
    resource: R,
    generation: Option<u64>,
}

impl<R> Consumer<R> {
    /// Compare the locally verified resource with the peer's declaration.
    pub fn register(resource: R, local: Buffer, binding: Value) -> Result<Self, LinkError> {
        local.byte_len()?;
        let Message::Bind { slot, buffer } = Message::decode(&binding)? else {
            return Err(LinkError::Invalid("expected a Vulkan buffer binding".into()));
        };
        if local != buffer || !crate::ids::valid_uuid(&slot) || slot == "00000000-0000-0000-0000-000000000000" {
            return Err(LinkError::Invalid("Vulkan buffer or device mismatch".into()));
        }
        Ok(Self { slot, resource, generation: Some(0) })
    }

    /// Wait on the producer timeline, optionally read, then signal the reader
    /// timeline. A stale key passes None and still requires the wait and signal.
    /// The reply acknowledges submission only.
    pub fn consume(
        &mut self,
        frame: Value,
        expected: FrameKey,
        submit: impl FnOnce(Option<&R>, u64) -> Result<(), LinkError>,
    ) -> Result<Value, LinkError> {
        let Message::Ready { slot, generation, key } = Message::decode(&frame)? else {
            return Err(LinkError::Invalid("expected a Vulkan buffer frame".into()));
        };
        if slot != self.slot || generation != next(self.generation.ok_or(LinkError::Closed)?)? {
            return Err(LinkError::Invalid("stale or foreign shared resource frame".into()));
        }
        // A failed submission may already have queued part of the read.
        // Never allow retries or later frames to touch a retired import.
        self.generation = None;
        submit((key == expected).then_some(&self.resource), generation)?;
        self.generation = Some(generation);

        Message::Done { slot, generation, key }.encode()
    }
}
