//! Private evaluator protocol. A request never contains an executable, shader,
//! file path, native handle, or pixels. Both ends validate the echoed identity.
use crate::{BufferEffect, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{BufRead, Read, Write};

const VERSION: u32 = 1;
const LIMIT: usize = 8192;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hello {
    version: u32,
    pid: u32,
    extent: [u32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    digest: Option<[u8; 32]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub id: u64,
    pub tick: i64,
    pub revision: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    request: Request,
    stack: Vec<BufferEffect>,
}

impl Reply {
    fn validate(&self) -> Result<()> {
        if self.stack.len() > 12 {
            return Err("unsupported composition depth".into());
        }
        for op in &self.stack {
            let valid = match op {
                BufferEffect::InvertRgb { mix } => (0.0..=1.0).contains(mix),
                BufferEffect::BrightnessContrast { brightness, contrast, .. } => {
                    (-150.0..=150.0).contains(brightness) && (-100.0..=100.0).contains(contrast)
                }
            };
            if !valid {
                return Err("unsupported composition parameter".into());
            }
        }
        Ok(())
    }
}

fn send(w: &mut impl Write, msg: &impl Serialize) -> Result<usize> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    if line.len() > LIMIT {
        return Err("oversized parameter message".into());
    }
    w.write_all(&line)?;
    w.flush()?;
    Ok(line.len())
}

fn read<T: DeserializeOwned>(r: &mut impl BufRead) -> Result<Option<(T, usize)>> {
    let mut line = Vec::new();
    if r.take(LIMIT as u64).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    if !line.ends_with(b"\n") {
        return Err("truncated or oversized parameter message".into());
    }
    Ok(Some((serde_json::from_slice(&line)?, line.len())))
}

#[cfg(feature = "host")]
pub(super) fn connect(r: &mut impl BufRead, pid: u32, expected: Option<[u8; 32]>) -> Result<([u32; 2], usize)> {
    let (hello, bytes) = read::<Hello>(r)?.ok_or("evaluator closed during setup")?;
    if hello.pid != pid || hello.version != VERSION {
        return Err("incompatible evaluator".into());
    }
    if expected.is_some() && hello.digest != expected {
        return Err("evaluator did not load the requested project snapshot".into());
    }
    Ok((hello.extent, bytes))
}

#[cfg(feature = "host")]
pub(super) fn evaluate(r: &mut impl BufRead, w: &mut impl Write, request: Request) -> Result<(Vec<BufferEffect>, usize, usize)> {
    let sent = send(w, &request)?;
    let (reply, received) = read::<Reply>(r)?.ok_or("evaluator closed before reply")?;
    if reply.request != request {
        return Err("mismatched composition reply".into());
    }
    reply.validate()?;
    Ok((reply.stack, sent, received))
}

/// Evaluate a fixed project on private pipes. Reload and validate it on a
/// revision change. Any unsupported edit closes this session before rendering.
pub fn serve(extent: [u32; 2], evaluate: impl FnMut(i64, u64) -> Result<Vec<BufferEffect>>) -> Result<()> {
    serve_project(extent, None, evaluate)
}

/// Announce the SHA-256 digest of the bytes actually parsed for this session.
/// Keep evaluating that immutable document. The host can require an exact match.
pub fn serve_verified(extent: [u32; 2], digest: [u8; 32], evaluate: impl FnMut(i64, u64) -> Result<Vec<BufferEffect>>) -> Result<()> {
    serve_project(extent, Some(digest), evaluate)
}

fn serve_project(extent: [u32; 2], digest: Option<[u8; 32]>, mut evaluate: impl FnMut(i64, u64) -> Result<Vec<BufferEffect>>) -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    send(&mut output, &Hello { version: VERSION, pid: std::process::id(), extent, digest })?;
    let mut last = 0;
    while let Some((request, _)) = read::<Request>(&mut input)? {
        if request.id <= last {
            return Err("stale evaluation request".into());
        }
        last = request.id;
        let reply = Reply { request, stack: evaluate(request.tick, request.revision)? };
        reply.validate()?;
        send(&mut output, &reply)?;
    }
    Ok(())
}

#[cfg(all(test, feature = "host"))]
mod tests {
    use super::*;
    #[test]
    fn verified_exports_require_a_matching_digest_but_preview_accepts_legacy_hello() {
        let expected = [17; 32];
        let connect_to = |digest, required| {
            let mut line = Vec::new();
            send(&mut line, &Hello { version: VERSION, pid: 7, extent: [8, 8], digest }).unwrap();
            connect(&mut line.as_slice(), 7, required)
        };
        assert!(connect_to(None, None).is_ok());
        assert!(connect_to(Some(expected), None).is_ok());
        assert!(connect_to(None, Some(expected)).is_err());
        assert!(connect_to(Some([42; 32]), Some(expected)).is_err());
        assert!(connect_to(Some(expected), Some(expected)).is_ok());
    }

    #[test]
    fn rejects_wrong_edit_and_untrusted_control_data() {
        let key = Request { id: 12, tick: -4, revision: 23 };
        let call = |request, stack| {
            let mut line = Vec::new();
            send(&mut line, &Reply { request, stack }).unwrap();
            evaluate(&mut line.as_slice(), &mut Vec::new(), key)
        };
        let op = BufferEffect::InvertRgb { mix: 0.6 };
        assert!(call(key, vec![op]).is_ok());
        assert!(call(Request { revision: 22, ..key }, vec![op]).is_err());
        assert!(call(Request { tick: 0, ..key }, vec![op]).is_err());
        assert!(call(Request { id: 1, ..key }, vec![op]).is_err());
        assert!(call(key, vec![op; 13]).is_err());
        assert!(call(key, vec![BufferEffect::InvertRgb { mix: 1.5 }]).is_err());
        assert!(read::<Request>(&mut b"{\"id\":1,\"revision\":1,\"tick\":2,\"shader\":\"x\"}\n".as_slice()).is_err());
        assert!(read::<Request>(&mut [b' '; LIMIT].as_slice()).is_err());
    }

    #[test]
    fn rejects_pixel_payloads_and_legacy_layer_instructions() {
        for key in ["layers", "pixels"] {
            let reply = serde_json::json!({"request":{"id":42,"tick":-4,"revision":7},"stack":[], key:[]});
            let mut line = Vec::new();
            send(&mut line, &reply).unwrap();
            assert!(read::<Reply>(&mut line.as_slice()).is_err());
        }
    }
}
