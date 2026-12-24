use crate::{Coord, Error, Features, Limits, area2, dbf, prj_is_geographic, read_geojson, read_shapefile, sniff_geojson};

const E: f64 = 2_600_000.0;
const N: f64 = 1_200_000.0;

fn record_bytes(content: &[u8], n: usize) -> Vec<u8> {
    let mut r = Vec::new();
    r.extend_from_slice(&(n as i32).to_be_bytes());
    r.extend_from_slice(&((content.len() / 2) as i32).to_be_bytes());
    r.extend_from_slice(content);
    r
}

fn shp(kind: i32, records: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = records.iter().enumerate().flat_map(|(i, c)| record_bytes(c, i + 1)).collect();
    let mut h = vec![0u8; 100];
    h[0..4].copy_from_slice(&9994i32.to_be_bytes());
    h[24..28].copy_from_slice((((100 + body.len()) / 2) as i32).to_be_bytes().as_slice());
    h[28..32].copy_from_slice(&1000i32.to_le_bytes());
    h[32..36].copy_from_slice(&kind.to_le_bytes());
    h.extend(body);
    h
}

fn f(v: &mut Vec<u8>, x: f64) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn i(v: &mut Vec<u8>, x: i32) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn point(x: f64, y: f64) -> Vec<u8> {
    let mut v = Vec::new();
    i(&mut v, 1);
    f(&mut v, x);
    f(&mut v, y);
    v
}

fn null() -> Vec<u8> {
    0i32.to_le_bytes().to_vec()
}

fn parts(kind: i32, parts: &[&[(f64, f64, f64)]]) -> Vec<u8> {
    let mut v = Vec::new();
    i(&mut v, kind);
    for _ in 0..4 {
        f(&mut v, 0.0);
    }
    let n: usize = parts.iter().map(|p| p.len()).sum();
    i(&mut v, parts.len() as i32);
    i(&mut v, n as i32);
    let mut start = 0;
    for p in parts {
        i(&mut v, start);
        start += p.len() as i32;
    }
    for p in parts.iter().flat_map(|p| p.iter()) {
        f(&mut v, p.0);
        f(&mut v, p.1);
    }
    if matches!(kind, 13 | 15) {
        f(&mut v, 0.0);
        f(&mut v, 0.0);
        for p in parts.iter().flat_map(|p| p.iter()) {
            f(&mut v, p.2);
        }
    }
    v
}

fn dbf(fields: &[(&str, u8, u8)], rows: &[&[&[u8]]]) -> Vec<u8> {
    let width = 1 + fields.iter().map(|f| usize::from(f.2)).sum::<usize>();
    let header = 32 + 32 * fields.len() + 1;
    let mut v = vec![0u8; 32];
    v[0] = 3;
    v[4..8].copy_from_slice(&(rows.len() as u32).to_le_bytes());
    v[8..10].copy_from_slice(&(header as u16).to_le_bytes());
    v[10..12].copy_from_slice(&(width as u16).to_le_bytes());
    for (name, kind, len) in fields {
        let mut d = [0u8; 32];
        d[..name.len()].copy_from_slice(name.as_bytes());
        d[11] = *kind;
        d[16] = *len;
        v.extend_from_slice(&d);
    }
    v.push(0x0D);
    for row in rows {
        v.push(b' ');
        for (cell, field) in row.iter().zip(fields) {
            let mut c = cell.to_vec();
            c.resize(usize::from(field.2), b' ');
            v.extend(c);
        }
    }
    v.push(0x1A);
    v
}

fn square(x0: f64, y0: f64, s: f64, clockwise: bool) -> Vec<(f64, f64, f64)> {
    let mut v = vec![(x0, y0, 0.0), (x0 + s, y0, 0.0), (x0 + s, y0 + s, 0.0), (x0, y0 + s, 0.0)];
    if clockwise {
        v.reverse();
    }
    let first = v[0];
    v.push(first);
    v
}

fn attrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn read_shp(s: &[u8], t: Option<&[u8]>) -> Features {
    read_shapefile(s, t, None, Limits::default()).unwrap()
}

#[test]
fn shapes_take_their_attributes_by_record_order() {
    let s = shp(1, &[point(E, N), point(E + 10.0, N + 5.0)]);
    let t = dbf(&[("NAME", b'C', 10), ("HEIGHT", b'N', 6)], &[&[b"Marker A", b"  12.5"], &[b"Marker B", b""]]);
    let src = read_shp(&s, Some(&t));
    assert_eq!(src.features.len(), 2);
    assert_eq!(src.features[0].points, vec![Coord::new(E, N, 0.0)]);
    assert_eq!(src.features[0].attrs, attrs(&[("NAME", "Marker A"), ("HEIGHT", "12.5")]));
    assert_eq!(src.features[1].attrs, attrs(&[("NAME", "Marker B")]), "an empty value is left out");
    assert_eq!(src.geographic, None);
}

#[test]
fn lines_keep_one_list_per_part() {
    let a: &[(f64, f64, f64)] = &[(E, N, 0.0), (E + 100.0, N, 0.0), (E + 100.0, N + 50.0, 0.0)];
    let b: &[(f64, f64, f64)] = &[(E, N + 200.0, 0.0), (E + 10.0, N + 210.0, 0.0)];
    let src = read_shp(&shp(3, &[parts(3, &[a, b])]), None);
    let lines = &src.features[0].lines;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], vec![Coord::new(E, N, 0.0), Coord::new(E + 100.0, N, 0.0), Coord::new(E + 100.0, N + 50.0, 0.0)]);
    assert!(src.notes.iter().any(|n| n.contains(".dbf")), "the missing table is reported");
}

#[test]
fn a_counter_clockwise_ring_is_a_hole_of_the_ring_around_it() {
    let outer = square(E, N, 10.0, true);
    let hole = square(E + 6.0, N + 6.0, 2.0, false);
    let src = read_shp(&shp(5, &[parts(5, &[&outer, &hole])]), None);
    let p = &src.features[0].polygons;
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].outer.len(), 4, "the closing vertex is dropped");
    assert_eq!(p[0].holes.len(), 1);
    assert!(p[0].holes[0].contains(&Coord::new(E + 6.0, N + 6.0, 0.0)));
    assert!(area2(&p[0].outer) < 0.0 && area2(&p[0].holes[0]) > 0.0);
}

#[test]
fn z_shapes_keep_their_heights() {
    let mut sloped: Vec<(f64, f64, f64)> = square(E, N, 5.0, true).into_iter().map(|(x, y, _)| (x, y, 430.0)).collect();
    sloped[1].2 = 431.0;
    let src = read_shp(&shp(15, &[parts(15, &[&sloped])]), None);
    let ring = &src.features[0].polygons[0].outer;
    assert!(ring.iter().any(|c| c.z == 431.0) && ring.iter().any(|c| c.z == 430.0), "{ring:?}");
}

#[test]
fn multipoints_and_null_shapes_keep_records_in_line() {
    let mut mp = Vec::new();
    i(&mut mp, 8);
    for _ in 0..4 {
        f(&mut mp, 0.0);
    }
    i(&mut mp, 3);
    for k in 0..3 {
        f(&mut mp, E + f64::from(k));
        f(&mut mp, N);
    }
    let t = dbf(&[("ID", b'N', 4)], &[&[b"   1"], &[b"   2"]]);
    let src = read_shp(&shp(8, &[null(), mp]), Some(&t));
    assert_eq!(src.features.len(), 2);
    assert!(src.features[0].points.is_empty());
    assert_eq!(src.features[1].points.len(), 3);
    assert_eq!(src.features[1].attrs, attrs(&[("ID", "2")]));
    assert!(src.notes.iter().any(|n| n.contains("1 null shapes")), "{:?}", src.notes);
}

#[test]
fn records_marked_deleted_are_skipped_without_shifting_attributes() {
    let s = shp(1, &[point(E, N), point(E + 1.0, N), point(E + 2.0, N)]);
    let mut t = dbf(&[("ID", b'N', 4)], &[&[b"   1"], &[b"   2"], &[b"   3"]]);
    let header = 32 + 32 + 1;
    t[header + 5] = 0x2A;
    let src = read_shp(&s, Some(&t));
    let kept: Vec<_> = src.features.iter().filter(|f| !f.points.is_empty()).collect();
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0].attrs, attrs(&[("ID", "1")]));
    assert_eq!(kept[1].attrs, attrs(&[("ID", "3")]));
    assert!(src.notes.iter().any(|n| n.contains("marked deleted")), "{:?}", src.notes);
}

#[test]
fn dbf_text_logical_and_memo_fields() {
    let t = dbf(&[("STREET", b'C', 8), ("OK", b'L', 1), ("NOTE", b'M', 10)], &[&[b"Stra\xdfe", b"T", b"        12"]]);
    let table = dbf::read(&t, usize::MAX).unwrap();
    assert_eq!(table.rows, vec![attrs(&[("STREET", "Straße"), ("OK", "true")])]);
    assert!(dbf::read(&t[..20], usize::MAX).is_err());
}

#[test]
fn many_holes_are_assigned_by_index_to_the_smallest_exterior() {
    let n = 20_000;
    let mut rings = Vec::new();
    for k in 0..n {
        let x = f64::from(k) * 20.0;
        rings.push(square(x, 0.0, 10.0, true));
        rings.push(square(x + 2.0, 2.0, 3.0, false));
    }
    rings.push(square(-100.0, -100.0, 100_000_000.0, true));
    let rec = parts(5, &rings.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let t = std::time::Instant::now();
    let src = read_shp(&shp(5, &[rec]), None);
    assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
    let p = &src.features[0].polygons;
    assert_eq!(p.len(), n as usize + 1);
    assert!(
        p.iter().filter(|p| p.outer.len() == 4 && area2(&p.outer).abs() < 1_000.0).all(|p| p.holes.len() == 1),
        "each hole goes to its small square"
    );
}

#[test]
fn limits_bound_features_and_coordinates() {
    let s = shp(1, &[point(E, N), point(E + 1.0, N), point(E + 2.0, N)]);
    let few = Limits { max_features: 2, ..Limits::default() };
    assert!(matches!(read_shapefile(&s, None, None, few), Err(Error::LimitExceeded { what: "features", max: 2 })));
    let gj = br#"{"type":"LineString","coordinates":[[0,0],[1,1],[2,2]]}"#;
    let short = Limits { max_coords: 2, ..Limits::default() };
    assert!(matches!(read_geojson(gj, short), Err(Error::LimitExceeded { what: "coordinates", .. })));
    assert!(read_geojson(gj, Limits::default()).is_ok());
}

#[test]
fn damaged_files_never_panic() {
    let outer = square(E, N, 10.0, true);
    let s = shp(5, &[parts(5, &[&outer]), point(E, N), parts(15, &[&outer])]);
    let t = dbf(&[("NAME", b'C', 10)], &[&[b"a"], &[b"b"], &[b"c"]]);
    for n in 0..s.len() {
        let _ = read_shapefile(&s[..n], Some(&t[..n.min(t.len())]), None, Limits::default());
    }
    let mut bad = s.clone();
    for k in (100..bad.len()).step_by(7) {
        bad[k] = 0xFF;
        let _ = read_shapefile(&bad, Some(&t), None, Limits::default());
    }
    let src = read_shp(&s[..s.len() - 10], None);
    assert!(src.notes.iter().any(|n| n.contains("ends inside record 3")), "{:?}", src.notes);
    assert!(read_shapefile(b"not a shapefile at all", None, None, Limits::default()).is_err());
    for g in ["", "[]", "{}", r#"{"type":"FeatureCollection"}"#, r#"{"type":"Point","coordinates":"x"}"#, "{\"type\":"] {
        let _ = read_geojson(g.as_bytes(), Limits::default());
    }
    let deep =
        format!("{}{}{}", r#"{"type":"GeometryCollection","geometries":["#.repeat(40), r#"{"type":"Point","coordinates":[1,2]}"#, "]}".repeat(40));
    assert!(read_geojson(deep.as_bytes(), Limits::default()).is_err());
}

const COLLECTION: &str = r#"{
  "type": "FeatureCollection",
  "features": [
    {"type": "Feature", "properties": {"name": "Well 7", "depth": 12.5, "active": true, "note": null},
     "geometry": {"type": "Point", "coordinates": [9.5, 47.0, 500]}},
    {"type": "Feature", "properties": {"highway": "residential"},
     "geometry": {"type": "LineString", "coordinates": [[9.5, 47.0], [9.501, 47.001]]}},
    {"type": "Feature", "properties": {"name": "Parcel 12"},
     "geometry": {"type": "Polygon", "coordinates": [
        [[9.5, 47.0], [9.502, 47.0], [9.502, 47.002], [9.5, 47.002], [9.5, 47.0]],
        [[9.5005, 47.0005], [9.5005, 47.0010], [9.5010, 47.0010], [9.5010, 47.0005], [9.5005, 47.0005]]]}},
    {"type": "Feature", "properties": {"kind": "pond"},
     "geometry": {"type": "MultiPolygon", "coordinates": [
        [[[9.6, 47.1], [9.61, 47.1], [9.61, 47.11], [9.6, 47.1]]],
        [[[9.7, 47.1], [9.71, 47.1], [9.71, 47.11], [9.7, 47.1]]]]}},
    {"type": "Feature", "properties": {"name": "orphan"}, "geometry": null}
  ]
}"#;

#[test]
fn geojson_features_geometry_and_properties() {
    let src = read_geojson(COLLECTION.as_bytes(), Limits::default()).unwrap();
    let fs = &src.features;
    assert_eq!(fs.len(), 5);
    assert_eq!(fs[0].points, vec![Coord::new(9.5, 47.0, 500.0)]);
    assert!(fs[0].attrs.contains(&("depth".into(), "12.5".into())) && fs[0].attrs.contains(&("active".into(), "true".into())));
    assert!(!fs[0].attrs.iter().any(|(k, _)| k == "note"), "null properties are left out");
    assert_eq!(fs[1].lines.len(), 1);
    assert_eq!(fs[2].polygons.len(), 1);
    assert_eq!(fs[2].polygons[0].outer.len(), 4, "the closing position is dropped");
    assert_eq!(fs[2].polygons[0].holes.len(), 1);
    assert_eq!(fs[3].polygons.len(), 2, "one polygon per MultiPolygon member");
    assert!(src.notes.iter().any(|n| n.contains("1 features without geometry")), "{:?}", src.notes);
    assert_eq!(src.geographic, None);
    assert!(src.looks_geographic());
}

#[test]
fn the_crs_member_and_the_prj_say_whether_coordinates_are_geographic() {
    let crs = |name: &str| {
        let gj = format!(
            r#"{{"type":"Feature","crs":{{"type":"name","properties":{{"name":"{name}"}}}},"properties":{{}},"geometry":{{"type":"Point","coordinates":[10,20]}}}}"#
        );
        read_geojson(gj.as_bytes(), Limits::default()).unwrap().geographic
    };
    assert_eq!(crs("urn:ogc:def:crs:EPSG::2056"), Some(false));
    assert_eq!(crs("urn:ogc:def:crs:OGC:1.3:CRS84"), Some(true));
    assert_eq!(crs("http://www.opengis.net/def/crs/EPSG/0/4326"), Some(true));
    assert_eq!(prj_is_geographic(r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984"]]"#), Some(true));
    assert_eq!(prj_is_geographic(r#"PROJCS["CH1903+_LV95",GEOGCS["GCS_CH1903+"]]"#), Some(false));
    assert_eq!(prj_is_geographic("LOCAL_CS[\"x\"]"), None);
    let s = shp(1, &[point(8.5, 47.0)]);
    assert_eq!(read_shapefile(&s, None, Some(r#"GEOGCS["GCS_WGS_1984"]"#), Limits::default()).unwrap().geographic, Some(true));
}

#[test]
fn coordinates_outside_longitude_latitude_do_not_look_geographic() {
    assert!(!read_shp(&shp(1, &[point(E, N)]), None).looks_geographic());
    assert!(!Features::default().looks_geographic(), "no coordinates is no evidence");
}

#[test]
fn json_is_geojson_only_when_its_type_says_so() {
    assert!(sniff_geojson(br#" {"type": "FeatureCollection","features":[]}"#));
    assert!(sniff_geojson("\u{feff}{\"name\":1,\"type\":\"Point\",\"coordinates\":[1,2]}".as_bytes()));
    assert!(!sniff_geojson(br#"{"type":"settings","a":1}"#));
    assert!(!sniff_geojson(b"[1,2]"));
}

#[test]
fn a_table_longer_than_the_shapefile_is_read_only_as_far_as_the_shapes() {
    let s = shp(1, &[point(E, N)]);
    let t = dbf(&[("ID", b'N', 4)], &[&[b"   1"], &[b"   2"], &[b"   3"]]);
    let src = read_shp(&s, Some(&t));
    assert_eq!(src.features[0].attrs, attrs(&[("ID", "1")]));
    assert!(src.notes.iter().any(|n| n.contains("3 records for 1 shapes")), "{:?}", src.notes);
    let table = dbf::read(&t, 1).unwrap();
    assert_eq!((table.rows.len(), table.records), (1, 3));
}

#[test]
fn only_the_root_type_makes_a_file_geojson() {
    let topo = br#"{"type":"Topology","objects":{"a":{"type":"GeometryCollection","geometries":[{"type":"Polygon","arcs":[[0]]}]}},"arcs":[]}"#;
    assert!(!sniff_geojson(topo));
    assert!(read_geojson(topo, Limits::default()).is_err(), "an unknown root type is refused, not read as an empty geometry");
    assert!(sniff_geojson(br#"{"bbox":[0,0,1,1],"note":"a \"type\": \"x\"","type":"Feature","geometry":null}"#));
    assert!(sniff_geojson(br#"{"note":"type","type":"Feature","geometry":null}"#), "a value that reads type is not the key");
    let escaped = br#"{"\u0074ype":"\u0046eature","properties":{},"geometry":{"type":"Point","coordinates":[1,2]}}"#;
    assert!(sniff_geojson(escaped), "escaped names are read as the reader reads them");
    assert!(read_geojson(escaped, Limits::default()).is_ok());
    assert!(!sniff_geojson(br#"{"type":"Features"}"#), "a type that only starts like one does not count");
}

#[test]
fn empty_string_properties_are_left_out_as_in_the_dbf() {
    let gj = br#"{"type":"Feature","properties":{"name":"","id":7},"geometry":{"type":"Point","coordinates":[1,2]}}"#;
    assert_eq!(read_geojson(gj, Limits::default()).unwrap().features[0].attrs, attrs(&[("id", "7")]));
}
