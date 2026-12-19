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
        let result = self.agent.get(url).call();
        check_cancel(cancel)?;
        let mut response = result.map_err(|_| Error::Network)?;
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
        // The flag may be set while the read blocks, so it is checked again before the result is.
        let result = reader.read(&mut buffer);
        check_cancel(cancel)?;
        let n = result.map_err(|_| Error::Network)?;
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

#[cfg(test)]
mod tests {
    use std::io::{self, Read};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{Error, Https, Transport};

    const URL: &str = "https://ambientcg.com/api/v3/assets";

    /// A transport whose requests are answered by `answer` and never reach the network.
    fn answered(answer: impl Fn() -> Result<ureq::http::Response<ureq::Body>, ureq::Error> + Send + Sync + 'static) -> Https {
        let agent = ureq::Agent::config_builder()
            .middleware(move |_: ureq::http::Request<ureq::SendBody>, _: ureq::middleware::MiddlewareNext| answer())
            .build()
            .new_agent();
        Https { agent }
    }

    /// Yields one byte, then fails. Sets `cancel` before failing when there is one.
    struct Stalled {
        started: bool,
        cancel: Option<Arc<AtomicBool>>,
    }

    impl Read for Stalled {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if !self.started {
                self.started = true;
                buffer[0] = b'x';
                return Ok(1);
            }
            if let Some(cancel) = &self.cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            Err(io::ErrorKind::TimedOut.into())
        }
    }

    fn stalled_body(cancel: Option<Arc<AtomicBool>>) -> Https {
        answered(move || Ok(ureq::http::Response::new(ureq::Body::builder().reader(Stalled { started: false, cancel: cancel.clone() }))))
    }

    #[test]
    fn a_body_read_that_fails_after_a_cancel_is_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let transport = stalled_body(Some(cancel.clone()));
        assert!(matches!(transport.get(URL, 8, &cancel), Err(Error::Cancelled)));
        assert!(matches!(stalled_body(None).get(URL, 8, &AtomicBool::new(false)), Err(Error::Network)));
    }

    #[test]
    fn a_header_wait_that_fails_after_a_cancel_is_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let transport = answered(move || {
            flag.store(true, Ordering::Relaxed);
            Err(ureq::Error::ConnectionFailed)
        });
        assert!(matches!(transport.get(URL, 8, &cancel), Err(Error::Cancelled)));
        let transport = answered(|| Err(ureq::Error::ConnectionFailed));
        assert!(matches!(transport.get(URL, 8, &AtomicBool::new(false)), Err(Error::Network)));
    }
}
