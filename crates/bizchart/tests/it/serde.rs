//! `ChartSpec` JSON: round trip, field names, defaults and the version check.

use crate::common::*;
use craft_bizchart::{
    BlockLayout, CategoryNames, ChartSpec, Decoration, ExtraRow, Kind, LabelOptions, LinkRecord, LinkSource, SPEC_VERSION, SegmentOrder,
    SeriesLabelPlacement, SeriesNames, StyleRef,
};
use serde_json::json;

fn full_spec() -> ChartSpec {
    let mut s = spec(Kind::PercentBar, fixture_3x3());
    s.data.series[1].values[0] = None;
    s.decorations = vec![
        Decoration::TotalLabels,
        Decoration::Connectors,
        Decoration::DifferenceArrow { from: 0, to: 2 },
        Decoration::CagrLabel { from: 1, to: 2 },
    ];
    s.labels = LabelOptions {
        segments: false,
        decimals: 2,
        percent: false,
        hide_zero: false,
        series_labels: SeriesLabelPlacement::Beside,
        ..LabelOptions::default()
    };
    s.style = StyleRef { series_slots: vec![2, 4, 6], label_size: Some(14.0), ..StyleRef::default() };
    s.link = Some(LinkRecord {
        source: LinkSource::Workbook {
            path: "../data/sales.xlsx".into(),
            sheet: "Q3".into(),
            range: Some("A1:D4".into()),
            name: None,
            transposed: false,
            layout: BlockLayout::default(),
        },
        values_hash: "00ff".into(),
        updated: "2026-11-14T10:00:00Z".into(),
        auto: true,
        link_id: None,
    });
    s.name = Some("Revenue by region".into());
    s
}

#[test]
fn round_trips() {
    let s = full_spec();
    let text = serde_json::to_string(&s).unwrap();
    let back: ChartSpec = serde_json::from_str(&text).unwrap();
    assert_eq!(back, s);
    // Pretty output, and a dataroom link, round-trip too.
    let mut s = s;
    s.link.as_mut().unwrap().source = LinkSource::Dataroom {
        file_id: "f-123".into(),
        sheet: "Sheet1".into(),
        range: None,
        name: Some("Revenue".into()),
        transposed: false,
        layout: BlockLayout::default(),
    };
    let text = serde_json::to_string_pretty(&s).unwrap();
    assert_eq!(serde_json::from_str::<ChartSpec>(&text).unwrap(), s);
    // Every fixture as well.
    for kind in Kind::ALL {
        let s = with_totals(spec(kind, fixture_9x4()));
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<ChartSpec>(&text).unwrap(), s, "{kind:?}");
    }
}

#[test]
fn json_field_names_are_camel_case() {
    let mut s = full_spec();
    s.link.as_mut().unwrap().source =
        LinkSource::Dataroom { file_id: "f-1".into(), sheet: "S".into(), range: None, name: None, transposed: false, layout: BlockLayout::default() };
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["v"], 1);
    assert_eq!(v["kind"], "percentBar");
    assert_eq!(v["data"]["series"][1]["values"][0], serde_json::Value::Null);
    assert_eq!(v["decorations"][0], json!({"type": "totalLabels"}));
    assert_eq!(v["decorations"][2], json!({"type": "differenceArrow", "from": 0, "to": 2}));
    assert_eq!(v["decorations"][3], json!({"type": "cagrLabel", "from": 1, "to": 2}));
    assert_eq!(
        v["labels"],
        json!({
            "segments": false,
            "decimals": 2,
            "percent": false,
            "hideZero": false,
            "seriesLabels": "beside"
        })
    );
    assert_eq!(v["style"], json!({"seriesSlots": [2, 4, 6], "labelSize": 14.0}));
    // No label size: the key is left out, and reads back as `None`.
    let plain = serde_json::to_value(spec(Kind::StackedBar, fixture_3x3())).unwrap();
    assert_eq!(plain["style"], json!({"seriesSlots": []}));
    let s: ChartSpec = serde_json::from_value(plain).unwrap();
    assert_eq!(s.style.label_size, None);
    assert_eq!(v["link"]["valuesHash"], "00ff");
    assert_eq!(v["link"]["source"]["type"], "dataroom");
    assert_eq!(v["link"]["source"]["fileId"], "f-1");
    assert_eq!(v["name"], "Revenue by region");
    let kinds: Vec<String> = Kind::ALL.iter().map(|k| serde_json::to_value(k).unwrap().as_str().unwrap().to_owned()).collect();
    assert_eq!(&kinds[..6], ["stackedColumn", "stackedBar", "percentColumn", "percentBar", "clusteredColumn", "clusteredBar"]);
}

#[test]
fn missing_fields_take_their_defaults() {
    let minimal = |kind: &str| {
        json!({
            "v": 1,
            "kind": kind,
            "data": {"categories": ["A"], "series": [{"name": "S", "values": [1.5]}]}
        })
    };
    let s: ChartSpec = serde_json::from_value(minimal("stackedColumn")).unwrap();
    assert_eq!(s, spec(Kind::StackedColumn, s.data.clone()));
    assert_eq!(
        s.labels,
        LabelOptions {
            segments: true,
            decimals: 0,
            percent: false,
            hide_zero: true,
            series_labels: SeriesLabelPlacement::Legend,
            ..LabelOptions::default()
        }
    );
    assert!(s.decorations.is_empty() && s.link.is_none() && s.name.is_none());
    assert_eq!(s.style, StyleRef::default());

    // percent defaults to true for the 100% kinds, whether labels is absent or partial.
    for kind in ["percentColumn", "percentBar"] {
        let s: ChartSpec = serde_json::from_value(minimal(kind)).unwrap();
        assert!(s.labels.percent, "{kind}");
        let mut j = minimal(kind);
        j["labels"] = json!({"decimals": 1});
        let s: ChartSpec = serde_json::from_value(j).unwrap();
        assert_eq!(s.labels, LabelOptions { segments: true, decimals: 1, percent: true, hide_zero: true, ..LabelOptions::default() });
        let mut j = minimal(kind);
        j["labels"] = json!({"percent": false});
        assert!(!serde_json::from_value::<ChartSpec>(j).unwrap().labels.percent);
    }

    // LabelOptions alone uses its kind-blind Default.
    assert_eq!(serde_json::from_value::<LabelOptions>(json!({})).unwrap(), LabelOptions::default());
    assert!(LabelOptions::for_kind(Kind::PercentColumn).percent);
    assert!(!LabelOptions::for_kind(Kind::ClusteredBar).percent);
}

#[test]
fn segment_order_defaults_to_sheet_and_is_written_only_when_reversed() {
    let old = json!({
        "v": 1,
        "kind": "stackedColumn",
        "data": {"categories": ["A"], "series": [{"name": "S", "values": [1.5]}]}
    });
    // A spec saved before the field existed reads in sheet order, with nothing unknown.
    let s: ChartSpec = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(s.segment_order, SegmentOrder::Sheet);
    assert!(s.unknown_keys().is_empty());
    // The default is left out, so such a spec saves as it was read.
    assert_eq!(serde_json::to_value(&s).unwrap().get("segmentOrder"), None);
    // Reversed is written, and reads back.
    let mut s = s;
    s.segment_order = SegmentOrder::Reverse;
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["segmentOrder"], "reverse");
    assert_eq!(serde_json::from_value::<ChartSpec>(v).unwrap(), s);
    let mut j = old;
    j["segmentOrder"] = json!("sheet");
    let s: ChartSpec = serde_json::from_value(j).unwrap();
    assert_eq!(s.segment_order, SegmentOrder::Sheet);
    assert!(s.unknown_keys().is_empty());
}

#[test]
fn sum_to_total_defaults_to_false_and_is_written_only_when_set() {
    let old = json!({
        "v": 1,
        "kind": "percentColumn",
        "data": {"categories": ["A"], "series": [{"name": "S", "values": [1.5]}]},
        "labels": {"decimals": 1}
    });
    let s: ChartSpec = serde_json::from_value(old).unwrap();
    assert!(!s.labels.sum_to_total);
    assert!(s.unknown_keys().is_empty());
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["labels"].get("sumToTotal"), None);
    let mut s = s;
    s.labels.sum_to_total = true;
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["labels"]["sumToTotal"], true);
    assert_eq!(serde_json::from_value::<ChartSpec>(v).unwrap(), s);
    assert!(serde_json::from_value::<LabelOptions>(json!({"sumToTotal": true})).unwrap().sum_to_total);
}

#[test]
fn version_2_is_rejected_with_a_clear_error() {
    let mut j = serde_json::to_value(spec(Kind::StackedColumn, fixture_3x3())).unwrap();
    j["v"] = json!(2);
    let e = serde_json::from_value::<ChartSpec>(j.clone()).unwrap_err().to_string();
    assert!(e.contains("unsupported ChartSpec version 2"), "{e}");
    assert!(e.contains(&format!("reads version {SPEC_VERSION}")), "{e}");
    let e = serde_json::from_str::<ChartSpec>(&j.to_string()).unwrap_err().to_string();
    assert!(e.contains("unsupported ChartSpec version 2"), "{e}");
    // Missing or malformed versions are rejected too.
    j.as_object_mut().unwrap().remove("v");
    assert!(serde_json::from_value::<ChartSpec>(j.clone()).is_err());
    j["v"] = json!("1");
    assert!(serde_json::from_value::<ChartSpec>(j).is_err());
}

#[test]
fn unknown_keys_at_every_level_survive_a_round_trip() {
    let j = json!({
        "v": 1,
        "kind": "stackedBar",
        "totals": [2],
        "quadrants": {"x": 1.5, "captions": ["a", "b", "c", "d"]},
        "data": {
            "categories": ["A", "B"],
            "points": [{"x": 1, "y": 2}],
            "series": [
                {"name": "S1", "values": [1, null], "unit": "EUR"},
                {"name": "S2", "values": [2.5, 3], "note": {"deep": [true, null]}}
            ]
        },
        "labels": {"segments": false, "futureOption": 3, "style": "bold"},
        "style": {"seriesSlots": [2], "labelSize": 10, "font": "Inter", "gap": {"pt": 2}}
    });
    let s: ChartSpec = serde_json::from_value(j.clone()).unwrap();
    assert_eq!(s.kind, Kind::StackedBar);
    assert_eq!(s.data.series[0].values, [Some(1.0), None]);
    assert!(!s.labels.segments);
    assert_eq!(s.extra["totals"], json!([2]));
    assert_eq!(s.data.extra["points"], json!([{"x": 1, "y": 2}]));
    assert_eq!(s.data.series[1].extra["note"], json!({"deep": [true, null]}));
    assert_eq!(s.labels.extra["style"], "bold");
    assert_eq!(s.style.extra["font"], "Inter");
    assert_eq!(s.style.label_size, Some(10.0));
    assert_eq!(s.style.accent(0), 2);
    assert_eq!(
        s.unknown_keys(),
        [
            "quadrants",
            "totals",
            "labels.futureOption",
            "labels.style",
            "style.font",
            "style.gap",
            "data.points",
            "data.series[0].unit",
            "data.series[1].note"
        ]
    );

    // Re-saving keeps every unknown key, at every level.
    let out = serde_json::to_value(&s).unwrap();
    assert_eq!(out["totals"], j["totals"]);
    assert_eq!(out["quadrants"], j["quadrants"]);
    assert_eq!(out["data"]["points"], j["data"]["points"]);
    assert_eq!(out["data"]["series"][0]["unit"], "EUR");
    assert_eq!(out["data"]["series"][1]["note"], j["data"]["series"][1]["note"]);
    assert_eq!(out["labels"]["futureOption"], 3);
    assert_eq!(out["labels"]["style"], "bold");
    assert_eq!(out["style"]["font"], "Inter");
    assert_eq!(out["style"]["gap"], json!({"pt": 2}));
    assert_eq!(out["style"]["labelSize"], 10.0);
    let back: ChartSpec = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);

    // A spec this build fully understands has none.
    assert!(full_spec().unknown_keys().is_empty());
    // And the version check still applies.
    let mut j = j;
    j["v"] = json!(2);
    assert!(serde_json::from_value::<ChartSpec>(j).is_err());
}

#[test]
fn bad_json_is_an_error_not_a_panic() {
    for text in [
        "",
        "null",
        "{}",
        r#"{"v":1}"#,
        r#"{"v":1,"kind":"nope","data":{"categories":[],"series":[]}}"#,
        r#"{"v":1,"kind":"pie","data":{"categories":[1],"series":[]}}"#,
        r#"{"v":1,"kind":"pie","data":{"categories":[],"series":[]},"labels":{"decimals":300}}"#,
        r#"{"v":1,"kind":"pie","data":{"categories":[],"series":[]},"decorations":[{"type":"x"}]}"#,
        r#"{"v":-1,"kind":"pie","data":{"categories":[],"series":[]}}"#,
    ] {
        assert!(serde_json::from_str::<ChartSpec>(text).is_err(), "{text}");
    }
}

#[test]
fn link_ids_and_block_layouts_round_trip_and_stay_out_of_plain_links() {
    let mut s = full_spec();
    // A plain link writes neither (so links made before them read and write the same JSON).
    let v = serde_json::to_value(&s).unwrap();
    let link = v["link"].as_object().unwrap();
    assert!(!link.contains_key("linkId"));
    assert!(!link["source"].as_object().unwrap().contains_key("transposed"));
    assert!(!link["source"].as_object().unwrap().contains_key("layout"));
    let old =
        json!({"source": {"type": "workbook", "path": "a.xlsx", "sheet": "S", "range": "A1:B2", "name": null}, "valuesHash": "00", "updated": "x"});
    let r: LinkRecord = serde_json::from_value(old).unwrap();
    assert_eq!((r.link_id, r.source.reading()), (None, (false, &BlockLayout::default())));
    // A full one round-trips, with camel-case names.
    let l = s.link.as_mut().unwrap();
    l.link_id = Some("0123456789abcdef0123456789abcdef".into());
    l.source = LinkSource::Workbook {
        path: "b.xlsx".into(),
        sheet: "Data".into(),
        range: Some("B2:F6".into()),
        name: None,
        transposed: true,
        layout: BlockLayout {
            series_names: SeriesNames::None,
            category_names: CategoryNames::FirstRow,
            extra_rows: vec![ExtraRow::RefTotal, ExtraRow::Widths],
            include_hidden: true,
        },
    };
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["link"]["linkId"], "0123456789abcdef0123456789abcdef");
    assert_eq!(v["link"]["source"]["transposed"], true);
    assert_eq!(
        v["link"]["source"]["layout"],
        json!({"seriesNames": "none", "categoryNames": "firstRow", "extraRows": ["refTotal", "widths"], "includeHidden": true})
    );
    assert_eq!(serde_json::from_value::<ChartSpec>(v).unwrap(), s);
    assert_eq!(s.link.as_ref().unwrap().defined_name().as_deref(), Some("_craft_link_0123456789abcdef0123456789abcdef"));
    // An id that isn't 32 lowercase hex digits names nothing.
    let mut bad = s.link.clone().unwrap();
    bad.link_id = Some("ZZ".into());
    assert_eq!(bad.defined_name(), None);
    assert!(!craft_bizchart::is_link_id("0123456789ABCDEF0123456789abcdef"));
}
