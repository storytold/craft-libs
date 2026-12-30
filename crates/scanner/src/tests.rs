use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;
use crate::client::{ManualClock, Wait, Worker, XML_LIMIT, fail_worker_start};

// The OS can reuse a listener's port while a previous device is still cooling down.
// Each simulated device gets its own identity, shared by all jobs against that fixture.
fn fixture_scanner(listener: &TcpListener) -> Scanner {
    static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    Scanner::new(&format!("http://{}/fixture-{id}/eSCL", listener.local_addr().unwrap())).unwrap().with_device_id(&format!("fixture-{id}"))
}

// The scripts describe paths relative to a fixture's own service root.
fn fixture_request(line: &mut String) -> String {
    let Some((_, rest)) = line.split_once(" /fixture-") else { return String::new() };
    let (id, _) = rest.split_once("/eSCL/").expect("request under fixture service");
    let prefix = format!("/fixture-{}", id.parse::<usize>().unwrap());
    *line = line.replacen(&prefix, "", 1);
    prefix
}

#[test]
fn independent_fixtures_at_the_same_address_have_distinct_service_paths() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    assert_ne!(fixture_scanner(&listener).endpoint_key(), fixture_scanner(&listener).endpoint_key());
}

pub(crate) fn caps() -> String {
    let mut result = String::from(
        r#"<s:ScannerCapabilities xmlns:s="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:p="http://www.pwg.org/schemas/2010/12/sm"><p:Version>2.62</p:Version><p:MakeAndModel>Office scanner</p:MakeAndModel>"#,
    );
    for (name, colour, dpi) in [("PlatenInputCaps", "RGB24", 100), ("AdfDuplexInputCaps", "Grayscale8", 300)] {
        result.push_str(&format!("<s:{name}><s:MaxWidth>2550</s:MaxWidth><s:MaxHeight>4200</s:MaxHeight><s:SettingProfiles><s:SettingProfile><s:ColorMode>{colour}</s:ColorMode><p:DocumentFormat>application/pdf</p:DocumentFormat><s:DiscreteResolution><s:XResolution>{dpi}</s:XResolution><s:YResolution>{dpi}</s:YResolution></s:DiscreteResolution></s:SettingProfile></s:SettingProfiles></s:{name}>"));
    }
    result.push_str("</s:ScannerCapabilities>");
    result
}

struct Reply(&'static str, &'static str, u16, &'static str, Vec<u8>);

struct Server {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}
impl Server {
    fn join(self) -> std::thread::Result<()> {
        drop(self.stop);
        self.thread.join()
    }
}

fn serve(replies: Vec<Reply>) -> (Scanner, Server) {
    serve_with_cancel(replies, None)
}

fn serve_terminal_status(listener: &TcpListener, stopped: &std::sync::mpsc::Receiver<()>, response: &[u8]) {
    while matches!(stopped.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
        match listener.accept() {
            Ok((mut s, _)) => {
                s.set_nonblocking(false).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
                let mut line = String::new();
                let mut reader = BufReader::new(&s);
                reader.read_line(&mut line).unwrap();
                fixture_request(&mut line);
                assert!(line.starts_with("GET /eSCL/ScannerStatus "), "unexpected request after the scripted replies: {line}");
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                s.write_all(response).unwrap();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => panic!("{e}"),
        }
    }
}

/// Checks a scripted job's ticket: a glass job when the reply's headers carry `X-Test-Glass`, otherwise a two-sided
/// feeder job.
fn check_ticket(ticket: &[u8], glass: bool) {
    let xml = std::str::from_utf8(ticket).unwrap();
    let doc = roxmltree::Document::parse(xml).unwrap();
    let duplex = doc.descendants().find(|n| n.tag_name().name() == "Duplex").map(|n| n.text());
    assert_eq!(duplex, if glass { None } else { Some(Some("true")) }, "Duplex");
    for (key, value) in [
        ("InputSource", if glass { "Platen" } else { "Feeder" }),
        ("ColorMode", "Grayscale8"),
        ("XResolution", "300"),
        ("Width", "2550"),
        ("Height", "3300"),
        ("ContentRegionUnits", "escl:ThreeHundredthsOfInches"),
        ("DocumentFormat", "application/pdf"),
    ] {
        assert!(doc.descendants().any(|n| n.tag_name().name() == key && n.text() == Some(value)), "{key}");
    }
}

fn serve_with_cancel(replies: Vec<Reply>, cancel_on_transfer: Option<std::sync::Arc<AtomicBool>>) -> (Scanner, Server) {
    serve_timed(replies, cancel_on_transfer, None)
}

/// As [`serve_with_cancel`]; a request with "hold headers" gets no reply, and `held` names the wait it leaves the client
/// in and the clock that ends that wait.
fn serve_timed(
    replies: Vec<Reply>,
    cancel_on_transfer: Option<std::sync::Arc<AtomicBool>>,
    held: Option<(std::sync::Arc<ManualClock>, Wait)>,
) -> (Scanner, Server) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let scanner = fixture_scanner(&listener);
    listener.set_nonblocking(true).unwrap();
    let (stop, stopped) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut held_transfer = None;
        let mut last_pdf = None::<Instant>;
        let mut replies = replies.into_iter().peekable();
        let mut waiting_for_poll: Option<(std::net::TcpStream, Vec<u8>)> = None;
        // The scanner's state as the latest scripted status gave it, until the next scripted reply of another kind.
        // The client's background status poll and its transfer loop both ask for the status, in an order that
        // depends on timing; whichever takes the scripted reply, the other then reads the same state.
        let mut status_now: Option<Vec<u8>> = None;
        while let Some(Reply(method, path, ..)) = replies.peek() {
            let deadline = Instant::now() + Duration::from_secs(8);
            let stream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                    Err(e) => panic!("waiting for {method} {path}: {e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            let mut request = BufReader::new(stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            let prefix = fixture_request(&mut line);
            let request_line = line.clone();
            let mut length = 0;
            loop {
                line.clear();
                request.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some((key, value)) = line.split_once(':')
                    && key.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut ticket = vec![0; length];
            request.read_exact(&mut ticket).unwrap();
            let actual = request_line.split_whitespace().take(2).collect::<Vec<_>>();
            if actual == ["GET", "/eSCL/ScannerStatus"] && (*path != "/eSCL/ScannerStatus" || waiting_for_poll.is_some()) {
                let mut stream = request.into_inner();
                let state = status_now.as_deref().unwrap_or(b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n<ScannerStatus/>");
                stream.write_all(state).unwrap();
                if let Some((mut pending, response)) = waiting_for_poll.take() {
                    pending.write_all(&response).unwrap();
                }
                continue;
            }
            assert_eq!(actual, [*method, *path]);
            let Reply(method, path, status, headers, body) = replies.next().unwrap();
            if method == "POST" {
                check_ticket(&ticket, headers.contains("X-Test-Glass"));
            }
            let mut stream = request.into_inner();
            if headers == "hold for cancel"
                && let Some(stop) = &cancel_on_transfer
            {
                held_transfer = Some(stream);
                stop.store(true, Ordering::Release);
                continue;
            }
            if headers == "hold headers" {
                held_transfer = Some(stream);
                let (clock, wait) = held.as_ref().expect("a clock that ends the held request");
                clock.expire(*wait);
                continue;
            }
            if headers == "hold for cancel during body" {
                stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n%PDF-incomplete").unwrap();
                held_transfer = Some(stream);
                continue;
            }
            let headers = if headers == "after feeder pause" {
                assert!(last_pdf.expect("previous document").elapsed() >= Duration::from_secs(1));
                ""
            } else if headers == "slow" {
                // Longer than the client's status poll interval, so its poll is waiting when this reply arrives.
                std::thread::sleep(Duration::from_secs(1));
                ""
            } else {
                headers
            };
            if path == NEXT && status == 200 {
                last_pdf = Some(Instant::now());
            }
            let hold_for_poll = headers == "hold for status";
            let headers = if hold_for_poll { "" } else { headers };
            let length = if headers == "close delimited" || headers.contains("Transfer-Encoding:") {
                String::new()
            } else {
                format!("Content-Length: {}\r\n", body.len())
            };
            let headers = if headers == "close delimited" { "" } else { headers };
            let headers = headers.replace("Location: /eSCL/", &format!("Location: {prefix}/eSCL/"));
            let mut response = format!("HTTP/1.1 {status} Reply\r\n{headers}{length}Connection: close\r\n\r\n").into_bytes();
            let terminal = path == "/eSCL/ScannerStatus" && replies.peek().is_none() && body.windows(9).any(|s| s == b"Completed");
            response.extend(body);
            status_now = (path == "/eSCL/ScannerStatus" && !hold_for_poll).then(|| response.clone());
            if hold_for_poll {
                waiting_for_poll = Some((stream, response));
            } else {
                stream.write_all(&response).unwrap();
                drop(stream);
                if terminal {
                    serve_terminal_status(&listener, &stopped, &response);
                }
            }
        }
        assert!(waiting_for_poll.is_none());
        if let Some(mut held) = held_transfer {
            held.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut byte = [0];
            match held.read(&mut byte) {
                Ok(0) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) => {}
                other => panic!("client must close the pending read: {other:?}"),
            }
        }
        // Keep listening until the test ends: status polls get an idle status, and any other request
        // (a second job, a retried release) fails the test instead of going unseen.
        serve_terminal_status(&listener, &stopped, b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n<ScannerStatus/>");
    });
    (scanner, Server { stop, thread: server })
}

const JOB: &str = "/eSCL/ScanJobs/one";
const NEXT: &str = "/eSCL/ScanJobs/one/NextDocument";
fn create() -> Reply {
    Reply("POST", "/eSCL/ScanJobs", 201, "Location: /eSCL/ScanJobs/one\r\n", Vec::new())
}
fn duplex() -> Settings {
    Settings::new(Source::Duplex, 300, Colour::Gray, Paper::Letter)
}

#[test]
fn merged_capabilities_build_escl_tickets_only_from_escl_profiles() {
    let escl = Capabilities::parse(&caps()).unwrap();
    let mut merged = Capabilities {
        model: "Office scanner".into(),
        profiles: vec![crate::capabilities::Profile {
            mode: Source::Duplex,
            min: (1, 1),
            max: (2550, 4200),
            colours: vec![Colour::Gray],
            resolutions: [600].into(),
            ranges: std::sync::Arc::default(),
            escl: None,
            native_route: 0,
            #[cfg(windows)]
            wia_area: None,
            #[cfg(windows)]
            twain: false,
        }],
    };
    merged.include(&escl);
    let native_only = Settings::new(Source::Duplex, 600, Colour::Gray, Paper::Letter);
    assert!(merged.supports(native_only), "the union still offers the driver's setting");
    assert!(merged.ticket(native_only).is_err(), "a driver-only setting reached an eSCL ticket");
    let ticket = merged.ticket(duplex()).unwrap();
    assert!(ticket.contains("<pwg:Version>2.62</pwg:Version>"), "{ticket}");
    assert_eq!(ticket, escl.ticket(duplex()).unwrap(), "merging changed the eSCL ticket");
}

#[test]
fn cancelling_an_unconfirmed_creation_interrupts_the_single_post() {
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let (scanner, server) = serve_with_cancel(vec![Reply("POST", "/eSCL/ScanJobs", 201, "hold for cancel", Vec::new())], Some(stop.clone()));
    let error = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || stop.load(Ordering::Acquire), |_| {}).unwrap_err();
    assert!(error.message().contains("creation could be confirmed"), "{error}");
    assert!(error.check_before_retry().is_some(), "cancelling an unanswered POST lost its recovery state");
    server.join().unwrap();
}

#[test]
fn close_delimited_eof_preserves_only_the_finished_pdf() {
    let front = b"%PDF-first\n%%EOF\n";
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "close delimited", front.to_vec()),
        Reply("GET", NEXT, 200, "close delimited", b"%PDF-unfinished".to_vec()),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let scan = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(scan.documents, [front]);
    assert!(scan.warning.unwrap().contains("complete PDF"));
    server.join().unwrap();
}

#[test]
fn terminal_job_with_more_images_than_delivered_pages_is_partial() {
    let (scanner,server)=serve(vec![
        create(),Reply("GET",NEXT,200,"",b"%PDF-A".to_vec()),
        Reply("GET",NEXT,410,"",vec![]),
        Reply("GET","/eSCL/ScannerStatus",200,"",b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState><ImagesCompleted>3</ImagesCompleted></JobInfo></ScannerStatus>".to_vec()),
        Reply("DELETE",JOB,204,"",vec![]),
    ]);
    let result =
        scanner.with_pdf_inspector(|bytes| Ok((bytes, 2))).acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(result.documents, [b"%PDF-A"]);
    assert!(result.warning.unwrap().contains("3 scanned images"));
    server.join().unwrap();
}
fn status(adf: &str) -> Reply {
    Reply("GET", "/eSCL/ScannerStatus", 200, "", format!("<ScannerStatus><AdfState>{adf}</AdfState></ScannerStatus>").into_bytes())
}

#[test]
fn named_profile_keeps_the_referring_duplex_area() {
    let xml = caps();
    let start = xml.rfind("<s:SettingProfile>").unwrap();
    let end = start + xml[start..].find("</s:SettingProfile>").unwrap() + "</s:SettingProfile>".len();
    let definition = xml[start..end].replacen("<s:SettingProfile>", "<s:SettingProfile name=\"shared\">", 1);
    let xml = xml
        .replace(&xml[start..end], "<s:SettingProfile ref=\"shared\"/>")
        .replace("</s:ScannerCapabilities>", &format!("{definition}</s:ScannerCapabilities>"));
    let xml = xml.replace(
        "<s:AdfDuplexInputCaps><s:MaxWidth>2550</s:MaxWidth><s:MaxHeight>4200",
        "<s:AdfDuplexInputCaps><s:MaxWidth>2600</s:MaxWidth><s:MaxHeight>4400",
    );
    let reference = "<s:SettingProfile ref=\"shared\"/>";
    let xml = xml.replace(reference, &reference.repeat(3)).replacen("</s:SettingProfiles>", &format!("{reference}</s:SettingProfiles>"), 1);
    let caps = Capabilities::parse(&xml).unwrap();
    let mut duplex_profiles = caps.profiles.iter().filter(|p| p.mode == Source::Duplex);
    let duplex_dpi = &duplex_profiles.next().unwrap().resolutions;
    assert!(duplex_profiles.next().is_none());
    assert!(caps.profiles.iter().any(|p| p.mode == Source::Glass && std::sync::Arc::ptr_eq(duplex_dpi, &p.resolutions)));
    let ticket = caps.ticket(Settings { paper: Paper::Full, ..duplex() }).unwrap();
    let doc = roxmltree::Document::parse(&ticket).unwrap();
    for (name, expected) in [("Width", "2600"), ("Height", "4400")] {
        assert!(doc.descendants().any(|n| n.tag_name().name() == name && n.text() == Some(expected)));
    }
}

/// A capability reply of `blocks` glass blocks, each nested in the one before, each holding `per_block` grey PDF profiles.
fn nested_glass(blocks: usize, per_block: usize) -> String {
    let profile = "<s:SettingProfile><s:ColorMode>Grayscale8</s:ColorMode><p:DocumentFormat>application/pdf</p:DocumentFormat><s:DiscreteResolution><s:XResolution>300</s:XResolution><s:YResolution>300</s:YResolution></s:DiscreteResolution></s:SettingProfile>";
    let block = format!(
        "<s:PlatenInputCaps><s:MaxWidth>2550</s:MaxWidth><s:MaxHeight>4200</s:MaxHeight><s:SettingProfiles>{}</s:SettingProfiles>",
        profile.repeat(per_block)
    );
    format!(
        r#"<s:ScannerCapabilities xmlns:s="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:p="http://www.pwg.org/schemas/2010/12/sm"><p:Version>2.62</p:Version>{}{}</s:ScannerCapabilities>"#,
        block.repeat(blocks),
        "</s:PlatenInputCaps>".repeat(blocks)
    )
}

#[test]
fn a_profile_in_a_nested_source_block_is_expanded_once() {
    // Two hundred glass blocks nested in each other, one profile each: an outer block does not take its inner blocks'
    // profiles again, and each enclosing block retains its own profile.
    let caps = Capabilities::parse(&nested_glass(200, 1)).unwrap();
    assert_eq!(caps.profiles.len(), 200);
}

#[test]
fn a_reply_that_expands_past_the_profile_limit_is_refused() {
    let error = Capabilities::parse(&nested_glass(1, 4097)).expect_err("more profiles than the limit were read");
    assert_eq!(error.kind(), ErrorKind::Limit, "{error}");
}

#[test]
fn automatic_needs_its_glass_and_its_feeder_on_one_route() {
    // One service offers only a feeder and another only a glass, both grey at 300 dpi.
    let service = |name: &str| {
        let block = format!(
            "<s:{name}><s:MaxWidth>2550</s:MaxWidth><s:MaxHeight>4200</s:MaxHeight><s:SettingProfiles><s:SettingProfile><s:ColorMode>Grayscale8</s:ColorMode><p:DocumentFormat>application/pdf</p:DocumentFormat><s:DiscreteResolution><s:XResolution>300</s:XResolution><s:YResolution>300</s:YResolution></s:DiscreteResolution></s:SettingProfile></s:SettingProfiles></s:{name}>"
        );
        Capabilities::parse(&format!(
            r#"<s:ScannerCapabilities xmlns:s="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:p="http://www.pwg.org/schemas/2010/12/sm"><p:Version>2.62</p:Version>{block}</s:ScannerCapabilities>"#
        ))
        .unwrap()
    };
    let mut merged = service("AdfSimplexInputCaps").served_by("http://192.168.1.20/eSCL/");
    merged.include(&service("PlatenInputCaps").served_by("http://192.168.1.20:8080/eSCL/"));
    let settings = |source| Settings { source, dpi: 300, colour: Colour::Gray, paper: Paper::Letter, straighten: true };
    assert!(merged.supports(settings(Source::Glass)) && merged.supports(settings(Source::Feeder)), "each route still takes its own source");
    assert!(!merged.supports(settings(Source::Auto)), "neither route can scan automatically");
    assert!(!merged.sources().contains(&Source::Auto), "automatic was offered though no route has both");
    let mut split = merged.clone();
    split.profiles[0].escl = None;
    // A native feeder and a network glass also belong to separate routes.
    assert!(!split.supports(settings(Source::Auto)));
    // So do two native drivers, one with only a feeder and one with only a glass, however the sets are merged.
    let native = |caps: &Capabilities| {
        let mut caps = caps.clone();
        caps.profiles.iter_mut().for_each(|p| p.escl = None);
        caps
    };
    let mut drivers = native(&service("AdfSimplexInputCaps"));
    drivers.include(&native(&service("PlatenInputCaps")));
    assert!(drivers.supports(settings(Source::Glass)) && drivers.supports(settings(Source::Feeder)));
    assert!(!drivers.supports(settings(Source::Auto)), "two native drivers were offered as one automatic route");
    let mut nested = native(&service("PlatenInputCaps"));
    nested.include(&drivers);
    assert!(!nested.supports(settings(Source::Auto)), "a merged set's drivers joined the set it was merged into");
    // So do a feeder through the system scanner API and a glass through TWAIN, both native.
    #[cfg(windows)]
    {
        let mut native = split.clone();
        native.profiles[1].escl = None;
        assert!(native.supports(settings(Source::Auto)), "one native route with both sources scans automatically");
        native.profiles[1].twain = true;
        assert!(!native.supports(settings(Source::Auto)), "a TWAIN glass joined a WIA feeder");
    }
    // A third service with both sources cannot join the first two services' settings.
    let mut extra = merged.clone().served_by("http://192.168.1.21/eSCL/");
    extra.profiles[0].colours = vec![Colour::Mono];
    merged.include(&extra);
    assert!(merged.sources().contains(&Source::Auto));
    assert!(!merged.colours(Source::Auto).contains(&Colour::Gray));
    extra.profiles[0].colours = vec![Colour::Gray];
    extra.profiles[0].resolutions = vec![600].into();
    merged.include(&extra);
    assert!(merged.resolutions(Source::Auto, Colour::Gray).is_empty());
    // One route with both offers it.
    let mut both = service("AdfSimplexInputCaps");
    both.include(&service("PlatenInputCaps"));
    let both = both.served_by("http://192.168.1.20/eSCL/");
    assert!(both.supports(settings(Source::Auto)) && both.sources().contains(&Source::Auto));
}

#[test]
fn automatic_is_offered_with_a_glass_and_a_feeder_and_only_with_settings_both_take() {
    assert!(!Capabilities::parse(&caps()).unwrap().sources().contains(&Source::Auto), "a two-sided feeder alone is not a choice");
    // The fixture's glass scans colour at 100 dpi and its feeder grey at 300: nothing both take.
    let apart = Capabilities::parse(&caps().replace("AdfDuplexInputCaps", "AdfSimplexInputCaps")).unwrap();
    assert!(apart.sources().contains(&Source::Auto));
    assert!(apart.colours(Source::Auto).is_empty());
    let shared = caps()
        .replace("AdfDuplexInputCaps", "AdfSimplexInputCaps")
        .replace("RGB24", "Grayscale8")
        .replace("<s:XResolution>100</s:XResolution><s:YResolution>100", "<s:XResolution>300</s:XResolution><s:YResolution>300");
    let both = Capabilities::parse(&shared).unwrap();
    assert_eq!(both.colours(Source::Auto), [Colour::Gray]);
    assert_eq!(both.resolutions(Source::Auto, Colour::Gray), [300]);
    let auto = Settings { source: Source::Auto, ..duplex() };
    assert!(both.supports(auto));
    assert!(both.ticket(auto).is_err(), "a ticket names the glass or the feeder");
}

#[test]
fn both_sides_automatic_is_offered_only_with_a_glass_and_a_two_sided_feeder() {
    let one_sided = Capabilities::parse(&caps().replace("AdfDuplexInputCaps", "AdfSimplexInputCaps")).unwrap();
    assert!(!one_sided.sources().contains(&Source::AutoDuplex), "a feeder that scans one side can't");
    // The fixture's glass scans colour at 100 dpi and its feeder grey at 300: offered, but nothing both take.
    let apart = Capabilities::parse(&caps()).unwrap();
    assert!(apart.sources().contains(&Source::AutoDuplex));
    assert!(apart.colours(Source::AutoDuplex).is_empty());
    let shared = caps()
        .replace("RGB24", "Grayscale8")
        .replace("<s:XResolution>100</s:XResolution><s:YResolution>100", "<s:XResolution>300</s:XResolution><s:YResolution>300");
    let both = Capabilities::parse(&shared).unwrap();
    assert_eq!(both.colours(Source::AutoDuplex), [Colour::Gray]);
    assert_eq!(both.resolutions(Source::AutoDuplex, Colour::Gray), [300]);
    assert!(both.supports(Settings { source: Source::AutoDuplex, ..duplex() }));
    // Like the one-sided choice, it is decided before the scan and never sent to the scanner as is.
    assert!(both.ticket(Settings { source: Source::AutoDuplex, ..duplex() }).is_err());
}

pub(crate) fn failed_capability_fixture() -> (Scanner, impl FnOnce()) {
    let (scanner, server) = serve(vec![
        Reply("GET", "/eSCL/ScannerCapabilities", 200, "", b"<invalid".to_vec()),
        Reply("GET", "/eSCL/ScannerCapabilities", 200, "", caps().into_bytes()),
    ]);
    (scanner, move || server.join().unwrap())
}

pub(crate) fn capability_fixture() -> (Scanner, Settings, impl FnOnce()) {
    let (scanner, server) = serve(vec![
        Reply("GET", "/eSCL/ScannerCapabilities", 200, "", caps().into_bytes()),
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-scan".to_vec()),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    (scanner, duplex(), move || server.join().unwrap())
}

#[test]
fn capabilities_do_not_feed_paper_or_mix_source_settings() {
    let (scanner, server) = serve(vec![Reply("GET", "/eSCL/ScannerCapabilities", 200, "", caps().into_bytes())]);
    let caps = scanner.capabilities().unwrap();
    assert_eq!(caps.sources(), [Source::Glass, Source::Duplex, Source::AutoDuplex]);
    assert_eq!(caps.resolutions(Source::Duplex, Colour::Gray), [300]);
    assert!(caps.resolutions(Source::Duplex, Colour::Colour).is_empty());
    assert!(caps.ticket(Settings { dpi: 100, ..duplex() }).is_err());
    server.join().unwrap();
}

#[test]
fn capabilities_at_the_xml_limit_are_read_and_one_byte_more_is_refused() {
    for size in [XML_LIMIT, XML_LIMIT + 1] {
        let mut xml = caps();
        let end = xml.len() - "</s:ScannerCapabilities>".len();
        xml.insert_str(end, &" ".repeat(size as usize - xml.len()));
        assert_eq!(xml.len() as u64, size);
        let (scanner, server) = serve(vec![Reply("GET", "/eSCL/ScannerCapabilities", 200, "", xml.into_bytes())]);
        let read = scanner.capabilities();
        // One byte over is the data limit, which the caller can tell from a broken reply.
        assert_eq!(read.err().map(|e| e.kind()), (size > XML_LIMIT).then_some(ErrorKind::Limit), "{size} bytes");
        server.join().unwrap();
    }
}

#[test]
fn deep_wrappers_are_not_revisited_for_each_resolution() {
    use crate::capabilities::GROUP_CHECKS;
    let discrete = "<s:DiscreteResolution><s:XResolution>150</s:XResolution><s:YResolution>150</s:YResolution></s:DiscreteResolution>";
    let axes =
        ["X", "Y"].map(|a| format!("<s:{a}ResolutionRange><s:Min>400</s:Min><s:Max>500</s:Max><s:Step>100</s:Step></s:{a}ResolutionRange>")).join("");
    let inner = format!(
        "<s:SupportedResolutions><s:ColorMode>Grayscale8</s:ColorMode>{}<s:ResolutionRange>{axes}</s:ResolutionRange></s:SupportedResolutions>",
        discrete.repeat(40)
    );
    let nested = format!(
        "<s:SupportedResolutions><s:ColorMode>RGB24</s:ColorMode>{}{inner}{}{}</s:SupportedResolutions>",
        "<w>".repeat(80),
        discrete.replace("150", "175").repeat(40),
        "</w>".repeat(80)
    );
    let xml = caps().replace("<s:ColorMode>Grayscale8</s:ColorMode>", &format!("<s:ColorMode>Grayscale8</s:ColorMode>{nested}"));
    GROUP_CHECKS.set(0);
    let parsed = Capabilities::parse(&xml).unwrap();
    assert_eq!(parsed.resolutions(Source::Duplex, Colour::Gray), [150, 300, 400, 500]);
    let nodes = roxmltree::Document::parse(&xml).unwrap().descendants().count();
    assert!(GROUP_CHECKS.get() <= 2 * nodes, "more than one walk per colour");
}

#[test]
fn resolution_groups_do_not_leak_across_colour_modes() {
    fn group(colour: &str, min: u32, max: u32) -> String {
        let axes = ["X", "Y"]
            .map(|axis| format!("<s:{axis}ResolutionRange><s:Min>{min}</s:Min><s:Max>{max}</s:Max><s:Step>100</s:Step></s:{axis}ResolutionRange>"))
            .join("");
        format!("<s:SupportedResolutions><s:ColorMode>{colour}</s:ColorMode><s:ResolutionRange>{axes}</s:ResolutionRange></s:SupportedResolutions>")
    }
    let xml = caps().replace(
        "<s:ColorMode>Grayscale8</s:ColorMode>",
        &format!("<s:ColorMode>Grayscale8</s:ColorMode>{}{}", group("RGB24", 300, 600), group("Grayscale8", 100, 200)),
    );
    let caps = Capabilities::parse(&xml).unwrap();
    assert_eq!(caps.resolutions(Source::Duplex, Colour::Gray), [100, 200, 300]);
    assert!(caps.ticket(Settings { dpi: 600, ..duplex() }).is_err());
    assert!(caps.ticket(Settings { dpi: 600, colour: Colour::Colour, ..duplex() }).is_ok());
}

#[test]
fn a_resolution_groups_colours_are_read_once_however_many_resolutions_it_lists() {
    // One group with many colour modes and many resolutions, and one naming no colour, which applies to every colour.
    let modes: String = (0..50).map(|_| "<s:ColorMode>RGB24</s:ColorMode>").collect();
    let resolutions: String = (1..=200)
        .map(|dpi| format!("<s:DiscreteResolution><s:XResolution>{dpi}</s:XResolution><s:YResolution>{dpi}</s:YResolution></s:DiscreteResolution>"))
        .collect();
    let any = "<s:SupportedResolutions><s:DiscreteResolutions><s:DiscreteResolution><s:XResolution>1200</s:XResolution><s:YResolution>1200</s:YResolution></s:DiscreteResolution></s:DiscreteResolutions></s:SupportedResolutions>";
    let xml = caps().replace(
        "<s:ColorMode>Grayscale8</s:ColorMode>",
        &format!(
            "<s:ColorMode>Grayscale8</s:ColorMode><s:SupportedResolutions>{modes}<s:DiscreteResolutions>{resolutions}</s:DiscreteResolutions></s:SupportedResolutions>{any}"
        ),
    );
    capabilities::GROUP_READS.with(|reads| reads.set(0));
    let caps = Capabilities::parse(&xml).unwrap();
    let reads = capabilities::GROUP_READS.with(std::cell::Cell::get);
    // The colour group is RGB24's only; the group naming none still applies to Gray.
    assert_eq!(caps.resolutions(Source::Duplex, Colour::Gray), [300, 1200]);
    assert!(reads < 200, "the groups' colours were read {reads} times, once per resolution");
}

#[test]
fn active_gone_response_keeps_both_feeder_documents() {
    let active=b"<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>";
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-A".to_vec()),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply("GET", "/eSCL/ScannerStatus", 200, "", active.to_vec()),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply("GET", "/eSCL/ScannerStatus", 200, "", b"<ScannerStatus/>".to_vec()),
        Reply("GET", NEXT, 200, "", b"%PDF-B".to_vec()),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        // A finished job is deleted, so the scanner does not keep it open.
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(result.documents, [b"%PDF-A", b"%PDF-B"]);
    assert!(result.warning.is_none());
    server.join().unwrap();
}

#[test]
fn range_and_discrete_resolutions_remain_bound_to_the_pdf_profile() {
    let range = |xmin, xmax, xstep, ymin, ymax, ystep| {
        format!(
            "<s:ResolutionRange><s:XResolutionRange><s:Min>{xmin}</s:Min><s:Max>{xmax}</s:Max><s:Step>{xstep}</s:Step></s:XResolutionRange><s:YResolutionRange><s:Min>{ymin}</s:Min><s:Max>{ymax}</s:Max><s:Step>{ystep}</s:Step></s:YResolutionRange></s:ResolutionRange>"
        )
    };
    let old = "<s:DiscreteResolution><s:XResolution>300</s:XResolution><s:YResolution>300</s:YResolution></s:DiscreteResolution>";
    let read = |fragment: String| Capabilities::parse(&caps().replace(old, &fragment)).unwrap();
    for (fragment, expected) in [
        (range(150u32, 600u32, 150u32, 150u32, 600u32, 150u32), vec![150, 300, 450, 600]),
        (range(150, 700, 150, 100, 700, 100), vec![300, 600]),
        (range(283, 289, 7, 281, 288, 2) + old, vec![283, 300]),
        (range(1, 9, 2, 2, 8, 2), vec![]),
        (range(150, 600, 0, 150, 600, 1), vec![]),
        (range(u32::MAX, u32::MAX, u32::MAX, u32::MAX, u32::MAX, u32::MAX - 1), vec![u32::MAX]),
    ] {
        let caps = read(fragment);
        assert_eq!(caps.resolutions(Source::Duplex, Colour::Gray), expected);
        for dpi in expected {
            let ticket = caps.ticket(Settings { dpi, ..duplex() }).unwrap();
            for axis in ["X", "Y"] {
                assert!(ticket.contains(&format!("<scan:{axis}Resolution>{dpi}</scan:{axis}Resolution>")));
            }
        }
        assert!(caps.resolutions(Source::Duplex, Colour::Colour).is_empty());
    }
    let huge = read(range(0, u32::MAX, 1, 0, u32::MAX, 1));
    let values = huge.resolutions(Source::Duplex, Colour::Gray);
    assert!(values.contains(&1) && values.contains(&300) && values.contains(&u32::MAX) && values.len() <= 32);
}

#[test]
fn a_long_range_accepts_every_advertised_value_not_only_the_offered_samples() {
    let range = "<s:ResolutionRange><s:XResolutionRange><s:Min>100</s:Min><s:Max>1200</s:Max><s:Step>10</s:Step></s:XResolutionRange><s:YResolutionRange><s:Min>100</s:Min><s:Max>1200</s:Max><s:Step>10</s:Step></s:YResolutionRange></s:ResolutionRange>";
    let old = "<s:DiscreteResolution><s:XResolution>300</s:XResolution><s:YResolution>300</s:YResolution></s:DiscreteResolution>";
    let caps = Capabilities::parse(&caps().replace(old, range)).unwrap();
    let offered = caps.resolutions(Source::Duplex, Colour::Gray);
    assert!(!offered.contains(&500) && offered.contains(&300), "{offered:?}");
    let at = |dpi| Settings { dpi, ..duplex() };
    assert!(caps.supports(at(500)), "500 dpi is in the advertised range");
    assert!(caps.ticket(at(500)).unwrap().contains("<scan:XResolution>500</scan:XResolution>"));
    assert_eq!(caps.papers(Source::Duplex, Colour::Gray, 500), [Paper::Letter, Paper::A4, Paper::Legal, Paper::Full]);
    assert!(!caps.supports(at(505)) && !caps.supports(at(1210)), "off-step and out-of-range values stay refused");
}

/// A scanner that answers each request by its request line (`POST /eSCL/ScanJobs HTTP/1.1`) for `serving`, in any
/// order and as often as asked.
pub(crate) fn answering(respond: impl Fn(&str) -> Vec<u8> + Send + 'static, serving: Duration) -> (Scanner, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let scanner = fixture_scanner(&listener);
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + serving;
        while Instant::now() < deadline {
            let Ok((stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            answer_one(stream, &respond);
        }
    });
    (scanner, server)
}

/// Read one request from `stream` and write `respond`'s answer to its request line.
fn answer_one(stream: std::net::TcpStream, respond: &dyn Fn(&str) -> Vec<u8>) {
    stream.set_nonblocking(false).unwrap();
    let mut request = BufReader::new(stream);
    let mut line = String::new();
    request.read_line(&mut line).unwrap();
    let prefix = fixture_request(&mut line);
    let mut length = 0;
    loop {
        let mut header = String::new();
        if request.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    let _ = request.read_exact(&mut body);
    let mut response = respond(&line);
    if let Some(pos) = response.windows(b"Location: /eSCL/".len()).position(|w| w == b"Location: /eSCL/") {
        let offset = pos + b"Location: ".len();
        response.splice(offset..offset, prefix.bytes());
    }
    let _ = request.into_inner().write_all(&response);
}

/// As [`answering`], but each request is answered on a thread of its own, so a reply held back does not keep the
/// requests after it waiting.
fn answering_concurrently(respond: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static, serving: Duration) -> (Scanner, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let scanner = fixture_scanner(&listener);
    listener.set_nonblocking(true).unwrap();
    let respond = std::sync::Arc::new(respond);
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + serving;
        let mut handlers = Vec::new();
        while Instant::now() < deadline {
            let Ok((stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let respond = respond.clone();
            handlers.push(std::thread::spawn(move || answer_one(stream, &*respond)));
        }
        for handler in handlers {
            handler.join().unwrap();
        }
    });
    (scanner, server)
}

/// A one-way signal between a fake scanner's request threads: opened once, waited for within a bound.
#[derive(Default)]
struct Gate(std::sync::Mutex<bool>, std::sync::Condvar);

impl Gate {
    fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }

    /// Whether the gate opened within `bound`.
    fn wait(&self, bound: Duration) -> bool {
        let open = self.1.wait_timeout_while(self.0.lock().unwrap(), bound, |open| !*open).unwrap();
        *open.0
    }
}

#[test]
fn a_feeder_job_the_scanner_accepted_without_confirming_is_not_followed_by_a_glass_job() {
    let posts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = posts.clone();
    let statuses = std::sync::atomic::AtomicUsize::new(0);
    // Paper is loaded when asked; the feeder job is only accepted (202); the tray then reads empty.
    let (scanner, server) = answering(
        move |line| {
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                counted.fetch_add(1, Ordering::AcqRel);
                b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("ScannerStatus") {
                let tray = if statuses.fetch_add(1, Ordering::AcqRel) == 0 { "ScannerAdfLoaded" } else { "ScannerAdfEmpty" };
                reply(&format!("<ScannerStatus><AdfState>{tray}</AdfState></ScannerStatus>"))
            } else {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
        },
        Duration::from_secs(2),
    );
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let error = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).expect_err("no confirmed job");
    assert_ne!(error.kind(), ErrorKind::FeederEmpty, "an accepted job is not a refusal: {error}");
    server.join().unwrap();
    assert_eq!(posts.load(Ordering::Acquire), 1, "a second job was sent while the first may still start");
}

#[test]
fn an_image_only_the_background_status_read_saw_keeps_an_empty_tray_from_turning_to_the_glass() {
    let posts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = posts.clone();
    let polled = std::sync::Arc::new(Gate::default());
    let (paging, answered) = (AtomicBool::new(false), AtomicBool::new(false));
    // Paper is loaded when asked. The first page request is held until the client has recorded an image a status read heard;
    // the client waits on that request meanwhile, so that read is the background one. The page then fails, and every
    // later status says the tray is empty and leaves the job out, so no read of the client's own carries the count.
    let gate = polled.clone();
    let (scanner, server) = answering_concurrently(
        move |line| {
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                counted.fetch_add(1, Ordering::AcqRel);
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                paging.store(true, Ordering::Release);
                assert!(gate.wait(Duration::from_secs(5)), "the client never recorded the background count");
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("ScannerStatus") {
                if !paging.load(Ordering::Acquire) {
                    return reply("<ScannerStatus><AdfState>ScannerAdfLoaded</AdfState></ScannerStatus>");
                }
                if answered.swap(true, Ordering::AcqRel) {
                    return reply("<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState></ScannerStatus>");
                }
                reply(
                    "<ScannerStatus><AdfState>ScannerAdfLoaded</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri>\
                      <JobState>Processing</JobState><ImagesCompleted>1</ImagesCompleted></JobInfo></ScannerStatus>",
                )
            } else {
                b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
        },
        Duration::from_secs(5),
    );
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let error = scanner
        .acquire_with_progress(
            &Capabilities::parse(&shared_caps()).unwrap(),
            auto,
            || false,
            |event: ScanEvent| {
                if let ScanEvent::ImagesScanned(_) = event {
                    polled.open();
                }
            },
        )
        .expect_err("no document arrived");
    assert_ne!(error.kind(), ErrorKind::FeederEmpty, "a job that scanned an image found paper: {error}");
    assert!(error.message().contains("1 scanned image"), "{error}");
    server.join().unwrap();
    assert_eq!(posts.load(Ordering::Acquire), 1, "a glass job followed a feeder job that found paper");
}

#[test]
fn a_pdf_that_arrived_is_not_called_no_document_when_a_later_page_fails() {
    let polled = std::sync::Arc::new(Gate::default());
    let answered = AtomicBool::new(false);
    let pages = std::sync::atomic::AtomicUsize::new(0);
    // One PDF arrives. The next page request is answered only once the client has recorded an image the background status read heard;
    // it then fails, and the status the client reads for it says the tray is empty and leaves the job out.
    let gate = polled.clone();
    let (scanner, server) = answering_concurrently(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                if pages.fetch_add(1, Ordering::AcqRel) == 0 {
                    return b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_vec();
                }
                assert!(gate.wait(Duration::from_secs(5)), "the client never recorded the background count");
                empty("500 Internal Server Error")
            } else if line.contains("ScannerStatus") {
                if answered.swap(true, Ordering::AcqRel) {
                    return reply("<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState></ScannerStatus>");
                }
                reply(
                    "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState>\
                     <ImagesCompleted>1</ImagesCompleted></JobInfo></ScannerStatus>",
                )
            } else {
                empty("204 No Content")
            }
        },
        Duration::from_secs(4),
    );
    let scan = scanner
        .acquire_with_progress(
            &Capabilities::parse(&caps()).unwrap(),
            duplex(),
            || false,
            |event: ScanEvent| {
                if let ScanEvent::ImagesScanned(_) = event {
                    polled.open();
                }
            },
        )
        .expect("the PDF is kept");
    server.join().unwrap();
    assert_eq!(scan.documents, [b"%PDF-A"]);
    let warning = scan.warning.expect("the failed second document is said");
    assert!(warning.contains("HTTP 500"), "the warning does not say how the second document failed: {warning}");
    assert!(!warning.contains("sent no document"), "a scan that returned a PDF says no document arrived: {warning}");
}

#[test]
fn a_larger_count_only_the_background_status_read_heard_is_said_when_fewer_pages_arrive() {
    let polled = std::sync::Arc::new(Gate::default());
    let (paging, answered, pages) = (AtomicBool::new(false), AtomicBool::new(false), std::sync::atomic::AtomicUsize::new(0));
    // The first page request is held until the client has recorded two images a status read heard; the client waits on that
    // request meanwhile, so that read is the background one. One one-page PDF then arrives, the next request finds no
    // document, and every later status says the job finished without a count.
    let gate = polled.clone();
    let (scanner, server) = answering_concurrently(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            let job = |state: &str| reply(&format!("<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri>{state}</JobInfo></ScannerStatus>"));
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                if pages.fetch_add(1, Ordering::AcqRel) > 0 {
                    return empty("404 Not Found");
                }
                paging.store(true, Ordering::Release);
                assert!(gate.wait(Duration::from_secs(5)), "the client never recorded the background count");
                b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_vec()
            } else if line.contains("ScannerStatus") {
                if !paging.load(Ordering::Acquire) {
                    return job("<JobState>Processing</JobState>");
                }
                if answered.swap(true, Ordering::AcqRel) {
                    return job("<JobState>Completed</JobState>");
                }
                job("<JobState>Processing</JobState><ImagesCompleted>2</ImagesCompleted>")
            } else {
                empty("204 No Content")
            }
        },
        Duration::from_secs(4),
    );
    let scanner = scanner.with_pdf_inspector(|doc| Ok((doc, 1)));
    let scan = scanner
        .acquire_with_progress(
            &Capabilities::parse(&caps()).unwrap(),
            duplex(),
            || false,
            |event: ScanEvent| {
                if let ScanEvent::ImagesScanned(_) = event {
                    polled.open();
                }
            },
        )
        .expect("the PDF is kept");
    server.join().unwrap();
    assert_eq!(scan.documents, [b"%PDF-A"]);
    let warning = scan.warning.expect("a possible shortfall is said");
    assert!(warning.contains("reported 2 scanned images"), "{warning}");
}

#[test]
fn a_cancel_before_the_release_keeps_the_shortfall_said_with_it() {
    let polled = std::sync::Arc::new(Gate::default());
    let (paging, answered, pages) = (AtomicBool::new(false), AtomicBool::new(false), std::sync::atomic::AtomicUsize::new(0));
    let cancel_now = std::sync::Arc::new(AtomicBool::new(false));
    // As in the test above: only the background status read hears the job scan two images, and one one-page PDF
    // arrives. The caller cancels as the next request finds no document, before the job is released.
    let (gate, cancelling) = (polled.clone(), cancel_now.clone());
    let (scanner, server) = answering_concurrently(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            let job = |state: &str| reply(&format!("<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri>{state}</JobInfo></ScannerStatus>"));
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                if pages.fetch_add(1, Ordering::AcqRel) > 0 {
                    cancelling.store(true, Ordering::Release);
                    return empty("404 Not Found");
                }
                paging.store(true, Ordering::Release);
                assert!(gate.wait(Duration::from_secs(5)), "the client never recorded the background count");
                b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_vec()
            } else if line.contains("ScannerStatus") {
                if !paging.load(Ordering::Acquire) {
                    return job("<JobState>Processing</JobState>");
                }
                if answered.swap(true, Ordering::AcqRel) {
                    return job("<JobState>Completed</JobState>");
                }
                job("<JobState>Processing</JobState><ImagesCompleted>2</ImagesCompleted>")
            } else {
                empty("204 No Content")
            }
        },
        Duration::from_secs(4),
    );
    let scanner = scanner.with_pdf_inspector(|doc| Ok((doc, 1)));
    let cancel = || cancel_now.load(Ordering::Acquire);
    let scan = scanner
        .acquire_with_progress(&Capabilities::parse(&caps()).unwrap(), duplex(), cancel, |event: ScanEvent| {
            if let ScanEvent::ImagesScanned(_) = event {
                polled.open();
            }
        })
        .expect("the PDF is kept");
    server.join().unwrap();
    assert_eq!(scan.documents, [b"%PDF-A"]);
    let warning = scan.warning.expect("the shortfall and the cancel are said");
    assert!(warning.contains("reported 2 scanned images") && warning.contains("cancelled"), "{warning}");
}

#[test]
fn a_scanner_that_refuses_the_connection_is_offline() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let error = Scanner::new(&address).unwrap().capabilities().expect_err("nothing listens there");
    assert_eq!(error.kind(), ErrorKind::Offline, "{error}");
}

/// The text a scan's outcome gives: its error, or, with the pages kept, its warning.
fn outcome_text(result: &Result<Acquisition, ScanError>) -> String {
    match result {
        Err(error) => error.message().to_owned(),
        Ok(scan) => scan.warning.clone().unwrap_or_default(),
    }
}

#[test]
fn a_count_the_background_read_heard_with_a_jam_is_still_said() {
    let jammed = std::sync::Arc::new(Gate::default());
    let (answered, pages) = (AtomicBool::new(false), std::sync::atomic::AtomicUsize::new(0));
    // One one-page PDF arrives. The next page request is held until a status read reports a jam after three scanned
    // images; the client waits on that request meanwhile, so that read is the background one. Every later status
    // reports the jam without a count, so no read of the client's own carries it.
    let gate = jammed.clone();
    let (scanner, server) = answering_concurrently(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                if pages.fetch_add(1, Ordering::AcqRel) == 0 {
                    return b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_vec();
                }
                assert!(gate.wait(Duration::from_secs(5)), "the background status read never came");
                empty("404 Not Found")
            } else if line.contains("ScannerStatus") {
                if pages.load(Ordering::Acquire) < 2 {
                    return reply("<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>");
                }
                if answered.swap(true, Ordering::AcqRel) {
                    return reply("<ScannerStatus><AdfState>ScannerAdfJam</AdfState></ScannerStatus>");
                }

                reply(
                    "<ScannerStatus><AdfState>ScannerAdfJam</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri>\
                     <JobState>Processing</JobState><ImagesCompleted>3</ImagesCompleted></JobInfo></ScannerStatus>",
                )
            } else {
                if line.starts_with("DELETE") {
                    gate.open();
                }
                empty("204 No Content")
            }
        },
        Duration::from_secs(4),
    );
    let scanner = scanner.with_pdf_inspector(|doc| Ok((doc, 1)));
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    server.join().unwrap();
    let text = outcome_text(&result);
    assert!(text.contains("reported 3 scanned images"), "the count heard with the jam went unsaid: {result:?}");
}

#[test]
fn a_cancel_that_leaves_no_document_keeps_the_count_heard() {
    let cancel_now = std::sync::Arc::new(AtomicBool::new(false));
    let cancelling = cancel_now.clone();
    // The scanner is busy at first, and its status says two images are scanned so far; the caller cancels as that status
    // is read, before any PDF arrives.
    let (scanner, server) = answering_concurrently(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                for _ in 0..300 {
                    if cancelling.load(Ordering::Acquire) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                empty("503 Service Unavailable")
            } else if line.contains("ScannerStatus") {
                reply(
                    "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState>\
                     <ImagesCompleted>2</ImagesCompleted></JobInfo></ScannerStatus>",
                )
            } else {
                empty("204 No Content")
            }
        },
        Duration::from_secs(3),
    );
    let cancel = || cancel_now.load(Ordering::Acquire);
    let error = scanner
        .acquire_with_progress(&Capabilities::parse(&caps()).unwrap(), duplex(), cancel, |event| {
            if matches!(event, ScanEvent::ImagesScanned(2)) {
                cancel_now.store(true, Ordering::Release);
            }
        })
        .expect_err("nothing arrived");
    server.join().unwrap();
    assert_eq!(error.kind(), ErrorKind::Cancelled, "{error}");
    assert!(error.message().contains("reported 2 scanned images"), "the count heard before the cancel went unsaid: {error}");
}

#[test]
fn a_cancel_heard_while_the_tray_is_read_wins_over_its_fault() {
    let cancel_now = std::sync::Arc::new(AtomicBool::new(false));
    let cancelling = cancel_now.clone();
    // An automatic scan reads the tray first; the scanner reports a jam, and the caller cancels as it is read.
    let (scanner, server) = answering(
        move |line| {
            if line.contains("ScannerStatus") {
                cancelling.store(true, Ordering::Release);
                let body = "<ScannerStatus><AdfState>ScannerAdfJam</AdfState></ScannerStatus>";
                return format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            }
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        },
        Duration::from_secs(2),
    );
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let cancel = || cancel_now.load(Ordering::Acquire);
    let error = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, cancel, |_| {}).expect_err("the scan was cancelled");
    server.join().unwrap();
    assert_eq!(error.kind(), ErrorKind::Cancelled, "the tray's fault hid the cancel: {error}");
}

#[test]
fn a_transfer_failure_is_kept_with_a_cancel_heard_after_it() {
    let cancel_now = std::sync::Arc::new(AtomicBool::new(false));
    let (cancelling, pages) = (cancel_now.clone(), std::sync::atomic::AtomicUsize::new(0));
    let failed = std::sync::Arc::new(AtomicBool::new(false));
    // Whether the caller's cancel check has answered since the failure: it is asked before the failed request's status
    // is handled, so a status read after that cannot come before the caller has the HTTP 500.
    let handling = std::sync::Arc::new(AtomicBool::new(false));
    let (failing, handled) = (failed.clone(), handling.clone());
    // One PDF arrives and the next page request fails. The caller cancels as a status is read once it is handling the
    // failure; its cancel check answers only on the caller's thread, so no background check cuts the transfer short.
    let (scanner, server) = answering_concurrently(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                if pages.fetch_add(1, Ordering::AcqRel) == 0 {
                    return b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_vec();
                }
                failing.store(true, Ordering::Release);
                empty("500 Internal Server Error")
            } else if line.contains("ScannerStatus") {
                if handled.load(Ordering::Acquire) {
                    cancelling.store(true, Ordering::Release);
                }
                reply("<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>")
            } else {
                empty("204 No Content")
            }
        },
        Duration::from_secs(3),
    );
    let caller = std::thread::current().id();
    let cancel = || {
        if std::thread::current().id() != caller {
            return false;
        }
        let answer = cancel_now.load(Ordering::Acquire);
        if failed.load(Ordering::Acquire) {
            handling.store(true, Ordering::Release);
        }
        answer
    };
    let scan = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), cancel, |_| {}).expect("the PDF is kept");
    server.join().unwrap();
    let warning = scan.warning.unwrap_or_default();
    assert!(warning.contains("HTTP 500") && warning.contains("cancelled"), "the failure or the cancel went unsaid: {warning}");
}

#[test]
fn a_cancel_heard_once_after_a_feeder_refusal_both_stops_the_glass_and_is_said() {
    let posts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = posts.clone();
    let refused = std::sync::Arc::new(AtomicBool::new(false));
    let said = refused.clone();
    let statuses = std::sync::atomic::AtomicUsize::new(0);
    // Paper is loaded when asked; the scanner then refuses the feeder job, and its status says the tray is empty. The
    // caller's cancel check answers yes once, the first time it is asked after that, as one that consumes a
    // notification does.
    let (scanner, server) = answering(
        move |line| {
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                counted.fetch_add(1, Ordering::AcqRel);
                b"HTTP/1.1 409 Conflict\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("ScannerStatus") {
                if statuses.fetch_add(1, Ordering::AcqRel) == 0 {
                    return reply("<ScannerStatus><AdfState>ScannerAdfLoaded</AdfState></ScannerStatus>");
                }
                said.store(true, Ordering::Release);
                reply("<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState></ScannerStatus>")
            } else {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
        },
        Duration::from_secs(2),
    );
    let consumed = AtomicBool::new(false);
    let cancel = || refused.load(Ordering::Acquire) && !consumed.swap(true, Ordering::AcqRel);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let error = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, cancel, |_| {}).expect_err("the scan was cancelled");
    assert_eq!(error.kind(), ErrorKind::Cancelled, "a cancel heard after the refusal went unsaid: {error}");
    server.join().unwrap();
    assert_eq!(posts.load(Ordering::Acquire), 1, "a glass job followed a cancel");
}

/// The background check that hears the caller's cancel in [`cancel_heard_only_by`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hearer {
    ReleaseMonitor,
    StatusWorker,
}

/// A scan whose caller's cancel check answers yes once, and only on `hearer`'s thread. That waits until the status
/// worker has reported the job's image count, since it is the only check that reports one, so its thread is known.
/// The first page request is held until the yes is given; the page then arrives, the next request finds no document,
/// and the job has finished.
fn cancel_heard_only_by(hearer: Hearer) -> Result<Acquisition, ScanError> {
    let heard = std::sync::Arc::new(Gate::default());
    let pages = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (gate, served) = (heard.clone(), pages.clone());
    let (scanner, server) = answering_concurrently(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                if served.fetch_add(1, Ordering::AcqRel) > 0 {
                    return empty("404 Not Found");
                }
                assert!(gate.wait(Duration::from_secs(5)), "the background check never heard the cancel");
                b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_vec()
            } else if line.contains("ScannerStatus") {
                let state = if served.load(Ordering::Acquire) > 1 { "Completed" } else { "Processing" };
                reply(&format!(
                    "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>{state}</JobState>\
                     <ImagesCompleted>1</ImagesCompleted></JobInfo></ScannerStatus>"
                ))
            } else {
                empty("204 No Content")
            }
        },
        Duration::from_secs(5),
    );
    let caller = std::thread::current().id();
    let worker = std::sync::Mutex::new(None::<std::thread::ThreadId>);
    let consumed = AtomicBool::new(false);
    let cancel = || {
        let here = std::thread::current().id();
        let Some(status_worker) = *worker.lock().unwrap() else { return false };
        let ours = match hearer {
            Hearer::StatusWorker => here == status_worker,
            Hearer::ReleaseMonitor => here != status_worker && here != caller,
        };
        let yes = ours && !consumed.swap(true, Ordering::AcqRel);
        if yes {
            heard.open();
        }
        yes
    };
    let progress = |event: ScanEvent| {
        if let ScanEvent::ImagesScanned(_) = event {
            worker.lock().unwrap().get_or_insert(std::thread::current().id());
        }
    };
    let result = scanner.acquire_with_progress(&Capabilities::parse(&caps()).unwrap(), duplex(), cancel, progress);
    server.join().unwrap();
    result
}

/// Whether a scan's outcome reports a cancel: as its error, or, with the pages kept, in its warning.
fn says_cancelled(result: &Result<Acquisition, ScanError>) -> bool {
    match result {
        Err(error) => error.kind() == ErrorKind::Cancelled,
        Ok(scan) => scan.warning.as_deref().is_some_and(|w| w.contains("cancelled")),
    }
}

#[test]
fn a_cancel_only_the_release_monitor_heard_is_still_the_scans_outcome() {
    let result = cancel_heard_only_by(Hearer::ReleaseMonitor);
    assert!(says_cancelled(&result), "a cancel the release monitor heard went unsaid: {result:?}");
}

#[test]
fn a_cancel_only_the_status_worker_heard_is_still_the_scans_outcome() {
    let result = cancel_heard_only_by(Hearer::StatusWorker);
    assert!(says_cancelled(&result), "a cancel the status worker heard went unsaid: {result:?}");
}

#[test]
fn a_cancel_heard_once_after_an_empty_feeders_release_both_stops_the_glass_and_is_said() {
    for cancel_at in [1, 2] {
        let posts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = posts.clone();
        let released = std::sync::Arc::new(AtomicBool::new(false));
        let deleted = released.clone();
        let statuses = std::sync::atomic::AtomicUsize::new(0);
        // The tray reads loaded, the feeder job finds it empty, and the job is released. The caller's cancel check answers
        // yes once, on the release check or just before the fallback POST, as one that consumes a notification does.
        let (scanner, server) = answering(
            move |line| {
                let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
                let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
                if line.starts_with("POST") {
                    counted.fetch_add(1, Ordering::AcqRel);
                    b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                } else if line.contains("NextDocument") {
                    empty("404 Not Found")
                } else if line.contains("ScannerStatus") {
                    let tray = if statuses.fetch_add(1, Ordering::AcqRel) == 0 { "ScannerAdfLoaded" } else { "ScannerAdfEmpty" };
                    reply(&format!("<ScannerStatus><AdfState>{tray}</AdfState></ScannerStatus>"))
                } else {
                    deleted.store(true, Ordering::Release);
                    empty("204 No Content")
                }
            },
            Duration::from_secs(2),
        );
        let checks = std::sync::atomic::AtomicUsize::new(0);
        let cancelled = || released.load(Ordering::Acquire) && checks.fetch_add(1, Ordering::AcqRel) + 1 == cancel_at;
        let auto = Settings { source: Source::AutoDuplex, ..duplex() };
        let error = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, cancelled, |_| {}).expect_err("cancelled");
        server.join().unwrap();
        assert_eq!(posts.load(Ordering::Acquire), 1, "a glass job followed a cancel");
        assert_eq!(error.kind(), ErrorKind::Cancelled, "the cancel that stopped the glass job was not said: {error}");
    }
}

#[test]
fn a_cancel_during_the_release_of_a_failed_transfer_is_said_with_its_error() {
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let during_release = cancel.clone();
    let pages = std::sync::atomic::AtomicUsize::new(0);
    // One PDF arrives, the next page request fails, and the caller cancels while the job is being released.
    let (scanner, server) = answering(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("NextDocument") {
                if pages.fetch_add(1, Ordering::AcqRel) == 0 {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_vec()
                } else {
                    empty("500 Internal Server Error")
                }
            } else if line.starts_with("DELETE") {
                during_release.store(true, Ordering::Release);
                empty("204 No Content")
            } else {
                b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n<ScannerStatus/>".to_vec()
            }
        },
        Duration::from_secs(3),
    );
    let scan = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || cancel.load(Ordering::Acquire), |_| {}).expect("the PDF is kept");
    server.join().unwrap();
    assert_eq!(scan.documents, [b"%PDF-A"]);
    let warning = scan.warning.unwrap_or_default();
    assert!(warning.contains("HTTP 500") && warning.contains("Scan cancelled."), "the transfer error or the cancel was not said: {warning}");
}

#[test]
fn a_failed_job_keeps_the_device_until_its_release_is_done() {
    let key = format!("escl-test-{}", line!());
    let during_release = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen = during_release.clone();
    let device = key.clone();
    // The job is created, its first page fails, and the release (DELETE) records what another job would hear.
    let (scanner, server) = answering(
        move |line| {
            let empty = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.starts_with("DELETE") {
                let next = guard::lease(&device);
                seen.lock().unwrap().get_or_insert(next.as_ref().err().map(ScanError::kind));
                if let Ok(lease) = next {
                    lease.finished(true);
                }
                empty("204 No Content")
            } else if line.contains("ScannerStatus") {
                b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n<ScannerStatus/>".to_vec()
            } else {
                empty("500 Internal Server Error")
            }
        },
        Duration::from_secs(2),
    );
    let scanner = scanner.with_device_id(&key);
    let failed = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    assert!(failed.is_err(), "the page failed");
    server.join().unwrap();
    let heard = during_release.lock().unwrap().expect("the job was released");
    assert_eq!(heard, Some(ErrorKind::Busy), "the device's rest began before its failed job was cleaned up");
    assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting), "a failed job still rests the device");
}

#[test]
fn a_panicking_app_callback_still_releases_the_job_on_the_scanner() {
    fn refuse(_: Vec<u8>) -> Result<(Vec<u8>, usize), ScanError> {
        panic!("the app's PDF check failed")
    }
    let caps = Capabilities::parse(&caps()).unwrap();
    // The progress callback panics as the job starts.
    let (scanner, server) = serve(vec![create(), Reply("DELETE", JOB, 204, "", vec![])]);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scanner.acquire_with_progress(
            &caps,
            duplex(),
            || false,
            |event| {
                if event == ScanEvent::Scanning {
                    panic!("the app's progress callback failed");
                }
            },
        )
    }));
    assert!(unwound.is_err(), "the callback's panic reaches the caller");
    assert!(server.join().is_ok(), "the job was not released");
    // The PDF inspector panics on the first document.
    let (scanner, server) = serve(vec![create(), Reply("GET", NEXT, 200, "", b"%PDF-A".to_vec()), Reply("DELETE", JOB, 204, "", vec![])]);
    let scanner = scanner.with_pdf_inspector(refuse);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scanner.acquire(&caps, duplex(), || false, |_| {})));
    assert!(unwound.is_err(), "the inspector's panic reaches the caller");
    assert!(server.join().is_ok(), "the job was not released");
}

#[test]
fn an_automatic_scan_offers_every_resolution_both_sources_take_not_only_their_shared_samples() {
    let range = |min: u32, max: u32, step: u32| {
        ["X", "Y"]
            .map(|axis| format!("<s:{axis}ResolutionRange><s:Min>{min}</s:Min><s:Max>{max}</s:Max><s:Step>{step}</s:Step></s:{axis}ResolutionRange>"))
            .join("")
    };
    let discrete =
        |dpi: u32| format!("<s:DiscreteResolution><s:XResolution>{dpi}</s:XResolution><s:YResolution>{dpi}</s:YResolution></s:DiscreteResolution>");
    // A grey glass scanning 100 to 1200 dpi in steps of 10, and a two-sided feeder given by `feeder`.
    let read = |feeder: String| {
        let xml = caps()
            .replace("RGB24", "Grayscale8")
            .replacen(&discrete(100), &format!("<s:ResolutionRange>{}</s:ResolutionRange>", range(100, 1200, 10)), 1)
            .replacen(&discrete(300), &feeder, 1);
        Capabilities::parse(&xml).unwrap()
    };
    // The feeder's only resolution lies between the glass's offered samples.
    let caps = read(discrete(500));
    assert!(!caps.resolutions(Source::Glass, Colour::Gray).contains(&500), "the glass alone offers samples");
    assert_eq!(caps.resolutions(Source::AutoDuplex, Colour::Gray), [500]);
    // Two ranges: the overlap starts at 110, which neither source's own samples name.
    let caps = read(format!("<s:ResolutionRange>{}</s:ResolutionRange>", range(105, 1205, 5)));
    let offered = caps.resolutions(Source::AutoDuplex, Colour::Gray);
    assert!(offered.contains(&110) && offered.contains(&300) && offered.len() <= 32, "{offered:?}");
    for dpi in offered {
        assert!(caps.supports(Settings { source: Source::AutoDuplex, dpi, ..duplex() }), "{dpi}");
    }
}

#[test]
fn many_resolution_ranges_still_find_the_one_both_sources_share_or_say_the_offer_is_cut() {
    let range = |min: u32, max: u32, step: u32| {
        let axes = ["X", "Y"]
            .map(|axis| format!("<s:{axis}ResolutionRange><s:Min>{min}</s:Min><s:Max>{max}</s:Max><s:Step>{step}</s:Step></s:{axis}ResolutionRange>"))
            .join("");
        format!("<s:ResolutionRange>{axes}</s:ResolutionRange>")
    };
    let discrete =
        |dpi: u32| format!("<s:DiscreteResolution><s:XResolution>{dpi}</s:XResolution><s:YResolution>{dpi}</s:YResolution></s:DiscreteResolution>");
    let read = |glass: String, feeder: String| {
        let xml = caps().replace("RGB24", "Grayscale8").replacen(&discrete(100), &glass, 1).replacen(&discrete(300), &feeder, 1);
        Capabilities::parse(&xml).unwrap()
    };
    // 64 glass ranges far below, then the only one that meets the feeder's. Neither source's own samples land in
    // the overlap (the glass takes every 3rd value from 10000, the feeder every 2nd from 10001), but both take 10003.
    let far: String = (0..64).map(|i| range(100 + i, 1200 + i, 10)).collect();
    let caps = read(far + &range(10000, 10102, 3), range(10001, 10101, 2));
    let offered = caps.resolutions(Source::AutoDuplex, Colour::Gray);
    assert!(offered.contains(&10003), "{offered:?}");
    assert!(caps.resolutions_complete(Source::AutoDuplex, Colour::Gray));
    // 70 ranges a side that all meet make 4900 pairs, past the limit: the offer then says it may be missing values.
    let glass: String = (0..70).map(|i| range(100 + i, 5000, 10)).collect();
    let feeder: String = (0..70).map(|i| range(101 + i, 5000, 5)).collect();
    let crowded = read(glass, feeder);
    assert!(!crowded.resolutions_complete(Source::AutoDuplex, Colour::Gray), "a cut offer was reported as whole");
    // A source without ranges to compare is always whole.
    assert!(crowded.resolutions_complete(Source::Glass, Colour::Gray));
}

#[test]
fn a_merged_set_writes_each_services_ticket_from_that_services_own_profiles() {
    // One scanner answers on HTTPS with 300 dpi and on HTTP with 600 dpi; the app merges both for display.
    let at = |dpi: u32| format!("<s:XResolution>{dpi}</s:XResolution><s:YResolution>{dpi}</s:YResolution>");
    let https = Capabilities::parse(&caps()).unwrap().served_by("https://scanner.local/eSCL/");
    let http = Capabilities::parse(&caps().replace(&at(300), &at(600))).unwrap().served_by("http://scanner.local/eSCL/");
    let mut merged = https.clone();
    merged.include(&http);
    let (low, high) = (duplex(), Settings { dpi: 600, ..duplex() });
    assert!(merged.resolutions(Source::Duplex, Colour::Gray).contains(&600), "the union is shown");
    assert!(merged.ticket_for(low, "https://scanner.local/eSCL/").is_ok());
    assert!(merged.ticket_for(high, "http://scanner.local/eSCL/").is_ok());
    assert!(merged.ticket_for(high, "https://scanner.local/eSCL/").is_err(), "HTTPS was sent a setting only HTTP offers");
}

#[test]
fn a_range_list_profiles_share_is_expanded_once_and_equal_ranges_in_other_lists_once() {
    let range = crate::capabilities::DpiRange::new(100, 1200, 10).unwrap();
    let profile = |ranges: &std::sync::Arc<[crate::capabilities::DpiRange]>, colour| crate::capabilities::Profile {
        mode: Source::Glass,
        min: (1, 1),
        max: (2550, 4200),
        colours: vec![colour],
        resolutions: [100, 1200].into(),
        ranges: ranges.clone(),
        escl: None,
        native_route: 0,
        #[cfg(windows)]
        wia_area: None,
        #[cfg(windows)]
        twain: false,
    };
    let shared: std::sync::Arc<[crate::capabilities::DpiRange]> = [range].into();
    let separate: std::sync::Arc<[crate::capabilities::DpiRange]> = [range].into();
    // Three profiles of one advertised setting share its list; a fourth advertises an equal range in its own.
    let caps = Capabilities {
        model: "Office scanner".into(),
        profiles: vec![
            profile(&shared, Colour::Gray),
            profile(&shared, Colour::Gray),
            profile(&shared, Colour::Gray),
            profile(&separate, Colour::Gray),
        ],
    };
    assert_eq!(caps.range_lists(Source::Glass, Colour::Gray).len(), 2, "a shared list was expanded more than once");
    assert_eq!(caps.long_ranges(Source::Glass, Colour::Gray), [range], "equal ranges from distinct lists are one");
}

#[test]
fn a_resolution_domain_referenced_many_times_is_looked_through_once() {
    let profile = |mode, resolutions: &std::sync::Arc<[u32]>| crate::capabilities::Profile {
        mode,
        min: (1, 1),
        max: (2550, 4200),
        colours: vec![Colour::Gray],
        resolutions: resolutions.clone(),
        ranges: std::sync::Arc::default(),
        escl: None,
        native_route: 0,
        #[cfg(windows)]
        wia_area: None,
        #[cfg(windows)]
        twain: false,
    };
    // The glass takes 100 and 300; the feeder 1,024 values from 300, in one list that 1,024 of its profiles share.
    let glass: std::sync::Arc<[u32]> = [100, 300].into();
    let shared: std::sync::Arc<[u32]> = (300..1324).collect::<Vec<u32>>().into();
    let mut profiles = vec![profile(Source::Glass, &glass); 16];
    profiles.extend((0..1024).map(|_| profile(Source::Duplex, &shared)));
    let caps = Capabilities { model: "Office scanner".into(), profiles };
    crate::capabilities::DOMAIN_READS.with(|reads| {
        reads.set(0);
        assert!(caps.papers(Source::AutoDuplex, Colour::Gray, 100).is_empty());
        assert!(reads.get() < caps.profiles.len(), "shared DPI list searched for each profile");
    });
    // Looking 100 up once in each copy of the list would spend 1,024 × 1,024 checks before 300 is reached.
    let (common, whole) = caps.common_resolutions_within(Source::Duplex, Colour::Gray, 1 << 20);
    assert!(whole && common.contains(&300), "a value both sources take was lost to a repeated reference: {common:?}");
}

#[test]
fn explicit_sources_share_dpi_checks_but_keep_each_scan_area() {
    use crate::capabilities::DOMAIN_READS;
    let mut parsed = Capabilities::parse(&caps()).unwrap();
    let good = parsed.profiles.iter().find(|p| p.mode == Source::Duplex).unwrap().clone();
    let mut miss = good.clone();
    miss.resolutions = vec![100, 200].into();
    let mut small = good.clone();
    small.max = (1, 1);
    parsed.profiles = vec![miss; 100];
    parsed.profiles.extend([small, good]);
    DOMAIN_READS.set(0);
    assert!(parsed.papers(Source::Duplex, Colour::Gray, 300).contains(&Paper::Letter));
    assert!(DOMAIN_READS.get() < parsed.profiles.len());
    DOMAIN_READS.set(0);
    assert!(parsed.ticket(Settings { paper: Paper::Letter, ..duplex() }).is_ok());
    assert!(DOMAIN_READS.get() < parsed.profiles.len());
}

#[test]
fn finding_which_offered_resolutions_both_sources_take_stops_within_its_budget() {
    let range = |min: u32, max: u32, step: u32| {
        let axes = ["X", "Y"]
            .map(|axis| format!("<s:{axis}ResolutionRange><s:Min>{min}</s:Min><s:Max>{max}</s:Max><s:Step>{step}</s:Step></s:{axis}ResolutionRange>"))
            .join("");
        format!("<s:ResolutionRange>{axes}</s:ResolutionRange>")
    };
    let discrete =
        |dpi: u32| format!("<s:DiscreteResolution><s:XResolution>{dpi}</s:XResolution><s:YResolution>{dpi}</s:YResolution></s:DiscreteResolution>");
    // Forty short ranges on each side that never meet: every value one side offers is looked up in each of the
    // other side's ranges, while the range pairs stay far below their own limits.
    let glass: String = (0..40).map(|i| range(100 + 1000 * i, 150 + 1000 * i, 1)).collect();
    let feeder: String = (0..40).map(|i| range(600 + 1000 * i, 650 + 1000 * i, 1)).collect();
    let xml = caps().replace("RGB24", "Grayscale8").replacen(&discrete(100), &glass, 1).replacen(&discrete(300), &feeder, 1);
    let caps = Capabilities::parse(&xml).unwrap();
    let (_, whole) = caps.common_resolutions_within(Source::Duplex, Colour::Gray, usize::MAX);
    assert!(whole, "with room to look, the comparison is whole");
    let (_, whole) = caps.common_resolutions_within(Source::Duplex, Colour::Gray, 100);
    assert!(!whole, "a comparison cut short by its budget was reported as whole");
    // The budget is one for the whole comparison, not one per value: with both sources at [100, 300], looking up 100
    // spends both units of a budget of 2, and 300 is not looked up.
    let profile = |mode| crate::capabilities::Profile {
        mode,
        min: (1, 1),
        max: (2550, 4200),
        colours: vec![Colour::Gray],
        resolutions: [100, 300].into(),
        ranges: std::sync::Arc::default(),
        escl: None,
        native_route: 0,
        #[cfg(windows)]
        wia_area: None,
        #[cfg(windows)]
        twain: false,
    };
    let mut caps = Capabilities { model: "Office scanner".into(), profiles: vec![profile(Source::Glass), profile(Source::Duplex)] };
    assert_eq!(caps.common_resolutions_within(Source::Duplex, Colour::Gray, 2), (vec![100], false), "the budget was renewed for each value");
    let mut other = caps.clone();
    let network =
        std::sync::Arc::new(crate::capabilities::Escl { version: "2.62".into(), service: Some("http://192.168.1.20/eSCL/".into()), peer: None });
    for p in &mut other.profiles {
        p.escl = Some(network.clone());
        p.resolutions = [600, 900].into();
    }
    caps.include(&other);
    for _ in 0..32 {
        assert_eq!(caps.common_resolutions_within(Source::Duplex, Colour::Gray, 2), (vec![100], false));
    }
    caps.profiles.reverse();
    assert_eq!(caps.common_resolutions_within(Source::Duplex, Colour::Gray, 2), (vec![600], false));
}

#[test]
fn temporary_missing_document_during_active_feeder_does_not_drop_the_back() {
    let active = b"<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>";
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-A".to_vec()),
        Reply("GET", NEXT, 404, "", vec![]),
        Reply("GET", "/eSCL/ScannerStatus", 200, "", active.to_vec()),
        Reply("GET", NEXT, 200, "", b"%PDF-B".to_vec()),
        Reply("GET", NEXT, 404, "", vec![]),
        status("ScannerAdfEmpty"),
        Reply("GET", NEXT, 404, "", vec![]),
        status("ScannerAdfEmpty"),
        Reply("GET", NEXT, 404, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        // A finished job is deleted, so the scanner does not keep it open.
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(result.documents, [b"%PDF-A", b"%PDF-B"]);
    assert!(result.warning.is_none());
    server.join().unwrap();
}

#[test]
fn cancelled_transfers_close_before_the_server_releases_headers_or_body() {
    for (held, final_delete) in [("hold for cancel", 204), ("hold for cancel during body", 503)] {
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (scanner, server) = serve_with_cancel(
            vec![
                create(),
                Reply("GET", NEXT, 200, "", b"%PDF-complete".to_vec()),
                Reply("GET", NEXT, 200, held, vec![]),
                Reply("DELETE", JOB, 503, "", vec![]),
                Reply("DELETE", JOB, final_delete, "", vec![]),
            ],
            Some(stop.clone()),
        );
        let (started, receiving) = std::sync::mpsc::channel();
        let result = std::thread::scope(|scope| {
            if held == "hold for cancel during body" {
                let stop = stop.clone();
                scope.spawn(move || {
                    receiving.recv_timeout(Duration::from_secs(30)).expect("partial body must reach the client");
                    std::thread::sleep(Duration::from_millis(100));
                    stop.store(true, Ordering::Release);
                });
            }
            scanner.acquire_with_progress(
                &Capabilities::parse(&caps()).unwrap(),
                duplex(),
                || stop.load(Ordering::Acquire),
                |event| {
                    if matches!(event, ScanEvent::Receiving { transfer: 2, .. }) {
                        let _ = started.send(());
                    }
                },
            )
        })
        .unwrap();
        assert_eq!(result.documents, [b"%PDF-complete"]);
        let warning = result.warning.unwrap();
        assert!(warning.contains("cancelled"));
        assert_eq!(warning.contains("Could not confirm"), final_delete == 503);
        server.join().unwrap();
    }
}

#[test]
fn an_automatic_scan_whose_settings_only_one_source_takes_is_refused_before_contacting_the_scanner() {
    // The fixture's glass scans colour at 100 dpi and its feeder grey at 300: grey at 300 works only while the
    // feeder holds paper, so an automatic scan with it is refused whatever the tray holds.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let scanner = fixture_scanner(&listener);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let refused = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), auto, || false, |_| {}).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "nothing was asked of the scanner");
}

/// [`caps`] with a glass that scans grey at 300 dpi too, so automatic scans with those settings work from either.
fn shared_caps() -> String {
    caps()
        .replace("RGB24", "Grayscale8")
        .replace("<s:XResolution>100</s:XResolution><s:YResolution>100", "<s:XResolution>300</s:XResolution><s:YResolution>300")
}

#[test]
fn a_redirected_job_creation_is_unconfirmed_and_does_not_turn_to_the_glass() {
    // The feeder POST is answered 303, which may mean the scanner took the job, and the tray then reads empty. No
    // glass job may join one that may be feeding paper.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let scanner = fixture_scanner(&listener);
    listener.set_nonblocking(true).unwrap();
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (mut statuses, mut posts) = (0, 0);
        while matches!(stopped.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
            let Ok((stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let mut request = BufReader::new(stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            fixture_request(&mut line);
            let mut length = 0;
            loop {
                let mut header = String::new();
                if request.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some((key, value)) = header.split_once(':')
                    && key.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            let _ = request.read_exact(&mut body);
            let mut stream = request.into_inner();
            if line.starts_with("GET /eSCL/ScannerStatus ") {
                statuses += 1;
                let tray = if statuses == 1 { "ScannerAdfLoaded" } else { "ScannerAdfEmpty" };
                let xml = format!("<ScannerStatus><AdfState>{tray}</AdfState></ScannerStatus>");
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len());
            } else if line.starts_with("POST /eSCL/ScanJobs ") {
                posts += 1;
                let _ = stream.write_all(b"HTTP/1.1 303 See Other\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            } else {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        }
        posts
    });
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let failed = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).unwrap_err();
    stop.send(()).unwrap();
    assert_ne!(failed.kind(), ErrorKind::FeederEmpty, "{failed}");
    assert_eq!(server.join().unwrap(), 1, "a glass job followed a creation that may have started");
}

#[test]
fn a_feeder_emptied_before_the_job_was_created_turns_an_automatic_scan_to_the_glass() {
    let (scanner, server) = serve(vec![
        // Paper is loaded when asked, then taken out: the scanner refuses the feeder job, and says why.
        status("ScannerAdfLoaded"),
        Reply("POST", "/eSCL/ScanJobs", 409, "", vec![]),
        status("ScannerAdfEmpty"),
        Reply("POST", "/eSCL/ScanJobs", 201, "Location: /eSCL/ScanJobs/one\r\nX-Test-Glass: 1\r\n", vec![]),
        Reply("GET", NEXT, 200, "", b"%PDF-glass".to_vec()),
        Reply("GET", NEXT, 404, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let scan = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).expect("the glass is scanned");
    assert_eq!(scan.documents, [b"%PDF-glass".to_vec()]);
    assert_eq!(scan.source, Source::Glass);
    server.join().unwrap();
}

#[test]
fn a_resting_scanner_is_not_asked_its_status_and_a_status_fault_starts_no_rest() {
    let caps = Capabilities::parse(&shared_caps()).unwrap();
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    // A jam read before any job is the scan's error, but no job was sent, so the scanner is not made to rest.
    let (scanner, server) = serve(vec![status("ScannerAdfJam"), status("ScannerAdfJam")]);
    for _ in 0..2 {
        let jammed = scanner.acquire(&caps, auto, || false, |_| {}).unwrap_err();
        assert_eq!(jammed.kind(), ErrorKind::PaperJam, "{jammed}");
    }
    server.join().unwrap();
    // After a job that did not end cleanly the scanner rests, and its status is not read either.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap();
    drop(crate::guard::lease(&scanner.device_key()).unwrap());
    let refused = scanner.acquire(&caps, auto, || false, |_| {}).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Resting, "{refused}");
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "nothing was asked of the scanner");
}

#[test]
fn a_feeder_job_that_scanned_a_page_it_never_sent_is_not_an_empty_feeder() {
    // The tray read loaded and the scanner took the feeder job. It then reports one image scanned and the tray empty,
    // but no document arrives: the page is missing, and no glass scan replaces it.
    let finished = "<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri>\
                    <JobState>Completed</JobState><ImagesCompleted>1</ImagesCompleted></JobInfo></ScannerStatus>";
    let (scanner, server) = serve(vec![
        status("ScannerAdfLoaded"),
        create(),
        Reply("GET", NEXT, 404, "", vec![]),
        Reply("GET", "/eSCL/ScannerStatus", 200, "", finished.as_bytes().to_vec()),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let missing = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).unwrap_err();
    assert_ne!(missing.kind(), ErrorKind::FeederEmpty, "{missing}");
    assert!(missing.message().contains("1 scanned image"), "{missing}");
    server.join().unwrap();
}

#[test]
fn a_scanned_image_reported_once_is_not_forgotten_when_a_later_status_leaves_the_job_out() {
    // While the job runs it reports one image scanned; the next status shows the tray empty and no job at all, and
    // no document ever arrives. The scan found paper, so this is no empty feeder and no glass scan follows.
    let running = "<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri>\
                   <JobState>Processing</JobState><ImagesCompleted>1</ImagesCompleted></JobInfo></ScannerStatus>";
    let (scanner, server) = serve(vec![
        status("ScannerAdfLoaded"),
        create(),
        Reply("GET", NEXT, 503, "", vec![]),
        Reply("GET", "/eSCL/ScannerStatus", 200, "", running.as_bytes().to_vec()),
        Reply("GET", NEXT, 404, "", vec![]),
        status("ScannerAdfEmpty"),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let failed = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).unwrap_err();
    assert_ne!(failed.kind(), ErrorKind::FeederEmpty, "{failed}");
    assert!(failed.message().contains("1 scanned image"), "{failed}");
    server.join().unwrap();
}

#[test]
fn a_failed_document_request_from_a_job_that_scanned_a_page_is_not_an_empty_feeder() {
    for images in [1, 2, 0] {
        // A 500 remains a failed transfer even when the tray now reads empty. Only a positive count indicates lost images.
        let finished = "<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri>\
                    <JobState>Completed</JobState><ImagesCompleted>1</ImagesCompleted></JobInfo></ScannerStatus>";
        let (scanner, server) = serve(vec![
            status("ScannerAdfLoaded"),
            create(),
            Reply("GET", NEXT, 500, "", vec![]),
            Reply("GET", "/eSCL/ScannerStatus", 200, "", finished.replace(">1<", &format!(">{images}<")).into_bytes()),
            Reply("DELETE", JOB, 204, "", vec![]),
        ]);
        let auto = Settings { source: Source::AutoDuplex, ..duplex() };
        let failed = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).unwrap_err();
        assert_ne!(failed.kind(), ErrorKind::FeederEmpty, "{failed}");
        server.join().unwrap();
        assert_eq!(failed.kind(), ErrorKind::Other);
        assert!(failed.message().contains("HTTP 500"), "{failed}");
        assert_eq!(failed.message().contains("scanned image"), images > 0, "{failed}");
        if images > 0 {
            assert!(failed.message().contains(&format!("{images} scanned image")), "{failed}");
        }
    }
}

#[test]
fn an_error_while_the_feeder_job_still_runs_is_not_an_empty_feeder() {
    // The last sheet has left the tray, so it reads empty, but the job is still processing it when a document
    // request fails: that is the transfer's error, not an empty feeder, and no glass scan follows.
    let running = "<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri>\
                   <JobState>Processing</JobState></JobInfo></ScannerStatus>";
    let (scanner, server) = serve(vec![
        status("ScannerAdfLoaded"),
        create(),
        Reply("GET", NEXT, 502, "", vec![]),
        Reply("GET", "/eSCL/ScannerStatus", 200, "", running.as_bytes().to_vec()),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let failed = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).unwrap_err();
    assert_ne!(failed.kind(), ErrorKind::FeederEmpty, "{failed}");
    assert!(failed.message().contains("HTTP 502"), "{failed}");
    server.join().unwrap();
}

#[test]
fn a_cancel_check_that_panics_before_any_job_starts_no_rest() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let scanner = fixture_scanner(&listener);
    let caps = Capabilities::parse(&caps()).unwrap();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scanner.acquire(&caps, duplex(), || panic!("the host's cancel check failed"), |_| {})
    }));
    assert!(unwound.is_err(), "the callback's panic reaches the caller");
    // Nothing reached the scanner, so it is free at once, not resting.
    assert!(crate::guard::lease(&scanner.device_key()).is_ok());
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "nothing was asked of the scanner");
}

#[test]
fn a_cancel_check_that_panics_while_the_job_is_created_still_releases_the_job() {
    let posting = std::sync::Arc::new(AtomicBool::new(false));
    let released = std::sync::Arc::new(AtomicBool::new(false));
    let (seen, deleted) = (posting.clone(), released.clone());
    let (scanner, server) = answering(
        move |line| {
            if line.starts_with("POST") {
                // The app's cancel check fails while the scanner is still taking the job.
                seen.store(true, Ordering::Release);
                std::thread::sleep(Duration::from_millis(300));
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.starts_with("DELETE /eSCL/ScanJobs/one ") {
                deleted.store(true, Ordering::Release);
                b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
        },
        Duration::from_secs(2),
    );
    let caps = Capabilities::parse(&caps()).unwrap();
    let cancelled = || {
        assert!(!posting.load(Ordering::Acquire), "the host's cancel check failed");
        false
    };
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scanner.acquire(&caps, duplex(), cancelled, |_| {})));
    assert!(unwound.is_err(), "the callback's panic reaches the caller");
    server.join().unwrap();
    assert!(released.load(Ordering::Acquire), "the job the scanner took was left running on it");
}

#[test]
fn an_automatic_scans_cancel_check_that_panics_once_the_job_is_confirmed_still_releases_it() {
    let posted = std::sync::Arc::new(AtomicBool::new(false));
    let released = std::sync::Arc::new(AtomicBool::new(false));
    let (seen, deleted) = (posted.clone(), released.clone());
    let (scanner, server) = answering(
        move |line| {
            let reply = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
            if line.starts_with("POST") {
                seen.store(true, Ordering::Release);
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.contains("ScannerStatus") {
                reply("<ScannerStatus><AdfState>ScannerAdfLoaded</AdfState></ScannerStatus>")
            } else if line.starts_with("DELETE /eSCL/ScanJobs/one ") {
                deleted.store(true, Ordering::Release);
                b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
        },
        Duration::from_secs(2),
    );
    // The app's cancel check fails on the calling thread once the scanner has confirmed the feeder job.
    let caller = std::thread::current().id();
    let cancelled = || {
        assert!(!(posted.load(Ordering::Acquire) && std::thread::current().id() == caller), "the host's cancel check failed");
        false
    };
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let caps = Capabilities::parse(&shared_caps()).unwrap();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scanner.acquire(&caps, auto, cancelled, |_| {})));
    assert!(unwound.is_err(), "the callback's panic reaches the caller");
    server.join().unwrap();
    assert!(released.load(Ordering::Acquire), "the confirmed job was left on the scanner");
}

#[test]
fn an_automatic_scan_cancelled_before_it_starts_does_not_ask_the_status() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let scanner = fixture_scanner(&listener);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let cancelled = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || true, |_| {}).unwrap_err();
    assert_eq!(cancelled.kind(), ErrorKind::Cancelled, "{cancelled}");
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "nothing was asked of the scanner");
}

#[test]
fn an_accepted_feeder_job_that_finds_the_tray_empty_turns_an_automatic_scan_to_the_glass_once_released() {
    let completed = || {
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        )
    };
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let caps = Capabilities::parse(&shared_caps()).unwrap();
    // The tray read loaded, the scanner took the feeder job, then found no paper; the job is released.
    let (scanner, server) = serve(vec![
        status("ScannerAdfLoaded"),
        create(),
        Reply("GET", NEXT, 503, "", vec![]),
        status("ScannerAdfEmpty"),
        Reply("DELETE", JOB, 204, "", vec![]),
        Reply("POST", "/eSCL/ScanJobs", 201, "Location: /eSCL/ScanJobs/one\r\nX-Test-Glass: 1\r\n", vec![]),
        Reply("GET", NEXT, 200, "", b"%PDF-glass".to_vec()),
        Reply("GET", NEXT, 404, "", vec![]),
        completed(),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let scan = scanner.acquire(&caps, auto, || false, |_| {}).expect("the glass is scanned");
    assert_eq!(scan.documents, [b"%PDF-glass".to_vec()]);
    assert_eq!(scan.source, Source::Glass);
    server.join().unwrap();
    // A release the scanner only accepted may leave the feeder job running, so no glass job follows it.
    let (scanner, server) = serve(vec![
        status("ScannerAdfLoaded"),
        create(),
        Reply("GET", NEXT, 503, "", vec![]),
        status("ScannerAdfEmpty"),
        Reply("DELETE", JOB, 202, "", vec![]),
        Reply("DELETE", JOB, 202, "", vec![]),
    ]);
    let empty = scanner.acquire(&caps, auto, || false, |_| {}).unwrap_err();
    assert_eq!(empty.kind(), ErrorKind::FeederEmpty, "{empty}");
    assert!(empty.check_before_retry().is_some());
    server.join().unwrap();
}

#[test]
fn an_automatic_scan_reports_the_source_it_took() {
    let (scanner, server) = serve(vec![
        status("ScannerAdfLoaded"),
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-front".to_vec()),
        Reply("GET", NEXT, 404, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let auto = Settings { source: Source::AutoDuplex, ..duplex() };
    let complete = scanner.acquire(&Capabilities::parse(&shared_caps()).unwrap(), auto, || false, |_| {}).unwrap();
    assert_eq!(complete.documents, [b"%PDF-front".to_vec()]);
    assert_eq!(complete.source, Source::Duplex, "the loaded feeder, both sides");
    server.join().unwrap();
}

#[test]
fn both_sides_arrive_in_device_order_once() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-front".to_vec()),
        Reply("GET", NEXT, 200, "", b"%PDF-back".to_vec()),
        Reply("GET", NEXT, 404, "", vec![]),
        status("ScannerAdfEmpty"),
        Reply("GET", NEXT, 404, "", vec![]),
        status("ScannerAdfEmpty"),
        // A slow answer: the client's background status poll asks before its transfer does, and both must see the
        // job completed.
        Reply("GET", NEXT, 404, "slow", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        // A finished job is deleted, so the scanner does not keep it open.
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let complete = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(complete.documents, [b"%PDF-front".to_vec(), b"%PDF-back".to_vec()]);
    assert!(complete.warning.is_none());
    server.join().unwrap();
}

#[test]
fn reports_partial_bytes_for_fixed_and_chunked_transfers_without_guessing_a_job_total() {
    use std::sync::Mutex;
    let mut first = b"%PDF-front".to_vec();
    first.resize(128 * 1024, b' ');
    let mut second = b"%PDF-back".to_vec();
    second.resize(96 * 1024, b' ');
    let mut chunk = format!("{:x}\r\n", second.len()).into_bytes();
    chunk.extend_from_slice(&second);
    chunk.extend_from_slice(b"\r\n0\r\n\r\n");
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "hold for status", first.clone()),
        Reply("GET", NEXT, 200, "Transfer-Encoding: chunked\r\n", chunk),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        // A finished job is deleted, so the scanner does not keep it open.
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let seen = Mutex::new(Vec::new());
    let job = scanner.acquire_with_progress(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |ev| seen.lock().unwrap().push(ev)).unwrap();
    let events = seen.into_inner().unwrap();
    assert!(
        events.iter().any(
            |e| matches!(e, ScanEvent::Receiving { transfer: 1, bytes, length: Some(n) } if 0 < *bytes && bytes < n && *n == first.len() as u64)
        )
    );
    assert!(
        events.iter().any(|e| matches!(e, ScanEvent::Receiving { transfer: 2, bytes, length: None } if 0 < *bytes && *bytes < second.len() as u64))
    );
    assert_eq!(
        events
            .iter()
            .filter_map(|e| match e {
                ScanEvent::Received(n) => Some(*n),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(job.documents, [first, second]);
    assert!(job.warning.is_none());
    server.join().unwrap();
}

#[test]
fn jam_keeps_previously_delivered_documents() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-front".to_vec()),
        Reply("GET", NEXT, 503, "", vec![]),
        status("ScannerAdfJam"),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let partial = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(partial.documents.len(), 1);
    assert!(partial.warning.unwrap().contains("Jam"));
    server.join().unwrap();
}

#[test]
fn cancellation_releases_the_job_and_keeps_received_data() {
    let stop = AtomicBool::new(false);
    let (scanner, server) = serve(vec![create(), Reply("GET", NEXT, 200, "", b"%PDF-front".to_vec()), Reply("DELETE", JOB, 200, "", vec![])]);
    let partial = scanner
        .acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || stop.load(Ordering::Relaxed), |_| stop.store(true, Ordering::Relaxed))
        .unwrap();
    assert_eq!(partial.documents.len(), 1);
    assert!(partial.warning.unwrap().contains("cancelled"));
    server.join().unwrap();
}

#[test]
fn an_accepted_but_unfinished_release_is_not_confirmed() {
    let stop = AtomicBool::new(false);
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-front".to_vec()),
        Reply("DELETE", JOB, 202, "", vec![]),
        Reply("DELETE", JOB, 202, "", vec![]),
    ]);
    let partial = scanner
        .acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || stop.load(Ordering::Relaxed), |_| stop.store(true, Ordering::Relaxed))
        .unwrap();
    assert_eq!(partial.documents.len(), 1);
    assert!(partial.warning.unwrap().contains("Could not confirm the job was released"));
    server.join().unwrap();
}

#[test]
fn a_cancel_once_the_job_is_confirmed_releases_it() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let scanner = fixture_scanner(&listener);
    let cancel = AtomicBool::new(false);
    listener.set_nonblocking(true).unwrap();
    // The scanner takes the job (201 with its location); the user cancels once the client has confirmed it. The
    // server returns whether the job was released.
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let Ok((stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let mut request = BufReader::new(stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            let prefix = fixture_request(&mut line);
            let mut length = 0;
            loop {
                let mut header = String::new();
                if request.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some((key, value)) = header.split_once(':')
                    && key.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            let _ = request.read_exact(&mut body);
            let mut stream = request.into_inner();
            if line.starts_with("POST") {
                let _ =
                    write!(stream, "HTTP/1.1 201 Created\r\nLocation: {prefix}/eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            } else if line.starts_with("DELETE /eSCL/ScanJobs/one ") {
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                return true;
            } else if line.contains("ScannerStatus") {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n<ScannerStatus/>");
            } else {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        }
        false
    });
    // The client reports scanning only once it holds a confirmed job.
    let error = scanner
        .acquire_with_progress(
            &Capabilities::parse(&caps()).unwrap(),
            duplex(),
            || cancel.load(Ordering::Acquire),
            |event| {
                if matches!(event, ScanEvent::Scanning) {
                    cancel.store(true, Ordering::Release);
                }
            },
        )
        .expect_err("the scan was cancelled");
    assert_eq!(error.kind(), ErrorKind::Cancelled, "{error}");
    assert!(server.join().unwrap(), "the confirmed job was not released (no DELETE /eSCL/ScanJobs/one)");
}

#[test]
fn a_finished_job_whose_release_is_only_accepted_warns_and_rests_the_scanner() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-A".to_vec()),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        Reply("DELETE", JOB, 202, "", vec![]),
        Reply("DELETE", JOB, 202, "", vec![]),
    ]);
    let caps = Capabilities::parse(&caps()).unwrap();
    let scan = scanner.acquire(&caps, duplex(), || false, |_| {}).unwrap();
    assert_eq!(scan.documents, [b"%PDF-A"]);
    let check = scan.check_before_retry().expect("unconfirmed release requires independent verification").clone();
    assert!(scan.warning.unwrap().contains("Could not confirm"));
    // The server fails on any request it was not scripted to expect, so a second job would show there too.
    let refused = scanner.acquire(&caps, duplex(), || false, |_| {}).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Resting, "{refused}");
    assert_eq!(refused.check_before_retry(), Some(&check));
    check.confirm_idle();
    assert!(refused.check_before_retry().is_none());
    server.join().unwrap();
}

#[test]
fn a_cancel_while_the_finished_job_is_released_is_kept_with_the_pages() {
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let during_release = cancel.clone();
    let documents = std::sync::atomic::AtomicUsize::new(0);
    let (scanner, server) = answering(
        move |line| {
            let reply = |status: &str, body: &[u8]| {
                let mut reply = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
                reply.extend_from_slice(body);
                reply
            };
            if line.starts_with("POST") {
                b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else if line.starts_with("GET /eSCL/ScanJobs/one/NextDocument") {
                if documents.fetch_add(1, Ordering::AcqRel) == 0 { reply("200 OK", b"%PDF-A") } else { reply("410 Gone", b"") }
            } else if line.contains("ScannerStatus") {
                reply("200 OK", b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>")
            } else if line.starts_with("DELETE /eSCL/ScanJobs/one ") {
                // The user cancels while the scanner releases the finished job.
                during_release.store(true, Ordering::Release);
                reply("204 No Content", b"")
            } else {
                reply("404 Not Found", b"")
            }
        },
        Duration::from_secs(3),
    );
    let caps = Capabilities::parse(&caps()).unwrap();
    let scan = scanner.acquire(&caps, duplex(), || cancel.load(Ordering::Acquire), |_| {}).expect("the received page is kept");
    assert_eq!(scan.documents, [b"%PDF-A"]);
    assert!(scan.warning.as_deref().is_some_and(|w| w.contains("cancelled")), "the cancel was dropped: {:?}", scan.warning);
    // The scanner rests, as after any job that did not end cleanly.
    let refused = scanner.acquire(&caps, duplex(), || false, |_| {}).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Resting, "{refused}");
    server.join().unwrap();
}

#[test]
fn empty_feeder_creates_no_document() {
    let (scanner, server) =
        serve(vec![create(), Reply("GET", NEXT, 503, "", vec![]), status("ScannerAdfEmpty"), Reply("DELETE", JOB, 204, "", vec![])]);
    let error = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FeederEmpty, "{error}");
    server.join().unwrap();
}

#[test]
fn a_scanner_whose_job_failed_is_not_sent_another_at_once() {
    let (scanner, server) =
        serve(vec![create(), Reply("GET", NEXT, 503, "", vec![]), status("ScannerAdfEmpty"), Reply("DELETE", JOB, 204, "", vec![])]);
    let caps = Capabilities::parse(&caps()).unwrap();
    scanner.acquire(&caps, duplex(), || false, |_| {}).unwrap_err();
    // The server fails on any request it was not scripted to expect, so a second job would show there too.
    let refused = scanner.acquire(&caps, duplex(), || false, |_| {}).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Resting, "{refused}");
    server.join().unwrap();
}

#[test]
fn cancellation_stops_the_feeder_while_next_document_is_blocked() {
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let (scanner, server) = serve_with_cancel(
        vec![create(), Reply("GET", NEXT, 200, "hold for cancel", vec![]), Reply("DELETE", JOB, 204, "", vec![])],
        Some(stop.clone()),
    );
    let err = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || stop.load(Ordering::Acquire), |_| {}).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Cancelled, "{err}");
    server.join().unwrap();
}

/// The requests a fake scanner counts: job creations, releases and document requests.
#[derive(Default)]
struct Counted {
    posts: std::sync::atomic::AtomicUsize,
    deletes: std::sync::atomic::AtomicUsize,
    documents: std::sync::atomic::AtomicUsize,
}

/// A scanner that accepts a feeder job and counts what the scan sends it. Document requests are answered with a retry,
/// and every status read says the job is still processing, so a retry window opens if the scan asks for one. The
/// background status read asks as well, so each answer is the same however often it is asked.
fn counting_scanner(counted: std::sync::Arc<Counted>) -> (Scanner, std::thread::JoinHandle<()>) {
    answering_concurrently(
        move |line| {
            let reply = |status: &str, headers: &str, body: &str| {
                format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
            };
            if line.starts_with("POST") {
                counted.posts.fetch_add(1, Ordering::AcqRel);
                reply("201 Created", "Location: /eSCL/ScanJobs/one\r\n", "")
            } else if line.starts_with("DELETE") {
                counted.deletes.fetch_add(1, Ordering::AcqRel);
                reply("204 No Content", "", "")
            } else if line.contains("NextDocument") {
                counted.documents.fetch_add(1, Ordering::AcqRel);
                reply("503 Service Unavailable", "Retry-After: 0\r\n", "")
            } else if line.contains("ScannerStatus") {
                reply("200 OK", "", "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>")
            } else {
                reply("404 Not Found", "", "")
            }
        },
        Duration::from_secs(2),
    )
}

#[test]
fn a_cancel_monitor_that_cannot_start_releases_the_job_once_and_sends_no_document_request() {
    let counted = std::sync::Arc::new(Counted::default());
    let (scanner, server) = counting_scanner(counted.clone());
    fail_worker_start(Some(Worker::Monitor));
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    fail_worker_start(None);
    server.join().unwrap();
    let error = result.expect_err("the scan cannot watch its job");
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
    assert!(error.message().contains("could not start a thread to watch for cancellation"), "{error}");
    assert_eq!(counted.posts.load(Ordering::Acquire), 1, "the feeder job is created once");
    assert_eq!(counted.deletes.load(Ordering::Acquire), 1, "the job is released once");
    assert_eq!(counted.documents.load(Ordering::Acquire), 0, "no document is requested from a job the scan cannot watch");
}

#[test]
fn a_status_worker_that_cannot_start_stops_the_monitor_and_releases_the_job_once() {
    let counted = std::sync::Arc::new(Counted::default());
    let (scanner, server) = counting_scanner(counted.clone());
    fail_worker_start(Some(Worker::Status));
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    fail_worker_start(None);
    // The monitor started before the status worker failed, so the scan could only finish by stopping and joining it.
    server.join().unwrap();
    let error = result.expect_err("the scan cannot read the job's status");
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
    assert!(error.message().contains("could not start a thread to read the job's status"), "{error}");
    assert_eq!(counted.posts.load(Ordering::Acquire), 1, "the feeder job is created once");
    assert_eq!(counted.deletes.load(Ordering::Acquire), 1, "the job is released once");
    assert_eq!(counted.documents.load(Ordering::Acquire), 0, "no document is requested from a job the scan cannot read");
}

#[test]
fn a_create_watchdog_that_cannot_start_submits_no_job() {
    let counted = std::sync::Arc::new(Counted::default());
    let (scanner, server) = counting_scanner(counted.clone());
    fail_worker_start(Some(Worker::CreateWatchdog));
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    fail_worker_start(None);
    server.join().unwrap();
    let error = result.expect_err("the scan cannot watch the job's creation");
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
    assert!(error.message().contains("could not start a thread to watch for cancellation"), "{error}");
    assert_eq!(counted.posts.load(Ordering::Acquire), 0, "nothing is submitted before its watchdog starts");
    assert_eq!(counted.deletes.load(Ordering::Acquire), 0, "no job was held to release");
}

#[test]
fn a_retry_deadline_watchdog_that_cannot_start_sends_no_retry() {
    let counted = std::sync::Arc::new(Counted::default());
    let (scanner, server) = counting_scanner(counted.clone());
    fail_worker_start(Some(Worker::HeaderWatchdog));
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    fail_worker_start(None);
    server.join().unwrap();
    let error = result.expect_err("the scan cannot watch the retry deadline");
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
    assert!(error.message().contains("could not start a thread to watch the retry deadline"), "{error}");
    assert_eq!(counted.posts.load(Ordering::Acquire), 1, "the feeder job is created once");
    assert_eq!(counted.documents.load(Ordering::Acquire), 1, "the retry is not sent without the deadline watchdog");
    assert_eq!(counted.deletes.load(Ordering::Acquire), 1, "the job is released once");
}

#[test]
fn a_cancel_heard_when_the_monitor_cannot_start_still_releases_the_job_once() {
    let counted = std::sync::Arc::new(Counted::default());
    let (scanner, server) = counting_scanner(counted.clone());
    // The cancel arrives once the job is held and the scan is about to transfer, which the Scanning event marks:
    // before that the creation watchdog would hear it instead, and this test is about the transfer's way out.
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let heard = cancel.clone();
    fail_worker_start(Some(Worker::Monitor));
    let result = scanner.acquire_with_progress(
        &Capabilities::parse(&caps()).unwrap(),
        duplex(),
        || cancel.load(Ordering::Acquire),
        |event| {
            if matches!(event, ScanEvent::Scanning) {
                heard.store(true, Ordering::Release);
            }
        },
    );
    fail_worker_start(None);
    server.join().unwrap();
    let error = result.expect_err("the scan is cancelled");
    assert_eq!(error.kind(), ErrorKind::Cancelled, "{error}");
    assert_eq!(counted.posts.load(Ordering::Acquire), 1, "the feeder job is created once");
    assert_eq!(counted.deletes.load(Ordering::Acquire), 1, "the cancelled job is released once");
    assert_eq!(counted.documents.load(Ordering::Acquire), 0, "no document is requested after the cancel");
}

#[test]
fn polled_feeder_fault_interrupts_the_incomplete_document_and_keeps_the_first() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-page".to_vec()),
        Reply("GET", NEXT, 200, "hold for cancel during body", vec![]),
        status("ScannerAdfMispick"),
        Reply("DELETE", "/eSCL/ScanJobs/one", 200, "", vec![]),
    ]);
    let result = scanner.acquire_with_progress(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(result.documents, [b"%PDF-page"]);
    assert!(result.warning.unwrap().contains("ScannerAdfMispick"));
    server.join().unwrap();
}

#[test]
fn acquire_without_progress_also_stops_on_a_polled_feeder_fault() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-page".to_vec()),
        Reply("GET", NEXT, 200, "hold for cancel during body", vec![]),
        status("ScannerAdfMispick"),
        Reply("DELETE", "/eSCL/ScanJobs/one", 200, "", vec![]),
    ]);
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(result.documents, [b"%PDF-page"]);
    assert!(result.warning.unwrap().contains("ScannerAdfMispick"));
    server.join().unwrap();
}

#[test]
fn last_sheet_can_be_processing_after_the_tray_empties() {
    let active=b"<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>";
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 503, "", vec![]),
        Reply("GET", "/eSCL/ScannerStatus", 200, "", active.to_vec()),
        Reply("GET", NEXT, 200, "", b"%PDF-last".to_vec()),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        // A finished job is deleted, so the scanner does not keep it open.
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {}).unwrap();
    assert_eq!(result.documents, [b"%PDF-last"]);
    assert!(result.warning.is_none());
    server.join().unwrap();
}

#[test]
fn affected_brother_feeder_waits_before_asking_for_the_back() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-A".to_vec()),
        Reply("GET", NEXT, 200, "after feeder pause", b"%PDF-B".to_vec()),
        Reply("GET", NEXT, 410, "", vec![]),
        Reply(
            "GET",
            "/eSCL/ScannerStatus",
            200,
            "",
            b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec(),
        ),
        // A finished job is deleted, so the scanner does not keep it open.
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let caps = Capabilities::parse(&caps().replace("Office scanner", "Brother MFC-L2710DW series")).unwrap();
    let scan = scanner.acquire(&caps, duplex(), || false, |_| {}).unwrap();
    server.join().unwrap();
    assert_eq!(scan.documents, [b"%PDF-A", b"%PDF-B"]);
    assert!(scan.warning.is_none());
}

#[test]
fn scan_bounds_and_formats_belong_to_their_own_block() {
    let blocks = nested_glass(2, 1).replacen("<s:MaxHeight>4200</s:MaxHeight>", "", 1);
    assert_eq!(Capabilities::parse(&blocks).unwrap().profiles.len(), 1);
    let nested = nested_glass(1, 1).replace(
        "<p:DocumentFormat>application/pdf</p:DocumentFormat>",
        "<s:SettingProfile><p:DocumentFormat>application/pdf</p:DocumentFormat></s:SettingProfile>",
    );
    assert!(Capabilities::parse(&nested).is_err());
}

#[test]
fn cancelling_during_release_keeps_the_diagnostic_image_count() {
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let signal = cancel.clone();
    let (scanner, server) = answering_concurrently(
        move |line| {
            if line.starts_with("POST") {
                return b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
            }
            if line.starts_with("DELETE") {
                signal.store(true, Ordering::Release);
                return b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_vec();
            }
            if line.contains("NextDocument") {
                return b"HTTP/1.1 500 Failed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
            }
            let body = "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState><ImagesCompleted>2</ImagesCompleted></JobInfo></ScannerStatus>";
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
        },
        Duration::from_secs(3),
    );
    let error = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || cancel.load(Ordering::Acquire), |_| {}).unwrap_err();
    server.join().unwrap();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(error.message().contains("reported 2 scanned images"), "{error}");
}

/// Hold the first document request until its header deadline, or a retry until the watchdog stops it at the retry
/// window's edge, on a clock the server moves there.
/// The scripted server checks the DELETE and the following glass ticket in order.
pub(crate) fn held_feeder_then_glass(retry: bool) -> (Scanner, Capabilities, Settings, impl FnOnce()) {
    let mut replies = vec![status("ScannerAdfLoaded"), create()];
    if retry {
        replies.extend([
            Reply("GET", NEXT, 503, "Retry-After: 0\r\n", vec![]),
            Reply(
                "GET",
                "/eSCL/ScannerStatus",
                200,
                "",
                b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>".to_vec(),
            ),
        ]);
    }
    replies.extend([
        Reply("GET",NEXT,200,"hold headers",vec![]),
        Reply("GET","/eSCL/ScannerStatus",200,"",b"<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState><ImagesCompleted>0</ImagesCompleted></JobInfo></ScannerStatus>".to_vec()),
        Reply("DELETE",JOB,204,"",vec![]),
        Reply("POST","/eSCL/ScanJobs",201,"Location: /eSCL/ScanJobs/one\r\nX-Test-Glass: 1\r\n",vec![]),
        Reply("GET",NEXT,200,"",b"%PDF-glass".to_vec()),
        Reply("GET",NEXT,404,"",vec![]),
        Reply("GET","/eSCL/ScannerStatus",200,"",b"<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>".to_vec()),
        Reply("DELETE",JOB,204,"",vec![]),
    ]);
    let clock = ManualClock::new();
    let wait = if retry { Wait::Edge } else { Wait::Reply(ureq::Timeout::RecvResponse) };
    let (scanner, server) = serve_timed(replies, None, Some((clock.clone(), wait)));
    let scanner = scanner.with_clock(&clock);
    (scanner, Capabilities::parse(&shared_caps()).unwrap(), Settings { source: Source::AutoDuplex, ..duplex() }, move || {
        server.join().unwrap();
    })
}

#[test]
fn inspection_failure_survives_cancellation_cleanup() {
    static CANCEL: AtomicBool = AtomicBool::new(false);
    static DELETED: AtomicBool = AtomicBool::new(false);
    let pages = std::sync::atomic::AtomicUsize::new(0);
    let (scanner, server) = answering_concurrently(
        move |line| {
            if line.starts_with("POST") {
                return b"HTTP/1.1 201 Created\r\nLocation: /eSCL/ScanJobs/one\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
            }
            if line.starts_with("DELETE") {
                DELETED.store(true, Ordering::Release);
                return b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_vec();
            }
            if line.contains("NextDocument") {
                let n = pages.fetch_add(1, Ordering::AcqRel);
                return format!("HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-{n}").into_bytes();
            }
            b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n<ScannerStatus/>".to_vec()
        },
        Duration::from_secs(2),
    );
    let scanner = scanner.with_pdf_inspector(|pdf| {
        if pdf == b"%PDF-0" {
            return Ok((pdf, 1));
        }
        CANCEL.store(true, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !DELETED.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(DELETED.load(Ordering::Acquire));
        Err("Inspection failed.".into())
    });
    let scan = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || CANCEL.load(Ordering::Acquire), |_| {}).unwrap();
    server.join().unwrap();
    assert_eq!(scan.documents, [b"%PDF-0"]);
    let warning = scan.warning.unwrap();
    assert!(warning.contains("Inspection failed.") && warning.contains("cancelled"), "{warning}");
}

#[test]
fn nested_dpi_entries_do_not_supply_a_missing_axis() {
    let xml = caps().replace("<s:YResolution>300</s:YResolution>", "<s:DiscreteResolution><s:YResolution>300</s:YResolution></s:DiscreteResolution>");
    assert!(!Capabilities::parse(&xml).is_ok_and(|c| c.supports(duplex())));
}

#[test]
fn explicit_identity_still_reserves_the_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap();
    let named = endpoint.clone().with_device_id("dual-lease-test");
    let _busy = guard::lease(&endpoint.device_key()).unwrap();
    let result = named.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || true, |_| {});
    assert!(result.is_err_and(|e| e.kind() == ErrorKind::Busy));
    assert!(guard::lease(&named.device_key()).is_ok());
}

#[test]
fn refused_post_has_no_cooldown_on_either_identity() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap();
    let named = endpoint.clone().with_device_id("not-submitted-test");
    drop(listener);
    let result = named.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    assert!(result.is_err_and(|e| e.kind() == ErrorKind::Offline));
    for key in [named.device_key(), endpoint.device_key()] {
        guard::lease(&key).unwrap().unused();
    }
}

#[test]
fn cancellation_on_the_last_framed_bytes_retains_the_document() {
    let (scanner, server) = serve(vec![create(), Reply("GET", NEXT, 200, "", b"%PDF-front".to_vec()), Reply("DELETE", JOB, 204, "", vec![])]);
    let stop = AtomicBool::new(false);
    let result = scanner
        .acquire_with_progress(
            &Capabilities::parse(&caps()).unwrap(),
            duplex(),
            || stop.load(Ordering::Acquire),
            |event| {
                if matches!(event, ScanEvent::Receiving { length: Some(n), bytes, .. } if n == bytes) {
                    stop.store(true, Ordering::Release);
                }
            },
        )
        .unwrap();
    assert_eq!(result.documents, [b"%PDF-front"]);
    assert!(result.warning.is_some());
    server.join().unwrap();
}

#[test]
fn uncertain_submission_protects_both_escl_keys() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "", b"%PDF-page".to_vec()),
        Reply("DELETE", JOB, 202, "", vec![]),
        Reply("DELETE", JOB, 202, "", vec![]),
    ]);
    let stop = AtomicBool::new(false);
    let result = scanner
        .acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || stop.load(Ordering::Relaxed), |_| stop.store(true, Ordering::Relaxed))
        .unwrap();
    let check = result.check_before_retry().unwrap();
    for key in [scanner.device_key(), scanner.endpoint_key()] {
        let e = guard::lease(&key).err().unwrap();
        assert_eq!(e.kind(), ErrorKind::Resting);
        assert_eq!(e.check_before_retry(), Some(check));
    }
    server.join().unwrap();
}

#[test]
fn non_chunked_transfer_encoding_without_length_still_requires_a_complete_pdf() {
    let (scanner, server) = serve(vec![
        create(),
        Reply("GET", NEXT, 200, "Transfer-Encoding: identity\r\n", b"%PDF-cut".to_vec()),
        Reply("DELETE", JOB, 204, "", vec![]),
    ]);
    let result = scanner.acquire(&Capabilities::parse(&caps()).unwrap(), duplex(), || false, |_| {});
    assert!(result.is_err_and(|error| error.message().contains("complete PDF")));
    server.join().unwrap();
}

#[test]
fn cancellation_does_not_turn_socket_eof_into_a_completed_pdf() {
    let stop = std::cell::Cell::new(false);
    struct AtEof<'a> {
        data: &'a [u8],
        stop: &'a std::cell::Cell<bool>,
    }
    impl Read for AtEof<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let n = self.data.read(buffer)?;
            if n == 0 {
                self.stop.set(true);
            }
            Ok(n)
        }
    }
    let data = b"%PDF-page\n%%EOF";
    for close in [true, false] {
        stop.set(false);
        let result = crate::client::read_pdf(AtEof { data, stop: &stop }, 1024, None, close, 1, || stop.get(), |_| {});
        assert!(stop.get());
        if close {
            assert!(result.is_err_and(|error| error.kind() == ErrorKind::Cancelled));
        } else {
            assert_eq!(result.unwrap(), data);
        }
    }
}
