use proptest::prelude::*;

use super::*;

#[test]
fn namespaces_entities_cdata_and_failed_properties_stay_distinct() {
    let root = parse_multistatus(br#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:e="evil"><d:response><d:href>/a&amp;b&#x2f;c</d:href><d:propstat><d:prop><e:getetag>wrong</e:getetag></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat><d:propstat><d:prop><d:getetag>&quot;v1&quot;</d:getetag><c:calendar-data><![CDATA[BEGIN:VCALENDAR]]></c:calendar-data><c:comp name="VEVENT"/></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#).unwrap();
    let row = responses(&root).next().unwrap();
    assert_eq!(href(row).as_deref(), Some("/a&b/c"));
    let props: Vec<_> = properties(row).collect();
    assert_eq!(props.len(), 3);
    assert_eq!(props[0].name, "d:getetag");
    assert_eq!(props[0].text(), "\"v1\"");
    assert_eq!((props[1].name.as_str(), props[1].text().as_ref()), ("c:calendar-data", "BEGIN:VCALENDAR"));
    assert_eq!(props[2].attr("name"), Some("VEVENT"));
}

#[test]
fn any_prefix_and_the_default_namespace_read_the_same() {
    let a = parse_multistatus(b"<multistatus xmlns='DAV:' xmlns:C='urn:ietf:params:xml:ns:carddav'><response><href>/x</href><propstat><prop><C:address-data>v</C:address-data></prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>").unwrap();
    let b = parse_multistatus(b"<D:multistatus xmlns:D='DAV:'><D:response><D:href>/x</D:href><D:propstat><D:prop><address-data xmlns='urn:ietf:params:xml:ns:carddav'>v</address-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>").unwrap();
    assert_eq!(a, b);
    assert_eq!(properties(responses(&a).next().unwrap()).next().map(|p| p.name.as_str()), Some("card:address-data"));
    // Other namespaces never pass for these.
    let other = parse_multistatus(b"<multistatus xmlns='DAV:'><response><x:href xmlns:x='urn:other'>/x</x:href></response></multistatus>").unwrap();
    assert_eq!(href(responses(&other).next().unwrap()), None);
}

#[test]
fn statuses_are_read_strictly() {
    assert!(is_ok_status("HTTP/1.1 200 OK") && is_ok_status(" HTTP/2 200"));
    for bad in ["", "200", "HTTP/1.1 2000", "HTTP/1.1 404 Not Found", "OK 200", "http/1.1 200"] {
        assert!(!is_ok_status(bad), "{bad}");
    }
}

#[test]
fn dtd_unknown_entities_namespaces_and_incomplete_trees_fail_closed() {
    for text in [
        "<!DOCTYPE x [<!ENTITY a SYSTEM 'file:///not-read'>]><multistatus xmlns='DAV:'/>",
        "<!DOCTYPE multistatus><multistatus xmlns='DAV:'/>",
        "<multistatus xmlns='DAV:'>&unknown;</multistatus>",
        "<d:multistatus/>",
        "<multistatus xmlns='DAV:'><response>",
        "<multistatus xmlns='DAV:'><response></multistatus>",
        "<multistatus xmlns='DAV:'/><multistatus xmlns='DAV:'/>",
        "not XML<multistatus xmlns='DAV:'/>",
        "\u{a0}<multistatus xmlns='DAV:'/>",
        "<multistatus xmlns='wrong'/>",
        "<multistatus/>",
        "<multistatus xmlns='DAV:'>\0</multistatus>",
        "<multistatus xmlns='DAV:'>&#0;</multistatus>",
        "<multistatus xmlns='DAV:' name='&#0;'/>",
        "",
    ] {
        let tree = parse_multistatus(text.as_bytes());
        assert!(tree.is_err(), "{text}");
        // Streaming refuses each the same way.
        assert_eq!(streamed(text.as_bytes(), Limits::DEFAULT).err(), tree.err(), "{text}");
    }
    assert_eq!(parse_multistatus(&[0xff]), Err(Error::Characters));
    assert_eq!(streamed(&[0xff], Limits::DEFAULT), Err(Error::Characters));
    assert_eq!(parse_multistatus(b"<propfind xmlns='DAV:'/>"), Err(Error::NotMultistatus));
    assert_eq!(streamed(b"<propfind xmlns='DAV:'/>", Limits::DEFAULT), Err(Error::NotMultistatus));
    let big = vec![b' '; MAX_BYTES + 1];
    assert!(parse_multistatus(&big).is_err());
    assert!(matches!(streamed(&big, Limits::DEFAULT), Err(Error::Xml(ref e)) if e.is_limit()));
}

#[test]
fn depth_node_and_attribute_counts_are_bounded() {
    let deep = |levels: usize| format!("<multistatus xmlns='DAV:'>{}text{}</multistatus>", "<x>".repeat(levels), "</x>".repeat(levels));
    assert!(parse_multistatus(deep(MAX_DEPTH - 1).as_bytes()).is_ok());
    assert!(parse_multistatus(deep(MAX_DEPTH).as_bytes()).is_err());
    let many = format!("<multistatus xmlns='DAV:'>{}</multistatus>", "<response/>".repeat(MAX_NODES));
    assert!(parse_multistatus(many.as_bytes()).is_err());
    let attrs: String = (0..=MAX_ATTRS).map(|i| format!(" a{i}='x'")).collect();
    assert!(parse_multistatus(format!("<multistatus xmlns='DAV:'><response{attrs}/></multistatus>").as_bytes()).is_err());
}

/// The responses [`for_each_response`] hands out, or its error.
fn streamed(bytes: &[u8], limits: Limits) -> Result<Vec<El>, Error> {
    let mut out = Vec::new();
    for_each_response(bytes, limits, |response| {
        out.push(response);
        Ok::<_, Error>(())
    })?;
    Ok(out)
}

/// A synthetic Nextcloud answer to a `Depth: 1` `PROPFIND` of a photo folder, for the eight
/// properties craft-nextcloud (#54) asks for. The folder comes first, with the two a folder
/// lacks in a 404 propstat; then each file, with [`file_properties`].
fn nextcloud_listing(files: usize) -> String {
    let mut doc = String::from(
        r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns">"#,
    );
    doc.push_str("<d:response><d:href>/remote.php/dav/files/alice/Photos/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:getetag>&quot;6543a1b2c3d4e&quot;</d:getetag><d:getlastmodified>Tue, 01 Oct 2024 10:00:00 GMT</d:getlastmodified><oc:fileid>999</oc:fileid><oc:size>0</oc:size><nc:has-preview>false</nc:has-preview></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat><d:propstat><d:prop><d:getcontentlength/><d:getcontenttype/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response>");
    for i in 0..files {
        doc.push_str(&format!("<d:response><d:href>/remote.php/dav/files/alice/Photos/IMG_{i:05}.jpg</d:href><d:propstat><d:prop>"));
        for (name, text) in file_properties(i) {
            match text.as_str() {
                "" => doc.push_str(&format!("<{name}/>")),
                text => doc.push_str(&format!("<{name}>{}</{name}>", text.replace('"', "&quot;"))),
            }
        }
        doc.push_str("</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
    }
    doc.push_str("</d:multistatus>");
    doc
}

/// The properties of file `i` in [`nextcloud_listing`], in document order.
fn file_properties(i: usize) -> [(&'static str, String); 8] {
    let size = (2_000_000 + i).to_string();
    [
        ("d:resourcetype", String::new()),
        ("d:getcontentlength", size.clone()),
        ("d:getetag", format!("\"{:013x}\"", 0x5f2a_0000_0000 + i)),
        ("d:getlastmodified", "Tue, 01 Oct 2024 10:00:00 GMT".into()),
        ("d:getcontenttype", "image/jpeg".into()),
        ("oc:fileid", (1000 + i).to_string()),
        ("oc:size", size),
        ("nc:has-preview", "true".into()),
    ]
}

// 5,000 files is the listing the craft-nextcloud review (#54) names. At 22 nodes a file, a listing
// passes the default 100,000 nodes only beyond about 4,500 files, so this cannot be much smaller:
// a few tenths of a second in a debug build.
#[test]
fn a_listing_past_the_default_node_limit_reads_with_a_raised_one() {
    let doc = nextcloud_listing(5_000);
    let err = parse_multistatus(doc.as_bytes()).unwrap_err();
    assert!(matches!(err, Error::Xml(ref e) if e.is_limit()), "{err}");
    let limits = Limits { max_nodes: 10 * MAX_NODES, ..Limits::DEFAULT };
    let root = parse_multistatus_with_limits(doc.as_bytes(), limits).unwrap();
    let mut rows = responses(&root);
    let folder = rows.next().unwrap();
    assert_eq!(href(folder).as_deref(), Some("/remote.php/dav/files/alice/Photos/"));
    let found: Vec<_> = properties(folder).map(|p| p.name.as_str()).collect();
    assert_eq!(found, ["d:resourcetype", "d:getetag", "d:getlastmodified", "oc:fileid", "oc:size", "nc:has-preview"]);
    let mut files = 0;
    for (i, response) in rows.enumerate() {
        assert_eq!(href(response), Some(format!("/remote.php/dav/files/alice/Photos/IMG_{i:05}.jpg")));
        let props: Vec<_> = properties(response).map(|p| (p.name.as_str(), p.text().into_owned())).collect();
        assert_eq!(props, file_properties(i));
        files += 1;
    }
    assert_eq!(files, 5_000);
}

#[test]
fn raised_and_lowered_limits_are_still_enforced() {
    // A raised node limit needs a document past the default 100,000 nodes, a few tenths of a
    // second in a debug build. It reads at exactly its node count, and every node here is an
    // element, so the element limit is raised too; one node fewer refuses it.
    let many = format!("<multistatus xmlns='DAV:'>{}</multistatus>", "<response/>".repeat(MAX_NODES + 1));
    let nodes = MAX_NODES + 2;
    assert!(parse_multistatus_with_limits(many.as_bytes(), Limits { max_nodes: nodes, ..Limits::DEFAULT }).is_ok());
    let past = parse_multistatus_with_limits(many.as_bytes(), Limits { max_nodes: nodes - 1, ..Limits::DEFAULT });
    assert!(matches!(past, Err(Error::Xml(ref e)) if e.is_limit()), "{past:?}");

    // A raised byte limit lets a document past the default 16 MiB through to the UTF-8 check.
    let big = vec![0xff; MAX_BYTES + 1];
    assert!(matches!(parse_multistatus(&big), Err(Error::Xml(ref e)) if e.is_limit()));
    assert_eq!(parse_multistatus_with_limits(&big, Limits { max_bytes: big.len(), ..Limits::DEFAULT }), Err(Error::Characters));

    // Below the defaults each applies at its value: a document exactly at both reads, and one
    // byte or node fewer refuses it.
    let doc = b"<multistatus xmlns='DAV:'><response><href>/x</href></response></multistatus>";
    let exact = Limits { max_bytes: doc.len(), max_nodes: 4 };
    assert!(parse_multistatus_with_limits(doc, exact).is_ok());
    for limits in [Limits { max_bytes: doc.len() - 1, ..exact }, Limits { max_nodes: 3, ..exact }] {
        let result = parse_multistatus_with_limits(doc, limits);
        assert!(matches!(result, Err(Error::Xml(ref e)) if e.is_limit()), "{limits:?}: {result:?}");
    }
}

#[test]
fn a_listing_streams_within_a_node_limit_its_tree_exceeds() {
    // The node limit bounds each response, not the listing: about 2,200 nodes as a tree.
    let doc = nextcloud_listing(100);
    let limits = Limits { max_nodes: 100, ..Limits::DEFAULT };
    let tree = parse_multistatus_with_limits(doc.as_bytes(), limits);
    assert!(matches!(tree, Err(Error::Xml(ref e)) if e.is_limit()), "{tree:?}");
    let out = streamed(doc.as_bytes(), limits).unwrap();
    let root = parse_multistatus(doc.as_bytes()).unwrap();
    assert_eq!(out.len(), 101);
    assert_eq!(out, responses(&root).cloned().collect::<Vec<_>>());
    // A response is itself held to the limit (a file's is 22 nodes).
    let small = streamed(doc.as_bytes(), Limits { max_nodes: 10, ..Limits::DEFAULT });
    assert!(matches!(small, Err(Error::Xml(ref e)) if e.is_limit()), "{small:?}");
}

#[test]
fn a_streamed_response_reads_at_exactly_its_node_limit() {
    // Two nodes inside the response: the root and the `d:response` itself are not counted.
    let doc = b"<multistatus xmlns='DAV:'><response><href/><status/></response></multistatus>";
    let exact = streamed(doc, Limits { max_nodes: 2, ..Limits::DEFAULT });
    assert_eq!(exact.map(|out| out.len()), Ok(1));
    let past = streamed(doc, Limits { max_nodes: 1, ..Limits::DEFAULT });
    assert!(matches!(past, Err(Error::Xml(ref e)) if e.is_limit()), "{past:?}");
}

#[test]
fn the_attribute_total_bounds_a_streamed_document() {
    // Each response is far below the total; only the whole document reaches it.
    let attrs: String = (0..MAX_ATTRS).map(|i| format!(" a{i}=''")).collect();
    let listing =
        |responses: usize, rest: &str| format!("<multistatus xmlns='DAV:'>{}{rest}</multistatus>", format!("<response{attrs}/>").repeat(responses));
    let most = MAX_ATTRS_TOTAL / MAX_ATTRS;
    let exact = listing(most, "");
    assert!(parse_multistatus(exact.as_bytes()).is_ok());
    assert_eq!(streamed(exact.as_bytes(), Limits::DEFAULT).map(|out| out.len()), Ok(most));
    // One response more, or one attribute on what stays under the root, and both reads refuse it.
    for past in [listing(most + 1, ""), listing(most, "<sync-token a=''/>")] {
        let refused = Error::Xml(craft_xml::Error::TooManyAttrsTotal(MAX_ATTRS_TOTAL));
        assert_eq!(parse_multistatus(past.as_bytes()).err(), Some(refused.clone()));
        assert_eq!(streamed(past.as_bytes(), Limits::DEFAULT).err(), Some(refused));
    }
}

#[test]
fn only_the_responses_under_the_root_are_streamed() {
    let doc = "<d:multistatus xmlns:d='DAV:'>
  <d:response><d:href>/a</d:href></d:response>
  <d:sync-token>t</d:sync-token>
  <d:x><d:response><d:href>/nested</d:href></d:response></d:x>
  <d:response><d:href>/b</d:href></d:response>
</d:multistatus>";
    let mut hrefs = Vec::new();
    for_each_response(doc.as_bytes(), Limits::DEFAULT, |response| {
        hrefs.extend(href(&response));
        Ok::<_, Error>(())
    })
    .unwrap();
    assert_eq!(hrefs, ["/a", "/b"]);
}

#[test]
fn a_stream_refused_after_some_responses_is_an_error() {
    #[derive(Debug, PartialEq)]
    enum Caller {
        Dav(Error),
        Stop,
    }
    impl From<Error> for Caller {
        fn from(e: Error) -> Caller {
            Caller::Dav(e)
        }
    }
    let listing = nextcloud_listing(3);
    let unclosed = listing.replace("</d:multistatus>", "<d:response><d:href>");
    let result = for_each_response(unclosed.as_bytes(), Limits::DEFAULT, |_| Ok::<_, Caller>(()));
    assert!(matches!(result, Err(Caller::Dav(Error::Xml(_)))), "{result:?}");
    let other_root = listing.replace("d:multistatus", "d:propfind");
    assert_eq!(for_each_response(other_root.as_bytes(), Limits::DEFAULT, |_| Ok::<_, Caller>(())), Err(Caller::Dav(Error::NotMultistatus)));
    // An error from `each` stops the read.
    let mut calls = 0;
    let stopped = for_each_response(listing.as_bytes(), Limits::DEFAULT, |_| {
        calls += 1;
        Err(Caller::Stop)
    });
    assert_eq!((stopped, calls), (Err(Caller::Stop), 1));
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
        // Streaming refuses what the tree read refuses, and hands out what it finds.
        let tree = parse_multistatus(&bytes);
        prop_assert_eq!(streamed(&bytes, Limits::DEFAULT), tree.map(|root| responses(&root).cloned().collect::<Vec<_>>()));
    }

    #[test]
    fn mutated_documents_never_panic(cut in 0usize..400, at in 0usize..400, byte in any::<u8>()) {
        let mut doc = br#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/a</d:href><d:propstat><d:prop><d:getetag>"1"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#.to_vec();
        if let Some(b) = doc.get_mut(at) {
            *b = byte;
        }
        doc.truncate(cut.max(1));
        // The defaults, a node limit the first node passes or not, and no limit at all. Where the
        // document cannot reach the node limit, streaming gives what the tree read gives.
        for (max_bytes, max_nodes) in [(MAX_BYTES, MAX_NODES), (MAX_BYTES, 0), (MAX_BYTES, 1), (usize::MAX, usize::MAX)] {
            let limits = Limits { max_bytes, max_nodes };
            let tree = parse_multistatus_with_limits(&doc, limits);
            if let Ok(root) = &tree {
                for r in responses(root) {
                    let _ = (href(r), properties(r).count());
                }
            }
            let stream = streamed(&doc, limits);
            if max_nodes >= MAX_NODES {
                prop_assert_eq!(stream, tree.map(|root| responses(&root).cloned().collect::<Vec<_>>()));
            }
        }
    }
}
