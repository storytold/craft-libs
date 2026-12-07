//! Fixed ceilings for what an agent can send and receive over MCP.

use serde_json::Value;

/// Longest request line, bounded before any of it reaches the MCP library.
pub const MAX_REQUEST_BYTES: usize = 1 << 20;
/// Most steps one `command_batch` takes.
pub const MAX_BATCH_STEPS: usize = 256;
/// Longest JSON reply.
pub const MAX_RESPONSE_BYTES: usize = 8 << 20;
/// Largest PNG before base64 expansion (the window tools).
pub const MAX_PNG_BYTES: usize = 5 << 20;
/// Largest requested preview edge (the window tools).
pub const MAX_PREVIEW_SIDE: u32 = 2048;

/// `value` as reply text, or why it is too long to send.
pub fn json_text(value: &Value) -> Result<String, String> {
    let text = value.to_string();
    if text.len() > MAX_RESPONSE_BYTES {
        return Err(format!("response exceeds {MAX_RESPONSE_BYTES} bytes"));
    }
    Ok(text)
}
