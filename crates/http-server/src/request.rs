//! The parsed request the handler sees.

use subtle::ConstantTimeEq;

use crate::Response;

/// The request line and headers, as they arrived.
#[derive(Clone, Debug)]
pub struct Head {
    method: String,
    target: String,
    minor_version: u8,
    headers: Vec<(String, Vec<u8>)>,
}

impl Head {
    pub(crate) fn from_parsed(parsed: &httparse::Request<'_, '_>) -> Self {
        Self {
            method: parsed.method.unwrap_or_default().to_owned(),
            target: parsed.path.unwrap_or_default().to_owned(),
            minor_version: parsed.version.unwrap_or_default(),
            headers: parsed.headers.iter().map(|header| (header.name.to_owned(), header.value.to_owned())).collect(),
        }
    }

    /// The method, such as `GET`.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// The request target exactly as sent, query included.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// The request target up to its first `?`.
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or_default()
    }

    /// The HTTP/1.x minor version: 0 or 1.
    pub fn minor_version(&self) -> u8 {
        self.minor_version
    }

    /// Every header in the order sent, names as sent.
    pub fn headers(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.headers.iter().map(|(name, value)| (name.as_str(), value.as_slice()))
    }

    /// The value of the header `name` (matched without regard to case), or `None` when it is absent.
    ///
    /// # Errors
    ///
    /// A header sent more than once is ambiguous, so it is refused with 400 "Repeated header".
    pub fn header(&self, name: &str) -> Result<Option<&[u8]>, Response> {
        let mut found = self.headers.iter().filter(|(sent, _)| sent.eq_ignore_ascii_case(name));
        let first = found.next().map(|(_, value)| value.as_slice());
        if found.next().is_some() { Err(Response::error(400, "Repeated header")) } else { Ok(first) }
    }

    /// Whether `Authorization: Bearer <token>` carries `token`, compared in constant time.
    ///
    /// An empty `token` never matches.
    ///
    /// # Errors
    ///
    /// A repeated `Authorization` header is refused as [`Head::header`] does.
    pub fn bearer_matches(&self, token: &[u8]) -> Result<bool, Response> {
        let sent = self.header("authorization")?.and_then(|value| {
            let (scheme, rest) = value.split_at_checked(6)?;
            scheme.eq_ignore_ascii_case(b"Bearer").then_some(())?;
            let token = rest.strip_prefix(b" ")?;
            token.get(token.iter().take_while(|&&b| b == b' ').count()..)
        });
        Ok(sent.is_some_and(|sent| token_matches(sent, token)))
    }

    /// Whether `Content-Type` names `application/json` (parameters such as `charset` allowed).
    ///
    /// # Errors
    ///
    /// A repeated `Content-Type` header is refused as [`Head::header`] does.
    pub fn is_json(&self) -> Result<bool, Response> {
        Ok(self
            .header("content-type")?
            .is_some_and(|value| value.split(|&b| b == b';').next().is_some_and(|mime| mime.trim_ascii().eq_ignore_ascii_case(b"application/json"))))
    }

    /// The `Content-Length`, or 0 when there is none.
    ///
    /// # Errors
    ///
    /// 400 "Invalid Content-Length" for anything but ASCII digits that fit a `usize`, and a repeated
    /// header as [`Head::header`] does.
    pub fn content_length(&self) -> Result<usize, Response> {
        match self.header("content-length")? {
            None => Ok(0),
            Some(value) => std::str::from_utf8(value)
                .ok()
                .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|text| text.parse::<usize>().ok())
                .ok_or_else(|| Response::error(400, "Invalid Content-Length")),
        }
    }
}

/// Whether `sent` equals `expected`, in time that depends only on their lengths. An empty
/// `expected` never matches.
pub fn token_matches(sent: &[u8], expected: &[u8]) -> bool {
    !expected.is_empty() && bool::from(sent.ct_eq(expected))
}

/// A whole request: its head and its body.
#[derive(Clone, Debug)]
pub struct Request {
    pub(crate) head: Head,
    pub(crate) body: Vec<u8>,
}

impl Request {
    /// The request line and headers.
    pub fn head(&self) -> &Head {
        &self.head
    }

    /// The body, exactly `Content-Length` bytes long.
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}
