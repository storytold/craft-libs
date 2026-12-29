//! Recovers malformed JSON lines before valid messages reach rmcp.

use rmcp::ServiceExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::{ServeError, ThemecraftMcp};
use crate::budgets::MAX_REQUEST_BYTES;

/// Reads a complete request line before any of its bytes can reach rmcp. `lines()` buffers without a limit, and
/// forwarding partial input would let a valid JSON prefix run at EOF after an oversized suffix is refused.
async fn bounded_line<R: tokio::io::AsyncRead + Unpin>(source: &mut BufReader<R>, maximum: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    loop {
        let available = source.fill_buf().await?;
        if available.is_empty() {
            return Ok(if bytes.is_empty() { None } else { Some(bytes) });
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let length = newline.map_or(available.len(), |at| at + 1);
        if length > maximum.saturating_sub(bytes.len()) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("request exceeds {maximum} bytes")));
        }
        bytes.extend_from_slice(&available[..length]);
        source.consume(length);
        if newline.is_some() {
            bytes.pop();
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            return Ok(Some(bytes));
        }
    }
}

impl ThemecraftMcp {
    /// Serves a JSON-lines stream. A malformed line gets -32700 with a null id and the next line is still handled;
    /// a line over the request limit ends the session. One writer serializes parse errors and replies.
    pub async fn serve_io(
        self,
        input: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        output: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
    ) -> Result<(), ServeError> {
        let (mut to_service, service_in) = tokio::io::duplex(1 << 20);
        let (service_out, from_service) = tokio::io::duplex(1 << 20);
        let (errors, mut error_rx) = tokio::sync::mpsc::channel::<String>(16);
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(input);
            while let Some(line) = bounded_line(&mut lines, MAX_REQUEST_BYTES).await? {
                if std::str::from_utf8(&line).is_ok_and(|text| text.trim().is_empty()) {
                    continue;
                }
                // Bytes that are not UTF-8 are malformed JSON too: same reply, session goes on.
                match serde_json::from_slice::<Value>(&line) {
                    Ok(_) => {
                        to_service.write_all(&line).await?;
                        to_service.write_all(b"\n").await?;
                    }
                    Err(e) => {
                        let reply = json!({"jsonrpc":"2.0", "id":null, "error":{"code":-32700, "message":format!("parse error: {e}")}});
                        if errors.send(reply.to_string()).await.is_err() {
                            break;
                        }
                    }
                }
            }
            to_service.shutdown().await
        });
        let writer = tokio::spawn(async move {
            let mut output = output;
            let mut replies = BufReader::new(from_service).lines();
            loop {
                let line = tokio::select! {
                    biased;
                    Some(error) = error_rx.recv() => error,
                    reply = replies.next_line() => match reply? { Some(line) => line, None => break },
                };
                output.write_all(format!("{line}\n").as_bytes()).await?;
                output.flush().await?;
            }
            Ok::<_, std::io::Error>(())
        });
        let result = match self.serve((service_in, service_out)).await {
            Ok(running) => running.waiting().await.map(|_| ()).map_err(|e| ServeError::Other(e.to_string())),
            Err(e) => Err(ServeError::Other(format!("MCP init: {e}"))),
        };
        reader.abort();
        match reader.await {
            Ok(r) => r.map_err(|e| ServeError::Io(e.to_string()))?,
            Err(e) if !e.is_cancelled() => return Err(ServeError::Other(e.to_string())),
            Err(_) => {}
        }
        writer.await.map_err(|e| ServeError::Other(e.to_string()))?.map_err(|e| ServeError::Io(e.to_string()))?;
        result
    }
}
