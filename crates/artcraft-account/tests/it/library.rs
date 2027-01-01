use crate::fake::{CHECK, SESSION, TestClock, busy, cut_off, json, signed_in, status};
use crate::server::{Recorded, Reply, Server};
use crate::stores::TestStore;
use craft_artcraft_account::{
    AccountConfig, ArtCraftAccount, CancelToken, Clock, ErrorKind, Library, LibraryPage, LibraryView, Picture, PictureFormat, Session,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, UNIX_EPOCH};

const ALL: &str = "/v1/media_files/list/user/mira?";
const UNFILED: &str = "/v1/folders/media_files_without_folder?";
const FOLDERS: &str = "/v1/folders/list_all?";
const IN_FOLDER: &str = "/v1/folders/media_files/folder_1?";
/// In every picture address, so a test can look for it where it must not be.
pub const PATH: &str = "/media/needle-path";

pub struct Shelf {
    pub server: Server,
    pub library: Library,
    clock: Arc<TestClock>,
}

impl Shelf {
    /// A service that gives `answer` and, where that has none, a working session.
    pub fn new(answer: impl Fn(&Recorded) -> Option<Reply> + Send + Sync + 'static) -> Self {
        let server = Server::start(move |request| match answer(request) {
            Some(reply) => reply,
            None if request.path == CHECK && request.header("session") == Some(SESSION) => signed_in("mira"),
            None => status(404),
        });
        let clock = Arc::new(TestClock::default());
        let mut config = AccountConfig::new(server.url.as_str());
        config.clock = clock.clone();
        Self { library: library_of(config), server, clock }
    }

    /// A service that gives `body` for every address that starts with `path`.
    fn with(path: &'static str, body: Value) -> Self {
        Self::new(move |request| request.path.starts_with(path).then(|| json(&body.to_string())))
    }

    pub fn first(&self, view: &LibraryView) -> LibraryPage {
        self.library.first_page(view, &CancelToken::new()).unwrap()
    }

    fn first_error(&self, view: &LibraryView) -> ErrorKind {
        self.library.first_page(view, &CancelToken::new()).unwrap_err().kind
    }

    fn after(&self, page: &LibraryPage) -> LibraryPage {
        self.library.next_page(page.next.as_ref().unwrap(), &CancelToken::new()).unwrap()
    }

    fn asked(&self, path: &str) -> Vec<String> {
        self.server.recorded().into_iter().map(|request| request.path).filter(|asked| asked.starts_with(path)).collect()
    }

    /// The first folder of a service that lists one.
    fn folder(&self) -> LibraryView {
        LibraryView::Folder(self.library.folders(&CancelToken::new()).unwrap().remove(0).id)
    }
}

fn library_of(config: AccountConfig) -> Library {
    let session = Session::load(&TestStore::holding(Some(SESSION))).unwrap().unwrap();
    ArtCraftAccount::new(config).unwrap().library(&session)
}

/// A picture as every list gives it.
pub fn entry(id: &str, host: &str) -> Value {
    json!({
        "token": id,
        "media_class": "image",
        "media_type": "png",
        "media_links": {
            "cdn_url": format!("{host}{PATH}/{id}.png"),
            "maybe_thumbnail_template": format!("{host}/small/width={{WIDTH}},quality=95{PATH}/{id}.png"),
        },
        "maybe_title": null,
        "created_at": "2026-12-12T10:42:00Z",
    })
}

/// `entry` with other fields.
fn entry_with(id: &str, change: Value) -> Value {
    let mut entry = entry(id, "http://127.0.0.1:1");
    entry.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
    entry
}

fn plain(id: &str) -> Value {
    entry(id, "http://127.0.0.1:1")
}

fn numbered(entries: &[Value], current: u64, total: u64) -> Value {
    json!({ "success": true, "results": entries, "pagination": { "current": current, "total_page_count": total } })
}

fn marked(entries: &[Value], mark: Option<&str>) -> Value {
    json!({ "success": true, "media_files": entries, "maybe_cursor": mark })
}

fn one_folder() -> Value {
    json!({ "success": true, "folders": [{ "token": "folder_1", "name": "Foxes", "maybe_parent_folder_token": null, "is_orphaned": false }], "maybe_cursor": null })
}

/// A service with one folder, whose pages come in this order.
fn folder_pages(pages: Vec<Value>) -> Shelf {
    let given = AtomicUsize::new(0);
    Shelf::new(move |request| {
        if request.path.starts_with(FOLDERS) {
            return Some(json(&one_folder().to_string()));
        }
        let page = request.path.starts_with(IN_FOLDER).then(|| given.fetch_add(1, Ordering::SeqCst))?;
        pages.get(page).map(|page| json(&page.to_string()))
    })
}

fn ids(page: &LibraryPage) -> Vec<&str> {
    page.pictures.iter().map(|picture| picture.id.as_str()).collect()
}

#[test]
fn a_tile_gets_the_title_the_date_the_size_and_the_kind() {
    let whole = json!({ "maybe_title": " Red\nfox ", "maybe_frame_width": 640, "maybe_frame_height": 480 });
    let bare = json!({ "media_type": "webp", "created_at": "soon", "maybe_frame_width": 640, "media_links": { "cdn_url": "x" } });
    let shelf = Shelf::with(ALL, numbered(&[entry_with("m_1", whole), entry_with("m_2", bare)], 0, 1));
    let page = shelf.first(&LibraryView::AllPictures);
    let [fox, other] = page.pictures.as_slice() else { panic!("two pictures") };
    assert_eq!((fox.title.as_deref(), fox.size, fox.format), (Some("Red fox"), Some((640, 480)), Some(PictureFormat::Png)));
    let made = "2026-12-12T10:42:00Z".parse::<jiff::Timestamp>().unwrap().as_second();
    assert_eq!(fox.created, Some(UNIX_EPOCH + Duration::from_secs(made.unsigned_abs())));
    assert!(fox.has_thumbnail());
    assert_eq!((&other.title, other.created, other.size, other.format), (&None, None, None, Some(PictureFormat::WebP)));
    assert!(!other.has_thumbnail());
    assert_eq!(page.account.username, "mira");
}

#[test]
fn all_pictures_ends_where_the_server_says_and_gives_no_picture_twice() {
    let shelf = Shelf::new(|request| {
        let page = |entries: &[Value], index| Some(json(&numbered(entries, index, 3).to_string()));
        match request.path.strip_prefix(ALL)? {
            query if query.contains("page_index=0&") => page(&[plain("m_3"), plain("m_2")], 0),
            // A new picture moved the pages, so one comes again.
            query if query.contains("page_index=1&") => page(&[plain("m_2"), plain("m_1")], 1),
            // The server counts one page too many.
            _ => page(&[], 2),
        }
    });
    let first = shelf.first(&LibraryView::AllPictures);
    assert_eq!(ids(&first), ["m_3", "m_2"]);
    let second = shelf.after(&first);
    assert_eq!(ids(&second), ["m_1"]);
    let last = shelf.after(&second);
    assert!(last.pictures.is_empty() && last.next.is_none());
    for asked in shelf.asked(ALL) {
        assert!(asked.contains("filter_media_classes=image") && asked.contains("include_user_uploads=true"), "{asked}");
    }
}

#[test]
fn an_empty_library_an_ended_session_no_connection_and_a_damaged_answer_differ() {
    let empty = Shelf::with(ALL, numbered(&[], 0, 1)).first(&LibraryView::AllPictures);
    assert!(empty.pictures.is_empty() && empty.next.is_none() && empty.unreadable == 0);

    for ended in [|| json(r#"{"success":true,"logged_in":false}"#), || status(401)] {
        let shelf = Shelf::new(move |request| (request.path == CHECK).then(ended));
        assert_eq!(shelf.first_error(&LibraryView::AllPictures), ErrorKind::Auth);
        assert!(shelf.asked(ALL).is_empty(), "no list without a session");
    }

    let closed = Server::closed();
    let gone = library_of(AccountConfig::new(closed.url.as_str()));
    let failed = gone.first_page(&LibraryView::AllPictures, &CancelToken::new()).unwrap_err();
    assert_eq!(failed.kind, ErrorKind::Network);

    let without_pages = json!({ "success": true, "results": [] });
    let wrong_page = numbered(&[], 4, 9);
    let without_list = json!({ "success": true, "pagination": { "current": 0, "total_page_count": 1 } });
    for damaged in [without_pages, wrong_page, without_list] {
        assert_eq!(Shelf::with(ALL, damaged).first_error(&LibraryView::AllPictures), ErrorKind::Provider);
    }
}

#[test]
fn a_check_without_an_answer_does_not_sign_the_person_out() {
    for lost in [|| status(500), cut_off] {
        let shelf = Shelf::new(move |request| (request.path == CHECK).then(lost));
        let kind = shelf.first_error(&LibraryView::AllPictures);
        assert!(matches!(kind, ErrorKind::Provider | ErrorKind::Network), "{kind:?}");
        assert!(shelf.asked(ALL).is_empty());
    }
}

/// A list of many pages, for a session that is what `later` says from the second check on.
fn long_list(later: fn() -> Reply) -> Shelf {
    let checks = AtomicUsize::new(0);
    Shelf::new(move |request| {
        if request.path == CHECK {
            return (checks.fetch_add(1, Ordering::SeqCst) > 0).then(later);
        }
        let index: u64 = request.path.split_once("page_index=")?.1.split('&').next()?.parse().ok()?;
        Some(json(&numbered(&[plain(&format!("m_{index}"))], index, 9).to_string()))
    })
}

#[test]
fn a_later_page_checks_the_session_again_after_a_minute() {
    let shelf = long_list(|| json(r#"{"success":true,"logged_in":false}"#));
    let first = shelf.first(&LibraryView::AllPictures);
    shelf.clock.pause(Duration::from_secs(60), None);
    let second = shelf.after(&first);
    assert_eq!((ids(&second), shelf.asked(CHECK).len()), (vec!["m_1"], 1));

    shelf.clock.pause(Duration::from_secs(1), None);
    let ended = shelf.library.next_page(second.next.as_ref().unwrap(), &CancelToken::new()).unwrap_err();
    assert_eq!(ended.kind, ErrorKind::Auth);
    assert_eq!(shelf.asked(ALL).len(), 2, "no list for an ended session");
}

#[test]
fn a_refresh_checks_the_session_every_time() {
    let shelf = long_list(|| json(r#"{"success":true,"logged_in":false}"#));
    shelf.first(&LibraryView::AllPictures);
    assert_eq!(shelf.first_error(&LibraryView::AllPictures), ErrorKind::Auth);
}

#[test]
fn a_session_that_one_of_two_checks_found_ended_is_checked_again() {
    // Which of the two finds the end: the one that began first, or the one that is answered first.
    // The clock can show the same time for both.
    for (earlier_finds_it, apart) in [(false, 1), (true, 1), (false, 0), (true, 0)] {
        let (arrived, second_check) = mpsc::channel();
        let (go, gate) = mpsc::channel();
        let (checks, gate) = (AtomicUsize::new(0), Mutex::new(gate));
        let shelf = Shelf::new(move |request| {
            if request.path == CHECK {
                let check = checks.fetch_add(1, Ordering::SeqCst);
                if check == 1 {
                    arrived.send(()).unwrap();
                    gate.lock().unwrap().recv().unwrap();
                }
                let works = check == 0 || check == if earlier_finds_it { 2 } else { 1 };
                return (!works).then(|| json(r#"{"success":true,"logged_in":false}"#));
            }
            Some(json(&numbered(&[plain("m_0")], 0, 9).to_string()))
        });
        let first = shelf.first(&LibraryView::AllPictures);
        let library = shelf.library.clone();
        let earlier = std::thread::spawn(move || library.first_page(&LibraryView::AllPictures, &CancelToken::new()));
        second_check.recv().unwrap();
        shelf.clock.pause(Duration::from_secs(apart), None);
        let later = shelf.library.first_page(&LibraryView::AllPictures, &CancelToken::new());
        go.send(()).unwrap();
        let earlier = earlier.join().unwrap();
        assert_eq!((earlier.is_err(), later.is_err()), (earlier_finds_it, !earlier_finds_it));

        let ended = shelf.library.next_page(first.next.as_ref().unwrap(), &CancelToken::new()).unwrap_err();
        assert_eq!((ended.kind, shelf.asked(CHECK).len()), (ErrorKind::Auth, 4), "{earlier_finds_it}, {apart} s apart");
    }
}

#[test]
fn an_answer_with_more_pictures_than_were_asked_for_is_an_error() {
    let entries: Vec<Value> = (0..61).map(|index| plain(&format!("m_{index}"))).collect();
    let lists = move |count: usize| {
        let (all, folder) = (numbered(&entries[..count], 0, 1).to_string(), marked(&entries[..count], None).to_string());
        Shelf::new(move |request| match request.path.as_str() {
            path if path.starts_with(ALL) => Some(json(&all)),
            path if path.starts_with(UNFILED) || path.starts_with(IN_FOLDER) => Some(json(&folder)),
            path if path.starts_with(FOLDERS) => Some(json(&one_folder().to_string())),
            _ => None,
        })
    };
    let (full, over) = (lists(60), lists(61));
    for view in [LibraryView::AllPictures, LibraryView::NotInFolder, full.folder()] {
        assert_eq!(full.first(&view).pictures.len(), 60, "{view:?}");
        assert_eq!(over.first_error(&view), ErrorKind::Provider, "{view:?}");
    }
}

#[test]
fn a_list_does_not_go_on_for_another_account() {
    let shelf = long_list(|| json(r#"{"success":true,"logged_in":true,"user":{"user_token":"user_2","username":"mira"}}"#));
    let first = shelf.first(&LibraryView::AllPictures);
    shelf.clock.pause(Duration::from_secs(61), None);
    let other = shelf.library.next_page(first.next.as_ref().unwrap(), &CancelToken::new()).unwrap_err();
    assert_eq!(other.kind, ErrorKind::OtherAccount);
    assert_eq!(shelf.first(&LibraryView::AllPictures).account.id, "user_2");
}

#[test]
fn a_folder_shows_pictures_only_and_counts_what_it_cannot_read() {
    let entries = [
        entry_with("m_1", json!({ "is_intermediate_system_file": false })),
        entry_with("m_2", json!({ "is_intermediate_system_file": true })),
        entry_with("m_3", json!({ "media_class": "video" })),
        entry_with("m_4", json!({ "media_class": "hologram" })),
        entry_with("m_5", json!({ "media_links": {} })),
        entry_with("m_6", json!({ "media_class": null })),
        entry_with("", json!({})),
    ];
    let shelf = folder_pages(vec![marked(&entries, None)]);
    let page = shelf.first(&shelf.folder());
    assert_eq!((ids(&page), page.unreadable), (vec!["m_1"], 3));
    assert!(page.next.is_none());
}

#[test]
fn pages_without_a_picture_are_passed_over_a_few_at_a_time() {
    let video = [entry_with("m_0", json!({ "media_class": "video" }))];
    let mut pages: Vec<Value> = (0..6).map(|n| marked(&video, Some(&format!("mark {n}")))).collect();
    pages.push(marked(&[plain("m_1")], None));
    let shelf = folder_pages(pages);
    let first = shelf.first(&shelf.folder());
    assert!(first.pictures.is_empty() && first.next.is_some(), "the list goes on");
    let before = shelf.asked(IN_FOLDER).len();
    assert!(before < 7);
    let second = shelf.after(&first);
    assert_eq!(ids(&second), ["m_1"]);
    assert!(second.next.is_none());
    // Each request carries the mark of the answer before it, in a form an address can hold.
    let asked = shelf.asked(IN_FOLDER);
    assert!(!asked[0].contains("cursor="));
    for (n, address) in asked[1..].iter().enumerate() {
        assert!(address.ends_with(&format!("&cursor=mark%20{n}")), "{address}");
    }
}

#[test]
fn a_folder_whose_pages_go_round_is_an_error() {
    // The third answer leads back to the second page.
    let pages = [Some("mark a"), Some("mark b"), Some("mark a")].map(|mark| marked(&[], mark)).to_vec();
    let shelf = folder_pages(pages);
    assert_eq!(shelf.first_error(&shelf.folder()), ErrorKind::Provider);
    assert_eq!(shelf.asked(IN_FOLDER).len(), 3);

    // Each page has a new picture, so every one is read by a call of its own, the third included.
    let pages = [("m_1", "mark a"), ("m_2", "mark b"), ("m_3", "mark a")].map(|(id, mark)| marked(&[plain(id)], Some(mark))).to_vec();
    let shelf = folder_pages(pages);
    let third = shelf.after(&shelf.after(&shelf.first(&shelf.folder())));
    assert_eq!(ids(&third), ["m_3"]);
    let round = shelf.library.next_page(third.next.as_ref().unwrap(), &CancelToken::new()).unwrap_err();
    assert_eq!((round.kind, shelf.asked(IN_FOLDER).len()), (ErrorKind::Provider, 3));
}

#[test]
fn a_folder_list_whose_pages_go_round_is_an_error() {
    let answers = AtomicUsize::new(0);
    let shelf = Shelf::new(move |request| {
        let mark = ["mark a", "mark b"][request.path.starts_with(FOLDERS).then(|| answers.fetch_add(1, Ordering::SeqCst))? % 2];
        Some(json(&json!({ "success": true, "folders": [], "maybe_cursor": mark }).to_string()))
    });
    assert_eq!(shelf.library.folders(&CancelToken::new()).unwrap_err().kind, ErrorKind::Provider);
    assert_eq!(shelf.asked(FOLDERS).len(), 3);
}

#[test]
fn pictures_in_no_folder_have_a_list_of_their_own() {
    let shelf = Shelf::with(UNFILED, marked(&[plain("m_1")], None));
    assert_eq!(ids(&shelf.first(&LibraryView::NotInFolder)), ["m_1"]);
    assert!(shelf.asked(UNFILED)[0].contains("filter_media_class=image"));
}

#[test]
fn a_folder_that_is_gone_is_not_an_empty_folder() {
    let shelf = folder_pages(Vec::new());
    assert_eq!(shelf.first_error(&shelf.folder()), ErrorKind::Gone);
}

#[test]
fn every_page_of_folder_names_is_read() {
    let shelf = Shelf::new(|request| {
        let query = request.path.strip_prefix(FOLDERS)?;
        let folder = |id: &str, name: &str, parent: Option<&str>, orphaned: bool| json!({ "token": id, "name": name, "maybe_parent_folder_token": parent, "is_orphaned": orphaned });
        let (folders, mark) = if query.contains("cursor=second") {
            (vec![folder("f_1", "Animals", None, false), folder("f_3", "Lost", Some("f_1"), true)], None)
        } else {
            (vec![folder("f_2", "Foxes", Some("f_1"), false)], Some("second"))
        };
        Some(json(&json!({ "success": true, "folders": folders, "maybe_cursor": mark }).to_string()))
    });
    let folders = shelf.library.folders(&CancelToken::new()).unwrap();
    let menu: Vec<_> = folders.iter().map(|folder| (folder.name.as_str(), folder.depth)).collect();
    assert_eq!(menu, [("Animals", 0), ("Foxes", 1), ("Lost", 0)]);
}

#[test]
fn a_list_of_folders_that_does_not_end_is_an_error() {
    let same = json!({ "success": true, "folders": [], "maybe_cursor": "again" });
    let shelf = Shelf::with(FOLDERS, same);
    assert_eq!(shelf.library.folders(&CancelToken::new()).unwrap_err().kind, ErrorKind::Provider);
    assert_eq!(shelf.asked(FOLDERS).len(), 2, "the same mark twice ends it");

    let marks = AtomicUsize::new(0);
    let shelf = Shelf::new(move |request| {
        let mark = request.path.starts_with(FOLDERS).then(|| marks.fetch_add(1, Ordering::SeqCst).to_string())?;
        Some(json(&json!({ "success": true, "folders": [], "maybe_cursor": mark }).to_string()))
    });
    assert_eq!(shelf.library.folders(&CancelToken::new()).unwrap_err().kind, ErrorKind::Provider);
}

#[test]
fn up_to_ten_thousand_folders_are_listed_however_they_come() {
    let folders = |from: usize, to: usize| -> Vec<Value> { (from..to).map(|n| json!({ "token": format!("f_{n}"), "name": "Foxes" })).collect() };
    let list = |first: Vec<Value>, second: Vec<Value>| {
        let answer = |folders: Vec<Value>, mark: Option<&str>| json!({ "success": true, "folders": folders, "maybe_cursor": mark }).to_string();
        let (first, second) = (answer(first, Some("second")), answer(second, None));
        let shelf = Shelf::new(move |request| {
            let query = request.path.strip_prefix(FOLDERS)?;
            Some(json(if query.contains("cursor=second") { &second } else { &first }))
        });
        shelf.library.folders(&CancelToken::new()).map(|folders| folders.len()).map_err(|error| error.kind)
    };
    assert_eq!(list(folders(0, 9_999), folders(9_999, 10_000)), Ok(10_000));
    assert_eq!(list(folders(0, 10_001), Vec::new()), Err(ErrorKind::Provider));
    assert_eq!(list(folders(0, 9_999), folders(9_999, 10_001)), Err(ErrorKind::Provider));
}

#[test]
fn folders_need_a_session_and_whole_names() {
    let ended = Shelf::new(|request| request.path.starts_with(FOLDERS).then(|| status(401)));
    assert_eq!(ended.library.folders(&CancelToken::new()).unwrap_err().kind, ErrorKind::Auth);
    let unread = Shelf::new(|request| (request.path == CHECK).then(|| status(401)));
    assert_eq!(unread.library.folders(&CancelToken::new()).unwrap_err().kind, ErrorKind::Auth);
    assert!(unread.asked(FOLDERS).is_empty());
    let nameless = Shelf::with(FOLDERS, json!({ "success": true, "folders": [{ "token": "f_1" }], "maybe_cursor": null }));
    assert_eq!(nameless.library.folders(&CancelToken::new()).unwrap_err().kind, ErrorKind::Provider);
}

#[test]
fn a_page_of_long_entries_is_read_and_an_endless_one_is_not() {
    let list = |size: usize| numbered(&[entry_with("m_1", json!({ "maybe_text_transcript": "a".repeat(size) }))], 0, 1);
    assert_eq!(ids(&Shelf::with(ALL, list(512 * 1024)).first(&LibraryView::AllPictures)), ["m_1"]);
    assert_eq!(Shelf::with(ALL, list(5 * 1024 * 1024)).first_error(&LibraryView::AllPictures), ErrorKind::Provider);
}

/// The first bytes of a PNG of this size, which hold all that is looked at.
pub fn png(width: u32, height: u32) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(), &width.to_be_bytes(), &height.to_be_bytes(), &[8, 6, 0, 0, 0]].concat()
}

pub fn file(bytes: &[u8]) -> Reply {
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len());
    Reply::Raw([head.as_bytes(), bytes].concat())
}

/// A picture host and a library whose only picture is there.
pub fn one_picture(answer: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> (Server, Shelf, Picture) {
    let host = Server::start(answer);
    let shelf = Shelf::with(ALL, numbered(&[entry("m_1", &host.url)], 0, 1));
    let picture = shelf.first(&LibraryView::AllPictures).pictures.remove(0);
    (host, shelf, picture)
}

#[test]
fn a_picture_comes_from_the_picture_host_without_the_session() {
    let (host, shelf, picture) = one_picture(|_| file(&png(640, 480)));
    let whole = shelf.library.download(&picture, &CancelToken::new()).unwrap();
    assert_eq!((whole.format, whole.bytes), (PictureFormat::Png, png(640, 480)));
    let small = shelf.library.thumbnail(&picture, &CancelToken::new()).unwrap().unwrap();
    assert_eq!(small.format, PictureFormat::Png);

    let asked = host.recorded();
    assert_eq!(asked[0].path, format!("{PATH}/m_1.png"));
    assert!(asked[1].path.contains("width=256,"), "{}", asked[1].path);
    for request in asked {
        assert!(request.header("session").is_none() && request.header("cookie").is_none());
    }
    let list = shelf.server.recorded().into_iter().find(|request| request.path.starts_with(ALL)).unwrap();
    assert_eq!(list.header("session"), Some(SESSION));
}

#[test]
fn a_picture_without_a_small_version_asks_for_nothing() {
    let links = json!({ "media_links": { "cdn_url": "http://127.0.0.1:1/a.webp", "maybe_thumbnail_template": null } });
    let shelf = Shelf::with(ALL, numbered(&[entry_with("m_1", links)], 0, 1));
    let picture = shelf.first(&LibraryView::AllPictures).pictures.remove(0);
    assert_eq!(shelf.library.thumbnail(&picture, &CancelToken::new()).unwrap(), None);
}

#[test]
fn each_way_a_download_fails_has_its_own_error() {
    const MIB: usize = 1024 * 1024;
    let page = || file(b"<html>not a picture</html>");
    let long = |length: usize| Reply::Raw(format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n").into_bytes());
    let cases: [(fn() -> Reply, ErrorKind); 8] = [
        (|| status(404), ErrorKind::Gone),
        // Only the account service can say that a session has ended.
        (|| status(401), ErrorKind::Provider),
        (|| busy("7"), ErrorKind::RateLimited),
        (cut_off, ErrorKind::Network),
        (|| file(&png(20_000, 20_000)), ErrorKind::TooLarge),
        (|| file(b"\x89PNG\r\n\x1a\nshort"), ErrorKind::NotAPicture),
        (|| file(b"BM a kind the library does not give"), ErrorKind::NotAPicture),
        (|| file(b""), ErrorKind::NotAPicture),
    ];
    let failure = |reply: Box<dyn Fn() -> Reply + Send + Sync>| {
        let (_host, shelf, picture) = one_picture(move |_| reply());
        shelf.library.download(&picture, &CancelToken::new()).unwrap_err()
    };
    for (n, (reply, kind)) in cases.into_iter().enumerate() {
        assert_eq!(failure(Box::new(reply)).kind, kind, "case {n}");
    }
    assert_eq!(failure(Box::new(page)).kind, ErrorKind::NotAPicture);
    assert_eq!(failure(Box::new(move || long(33 * MIB))).kind, ErrorKind::TooLarge);
    assert_eq!(failure(Box::new(|| busy("7"))).retry_after_secs, Some(7));

    // A small picture has a lower limit.
    let (_host, shelf, picture) = one_picture(|_| file(&[png(256, 256), vec![0; 3 * MIB]].concat()));
    assert_eq!(shelf.library.thumbnail(&picture, &CancelToken::new()).unwrap_err().kind, ErrorKind::TooLarge);
    shelf.library.download(&picture, &CancelToken::new()).unwrap();
}

#[test]
fn a_whole_picture_and_a_small_one_have_their_own_time_limit() {
    let (_host, shelf, picture) = one_picture(|_| file(&png(640, 480)));
    let no_time = Duration::from_nanos(1);
    let library = |change: fn(&mut AccountConfig, Duration)| {
        let mut config = AccountConfig::new(shelf.server.url.as_str());
        change(&mut config, no_time);
        library_of(config)
    };
    let cancel = CancelToken::new();

    let hurried = library(|config, time| config.request_timeout = time);
    assert_eq!(hurried.thumbnail(&picture, &cancel).unwrap_err().kind, ErrorKind::Network);
    hurried.download(&picture, &cancel).unwrap();

    let hurried = library(|config, time| config.download_timeout = time);
    assert_eq!(hurried.download(&picture, &cancel).unwrap_err().kind, ErrorKind::Network);
    hurried.thumbnail(&picture, &cancel).unwrap();
}

#[test]
fn a_picture_at_another_address_is_not_opened() {
    let elsewhere = Arc::new(Server::start(|_| file(&png(1, 1))));
    let to = format!("{}/a.png", elsewhere.url);
    let (_host, shelf, picture) = one_picture(move |_| Reply::JsonWith(302, vec![("Location", to.clone())], String::new()));
    assert_eq!(shelf.library.download(&picture, &CancelToken::new()).unwrap_err().kind, ErrorKind::UnknownAddress);
    assert_eq!(elsewhere.count(), 0);

    let links = json!({ "media_links": { "cdn_url": "https://pictures.example/a.png" } });
    let shelf = Shelf::with(ALL, numbered(&[entry_with("m_1", links)], 0, 1));
    let picture = shelf.first(&LibraryView::AllPictures).pictures.remove(0);
    assert_eq!(shelf.library.download(&picture, &CancelToken::new()).unwrap_err().kind, ErrorKind::UnknownAddress);
}

#[test]
fn a_cancel_during_an_answer_ends_a_list_and_a_download() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let shelf = Shelf::new(move |request| {
        request.path.starts_with(ALL).then(|| {
            press.cancel();
            Reply::Held("{".to_owned())
        })
    });
    let stopped = shelf.library.first_page(&LibraryView::AllPictures, &cancel).unwrap_err();
    assert_eq!(stopped.kind, ErrorKind::Cancelled);

    let cancel = CancelToken::new();
    let press = cancel.clone();
    let (_host, shelf, picture) = one_picture(move |_| {
        press.cancel();
        Reply::Held("\u{1}".to_owned())
    });
    assert_eq!(shelf.library.download(&picture, &cancel).unwrap_err().kind, ErrorKind::Cancelled);
}

#[test]
fn a_cancelled_token_sends_nothing() {
    let (host, shelf, picture) = one_picture(|_| file(&png(1, 1)));
    let before = shelf.server.count();
    let cancel = CancelToken::new();
    cancel.cancel();
    let library = &shelf.library;
    let results = [
        library.first_page(&LibraryView::NotInFolder, &cancel).map(drop),
        library.folders(&cancel).map(drop),
        library.thumbnail(&picture, &cancel).map(drop),
        library.download(&picture, &cancel).map(drop),
    ];
    for result in results {
        assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    }
    assert_eq!((shelf.server.count(), host.count()), (before, 0));
}
