use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::{Error, Response, Transport, check_cancel};

/// Desktop HTTPS transport with the system certificate verifier. No automatic redirects, no
/// cookies, no credentials and no persistent response cache.
pub struct Https {
    agent: ureq::Agent,
}

impl Default for Https {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .https_only(true)
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(120)))
            .user_agent("Craft-Material-Source/1")
            .build()
            .new_agent();
        Self { agent }
    }
}

impl Transport for Https {
    fn get(&self, url: &str, max: usize, cancel: &AtomicBool) -> Result<Response, Error> {
        check_cancel(cancel)?;
        let mut response = self.agent.get(url).call().map_err(|_| Error::Network)?;
        let status = response.status().as_u16();
        let location = response.headers().get("Location").and_then(|v| v.to_str().ok()).map(str::to_owned);
        // Only a successful response has a body we use. The redirect's location is validated
        // by the caller before another request.
        let data = if status == 200 { body(&mut response, max, cancel)? } else { Vec::new() };
        Ok(Response { status, location, data })
    }
}

fn body(response: &mut ureq::http::Response<ureq::Body>, max: usize, cancel: &AtomicBool) -> Result<Vec<u8>, Error> {
    if response.headers().get("Content-Length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).is_some_and(|len| len > max) {
        return Err(Error::Limit);
    }
    let mut output = Vec::new();
    let mut buffer = [0u8; 32 * 1024];
    let mut reader = response.body_mut().with_config().reader().take((max as u64).saturating_add(1));
    loop {
        check_cancel(cancel)?;
        let n = reader.read(&mut buffer).map_err(|_| Error::Network)?;
        if n == 0 {
            return Ok(output);
        }
        if n > max.saturating_sub(output.len()) {
            return Err(Error::Limit);
        }
        output.try_reserve(n).map_err(|_| Error::Limit)?;
        output.extend_from_slice(&buffer[..n]);
    }
}
