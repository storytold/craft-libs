//! Tool calls that go to the open window: the command layer through `engine.execute` and `engine.commands`, and the
//! window tools (`ui.inspect`, `ui.screenshot`, any control method).

use base64::Engine as _;
use rmcp::model::{CallToolResult, ContentBlock as Content};
use serde_json::{Value, json};

use super::{fail, ok_json, path_tool, refused};
use crate::bridge::Bridge;
use crate::budgets::{MAX_BATCH_STEPS, MAX_PNG_BYTES, MAX_PREVIEW_SIDE};
use crate::error::{Code, CommandError};

/// Pixels a decoded screenshot may hold (a compressed reply's byte limit does not bound its decoded size).
const MAX_DECODED_BYTES: usize = 64 << 20;

/// One command in the window: its JSON result, or the refusal text as the window gave it. With `gated`, the commands
/// that take a path are refused with `use-tool`, as on the headless route.
async fn execute(window: &Bridge, id: &str, params: Value, gated: bool) -> Result<Value, Value> {
    if gated && let Some(tool) = path_tool(id) {
        return Err(CommandError::new(Code::UseTool).next(tool).detail(id).to_json());
    }
    window.call("engine.execute", json!({ "command": id, "params": params })).await.map_err(|text| {
        // The window answers a refusal as the command layer's JSON; anything else is a transport or method failure.
        serde_json::from_str::<Value>(&text).ok().filter(Value::is_object).unwrap_or_else(|| json!({ "error": text }))
    })
}

/// `command_run`, `theme_inspect` and the file tools on the window route.
pub(super) async fn command(window: &Bridge, id: &str, params: Value, gated: bool) -> CallToolResult {
    match execute(window, id, params, gated).await {
        Ok(value) => ok_json(&value),
        Err(error) => fail(error),
    }
}

/// `command_batch` on the window route: in order, same result shape as the command layer's `run_batch`.
pub(super) async fn batch(window: &Bridge, steps: Vec<(String, Value)>, stop_on_error: bool) -> CallToolResult {
    if steps.len() > MAX_BATCH_STEPS {
        return refused(&CommandError::invalid("steps").next("command_batch"));
    }
    let (mut completed, mut failed, mut results) = (0usize, 0usize, Vec::new());
    for (id, params) in steps {
        match execute(window, &id, params, true).await {
            Ok(result) => {
                completed += 1;
                results.push(json!({ "id": id, "result": result }));
            }
            Err(error) => {
                failed += 1;
                results.push(json!({ "id": id, "error": error }));
                if stop_on_error {
                    break;
                }
            }
        }
    }
    ok_json(&json!({ "completed": completed, "failed": failed, "results": results }))
}

/// One control method on the window: its JSON result, or the window's error text.
pub(super) async fn command_call(window: &Bridge, method: &str, params: Value) -> CallToolResult {
    match window.call(method, params).await {
        Ok(value) => ok_json(&value),
        Err(error) => fail(error),
    }
}

/// The window's command rows (`engine.commands`), a bare array or `{commands: [...]}`.
pub(super) async fn command_rows(window: &Bridge) -> Result<Vec<Value>, String> {
    let mut reply = window.call("engine.commands", json!({})).await?;
    Ok(match reply {
        Value::Array(rows) => rows,
        _ => reply.get_mut("commands").and_then(Value::as_array_mut).map(std::mem::take).unwrap_or_default(),
    })
}

/// `ui_screenshot`: the window's PNG, downscaled to `max_side` when given.
pub(super) async fn screenshot(window: &Bridge, max_side: Option<u32>) -> CallToolResult {
    if max_side.is_some_and(|side| side > MAX_PREVIEW_SIDE) {
        return fail(format!("max_side exceeds {MAX_PREVIEW_SIDE} pixels"));
    }
    let reply = match window.call("ui.screenshot", json!({})).await {
        Ok(reply) => reply,
        Err(error) => return fail(error),
    };
    let Some(encoded) = reply.get("base64").and_then(Value::as_str) else { return fail("the window's screenshot had no PNG data") };
    let bytes = match base64::engine::general_purpose::STANDARD.decode(encoded) {
        Ok(bytes) => bytes,
        Err(error) => return fail(format!("screenshot data: {error}")),
    };
    let bytes = match downscale(&bytes, max_side.unwrap_or(0)) {
        Ok(Some(small)) => small,
        Ok(None) => bytes,
        Err(error) => return fail(error),
    };
    if bytes.len() > MAX_PNG_BYTES {
        return fail(format!("screenshot exceeds {MAX_PNG_BYTES} bytes; pass a smaller max_side"));
    }
    let image = Content::image(base64::engine::general_purpose::STANDARD.encode(&bytes), "image/png");
    CallToolResult::success(vec![image, Content::text("screenshot of the ThemeCraft window")])
}

/// The PNG scaled so its longest side is `max_side` (nearest neighbour), or `None` when it already fits or `max_side`
/// is 0.
fn downscale(bytes: &[u8], max_side: u32) -> Result<Option<Vec<u8>>, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: MAX_DECODED_BYTES });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    if max_side == 0 || w.max(h) <= max_side {
        return Ok(None);
    }
    let channels = info.color_type.samples();
    let scale = max_side as f32 / w.max(h) as f32;
    let (nw, nh) = (((w as f32 * scale) as u32).max(1), ((h as f32 * scale) as u32).max(1));
    let mut out = Vec::with_capacity((nw * nh) as usize * channels);
    for y in 0..nh {
        let sy = (((y as f32 + 0.5) / scale) as u32).min(h - 1);
        for x in 0..nw {
            let sx = (((x as f32 + 0.5) / scale) as u32).min(w - 1);
            let at = (sy * w + sx) as usize * channels;
            out.extend_from_slice(&buffer[at..at + channels]);
        }
    }
    let mut png_bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut png_bytes, nw, nh);
    encoder.set_color(info.color_type);
    encoder.set_depth(info.bit_depth);
    encoder.write_header().and_then(|mut writer| writer.write_image_data(&out)).map_err(|e| e.to_string())?;
    Ok(Some(png_bytes))
}
