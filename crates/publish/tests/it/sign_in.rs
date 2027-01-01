//! The whole sign-in on real sockets: a fake browser follows the sign-in address to the app's
//! loopback listener, and a local fake token server checks the PKCE verifier against the
//! challenge the browser carried.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use craft_publish::PublishError;
use craft_publish::http::UreqTransport;
use craft_publish::oauth::{ClientConfig, Loopback, Received, SignIn, parse_query};
use craft_publish::youtube::UPLOAD_SCOPE;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const CODE: &str = "4/0Ae-fake-code";

fn query_param(url: &str, name: &str) -> String {
    let query = url.split_once('?').unwrap().1;
    query
        .split('&')
        .find_map(|p| p.strip_prefix(&format!("{name}=")))
        .map(|v| {
            let mut out = Vec::new();
            let b = v.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'%' {
                    out.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap(), 16).unwrap());
                    i += 3;
                } else {
                    out.push(b[i]);
                    i += 1;
                }
            }
            String::from_utf8(out).unwrap()
        })
        .unwrap()
}

/// A fake Google token endpoint: answers a code exchange when the verifier matches `challenge`.
#[expect(clippy::disallowed_methods, reason = "a test server that starts no child process")]
fn token_server(challenge: Arc<Mutex<String>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/token", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let form = format!("x?{}", String::from_utf8(body).unwrap());
            let verifier = query_param(&form, "code_verifier");
            let expected = challenge.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let ok = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == expected && query_param(&form, "code") == CODE;
            let (status, json) = if ok {
                (
                    "200 OK",
                    format!(
                        r#"{{"access_token":"ya29.fake","refresh_token":"1//fake","expires_in":3599,"token_type":"Bearer","scope":"{UPLOAD_SCOPE}"}}"#
                    ),
                )
            } else {
                ("400 Bad Request", r#"{"error":"invalid_grant","error_description":"Bad code verifier."}"#.to_string())
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                json.len()
            );
        }
    });
    url
}

/// A Desktop app client from Google's file, then pointed at the fake token server.
fn client(token_uri: &str) -> ClientConfig {
    let file = br#"{"installed": {"client_id": "123-abc.apps.googleusercontent.com", "client_secret": "fake-secret",
        "auth_uri": "https://accounts.google.com/o/oauth2/auth", "token_uri": "https://oauth2.googleapis.com/token"}}"#;
    let mut client = ClientConfig::from_google_json(file).unwrap();
    client.token_uri = token_uri.into();
    client
}

/// What a browser does: GET a path on the redirect address and return the page.
fn browse(redirect_uri: &str, path: &str) -> String {
    let addr = redirect_uri.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: text/html\r\n\r\n").unwrap();
    let mut page = String::new();
    stream.read_to_string(&mut page).unwrap();
    page
}

/// Google's side of a sign-in: the browser lands on the redirect address with `query`.
fn browser_returns(sign_in: &SignIn, query: impl FnOnce(&str) -> String + Send + 'static) -> std::thread::JoinHandle<(String, String)> {
    let redirect = query_param(&sign_in.url, "redirect_uri");
    let state = query_param(&sign_in.url, "state");
    std::thread::spawn(move || {
        let favicon = browse(&redirect, "/favicon.ico");
        let page = browse(&redirect, &format!("/?{}", query(&state)));
        (favicon, page)
    })
}

/// A client registered with a path gets the requests on that path only, and its text is escaped.
#[test]
fn a_query_skips_empty_parts_and_decodes_keys_without_values() {
    assert_eq!(parse_query("&a%20b&&c=d&"), Some(vec![("a b".into(), String::new()), ("c".into(), "d".into())]));
    assert_eq!(parse_query("a=%ZZ"), None);
    let full = "a=b&".repeat(32);
    assert_eq!(parse_query(&full).unwrap().len(), 32);
    assert_eq!(parse_query(&(full + "last")), None);
}

#[test]
fn a_redirect_address_with_a_path_takes_only_its_own_requests() {
    for refused in ["back", "/back?x", "/there/../back", "/./back", "/back/.."] {
        assert!(matches!(Loopback::bind_at("App", refused), Err(PublishError::Config(_))), "{refused}");
    }

    let loopback = Loopback::bind_at("App", "/back").unwrap();
    let redirect = loopback.redirect_uri().unwrap();
    let host = redirect.strip_suffix("/back").unwrap().to_owned();
    let browser = std::thread::spawn(move || ["/?answer", "/back?early", "/back?answer"].map(|path| browse(&host, path)));
    let read = |target: &str| match target {
        "/back?answer" => Received::Answer { page: "<done>".into(), value: target.to_owned() },
        _ => Received::NotOurs { page: "not yet".into() },
    };
    let value = loopback.receive(&read, &|| false, Duration::from_secs(20)).unwrap();
    assert_eq!(value, "/back?answer");
    let [other, early, page] = browser.join().unwrap();
    assert!(other.starts_with("HTTP/1.1 404"), "{other}");
    assert!(early.starts_with("HTTP/1.1 400") && early.contains("not yet"), "{early}");
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("&lt;done&gt;"), "{page}");
}

#[test]
fn both_root_redirect_addresses_take_requests_on_the_slash() {
    for (loopback, suffix) in [(Loopback::bind("App").unwrap(), ""), (Loopback::bind_at("App", "/").unwrap(), "/")] {
        let redirect = loopback.redirect_uri().unwrap();
        let host = redirect.strip_suffix(suffix).unwrap().to_owned();
        assert!(host.strip_prefix("http://127.0.0.1:").unwrap().parse::<u16>().is_ok(), "{redirect}");
        let browser = std::thread::spawn(move || browse(&host, "/?answer"));
        let read = |target: &str| Received::Answer { page: "done".into(), value: target.to_owned() };
        assert_eq!(loopback.receive(&read, &|| false, Duration::from_secs(20)).unwrap(), "/?answer");
        assert!(browser.join().unwrap().starts_with("HTTP/1.1 200"));
    }
}

#[test]
fn signs_in_through_the_browser_and_exchanges_the_code() {
    let challenge = Arc::new(Mutex::new(String::new()));
    let client = client(&token_server(challenge.clone()));
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    assert!(sign_in.url.starts_with("https://accounts.google.com/o/oauth2/auth?"));
    assert!(sign_in.redirect_uri.starts_with("http://127.0.0.1:"));
    *challenge.lock().unwrap() = query_param(&sign_in.url, "code_challenge");

    let browser = browser_returns(&sign_in, |state| {
        format!("state={state}&code=4%2F0Ae-fake-code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fyoutube.upload")
    });
    let code = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(20)).unwrap();
    let (favicon, page) = browser.join().unwrap();
    assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("Go back to Test &lt;App&gt; to finish signing in. You can close this tab."), "{page}");
    assert_eq!(code, CODE);

    let tokens = sign_in.exchange(&UreqTransport::new("TestApp/1.0"), &client, &code).unwrap();
    assert_eq!(tokens.access_token, "ya29.fake");
    assert_eq!(tokens.refresh_token.as_deref(), Some("1//fake"));
    assert!(tokens.grants(UPLOAD_SCOPE));
}

#[test]
fn a_wrong_verifier_is_refused_by_the_token_server() {
    let challenge = Arc::new(Mutex::new("not-the-challenge".to_string()));
    let client = client(&token_server(challenge));
    let (sign_in, _loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    assert!(matches!(sign_in.exchange(&UreqTransport::new("TestApp/1.0"), &client, CODE), Err(PublishError::Unauthorized)));
}

#[test]
fn a_denied_sign_in_tells_the_browser_and_the_app() {
    let client = client("http://127.0.0.1:9/token");
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    let browser = browser_returns(&sign_in, |state| format!("error=access_denied&state={state}"));
    let r = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(20));
    assert!(matches!(r, Err(PublishError::SignInDenied)), "{r:?}");
    let (_, page) = browser.join().unwrap();
    assert!(page.contains("Sign-in didn't finish: sign-in was cancelled in the browser"), "{page}");
}

#[test]
fn a_hostile_answer_is_escaped_on_the_page() {
    let client = client("http://127.0.0.1:9/token");
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    let browser = browser_returns(&sign_in, |state| format!("error=%3Cimg%20src%3Dx%3E&state={state}"));
    assert!(loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(20)).is_err());
    let (_, page) = browser.join().unwrap();
    assert!(page.contains("&lt;img src=x&gt;") && !page.contains("<img"), "{page}");
}

#[test]
fn waiting_stops_on_cancel_and_on_timeout() {
    let client = client("http://127.0.0.1:9/token");
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let setter = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        setter.store(true, Ordering::Relaxed);
    });
    // a cancel that is missed ends as a timeout instead
    assert!(matches!(loopback.wait(&sign_in, &cancel, Duration::from_secs(20)), Err(PublishError::Cancelled)));

    let r = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_millis(200));
    assert!(matches!(&r, Err(PublishError::SignIn(m)) if m.contains("in time")), "{r:?}");
}

/// A request on the loopback port without this sign-in's state (another program, a stale tab)
/// gets an error page and doesn't end the sign-in: the real answer after it still signs in.
#[test]
fn a_request_of_another_sign_in_does_not_end_this_one() {
    let client = client("http://127.0.0.1:9/token");
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    let redirect = query_param(&sign_in.url, "redirect_uri");
    let state = query_param(&sign_in.url, "state");
    let browser = std::thread::spawn(move || {
        let stray = [browse(&redirect, "/?state=not-this-one&code=4%2Fstolen"), browse(&redirect, "/?code=4%2Fstolen"), browse(&redirect, "/")];
        let page = browse(&redirect, &format!("/?state={state}&code=4%2F0Ae-fake-code"));
        (stray, page)
    });
    let code = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(20)).unwrap();
    assert_eq!(code, CODE);
    let (stray, page) = browser.join().unwrap();
    for s in stray {
        assert!(s.starts_with("HTTP/1.1 400") && s.contains("still waiting"), "{s}");
    }
    assert!(page.contains("Go back to Test &lt;App&gt; to finish signing in. You can close this tab."), "{page}");
}

/// The browser's answer still counts when the rest of its request head is long (cookies other
/// local sites set for 127.0.0.1) or isn't UTF-8: only the request line matters.
#[test]
fn a_long_or_odd_request_head_does_not_drop_the_answer() {
    let client = client("http://127.0.0.1:9/token");
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    let addr = query_param(&sign_in.url, "redirect_uri").strip_prefix("http://").unwrap().to_string();
    let state = query_param(&sign_in.url, "state");
    let browser = std::thread::spawn(move || {
        let mut stream = TcpStream::connect(addr).unwrap();
        let mut request = format!("GET /?state={state}&code=4%2F0Ae-fake-code HTTP/1.1\r\nCookie: ").into_bytes();
        request.extend(std::iter::repeat_n(b'a', 20_000));
        request.extend_from_slice(b"\xff\xfe\r\nAccept: text/html\r\n\r\n");
        stream.write_all(&request).unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).unwrap();
        page
    });
    let code = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(20)).unwrap();
    assert_eq!(code, CODE);
    let page = browser.join().unwrap();
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("to finish signing in. You can close this tab."), "{page}");
}

/// The browser's answer gets through after a connection closes with an unfinished request line
/// and more silent connections open than the wait can keep open side by side.
#[test]
fn silent_connections_do_not_hold_up_the_answer() {
    let client = client("http://127.0.0.1:9/token");
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    let addr = query_param(&sign_in.url, "redirect_uri").strip_prefix("http://").unwrap().to_string();
    let state = query_param(&sign_in.url, "state");
    let browser = std::thread::spawn(move || {
        let mut unfinished = TcpStream::connect(&addr).unwrap();
        unfinished.write_all(b"GET /?sta").unwrap();
        drop(unfinished);
        let _silent: Vec<TcpStream> = (0..100).map(|_| TcpStream::connect(&addr).unwrap()).collect();
        browse(&format!("http://{addr}"), &format!("/?state={state}&code=4%2F0Ae-fake-code"))
    });
    let code = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(20)).unwrap();
    assert_eq!(code, CODE);
    let page = browser.join().unwrap();
    assert!(page.contains("to finish signing in. You can close this tab."), "{page}");
}

/// Extra bytes in the same write as a complete head don't delay the response. Five requests
/// answered one after another would use up the sign-in wait if each hit the five-second head limit.
#[test]
fn extra_bytes_after_the_head_do_not_delay_the_response() {
    let client = client("http://127.0.0.1:9/token");
    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
    let redirect = query_param(&sign_in.url, "redirect_uri");
    let state = query_param(&sign_in.url, "state");
    let browser = std::thread::spawn(move || {
        let addr = redirect.strip_prefix("http://").unwrap();
        let request = format!("GET /favicon.ico HTTP/1.1\r\nHost: {addr}\r\n\r\nextra");
        for _ in 0..5 {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut page = String::new();
            // Closing a socket with unread bytes can cause a reset after the page arrives.
            let _ = stream.read_to_string(&mut page);
            assert!(page.starts_with("HTTP/1.1 404") && page.ends_with("Not found.</p>"), "{page}");
        }
        browse(&redirect, &format!("/?state={state}&code=4%2F0Ae-fake-code"))
    });
    let code = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(20)).unwrap();
    assert_eq!(code, CODE);
    let page = browser.join().unwrap();
    assert!(page.contains("to finish signing in. You can close this tab."), "{page}");
}

/// An answer whose request line is in still counts when the rest of its head never comes: at the
/// end of the wait, and when newer connections take its place.
#[test]
fn an_answer_with_an_unfinished_head_still_counts() {
    let client = client("http://127.0.0.1:9/token");
    // 20 is a few more connections than the wait reads side by side
    for (newer, timeout) in [(0, Duration::from_secs(1)), (20, Duration::from_secs(20))] {
        let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
        let addr = query_param(&sign_in.url, "redirect_uri").strip_prefix("http://").unwrap().to_string();
        let state = query_param(&sign_in.url, "state");
        let mut open = vec![TcpStream::connect(&addr).unwrap()];
        write!(open[0], "GET /?state={state}&code=4%2F0Ae-fake-code HTTP/1.1\r\nHost: ").unwrap();
        open.extend((0..newer).map(|_| TcpStream::connect(&addr).unwrap()));
        let code = loopback.wait(&sign_in, &AtomicBool::new(false), timeout).unwrap();
        assert_eq!(code, CODE, "{newer} newer connections");
    }
}

/// A local connection that sends its request a byte at a time can't hold the wait: Cancel and
/// the overall timeout end it while the connection is still sending.
#[test]
fn a_slow_connection_does_not_hold_cancel_or_the_timeout() {
    let client = client("http://127.0.0.1:9/token");
    for cancel_it in [true, false] {
        let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "Test <App>").unwrap();
        let addr = query_param(&sign_in.url, "redirect_uri").strip_prefix("http://").unwrap().to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        let sent_all = Arc::new(AtomicBool::new(false));
        let (setter, finished) = (cancel.clone(), sent_all.clone());
        let drip = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(addr).unwrap();
            // sent in less time than one request may take, so only the cancel or the timeout can
            // end the wait before the last byte
            for (i, b) in b"GET /?stat".iter().enumerate() {
                if stream.write_all(&[*b]).is_err() {
                    return;
                }
                if cancel_it && i == 1 {
                    setter.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            finished.store(true, Ordering::Relaxed);
        });
        let r = loopback.wait(&sign_in, &cancel, Duration::from_millis(if cancel_it { 60_000 } else { 1_000 }));
        assert!(!sent_all.load(Ordering::Relaxed), "cancel {cancel_it}: the wait lasted as long as the slow connection");
        if cancel_it {
            assert!(matches!(r, Err(PublishError::Cancelled)), "{r:?}");
        } else {
            assert!(matches!(r, Err(PublishError::SignIn(_))), "{r:?}");
        }
        drip.join().unwrap();
    }
}
