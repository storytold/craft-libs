//! Following the signed records, against a local server and the fixtures `make-fixtures.sh`
//! signed: list `a` (issued 1000) and list `b` (issued 2000).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::http::Timeouts;
use crate::{Caller, Client, PublicKey, Signer};

const BASE: u64 = 1_766_150_000;
const REPO: &str = "storytold/craft-font-index";
const COMMITS: [(&str, &str); 2] = [("a", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), ("b", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")];

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../../tests/it/signed/follow/", $name)).to_vec()
    };
}

fn record(list: &str) -> (Vec<u8>, Vec<u8>) {
    match list {
        "a" => (fixture!("record-a.json"), fixture!("record-a.json.sig")),
        _ => (fixture!("record-b.json"), fixture!("record-b.json.sig")),
    }
}

fn sources(list: &str) -> Vec<u8> {
    if list == "a" { fixture!("a-sources.json") } else { fixture!("b-sources.json") }
}

fn index(list: &str) -> Vec<u8> {
    if list == "a" { fixture!("a-index.json") } else { fixture!("b-index.json") }
}

fn commit(list: &str) -> &'static str {
    COMMITS.iter().find(|(l, _)| *l == list).map(|(_, c)| *c).unwrap()
}

fn trust() -> Trust {
    let key = PublicKey::from_pem(include_str!("../../../tests/it/signed/ci-a.pub.pem")).unwrap();
    Trust::new(REPO, vec![Signer::new(vec![key])], vec![])
}

fn pin() -> crate::IndexPin {
    crate::IndexPin { repo: REPO, commit: commit("a"), sha256: Box::leak(crate::sha256_hex(&sources("a")).into_boxed_str()) }
}

fn user_index(id: &str) -> Vec<u8> {
    let source = serde_json::json!({
        "schema": 1, "version": "1.3", "source": id, "commit": commit("a"),
        "source_info": {"id": id, "name": id, "file_urls": ["https://cdn.jsdelivr.net/gh/studio/fonts@{ref}/{path}"]},
        "languages": [], "scripts": [], "families": []
    });
    source.to_string().into_bytes()
}

#[derive(Clone)]
enum Reply {
    Ok(Vec<u8>),
    Status(u16),
    /// Runs the function, then sends the bytes.
    After(Arc<dyn Fn() + Send + Sync>, Vec<u8>),
}

struct Server {
    base: String,
    routes: Arc<Mutex<HashMap<String, Reply>>>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let routes: Arc<Mutex<HashMap<String, Reply>>> = Arc::default();
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        let (r, l) = (routes.clone(), log.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (r, l) = (r.clone(), l.clone());
                std::thread::spawn(move || answer(stream, &r, &l));
            }
        });
        Self { base, routes, log }
    }

    fn serve(&self, path: &str, reply: Reply) {
        self.routes.lock().unwrap().insert(format!("/{path}"), reply);
    }

    /// The record and signature of `list` as the GitHub release (`gh/`) or the service (`svc/v1/`) has them.
    fn serve_record(&self, prefix: &str, list: &str) {
        let (bytes, sig) = record(list);
        self.serve(&format!("{prefix}/index-pin.json"), Reply::Ok(bytes));
        self.serve(&format!("{prefix}/index-pin.json.sig"), Reply::Ok(sig));
    }

    fn serve_release(&self, list: &str) {
        self.serve_record(&format!("gh/{REPO}/releases/latest/download"), list);
    }

    fn serve_files(&self, list: &str) {
        let at = format!("cdn/gh/{REPO}@{}", commit(list));
        self.serve(&format!("{at}/sources.json"), Reply::Ok(sources(list)));
        self.serve(&format!("{at}/indexes/test.json"), Reply::Ok(index(list)));
    }

    fn requests(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn client(&self) -> Client {
        let t = Timeouts { connect: Duration::from_secs(2), response: Duration::from_secs(5), overall: Duration::from_secs(10) };
        let to = |path: &str| format!("{}{path}", self.base);
        Client::for_tests(
            t,
            vec![
                ("https://github.com/".into(), to("gh/")),
                ("https://cdn.jsdelivr.net/".into(), to("cdn/")),
                ("https://raw.githubusercontent.com/".into(), to("raw/")),
                ("https://fonts.example.org/".into(), to("user/")),
            ],
        )
    }

    fn store(&self, name: &str) -> (PathBuf, FontStore) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("craft-font-store-follow-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        let store = FontStore::new(dir.clone(), Caller::User).with_client(self.client()).with_preview_env(None);
        store.enable_network().unwrap();
        (dir, store)
    }
}

fn answer(mut s: TcpStream, routes: &Mutex<HashMap<String, Reply>>, log: &Mutex<Vec<String>>) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) => head.push(b[0]),
            _ => return,
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
    log.lock().unwrap().push(path.clone());
    let mut reply = routes.lock().unwrap().get(&path).cloned().unwrap_or(Reply::Status(404));
    if let Reply::After(run, body) = reply {
        run();
        reply = Reply::Ok(body);
    }
    match reply {
        Reply::Ok(body) | Reply::After(_, body) => {
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
        Reply::Status(code) => {
            let _ = write!(s, "HTTP/1.1 {code} Nope\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope");
        }
    }
}

fn list_name(index: &Index) -> String {
    index.sources().first().map(|s| s.name.clone()).unwrap_or_default()
}

fn kinds(index: &Index) -> Vec<ProblemKind> {
    index.problems().iter().map(|p| p.kind).collect()
}

#[test]
fn a_newer_signed_record_is_adopted_and_served_from_the_cache() {
    let server = Server::start();
    let (dir, store) = server.store("adopt");
    let trust = trust();
    assert_ne!(list_name(&store.current_indexes(&trust)), "Test list a", "nothing saved yet");

    server.serve_release("a");
    server.serve_files("a");
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!((list_name(&index), index.issued()), ("Test list a".into(), Some(BASE + 1000)));
    assert!(index.problems().is_empty(), "{:?}", index.problems());

    let requests = server.requests().len();
    let current = store.current_indexes(&trust);
    assert_eq!((list_name(&current), current.issued()), ("Test list a".into(), Some(BASE + 1000)));
    assert_eq!(server.requests().len(), requests, "reading the current list asks for nothing");

    // A newer record moves the list; the files come from its commit.
    server.serve_release("b");
    server.serve_files("b");
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!((list_name(&index), index.issued()), ("Test list b".into(), Some(BASE + 2000)));
    assert!(index.problems().is_empty());

    // The same record again downloads no files.
    let files = |s: &Server| s.requests().iter().filter(|r| r.contains("@")).count();
    let before = files(&server);
    store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(files(&server), before);
    let _ = std::fs::remove_dir_all(dir);
}

/// Another app removes sources that were already asked for while a later one downloads: the result has neither their
/// index nor their failure.
#[test]
fn a_source_removed_during_a_later_download_is_not_in_the_result() {
    const URLS: [&str; 3] = ["https://fonts.example.org/a.json", "https://fonts.example.org/missing.json", "https://fonts.example.org/last.json"];
    let pin = pin();
    let updates: [&dyn Fn(&FontStore) -> Index; 2] =
        [&|store| store.refresh_indexes(&trust(), &Cancel::new()).unwrap(), &|store| store.fetch_indexes(&pin, &Cancel::new()).unwrap()];
    for update in updates {
        let server = Server::start();
        let (dir, store) = server.store("removed-source");
        server.serve_release("a");
        server.serve_files("a");
        server.serve("user/a.json", Reply::Ok(user_index("studio/a")));
        server.serve("user/last.json", Reply::Ok(user_index("studio/last")));
        for url in URLS {
            store.add_user_source(url).unwrap();
        }
        let users = |index: &Index| index.sources().iter().filter_map(|s| s.user_url.clone()).collect::<Vec<_>>();
        let index = update(&store);
        assert_eq!(users(&index), [URLS[0], URLS[2]]);
        assert_eq!(index.problems().iter().map(|p| p.source.as_str()).collect::<Vec<_>>(), [URLS[1]]);

        let other = FontStore::new(dir.clone(), Caller::User);
        let remove = move || URLS[..2].iter().for_each(|url| other.remove_user_source(url).unwrap());
        server.serve("user/last.json", Reply::After(Arc::new(remove), user_index("studio/last")));
        let index = update(&store);
        assert_eq!(users(&index), [URLS[2]]);
        assert!(index.problems().is_empty(), "{:?}", index.problems());
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn unreadable_settings_during_a_later_download_keep_the_earlier_index() {
    const FIRST: &str = "https://fonts.example.org/a.json";
    const LAST: &str = "https://fonts.example.org/last.json";
    let server = Server::start();
    let (dir, store) = server.store("unreadable-settings");
    server.serve_release("a");
    server.serve_files("a");
    server.serve("user/a.json", Reply::Ok(user_index("studio/a")));
    let settings = dir.join("settings.json");
    let corrupt = move || std::fs::write(&settings, b"{not json").unwrap();
    server.serve("user/last.json", Reply::After(Arc::new(corrupt), user_index("studio/last")));
    store.add_user_source(FIRST).unwrap();
    store.add_user_source(LAST).unwrap();

    let index = store.refresh_indexes(&trust(), &Cancel::new()).unwrap();
    let users: Vec<_> = index.sources().iter().filter_map(|s| s.user_url.as_deref()).collect();
    assert_eq!(users, [FIRST]);
    let [problem] = index.problems() else { panic!("expected one problem: {:?}", index.problems()) };
    assert_eq!(problem.source, LAST);
    assert!(problem.error.contains("reading settings.json"), "{}", problem.error);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn canceling_a_user_source_download_cancels_the_call() {
    let pin = pin();
    for refresh in [true, false] {
        let server = Server::start();
        let (dir, store) = server.store("cancel-user-source");
        server.serve_release("a");
        server.serve_files("a");
        store.add_user_source("https://fonts.example.org/a.json").unwrap();
        let cancel = Cancel::new();
        let stop = cancel.clone();
        server.serve("user/a.json", Reply::After(Arc::new(move || stop.cancel()), user_index("studio/a")));

        let result = if refresh { store.refresh_indexes(&trust(), &cancel) } else { store.fetch_indexes(&pin, &cancel) };
        assert!(matches!(result, Err(Error::Cancelled)), "refresh: {refresh}, result: {result:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn an_older_or_bad_record_keeps_the_current_list_and_is_reported() {
    let server = Server::start();
    let (dir, store) = server.store("refuse");
    let trust = trust();
    server.serve_release("b");
    server.serve_files("b");
    store.refresh_indexes(&trust, &Cancel::new()).unwrap();

    // An older record: a rollback.
    server.serve_release("a");
    server.serve_files("a");
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list b");
    assert_eq!(kinds(&index), [ProblemKind::Rollback]);

    // A record with another record's signature, also on the second request.
    let (_, sig_a) = record("a");
    let (bytes_b, _) = record("b");
    let at = format!("gh/{REPO}/releases/latest/download");
    server.serve(&format!("{at}/index-pin.json"), Reply::Ok(bytes_b));
    server.serve(&format!("{at}/index-pin.json.sig"), Reply::Ok(sig_a));
    let before = server.requests().iter().filter(|r| r.ends_with("index-pin.json")).count();
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list b");
    assert_eq!(kinds(&index), [ProblemKind::NotVerified]);
    assert_eq!(server.requests().iter().filter(|r| r.ends_with("index-pin.json")).count(), before + 2, "fetched once more");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_list_whose_files_fail_the_chain_is_not_adopted() {
    let server = Server::start();
    let (dir, store) = server.store("chain");
    let trust = trust();
    server.serve_release("a");
    server.serve_files("a");
    store.refresh_indexes(&trust, &Cancel::new()).unwrap();

    // Record b, but the commit serves another sources.json.
    server.serve_release("b");
    server.serve_files("b");
    let at = format!("cdn/gh/{REPO}@{}/sources.json", commit("b"));
    server.serve(&at, Reply::Ok(sources("a")));
    server.serve(&format!("raw/{REPO}/{}/sources.json", commit("b")), Reply::Status(500));
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list a", "the list in use stays");
    assert_eq!(kinds(&index), [ProblemKind::Incomplete]);
    assert_eq!(store.current_indexes(&trust).issued(), Some(BASE + 1000), "the record wasn't saved");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn offline_falls_back_to_the_cache() {
    let server = Server::start();
    let (dir, store) = server.store("offline");
    let trust = trust();
    // Nothing published yet (404) is no failure.
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert!(index.problems().is_empty(), "{:?}", index.problems());

    // Nothing to fall back to yet.
    server.serve(&format!("gh/{REPO}/releases/latest/download/index-pin.json"), Reply::Status(503));
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_ne!(list_name(&index), "Test list a", "nothing saved yet");
    assert_eq!(kinds(&index), [ProblemKind::Unreachable]);

    server.serve_release("a");
    server.serve_files("a");
    store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    server.serve(&format!("gh/{REPO}/releases/latest/download/index-pin.json"), Reply::Status(503));
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!((list_name(&index), index.issued()), ("Test list a".into(), Some(BASE + 1000)));
    assert_eq!(kinds(&index), [ProblemKind::Unreachable]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn update_asks_at_most_once_a_day_and_only_with_downloads_on() {
    let server = Server::start();
    let (dir, store) = server.store("daily");
    let trust = trust();
    server.serve_release("a");
    server.serve_files("a");
    store.update_indexes(&trust, &Cancel::new()).unwrap();
    let requests = server.requests().len();
    assert!(requests > 0);

    let index = store.update_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list a");
    assert_eq!(server.requests().len(), requests, "checked a moment ago");

    let checked = dir.join("indexes").join(CHECKED);
    let day_ago = now_secs() - CHECK_INTERVAL - 1;
    std::fs::write(&checked, day_ago.to_string()).unwrap();
    store.update_indexes(&trust, &Cancel::new()).unwrap();
    assert!(server.requests().len() > requests, "a day later it asks again");

    let requests = server.requests().len();
    store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert!(server.requests().len() > requests, "the user's refresh doesn't wait");

    store.disable_network().unwrap();
    let requests = server.requests().len();
    assert!(matches!(store.refresh_indexes(&trust, &Cancel::new()), Err(Error::NetworkOff)));
    assert!(matches!(store.update_indexes(&trust, &Cancel::new()), Err(Error::NetworkOff)));
    assert_eq!(server.requests().len(), requests);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_preview_service_is_asked_first() {
    let server = Server::start();
    let (dir, store) = server.store("service");
    let trust = trust();
    store.set_preview_service(Some(&format!("{}svc", server.base))).unwrap();
    server.serve_record("svc/v1", "a");
    server.serve_release("b");
    server.serve_files("a");
    server.serve_files("b");
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list a", "the service's record wins");
    assert!(!server.requests().iter().any(|r| r.starts_with("/gh/")), "{:?}", server.requests());

    // A service that is as new as ours is enough, even when GitHub has a newer record: apps
    // adopt a list only once the mirror holds it.
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list a");
    server.serve_record("svc/v1", "b");
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list b");

    // The service is behind (an older record than ours): GitHub's is the one in use, quietly.
    server.serve_record("svc/v1", "a");
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list b");
    assert!(index.problems().is_empty(), "{:?}", index.problems());

    // The service is down: GitHub answers.
    server.serve("svc/v1/index-pin.json", Reply::Status(502));
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert!(index.problems().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_record_for_a_newer_format_asks_for_an_app_update() {
    let server = Server::start();
    let (dir, store) = server.store("reader");
    let trust = trust();
    server.serve_release("a");
    server.serve_files("a");
    store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    let at = format!("gh/{REPO}/releases/latest/download");
    server.serve(&format!("{at}/index-pin.json"), Reply::Ok(include_bytes!("../../../tests/it/signed/record-reader.json").to_vec()));
    server.serve(&format!("{at}/index-pin.json.sig"), Reply::Ok(include_bytes!("../../../tests/it/signed/record-reader.json.sig").to_vec()));
    let index = store.refresh_indexes(&trust, &Cancel::new()).unwrap();
    assert_eq!(list_name(&index), "Test list a");
    assert_eq!(kinds(&index), [ProblemKind::NeedsNewerApp]);
    let _ = std::fs::remove_dir_all(dir);
}
