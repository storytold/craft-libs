//! A streaming safetensors reader for large models.
//!
//! `VarBuilder::from_buffered_safetensors` keeps the whole file in memory while it copies each
//! tensor out, so a 2.5 GB model peaks at 5 GB. This reads the header, then each tensor's bytes
//! straight from the file in offset order while hashing every byte in one pass, so the peak is
//! the model plus one tensor and every byte entering a tensor is verified against the manifest.
//!
//! Format (Hugging Face safetensors): an 8-byte little-endian header length, a JSON object mapping
//! tensor names to `{dtype, shape, data_offsets: [begin, end]}` (offsets into the data that follows
//! the header), an optional `__metadata__` entry, then the tensor data. Every number in the header
//! is checked against the file before it is used.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use candle_core::{DType, Device, Tensor};
use sha2::{Digest, Sha256};

use crate::manifest::{ModelFile, VerifyError};
use crate::transcribe::SpeechError;

/// Largest header accepted (the real ones are a few hundred kB).
const MAX_HEADER: u64 = 64 << 20;

/// Why a verified safetensors load failed.
#[derive(Debug)]
pub(crate) enum LoadError {
    /// The file is missing, changed, or does not match its manifest size or SHA-256.
    Verify(VerifyError),
    /// The file matches its manifest (or no manifest check was requested) but is not a valid
    /// safetensors archive or could not be allocated.
    Model(SpeechError),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Verify(error) => write!(f, "{error}"),
            LoadError::Model(error) => write!(f, "{error}"),
        }
    }
}

fn model_err(path: &Path, what: impl std::fmt::Display) -> LoadError {
    LoadError::Model(SpeechError::Model(format!("{}: {what}", path.display())))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn alloc_bytes(len: usize, path: &Path, what: &str) -> Result<Vec<u8>, LoadError> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|error| model_err(path, format!("not enough memory for {what} ({len} bytes): {error}")))?;
    buf.resize(len, 0);
    Ok(buf)
}

/// Finish hashing the rest of `file` when a verified load rejected the header, so a corrupted file
/// (wrong SHA-256) is reported as [`LoadError::Verify`] rather than a parse error.
fn check_remaining_hash(file: &mut std::fs::File, hasher: &mut Sha256, bytes_read: u64, expected: &ModelFile) -> Result<(), VerifyError> {
    let mut total = bytes_read;
    let mut scratch = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut scratch).map_err(|error| VerifyError::Io { name: expected.name.clone(), problem: error.to_string() })?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > expected.bytes {
            return Err(VerifyError::Changed { name: expected.name.clone() });
        }
        hasher.update(scratch.get(..read).unwrap_or_default());
    }
    if total != expected.bytes {
        return Err(VerifyError::Changed { name: expected.name.clone() });
    }
    if !hex(&hasher.clone().finalize()).eq_ignore_ascii_case(&expected.sha256) {
        return Err(VerifyError::Hash { name: expected.name.clone() });
    }
    Ok(())
}

/// Stream every `F32` tensor of `path` onto `device` while verifying the exact file length and
/// SHA-256 against `expected` in a single sequential pass. Non-`F32` tensors (such as batch-norm
/// step counters) are hashed and skipped.
pub(crate) fn load_f32_verified(path: &Path, expected: &ModelFile, device: &Device) -> Result<HashMap<String, Tensor>, LoadError> {
    load_f32_inner(path, Some(expected), device)
}

/// Load every `F32` tensor of `path` onto `device` without a manifest check (used by unit tests).
#[cfg(test)]
pub(crate) fn load_f32(path: &Path, device: &Device) -> Result<HashMap<String, Tensor>, SpeechError> {
    load_f32_inner(path, None, device).map_err(|error| match error {
        LoadError::Model(e) => e,
        LoadError::Verify(e) => SpeechError::Model(e.to_string()),
    })
}

struct TensorEntry {
    name: String,
    shape: Vec<usize>,
    begin: u64,
    end: u64,
    bytes: usize,
}

fn read_exact_hashed(
    file: &mut std::fs::File,
    hasher: &mut Option<Sha256>,
    bytes_read: &mut u64,
    buf: &mut [u8],
    path: &Path,
    expected: Option<&ModelFile>,
) -> Result<(), LoadError> {
    file.read_exact(buf).map_err(|error| match expected {
        Some(manifest_file) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
            LoadError::Verify(VerifyError::Changed { name: manifest_file.name.clone() })
        }
        Some(manifest_file) => LoadError::Verify(VerifyError::Io { name: manifest_file.name.clone(), problem: error.to_string() }),
        None => model_err(path, error),
    })?;
    if let Some(h) = hasher.as_mut() {
        h.update(&*buf);
    }
    *bytes_read = bytes_read.saturating_add(buf.len() as u64);
    Ok(())
}

fn skip_hashed(
    file: &mut std::fs::File,
    hasher: &mut Option<Sha256>,
    bytes_read: &mut u64,
    mut remaining: u64,
    path: &Path,
    expected: Option<&ModelFile>,
) -> Result<(), LoadError> {
    let mut scratch = [0u8; 64 * 1024];
    while remaining > 0 {
        let take = (remaining as usize).min(scratch.len());
        read_exact_hashed(file, hasher, bytes_read, &mut scratch[..take], path, expected)?;
        remaining -= take as u64;
    }
    Ok(())
}

fn parse_header(path: &Path, header_bytes: &[u8], data_len: u64) -> Result<Vec<TensorEntry>, LoadError> {
    let header: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(header_bytes).map_err(|e| model_err(path, e))?;
    let mut entries = Vec::with_capacity(header.len());
    for (name, v) in &header {
        if name == "__metadata__" || v["dtype"].as_str() != Some("F32") {
            continue;
        }
        let shape: Vec<usize> = v["shape"]
            .as_array()
            .ok_or_else(|| model_err(path, format!("{name}: no shape")))?
            .iter()
            .map(|d| d.as_u64().and_then(|d| usize::try_from(d).ok()).ok_or_else(|| model_err(path, format!("{name}: bad shape"))))
            .collect::<Result<_, _>>()?;
        let offs = v["data_offsets"].as_array().ok_or_else(|| model_err(path, format!("{name}: no data_offsets")))?;
        let (Some(begin), Some(end)) = (offs.first().and_then(|x| x.as_u64()), offs.get(1).and_then(|x| x.as_u64())) else {
            return Err(model_err(path, format!("{name}: bad data_offsets")));
        };
        let elems = shape.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).ok_or_else(|| model_err(path, format!("{name}: shape overflows")))?;
        let bytes = elems.checked_mul(4).ok_or_else(|| model_err(path, format!("{name}: shape overflows")))?;
        if end < begin || end > data_len || (end - begin) != bytes as u64 {
            return Err(model_err(path, format!("{name}: data_offsets {begin}..{end} do not fit shape {shape:?}")));
        }
        entries.push(TensorEntry { name: name.clone(), shape, begin, end, bytes });
    }
    entries.sort_unstable_by_key(|entry| (entry.begin, entry.end));
    let mut cursor = 0u64;
    for entry in &entries {
        if entry.begin < cursor {
            return Err(model_err(path, format!("{}: overlapping data_offsets", entry.name)));
        }
        cursor = entry.end;
    }
    Ok(entries)
}

fn load_f32_inner(path: &Path, expected: Option<&ModelFile>, device: &Device) -> Result<HashMap<String, Tensor>, LoadError> {
    let mut f = std::fs::File::open(path).map_err(|e| match expected {
        Some(file) if e.kind() == std::io::ErrorKind::NotFound => LoadError::Verify(VerifyError::Missing { name: file.name.clone() }),
        Some(file) => LoadError::Verify(VerifyError::Io { name: file.name.clone(), problem: e.to_string() }),
        None => model_err(path, e),
    })?;
    let meta = f.metadata().map_err(|e| match expected {
        Some(file) => LoadError::Verify(VerifyError::Io { name: file.name.clone(), problem: e.to_string() }),
        None => model_err(path, e),
    })?;
    if !meta.is_file() {
        return Err(match expected {
            Some(file) => LoadError::Verify(VerifyError::NotAFile { name: file.name.clone() }),
            None => model_err(path, "not a regular file"),
        });
    }
    let file_len = meta.len();
    if let Some(file) = expected
        && file_len != file.bytes
    {
        return Err(LoadError::Verify(VerifyError::Size { name: file.name.clone(), expected: file.bytes, got: file_len }));
    }

    let mut hasher = expected.map(|_| Sha256::new());
    let mut bytes_read = 0u64;

    let fail_or_verify = |err: LoadError, f: &mut std::fs::File, hasher: &mut Option<Sha256>, bytes_read: u64| -> LoadError {
        if let (Some(file), Some(h)) = (expected, hasher.as_mut())
            && let Err(verify_err) = check_remaining_hash(f, h, bytes_read, file)
        {
            return LoadError::Verify(verify_err);
        }
        err
    };

    if file_len < 8 {
        return Err(fail_or_verify(model_err(path, "file is shorter than the 8-byte header length"), &mut f, &mut hasher, bytes_read));
    }
    let mut len8 = [0u8; 8];
    read_exact_hashed(&mut f, &mut hasher, &mut bytes_read, &mut len8, path, expected)?;
    let header_len = u64::from_le_bytes(len8);
    if header_len > MAX_HEADER || header_len.saturating_add(8) > file_len {
        return Err(fail_or_verify(model_err(path, format!("bad header length {header_len}")), &mut f, &mut hasher, bytes_read));
    }
    let mut header_bytes = alloc_bytes(header_len as usize, path, "safetensors header")?;
    read_exact_hashed(&mut f, &mut hasher, &mut bytes_read, &mut header_bytes, path, expected)?;
    let data_start = 8 + header_len;
    let data_len = file_len - data_start;
    let entries = match parse_header(path, &header_bytes, data_len) {
        Ok(entries) => entries,
        Err(err) => return Err(fail_or_verify(err, &mut f, &mut hasher, bytes_read)),
    };
    drop(header_bytes);

    let mut out = HashMap::with_capacity(entries.len());
    let mut pos = 0u64;
    for entry in entries {
        if entry.begin > pos {
            skip_hashed(&mut f, &mut hasher, &mut bytes_read, entry.begin - pos, path, expected)?;
        }
        let mut buf = alloc_bytes(entry.bytes, path, &entry.name)?;
        read_exact_hashed(&mut f, &mut hasher, &mut bytes_read, &mut buf, path, expected)?;
        let tensor = Tensor::from_raw_buffer(&buf, DType::F32, &entry.shape, device).map_err(|e| model_err(path, format!("{}: {e}", entry.name)))?;
        out.insert(entry.name, tensor);
        pos = entry.end;
    }

    if let Some(file) = expected {
        if data_len > pos {
            skip_hashed(&mut f, &mut hasher, &mut bytes_read, data_len - pos, path, expected)?;
        }
        // Detect a file that grew while it was being streamed.
        let mut extra = [0u8; 1];
        let trailing = f.read(&mut extra).map_err(|e| LoadError::Verify(VerifyError::Io { name: file.name.clone(), problem: e.to_string() }))?;
        if trailing > 0 || bytes_read != file.bytes {
            return Err(LoadError::Verify(VerifyError::Changed { name: file.name.clone() }));
        }
        if let Some(h) = hasher
            && !hex(&h.finalize()).eq_ignore_ascii_case(&file.sha256)
        {
            return Err(LoadError::Verify(VerifyError::Hash { name: file.name.clone() }));
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_safetensors(path: &Path, header: &str, data: &[u8]) -> Vec<u8> {
        let mut b = (header.len() as u64).to_le_bytes().to_vec();
        b.extend_from_slice(header.as_bytes());
        b.extend_from_slice(data);
        std::fs::write(path, &b).unwrap();
        b
    }

    #[test]
    fn reads_f32_and_rejects_hostile_headers() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ok.safetensors");
        // Include a non-F32 tensor between two F32 tensors (out of offset order in JSON) to verify
        // offset sorting and single-pass skipping/hashing.
        let mut data = Vec::new();
        for v in [1.0f32, 2.0, 3.0, 4.0] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend_from_slice(&42i64.to_le_bytes()); // skipped I64 at 16..24
        for v in [5.0f32, 6.0] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let header = r#"{"__metadata__":{},"b":{"dtype":"F32","shape":[2],"data_offsets":[24,32]},"n":{"dtype":"I64","shape":[],"data_offsets":[16,24]},"a":{"dtype":"F32","shape":[2,2],"data_offsets":[0,16]}}"#;
        let bytes = write_safetensors(&p, header, &data);

        let t = load_f32(&p, &Device::Cpu).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t["a"].to_vec2::<f32>().unwrap(), vec![vec![1.0, 2.0], vec![3.0, 4.0]]);
        assert_eq!(t["b"].to_vec1::<f32>().unwrap(), vec![5.0, 6.0]);

        // Verified load succeeds with matching size and SHA-256.
        let file = ModelFile {
            name: "ok.safetensors".into(),
            bytes: bytes.len() as u64,
            sha256: crate::sha256_hex(&bytes),
            url: "https://huggingface.co/owner/test/ok.safetensors".into(),
        };
        let verified = load_f32_verified(&p, &file, &Device::Cpu).unwrap();
        assert_eq!(verified["a"].to_vec2::<f32>().unwrap(), vec![vec![1.0, 2.0], vec![3.0, 4.0]]);
        assert_eq!(verified["b"].to_vec1::<f32>().unwrap(), vec![5.0, 6.0]);

        // Same-size corruption is rejected as a hash mismatch.
        let mut bad = bytes.clone();
        *bad.last_mut().unwrap() ^= 0xff;
        std::fs::write(&p, &bad).unwrap();
        assert!(matches!(load_f32_verified(&p, &file, &Device::Cpu), Err(LoadError::Verify(VerifyError::Hash { .. }))));

        // Same-size header corruption is also rejected as a hash mismatch (not a parse error).
        let mut bad_header = bytes.clone();
        bad_header[8] = b'X';
        std::fs::write(&p, &bad_header).unwrap();
        assert!(matches!(load_f32_verified(&p, &file, &Device::Cpu), Err(LoadError::Verify(VerifyError::Hash { .. }))));

        // Wrong size is rejected before reading tensors.
        std::fs::write(&p, b"short").unwrap();
        assert!(matches!(load_f32_verified(&p, &file, &Device::Cpu), Err(LoadError::Verify(VerifyError::Size { .. }))));

        // Offsets past the end, overlapping F32 offsets, mismatched shape, huge shape, huge header.
        let small: Vec<u8> = [1.0f32, 2.0, 3.0, 4.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        for h in [
            r#"{"w":{"dtype":"F32","shape":[2,2],"data_offsets":[0,999]}}"#,
            r#"{"w":{"dtype":"F32","shape":[3,2],"data_offsets":[0,16]}}"#,
            r#"{"w":{"dtype":"F32","shape":[18446744073709551615,4],"data_offsets":[0,16]}}"#,
            r#"{"a":{"dtype":"F32","shape":[2],"data_offsets":[0,8]},"b":{"dtype":"F32","shape":[2],"data_offsets":[4,12]}}"#,
        ] {
            write_safetensors(&p, h, &small);
            assert!(load_f32(&p, &Device::Cpu).is_err(), "{h}");
        }
        let mut huge = u64::MAX.to_le_bytes().to_vec();
        huge.extend_from_slice(b"{}");
        std::fs::write(&p, huge).unwrap();
        assert!(load_f32(&p, &Device::Cpu).is_err());
    }
}
