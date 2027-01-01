use super::{MediaCatalog, catalog_queue, lpoptions_media, parse_ppd_media, scheduler_server};
use craft_ui::testing::trial;

#[trial]
fn lpstat_authority_preserves_the_port_on_ipv6_schedulers() {
    for output in ["fe80::1234%lan0:8631\n", "[fe80::1234%lan0]:8631\n"] {
        let scheduler = scheduler_server(output).unwrap();
        assert_eq!(scheduler.authority(), "[fe80::1234%25lan0]:8631");
    }
    assert!(scheduler_server("fe80::1234:bad-port").is_none());
    assert!(scheduler_server("alpha.example.invalid:631\nbeta.example.invalid:631").is_none());
}

#[trial]
fn ppd_media_preserves_the_driver_keys_dimensions_and_labels() {
    let catalog = parse_ppd_media(
        r#"
*DefaultPageSize: VendorCard
*PageSize VendorCard/Carte photo: "driver code"
*PaperDimension VendorCard: "140.5 216"
*PaperDimension VendorCard: "144 216"
*PaperDimension SameDimensions/Other tray: "140.5 216"
*PaperDimension Broken: "612 junk"
*VariablePaperSize: True
*ParamCustomPageSize Width: 1 points 57 1200
*ParamCustomPageSize Height: 2 points 80 5000
"#,
    );
    assert_eq!(catalog.default.as_deref(), Some("VendorCard"));
    let [card, alternate] = catalog.sizes.as_slice() else { panic!("expected both driver choices") };
    assert_eq!(card.label, "Carte photo");
    assert_eq!(alternate.label, "Other tray");
    assert_eq!((card.width, card.height), (alternate.width, alternate.height));
    assert!(card.width < 144.0, "the first dimension offered for one keyword wins");
    let [custom] = catalog.custom_ranges.as_slice() else { panic!("expected one custom range") };
    let media = custom.lp_media(card.width, card.height).unwrap();
    let args = crate::lp_args(&crate::Job { options: vec![("media".into(), media)], ..Default::default() });
    assert!(args.windows(2).any(|pair| pair == ["-o", "media=Custom.140.5x216"]));
    assert!(custom.lp_media(custom.max_width, custom.max_height).is_some());
    assert!(custom.lp_media(custom.min_width - 1.0, custom.min_height).is_none());
    assert!(custom.lp_media(f64::NAN, custom.min_height).is_none());
}

#[trial]
fn codes_in_a_paper_name_are_read() {
    let catalog = parse_ppd_media(
        "*PageSize Letter/Letter (8<2E>5<22> x 11<22>): \"\"\n*PaperDimension Letter/Letter (8<2E>5<22> x 11<22>): \"612 792\"\n\
         *PageSize A5/Tama<F1>o A5: \"\"\n*PaperDimension A5: \"420 595\"\n",
    );
    assert_eq!(catalog.sizes.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Letter (8.5\" x 11\")", "Tamaño A5"]);

    let catalog = parse_ppd_media(
        "*PageSize photo<32>: \"\"\n*PaperDimension Photo<32>: \"288 432\"\n\
         *PageSize card/<20>: \"\"\n*PaperDimension Card: \"360 504\"\n",
    );
    assert_eq!(catalog.sizes.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["photo<32>", "Card"]);
}

#[trial]
fn lpoptions_only_keeps_page_choices_with_reliable_sizes() {
    let mut catalog = MediaCatalog::default();
    let default = lpoptions_media(
        "InputSlot/Tray: *Lower Upper\nPageSize/Media Size: *Letter B5 ISOB5 iso_a4_210x297mm Custom.63x90mm Custom.WIDTHxHEIGHT Unknown\n",
        &mut catalog,
    );
    catalog.set_default(default);
    assert_eq!(catalog.default.as_deref(), Some("Letter"));
    let [letter, jis, iso, a4, custom] = catalog.sizes.as_slice() else { panic!("expected the choices whose size is known") };
    assert!(jis.width > iso.width, "JIS and ISO B5 have different dimensions");
    assert!(custom.width < a4.width && a4.width < letter.width);
    assert!(catalog.custom_ranges.is_empty(), "a placeholder does not advertise any bounds");
}

#[trial]
fn choices_from_the_same_queue_survive_partial_media_listings() {
    let mut catalog = parse_ppd_media("*PaperDimension Letter/Office stock: \"610 790\"");
    let default = lpoptions_media("PageSize: Letter *Custom.144x216", &mut catalog);
    catalog.set_default(default);
    let [letter, card] = catalog.sizes.as_slice() else { panic!("both driver and user forms should be listed") };
    assert_eq!((letter.label.as_str(), letter.width, letter.height), ("Office stock", 610.0, 790.0));
    assert_eq!(catalog.default.as_deref(), Some(card.key.as_str()));

    // A driverless queue lists a basic form through lpoptions and an extra form over IPP.
    let mut catalog = MediaCatalog::default();
    lpoptions_media("PageSize: Letter", &mut catalog);
    let mut ipp = MediaCatalog::default();
    ipp.add("LETTER", "Letter", (612.0, 792.0));
    ipp.add("oe_card_4x6in", "Card", (288.0, 432.0));
    ipp.set_default(Some("oe_card_4x6in"));
    catalog.include_ipp(ipp);
    assert_eq!(catalog.sizes.iter().map(|size| size.key.as_str()).collect::<Vec<_>>(), ["Letter", "oe_card_4x6in"]);
    assert_eq!(catalog.default.as_deref(), Some("oe_card_4x6in"));
}

#[trial]
fn legacy_japanese_media_keep_the_driver_keyword_and_physical_size() {
    let mut catalog = MediaCatalog::default();
    lpoptions_media("PageSize: B5(ISO) B5(JIS) B6JIS JapaneseDoublePostcard JapaneseEnvelope#3 Kaku#2 Yonroku-Ban Unknown", &mut catalog);
    let mm = |points: f64| (points / super::POINTS_PER_MM).round() as u32;
    let sizes: Vec<_> = catalog.sizes.iter().map(|p| (p.key.as_str(), mm(p.width), mm(p.height))).collect();
    assert_eq!(
        sizes,
        [
            ("B5(ISO)", 176, 250),
            ("B5(JIS)", 182, 257),
            ("B6JIS", 128, 182),
            ("JapaneseDoublePostcard", 148, 200),
            ("JapaneseEnvelope#3", 120, 235),
            ("Kaku#2", 240, 332),
            ("Yonroku-Ban", 127, 188),
        ]
    );
}

#[trial]
fn instance_uses_its_base_queue_for_driver_media() {
    assert_eq!(catalog_queue("Office"), Some("Office"));
    assert_eq!(catalog_queue("Office/Labels"), Some("Office"));
    for invalid in ["", "-Office", "Office/", "/Labels", "Office/../Labels", "Office/..", "Office/A/B", "Office/bad name", "Office/bad\\name"] {
        assert_eq!(catalog_queue(invalid), None, "{invalid:?}");
    }
}
