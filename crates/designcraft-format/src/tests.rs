use super::*;
use serde_json::json;

#[test]
fn native_bundle_roundtrips_document_assets_and_preview() -> Result<(), Box<dyn std::error::Error>> {
    let document = json!({"title":"A page", "assets":{"7":{"mime":"image/png"}}});
    let image = [1u8, 2, 3, 4];
    let assets = [Asset { id: "7", mime: "image/png", data: &image }];
    let preview = b"preview png";
    let bytes = save(&document, "DesignCraft test", Some(preview), &assets, &[])?;

    assert!(is_designcraft(&bytes));
    assert!(starts_designcraft(&bytes[..bytes.len().min(80)]));
    let loaded = load::<Value>(&bytes)?;
    assert_eq!(loaded.document, document);
    assert_eq!(loaded.assets, [("7".to_owned(), image.to_vec())]);
    assert_eq!(read_preview(std::io::Cursor::new(&bytes)).as_deref(), Some(&preview[..]));
    Ok(())
}

#[test]
fn preview_reader_rejects_an_entry_over_its_declared_read_budget() -> Result<(), Box<dyn std::error::Error>> {
    let oversized = vec![0u8; usize::try_from(MAX_PREVIEW_BYTES + 1)?];
    let bytes = save(&json!({}), "DesignCraft test", Some(&oversized), &[], &[])?;
    assert_eq!(read_preview(std::io::Cursor::new(bytes)), None);
    Ok(())
}

#[test]
fn required_version_preserves_the_reader_capability_contract() {
    assert_eq!(required_version(&json!({"title":"plain"}), &[]), 2);
    assert_eq!(required_version(&json!({}), &[Asset { id: "1", mime: "application/postscript", data: b"%!PS-Adobe-3.0 EPSF-3.0" }]), 3);
    assert_eq!(required_version(&json!({"layerOptions":{}}), &[]), 4);
    assert_eq!(required_version(&json!({"pdfLayerOverride":true,"pdfHiddenLayers":[]}), &[]), 4);
    assert_eq!(required_version(&json!({"pdfLayerOverride":true,"pdfHiddenLayers":["guide"]}), &[]), 2);

    let mut nested = json!(null);
    for _ in 0..65 {
        nested = json!([nested]);
    }
    assert_eq!(required_version(&nested, &[]), 4);
}

#[test]
fn legacy_json_extracts_assets_and_applies_v1_migrations() -> Result<(), Box<dyn std::error::Error>> {
    let legacy = json!({
        "assetData":{"7":"AQID"},
        "frames":[{"id":8,"content":{"type":"text","options":{"vertical":true}}}],
        "stories":{"vertical":{"frames":[8]},"explicit":{"frames":[8],"vertical":false}},
        "styles":{"paragraph":[{"name":"Base"},{"name":"Child","basedOn":"Base","para":{"keepAllLines":false}}]},
        "paragraphs":[{"style":"Missing"}]
    });
    let loaded = load::<Value>(&serde_json::to_vec(&legacy)?)?;

    assert_eq!(loaded.assets, [("7".to_owned(), vec![1, 2, 3])]);
    assert_eq!(loaded.document.get("assetData"), None);
    assert_eq!(loaded.document["stories"]["vertical"]["vertical"], true);
    assert_eq!(loaded.document["stories"]["explicit"]["vertical"], false);
    assert_eq!(loaded.document["styles"]["paragraph"][0]["para"]["keepAllLines"], true);
    assert_eq!(loaded.document["styles"]["paragraph"][0]["para"]["dropCapAlignLeft"], false);
    assert_eq!(loaded.document["styles"]["paragraph"][1]["para"]["keepAllLines"], false);
    assert_eq!(loaded.document["paragraphs"][0]["para"]["keepAllLines"], true);
    Ok(())
}

#[test]
fn newer_metadata_precedes_malformed_document_json() -> Result<(), Box<dyn std::error::Error>> {
    // Without features, that covers version 6 as well.
    for (codec, version) in [(Codec::default(), 6), (Codec::default(), 7), (Codec::new(Feature::ALL), 7)] {
        let bytes = craft_document_bundle::write(b"{", version, "future", None, &[], &[], BUNDLE)?;
        assert!(matches!(codec.load::<Value>(&bytes), Err(Error::TooNew(found)) if found == u64::from(version)), "{version}");
    }
    assert!(matches!(load::<Value>(b"not a package"), Err(Error::NotOurs(_))));
    Ok(())
}

fn linked_doc() -> Value {
    json!({"assets":{"7":{"storage":"linked","mime":"image/png"},"8":{"mime":"image/png"}}})
}

#[test]
fn embedded_documents_keep_their_version() {
    assert_eq!(required_version(&json!({"assets":{"7":{"storage":"embedded"},"8":{}}}), &[]), 2);
}

#[test]
fn a_linked_asset_requires_version_five_and_old_readers_refuse_it() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(required_version(&linked_doc(), &[]), 5);
    let bytes = save(&linked_doc(), "t", None, &[], &[])?;
    assert_eq!(craft_document_bundle::read(&bytes, 4, BUNDLE), Err(craft_document_bundle::Error::TooNew(5)));
    let loaded = load::<Value>(&bytes)?;
    assert_eq!(loaded.document, linked_doc());
    assert!(loaded.assets.is_empty());
    Ok(())
}

#[test]
fn proxies_round_trip_and_unknown_or_oversized_ones_are_skipped() -> Result<(), Box<dyn std::error::Error>> {
    let big = vec![0u8; usize::try_from(craft_document_bundle::PROXY_LIMIT)? + 1];
    let proxies = [
        Asset { id: "7", mime: "image/jpeg", data: b"jpeg" },
        Asset { id: "8", mime: "image/png", data: &big },
        Asset { id: "99", mime: "image/png", data: b"unknown" },
    ];
    let bytes = save(&linked_doc(), "t", None, &[], &proxies)?;
    assert_eq!(load::<Value>(&bytes)?.proxies, [("7".to_owned(), b"jpeg".to_vec())]);
    Ok(())
}

#[test]
fn proxy_paths_must_be_exactly_proxies_id_ext() -> Result<(), Box<dyn std::error::Error>> {
    let proxies = [
        Asset { id: "../x", mime: "image/png", data: b"a" },
        Asset { id: "a/b", mime: "image/png", data: b"b" },
        Asset { id: "7/8", mime: "image/png", data: b"c" },
    ];
    let bytes = save(&linked_doc(), "t", None, &[], &proxies)?;
    assert!(load::<Value>(&bytes)?.proxies.is_empty());
    Ok(())
}

#[test]
fn write_to_stops_when_the_writer_fails() {
    struct Failing {
        inner: Cursor<Vec<u8>>,
        budget: usize,
        failed: bool,
        calls_after_failure: std::rc::Rc<std::cell::Cell<u32>>,
    }
    impl Write for Failing {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.failed {
                self.calls_after_failure.set(self.calls_after_failure.get() + 1);
            }
            if self.budget < buf.len() {
                self.failed = true;
                return Err(std::io::Error::other("cancelled"));
            }
            self.budget -= buf.len();
            self.inner.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if self.failed {
                self.calls_after_failure.set(self.calls_after_failure.get() + 1);
            }
            self.inner.flush()
        }
    }
    impl Seek for Failing {
        fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
            if self.failed {
                self.calls_after_failure.set(self.calls_after_failure.get() + 1);
            }
            self.inner.seek(pos)
        }
    }
    let data = vec![1u8; 4096];
    let assets = [Asset { id: "8", mime: "image/png", data: &data }];
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let out = Failing { inner: Cursor::new(Vec::new()), budget: 1024, failed: false, calls_after_failure: calls.clone() };
    let result = write_to(out, &linked_doc(), "t", None, &assets, &[]);
    assert_eq!(calls.get(), 0, "no write, flush or seek reaches the writer after it failed");
    assert!(matches!(result, Err(Error::Io(message)) if message.contains("cancelled")));
}

#[test]
fn bytes_supplied_for_a_linked_asset_are_not_written() -> Result<(), Box<dyn std::error::Error>> {
    let assets = [Asset { id: "7", mime: "image/png", data: b"linked bytes" }, Asset { id: "8", mime: "image/png", data: b"kept" }];
    let bytes = save(&linked_doc(), "t", None, &assets, &[])?;
    assert_eq!(load::<Value>(&bytes)?.assets, [("8".to_owned(), b"kept".to_vec())]);
    Ok(())
}

#[test]
fn preview_uses_the_strict_signature_path_without_losing_cursor_independence() -> Result<(), Box<dyn std::error::Error>> {
    struct Counted {
        cursor: std::io::Cursor<Vec<u8>>,
        bytes_read: usize,
    }
    impl std::io::Read for Counted {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.cursor.read(out)?;
            self.bytes_read += n;
            Ok(n)
        }
    }
    impl std::io::Seek for Counted {
        fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
            self.cursor.seek(position)
        }
    }
    let mut non_zip = Counted { cursor: std::io::Cursor::new(vec![0x42; 1 << 20]), bytes_read: 0 };
    non_zip.cursor.set_position(100);
    assert_eq!(read_preview(&mut non_zip), None);
    assert!(non_zip.bytes_read <= 4);

    let bytes = save(&json!({}), "DesignCraft test", Some(b"png"), &[], &[])?;
    let mut cursor = std::io::Cursor::new(&bytes);
    cursor.set_position(bytes.len() as u64);
    assert_eq!(read_preview(cursor), Some(b"png".to_vec()));
    let mut prefixed = b"MZsynthetic-prefix".to_vec();
    prefixed.extend(bytes);
    assert_eq!(craft_document_bundle::read_preview_from(std::io::Cursor::new(&prefixed), PREVIEW), Some(b"png".to_vec()));
    assert_eq!(read_preview(std::io::Cursor::new(prefixed)), None);
    Ok(())
}

/// For each feature, a document that uses it and nothing else that needs version 6.
fn feature_documents() -> Vec<(Feature, Value)> {
    let story = |key: &str, value: Value| json!({"stories":{"4":{"text":"x", key: value}}});
    let anchored = |position: Value| story("objects", json!([{"item":{"id":7,"content":{"type":"none"}},"position":position}]));
    let placeholder = |objects: Value| {
        json!({
            "dataMerge":{"placeholders":[{"id":1,"field":"Photo","anchor":{"kind":"item","id":7}}]},
            "stories":{"4":{"tables":{"2":{"cells":[{"story":{"objects":objects}}]}}}}
        })
    };
    let lab = json!({"model":"lab","l":54.0,"a":-12.5,"b":30.0});
    vec![
        (Feature::LabColor, json!({"swatches":[{"name":"Sea","value":{"kind":"color","color":lab}}]})),
        (Feature::MixedInk, json!({"swatches":[{"name":"Mix","mixed":{"parts":[{"percent":40.0}]}}]})),
        (Feature::MixedInkGroup, json!({"mixedInkGroups":[{"name":"Tints"}]})),
        (Feature::AnchoredAlignment, anchored(json!({"kind":"aboveLine","align":"towardsSpine"}))),
        (Feature::AnchoredAlignment, anchored(json!({"kind":"aboveLine","align":"awayFromSpine"}))),
        (Feature::AnchoredAlignment, anchored(json!({"kind":"aboveLine","align":"textAlign"}))),
        (Feature::AnchoredPositionLock, story("objects", json!([{"item":{"id":7},"preventManualPositioning":true}]))),
        (Feature::RadioButton, json!({"spreads":[{"items":[{"id":7,"formField":{"name":"Size","kind":"radioButton"}}]}]})),
        (Feature::StructureText, json!({"xml":{"elements":{"3":{"tag":"note","content":{"kind":"text","text":"Imported"}}}}})),
        (Feature::AnchoredPlaceholder, placeholder(json!([{"item":{"id":7,"content":{"type":"none"}}}]))),
        (
            Feature::AnchoredPlaceholder,
            placeholder(json!([{"item":{"id":6,"content":{"type":"group","items":[{"id":7,"content":{"type":"none"}}]}}}])),
        ),
        (Feature::FixedEndnoteNumber, story("endnotes", json!([{"id":1},{"id":2,"fixedNumber":7}]))),
        (Feature::EndnotesRestartByStory, json!({"endnoteOptions":{"numbering":"restartEveryStory"}})),
        (Feature::EndnoteFramesByStory, json!({"endnoteFramesByStory":{"4":9}})),
        (Feature::BookEndnotes, json!({"bookEndnotes":{"start":12}})),
        (Feature::CrossReferenceStyle, json!({"xrefFormats":[{"name":"Page","definition":"<pageNum />","characterStyle":"Emphasis"}]})),
        (Feature::CrossReferenceStyle, json!({"xrefFormats":[{"name":"Page","definition":"<cs name=\"Emphasis\"><pageNum /></cs>"}]})),
        (Feature::CrossReferenceStyle, json!({"xrefFormats":[{"name":"Page","definition":"p. < cs\nname=\"Emphasis\"><pageNum /></cs>"}]})),
        (Feature::RepeatedNestedStyle, json!({"styles":{"paragraph":[{"para":{"nestedStyles":[{"style":"Bold"},{"repeat":true,"count":1}]}}]}})),
        (Feature::RepeatedNestedStyle, json!({"styles":{"paragraph":[{"para":{"nestedLineStyles":[{"style":"Bold"},{"repeat":true,"lines":1}]}}]}})),
        (Feature::LegacyFirstBaseline, json!({"settings":{"legacyFirstBaseline":true}})),
    ]
}

#[test]
fn a_document_with_a_newer_feature_opens_only_where_that_feature_is_supported() -> Result<(), Box<dyn std::error::Error>> {
    let mut covered = HashSet::new();
    for (feature, document) in feature_documents() {
        covered.insert(feature);
        assert_eq!(features_in(&document), [feature], "{document}");
        let bytes = Codec::new(&[feature]).save(&document, "test", None, &[], &[])?;

        // An application from before version 6 says that the file is newer.
        assert_eq!(craft_document_bundle::read(&bytes, 5, BUNDLE).err(), Some(craft_document_bundle::Error::TooNew(6)), "{document}");
        assert!(matches!(load::<Value>(&bytes), Err(Error::TooNew(6))), "{document}");
        let others: Vec<Feature> = Feature::ALL.iter().copied().filter(|other| *other != feature).collect();
        assert!(matches!(Codec::new(&others).load::<Value>(&bytes), Err(Error::TooNew(6))), "{document}");
        assert_eq!(Codec::new(&[feature]).load::<Value>(&bytes)?.document, document);

        // To an application without the feature, the same data is its own and stays as it was.
        let plain = Codec::new(&others).save(&document, "test", None, &[], &[])?;
        assert_eq!(craft_document_bundle::read(&plain, VERSION, BUNDLE).map(|package| package.version), Ok(2), "{document}");
        assert_eq!(load::<Value>(&plain)?.document, document);
    }
    assert_eq!(covered.len(), Feature::ALL.len(), "every feature has a document above");
    Ok(())
}

#[test]
fn a_document_that_only_resembles_a_newer_feature_keeps_its_version() {
    let plain = [
        // Spine alignment of a paragraph, and the alignments an above-line object has always had.
        json!({"paras":[{"attrs":{"align":"towardsSpine"}}]}),
        json!({"objects":[{"item":{"id":7},"position":{"kind":"aboveLine","align":"center"},"preventManualPositioning":false}]}),
        // Script labels are the user's own keys and text.
        json!({"labels":{"model":"lab","mixed":"yes","preventManualPositioning":"true","formField":"radioButton"}}),
        // A placeholder on an object that stands on the page, beside an anchored object.
        json!({
            "dataMerge":{"placeholders":[{"anchor":{"kind":"item","id":7}},{"anchor":{"kind":"text","story":4}}]},
            "spreads":[{"items":[{"id":7,"content":{"type":"none"}}]}],
            "stories":{"4":{"objects":[{"item":{"id":8,"content":{"type":"none"}}}]}}
        }),
        json!({"hyperlinks":[{"source":{"kind":"text","story":4}}],"xml":{"elements":{"3":{"tag":"P","content":{"kind":"story","story":4}}}}}),
        // Settings of a preset are free-form, and an object without a tag is no structure element.
        json!({"presets":{"export":[{"name":"Draft","settings":{"mixed":{"a":1}}}]},"note":{"content":{"kind":"text","text":"x"}}}),
        // The id of a placeholder's object, on something anchored that is no page item.
        json!({
            "dataMerge":{"placeholders":[{"anchor":{"kind":"item","id":7}}]},
            "stories":{"4":{"objects":[{"id":7,"item":{"id":8,"content":{"type":"none"}}}]}}
        }),
        json!({"endnoteOptions":{"numbering":"restartEverySection"}}),
        json!({"mixedInkGroups":[],"endnoteFramesByStory":{},"bookEndnotes":null,"endnoteOptions":{"numbering":"continuous"}}),
        json!({"xrefFormats":[{"definition":"<csv name=\"x\"> <cs> <cs/> <cs /> name </cs> p. <pageNum />","characterStyle":""},{"definition":"<pageNum />","characterStyle":"[None]"}]}),
        json!({"endnotes":[{"id":1,"fixedNumber":null}]}),
        // The `notes` of a story are its footnotes.
        json!({"stories":{"4":{"notes":[{"id":1,"fixedNumber":7}]}}}),
        json!({"nestedStyles":[{"style":"Bold","repeat":false}],"settings":{"legacyFirstBaseline":false}}),
    ];
    for document in plain {
        assert_eq!(features_in(&document), [], "{document}");
        assert_eq!(Codec::new(Feature::ALL).required_version(&document, &[]), 2, "{document}");
    }
}

#[test]
fn a_document_lists_every_feature_it_uses() -> Result<(), Box<dyn std::error::Error>> {
    // A book's collected endnotes keep the numbers their documents fixed.
    let notes = json!([{"id":1,"fixedNumber":7}]);
    let document = json!({"bookEndnotes":{"section":{"sources":[{"notes":notes}]}},"mixedInkGroups":[{"name":"Tints"}]});
    let used = [Feature::MixedInkGroup, Feature::FixedEndnoteNumber, Feature::BookEndnotes];
    assert_eq!(features_in(&document), used);

    let bytes = Codec::new(Feature::ALL).save(&document, "test", None, &[], &[])?;
    let stored = craft_document_bundle::read(&bytes, VERSION, BUNDLE).map_err(Error::from)?.document;
    assert_eq!(stored["requiredFeatures"], json!(["mixedInkGroup", "fixedEndnoteNumber", "bookEndnotes"]));
    assert_eq!(Codec::new(&used).load::<Value>(&bytes)?.document, document);
    for missing in used {
        let others: Vec<Feature> = used.into_iter().filter(|feature| *feature != missing).collect();
        assert!(matches!(Codec::new(&others).load::<Value>(&bytes), Err(Error::TooNew(6))), "{missing:?}");
    }
    Ok(())
}

#[test]
fn a_document_that_cannot_hold_the_feature_list_is_not_saved() {
    let document = json!([{"model":"lab","l":1,"a":2,"b":3}]);
    assert!(matches!(Codec::new(&[Feature::LabColor]).save(&document, "test", None, &[], &[]), Err(Error::Unsaveable(_))));
}

#[test]
fn a_document_keeps_its_own_key_of_the_feature_list_below_version_six_only() -> Result<(), Box<dyn std::error::Error>> {
    let document = json!({"requiredFeatures":["mine"]});
    assert_eq!(load::<Value>(&save(&document, "test", None, &[], &[])?)?.document, document);
    assert_eq!(load::<Value>(&serde_json::to_vec(&document)?)?.document, document);

    // In version 6 the key holds the list, whatever the document had there.
    let codec = Codec::new(&[Feature::BookEndnotes]);
    let bytes = codec.save(&json!({"requiredFeatures":["mine"],"bookEndnotes":{"start":1}}), "test", None, &[], &[])?;
    assert_eq!(codec.load::<Value>(&bytes)?.document, json!({"bookEndnotes":{"start":1}}));
    Ok(())
}

#[test]
fn the_names_stored_in_files_do_not_change() {
    let names: Vec<&str> = Feature::ALL.iter().map(|feature| feature.name()).collect();
    let stored = [
        "labColor",
        "mixedInk",
        "mixedInkGroup",
        "anchoredAlignment",
        "anchoredPositionLock",
        "radioButton",
        "structureText",
        "anchoredPlaceholder",
        "fixedEndnoteNumber",
        "endnotesRestartByStory",
        "endnoteFramesByStory",
        "bookEndnotes",
        "crossReferenceStyle",
        "repeatedNestedStyle",
        "legacyFirstBaseline",
    ];
    assert_eq!(names, stored);
}

#[test]
fn a_feature_is_found_however_deep_or_late_it_is() {
    let lab = || json!({"model":"lab","l":1,"a":2,"b":3});
    let mut deep = lab();
    for _ in 0..100 {
        deep = json!([deep]);
    }
    assert_eq!(features_in(&deep), [Feature::LabColor]);
    let mut wide = vec![Value::Null; 1_000_001];
    wide[0] = lab();
    assert_eq!(features_in(&json!(wide)), [Feature::LabColor]);
    wide.reverse();
    assert_eq!(features_in(&json!(wide)), [Feature::LabColor]);
}

#[test]
fn a_version_six_file_that_needs_something_unknown_is_refused_as_newer() -> Result<(), Box<dyn std::error::Error>> {
    let documents = [
        json!({"title":"no list"}),
        json!({"requiredFeatures":[]}),
        json!({"requiredFeatures":["labColor","fromTheFuture"]}),
        json!({"requiredFeatures":"labColor"}),
        json!({"requiredFeatures":[1]}),
    ];
    for document in documents {
        let bytes = craft_document_bundle::write(&serde_json::to_vec(&document)?, 6, "future", None, &[], &[], BUNDLE)?;
        assert!(matches!(Codec::new(Feature::ALL).load::<Value>(&bytes), Err(Error::TooNew(6))), "{document}");
    }
    Ok(())
}

#[test]
fn a_document_with_a_newer_feature_and_a_linked_asset_needs_version_six() {
    let mut document = linked_doc();
    document["bookEndnotes"] = json!({"start":1});
    assert_eq!(Codec::new(&[Feature::BookEndnotes]).required_version(&document, &[]), 6);
}
