use std::cell::RefCell;
use std::collections::VecDeque;

use super::{Client, Encoding, Error, MAX_DOWNLOAD, Resolution, Response, Transport};
use std::sync::atomic::{AtomicBool, Ordering};

struct Fake {
    responses: RefCell<VecDeque<Response>>,
    requests: RefCell<Vec<String>>,
}

impl Fake {
    fn new(responses: Vec<Response>) -> Self {
        Self { responses: RefCell::new(responses.into()), requests: RefCell::new(vec![]) }
    }
}

impl Transport for Fake {
    fn get(&self, url: &str, _: usize, _: &AtomicBool) -> Result<Response, Error> {
        self.requests.borrow_mut().push(url.to_owned());
        self.responses.borrow_mut().pop_front().ok_or(Error::Network)
    }
}

fn ok(data: impl Into<Vec<u8>>) -> Response {
    Response { status: 200, location: None, data: data.into() }
}

fn redirect(location: &str) -> Response {
    Response { status: 302, location: Some(location.into()), data: vec![] }
}

fn fixture() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "totalResults": 2,
        "assets": [{
            "id":"Clay005", "title":"Clay", "type":"material",
            "thumbnails":{"256-PNG": "https://acg-media.struffelproductions.com/file/ambientCG-Web/media/thumbnail/256-PNG/Clay005.png"},
            "downloads":[
                {"attributes":"1K-JPG","extension":"zip","url":"https://ambientcg.com/get?file=Clay005_1K-JPG.zip","size":6},
                {"attributes":"2K-PNG","extension":"zip","url":"https://ambientcg.com/get?file=Clay005_2K-PNG.zip","size":10},
                {"attributes":"4K-PNG","extension":"zip","url":"https://ambientcg.com/get?file=Clay005_4K-PNG.zip","size":MAX_DOWNLOAD+1},
                {"attributes":"1K-PNG","extension":"zip","url":"https://ambientcg.com.evil.test/get?file=Clay005_1K-PNG.zip","size":4},
            ]
        }]
    }))
    .unwrap()
}

#[test]
fn catalog_and_selected_download_are_bounded_to_supported_materials() {
    let client = Client::new(Fake::new(vec![
        ok(fixture()),
        ok(b"preview".to_vec()),
        redirect("https://acg-download.struffelproductions.com/file/ambientCG-Web/download/Clay005/file.zip"),
        ok(b"PK\x03\x04xy".to_vec()),
    ]));
    let cancel = AtomicBool::new(false);
    let page = client.search("wood&include=unexpected", 0, &cancel).unwrap();
    assert_eq!(page.next_offset, Some(1));
    let material = &page.materials[0];
    assert_eq!(material.credit_url(), "https://ambientcg.com/a/Clay005");
    assert_eq!(material.downloads().len(), 2);
    assert_eq!(material.downloads()[0].resolution(), Resolution::OneK);
    assert_eq!(material.downloads()[1].encoding(), Encoding::Png);
    assert_eq!(client.preview(material, &cancel).unwrap(), Some(b"preview".to_vec()));
    assert_eq!(client.download(&material.downloads()[0], &cancel).unwrap(), b"PK\x03\x04xy");
    let requests = client.transport.requests.borrow();
    assert!(requests[0].contains("q=wood%26include%3Dunexpected"));
    assert_eq!(requests.len(), 4);
}

#[test]
fn every_redirect_is_validated_before_another_request() {
    let cancel = AtomicBool::new(false);
    for target in [
        "http://ambientcg.com/api/v3/assets",
        "https://ambientcg.com.evil.test/api/v3/assets",
        "https://ambientcg.com:444/api/v3/assets",
        "https://127.0.0.1/api/v3/assets",
        "https://ambientcg.com/get",
        "https://ambientcg.com@other.test/api/v3/assets",
    ] {
        let client = Client::new(Fake::new(vec![redirect(target)]));
        assert!(matches!(client.search("clay", 0, &cancel), Err(Error::Destination)));
        assert_eq!(client.transport.requests.borrow().len(), 1);
    }
    let client = Client::new(Fake::new(vec![ok(fixture()), redirect("https://other.test/a.zip")]));
    let page = client.search("clay", 0, &cancel).unwrap();
    assert!(matches!(client.download(&page.materials[0].downloads()[0], &cancel), Err(Error::Destination)));
    assert_eq!(client.transport.requests.borrow().len(), 2);
}

#[test]
fn cancellation_and_wrong_archive_size_fail_before_installation() {
    let client = Client::new(Fake::new(vec![ok(fixture()), ok(b"PK\x03\x04xy!".to_vec()), ok(b"PK\x03\x04x".to_vec())]));
    assert!(matches!(client.search("clay", 0, &AtomicBool::new(true)), Err(Error::Cancelled)));
    assert!(client.transport.requests.borrow().is_empty());
    let cancel = AtomicBool::new(false);
    let page = client.search("clay", 0, &cancel).unwrap();
    let download = &page.materials[0].downloads()[0];
    assert!(matches!(client.download(download, &cancel), Err(Error::Limit)));
    assert!(matches!(client.download(download, &cancel), Err(Error::Invalid)));
}

/// Sets the cancel flag during the request when `cancels`, then fails.
struct Failing {
    cancels: bool,
}

impl Transport for Failing {
    fn get(&self, _: &str, _: usize, cancel: &AtomicBool) -> Result<Response, Error> {
        if self.cancels {
            cancel.store(true, Ordering::Relaxed);
        }
        Err(Error::Network)
    }
}

#[test]
fn a_request_that_fails_after_a_cancel_is_cancelled() {
    let cancelled = Client::new(Failing { cancels: true });
    assert!(matches!(cancelled.search("clay", 0, &AtomicBool::new(false)), Err(Error::Cancelled)));
    let failed = Client::new(Failing { cancels: false });
    assert!(matches!(failed.search("clay", 0, &AtomicBool::new(false)), Err(Error::Network)));
}

#[test]
fn lookup_requires_an_exact_material_id() {
    let cancel = AtomicBool::new(false);
    let client = Client::new(Fake::new(vec![ok(fixture()), ok(fixture())]));
    assert!(matches!(client.lookup("Clay005&other=1", &cancel), Err(Error::Invalid)));
    assert!(client.transport.requests.borrow().is_empty());
    assert_eq!(client.lookup("Clay005", &cancel).unwrap().id(), "Clay005");
    assert!(matches!(client.lookup("Clay006", &cancel), Err(Error::Invalid)));
}
