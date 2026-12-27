//! The local Qwen3-VL GGUF path.
//!
//! Quantized vision-language models are served today by llama.cpp's `llama-server`, which loads
//! the language model and its vision projector (`mmproj`) and exposes the OpenAI chat shape on
//! loopback. This module owns the policy around that runtime: the model folder, the pinned
//! manifest, the installed-state check before every request, and a refusal to talk to anything
//! that is not loopback. It never spawns the server, never downloads at startup, and never
//! ships weights.
//!
//! The loopback endpoint is trusted but not authenticated: the adapter sends no token and cannot
//! tell the `llama-server` the app launched from another local process that binds the same
//! address and port after that server exits. The app owns the server's lifecycle and must stop
//! submitting requests when its server exits; the model files being Ready says nothing about who
//! is listening. An install or a manifest change replaces files on disk only: `status()` and
//! [`ModelState::Ready`] describe the folder, not what a running server loaded, so the app must
//! restart the server (or build a new `LocalVlm` and launch a fresh one) before it expects
//! answers from a new revision.
//!
//! The `local` feature gates this module; [`crate::OpenAiVision`] is the same transport for a
//! remote BYO endpoint.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::VlmError;
use crate::http::HttpClient;
use crate::manifest::{ModelManifest, ModelState, ModelStatus, check_dir, model_dir, qwen3_vl_2b};
use crate::openai::{OpenAiVision, is_loopback};
use crate::provider::Recognizer;
use crate::request::VisionRequest;

/// `server_command` passes `files[0]` to `-m` and `files[1]` to `--mmproj`, so the manifest must
/// name the language model first and its `mmproj` projector second.
fn check_file_roles(manifest: &ModelManifest) -> Result<(), VlmError> {
    let is_projector = |name: &str| name.to_ascii_lowercase().starts_with("mmproj");
    let (Some(model), Some(projector)) = (manifest.files.first(), manifest.files.get(1)) else {
        return Err(VlmError::Manifest("a local manifest needs a language model and an mmproj projector".into()));
    };
    if manifest.files.len() != 2 || is_projector(&model.name) || !is_projector(&projector.name) {
        return Err(VlmError::Manifest("a local manifest must list exactly the language model first and its mmproj projector second".into()));
    }
    Ok(())
}

/// The host `llama-server --host` has to bind for an endpoint: the loopback address the adapter
/// connects to, with `localhost` mapped to IPv4 `127.0.0.1`.
fn loopback_bind_host(endpoint: &str) -> String {
    let endpoint = endpoint.trim();
    let rest = endpoint.split_once("://").map_or(endpoint, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host =
        if let Some(rest) = host_port.strip_prefix('[') { rest.split(']').next().unwrap_or("") } else { host_port.split(':').next().unwrap_or("") };
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") { "127.0.0.1".into() } else { host.to_string() }
}

/// The port the endpoint dials: its explicit port, or the scheme's default (`80` for `http`,
/// `443` for `https`). `server_command` writes the same number to `--port`.
fn endpoint_port(endpoint: &str) -> u16 {
    let endpoint = endpoint.trim();
    let Some((scheme, rest)) = endpoint.split_once("://") else { return 80 };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let port = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split_once(']').and_then(|(_, port)| port.strip_prefix(':'))
    } else {
        host_port.split_once(':').map(|(_, port)| port)
    };
    if let Some(port) = port.and_then(|port| port.parse::<u16>().ok()) {
        return port;
    }
    if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 }
}

/// Replace a `localhost` host of a plain `http://` endpoint with the literal `127.0.0.1` the
/// server command binds, so the client and the command dial the same address: `localhost` may
/// resolve to `::1`, where another process could be listening. An `https://` endpoint keeps its
/// hostname so a transport can match a certificate issued for `localhost`; a separately managed
/// IPv6-only server is reached with an explicit `[::1]` literal.
fn canonical_loopback_endpoint(endpoint: &str) -> String {
    let endpoint = endpoint.trim();
    let Some((scheme, rest)) = endpoint.split_once("://") else { return endpoint.to_string() };
    if !scheme.eq_ignore_ascii_case("http") {
        return endpoint.to_string();
    }
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let (userinfo, host_port) = match authority.rsplit_once('@') {
        Some((userinfo, host)) => (Some(userinfo), host),
        None => (None, authority),
    };
    let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
        match rest.split_once(']') {
            Some((host, port)) => (host, port.strip_prefix(':')),
            None => return endpoint.to_string(),
        }
    } else {
        match host_port.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host_port, None),
        }
    };
    if !host.eq_ignore_ascii_case("localhost") {
        return endpoint.to_string();
    }
    let userinfo = userinfo.map(|userinfo| format!("{userinfo}@")).unwrap_or_default();
    let port = port.map(|port| format!(":{port}")).unwrap_or_default();
    format!("{scheme}://{userinfo}127.0.0.1{port}{path}")
}

/// A local Qwen3-VL runtime on loopback, pinned to one manifest and one folder.
///
/// The endpoint is trusted but not authenticated: requests carry no token, so any local process
/// that binds the same address and port would receive the image. The app owns the server's
/// lifecycle and must stop submitting requests when the server it launched exits. Installing a
/// new revision only replaces the files: the app must restart the server before the new files
/// answer requests.
///
/// A `localhost` endpoint is rewritten to `127.0.0.1` only for plain `http://`: an `https://`
/// endpoint keeps its hostname for certificate peer-name checks, and a separately managed
/// IPv6-only listener is reached with an explicit `http://[::1]:port/v1`.
pub struct LocalVlm {
    manifest: ModelManifest,
    dir: PathBuf,
    endpoint: String,
    model: String,
    vision: OpenAiVision,
}

impl LocalVlm {
    /// Point at a llama.cpp server on loopback and the folder its model files live in.
    ///
    /// The endpoint must be loopback: a "local" adapter that sends the image to a remote host
    /// would break the promise the UI makes. The manifest is validated here ([`ModelManifest::validate`]),
    /// so a custom manifest with an unsafe id or file name is refused before it can reach
    /// [`LocalVlm::server_command`], and its file roles are checked: exactly two files, the
    /// language model first (`-m`) and the `mmproj` projector second (`--mmproj`). A relative
    /// `model_root` is resolved to an absolute path once, so [`LocalVlm::dir`] and
    /// [`LocalVlm::server_command`] name the same folder from any working directory, and a
    /// `localhost` endpoint is rewritten to `127.0.0.1` so the client dials the address the
    /// command binds. `client` is the app's transport; when it is the built-in
    /// [`UreqClient`](crate::UreqClient), loopback requests bypass environment proxies and
    /// redirects, and an app-supplied transport is responsible for doing the same. Construction
    /// performs no network request.
    pub fn new(
        manifest: ModelManifest,
        model_root: &Path,
        endpoint: impl Into<String>,
        model: impl Into<String>,
        client: Arc<dyn HttpClient>,
    ) -> Result<Self, VlmError> {
        manifest.validate().map_err(|error| VlmError::Manifest(error.to_string()))?;
        check_file_roles(&manifest)?;
        // Resolve a relative root once: the status check and the printed command must name the
        // same folder, whatever working directory the app later launches the server from.
        let model_root =
            std::path::absolute(model_root).map_err(|error| VlmError::InvalidRequest(format!("the model root path cannot be resolved: {error}")))?;
        // Checked on the resolved path: `server_command` prints the folder for a model panel to
        // copy, and a root that is not UTF-8 would be shown lossily as a path that does not exist.
        if model_root.to_str().is_none() {
            return Err(VlmError::InvalidRequest("the model root path is not valid UTF-8".into()));
        }
        let endpoint = canonical_loopback_endpoint(&endpoint.into());
        if !is_loopback(&endpoint) {
            return Err(VlmError::NotLocal(endpoint));
        }
        let model = model.into();
        Ok(Self {
            dir: model_dir(&model_root, &manifest),
            manifest,
            vision: OpenAiVision::with_client(endpoint.clone(), None, model.clone(), client),
            endpoint,
            model,
        })
    }

    /// The default pairing: [`qwen3_vl_2b`], the server's model name and its loopback endpoint.
    pub fn qwen3_vl_2b(model_root: &Path, endpoint: impl Into<String>, client: Arc<dyn HttpClient>) -> Result<Self, VlmError> {
        let manifest = qwen3_vl_2b();
        let model = manifest.name.clone();
        Self::new(manifest, model_root, endpoint, model, client)
    }

    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Re-hash every model file and report what is installed. A model panel calls this; a
    /// recognize call checks it before sending anything.
    pub fn status(&self) -> ModelStatus {
        check_dir(&self.manifest, &self.dir)
    }

    /// The llama.cpp command line for the pair in `self.dir`, for a model panel to show or copy.
    ///
    /// The manifest was validated by [`LocalVlm::new`] — `files[0]` is the language model passed
    /// to `-m`, `files[1]` the `mmproj` projector passed to `--mmproj` — so every path is one
    /// safe file name inside the model folder. `--host` and `--port` come from the endpoint this
    /// adapter connects to (an IPv6 endpoint such as `http://[::1]:8080/v1` binds `::1` on 8080;
    /// an endpoint without a port uses the scheme default), so the command can only serve the
    /// address the adapter dials. For an `https://localhost` endpoint the command still binds
    /// `127.0.0.1` while the client dials the hostname, so a server started from this command
    /// must also listen on `127.0.0.1` (an endpoint such as `https://127.0.0.1:port/v1` with a
    /// matching certificate, or a server the app manages itself, avoids the difference). The
    /// command passes no certificate or private-key arguments and starts a plain-HTTP server, so
    /// an `https://` endpoint needs an SSL-enabled llama.cpp server configured by the app (or an
    /// app-managed TLS endpoint) on that loopback address. This
    /// builder does not check readiness: the app must confirm [`LocalVlm::status`] reports
    /// [`ModelState::Ready`] before running the command. The app decides whether to run it; this
    /// crate never does.
    pub fn server_command(&self) -> Vec<String> {
        let mut args = vec!["llama-server".to_string()];
        if let Some(model) = self.manifest.files.first().and_then(|file| file.safe_name().map(|name| self.dir.join(name))) {
            args.push("-m".into());
            args.push(model.display().to_string());
        }
        if let Some(projector) = self.manifest.files.get(1).and_then(|file| file.safe_name().map(|name| self.dir.join(name))) {
            args.push("--mmproj".into());
            args.push(projector.display().to_string());
        }
        args.push("--host".into());
        args.push(loopback_bind_host(&self.endpoint));
        args.push("--port".into());
        args.push(endpoint_port(&self.endpoint).to_string());
        args
    }

    /// The model name the server advertises (the manifest name).
    pub fn model(&self) -> &str {
        &self.model
    }
}

impl Recognizer for LocalVlm {
    fn name(&self) -> String {
        format!("local {} at {}", self.manifest.name, self.endpoint)
    }

    fn is_local(&self) -> bool {
        true
    }

    fn recognize(&self, request: &VisionRequest<'_>) -> Result<String, VlmError> {
        // Cheap validation first: an invalid request must not pay for re-hashing the model.
        request.validate()?;
        let status = self.status();
        match status.state {
            ModelState::Ready => {}
            ModelState::Absent => return Err(VlmError::ModelMissing { dir: self.dir.display().to_string() }),
            ModelState::Incomplete | ModelState::Corrupt => {
                return Err(VlmError::ModelCorrupt { file: self.dir.display().to_string(), problem: status.problem.unwrap_or_default() });
            }
        }
        self.vision.recognize(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{HttpClient, HttpError};

    struct Never;

    impl HttpClient for Never {
        fn post_json(&self, _: &str, _: Option<&str>, _: &[u8], _: usize) -> Result<Vec<u8>, HttpError> {
            Err(HttpError::new("a request must not be sent"))
        }
    }

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1];

    #[test]
    fn a_remote_endpoint_is_refused_even_when_it_is_named_localhost() {
        let error = match LocalVlm::qwen3_vl_2b(Path::new("models"), "https://localhost.example.com/v1", Arc::new(Never)) {
            Ok(_) => panic!("accepted a remote endpoint"),
            Err(error) => error,
        };
        assert!(matches!(error, VlmError::NotLocal(_)));
    }

    #[test]
    fn a_missing_model_names_its_folder_before_any_request() {
        let dir = tempfile::tempdir().expect("tempdir");
        let local = LocalVlm::qwen3_vl_2b(dir.path(), "http://127.0.0.1:8080/v1", Arc::new(Never)).expect("local");
        let request = VisionRequest { image: PNG, media_type: "image/png", prompt: "read" };
        let error = local.recognize(&request).expect_err("missing");
        let VlmError::ModelMissing { dir } = error else { panic!("wrong error") };
        assert!(dir.contains(crate::manifest::QWEN3_VL_2B_ID), "{dir}");
    }

    #[test]
    fn a_corrupt_model_is_refused_before_any_request() {
        let root = tempfile::tempdir().expect("tempdir");
        let local = LocalVlm::qwen3_vl_2b(root.path(), "http://127.0.0.1:8080/v1", Arc::new(Never)).expect("local");
        std::fs::create_dir_all(local.dir()).expect("dir");
        std::fs::write(local.dir().join("Qwen3VL-2B-Instruct-Q4_K_M.gguf"), b"not the model").expect("write");
        let request = VisionRequest { image: PNG, media_type: "image/png", prompt: "read" };
        assert!(matches!(local.recognize(&request), Err(VlmError::ModelCorrupt { .. })));
    }

    #[test]
    fn a_custom_manifest_with_an_unsafe_file_name_is_refused_at_construction() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut manifest = crate::manifest::qwen3_vl_2b();
        manifest.files[0].name = "../escape.gguf".into();
        let error = match LocalVlm::new(manifest, root.path(), "http://127.0.0.1:8080/v1", "m", Arc::new(Never)) {
            Ok(_) => panic!("accepted an unsafe manifest"),
            Err(error) => error,
        };
        assert!(matches!(error, VlmError::Manifest(_)), "{error}");
    }

    #[test]
    fn an_invalid_request_is_refused_before_hashing_the_model() {
        let dir = tempfile::tempdir().expect("tempdir");
        let local = LocalVlm::qwen3_vl_2b(dir.path(), "http://127.0.0.1:8080/v1", Arc::new(Never)).expect("local");
        let invalid = VisionRequest { image: PNG, media_type: "image/png", prompt: "   " };
        assert!(matches!(local.recognize(&invalid), Err(VlmError::InvalidRequest(_))));
    }

    #[test]
    fn a_http_localhost_endpoint_becomes_the_literal_address_the_command_binds() {
        let root = tempfile::tempdir().expect("tempdir");
        let local = LocalVlm::qwen3_vl_2b(root.path(), "http://localhost:8080/v1", Arc::new(Never)).expect("local");
        assert_eq!(local.endpoint(), "http://127.0.0.1:8080/v1");
        let command = local.server_command();
        let index = command.iter().position(|arg| arg == "--host").expect("--host");
        assert_eq!(command[index + 1], "127.0.0.1");
    }

    #[test]
    fn an_https_localhost_endpoint_keeps_its_hostname_and_a_literal_v6_host_works() {
        let root = tempfile::tempdir().expect("tempdir");
        let tls = LocalVlm::qwen3_vl_2b(root.path(), "https://localhost:8443/v1", Arc::new(Never)).expect("local");
        assert_eq!(tls.endpoint(), "https://localhost:8443/v1", "an https localhost keeps its name for peer-name checks");
        assert_eq!(tls.server_command().last().map(String::as_str), Some("8443"));
        let v6 = LocalVlm::qwen3_vl_2b(root.path(), "http://[::1]:8080/v1", Arc::new(Never)).expect("local");
        assert_eq!(v6.endpoint(), "http://[::1]:8080/v1", "an explicit IPv6 literal is kept");
        let command = v6.server_command();
        let index = command.iter().position(|arg| arg == "--host").expect("--host");
        assert_eq!(command[index + 1], "::1");
    }

    #[test]
    fn the_server_command_port_is_the_endpoint_port() {
        let root = tempfile::tempdir().expect("tempdir");
        let explicit = LocalVlm::qwen3_vl_2b(root.path(), "http://127.0.0.1:9090/v1", Arc::new(Never)).expect("local");
        assert_eq!(explicit.server_command().last().map(String::as_str), Some("9090"));
        let default_http = LocalVlm::qwen3_vl_2b(root.path(), "http://127.0.0.1/v1", Arc::new(Never)).expect("local");
        assert_eq!(default_http.server_command().last().map(String::as_str), Some("80"));
    }

    #[test]
    fn a_relative_model_root_is_resolved_once_for_dir_and_command() {
        let local = LocalVlm::qwen3_vl_2b(Path::new("models-relative"), "http://127.0.0.1:8080/v1", Arc::new(Never)).expect("local");
        assert!(local.dir().is_absolute(), "{}", local.dir().display());
        let command = local.server_command();
        assert!(command[2].starts_with('/') || command[2].as_bytes().get(1) == Some(&b':'), "{}", command[2]);
        assert_eq!(Path::new(&command[2]).parent(), Some(local.dir()));
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_model_root_is_refused_at_construction() {
        use std::os::unix::ffi::OsStrExt;

        let root = PathBuf::from(std::ffi::OsStr::from_bytes(b"models-\xff"));
        let error = match LocalVlm::qwen3_vl_2b(&root, "http://127.0.0.1:8080/v1", Arc::new(Never)) {
            Ok(_) => panic!("accepted a non-UTF-8 model root"),
            Err(error) => error,
        };
        assert!(matches!(error, VlmError::InvalidRequest(_)), "{error}");
    }

    #[test]
    fn a_manifest_with_its_files_swapped_is_refused_at_construction() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut manifest = crate::manifest::qwen3_vl_2b();
        manifest.files.swap(0, 1);
        let error = match LocalVlm::new(manifest, root.path(), "http://127.0.0.1:8080/v1", "m", Arc::new(Never)) {
            Ok(_) => panic!("accepted swapped model and projector"),
            Err(error) => error,
        };
        assert!(matches!(error, VlmError::Manifest(_)), "{error}");
    }

    #[test]
    fn the_server_command_names_both_files_and_loopback() {
        let root = tempfile::tempdir().expect("tempdir");
        let local = LocalVlm::qwen3_vl_2b(root.path(), "http://127.0.0.1:8080/v1", Arc::new(Never)).expect("local");
        let command = local.server_command();
        assert_eq!(command[0], "llama-server");
        assert_eq!(command[1], "-m");
        assert!(command[2].ends_with("Qwen3VL-2B-Instruct-Q4_K_M.gguf"));
        assert_eq!(command[3], "--mmproj");
        assert!(command[4].ends_with("mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf"));
        assert_eq!(command[5], "--host");
        assert_eq!(command[6], "127.0.0.1");
        assert_eq!(command[command.len() - 1], "8080");
    }

    #[test]
    fn the_server_command_binds_the_loopback_host_the_endpoint_uses() {
        let root = tempfile::tempdir().expect("tempdir");
        let host_for = |endpoint: &str| {
            let local = LocalVlm::qwen3_vl_2b(root.path(), endpoint, Arc::new(Never)).expect("local");
            let command = local.server_command();
            let index = command.iter().position(|arg| arg == "--host").expect("--host");
            command[index + 1].clone()
        };
        assert_eq!(host_for("http://[::1]:8080/v1"), "::1");
        assert_eq!(host_for("http://127.0.0.2:8080/v1"), "127.0.0.2");
        assert_eq!(host_for("http://localhost:8080/v1"), "127.0.0.1");
        assert_eq!(host_for("http://localhost/v1"), "127.0.0.1");
    }
}
