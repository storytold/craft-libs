use super::*;
use std::net::Ipv4Addr;

fn wire_name(n: &str) -> Vec<u8> {
    let q = dns::question(n, PTR).unwrap();
    q[12..q.len() - 4].to_vec()
}
fn answer(owner: &str, ty: u16, value: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    bytes.extend(wire_name(owner));
    bytes.extend(ty.to_be_bytes());
    bytes.extend(1u16.to_be_bytes());
    bytes.extend(120u32.to_be_bytes());
    bytes.extend((value.len() as u16).to_be_bytes());
    bytes.extend(value);
    bytes
}
/// What an exchange reports when every question went out on `link`.
fn sent_on(link: u32, questions: &[Vec<u8>]) -> transport::Sent {
    (0..questions.len()).map(|place| ((link, place), true)).collect()
}
fn feed(c: &mut Catalog, packet: Vec<u8>) {
    for r in dns::records(&packet).unwrap() {
        c.update(1, r, Instant::now());
    }
}
fn add_service(c: &mut Catalog, kind: &str, name: &str, host: &str, port: u16, fields: &[&str]) {
    let full = format!("{name}.{kind}");
    feed(c, answer(kind, PTR, &wire_name(&full)));
    let mut srv = vec![0; 4];
    srv.extend(port.to_be_bytes());
    srv.extend(wire_name(host));
    feed(c, answer(&full, SRV, &srv));
    let mut txt = if fields.is_empty() { vec![0] } else { Vec::new() };
    for field in fields {
        txt.push(field.len() as u8);
        txt.extend(field.as_bytes());
    }
    feed(c, answer(&full, TXT, &txt));
}

#[test]
fn one_selectable_multifunction_device_and_a_disabled_print_queue() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office MFP", "office.local", 631, &["UUID=example-one", "ty=Office MFP series"]);
    add_service(&mut c, SERVICES[1], "Office MFP", "office.local", 443, &["UUID=example-one"]);
    add_service(&mut c, SERVICES[0], "Office MFP", "office.local", 8088, &["UUID=example-one", "rs=scan/service"]);
    feed(&mut c, answer("office.local", A, &Ipv4Addr::new(192, 168, 12, 8).octets()));
    let list = with_printers(c.devices(), &["Office MFP series".into(), "PDF writer".into()]);
    assert_eq!(list.len(), 2);
    assert!(list[0].printer && list[0].can_scan());
    assert_eq!(list[0].addresses[0], "http://192.168.12.8:8088/scan/service#mdns-link=1");
    assert!(list[0].addresses.iter().any(|address| address.starts_with("https://office.local/")));
    assert_eq!(list[1].name, "PDF writer");
    assert!(!list[1].can_scan());
}

#[test]
fn standalone_queues_keep_distinct_keys_when_their_matching_names_coincide() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Reception", "front.local", 80, &["ty=Office"]);
    add_service(&mut c, SERVICES[0], "Back room", "back.local", 80, &["ty=Office"]);
    let mut queues = ["Office".to_owned(), "Office series".to_owned(), "Office".to_owned()];
    for _ in 0..2 {
        for devices in [c.devices(), Vec::new()] {
            let rows = with_printers(devices, &queues);
            let standalone: Vec<_> = rows.iter().filter(|row| !row.can_scan()).collect();
            assert_eq!(standalone.len(), 2);
            assert_eq!(standalone[0].name, "Office");
            assert_eq!(standalone[1].name, "Office series");
            assert_ne!(standalone[0].id, standalone[1].id);
        }
        queues.swap(0, 1);
    }
}

#[test]
fn queue_description_matches_a_unique_scanner_without_becoming_a_queue_key() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk scanner", "desk.local", 80, &[]);
    let rows = add_queues(c.devices(), [("renamed queue", "Desk scanner"), ("Office", "Same label"), ("Office series", "Same label")]);
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().any(|d| d.name == "Desk scanner" && d.printer && d.can_scan()));
    for key in ["queue:Office", "queue:Office series"] {
        assert!(rows.iter().any(|d| d.id == key && d.model == "Same label"));
    }
}

fn answered_custom_path(c: &mut Catalog, name: &str, port: u16) {
    let full = format!("{name}.{}", SERVICES[0]);
    feed(c, answer(SERVICES[0], PTR, &wire_name(&full)));
    let mut srv = vec![0; 4];
    srv.extend(port.to_be_bytes());
    srv.extend(wire_name("desk.local"));
    feed(c, answer(&full, SRV, &srv));
    c.txt_queried(&[(1, full.to_ascii_lowercase())]);
    feed(c, answer(&full, TXT, b"\x09rs=custom"));
    assert_eq!(c.devices()[0].addresses, [format!("http://desk.local:{port}/custom#mdns-link=1")]);
}

#[test]
fn a_failed_browse_expires_only_due_records_and_a_settled_browse_does_not_guess_after_txt_expiry() {
    let mut c = Catalog::default();
    answered_custom_path(&mut c, "Desk", 8080);
    let now = Instant::now();
    let owner = format!("Desk.{}", SERVICES[0]);
    c.update(1, Record { name: owner, data: Data::Text(BTreeMap::from([("rs".into(), "custom".into())])), ttl: 0, cache_flush: false }, now);
    c.finish_browse(now + Duration::from_millis(250), false);
    assert!(c.devices()[0].can_scan());
    c.finish_browse(now + Duration::from_secs(2), false);
    assert!(!c.devices()[0].can_scan());
    c.finish_browse(now + Duration::from_secs(2), true);
    assert!(!c.devices()[0].can_scan());
}

#[test]
fn two_scanners_of_the_same_model_keep_distinct_endpoints() {
    let mut c = Catalog::default();
    for (name, host, id) in [("Reception", "front.local", "UUID=first"), ("Back room", "back.local", "UUID=second")] {
        add_service(&mut c, SERVICES[0], name, host, 80, &[id, "ty=Office MFP"]);
    }
    let d = c.devices();
    assert_eq!(d.len(), 2);
    assert_ne!(d[0].id, d[1].id);
    assert_ne!(d[0].addresses, d[1].addresses);
}

#[test]
fn an_address_two_interfaces_route_is_not_offered_through_the_one_that_heard_it() {
    // Only link 2 hears the scanner, but links 1 and 2 both route 192.168.1.0/24, and the system may pick link 1.
    let scanner = |routes: &[&str]| {
        let mut c = Catalog { routes: routes.iter().map(|r| Subnet::parse(r).unwrap()).collect(), ..Catalog::default() };
        let full = format!("Office.{}", SERVICES[0]);
        let mut srv = vec![0, 0, 0, 0, 0, 80];
        srv.extend(wire_name("office.local"));
        for packet in [answer(SERVICES[0], PTR, &wire_name(&full)), answer(&full, TXT, b"\x07rs=eSCL"), answer(&full, SRV, &srv)] {
            for r in dns::records(&packet).unwrap() {
                c.update(2, r, Instant::now());
            }
        }
        c.update(
            2,
            Record { name: "office.local".into(), data: Data::Address(IpAddr::from([192, 168, 1, 21])), ttl: 120, cache_flush: false },
            Instant::now(),
        );
        c.devices()
    };
    let shared = scanner(&["1 192.168.1.10/24", "2 192.168.1.11/24"]);
    assert!(shared.iter().all(|d| d.addresses.is_empty()), "an address the system may route through another interface: {shared:?}");
    // Only the link that heard it routes the subnet: the address is offered.
    let own = scanner(&["1 10.0.0.5/8", "2 192.168.1.11/24"]);
    assert!(own.iter().any(|d| d.addresses.iter().any(|a| a == "http://192.168.1.21/eSCL#mdns-link=2")), "{own:?}");
    // No link routes it: it would go through a gateway, so it is not offered either.
    let none = scanner(&["1 10.0.0.5/8"]);
    assert!(none.iter().all(|d| d.addresses.is_empty()), "{none:?}");
    // Without a subnet snapshot the candidate still carries its link for the mandatory connection check.
    assert!(scanner(&[]).iter().any(|d| d.addresses.iter().any(|a| a == "http://192.168.1.21/eSCL#mdns-link=2")));
}

#[test]
fn overlapping_links_offer_only_unambiguous_addresses() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Office", "office.local", 80, &[]);
    let ip = IpAddr::from([192, 168, 1, 20]);
    for link in [1, 2] {
        c.update(link, Record { name: "office.local".into(), data: Data::Address(ip), ttl: 120, cache_flush: false }, Instant::now());
    }
    assert!(!c.devices()[0].can_scan());
    let unique = IpAddr::from([192, 168, 1, 21]);
    c.update(1, Record { name: "office.local".into(), data: Data::Address(unique), ttl: 120, cache_flush: false }, Instant::now());
    assert_eq!(c.devices()[0].addresses, ["http://192.168.1.21/eSCL#mdns-link=1"]);
}

#[test]
fn truncated_txt_does_not_replace_an_advertised_scan_path() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Office", "office.local", 80, &["rs=custom"]);
    feed(&mut c, answer(&format!("Office.{}", SERVICES[0]), TXT, &[4, b'r', b's', b'=', b'x', 6, b'y']));
    assert_eq!(c.devices()[0].addresses, ["http://office.local/custom#mdns-link=1"]);
}

#[test]
fn a_txt_key_without_a_value_is_present_and_hides_a_later_occurrence() {
    // `rs` with no value comes first, so the later `RS=custom` is ignored and the usual path is used.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Office", "office.local", 80, &["rs", "RS=custom"]);
    assert_eq!(c.devices()[0].addresses, ["http://office.local/eSCL#mdns-link=1"]);
    // A lone value still names the path.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Office", "office.local", 80, &["rs=custom"]);
    assert_eq!(c.devices()[0].addresses, ["http://office.local/custom#mdns-link=1"]);
}

#[test]
fn a_first_txt_value_that_is_not_text_still_hides_a_later_occurrence_of_its_key() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Office", "office.local", 80, &[]);
    // `rs=` with a byte that is not UTF-8, then `RS=custom`: the first occurrence counts, so the usual path is used.
    let mut txt = vec![4, b'r', b's', b'=', 0xff];
    txt.push(9);
    txt.extend(b"RS=custom");
    feed(&mut c, answer(&format!("Office.{}", SERVICES[0]), TXT, &txt));
    assert_eq!(c.devices()[0].addresses, ["http://office.local/eSCL#mdns-link=1"]);
}

#[test]
fn records_that_fill_one_links_room_leave_room_for_a_scanner_on_another_link() {
    let mut c = Catalog::default();
    let hear = |c: &mut Catalog, link: u32, packet: Vec<u8>| {
        for record in dns::records(&packet).unwrap() {
            c.update(link, record, Instant::now());
        }
    };
    // More services and hosts than one link is remembered for, all heard on link 1.
    for n in 0..=MOST_HOSTS.0 {
        hear(&mut c, 1, answer(SERVICES[0], PTR, &wire_name(&format!("Flood {n}.{}", SERVICES[0]))));
        hear(&mut c, 1, answer(&format!("flood-{n}.local"), A, &[192, 168, 1, 9]));
    }
    assert!(c.services.len() <= MOST_SERVICES.0 && c.hosts.len() <= MOST_HOSTS.0, "one link was remembered past its room");
    let desk = format!("Desk.{}", SERVICES[0]);
    hear(&mut c, 2, answer(SERVICES[0], PTR, &wire_name(&desk)));
    hear(&mut c, 2, answer("desk.local", A, &[192, 168, 2, 9]));
    assert!(c.services.contains_key(&(2, desk.to_ascii_lowercase())), "another link's records kept the scanner's service out");
    assert!(c.hosts.contains_key(&(2, "desk.local".to_owned())), "another link's records kept the scanner's host out");
}

#[test]
fn identical_uuids_cannot_join_routes_from_other_hosts_or_links() {
    let mut c = Catalog::default();
    for (link, name, host, last) in [(1, "East", "desk.local", 1), (2, "West", "desk.local", 2), (1, "South", "other.local", 3)] {
        let full = format!("{name}.{}", SERVICES[0]);
        let mut srv = vec![0, 0, 0, 0, 0, 80];
        srv.extend(wire_name(host));
        for message in [
            answer(SERVICES[0], PTR, &wire_name(&full)),
            answer(&full, SRV, &srv),
            answer(&full, TXT, b"\x09UUID=same"),
            answer(host, A, &[192, 168, 1, last]),
        ] {
            for record in dns::records(&message).unwrap() {
                c.update(link, record, Instant::now());
            }
        }
    }
    let rows = c.devices();
    assert_eq!(rows.len(), 3);
    for (name, last, link) in [("East", 1, 1), ("West", 2, 2), ("South", 3, 1)] {
        let row = rows.iter().find(|row| row.name == name).unwrap();
        assert_eq!(row.services.len(), 1);
        assert!(row.addresses.contains(&format!("http://192.168.1.{last}/eSCL#mdns-link={link}")));
    }
}

#[test]
fn installed_endpoint_does_not_inherit_advertised_aliases() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &["UUID=same"]);
    feed(&mut c, answer("desk.local", A, &[192, 168, 1, 9]));
    let rows = with_installed(c.devices(), &[], &[("escl:http://desk.local".into(), "Desk".into())]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].addresses, ["http://desk.local/eSCL#mdns-link=1&mdns-ip=192.168.1.9"]);
    assert_eq!(rows[0].services, [vec!["http://desk.local/eSCL#mdns-link=1&mdns-ip=192.168.1.9"]]);
}

#[test]
fn registered_scanners_merge_only_with_device_identity() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Office MFP series", "office.local", 80, &["UUID=12345678-aaaa-bbbb-cccc-111111111111"]);
    let queues = ["Office MFP".into(), "PDF writer".into()];
    let installed = [("WSD#urn:uuid:12345678-AAAA-BBBB-CCCC-111111111111".into(), "Office MFP".into()), ("usb1".into(), "Desk scanner".into())];
    let result = with_installed(c.devices(), &queues, &installed);
    assert_eq!(result.len(), 5);
    let wifi = result.iter().find(|d| d.windows_id.as_deref() == Some(installed[0].0.as_str())).unwrap();
    assert!(wifi.can_scan() && wifi.addresses.is_empty() && wifi.services.is_empty());
    assert!(result.iter().any(|d| d.windows_id.is_none() && d.addresses == ["http://office.local/eSCL#mdns-link=1"]));
    assert!(result.iter().any(|d| d.printer && d.name == "Office MFP" && !d.can_scan()));
    assert!(result.iter().any(|d| d.windows_id.as_deref() == Some("usb1") && d.can_scan() && !d.printer));
    assert!(result.iter().any(|d| d.name == "PDF writer" && !d.can_scan()));
    let single = with_installed(c.devices(), &[], &[("usb".into(), "Office MFP".into())]);
    assert_eq!(single.len(), 2);
    assert!(single.iter().all(|d| d.installed_id().is_none() || d.addresses.is_empty()));
    let same_name = [("id1".into(), "Office MFP".into()), ("id2".into(), "Office MFP".into())];
    let ambiguous = with_installed(c.devices(), &[], &same_name);
    assert_eq!(ambiguous.iter().filter(|d| d.windows_id.is_some()).count(), 2);
    assert!(ambiguous.iter().all(|d| d.windows_id.is_none() || d.addresses.is_empty()));
}

#[test]
fn two_installed_ids_with_one_uuid_never_claim_the_advertised_row() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Office MFP", "office.local", 80, &["UUID=12345678-aaaa-bbbb-cccc-111111111111"]);
    let installed = [
        ("WSD#urn:uuid:12345678-AAAA-BBBB-CCCC-111111111111".to_owned(), "Office MFP (network)".to_owned()),
        ("ROOT\\uuid:12345678-aaaa-bbbb-cccc-111111111111\\0001".to_owned(), "Office MFP (driver)".to_owned()),
    ];
    let rows = with_installed(c.devices(), &[], &installed);
    let advertised = rows.iter().find(|d| !d.addresses.is_empty()).expect("the advertised row stays");
    assert!(advertised.id.ends_with(":12345678-aaaa-bbbb-cccc-111111111111"));
    assert_eq!(advertised.windows_id, None, "neither driver may take over the advertised row");
    for (id, _) in &installed {
        let row = rows.iter().find(|d| d.windows_id.as_ref() == Some(id)).expect("each driver keeps a row");
        assert!(row.addresses.is_empty() && row.can_scan());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sane_root_service_matches_only_the_default_endpoint_on_that_device() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Default", "desk.local", 80, &["rs=eSCL"]);
    add_service(&mut c, SERVICES[0], "Custom", "desk.local", 80, &["rs=custom"]);
    for (suffix, expected) in [("", "Default"), ("/", "Default"), ("/custom/", "Custom")] {
        let id = format!("escl:http://desk.local{suffix}");
        let rows = with_sane(c.devices(), &[], &[(id.clone(), "Same model".into())]);
        let matched = rows.iter().find(|row| row.sane_id.as_ref() == Some(&id)).unwrap();
        assert_eq!(matched.name, expected);
    }
    add_service(&mut c, SERVICES[0], "Second", "desk.local", 80, &["rs=eSCL"]);
    let rows = with_sane(c.devices(), &[], &[("escl:http://desk.local/".into(), "Default".into())]);
    assert!(rows.iter().all(|row| row.sane_id.is_none() || row.addresses.is_empty()));
}

#[test]
fn fourth_browse_round_requests_the_missing_address() {
    let ty = SERVICES[0];
    let full = format!("Office.{ty}");
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name("unit.local"));
    let messages = [
        answer(ty, PTR, &wire_name(&full)),
        answer(&full, TXT, b"\x07rs=eSCL"),
        answer(&full, SRV, &srv),
        answer("unit.local", A, &[192, 168, 1, 3]),
    ];
    let mut round = 0;
    let mut rows = Vec::new();
    browse_with(
        Vec::new(),
        &|| false,
        |devices| rows = devices,
        |questions, _, routes, receive| {
            routes(Vec::new(), BTreeSet::from([1]));
            if round == 3 {
                assert!(questions.contains(&dns::question("unit.local", A).unwrap()));
            }
            receive(1, &messages[round]);
            round += 1;
            Ok(sent_on(1, questions))
        },
    )
    .unwrap();
    assert_eq!(round, 4);
    assert!(rows[0].addresses.iter().any(|s| s == "http://192.168.1.3/eSCL#mdns-link=1"));
}

#[test]
fn a_scanner_whose_txt_was_never_asked_is_not_offered_with_a_guessed_path() {
    let ty = SERVICES[0];
    let found = |name: &str, host: &str, ip: [u8; 4]| {
        let full = format!("{name}.{ty}");
        let mut srv = vec![0, 0, 0, 0, 0, 80];
        srv.extend(wire_name(host));
        [answer(ty, PTR, &wire_name(&full)), answer(&full, SRV, &srv), answer(host, A, &ip)]
    };
    // Office answers at once but never with its TXT, which is asked in the rounds after; New first answers in the
    // last round, so its TXT is never asked.
    let mut round = 0;
    let mut rows = Vec::new();
    browse_with(
        Vec::new(),
        &|| false,
        |devices| rows = devices,
        |questions, _, routes, receive| {
            routes(Vec::new(), BTreeSet::from([1]));
            let messages = match round {
                0 => found("Office", "office.local", [192, 168, 1, 3]).to_vec(),
                3 => found("New", "new.local", [192, 168, 1, 4]).to_vec(),
                _ => Vec::new(),
            };
            for message in &messages {
                receive(1, message);
            }
            round += 1;
            Ok(sent_on(1, questions))
        },
    )
    .unwrap();
    assert_eq!(round, 4);
    let office = rows.iter().find(|d| d.name == "Office").expect("Office is listed");
    assert!(
        office.addresses.iter().any(|a| a == "http://192.168.1.3/eSCL#mdns-link=1"),
        "an unanswered TXT question gives the usual path: {:?}",
        office.addresses
    );
    // The late scanner is listed, waiting for its TXT: listed, but with no path.
    let late = rows.iter().find(|d| d.name == "New").expect("the scanner that answered last is listed");
    assert!(late.addresses.is_empty(), "a scanner never asked for its TXT got a guessed path: {late:?}");
}

#[test]
fn a_txt_question_counts_as_unanswered_only_on_the_link_it_was_sent_on() {
    let ty = SERVICES[0];
    let full = format!("Office.{ty}");
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name("office.local"));
    // The scanner answers on link 2 without its TXT. Every later question goes out on `sending` only.
    let browse = |sending: u32| {
        let mut rows = Vec::new();
        let mut round = 0;
        browse_with(
            Vec::new(),
            &|| false,
            |devices| rows = devices,
            |questions, _, routes, receive| {
                routes(Vec::new(), BTreeSet::from([2, sending]));
                if round == 0 {
                    for message in [answer(ty, PTR, &wire_name(&full)), answer(&full, SRV, &srv), answer("office.local", A, &[192, 168, 1, 3])] {
                        receive(2, &message);
                    }
                }
                round += 1;
                Ok(sent_on(if round == 1 { 2 } else { sending }, questions))
            },
        )
        .unwrap();
        rows
    };
    let unasked = browse(1);
    assert!(
        unasked.iter().filter(|d| d.name == "Office").all(|d| d.addresses.is_empty()),
        "a TXT question sent on another link let the scanner be offered with a guessed path: {unasked:?}"
    );
    let asked = browse(2);
    assert!(asked.iter().any(|d| d.addresses.iter().any(|a| a == "http://192.168.1.3/eSCL#mdns-link=2")), "{asked:?}");
}

#[test]
fn a_txt_question_that_had_only_part_of_its_window_does_not_settle_the_path() {
    let ty = SERVICES[0];
    let full = format!("Office.{ty}");
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name("office.local"));
    // The scanner answers without its TXT. Every later question goes out on its link, but only in the repeat send,
    // with part of the window (`whole_window` false), or in the first, with all of it.
    let browse = |whole_window: bool| {
        let mut rows = Vec::new();
        let mut round = 0;
        browse_with(
            Vec::new(),
            &|| false,
            |devices| rows = devices,
            |questions, _, routes, receive| {
                routes(Vec::new(), BTreeSet::from([2]));
                if round == 0 {
                    for message in [answer(ty, PTR, &wire_name(&full)), answer(&full, SRV, &srv), answer("office.local", A, &[192, 168, 1, 3])] {
                        receive(2, &message);
                    }
                }
                round += 1;
                Ok(sent_on(2, questions).into_keys().map(|question| (question, round == 1 || whole_window)).collect())
            },
        )
        .unwrap();
        rows
    };
    let short = browse(false);
    assert!(
        short.iter().filter(|d| d.name == "Office").all(|d| d.addresses.is_empty()),
        "a TXT question with part of its window let the scanner be offered with a guessed path: {short:?}"
    );
    let whole = browse(true);
    assert!(whole.iter().any(|d| d.addresses.iter().any(|a| a == "http://192.168.1.3/eSCL#mdns-link=2")), "{whole:?}");
}

#[test]
fn a_link_that_comes_up_between_rounds_is_known_when_its_replies_arrive() {
    let ty = SERVICES[0];
    let full = format!("Office.{ty}");
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name("office.local"));
    let wifi = Subnet { link: 1, address: Ipv4Addr::new(10, 0, 0, 5), prefix: 24 };
    let ethernet = Subnet { link: 2, address: Ipv4Addr::new(192, 168, 1, 20), prefix: 24 };
    let mut den_srv = vec![0, 0, 0, 0, 0, 80];
    den_srv.extend(wire_name("den.local"));
    let den = format!("Den.{ty}");
    let rows = std::cell::RefCell::new(Vec::<Device>::new());
    let mut round = 0;
    let mut heard_in_time = None;
    // The first exchange runs with the Wi-Fi link only, and hears a Wi-Fi scanner whose address is still to come, so a
    // second exchange asks for it. Ethernet is up by then: that exchange's own subnets include it, and it hears the
    // Ethernet scanner, which must be offered while that exchange still runs.
    browse_with(
        vec![wifi],
        &|| false,
        |devices| *rows.borrow_mut() = devices,
        |questions, _, routes, receive| {
            round += 1;
            if round == 1 {
                routes(vec![wifi], BTreeSet::from([1]));
                for message in [answer(ty, PTR, &wire_name(&den)), answer(&den, TXT, b"\x07rs=eSCL"), answer(&den, SRV, &den_srv)] {
                    receive(1, &message);
                }
            } else if round == 2 {
                routes(vec![wifi, ethernet], BTreeSet::from([1, 2]));
                for message in [answer(ty, PTR, &wire_name(&full)), answer(&full, TXT, b"\x07rs=eSCL"), answer(&full, SRV, &srv)] {
                    receive(2, &message);
                }
                receive(2, &answer("office.local", A, &[192, 168, 1, 3]));
                let office = rows.borrow().iter().find(|d| d.name == "Office").cloned();
                heard_in_time = Some(office.is_some_and(|d| d.addresses.iter().any(|a| a == "http://192.168.1.3/eSCL#mdns-link=2")));
            }
            Ok(sent_on(if round == 1 { 1 } else { 2 }, questions))
        },
    )
    .unwrap();
    assert_eq!(heard_in_time, Some(true), "the later exchange judged the new link's scanner by the old subnets: {:?}", rows.borrow());
}

#[test]
fn a_route_change_is_published_before_an_exchange_that_sent_nothing_is_retried() {
    let ty = SERVICES[0];
    let found = |name: &str, host: &str| {
        let full = format!("{name}.{ty}");
        let mut srv = vec![0, 0, 0, 0, 0, 80];
        srv.extend(wire_name(host));
        [answer(ty, PTR, &wire_name(&full)), answer(&full, TXT, b"\x07rs=eSCL"), answer(&full, SRV, &srv)]
    };
    let wifi = Subnet { link: 1, address: Ipv4Addr::new(192, 168, 1, 5), prefix: 24 };
    // A second link on the same subnet: an address heard on the first is then no longer that link's alone.
    let ethernet = Subnet { link: 2, address: Ipv4Addr::new(192, 168, 1, 20), prefix: 24 };
    let offered = std::cell::Cell::new(false);
    let mut round = 0;
    let mut offered_at_retry = None;
    // The outcome of the browse is not what is checked here.
    let _ = browse_with(
        vec![wifi],
        &|| false,
        |rows| offered.set(rows.iter().any(|d| d.addresses.iter().any(|a| a.contains("192.168.1.3")))),
        |questions, _, routes, receive| {
            round += 1;
            if round == 1 {
                // Office is found whole; Den's address is still to come, so another exchange follows.
                routes(vec![wifi], BTreeSet::from([1]));
                for message in found("Office", "office.local").iter().chain(&found("Den", "den.local")) {
                    receive(1, message);
                }
                receive(1, &answer("office.local", A, &[192, 168, 1, 3]));
                assert!(offered.get(), "the address was not offered on its one link");
                return Ok(sent_on(1, questions));
            }
            if round == 2 {
                // The overlapping link is up by now, no reply arrives, and nothing could be sent.
                routes(vec![wifi, ethernet], BTreeSet::from([1, 2]));
                return Ok(transport::Sent::new());
            }
            offered_at_retry.get_or_insert(offered.get());
            routes(vec![wifi, ethernet], BTreeSet::from([1, 2]));
            Ok(sent_on(1, questions))
        },
    );
    assert_eq!(offered_at_retry, Some(false), "the address two links now share was still offered when the exchange was retried");
}

#[test]
fn a_link_that_joins_after_the_first_exchange_is_asked_for_its_services() {
    let ty = SERVICES[0];
    let wifi = Subnet { link: 1, address: Ipv4Addr::new(10, 0, 0, 5), prefix: 24 };
    let ethernet = Subnet { link: 2, address: Ipv4Addr::new(192, 168, 1, 20), prefix: 24 };
    let den = format!("Den.{ty}");
    let mut den_srv = vec![0, 0, 0, 0, 0, 80];
    den_srv.extend(wire_name("den.local"));
    let (services, address) = (dns::question(ty, PTR).unwrap(), dns::question("den.local", A).unwrap());
    let mut rounds = Vec::new();
    // The first exchange finds a Wi-Fi scanner whose address is still to come. Ethernet is up by the second.
    browse_with(
        vec![wifi],
        &|| false,
        |_| {},
        |questions, _, routes, receive| {
            rounds.push((questions.contains(&services), questions.contains(&address)));
            if rounds.len() == 1 {
                routes(vec![wifi], BTreeSet::from([1]));
                for message in [answer(ty, PTR, &wire_name(&den)), answer(&den, TXT, b"\x07rs=eSCL"), answer(&den, SRV, &den_srv)] {
                    receive(1, &message);
                }
            } else {
                routes(vec![wifi, ethernet], BTreeSet::from([1, 2]));
            }
            let mut sent = sent_on(1, questions);
            if rounds.len() >= 2 {
                sent.extend(sent_on(2, questions));
            }
            Ok(sent)
        },
    )
    .unwrap();
    // The second exchange only learns of Ethernet: the third asks it which services it has, and still asks for Den's
    // address.
    assert!(rounds.len() >= 3, "{rounds:?}");
    assert_eq!(rounds[2], (true, true), "the late link was not asked for its services, or a pending question was dropped: {rounds:?}");
    assert!(rounds[3..].iter().all(|(asked, _)| !asked), "the late link was asked again: {rounds:?}");
}

#[test]
fn failed_followups_keep_priority_on_the_link_that_needs_them() {
    let ty = SERVICES[0];
    let wanted = dns::question("a31.local", A).unwrap();
    for wrong_link in [false, true] {
        let mut rounds = Vec::new();
        browse_with(
            Vec::new(),
            &|| false,
            |_| {},
            |questions, _, routes, receive| {
                routes(Vec::new(), BTreeSet::from([1]));
                rounds.push(questions.contains(&wanted));
                let mut sent = sent_on(1, questions);
                if rounds.len() == 1 {
                    for n in 0..65 {
                        let full = format!("Desk {n}.{ty}");
                        let mut srv = vec![0, 0, 0, 0, 0, 80];
                        srv.extend(wire_name(&format!("a{n:02}.local")));
                        for msg in [answer(ty, PTR, &wire_name(&full)), answer(&full, SRV, &srv), answer(&full, TXT, &[0])] {
                            receive(1, &msg);
                        }
                    }
                } else if rounds.len() == 2 {
                    let place = questions.iter().position(|q| q == &wanted).unwrap();
                    sent.remove(&(1, place));
                    if wrong_link {
                        sent.insert((2, place), true);
                    }
                }
                Ok(sent)
            },
        )
        .unwrap();
        assert!(rounds[1] && rounds[2], "the missed question lost priority: {rounds:?}");
    }
}

#[test]
fn hosts_that_never_answer_cannot_keep_a_later_scanner_from_being_asked_for_its_address() {
    let ty = SERVICES[0];
    // 32 hosts that sort first and never answer fill a round's 64 address questions on their own.
    let mut services: Vec<(String, String)> = (0..32).map(|i| (format!("Silent {i:02}.{ty}"), format!("a{i:02}.local"))).collect();
    services.push((format!("Office.{ty}"), "zz.local".to_owned()));
    let mut first = Vec::new();
    for (full, host) in &services {
        let mut srv = vec![0, 0, 0, 0, 0, 80];
        srv.extend(wire_name(host));
        first.extend([answer(ty, PTR, &wire_name(full)), answer(full, TXT, b"\x07rs=eSCL"), answer(full, SRV, &srv)]);
    }
    let wanted = dns::question("zz.local", A).unwrap();
    let mut rounds = Vec::new();
    browse_with(
        Vec::new(),
        &|| false,
        |_| {},
        |questions, _, routes, receive| {
            routes(Vec::new(), BTreeSet::from([1]));
            assert!(questions.len() <= 64, "{} questions in one round", questions.len());
            rounds.push(questions.contains(&wanted));
            if rounds.len() == 1 {
                for message in &first {
                    receive(1, message);
                }
            }
            Ok(sent_on(1, questions))
        },
    )
    .unwrap();
    assert!(rounds.contains(&true), "zz.local was never asked for its address: {rounds:?}");
}

#[test]
fn split_replies_resolve_a_dotted_instance_and_its_service_path() {
    let ty = SERVICES[0];
    let full = format!("Desk\\.A.{ty}");
    let mut c = Catalog::default();
    feed(&mut c, answer(ty, PTR, &wire_name(&full)));
    assert!(c.devices().is_empty());
    assert!(c.missing().contains_key(&(full.to_lowercase(), SRV)));
    add_service(&mut c, ty, "Desk\\.A", "scan.local", 9090, &["rs=network/escl"]);
    assert_eq!(c.devices()[0].name, "Desk.A");
    assert!(c.missing().contains_key(&("scan.local".into(), A)));
    feed(&mut c, answer("scan.local", A, &[192, 168, 2, 5]));
    assert_eq!(c.devices()[0].addresses[0], "http://192.168.2.5:9090/network/escl#mdns-link=1");
}

#[test]
fn compression_is_accepted_and_damaged_packets_leave_the_catalog_alone() {
    let svc = SERVICES[0];
    let mut ptr = vec![4, b'D', b'e', b's', b'k'];
    ptr.extend([0xc0, 0x0c]);
    let good = answer(svc, PTR, &ptr);
    let records = dns::records(&good).unwrap();
    assert_eq!(records[0].data, Data::Pointer(format!("Desk.{svc}")));
    assert!(dns::records(&good[..good.len() - 1]).is_none());
    // A target pointing forward cannot be read: that record is skipped, the reply's bounds still read.
    let cycle = answer(svc, PTR, &[0xc0, 0xff]);
    assert!(dns::records(&cycle).is_some_and(|records| records.is_empty()));
}

#[test]
fn a_name_of_255_bytes_before_its_terminating_zero_is_read_and_asked_and_one_more_is_not() {
    // Three 63-byte labels and one of 62: 3 × 64 + 63 = 255 bytes before the zero.
    let longest = format!("{}.{}.{}.{}", "a".repeat(63), "b".repeat(63), "c".repeat(63), "d".repeat(62));
    assert!(dns::question(&longest, SRV).is_some(), "a follow-up question for the longest name");
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name(&longest));
    let records = dns::records(&answer(&format!("Desk.{}", SERVICES[0]), SRV, &srv)).expect("the reply reads");
    assert_eq!(records.len(), 1, "an SRV target of 255 bytes is kept");
    assert_eq!(records[0].data, Data::Service { host: longest.clone(), port: 80 });
    // One byte more is refused both ways.
    let over = format!("{longest}d");
    assert!(dns::question(&over, SRV).is_none());
    // Three 63-byte labels and one of 63: 256 bytes before the zero.
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name(&longest)[..192].iter());
    srv.push(63);
    srv.extend(std::iter::repeat_n(b'd', 63));
    srv.push(0);
    let records = dns::records(&answer(&format!("Desk.{}", SERVICES[0]), SRV, &srv)).expect("the reply's bounds read");
    assert!(records.is_empty(), "a 256-byte target was read");
}

#[test]
fn a_short_name_behind_a_long_chain_of_pointers_is_read() {
    // `local` at 12, owning a record outside the internet class (ignored) whose data, at 29, is 129 pointers: the
    // first to `local`, each of the others to the one before it. None adds a label.
    let mut reply = vec![0, 0, 0x84, 0, 0, 0, 0, 2, 0, 0, 0, 0];
    reply.extend(b"\x05local\x00");
    reply.extend([0, 16, 0, 2, 0, 0, 0, 120]);
    let pointer = |to: usize| [0xc0 | (to >> 8) as u8, to as u8];
    reply.extend(258u16.to_be_bytes());
    reply.extend(pointer(12));
    for hop in 1..129 {
        reply.extend(pointer(29 + 2 * (hop - 1)));
    }
    // The SRV record, owned by `Desk.local`, whose target is a pointer to the last of them: 130 pointers to `local`.
    reply.extend([4, b'D', b'e', b's', b'k', 0xc0, 12]);
    reply.extend(SRV.to_be_bytes());
    reply.extend([0, 1, 0, 0, 0, 120, 0, 8, 0, 0, 0, 0, 0, 80]);
    reply.extend(pointer(29 + 2 * 128));
    let records = dns::records(&reply).expect("the reply reads");
    assert_eq!(
        records.iter().map(|r| &r.data).collect::<Vec<_>>(),
        [&Data::Service { host: "local".into(), port: 80 }],
        "a short name was refused for the pointers it was read through"
    );
}

#[test]
fn a_long_name_compressed_through_earlier_names_is_read_whole() {
    // Three names the reply gives first, as the owners of records outside the internet class (ignored):
    // `local` at 12, `a.local` at 29 and `a.a.local` at 43, each but the first compressed through the one before.
    let mut reply = vec![0, 0, 0x84, 0, 0, 0, 0, 4, 0, 0, 0, 0];
    let ignored = [0, 16, 0, 2, 0, 0, 0, 120, 0, 0];
    reply.extend(b"\x05local\x00");
    reply.extend(ignored);
    reply.extend([1, b'a', 0xc0, 12]);
    reply.extend(ignored);
    reply.extend([1, b'a', 0xc0, 29]);
    reply.extend(ignored);
    // The SRV record, owned by `Desk.local`: 122 one-letter labels, then `a.a.local` by pointer. Expanded, 254 bytes
    // before the zero; read, 128 labels and pointers.
    reply.extend([4, b'D', b'e', b's', b'k', 0xc0, 12]);
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    for _ in 0..122 {
        srv.extend([1, b'a']);
    }
    srv.extend([0xc0, 43]);
    reply.extend(SRV.to_be_bytes());
    reply.extend([0, 1, 0, 0, 0, 120]);
    reply.extend((srv.len() as u16).to_be_bytes());
    reply.extend(srv);
    let records = dns::records(&reply).expect("the reply reads");
    let host = format!("{}local", "a.".repeat(124));
    assert_eq!(records.iter().map(|r| &r.data).collect::<Vec<_>>(), [&Data::Service { host, port: 80 }], "the compressed target was lost");
}

#[test]
fn an_unreadable_pointer_or_service_target_does_not_discard_the_rest_of_the_reply() {
    let svc = SERVICES[0];
    let full = format!("Desk.{svc}");
    // One answer whose target cannot be read, then the scanner's own pointer, in one reply.
    for (kind, bad) in [(PTR, vec![0xc0, 0xff]), (SRV, vec![0, 0, 0, 0, 0, 80, 0xc0, 0xff])] {
        let mut reply = answer(svc, kind, &bad);
        reply[7] = 2;
        let second = answer(svc, PTR, &wire_name(&full));
        reply.extend_from_slice(&second[12..]);
        let records = dns::records(&reply).expect("the reply's bounds read");
        assert_eq!(records.len(), 1, "kind {kind}");
        assert_eq!(records[0].data, Data::Pointer(full.clone()));
    }
    // A reply whose record bounds cannot be read is still refused.
    let mut cut = answer(svc, PTR, &wire_name(&full));
    cut.truncate(cut.len() - 3);
    assert!(dns::records(&cut).is_none());
}

#[test]
fn a_pending_scanner_txt_cannot_be_selected_through_a_guessed_print_path() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office", "desk.local", 631, &["scan=T"]);
    let full = format!("Office.{}", SERVICES[0]);
    feed(&mut c, answer(SERVICES[0], PTR, &wire_name(&full)));
    let mut srv = vec![0, 0, 0, 0, 0x1f, 0x90];
    srv.extend(wire_name("desk.local"));
    feed(&mut c, answer(&full, SRV, &srv));
    assert!(!c.devices()[0].can_scan());
    feed(&mut c, answer(&full, TXT, b"\x09rs=custom"));
    assert_eq!(c.devices()[0].addresses, ["http://desk.local:8080/custom#mdns-link=1"]);
    c.settled = true;
    assert_eq!(c.devices()[0].addresses, ["http://desk.local:8080/custom#mdns-link=1"]);
    let mut c = Catalog::default();
    feed(&mut c, answer(SERVICES[0], PTR, &wire_name(&full)));
    feed(&mut c, answer(&full, SRV, &srv));
    assert!(!c.devices()[0].can_scan());
    c.settled = true;
    assert!(!c.devices()[0].can_scan(), "a scanner whose TXT was never asked is offered with a guessed path");
    // Its TXT question went unanswered for a whole window: the usual path is taken.
    let asked: Vec<_> = c.missing().into_keys().filter(|(_, kind)| *kind == TXT).map(|(name, _)| (1, name)).collect();
    c.txt_queried(&asked);
    assert_eq!(c.devices()[0].addresses, ["http://desk.local:8080/eSCL#mdns-link=1"]);
    // Settled, with the printer saying it scans, the print hint may be offered; but the scanner's TXT has expired,
    // and its own path, not the printer's guess, is what the device waits for.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office", "desk.local", 631, &["scan=T"]);
    answered_custom_path(&mut c, "Office", 8080);
    let now = Instant::now();
    let txt = Data::Text(BTreeMap::from([("rs".into(), "custom".into())]));
    c.update(1, Record { name: full.clone(), data: txt, ttl: 0, cache_flush: false }, now);
    c.finish_browse(now + Duration::from_secs(2), true);
    c.settled = true;
    assert!(!c.devices()[0].can_scan(), "the printer's guessed path stood in for the scanner: {:?}", c.devices()[0].addresses);
    feed(&mut c, answer(&full, TXT, b"\x09rs=custom"));
    assert_eq!(c.devices()[0].addresses, ["http://desk.local:8080/custom#mdns-link=1"]);
}

#[test]
fn a_scanner_known_only_by_its_name_keeps_the_printers_guessed_path_from_standing_in() {
    // The printer says it scans, and the browse has settled; the scanner service is named but its address (SRV) has
    // not arrived.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office", "desk.local", 631, &["scan=T"]);
    feed(&mut c, answer("desk.local", A, &[192, 168, 1, 9]));
    let full = format!("Office.{}", SERVICES[0]);
    feed(&mut c, answer(SERVICES[0], PTR, &wire_name(&full)));
    c.settled = true;
    assert!(!c.devices().iter().any(Device::can_scan), "the printer's guessed path stood in for the scanner: {:?}", c.devices());
    // Once the scanner's own records arrive, its path is offered.
    let mut srv = vec![0, 0, 0, 0, 0x1f, 0x90];
    srv.extend(wire_name("desk.local"));
    feed(&mut c, answer(&full, SRV, &srv));
    feed(&mut c, answer(&full, TXT, b"\x09rs=custom"));
    assert!(c.devices()[0].addresses.iter().any(|a| a == "http://192.168.1.9:8080/custom#mdns-link=1"), "{:?}", c.devices()[0].addresses);
    // A printer alone that says it scans keeps its hint.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office", "desk.local", 631, &["scan=T"]);
    feed(&mut c, answer("desk.local", A, &[192, 168, 1, 9]));
    c.settled = true;
    assert!(c.devices()[0].can_scan(), "the print hint was lost");
}

#[test]
fn a_withdrawn_address_heard_again_counts_against_its_familys_quota() {
    let mut c = Catalog::default();
    let v6 = |i: u16| IpAddr::from(std::net::Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, i));
    let heard = |c: &mut Catalog, ip: IpAddr, ttl: u32| {
        c.update(1, Record { name: "desk.local".into(), data: Data::Address(ip), ttl, cache_flush: false }, Instant::now());
    };
    for i in 1..=16 {
        heard(&mut c, v6(i), 120);
    }
    // One says goodbye, a new one takes its place while it is withdrawn, then the first is heard again.
    heard(&mut c, v6(1), 0);
    heard(&mut c, v6(17), 120);
    heard(&mut c, v6(1), 120);
    let ips = &c.hosts[&(1, "desk.local".to_owned())];
    let live = |ipv4: bool| ips.iter().filter(|(ip, a)| !a.withdrawing && ip.is_ipv4() == ipv4).count();
    assert!(live(false) <= MOST_PER_FAMILY, "{} live IPv6 addresses", live(false));
    // The other family still has its whole quota, and the total stays within its limit.
    for i in 1..=16u8 {
        heard(&mut c, IpAddr::from([192, 168, 1, i]), 120);
    }
    let ips = &c.hosts[&(1, "desk.local".to_owned())];
    assert!(ips.len() <= MOST_ADDRESSES, "{} addresses kept", ips.len());
    assert_eq!(ips.keys().filter(|ip| ip.is_ipv4()).count(), MOST_PER_FAMILY);
}

#[test]
fn a_scanner_whose_uuid_names_another_device_does_not_take_the_printers_scan_path() {
    // A print server advertises a printer that says it scans and a scanner, with one name and host but different UUIDs:
    // two devices, and the printer keeps its own scan path.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office", "server.local", 631, &["scan=T", "UUID=11111111-1111-1111-1111-111111111111"]);
    add_service(&mut c, SERVICES[0], "Office", "server.local", 8080, &["UUID=22222222-2222-2222-2222-222222222222"]);
    feed(&mut c, answer("server.local", A, &[192, 168, 1, 9]));
    c.settled = true;
    let devices = c.devices();
    assert_eq!(devices.len(), 2, "{devices:?}");
    let printer = devices.iter().find(|d| d.printer).expect("the printer is listed");
    assert!(printer.addresses.iter().any(|a| a == "http://192.168.1.9/eSCL#mdns-link=1"), "the printer's scan path was dropped: {printer:?}");
    // With one UUID, the scanner's endpoint is preferred.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office", "server.local", 631, &["scan=T", "UUID=11111111-1111-1111-1111-111111111111"]);
    add_service(&mut c, SERVICES[0], "Office", "server.local", 8080, &["UUID=11111111-1111-1111-1111-111111111111"]);
    feed(&mut c, answer("server.local", A, &[192, 168, 1, 9]));
    c.settled = true;
    let devices = c.devices();
    assert_eq!(devices.len(), 1, "{devices:?}");
    assert!(devices[0].addresses.iter().all(|a| a.contains(":8080/")), "the printer's guessed path stood in for the scanner: {devices:?}");
}

#[test]
fn a_scanner_on_another_host_does_not_take_the_scan_path_of_a_printer_with_its_name() {
    // A printer that says it scans, and a scanner of the same instance name on another host: two devices.
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[2], "Office", "printer.local", 631, &["scan=T"]);
    feed(&mut c, answer("printer.local", A, &[192, 168, 1, 9]));
    add_service(&mut c, SERVICES[0], "Office", "scanner.local", 80, &[]);
    feed(&mut c, answer("scanner.local", A, &[192, 168, 1, 10]));
    c.settled = true;
    let devices = c.devices();
    assert!(
        devices.iter().any(|d| d.addresses.iter().any(|a| a == "http://192.168.1.9/eSCL#mdns-link=1")),
        "the printer's scan path was dropped for a scanner on another host: {devices:?}"
    );
    assert!(devices.iter().any(|d| d.addresses.iter().any(|a| a == "http://192.168.1.10/eSCL#mdns-link=1")), "{devices:?}");
}

#[test]
fn an_address_the_scanner_client_would_refuse_is_not_offered() {
    // A 249-character host name and a 252-character path fit DNS and TXT, but make a secure URL past the client's limit.
    let host = format!("{}.{}.{}.{}.local", "a".repeat(63), "b".repeat(63), "c".repeat(63), "d".repeat(51));
    assert_eq!(host.len(), 249);
    let path = format!("rs={}", "p".repeat(252));
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[1], "Long", &host, 8443, &[&path]);
    let devices = c.devices();
    let long = devices.iter().find(|d| d.name == "Long").expect("the scanner is listed");
    assert!(long.addresses.iter().all(|a| crate::Scanner::parse_address(a).is_ok()), "an address the client refuses was offered: {long:?}");
    assert!(!long.can_scan(), "a scanner with no usable address was offered");
    // Its numeric address is short enough, and is still offered.
    feed(&mut c, answer(&host, A, &Ipv4Addr::new(192, 168, 1, 9).octets()));
    let devices = c.devices();
    let long = devices.iter().find(|d| d.name == "Long").expect("the scanner is listed");
    assert!(long.addresses.iter().any(|a| a.starts_with("https://192.168.1.9:8443/")), "{long:?}");
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
#[test]
fn discovery_without_socket_binding_keeps_only_manual_access() {
    let result = browse(|| false, |_| panic!("published an unenforceable route"));
    assert!(result.is_err_and(|e| e.kind() == crate::ErrorKind::Unsupported));
    assert!(crate::Scanner::new("http://desk.local").is_ok());
}

#[test]
fn a_browse_that_cannot_check_replies_are_on_link_is_refused_as_unsupported() {
    let refused = on_link_checked(false).expect_err("a browse that cannot check its replies ran");
    assert_eq!(refused.kind(), crate::ErrorKind::Unsupported, "{refused}");
    if transport::CHECKS_ON_LINK {
        // The transports this crate has check every reply.
        assert!(on_link_checked(true).is_ok());
    } else {
        // A target without one refuses through the public browse too, before publishing any device.
        let mut published = false;
        let refused = browse(|| false, |_| published = true).expect_err("a browse without a transport ran");
        assert_eq!(refused.kind(), crate::ErrorKind::Unsupported, "{refused}");
        assert!(!published, "a browse without a transport published devices");
    }
}

#[test]
fn a_host_known_only_by_a_link_local_ipv6_address_is_asked_for_ipv4() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &[]);
    let link_local: std::net::Ipv6Addr = "fe80::1".parse().unwrap();
    feed(&mut c, answer("desk.local", AAAA, &link_local.octets()));
    assert!(c.missing().contains_key(&("desk.local".into(), A)), "{:?}", c.missing());
    feed(&mut c, answer("desk.local", A, &[192, 168, 1, 9]));
    assert!(!c.missing().contains_key(&("desk.local".into(), A)));
    assert!(c.missing().contains_key(&("desk.local".into(), AAAA)));
    feed(&mut c, answer("desk.local", AAAA, &"fd00::9".parse::<std::net::Ipv6Addr>().unwrap().octets()));
    assert!(!c.missing().keys().any(|(name, _)| name == "desk.local"));
}

#[test]
fn a_host_full_of_ipv6_addresses_still_takes_its_first_ipv4_one() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &[]);
    // As many IPv6 addresses as a family may hold, and one more, which its quota keeps out.
    for i in 1..=17u16 {
        let ip = std::net::Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, i);
        feed(&mut c, answer("desk.local", AAAA, &ip.octets()));
    }
    feed(&mut c, answer("desk.local", A, &[192, 168, 1, 9]));
    let addresses = &c.devices()[0].addresses;
    assert!(addresses.iter().any(|a| a == "http://192.168.1.9/eSCL#mdns-link=1"), "the IPv4 address was kept out: {addresses:?}");
    // The IPv6 addresses stay, within their own quota.
    let ipv6 = c.hosts.values().flat_map(|ips| ips.keys()).filter(|ip| ip.is_ipv6()).count();
    assert!((1..=16).contains(&ipv6), "{ipv6} IPv6 addresses kept");
}

#[test]
fn an_address_two_links_share_does_not_end_the_search_for_one_the_scanner_can_use() {
    let mut c = Catalog::default();
    let full = format!("Office.{}", SERVICES[0]);
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name("office.local"));
    let on = |c: &mut Catalog, link: u32, packet: Vec<u8>| {
        for r in dns::records(&packet).unwrap() {
            c.update(link, r, Instant::now());
        }
    };
    for link in [1, 2] {
        for packet in [answer(SERVICES[0], PTR, &wire_name(&full)), answer(&full, TXT, b"\x07rs=eSCL"), answer(&full, SRV, &srv)] {
            on(&mut c, link, packet);
        }
        on(&mut c, link, answer("office.local", A, &[192, 168, 1, 5]));
    }
    let rows = c.devices();
    assert_eq!(rows.len(), 2, "each link's scanner keeps its row: {rows:?}");
    assert!(rows.iter().all(|d| d.addresses.is_empty()), "a shared address names neither scanner");
    assert!(c.missing().contains_key(&("office.local".into(), A)), "{:?}", c.missing());
    for (link, last) in [(1, 6), (2, 7)] {
        on(&mut c, link, answer("office.local", A, &[192, 168, 1, last]));
    }
    let rows = c.devices();
    assert_eq!(rows.len(), 2, "each link's scanner keeps its row: {rows:?}");
    // Each row has its own link's address and not the other's.
    let (own, other) = ("http://192.168.1.6/eSCL#mdns-link=1", "http://192.168.1.7/eSCL#mdns-link=2");
    assert!(rows.iter().any(|d| d.addresses.iter().any(|a| a == own) && !d.addresses.iter().any(|a| a == other)), "{rows:?}");
    assert!(rows.iter().any(|d| d.addresses.iter().any(|a| a == other) && !d.addresses.iter().any(|a| a == own)), "{rows:?}");
    assert!(c.missing().contains_key(&("office.local".into(), AAAA)));
    for link in [1, 2] {
        let ip = std::net::Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, link as u16);
        on(&mut c, link, answer("office.local", AAAA, &ip.octets()));
    }
    assert!(!c.missing().keys().any(|(name, _)| name == "office.local"), "{:?}", c.missing());
}

#[test]
fn an_empty_txt_record_reads_as_one_empty_string() {
    for txt in [&[][..], &[0][..]] {
        let mut c = Catalog::default();
        let full = format!("Desk.{}", SERVICES[0]);
        let mut srv = vec![0, 0, 0, 0, 0, 80];
        srv.extend(wire_name("desk.local"));
        for packet in [answer(SERVICES[0], PTR, &wire_name(&full)), answer(&full, SRV, &srv), answer(&full, TXT, txt)] {
            feed(&mut c, packet);
        }
        feed(&mut c, answer("desk.local", A, &[192, 168, 1, 9]));
        assert_eq!(
            c.devices()[0].addresses,
            ["http://192.168.1.9/eSCL#mdns-link=1", "http://desk.local/eSCL#mdns-link=1&mdns-ip=192.168.1.9"],
            "TXT {txt:?}"
        );
        feed(&mut c, answer("desk.local", AAAA, &"fd00::9".parse::<std::net::Ipv6Addr>().unwrap().octets()));
        assert!(c.missing().is_empty(), "TXT {txt:?}: {:?}", c.missing());
    }
    // A field whose declared length runs past the record is still refused: the TXT is asked for again.
    let mut c = Catalog::default();
    let full = format!("Desk.{}", SERVICES[0]);
    feed(&mut c, answer(SERVICES[0], PTR, &wire_name(&full)));
    feed(&mut c, answer(&full, TXT, b"\x05ab"));
    assert!(c.missing().contains_key(&(full.to_lowercase(), TXT)), "{:?}", c.missing());
}

#[test]
fn instance_names_fold_only_ascii_case_as_mdns_compares_them() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Büro", "desk.local", 80, &[]);
    add_service(&mut c, SERVICES[0], "BÜRO", "desk.local", 81, &[]);
    add_service(&mut c, SERVICES[0], "Office", "front.local", 80, &[]);
    add_service(&mut c, SERVICES[1], "OFFICE", "front.local", 443, &[]);
    let names: Vec<_> = c.devices().into_iter().map(|d| d.name).collect();
    assert!(names.contains(&"Büro".to_owned()) && names.contains(&"BÜRO".to_owned()), "{names:?}");
    assert_eq!(names.iter().filter(|n| n.eq_ignore_ascii_case("office")).count(), 1, "{names:?}");
}

#[test]
fn an_address_that_lapses_between_rounds_is_asked_for_again() {
    let ty = SERVICES[0];
    let full = format!("Office.{ty}");
    let mut srv = vec![0, 0, 0, 0, 0, 80];
    srv.extend(wire_name("unit.local"));
    let mut address = answer("unit.local", A, &[192, 168, 1, 3]);
    let ttl = address.len() - 4 - 2 - 4;
    address[ttl..ttl + 4].copy_from_slice(&1u32.to_be_bytes());
    let offered = std::cell::Cell::new(false);
    let mut rounds = Vec::new();
    browse_with(
        Vec::new(),
        &|| false,
        |rows| offered.set(rows.iter().any(|d| d.addresses.iter().any(|a| a.contains("192.168.1.3")))),
        |questions, _, routes, receive| {
            routes(Vec::new(), BTreeSet::from([1]));
            rounds.push(questions.contains(&dns::question("unit.local", A).unwrap()));
            if rounds.len() == 1 {
                for message in [answer(ty, PTR, &wire_name(&full)), answer(&full, TXT, b"\x07rs=eSCL"), answer(&full, SRV, &srv), address.clone()] {
                    receive(1, &message);
                }
                assert!(offered.get());
                // The address's one-second lifetime ends before the next round is planned.
                std::thread::sleep(Duration::from_millis(1100));
            } else {
                receive(0, &[]);
                assert!(!offered.get(), "an expired address was still visible during the next round");
            }
            Ok(sent_on(1, questions))
        },
    )
    .unwrap();
    assert!(rounds.len() >= 2 && rounds[1], "the lapsed address was not asked for again: {rounds:?}");
}

#[test]
fn uuids_disambiguate_identical_advertised_names_and_hosts_in_any_order() {
    for reverse in [false, true] {
        let mut c = Catalog::default();
        let mut services = vec![(SERVICES[0], 80, "UUID=First"), (SERVICES[1], 443, "UUID=second")];
        if reverse {
            services.reverse();
        }
        for (kind, port, uuid) in services {
            add_service(&mut c, kind, "Office", "desk.local", port, &[uuid]);
        }
        add_service(&mut c, SERVICES[2], "Other name", "printer.local", 631, &["UUID=URN:UUID:FIRST"]);
        let d = c.devices();
        assert_eq!(d.len(), 3);
        assert!(d.iter().any(|d| !d.printer && d.id.ends_with(":first") && d.addresses == ["http://desk.local/eSCL#mdns-link=1"]));
        assert!(d.iter().any(|d| !d.printer && d.id.ends_with(":second") && d.addresses == ["https://desk.local/eSCL#mdns-link=1"]));
        assert!(d.iter().any(|d| d.printer && d.id.ends_with(":first") && !d.can_scan()));
    }
}

#[test]
fn distinct_driver_ids_matching_different_aliases_stay_selectable() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &["ty=Model series"]);
    let mut ids = [("first".into(), "Desk".into()), ("second".into(), "Model".into())];
    for _ in 0..2 {
        let check = |d: Vec<Device>| {
            assert_eq!(d.len(), 4);
            assert!(d.iter().any(|d| d.installed_id().is_none() && !d.addresses.is_empty()));
            for id in ["first", "second"] {
                assert!(d.iter().any(|d| d.installed_id() == Some(id) && d.addresses.is_empty() && d.can_scan()));
            }
            assert!(d.iter().any(|d| d.name == "PDF" && !d.can_scan()));
        };
        check(with_installed(c.devices(), &["PDF".into()], &ids));
        #[cfg(target_os = "linux")]
        check(with_sane(c.devices(), &["PDF".into()], &ids));
        ids.reverse();
    }
}

#[test]
fn a_flush_expires_only_old_siblings_on_the_same_link_and_family() {
    let start = Instant::now();
    let owner = "desk.local";
    let mut c = Catalog::default();
    let put = |c: &mut Catalog, link, dt, kind, data: &[u8], flush| {
        let mut bytes = answer(owner, kind, data);
        if flush {
            bytes[12 + wire_name(owner).len() + 2] |= 0x80;
        }
        let record = dns::records(&bytes).unwrap().pop().unwrap();
        assert_eq!(record.cache_flush, flush);
        c.update(link, record, start + Duration::from_millis(dt));
    };
    for link in [1, 2] {
        put(&mut c, link, 0, A, &[192, 168, 1, 1], true);
        put(&mut c, link, 0, A, &[192, 168, 1, 2], true);
        put(&mut c, link, 0, AAAA, &[1; 16], true);
    }
    put(&mut c, 1, 1300, A, &[192, 168, 1, 3], true);
    put(&mut c, 1, 1300, A, &[192, 168, 1, 4], true);
    put(&mut c, 1, 1800, A, &[192, 168, 1, 2], true);
    c.expire(start + Duration::from_millis(2299));
    let ips = |c: &Catalog, link| c.hosts[&(link, owner.to_owned())].keys().copied().collect::<BTreeSet<_>>();
    assert_eq!(ips(&c, 1).len(), 5);
    c.expire(start + Duration::from_millis(2300));
    assert_eq!(ips(&c, 1).len(), 4);
    assert!(!ips(&c, 1).contains(&IpAddr::from([192, 168, 1, 1])));
    assert!(ips(&c, 1).contains(&IpAddr::from([192, 168, 1, 2])));
    assert_eq!(ips(&c, 2).len(), 3);
}

#[test]
fn a_goodbye_for_an_unknown_host_does_not_take_the_last_host_slot() {
    let mut c = Catalog::default();
    let now = Instant::now();
    let host = |n: u32| Record { name: format!("host{n}.local"), data: Data::Address(IpAddr::from([10, 0, 0, 1])), ttl: 120, cache_flush: false };
    for n in 0..511 {
        c.update(1, host(n), now);
    }
    // A goodbye (TTL 0) for a host never seen, then a live address for another host in the same answer.
    c.update(1, Record { ttl: 0, ..host(9000) }, now);
    c.update(1, host(9001), now);
    assert!(!c.hosts.contains_key(&(1, "host9000.local".to_owned())), "an unknown goodbye was stored");
    assert!(c.hosts.contains_key(&(1, "host9001.local".to_owned())), "a live address was dropped for a goodbye");
    // A goodbye for a known address still withdraws it after the grace period.
    c.update(1, Record { ttl: 0, ..host(0) }, now);
    c.expire(now + Duration::from_secs(2));
    assert!(c.hosts.get(&(1, "host0.local".to_owned())).is_none_or(|ips| ips.is_empty()));
}

#[test]
fn a_full_cache_accepts_an_entire_replacement_set_during_grace() {
    let mut c = Catalog::default();
    let start = Instant::now();
    let record = |i| Record { name: "scan.local".into(), data: Data::Address(IpAddr::from([192, 168, 0, i])), ttl: 120, cache_flush: true };
    for i in 1..=16 {
        c.update(1, record(i), start);
    }
    let flush = start + Duration::from_secs(2);
    for i in 17..=32 {
        c.update(1, record(i), flush);
    }
    assert!(c.withdrawals_pending());
    let key = (1, "scan.local".to_owned());
    assert_eq!(c.hosts[&key].len(), 32);
    c.expire(flush + Duration::from_secs(1));
    assert!(!c.withdrawals_pending());
    assert!((17..=32).all(|i| c.hosts[&key].contains_key(&IpAddr::from([192, 168, 0, i]))));
    let next = flush + Duration::from_secs(2);
    for i in 33..=48 {
        c.update(1, record(i), next);
    }
    for i in 33..=48 {
        c.update(1, Record { ttl: 0, ..record(i) }, next);
    }
    c.update(1, record(49), next);
    c.expire(next + Duration::from_secs(1));
    assert_eq!(c.hosts[&key].keys().copied().collect::<Vec<_>>(), [IpAddr::from([192, 168, 0, 49])]);
}

#[test]
fn service_records_expire_and_refresh_independently() {
    let mut c = Catalog::default();
    let start = Instant::now();
    let full = format!("Desk.{}", SERVICES[0]);
    let put = |c: &mut Catalog, name: &str, data, ttl, sec| {
        c.update(1, Record { name: name.into(), data, ttl, cache_flush: false }, start + Duration::from_secs(sec))
    };
    put(&mut c, SERVICES[0], Data::Pointer(full.clone()), 4, 0);
    let srv = Data::Service { host: "x.local".into(), port: 80 };
    put(&mut c, &full, srv.clone(), 2, 0);
    put(&mut c, &full, Data::Text(BTreeMap::from([("rs".into(), "custom".into())])), 1, 0);
    assert_eq!(c.devices()[0].addresses, ["http://x.local/custom#mdns-link=1"]);
    c.expire(start + Duration::from_secs(1));
    assert!(c.devices()[0].addresses.is_empty());
    assert!(c.missing().contains_key(&(full.to_lowercase(), TXT)));
    c.expire(start + Duration::from_secs(2));
    assert!(c.devices().is_empty());
    put(&mut c, &full, srv, 6, 2);
    c.settled = true;
    assert!(c.devices()[0].addresses.is_empty());
    c.expire(start + Duration::from_secs(4));
    assert!(c.devices().is_empty());
    put(&mut c, SERVICES[0], Data::Pointer(full.clone()), 5, 4);
    assert_eq!(c.devices().len(), 1);
    put(&mut c, SERVICES[0], Data::Pointer(full.clone()), 0, 5);
    assert!(c.withdrawals_pending());
    assert_eq!(c.devices().len(), 1);
    put(&mut c, SERVICES[0], Data::Pointer(full.clone()), 5, 5);
    put(&mut c, &full, Data::Service { host: "old.local".into(), port: 9000 }, 0, 5);
    assert!(!c.withdrawals_pending());
    assert!(c.devices()[0].addresses.is_empty());
}

#[test]
fn a_link_missing_its_initial_service_questions_gets_another_chance() {
    let link = Subnet { link: 2, address: Ipv4Addr::new(192, 168, 1, 20), prefix: 24 };
    let mut rounds = 0;
    browse_with(
        vec![link],
        &|| false,
        |_| {},
        |questions, _, routes, _| {
            // Loopback is still needed for route validation but cannot send these queries.
            routes(vec![link, Subnet { link: 3, address: Ipv4Addr::LOCALHOST, prefix: 8 }], BTreeSet::from([2]));
            rounds += 1;
            assert!(questions.contains(&dns::question(SERVICES[0], PTR).unwrap()));
            Ok(sent_on(if rounds == 1 { 1 } else { 2 }, questions))
        },
    )
    .unwrap();
    assert_eq!(rounds, 2);
}

#[test]
fn each_screened_address_can_use_the_https_hostname() {
    let mut catalog = Catalog::default();
    add_service(&mut catalog, SERVICES[1], "Desk", "desk.local", 8443, &["rs=custom"]);
    feed(&mut catalog, answer("desk.local", A, &[192, 168, 1, 8]));
    feed(&mut catalog, answer("desk.local", A, &[192, 168, 1, 9]));
    let v6 = "fd00::8".parse::<std::net::Ipv6Addr>().unwrap();
    feed(&mut catalog, answer("desk.local", AAAA, &v6.octets()));
    let devices = catalog.devices();
    let routes = &devices[0].services[0];
    assert_eq!(devices[0].addresses, *routes);
    // A resolver may return just one of the screened addresses. Each must have
    // its own route with the certificate hostname, before the numeric alternatives.
    let screened = [IpAddr::from([192, 168, 1, 8]), IpAddr::from([192, 168, 1, 9]), IpAddr::from(v6)];
    for (address, expected) in routes.iter().zip(screened) {
        let url = crate::Scanner::parse_address(address).unwrap();
        assert_eq!(url.origin().ascii_serialization(), "https://desk.local:8443");
        assert_eq!(url.path(), "/custom/");
        let accepts = Destination::read(&url).unwrap().filter();
        for candidate in screened {
            assert_eq!(accepts(candidate), candidate == expected);
        }
        assert!(!accepts(IpAddr::from([192, 168, 1, 10])));
    }
    assert_eq!(routes.len(), 2 * screened.len());
}

#[cfg(all(feature = "route-tests", any(target_os = "linux", target_os = "macos")))]
#[test]
fn real_route_backend_identifies_a_direct_interface_without_sending_a_packet() {
    let lookup = route::LOOKUP.expect("a supported desktop needs a route backend");
    // Select host numbers no local interface has on a connected IPv4 network, a few per network, since a more specific
    // route (a VPN's) may take one of them elsewhere. No host need exist there: the kernel lookup never connects or
    // sends a probe.
    let links = transport::subnets_by_link();
    let candidates: Vec<_> = links
        .iter()
        .filter(|s| !s.address.is_loopback() && (1..=30).contains(&s.prefix))
        .flat_map(|s| {
            let network = u32::from(s.address) & (u32::MAX << (32 - s.prefix));
            let hosts = (1u32 << (32 - s.prefix)) - 2;
            let links = &links;
            (1..=hosts)
                .map(move |host| Ipv4Addr::from(network + host))
                .filter(move |ip| !links.iter().any(|local| local.address == *ip))
                .take(4)
                .map(move |ip| (s.link, ip))
        })
        .collect();
    assert!(!candidates.is_empty(), "missing prerequisite: no connected non-loopback IPv4 subnet of prefix 1 to 30 has an unassigned host address");
    let direct = candidates.iter().any(|&(link, ip)| lookup((ip, 443).into(), Instant::now() + Duration::from_secs(1)) == Some(link));
    assert!(direct, "the OS route backend verified no direct interface for {candidates:?}");
}

#[test]
fn discovered_connections_reject_a_more_specific_route_through_another_interface() {
    let local = Subnet::parse("1 192.168.1.5/24").unwrap();
    // The VPN has no interface address on the scanner subnet, but its /32 wins the OS lookup.
    let vpn = Subnet::parse("2 192.168.1.9/32").unwrap();
    let peer = "192.168.1.9:8443".parse::<std::net::SocketAddr>().unwrap();
    let mut catalog = Catalog { routes: vec![local], ..Catalog::default() };
    add_service(&mut catalog, SERVICES[1], "Office", "office.local", 8443, &[]);
    let fallback = catalog.devices()[0].addresses[0].clone();
    feed(&mut catalog, answer("office.local", A, &[192, 168, 1, 9]));
    let devices = catalog.devices();
    assert_eq!(devices[0].addresses.len(), 2);
    for address in devices[0].addresses.iter().chain([&fallback]) {
        let destination = Destination::read(&crate::Scanner::parse_address(address).unwrap()).unwrap();
        let lookup = |remote: std::net::SocketAddr| {
            assert_eq!(remote, peer);
            let IpAddr::V4(ip) = remote.ip() else { return None };
            [local, vpn].iter().filter(|route| route.contains(ip)).max_by_key(|route| route.prefix).map(|route| route.link)
        };
        assert!(!destination.exclusively_routed(peer, &[local], lookup));
        assert!(!destination.exclusively_routed(peer, &[local], |_| None));
        assert!(!destination.exclusively_routed(peer, &[], |_| Some(1)));
        assert!(destination.exclusively_routed(peer, &[local], |_| Some(1)));
    }
}

#[test]
fn discovered_connections_require_the_receiving_link_for_ipv6_too() {
    let mut catalog = Catalog::default();
    add_service(&mut catalog, SERVICES[1], "Desk", "desk.local", 8443, &[]);
    let ip = "fd00::8".parse::<std::net::Ipv6Addr>().unwrap();
    feed(&mut catalog, answer("desk.local", AAAA, &ip.octets()));
    let devices = catalog.devices();
    assert_eq!(devices[0].services[0].len(), 2);
    for address in &devices[0].services[0] {
        let destination = Destination::read(&crate::Scanner::parse_address(address).unwrap()).unwrap();
        let peer = std::net::SocketAddr::new(ip.into(), 8443);
        assert!(!destination.exclusively_routed(peer, &[], |_| Some(2)));
        assert!(!destination.exclusively_routed(peer, &[], |_| None));
        assert!(destination.exclusively_routed(peer, &[], |_| Some(1)));
    }
}

#[test]
fn discovered_routes_restrict_hostnames_even_before_address_records_arrive() {
    let mut catalog = Catalog::default();
    add_service(&mut catalog, SERVICES[1], "Desk", "desk.local", 8443, &["rs=custom"]);
    let devices = catalog.devices();
    let address = &devices[0].addresses[0];
    assert_eq!(devices[0].services[0][0], *address);
    let url = crate::Scanner::parse_address(address).unwrap();
    let Some(Destination::Link(link)) = Destination::read(&url) else { panic!("unrestricted hostname") };
    let routes = [Subnet::parse("1 192.168.1.5/24").unwrap(), Subnet::parse("2 10.0.0.3/8").unwrap()];
    let own = IpAddr::from([192, 168, 1, 9]);
    assert!(on_link(&routes, link, own));
    assert!(!on_link(&[], link, own));
    assert!(!on_link(&[routes[0], Subnet::parse("3 192.168.1.6/24").unwrap()], link, own));
    for other in ["127.0.0.1", "::1", "::ffff:127.0.0.1", "10.0.0.7", "192.0.2.1"] {
        assert!(!on_link(&routes, link, other.parse().unwrap()));
    }
    feed(&mut catalog, answer("desk.local", A, &[192, 168, 1, 9]));
    let devices = catalog.devices();
    let url = crate::Scanner::parse_address(&devices[0].services[0][0]).unwrap();
    assert_eq!(url.host_str(), Some("desk.local"));
    assert!(matches!(Destination::read(&url), Some(Destination::Address(1, ip)) if ip == own));
}

#[test]
fn a_loopback_record_disables_hostname_fallback_but_not_a_valid_numeric_route() {
    for ip in ["127.0.0.2", "::1", "::ffff:127.0.0.1"] {
        let mut c = Catalog::default();
        add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &[]);
        assert!(c.devices()[0].can_scan());
        let ip = ip.parse().unwrap();
        assert!(!usable(&ip));
        c.update(1, Record { name: "desk.local".into(), data: Data::Address(ip), ttl: 120, cache_flush: false }, Instant::now());
        assert!(!c.devices()[0].can_scan());
        feed(&mut c, answer("desk.local", A, &[192, 168, 1, 8]));
        assert_eq!(c.devices()[0].addresses, ["http://192.168.1.8/eSCL#mdns-link=1"]);
    }
}

#[test]
fn unavailable_srv_does_not_forget_a_withdrawn_address() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &[]);
    let now = Instant::now();
    let srv = |host: &str, ttl| Record {
        name: format!("Desk.{}", SERVICES[0]),
        data: Data::Service { host: host.into(), port: 80 },
        ttl,
        cache_flush: false,
    };
    let address = |ttl| Record { name: "desk.local".into(), data: Data::Address(IpAddr::from([192, 168, 1, 8])), ttl, cache_flush: false };
    c.update(1, address(120), now);
    c.update(1, srv(".", 1), now);
    assert!(c.devices().is_empty());
    c.update(1, address(0), now);
    let later = now + Duration::from_secs(2);
    c.expire(later);
    c.update(1, srv("desk.local", 120), later);
    assert!(!c.devices()[0].can_scan());
    c.update(1, address(120), later);
    assert!(c.devices()[0].can_scan());
}

#[test]
fn utf8_target_keeps_its_numeric_route_without_rewriting_the_hostname() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "büro.local", 80, &[]);
    feed(&mut c, answer("büro.local", A, &[192, 168, 1, 8]));
    assert_eq!(c.devices()[0].addresses, ["http://192.168.1.8/eSCL#mdns-link=1"]);
}

#[test]
fn a_target_dns_allows_and_a_url_host_does_not_keeps_its_numeric_route() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "scan_room.local", 80, &[]);
    feed(&mut c, answer("scan_room.local", A, &[192, 168, 1, 8]));
    assert_eq!(c.devices()[0].addresses, ["http://192.168.1.8/eSCL#mdns-link=1"]);
    // DNS's limits are on the labels, not on the text that escapes them: a label of 32 backslashes and the longest
    // name DNS allows are targets too.
    let name = |fourth: usize| format!("{}.local", [63, 63, 63, fourth].map(|n| "a".repeat(n)).join("."));
    for host in [format!("{}.local", r"\\".repeat(32)), name(56)] {
        let mut c = Catalog::default();
        add_service(&mut c, SERVICES[0], "Desk", &host, 80, &[]);
        feed(&mut c, answer(&host, A, &[192, 168, 1, 8]));
        assert!(c.devices()[0].addresses.iter().any(|address| address.starts_with("http://192.168.1.8/")), "{host}");
    }
    // One byte more is past the limit, and a dot inside a label does not put a name in `.local`.
    assert!(!dns_target(&name(57)) && !dns_target(r"scan\.local"));
}

#[test]
fn departed_links_cannot_displace_a_live_followup() {
    let gone = ("a.local".to_owned(), A);
    let shared = ("b.local".to_owned(), A);
    let pending = ("c.local".to_owned(), A);
    let needed = Questions::from([(gone, BTreeSet::from([1])), (shared.clone(), BTreeSet::from([1, 2])), (pending.clone(), BTreeSet::from([2]))]);
    let asked = Questions::from([(shared.clone(), BTreeSet::from([2]))]);
    let live = BTreeSet::from([2]);
    assert_eq!(next_round(needed.clone(), &asked, &live, 1), std::slice::from_ref(&pending));
    assert_eq!(next_round(needed, &asked, &live, 3), [shared, pending]);
}

#[test]
fn srv_target_cannot_change_the_service_authority() {
    // Empty labels cannot be encoded by the DNS fixture. Exercise this form at validation.
    assert!(!dns_target("a..local"));
    for host in ["other.local/path.local", "other.local#part.local", "user@desk.local", "desk.local:90.local", "a%2eb.local"] {
        let mut c = Catalog::default();
        add_service(&mut c, SERVICES[0], "Desk", host, 8443, &[]);
        assert!(c.devices().iter().all(|device| !device.can_scan()), "{host}");
        // Its address is a route to it all the same, with none of the name's text in the URL.
        feed(&mut c, answer(host, A, &[192, 168, 1, 8]));
        assert_eq!(c.devices()[0].addresses, ["http://192.168.1.8:8443/eSCL#mdns-link=1"], "{host}");
    }
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[1], "Desk", "desk-1.local", 8443, &[]);
    assert_eq!(c.devices()[0].addresses, ["https://desk-1.local:8443/eSCL#mdns-link=1"]);
}

#[test]
fn ipv6_alone_does_not_end_the_ipv4_search() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &[]);
    let ip = "fd00::8".parse::<std::net::Ipv6Addr>().unwrap();
    feed(&mut c, answer("desk.local", AAAA, &ip.octets()));
    assert!(c.missing().contains_key(&("desk.local".into(), A)));
    feed(&mut c, answer("desk.local", A, &[192, 168, 1, 8]));
    assert!(!c.missing().contains_key(&("desk.local".into(), A)));
    assert!(c.devices()[0].addresses.iter().any(|address| address.starts_with("http://192.168.1.8/")));
}

#[test]
fn srv_refresh_cannot_revive_a_withdrawn_address() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &[]);
    let now = Instant::now();
    let srv =
        |ttl| Record { name: format!("Desk.{}", SERVICES[0]), data: Data::Service { host: "desk.local".into(), port: 80 }, ttl, cache_flush: false };
    let address = |ttl| Record { name: "desk.local".into(), data: Data::Address(IpAddr::from([192, 168, 1, 8])), ttl, cache_flush: false };
    c.update(1, address(120), now);
    c.update(1, address(0), now);
    c.update(1, srv(1), now);
    let later = now + Duration::from_secs(2);
    c.expire(later);
    c.update(1, srv(120), later);
    assert!(!c.devices()[0].can_scan());
    c.update(1, address(120), later);
    assert!(c.devices()[0].can_scan());
}

#[test]
fn a_cancel_seen_only_by_the_transport_stops_the_browse() {
    let pulse = std::cell::Cell::new(false);
    let mut rounds = 0;
    browse_with(
        Vec::new(),
        &|| pulse.replace(false),
        |_| panic!("published after cancellation"),
        |questions, stopped, routes, receive| {
            rounds += 1;
            routes(Vec::new(), BTreeSet::from([1]));
            pulse.set(true);
            assert!(stopped());
            assert!(stopped());
            receive(1, &answer(SERVICES[0], PTR, &wire_name(&format!("Desk.{}", SERVICES[0]))));
            Ok(sent_on(2, questions))
        },
    )
    .unwrap();
    assert_eq!(rounds, 1);
}

#[test]
fn only_empty_sends_retry_and_exhaustion_is_an_error() {
    for (recover, terminal, eligible, expected) in
        [(true, false, true, 2), (false, false, true, 4), (false, true, true, 1), (true, false, false, 2), (false, false, false, 4)]
    {
        let mut rounds = 0;
        let result = browse_with(
            Vec::new(),
            &|| false,
            |_| {},
            |questions, _, routes, _| {
                rounds += 1;
                routes(Vec::new(), if eligible || rounds > 1 { BTreeSet::from([1]) } else { BTreeSet::new() });
                if terminal {
                    return Err("receive failed".into());
                }
                if rounds > 1 && recover {
                    return Ok(sent_on(1, questions));
                }
                Ok(transport::Sent::new())
            },
        );
        assert_eq!(rounds, expected);
        assert_eq!(result.is_ok(), recover);
    }
}

#[test]
fn a_withdrawn_last_address_needs_a_fresh_record() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "desk.local", 80, &[]);
    let record = |ttl| Record { name: "desk.local".into(), data: Data::Address(IpAddr::from([192, 168, 1, 9])), ttl, cache_flush: false };
    let now = Instant::now();
    c.update(1, record(120), now);
    c.update(1, record(0), now);
    c.finish_browse(now, true);
    assert!(c.devices().iter().all(|d| d.addresses.is_empty()));
    c.update(1, record(120), now);
    assert!(!c.devices()[0].addresses.is_empty());
}

#[test]
fn shared_hostname_keeps_only_link_pinned_tls_routes() {
    let mut c = Catalog::default();
    let mut srv = vec![0, 0, 0, 0, 1, 187];
    srv.extend(wire_name("unit.local"));
    let ty = SERVICES[1];
    let full = format!("Office.{ty}");
    for link in [1, 2] {
        for packet in [
            answer(ty, PTR, &wire_name(&full)),
            answer(&full, SRV, &srv),
            answer(&full, TXT, &[0]),
            answer("unit.local", A, &[192, 168, 1, link as u8]),
        ] {
            for record in dns::records(&packet).unwrap() {
                c.update(link, record, Instant::now());
            }
        }
    }
    let rows = c.devices();
    for link in [1, 2] {
        let expected = format!("https://unit.local/eSCL#mdns-link={link}&mdns-ip=192.168.1.{link}");
        assert!(rows.iter().any(|d| d.addresses.contains(&expected)), "{rows:?}");
    }
}

#[test]
fn idle_ticks_only_invalidate_the_catalog_when_a_record_expires() {
    let mut c = Catalog::default();
    add_service(&mut c, SERVICES[0], "Desk", "unit.local", 80, &[]);
    let now = Instant::now();
    assert!(!c.expire(now));
    assert!(c.expire(now + Duration::from_secs(86400)));
}
