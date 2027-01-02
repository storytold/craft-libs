use serde_json::json;

use crate::*;

const COMMIT: &str = "45e3d5269e4a17d823f6d84470bc084dc5ae46f6";

/// A font with the tables a scan and [`is_font`] need: `name`, `OS/2` and an empty `glyf`.
fn font(family: &str, style: &str, weight: u16) -> Vec<u8> {
    font_as(&Spec { family, style, weight, italic: style.contains("Italic"), ..Spec::default() })
}

/// What [`font_as`] builds.
struct Spec<'a> {
    family: &'a str,
    style: &'a str,
    weight: u16,
    /// `usWidthClass`.
    width_class: u16,
    italic: bool,
    /// `fsSelection` bit 9 (oblique).
    oblique: bool,
    /// `head`'s `macStyle` italic bit: a `head` table is added when this or `mac_bold` is set.
    mac_italic: bool,
    /// `head`'s `macStyle` bold bit.
    mac_bold: bool,
    /// No `OS/2` table.
    no_os2: bool,
    /// The PostScript name; `<family>-<style>` without spaces when empty.
    postscript: &'a str,
    /// The typographic family (ID 16), with `family` as the legacy one (ID 1).
    typographic: Option<&'a str>,
    /// `fvar` axes: tag, min, default, max.
    axes: &'a [(&'a [u8; 4], f32, f32, f32)],
}

impl Default for Spec<'_> {
    fn default() -> Self {
        Spec {
            family: "Test Sans",
            style: "Regular",
            weight: 400,
            width_class: 5,
            italic: false,
            oblique: false,
            mac_italic: false,
            mac_bold: false,
            no_os2: false,
            postscript: "",
            typographic: None,
            axes: &[],
        }
    }
}

fn font_as(spec: &Spec<'_>) -> Vec<u8> {
    use write_fonts::FontBuilder;
    use write_fonts::tables::fvar::{AxisInstanceArrays, Fvar, VariationAxisRecord};
    use write_fonts::tables::name::{Name, NameRecord};
    use write_fonts::tables::os2::{Os2, SelectionFlags};
    use write_fonts::types::{Fixed, NameId, Tag};
    let (family, style) = (spec.family, spec.style);
    let ps = if spec.postscript.is_empty() { format!("{}-{}", family.replace(' ', ""), style.replace(' ', "")) } else { spec.postscript.to_string() };
    let mut texts = vec![(1, family.to_string()), (2, style.to_string()), (4, format!("{family} {style}")), (6, ps)];
    if let Some(t) = spec.typographic {
        texts.push((16, t.to_string()));
    }
    let mut records: Vec<NameRecord> = texts.into_iter().map(|(id, text)| NameRecord::new(3, 1, 0x409, NameId::new(id), text.into())).collect();
    records.sort_by_key(|r| r.name_id);
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).unwrap();
    let mut fs_selection = if spec.italic { SelectionFlags::ITALIC } else { SelectionFlags::REGULAR };
    if spec.oblique {
        fs_selection |= SelectionFlags::OBLIQUE;
    }
    if spec.mac_italic || spec.mac_bold {
        use write_fonts::tables::head::{Head, MacStyle};
        let mut mac_style = MacStyle::empty();
        if spec.mac_italic {
            mac_style.insert(MacStyle::ITALIC);
        }
        if spec.mac_bold {
            mac_style.insert(MacStyle::BOLD);
        }
        builder.add_table(&Head { mac_style, ..Default::default() }).unwrap();
    }
    if !spec.no_os2 {
        builder
            .add_table(&Os2 {
                us_weight_class: spec.weight,
                us_width_class: spec.width_class,
                fs_selection,
                ul_code_page_range_1: Some(1),
                ul_code_page_range_2: Some(0),
                ..Default::default()
            })
            .unwrap();
    }
    if !spec.axes.is_empty() {
        let axes = spec
            .axes
            .iter()
            .map(|&(tag, min, default, max)| {
                VariationAxisRecord::new(
                    Tag::new(tag),
                    Fixed::from_f64(min.into()),
                    Fixed::from_f64(default.into()),
                    Fixed::from_f64(max.into()),
                    0,
                    NameId::new(256),
                )
            })
            .collect();
        builder.add_table(&Fvar::new(AxisInstanceArrays::new(axes, Vec::new()))).unwrap();
    }
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

/// An index and the files it lists, by their URL-encoded google/fonts paths.
struct Fixture {
    files: Vec<(String, Vec<u8>)>,
    index: serde_json::Value,
}

fn file_entry(path: &str, bytes: &[u8], style: &str, weight: u16, axes: serde_json::Value, ps: &[&str]) -> serde_json::Value {
    json!({"path": path, "size": bytes.len(), "sha256": sha256_hex(bytes), "style": style, "weight": weight, "axes": axes, "postscript": ps})
}

/// An index of four families, and the bytes of their files.
fn fixture() -> Fixture {
    let regular = font("Test Sans", "Regular", 400);
    let bold = font("Test Sans", "Bold", 700);
    let italic = font("Test Sans", "Italic", 400);
    let var = font("Test Var", "Regular", 400);
    let one = font("Shared One", "Regular", 400);
    let two = font("Shared Two", "Regular", 400);
    let index = json!({
        "schema": 1, "version": "1.0", "source": "google/fonts", "commit": COMMIT,
        "base_url": format!("https://cdn.jsdelivr.net/gh/google/fonts@{COMMIT}/"),
        "fallback_base_url": format!("https://raw.githubusercontent.com/google/fonts/{COMMIT}/"),
        "a_field_from_a_later_minor_version": true,
        "languages": [{"id": "en_Latn", "name": "English", "autonym": "English", "script": "Latn", "population": 1, "historical": false}],
        "scripts": [{"id": "Latn", "name": "Latin"}],
        "families": [
            {"family": "Shared One", "license": "OFL", "license_path": null, "languages": [0], "scripts": ["Latn"],
             "files": [file_entry("ofl/sharedone/SharedOne-Regular.ttf", &one, "normal", 400, json!([]), &["Shared-Regular"])]},
            {"family": "Shared Two", "license": "OFL", "license_path": null,
             "files": [file_entry("ofl/sharedtwo/SharedTwo-Regular.ttf", &two, "normal", 400, json!([]), &["Shared-Regular"])]},
            {"family": "Test Sans", "designer": "Someone", "categories": ["SANS_SERIF"], "license": "OFL", "license_path": "ofl/testsans/OFL.txt",
             "languages": [0], "scripts": ["Latn"], "files": [
                file_entry("ofl/testsans/TestSans-Bold.ttf", &bold, "normal", 700, json!([]), &["TestSans-Bold"]),
                file_entry("ofl/testsans/TestSans-Italic.ttf", &italic, "italic", 400, json!([]), &["TestSans-Italic"]),
                file_entry("ofl/testsans/TestSans-Regular.ttf", &regular, "normal", 400, json!([]), &["TestSans-Regular"])]},
            {"family": "Test Var", "license": "APACHE2", "license_path": "apache/testvar/LICENSE.txt", "files": [
                file_entry("apache/testvar/TestVar[wght].ttf", &var, "normal", 400, json!([{"tag": "wght", "min": 300.0, "max": 700.0}]),
                    &["TestVar-Light", "TestVar-Regular", "TestVar-SemiBold", "TestVar-Bold"])]},
        ]
    });
    let files = vec![
        ("ofl/sharedone/SharedOne-Regular.ttf".into(), one),
        ("ofl/sharedtwo/SharedTwo-Regular.ttf".into(), two),
        ("ofl/testsans/TestSans-Bold.ttf".into(), bold),
        ("ofl/testsans/TestSans-Italic.ttf".into(), italic),
        ("ofl/testsans/TestSans-Regular.ttf".into(), regular),
        ("ofl/testsans/OFL.txt".into(), b"SIL Open Font License".to_vec()),
        ("apache/testvar/TestVar%5Bwght%5D.ttf".into(), var),
        ("apache/testvar/LICENSE.txt".into(), b"Apache License".to_vec()),
    ];
    Fixture { files, index }
}

fn index_of(v: &serde_json::Value) -> Result<Index, IndexError> {
    Index::from_json(v.to_string().as_bytes())
}

#[test]
fn the_index_is_read_and_checked() {
    let f = fixture();
    let index = index_of(&f.index).unwrap();
    let source = &index.sources()[0];
    assert_eq!((source.version.as_str(), source.commit.as_str(), index.families().len()), ("1.0", COMMIT, 4));
    // A format 1.0 index is Google Fonts, curated, with URLs from its base URLs.
    assert_eq!((source.id.as_str(), source.name.as_str(), source.curated), (GOOGLE_FONTS, "Google Fonts", true));
    let sans = index.family("test sans").unwrap();
    assert_eq!((sans.dir(), sans.license_file_name(), sans.designer.as_str()), ("testsans", Some("OFL.txt"), "Someone"));
    assert_eq!((sans.source.as_str(), sans.is_curated()), (GOOGLE_FONTS, true));
    assert_eq!(sans.languages(&index).map(|l| l.id.as_str()).collect::<Vec<_>>(), ["en_Latn"]);

    let with = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut v = f.index.clone();
        edit(&mut v);
        index_of(&v)
    };
    assert!(with(&|v| v["version"] = json!("1.7")).is_ok(), "a later minor version only adds fields");
    assert!(matches!(with(&|v| v["version"] = json!("2.0")), Err(IndexError::Version(_))));
    assert!(matches!(with(&|v| v["version"] = json!("1")), Err(IndexError::Version(_))));
    assert!(matches!(
        with(&|v| {
            v.as_object_mut().unwrap().remove("version");
        }),
        Err(IndexError::Version(_))
    ));
    // A version 2 index may change any other field: the version is checked first.
    assert!(matches!(
        with(&|v| {
            v["version"] = json!("2.0");
            v["families"] = json!("other");
        }),
        Err(IndexError::Version(_))
    ));
    let invalid = [
        with(&|v| v["base_url"] = json!("http://cdn.jsdelivr.net/gh/google/fonts/")),
        with(&|v| v["commit"] = json!("main")),
        with(&|v| v["families"][2]["files"][0]["path"] = json!("ofl/../TestSans-Bold.ttf")),
        with(&|v| v["families"][2]["files"][0]["path"] = json!("ofl/testsans/.hidden.ttf")),
        with(&|v| v["families"][2]["files"][0]["path"] = json!("ofl/other/TestSans-Bold.ttf")),
        with(&|v| v["families"][2]["files"][0]["sha256"] = json!("00")),
        with(&|v| v["families"][2]["files"][0]["weight"] = json!(0)),
        with(&|v| v["families"][2]["license_path"] = json!("ofl/elsewhere/OFL.txt")),
        with(&|v| v["families"][2]["license_path"] = json!("ofl/testsans/TestSans-Bold.ttf")),
        with(&|v| v["families"][2]["source"] = json!("notofonts")),
        with(&|v| v["base_url"] = json!("https://cdn.jsdelivr.net/gh/{repo}/")),
        with(&|v| v["families"][2]["languages"] = json!([5])),
        with(&|v| v["families"][3]["family"] = json!("TEST SANS")),
    ];
    for (i, r) in invalid.into_iter().enumerate() {
        assert!(matches!(r, Err(IndexError::Invalid(_))), "case {i}: {r:?}");
    }
    assert!(matches!(Index::from_json(b"{"), Err(IndexError::Json(_))));
}

#[test]
fn format_1_2_adds_tags_and_samples_and_1_1_still_loads() {
    let f = fixture();
    let mut v1_1 = f.index.clone();
    v1_1["version"] = json!("1.1");
    let old = index_of(&v1_1).unwrap();
    let sans = old.family("Test Sans").unwrap();
    assert!(sans.tags.is_empty() && sans.sample_script.is_none() && old.samples().is_empty());
    assert_eq!(old.sample_text(sans, &sans.files[0]), None);

    let sample = |text: &str| json!({"text": text, "method": "udhr", "language": "xx"});
    let mut first = f.index.clone();
    first["version"] = json!("1.2");
    first["samples"] = json!({"Latn": sample("Hello"), "Thai": sample("first")});
    first["families"][2]["tags"] = json!(["Sans", "Display/Playful"]);
    first["families"][2]["sample_script"] = json!("Latn");
    first["families"][2]["reserved_names"] = json!(["Test"]);
    first["families"][2]["files"][0]["sample_script"] = json!("Thai");
    first["families"][2]["files"][1]["sample_text"] = json!("Own text");
    first["families"][2]["files"][2]["sample_script"] = json!("Zsym");
    first["families"][3]["files"][0]["instances"] = json!([{"name": "Regular", "coordinates": {"wght": 400.0}}]);
    first["families"][3]["files"][0]["list_instance"] = json!(0);
    let mut second = noto_fixture().index;
    second["samples"] = json!({"Thai": sample("second"), "Jpan": sample("Japanese")});
    let index = Index::merge([index_of(&first).unwrap(), index_of(&second).unwrap()]);

    let sans = index.family_from(GOOGLE_FONTS, "Test Sans").unwrap();
    assert_eq!(
        (sans.tags.as_slice(), sans.reserved_names.as_slice()),
        (&["Sans".to_string(), "Display/Playful".to_string()][..], &["Test".to_string()][..])
    );
    assert_eq!(index.samples().keys().collect::<Vec<_>>(), ["Jpan", "Latn", "Thai"]);
    assert_eq!(index.sample("Thai").unwrap().text, "first");
    // Own text, then the file's script, which has no fallback (Zsym has no sample).
    assert_eq!(index.sample_text(sans, &sans.files[1]), Some("Own text"));
    assert_eq!(index.sample_text(sans, &sans.files[0]), Some("first"));
    assert_eq!(index.sample_text(sans, &sans.files[2]), None);
    let var = index.family_from(GOOGLE_FONTS, "Test Var").unwrap();
    assert_eq!((var.files[0].instances[0].name.as_str(), var.files[0].list_instance), ("Regular", Some(0)));

    first["families"][3]["files"][0]["list_instance"] = json!(1);
    assert!(index_of(&first).is_err());
    first["families"][3]["files"][0]["list_instance"] = json!(0);
    first["samples"]["Latn"]["text"] = json!("bad\u{7}");
    assert!(index_of(&first).is_err());
    first["samples"]["Latn"] = sample("Hello");
    // An instance gives a coordinate for every axis, and only those.
    first["families"][3]["files"][0]["instances"] = json!([{"name": "Regular", "coordinates": {"wdth": 100.0}}]);
    assert!(index_of(&first).is_err());
    first["families"][3]["files"][0]["instances"] = json!([{"name": "Regular", "coordinates": {"wght": 400.0}}]);
    assert!(index_of(&first).is_ok());
    // Named instances belong to variable fonts only.
    first["families"][2]["files"][0]["instances"] = json!([{"name": "Bold", "coordinates": {}}]);
    assert!(index_of(&first).is_err());

    // Every 1.2 string a user source can set is checked, one case at a time.
    let mut check = first.clone();
    check["families"][2]["files"][0]["instances"] = json!([]);
    check["families"][2]["copyright"] = json!("Copyright 2020 Test");
    check["families"][3]["files"][0]["instances"] = json!([{"name": "Regular", "coordinates": {"wght": 400.0}}]);
    assert!(index_of(&check).is_ok());
    fn reject(v: &mut serde_json::Value, path: &dyn Fn(&mut serde_json::Value) -> &mut serde_json::Value, bad: serde_json::Value, what: &str) {
        let good = std::mem::replace(path(v), bad);
        assert!(index_of(v).is_err(), "{what}");
        *path(v) = good;
        assert!(index_of(v).is_ok(), "{what} restored");
    }
    reject(&mut check, &|v| &mut v["families"][2]["tags"][0], json!("Sans\u{202e}"), "bidi control in a tag");
    reject(&mut check, &|v| &mut v["families"][2]["copyright"], json!("Copyright 2020\nTest"), "line break in a copyright");
    reject(&mut check, &|v| &mut v["families"][2]["files"][1]["sample_text"], json!("x".repeat(61)), "long sample text");
    reject(&mut check, &|v| &mut v["families"][3]["files"][0]["instances"][0]["coordinates"]["wght"], json!(900.0), "coordinate out of range");
    check["families"][3]["upstream"] = json!("https://example.org/repo");
    check["families"][3]["notice_file"] = json!({"path": "apache/testvar/NOTICE", "size": 1, "sha256": sha256_hex(b"x")});
    assert!(index_of(&check).is_ok());
    reject(&mut check, &|v| &mut v["families"][3]["upstream"], json!("http://example.org/repo"), "non-https upstream");
    reject(&mut check, &|v| &mut v["families"][3]["notice_file"]["sha256"], json!("abc"), "bad notice sha256");
    reject(&mut check, &|v| &mut v["families"][3]["notice_file"]["path"], json!("apache/testvar/TestVar[wght].ttf"), "notice named like a font");
}

/// An excerpt of craft-font-index's ArtCraft Fonts index, format 1.3.
const ARTCRAFT_1_3: &str = include_str!("testdata/artcraft-fonts-1.3.json");

#[test]
fn format_1_3_reads_entry_urls_sha256_templates_archives_and_more_licences() {
    let v: serde_json::Value = serde_json::from_str(ARTCRAFT_1_3).unwrap();
    let index = index_of(&v).unwrap();
    let mirror = |kind: &str, sha: &str| format!("https://fonts.artcraft.build/v1/{kind}/{sha}");

    // The source's templates: the mirror by sha256, then GitHub by path.
    let aboreto = index.family("Aboreto").unwrap();
    let file = &aboreto.files[0];
    let urls = index.file_urls(aboreto, file);
    assert_eq!(urls[0], mirror("files", &file.sha256));
    assert!(urls[1].starts_with("https://cdn.jsdelivr.net/gh/domija/Aboreto@") && urls[1].ends_with(&file.path), "{urls:?}");
    assert_eq!(aboreto.license_spdx.as_deref(), Some("OFL-1.1"));
    // An extra file is located like the licence, by its own templates.
    let extra = &aboreto.extra_files[0];
    assert_eq!(extra.kind.as_deref(), Some("authors"));
    assert_eq!(index.text_file_urls(aboreto, extra)[0], mirror("licences", &extra.sha256));
    assert_eq!(index.license_urls(aboreto)[0], mirror("licences", &aboreto.license_file.as_ref().unwrap().sha256));

    // A family's own templates replace the source's: GitLab, not GitHub.
    let adwaita = index.family("Adwaita Mono").unwrap();
    let urls = index.file_urls(adwaita, &adwaita.files[0]);
    assert_eq!(urls.len(), 2);
    assert!(urls[1].starts_with("https://gitlab.gnome.org/") && urls[1].ends_with("/mono/AdwaitaMono-Bold.ttf"), "{urls:?}");

    // A file in an archive has no URL by path upstream.
    let cascadia = index.family("Cascadia Code NF").unwrap();
    let file = &cascadia.files[0];
    assert_eq!(index.file_urls(cascadia, file), [mirror("files", &file.sha256)]);
    assert_eq!(file.archive.as_ref().map(|a| a.member.as_str()), Some(file.path.as_str()));

    // A licence this build doesn't know is kept from a built-in source and shown as written, and
    // left out of a user's; a known one is kept from both.
    let mut other = v.clone();
    other["families"][0]["license"] = json!("IPA");
    let built_in = index_of(&other).unwrap();
    assert_eq!(built_in.family("Aboreto").unwrap().license, "IPA");
    assert_eq!(built_in.family("Agave").unwrap().license, "MIT");
    let user = Index::from_user_bytes(other.to_string().as_bytes(), "https://fonts.example.org/index.json").unwrap();
    assert!(user.families_named("Aboreto").next().is_none() && user.families_named("Agave").next().is_some());
    assert!(user.sources()[0].warnings.iter().any(|w| w.contains("IPA")));

    // A file whose name the store can't write is left out; an unsafe path still refuses the index.
    let mut odd = v.clone();
    odd["families"][0]["files"][0]["path"] = json!("fonts/ttf/Aboreto 体.ttf");
    let read = index_of(&odd).unwrap();
    assert_eq!(read.family("Aboreto").unwrap().files.len(), 1);
    assert!(read.sources()[0].warnings.iter().any(|w| w.starts_with("Aboreto has files left out")));
    odd["families"][0]["files"][0]["path"] = json!("fonts/../Aboreto-Regular.ttf");
    assert!(index_of(&odd).is_err());

    // Templates name a path or a sha256, on an https host; archives are https with a relative member.
    let rejected = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut bad = v.clone();
        edit(&mut bad);
        index_of(&bad).is_err()
    };
    assert!(rejected(&|b| b["source_info"]["file_urls"][0] = json!("https://fonts.artcraft.build/v1/files/")));
    assert!(rejected(&|b| b["source_info"]["file_urls"][0] = json!("https://{sha256}.example.org/")));
    assert!(rejected(&|b| b["source_info"]["file_urls"][0] = json!("https://mirror-{sha256}.example.org/{path}")));
    assert!(rejected(&|b| b["families"][1]["file_urls"][1] = json!("http://gitlab.gnome.org/{path}")));
    assert!(rejected(&|b| b["families"][2]["files"][0]["archive"]["url"] = json!("http://example.org/a.zip")));
    assert!(rejected(&|b| b["families"][2]["files"][0]["archive"]["member"] = json!("../ttf/CascadiaCodeNF.ttf")));
    assert!(rejected(&|b| b["families"][2]["files"][0]["archive"]["sha256"] = json!("abc")));
    // A licence without a sha256 needs a template that names its path.
    assert!(rejected(&|b| {
        b["source_info"]["file_urls"] = json!(["https://fonts.artcraft.build/v1/files/{sha256}"]);
        b["families"][0]["license_file"] = json!(null);
        b["families"][0]["license_path"] = json!("OFL.txt");
    }));

    // A host's consumers fetch by URL only: a file there needs one besides its archive.
    let host = |v: &serde_json::Value| Index::from_host_bytes(v.to_string().as_bytes(), "fonts-host");
    assert!(host(&v).is_ok());
    let mut archive_only = v.clone();
    archive_only["families"][2]["file_urls"] = json!(["https://github.com/microsoft/cascadia-code/releases/download/{ref}/{path}"]);
    assert!(index_of(&archive_only).is_ok());
    assert!(host(&archive_only).is_err());
}

/// The compiled-in copy is the pinned `sources.json` and every index it lists, and each reads.
#[cfg(feature = "bundled-index")]
#[test]
fn the_bundled_indexes_are_the_pinned_ones_and_load() {
    let index = Index::bundled().unwrap();
    let listed = SourcesFile::from_json(include_bytes!("../index/sources.json")).unwrap();
    let ids: Vec<&str> = index.sources().iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, listed.indexes.iter().map(|e| e.source.as_str()).collect::<Vec<_>>());
    assert!(index.problems().is_empty() && index.sources().iter().all(|s| s.families > 0));
}

const NOTO_COMMIT: &str = "93fac8abebe6c7fed0c5b7d2456d8fa484fa146c";
const VAR_PATH: &str = "fonts/NotoSerifTest/full/variable-ttf/NotoSerifTest[wdth,wght].ttf";
const CJK_PATH: &str = "Sans/OTF/Japanese/NotoSansCJKtest-Regular.otf";
const CONDENSED_PATH: &str = "fonts/TestSans/full/ttf/TestSans-CondensedBold.ttf";

/// A format 1.1 index of another source, as craft-font-index's Noto index has it: URL templates
/// with `{repo}` and `{ref}`, a family in another repository at a tag, licences with a sha256
/// (one in a third repository), and a family Google Fonts also has, in a width it lacks.
fn noto_fixture() -> Fixture {
    let var = font("Noto Serif Test", "Regular", 400);
    let cjk = font("Noto Sans CJK Test", "Regular", 400);
    let condensed = font("Test Sans", "Condensed Bold", 700);
    let ofl = b"Noto OFL".to_vec();
    let cjk_licence = b"noto-cjk LICENSE".to_vec();
    let lic = |path: &str, bytes: &[u8]| json!({"path": path, "size": bytes.len(), "sha256": sha256_hex(bytes)});
    let mut var_entry = file_entry(
        VAR_PATH,
        &var,
        "normal",
        400,
        json!([{"tag": "wght", "min": 100.0, "max": 900.0}, {"tag": "wdth", "min": 62.5, "max": 100.0}]),
        &["NotoSerifTest-Regular", "NotoSerifTest-Bold"],
    );
    var_entry["a_later_field"] = json!(1);
    let mut condensed_entry = file_entry(CONDENSED_PATH, &condensed, "normal", 700, json!([]), &["TestSans-CondensedBold"]);
    condensed_entry["width"] = json!(75.0);
    let mut serif_licence = lic("OFL.txt", &ofl);
    serif_licence["repo"] = json!("notofonts/serif-test");
    serif_licence["ref"] = json!("NotoSerifTest-v2.106");
    let index = json!({
        "schema": 1, "version": "1.1", "source": "notofonts", "commit": NOTO_COMMIT,
        "source_info": {"id": "notofonts", "name": "Noto", "homepage": "https://notofonts.github.io", "curated": true,
            "file_urls": ["https://cdn.jsdelivr.net/gh/{repo}@{ref}/{path}", "https://raw.githubusercontent.com/{repo}/{ref}/{path}"]},
        "repo": "notofonts/notofonts.github.io", "ref": NOTO_COMMIT,
        "languages": [
            {"id": "en_Latn", "name": "English", "script": "Latn", "population": 1},
            {"id": "ja_Jpan", "name": "Japanese", "autonym": "日本語", "script": "Jpan", "population": 1}],
        "scripts": [{"id": "Jpan", "name": "Japanese"}, {"id": "Latn", "name": "Latin"}],
        "families": [
            {"family": "Noto Sans CJK Test", "source": "notofonts", "license": "OFL", "license_path": null,
             "license_file": lic("LICENSE", &cjk_licence), "repo": "notofonts/noto-cjk", "ref": "Sans2.004",
             "languages": [0, 1], "scripts": ["Jpan", "Latn"],
             "files": [file_entry(CJK_PATH, &cjk, "normal", 400, json!([]), &["NotoSansCJKtest-Regular"])]},
            {"family": "Noto Serif Test", "source": "notofonts", "license": "OFL", "license_path": null,
             "license_file": serif_licence, "languages": [0], "files": [var_entry]},
            {"family": "Test Sans", "source": "notofonts", "license": "OFL", "license_path": null,
             "license_file": lic("OFL.txt", &ofl), "files": [condensed_entry]},
        ]
    });
    let files = vec![
        (format!("notofonts/noto-cjk/Sans2.004/{CJK_PATH}"), cjk),
        ("notofonts/noto-cjk/Sans2.004/LICENSE".into(), cjk_licence),
        (format!("notofonts/notofonts.github.io/{NOTO_COMMIT}/fonts/NotoSerifTest/full/variable-ttf/NotoSerifTest%5Bwdth%2Cwght%5D.ttf"), var),
        ("notofonts/serif-test/NotoSerifTest-v2.106/OFL.txt".into(), ofl.clone()),
        (format!("notofonts/notofonts.github.io/{NOTO_COMMIT}/{CONDENSED_PATH}"), condensed),
        (format!("notofonts/notofonts.github.io/{NOTO_COMMIT}/OFL.txt"), ofl),
    ];
    Fixture { files, index }
}

#[test]
fn a_user_index_is_never_curated_and_cant_shadow_a_built_in_source() {
    let mut v = noto_fixture().index;
    v["source_info"]["file_urls"] = json!(["https://fonts.example.org/files/{path}"]);
    v["families"][1]["license"] = json!("Proprietary");
    let url = "https://fonts.example.org/index.json";
    let index = Index::from_user_bytes(v.to_string().as_bytes(), url).unwrap();
    let source = &index.sources()[0];
    assert_eq!((source.id.as_str(), source.curated, source.user_url.as_deref()), ("user:fonts.example.org/notofonts", false, Some(url)));
    assert_eq!(source.warnings.len(), 1);
    let cjk = index.family("Noto Sans CJK Test").unwrap();
    assert!(!cjk.is_curated());
    assert_eq!(cjk.dir(), "user-fonts-example-org-notofonts-6b687c53/noto-sans-cjk-test");
    assert_eq!(index.file_urls(cjk, &cjk.files[0]), [format!("https://fonts.example.org/files/{CJK_PATH}")]);
    // Merged after a built-in source of the ID it claims, it is a separate source.
    let merged = Index::merge([index_of(&noto_fixture().index).unwrap(), index]);
    assert_eq!(merged.sources().len(), 2);
    assert!(merged.family("Noto Sans CJK Test").unwrap().is_curated());
    assert!(Index::from_user_bytes(v.to_string().as_bytes(), "http://fonts.example.org/index.json").is_err());
}

/// A host's index: Test Sans (Bold, Italic) and a variable Test Var, behind an https template.
fn host_index() -> serde_json::Value {
    let mut v = fixture().index;
    v["source"] = json!("fonts-host");
    v["families"] = json!(
        v["families"].as_array().unwrap().iter().filter(|f| ["Test Sans", "Test Var"].contains(&f["family"].as_str().unwrap())).collect::<Vec<_>>()
    );
    v["source_info"] =
        json!({"id": "fonts-host", "name": "The host's fonts", "curated": true, "file_urls": ["https://fonts.host.example/files/{path}"]});
    v.as_object_mut().unwrap().remove("base_url");
    v.as_object_mut().unwrap().remove("fallback_base_url");
    for f in v["families"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("license_path");
    }
    v
}

fn host_index_read() -> Index {
    Index::from_host_bytes(host_index().to_string().as_bytes(), "page").unwrap()
}

#[test]
fn a_named_instance_selects_a_unique_file_after_existing_matches() {
    let mut raw = host_index();
    raw["version"] = json!("1.2");
    let files = &mut raw["families"][1]["files"];
    let mut italic = file_entry(
        "apache/testvar/TestVar-Italic[wdth,wght].ttf",
        &font("Test Var", "Italic", 400),
        "italic",
        400,
        json!([{"tag": "wght", "min": 300, "max": 700}, {"tag": "wdth", "min": 75, "max": 100}]),
        &["TestVar-Italic"],
    );
    italic["instances"] = json!([
        {"name": "Condensed Bold Italic", "coordinates": {"wght": 700, "wdth": 75}},
        {"name": "Display", "coordinates": {"wght": 400, "wdth": 100}},
        {"name": "Text", "coordinates": {"wght": 500, "wdth": 100}},
        {"name": "Book", "coordinates": {"wght": 450, "wdth": 100}}
    ]);
    files[0]["postscript"] = json!(["TestVar-Text"]);
    files[0]["instances"] = json!([{"name": "Display", "coordinates": {"wght": 400}}]);
    files.as_array_mut().unwrap().push(italic);
    let index = Index::from_host_bytes(raw.to_string().as_bytes(), "page").unwrap();
    let family = index.family("Test Var").unwrap();
    assert!(index.find_face("Test Var", "Condensed Bold Italic").unwrap().file.is_italic());
    // Weight and PostScript matches still win over another file's instances.
    assert!(!family.face("Book").unwrap().is_italic());
    assert!(!family.face("Text").unwrap().is_italic());
    assert!(matches!(family.face("Display"), Err(Unavailable::NoStyle { .. })));
    assert!(matches!(family.face("condensed bold italic"), Err(Unavailable::NoStyle { .. })));
    assert!(matches!(family.face("Condensed Light Italic"), Err(Unavailable::NoStyle { .. })));
}

#[test]
fn find_face_uses_source_order_for_named_instances_and_postscript_styles() {
    let mut raw = host_index();
    raw["version"] = json!("1.2");
    raw["families"][1]["files"][0]["instances"] = json!([{"name": "Display", "coordinates": {"wght": 500}}]);
    let named = Index::from_host_bytes(raw.to_string().as_bytes(), "named").unwrap();

    let mut raw = host_index();
    raw["families"][1]["files"][0]["postscript"] = json!(["TestVar-Display", "TestVar-Text"]);
    let postscript = Index::from_host_bytes(raw.to_string().as_bytes(), "ps").unwrap();

    let index = Index::merge([named.clone(), postscript.clone()]);
    assert_eq!(index.find_face("Test Var", "Display").unwrap().family.source, "host:named");
    assert_eq!(index.find_face("Test Var", "Text").unwrap().family.source, "host:ps");

    let reversed = Index::merge([postscript, named]);
    assert_eq!(reversed.find_face("Test Var", "Display").unwrap().family.source, "host:ps");
}

#[test]
fn a_symbol_only_instance_matches_only_its_exact_name() {
    let mut raw = host_index();
    raw["version"] = json!("1.2");
    let file = &mut raw["families"][1]["files"][0];
    // No regular weight, so lookup reaches the instance name.
    file["weight"] = json!(500);
    file["axes"][0]["min"] = json!(500);
    file["postscript"] = json!(["TestVar-+"]);
    file["instances"] = json!([
        {"name": "★", "coordinates": {"wght": 600}},
        {"name": "", "coordinates": {"wght": 700}}
    ]);
    let index = Index::from_host_bytes(raw.to_string().as_bytes(), "page").unwrap();
    let family = index.family("Test Var").unwrap();
    assert!(family.face("★").is_ok());
    assert!(matches!(family.face("☆"), Err(Unavailable::NoStyle { .. })));
    assert!(matches!(family.face(""), Err(Unavailable::NoStyle { .. })));
}

// Invariant: a host's index is its own source, `host:<id>`, and never curated, whatever its file
// declares, so it can't stand in for a built-in source (breaks if: the file's ID or `curated` is
// kept, or `host:` is dropped from the ID). `host_index_read` and the `verify_face` tests below
// read a host's index too.
#[test]
fn a_host_index_is_never_curated_and_cant_shadow_another_source() {
    let v = host_index();
    let index = Index::from_host_bytes(v.to_string().as_bytes(), "page.1").unwrap();
    let source = &index.sources()[0];
    // The file's `curated: true` and its ID `fonts-host` are not kept.
    assert_eq!((source.id.as_str(), source.curated, source.user_url.as_deref()), ("host:page.1", false, None));
    let sans = index.family("Test Sans").unwrap();
    assert_eq!((sans.source.as_str(), sans.is_curated()), ("host:page.1", false));
    let dir = sans.dir().to_string();
    assert!(dir.starts_with("host-page-1-") && dir.ends_with("/test-sans"), "{dir}");
    let face = index.find_face("Test Sans", "Bold").unwrap();
    assert_eq!(index.file_urls(face.family, face.file), ["https://fonts.host.example/files/ofl/testsans/TestSans-Bold.ttf"]);
    // Gzipped, the same.
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gz, v.to_string().as_bytes()).unwrap();
    let zipped = Index::from_host_bytes(&gz.finish().unwrap(), "page.1").unwrap();
    assert_eq!(zipped.sources()[0].id, "host:page.1");
    // An ID that spells a user's (`user:<host>/<id>`) is not a valid declared ID, for a host's index
    // or a user's.
    let mut user_like = v.clone();
    user_like["source"] = json!("user:fonts.host.example/index");
    user_like["source_info"]["id"] = json!("user:fonts.host.example/index");
    let bytes = user_like.to_string().into_bytes();
    assert!(matches!(Index::from_host_bytes(&bytes, "page.1"), Err(IndexError::Invalid(_))));
    assert!(Index::from_user_bytes(&bytes, "https://fonts.host.example/index.json").is_err());
    // One that merely looks like one, with no colon, is accepted and the source is still `host:<id>`.
    user_like["source"] = json!("user-fonts.host.example/index");
    user_like["source_info"]["id"] = json!("user-fonts.host.example/index");
    let user_like = Index::from_host_bytes(user_like.to_string().as_bytes(), "page.1").unwrap();
    assert_eq!((user_like.sources()[0].id.as_str(), user_like.sources()[0].user_url.as_deref()), ("host:page.1", None));
    // A host's index that declares a built-in source's ID is still its own source.
    let mut google = v.clone();
    google["source"] = json!(GOOGLE_FONTS);
    google["source_info"]["id"] = json!(GOOGLE_FONTS);
    let merged = Index::merge([index_of(&fixture().index).unwrap(), Index::from_host_bytes(google.to_string().as_bytes(), "page.1").unwrap()]);
    assert_eq!(merged.sources().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), [GOOGLE_FONTS, "host:page.1"]);
    assert!(merged.problems().is_empty());
    assert!(merged.family("Test Sans").unwrap().is_curated(), "lookups prefer the built-in source");
    assert!(!merged.family_from("host:page.1", "Test Sans").unwrap().is_curated());
    // One face at a time is an index too.
    let mut one = v.clone();
    one["families"] = json!([v["families"][0]]);
    one["families"][0]["files"] = json!([v["families"][0]["files"][0]]);
    assert_eq!(Index::from_host_bytes(one.to_string().as_bytes(), "one").unwrap().families()[0].files.len(), 1);
}

#[test]
fn a_host_index_is_refused_whole_by_the_rules_of_a_users() {
    let good = host_index();
    let with = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut v = good.clone();
        edit(&mut v);
        v.to_string().into_bytes()
    };
    let refused = [
        with(&|v| v["families"][0]["files"][1]["sha256"] = json!("0".repeat(63))),
        with(&|v| v["families"][0]["files"][1]["sha256"] = json!("A".repeat(64))),
        with(&|v| v["source_info"]["file_urls"] = json!(["http://fonts.host.example/files/{path}"])),
        with(&|v| v["source_info"]["file_urls"] = json!(["https://fonts.host.example/files/"])),
        with(&|v| v["families"][1]["files"][0]["path"] = json!("../outside/Evil.ttf")),
        with(&|v| v["families"][1]["files"][0]["path"] = json!("/etc/Evil.ttf")),
        with(&|v| v["families"][1]["files"][0]["path"] = json!("a\\b/Evil.ttf")),
        with(&|v| v["families"][1]["files"][0]["size"] = json!(0)),
        with(&|v| v["version"] = json!("2.0")),
        // A collection is held to the rules first, then left out.
        with(&|v| v["families"][1]["files"][0]["path"] = json!("../outside/Evil.ttc")),
        with(&|v| {
            v["families"][1]["files"][0]["path"] = json!("ofl/testvar/Var.otc");
            v["families"][1]["files"][0]["sha256"] = json!("0".repeat(63));
        }),
        with(&|v| {
            let mut copy = v["families"][0].clone();
            copy["files"] = json!([{"path": "ofl/other/x.ttc", "size": 5, "sha256": "0".repeat(64), "weight": 400, "style": "normal", "width": 100.0, "postscript": []}]);
            v["families"].as_array_mut().unwrap().push(copy);
        }),
        b"not json".to_vec(),
    ];
    for bytes in &refused {
        assert!(Index::from_host_bytes(bytes, "page").is_err(), "{}", String::from_utf8_lossy(bytes));
        // The rules are a user's: the same bytes are refused there too.
        assert!(Index::from_user_bytes(bytes, "https://fonts.host.example/index.json").is_err());
    }
    let ok = good.to_string().into_bytes();
    assert!(Index::from_host_bytes(&ok, "page").is_ok());
    // The host's own name for the index is checked.
    for id in ["", ".hidden", "a/b", "a b", "a:b", "é", &"x".repeat(65)] {
        assert!(matches!(Index::from_host_bytes(&ok, id), Err(IndexError::Invalid(_))), "{id:?}");
    }
    assert!(Index::from_host_bytes(&ok, &"x".repeat(64)).is_ok());
}

/// Sets the limit on an index's files for this thread until dropped (then back to what it was), even if the test panics.
struct FileLimit(usize);

impl FileLimit {
    fn set(limit: usize) -> Self {
        FileLimit(crate::source::TEST_MAX_FILES.replace(limit))
    }
}

impl Drop for FileLimit {
    fn drop(&mut self) {
        crate::source::TEST_MAX_FILES.set(self.0);
    }
}

// Invariant: a host's index leaves out a collection file, and a family with no other file, with a
// warning, since `verify_face` refuses every collection; the rest of the index loads, and a
// user's index keeps the collection (breaks if: the host check is dropped, or refuses the index).
#[test]
fn a_host_index_leaves_out_collections_with_a_warning() {
    let user = |bytes: &[u8]| Index::from_user_bytes(bytes, "https://fonts.host.example/index.json").unwrap();
    // What distinguishes the forms of the warning is the text before its reason.
    let form = |w: &str| w.split(':').next().unwrap().to_string();
    let mut one = String::new();
    for path in ["ofl/testsans/TestSans-Bold.ttc", "ofl/testsans/TestSans-Bold.OTC"] {
        let mut v = host_index();
        let kept = v["families"][0]["files"].as_array().unwrap().len();
        v["families"][0]["files"][1]["path"] = json!(path);
        let bytes = v.to_string().into_bytes();
        let index = Index::from_host_bytes(&bytes, "page").unwrap();
        assert_eq!(index.family("Test Sans").unwrap().files.len(), kept - 1, "{path}");
        assert!(index.family("Test Var").is_some());
        let warnings = &index.sources()[0].warnings;
        assert!(warnings.len() == 1 && warnings[0].contains("Test Sans") && warnings[0].contains("TestSans-Bold."), "{warnings:?}");
        one = warnings[0].clone();
        assert_eq!(user(&bytes).family("Test Sans").unwrap().files.len(), kept, "{path}");
    }
    // Two collections of three files: the warning's form differs from one file's.
    let mut v = host_index();
    let kept_path = v["families"][0]["files"][0]["path"].as_str().unwrap().to_string();
    let kept_name = kept_path.rsplit('/').next().unwrap().to_string();
    v["families"][0]["files"][1]["path"] = json!("ofl/testsans/A.ttc");
    v["families"][0]["files"][2]["path"] = json!("ofl/testsans/B.ttc");
    let index = Index::from_host_bytes(v.to_string().as_bytes(), "page").unwrap();
    let two = &index.sources()[0].warnings[0];
    assert!(two.contains("A.ttc") && two.contains("B.ttc") && !two.contains(&kept_name), "{two}");
    assert_ne!(form(two), form(&one));
    // A family with only collections is left out whole.
    let mut v = host_index();
    v["families"][1]["files"][0]["path"] = json!("ofl/testvar/TestVar[wght].ttc");
    let bytes = v.to_string().into_bytes();
    let index = Index::from_host_bytes(&bytes, "page").unwrap();
    assert!(index.family("Test Var").is_none() && index.family("Test Sans").is_some());
    let whole = index.sources()[0].warnings.iter().find(|w| w.contains("Test Var")).unwrap();
    assert!(whole.contains("TestVar[wght].ttc"), "{whole}");
    assert!(form(whole).contains("Test Var") && form(whole) != form(two) && form(whole) != form(&one).replace("Test Sans", "Test Var"), "{whole}");
    assert!(user(&bytes).family("Test Var").is_some());
    // The warning names the first three collections and counts the rest.
    let many = |n: usize| {
        let mut v = host_index();
        let mut fam = v["families"][0].clone();
        fam["family"] = json!("Test Many");
        let file = fam["files"][0].clone();
        fam["files"] = json!(
            (0..n)
                .map(|i| {
                    let mut f = file.clone();
                    f["path"] = json!(format!("ofl/testmany/Many-{i}.ttc"));
                    f
                })
                .collect::<Vec<_>>()
        );
        v["families"].as_array_mut().unwrap().push(fam);
        v.to_string().into_bytes()
    };
    let index = Index::from_host_bytes(&many(4), "page").unwrap();
    let warning = index.sources()[0].warnings.iter().find(|w| w.contains("Test Many")).unwrap();
    assert_eq!(warning.matches(".ttc").count(), 3, "{warning}");
    assert!(["Many-0.ttc", "Many-1.ttc", "Many-2.ttc"].iter().all(|n| warning.contains(n)) && !warning.contains("Many-3.ttc"), "{warning}");
    assert!(warning.contains("1 more"), "{warning}");
    // Exactly three are all named, with no count of the rest.
    let index = Index::from_host_bytes(&many(3), "page").unwrap();
    let warning = index.sources()[0].warnings.iter().find(|w| w.contains("Test Many")).unwrap();
    assert!(warning.contains("Many-2.ttc") && !warning.contains("more"), "{warning}");
    // A long path shows its file name, not a prefix of the path.
    let mut v = host_index();
    let dir = ["a".repeat(60), "b".repeat(60), "c".repeat(60)].join("/");
    v["families"][0]["files"][1]["path"] = json!(format!("{dir}/Long.ttc"));
    let index = Index::from_host_bytes(v.to_string().as_bytes(), "page").unwrap();
    assert!(index.sources()[0].warnings[0].contains("Long.ttc"), "{:?}", index.sources()[0].warnings);
    // Every file counts toward the limit, collections too: the user's rule, exactly.
    let base: usize = host_index_read().families().iter().map(|f| f.files.len()).sum();
    let limit = base + 8;
    let _reset = FileLimit::set(limit);
    let user = |bytes: &[u8]| Index::from_user_bytes(bytes, "https://fonts.host.example/index.json");
    let over = many(limit - base + 1);
    assert!(matches!(Index::from_host_bytes(&over, "page"), Err(IndexError::Invalid(m)) if m == "too many files"));
    assert!(matches!(user(&over), Err(IndexError::Invalid(m)) if m == "too many files"));
    let at = many(limit - base);
    Index::from_host_bytes(&at, "page").unwrap();
    user(&at).unwrap();
}

/// The Test Sans family of [`host_index`] and its `style` file's entry, made to describe `bytes`
/// instead (its size and sha256), as an index that lists the wrong file would.
fn entry_for(index: &Index, style: &str, bytes: &[u8]) -> (Family, FontFile) {
    let face = index.find_face("Test Sans", style).unwrap();
    let mut file = face.file.clone();
    file.size = bytes.len() as u64;
    file.sha256 = sha256_hex(bytes);
    (face.family.clone(), file)
}

// Invariant: a collection is refused by `verify_face` even when its size and sha256 are the
// entry's (breaks if: the `ttcf` check is dropped, so the error becomes `NotAFont` instead of `Collection`).
#[test]
fn a_collection_is_refused_by_verify_face() {
    let index = host_index_read();
    let mut bytes = b"ttcf".to_vec();
    bytes.extend_from_slice(&[0, 2, 0, 0, 0, 0, 0, 0]);
    let (family, file) = entry_for(&index, "Bold", &bytes);
    assert_eq!(verify_face(&family, &file, &bytes), Err(VerifyError::Collection));
    // The size and sha256 are checked first.
    let (_, mut other) = entry_for(&index, "Bold", &bytes);
    other.size += 1;
    assert!(matches!(verify_face(&family, &other, &bytes), Err(VerifyError::Size { .. })));
    let (_, mut wrong) = entry_for(&index, "Bold", &bytes);
    wrong.sha256 = "0".repeat(64);
    assert_eq!(verify_face(&family, &wrong, &bytes), Err(VerifyError::Sha256));
}

// Invariant: a file with the index's sha256 is still refused when it is not the family or the
// PostScript name its entry says (breaks if: the family check or the
// PostScript check is dropped or loosened to accept a lookalike). Either
// the typographic or the legacy name may be the family, and a name past 1,024 characters is not
// cut short and compared.
#[test]
fn a_face_must_be_the_family_and_postscript_name_its_entry_says() {
    let index = host_index_read();
    let bold = Spec { style: "Bold", weight: 700, ..Spec::default() };
    // Each file below has the sha256 and size its entry lists, as a wrong index would give.
    let check = |spec: Spec<'_>| {
        let bytes = font_as(&spec);
        let (family, file) = entry_for(&index, "Bold", &bytes);
        verify_face(&family, &file, &bytes)
    };
    assert_eq!(check(Spec { ..bold }), Ok(()));
    assert!(matches!(check(Spec { family: "Other Sans", ..bold }), Err(VerifyError::Family { .. })));
    // The legacy name alone is enough; so is the typographic name beside another legacy one.
    assert_eq!(check(Spec { family: "Test Sans Bold", typographic: Some("Test Sans"), postscript: "TestSans-Bold", ..bold }), Ok(()));
    assert_eq!(check(Spec { typographic: Some("Test Sans Typographic"), ..bold }), Ok(()));
    // A family name followed by more than 1,024 characters is not the family.
    let long = format!("Test Sans{}", " ".repeat(1100));
    assert!(matches!(check(Spec { family: &long, postscript: "TestSans-Bold", ..bold }), Err(VerifyError::Family { .. })));
    assert!(matches!(check(Spec { postscript: "TestSansLookalike-Bold", ..bold }), Err(VerifyError::PostScript { .. })));
    // The Bold file for the Regular entry: another style's PostScript name.
    let bytes = font_as(&bold);
    let (family, file) = entry_for(&index, "Regular", &bytes);
    assert!(matches!(verify_face(&family, &file, &bytes), Err(VerifyError::PostScript { .. })));
}

// Invariant: with no PostScript names, how a generator reads a font's OS/2 and head fields is
// accepted and nothing else is (breaks if: a reading is dropped or widened: the legacy classes
// 250 and 275, class 0 as 1 or 100, a width class past 9, either reading of the italic flag, an
// axis stopping its comparison's skip, or the PostScript names stopping the comparison).
#[test]
fn without_postscript_names_a_style_is_one_of_the_files_readings() {
    let index = host_index_read();
    let check = |spec: Spec<'_>, edit: &dyn Fn(&mut FontFile)| {
        let bytes = font_as(&spec);
        let (family, mut file) = entry_for(&index, "Regular", &bytes);
        file.postscript.clear();
        edit(&mut file);
        verify_face(&family, &file, &bytes)
    };
    let style = |r: Result<(), VerifyError>| matches!(r, Err(VerifyError::Style { .. }));
    let spec = Spec::default;
    assert_eq!(check(spec(), &|_| {}), Ok(()));
    // Weight: the class, or the CSS weight of a legacy class; class 0 is 1.
    assert_eq!(check(Spec { weight: 250, ..spec() }, &|f| f.weight = 100), Ok(()));
    assert_eq!(check(Spec { weight: 250, ..spec() }, &|f| f.weight = 250), Ok(()));
    assert_eq!(check(Spec { weight: 275, ..spec() }, &|f| f.weight = 200), Ok(()));
    assert_eq!(check(Spec { weight: 0, ..spec() }, &|f| f.weight = 1), Ok(()));
    assert!(style(check(Spec { weight: 300, ..spec() }, &|f| f.weight = 100)));
    assert!(style(check(Spec { weight: 250, ..spec() }, &|f| f.weight = 200)));
    // Width: the class's percentage; outside 1 to 9 the end or 100.
    assert_eq!(check(Spec { width_class: 0, ..spec() }, &|f| f.width = 100.0), Ok(()));
    assert_eq!(check(Spec { width_class: 0, ..spec() }, &|f| f.width = 50.0), Ok(()));
    assert_eq!(check(Spec { width_class: 12, ..spec() }, &|f| f.width = 100.0), Ok(()));
    assert_eq!(check(Spec { width_class: 12, ..spec() }, &|f| f.width = 200.0), Ok(()));
    assert!(style(check(Spec { width_class: 12, ..spec() }, &|f| f.width = 150.0)));
    assert!(style(check(Spec { width_class: 3, ..spec() }, &|f| f.width = 100.0)));
    assert_eq!(check(Spec { width_class: 3, ..spec() }, &|f| f.width = 75.2), Ok(()));
    // Italic: fsSelection italic or oblique, or fsSelection italic or head's macStyle.
    let italic = |f: &mut FontFile| f.style = "italic".into();
    assert_eq!(check(Spec { italic: true, ..spec() }, &italic), Ok(()));
    assert_eq!(check(Spec { oblique: true, ..spec() }, &italic), Ok(()));
    assert_eq!(check(Spec { mac_italic: true, ..spec() }, &italic), Ok(()));
    // An `ital` axis in the entry skips the comparison: an upright file passes an italic entry.
    let italic_axis = |f: &mut FontFile| {
        italic(f);
        f.axes = vec![Axis { tag: "ital".into(), min: 0.0, max: 1.0 }];
    };
    let axes: &[(&[u8; 4], f32, f32, f32)] = &[(b"ital", 0.0, 0.0, 1.0)];
    assert_eq!(check(Spec { axes, ..spec() }, &italic_axis), Ok(()));
    assert!(style(check(spec(), &italic)), "an upright file is not an italic entry's");
    assert!(style(check(Spec { italic: true, ..spec() }, &|_| {})), "an italic file is not an upright entry's");
    // Without an OS/2 table: the weight is bold or regular by macStyle, the width 100, the italic
    // flag macStyle's.
    let bare = |bold, italic| Spec { no_os2: true, mac_bold: bold, mac_italic: italic, ..spec() };
    assert_eq!(check(bare(false, false), &|_| {}), Ok(()));
    assert_eq!(check(bare(true, true), &|f| (f.weight, f.style) = (700, "italic".into())), Ok(()));
    assert!(style(check(bare(true, false), &|_| {})));
    assert!(style(check(bare(false, false), &|f| f.weight = 700)));
    assert!(style(check(bare(false, false), &|f| f.width = 75.0)));
    // A variable file's entry gives the default instance's or a convention's: its axes skip the
    // comparison of what they cover, and only that.
    let variable = |f: &mut FontFile| {
        f.weight = 100;
        f.axes = vec![Axis { tag: "wght".into(), min: 100.0, max: 900.0 }, Axis { tag: "wdth".into(), min: 50.0, max: 200.0 }];
    };
    let axes: &[(&[u8; 4], f32, f32, f32)] = &[(b"wght", 100.0, 100.0, 900.0), (b"wdth", 50.0, 100.0, 200.0)];
    assert_eq!(check(Spec { weight: 400, axes, ..spec() }, &variable), Ok(()));
    assert_eq!(check(Spec { width_class: 3, axes, ..spec() }, &variable), Ok(()));
    let narrower = |f: &mut FontFile| {
        variable(f);
        f.axes.retain(|a| a.tag != "wght");
    };
    let axes: &[(&[u8; 4], f32, f32, f32)] = &[(b"wdth", 50.0, 100.0, 200.0)];
    assert!(style(check(Spec { weight: 400, axes, ..spec() }, &narrower)));
    // With PostScript names listed, the weight, width and italic flag are not compared.
    let bytes = font_as(&Spec { weight: 300, width_class: 3, italic: true, postscript: "TestSans-Regular", ..spec() });
    let (family, file) = entry_for(&index, "Regular", &bytes);
    assert_eq!(verify_face(&family, &file, &bytes), Ok(()));
}

// Invariant: a style error names only the attributes compared and failed, not one an axis
// exempts (breaks if: the message lists the weight, width and italic flag whatever differs).
#[test]
fn a_style_error_names_only_what_was_compared_and_failed() {
    let index = host_index_read();
    let check = |spec: Spec<'_>, edit: &dyn Fn(&mut FontFile)| {
        let bytes = font_as(&spec);
        let (family, mut file) = entry_for(&index, "Regular", &bytes);
        file.postscript.clear();
        edit(&mut file);
        verify_face(&family, &file, &bytes)
    };
    let spec = Spec::default;
    // A `wdth` axis exempts the width: only the weight is named.
    let axes: &[(&[u8; 4], f32, f32, f32)] = &[(b"wdth", 50.0, 100.0, 200.0)];
    let width_axis = |f: &mut FontFile| {
        (f.weight, f.width) = (100, 75.0);
        f.axes = vec![Axis { tag: "wdth".into(), min: 50.0, max: 200.0 }];
    };
    let Err(VerifyError::Style { expected, found }) = check(Spec { weight: 400, axes, ..spec() }, &width_axis) else { panic!("not a style") };
    assert!(expected.contains("weight") && found.contains("weight"), "{expected} / {found}");
    assert!(!expected.contains("width") && !found.contains("width"), "{expected} / {found}");
    // Both attributes differ: both are named.
    let Err(VerifyError::Style { expected, found }) = check(Spec { width_class: 3, ..spec() }, &|f| (f.weight, f.width) = (700, 100.0)) else {
        panic!("not a style")
    };
    assert!(["weight", "width"].iter().all(|a| expected.contains(a) && found.contains(a)), "{expected} / {found}");
    assert!(!expected.contains("italic") && !found.contains("upright"), "{expected} / {found}");
    // An italic entry for an upright file: the readings agree, so each is said once.
    let Err(VerifyError::Style { expected, found }) = check(spec(), &|f| f.style = "italic".into()) else { panic!("not a style") };
    assert!(expected.contains("italic") && !expected.contains("weight") && !found.contains("weight"), "{expected} / {found}");
    assert_eq!(found.matches("upright").count(), 1, "the readings agree, so it is said once: {found}");
}

// Invariant: a file is variable exactly when its entry lists axes, with at least each axis's
// range (breaks if: either direction of the static/variable check, the range comparison, or the
// lookup of an axis by tag changes).
#[test]
fn a_variable_file_must_have_the_axes_its_entry_lists() {
    let index = host_index_read();
    let family = index.family("Test Var").unwrap();
    let entry = |bytes: &[u8]| {
        let mut file = family.files[0].clone();
        file.size = bytes.len() as u64;
        file.sha256 = sha256_hex(bytes);
        file
    };
    let var =
        |axes: &'static [(&'static [u8; 4], f32, f32, f32)]| Spec { family: "Test Var", postscript: "TestVar-Regular", axes, ..Spec::default() };
    let right = font_as(&var(&[(b"wght", 300.0, 400.0, 700.0)]));
    assert_eq!(verify_face(family, &entry(&right), &right), Ok(()));
    let wider = font_as(&var(&[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 100.0)]));
    assert_eq!(verify_face(family, &entry(&wider), &wider), Ok(()), "a file may reach more than its entry says");
    let narrow = font_as(&var(&[(b"wght", 400.0, 400.0, 700.0)]));
    assert!(matches!(verify_face(family, &entry(&narrow), &narrow), Err(VerifyError::Axis { tag, .. }) if tag == "wght"));
    let other_axis = font_as(&var(&[(b"wdth", 75.0, 100.0, 100.0)]));
    assert!(matches!(verify_face(family, &entry(&other_axis), &other_axis), Err(VerifyError::Axis { tag, .. }) if tag == "wght"));
    let static_file = font_as(&var(&[]));
    assert!(matches!(verify_face(family, &entry(&static_file), &static_file), Err(VerifyError::Style { .. })));
    // A static entry is not met by a variable file.
    let variable_bold = font_as(&Spec { style: "Bold", weight: 700, axes: &[(b"wght", 300.0, 700.0, 700.0)], ..Spec::default() });
    let (sans, static_entry) = entry_for(&index, "Bold", &variable_bold);
    assert!(matches!(verify_face(&sans, &static_entry, &variable_bold), Err(VerifyError::Style { .. })));
}

// Invariant: damaged or hostile font bytes make `verify_face` answer, never panic: every prefix of
// a font and each byte of it set to 0x00 and to 0xFF, each against two entries that list the
// bytes' own size and sha256, so the checks after it are reached: one with a PostScript name and
// one with none, which reaches the comparison of the style; the font has a `head` table, so that
// is mutated too (breaks if: a table read or a name record is trusted). One small font: the sweep is quadratic in its size.
#[test]
fn hostile_font_bytes_never_panic_verify_face() {
    let index = host_index_read();
    let original = font_as(&Spec {
        style: "Bold",
        weight: 700,
        mac_italic: true,
        typographic: Some("Test Sans"),
        axes: &[(b"wght", 300.0, 700.0, 700.0)],
        ..Spec::default()
    });
    let check = |bytes: &[u8]| {
        let (family, mut file) = entry_for(&index, "Bold", bytes);
        file.axes = vec![Axis { tag: "wght".into(), min: 300.0, max: 700.0 }];
        let mut bare = file.clone();
        bare.postscript.clear();
        (verify_face(&family, &file, bytes).is_ok(), verify_face(&family, &bare, bytes).is_ok())
    };
    assert_eq!(check(&original), (true, true), "the unchanged file passes both entries, so the sweep reaches the checks");
    for end in 0..original.len() {
        check(&original[..end]);
    }
    for at in 0..original.len() {
        for byte in [0x00, 0xFF] {
            let mut bytes = original.clone();
            bytes[at] = byte;
            check(&bytes);
        }
    }
}

#[test]
fn two_source_addresses_are_the_same_when_the_request_is() {
    let address = "https://example.com/index.json?v=1";
    for same in [
        "https://example.com/index.json?v=1#top",
        "https://example.com/index.json?v=1#",
        "https://EXAMPLE.com:443/index.json?v=1",
        "https://example.com:/index.json?v=1",
    ] {
        assert!(is_source_address(same) && same_source_address(address, same) && same_source_address(same, address), "{same}");
    }
    for other in [
        "https://example.com/index.json",
        "https://example.com/index.json?v=2",
        "https://example.com/Index.json?v=1",
        "https://example.com:8443/index.json?v=1",
        "https://example.org/index.json?v=1",
    ] {
        assert!(is_source_address(other) && !same_source_address(address, other), "{other}");
    }
    assert!(same_source_address("https://example.com#a/b", "https://example.com/"));
    assert!(same_source_address("https://example.com?q", "https://example.com/?q"));
    assert!(same_source_address("https://[::1]:443/x", "https://[::1]/x#y"));
    assert!(same_source_address("https://[2001:db8::1]/x", "https://[2001:0DB8:0:0:0:0:0:1]:443/x"));
    assert!(!same_source_address("https://[2001:db8::1]/x", "https://[2001:db8::2]/x"));
    assert!(same_source_address("not an address", "not an address") && !same_source_address("not an address", "nor this"));
}

/// Cancels a call that waits for the store's lock, which the test holds, and checks that the wait ends. `waiting` is the
/// receiver of `FontStore::lock_contended`: it hears of every failed try of the lock, so the check needs no clock.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn cancel_the_wait(cancel: &Cancel, waiting: &std::sync::mpsc::Receiver<bool>) {
    let check = |looks_for_a_cancel: bool| assert!(looks_for_a_cancel, "the call waits for the lock without looking for a cancel");
    check(waiting.recv().expect("the call reached the held lock"));
    cancel.cancel();
    waiting.try_iter().for_each(check);
    // The try that was under way at the cancel can still fail. The channel closes when the call ends and drops the store.
    waiting.iter().take(1).for_each(check);
    assert_eq!(waiting.iter().next(), None, "the call kept waiting for the lock after the cancel");
}

#[cfg(not(target_arch = "wasm32"))]
mod store {
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use craft_font_catalog::{Catalog, FontEnv, Os};

    use super::*;

    /// What the server answers for a path.
    #[derive(Clone)]
    enum Reply {
        Ok(Vec<u8>),
        Status(u16),
    }

    /// A local HTTP server for `/cdn/` (jsDelivr) and `/raw/` (raw GitHub).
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
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let (r, l) = (r.clone(), l.clone());
                    std::thread::spawn(move || answer(stream, &r, &l));
                }
            });
            Self { base, routes, log }
        }

        fn serve(&self, prefix: &str, path: &str, reply: Reply) {
            self.routes.lock().unwrap().insert(format!("/{prefix}/{path}"), reply);
        }

        /// The fixture's files on both hosts.
        fn serve_fixture(&self, f: &Fixture) {
            for (path, bytes) in &f.files {
                self.serve("cdn", &format!("gh/google/fonts@{COMMIT}/{path}"), Reply::Ok(bytes.clone()));
                self.serve("raw", &format!("google/fonts/{COMMIT}/{path}"), Reply::Ok(bytes.clone()));
            }
        }

        fn requests(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }

        fn client(&self) -> Client {
            let t = Timeouts { connect: Duration::from_secs(2), response: Duration::from_secs(5), overall: Duration::from_secs(10) };
            Client::for_tests(
                t,
                vec![
                    ("https://cdn.jsdelivr.net/".into(), format!("{}cdn/", self.base)),
                    ("https://raw.githubusercontent.com/".into(), format!("{}raw/", self.base)),
                    ("https://fonts.example.org/".into(), format!("{}user/", self.base)),
                ],
            )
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
        let reply = routes.lock().unwrap().get(&path).cloned().unwrap_or(Reply::Status(404));
        match reply {
            Reply::Ok(body) => {
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
            Reply::Status(code) => {
                let _ = write!(s, "HTTP/1.1 {code} Nope\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope");
            }
        }
    }

    fn temp(name: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("craft-font-store-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> =
            std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    /// No font files, staged downloads or family folders anywhere in the store.
    fn assert_no_family_files(dir: &Path) {
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let name = e.file_name().to_string_lossy().into_owned();
                    assert!(["settings.json", ".lock"].contains(&name.as_str()), "left behind: {}", p.display());
                }
            }
        }
        assert!(!dir.join("testsans").exists());
        assert!(entries(&dir.join(".staging")).is_empty(), "{:?}", entries(&dir.join(".staging")));
    }

    fn user_store(server: &Server, dir: &Path) -> FontStore {
        let store = FontStore::new(dir.to_path_buf(), Caller::User).with_client(server.client());
        store.enable_network().unwrap();
        store
    }

    fn none(_: Progress) {}

    #[test]
    fn canceling_an_install_stops_waiting_for_the_store_lock() {
        let server = Server::start();
        let fixture = fixture();
        server.serve_fixture(&fixture);
        let index = index_of(&fixture.index).unwrap();
        let dir = temp("cancel-lock");
        let mut store = user_store(&server, &dir).with_preview_env(None);
        let holder = FontStore::new(dir.clone(), Caller::User);
        let lock = holder.lock().unwrap();
        let cancel = Cancel::new();
        let flag = cancel.clone();
        let (contended, waiting) = std::sync::mpsc::channel();
        store.lock_contended = Some(contended);
        let installer = std::thread::spawn(move || store.install_family(&index, index.family("Test Sans").unwrap(), &flag, &mut none));

        cancel_the_wait(&cancel, &waiting);
        let result = installer.join().unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        drop(lock);
        assert_no_family_files(&dir);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preview_service_is_a_mirror_tried_first() {
        let server = Server::start();
        let f = fixture();
        server.serve_fixture(&f);
        let index = index_of(&f.index).unwrap();
        let face = index.find_face("Test Sans", "Bold").unwrap();
        let sha = face.file.sha256.clone();
        let dir = temp("mirror");
        let user = FontStore::new(dir.clone(), Caller::User).with_client(server.client()).with_preview_env(None);
        user.enable_network().unwrap();

        // No service: only the index's URLs.
        user.install_face(&index, face, &Cancel::new(), &mut none).unwrap();
        assert!(server.requests().iter().all(|r| !r.starts_with("/mirror/")));
        user.remove_family(&face.family.source, &face.family.family).unwrap();
        let before = server.requests().len();

        // A service answering with the right bytes is the only request for the file.
        let bytes = f.files.iter().find(|(p, _)| p == &face.file.path).unwrap().1.clone();
        server.serve("mirror", &format!("v1/files/{sha}"), Reply::Ok(bytes));
        user.set_preview_service(Some(&format!("{}mirror/", server.base))).unwrap();
        user.install_face(&index, face, &Cancel::new(), &mut none).unwrap();
        let after = server.requests()[before..].to_vec();
        assert_eq!(after.first().map(String::as_str), Some(format!("/mirror/v1/files/{sha}").as_str()));
        assert!(after.iter().all(|r| !r.starts_with("/cdn/") || r.contains("LICENSE") || r.contains("OFL")), "{after:?}");
        user.remove_family(&face.family.source, &face.family.family).unwrap();

        // The mirror is plain http to 127.0.0.1 and is fetched by a client that is https only
        // for everything else.
        let strict = {
            let mut c = Client::new(Timeouts::default());
            c.rewrite = vec![
                ("https://cdn.jsdelivr.net/".into(), format!("{}cdn/", server.base)),
                ("https://raw.githubusercontent.com/".into(), format!("{}raw/", server.base)),
            ];
            c
        };
        let strict_user = FontStore::new(dir.clone(), Caller::User).with_client(strict).with_preview_env(None);
        server.serve("mirror", &format!("v1/files/{sha}"), Reply::Ok(f.files.iter().find(|(p, _)| p == &face.file.path).unwrap().1.clone()));
        let before = server.requests().len();
        // The licence has no mirror address here, and its index URLs are refused, so the install
        // fails; the file itself came from the mirror and nothing else was requested.
        let err = strict_user.install_face(&index, face, &Cancel::new(), &mut none).unwrap_err();
        let licence = face.family.license_file_name().unwrap();
        assert!(matches!(&err, Error::Download { what, .. } if what == licence), "{err:?}");
        assert_eq!(server.requests()[before..], [format!("/mirror/v1/files/{sha}")]);

        // Bytes that fail the sha256 fall through to the index's URLs.
        server.serve("mirror", &format!("v1/files/{sha}"), Reply::Ok(b"not the font".to_vec()));
        user.install_face(&index, face, &Cancel::new(), &mut none).unwrap();
        assert!(user.is_installed(face.family, face.file));

        // A family from a source the user added never goes to the service.
        let added = Index::from_user_bytes(f.index.to_string().as_bytes(), "https://fonts.example.org/index.json").unwrap();
        let face = added.find_face("Test Sans", "Bold").unwrap();
        let before = server.requests().len();
        user.legal_text(&added, face.family, crate::LegalText::License, &Cancel::new()).unwrap();
        user.install_face(&added, face, &Cancel::new(), &mut none).unwrap();
        assert!(server.requests()[before..].iter().all(|r| !r.starts_with("/mirror/")), "{:?}", &server.requests()[before..]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn preview_service_setting_is_user_only_and_https() {
        let dir = temp("service");
        let user = FontStore::new(dir.clone(), Caller::User).with_preview_env(None);
        let agent = FontStore::new(dir.clone(), Caller::Agent).with_preview_env(None);
        assert!(matches!(agent.set_preview_service(Some("https://fonts.example.com")), Err(Error::NotAllowed)));
        assert!(matches!(user.set_preview_service(Some("http://fonts.example.com")), Err(Error::BadServiceUrl(_))));
        assert!(matches!(user.set_preview_service(Some("ftp://fonts.example.com")), Err(Error::BadServiceUrl(_))));
        assert!(matches!(user.set_preview_service(Some("https://user@fonts.example.com")), Err(Error::BadServiceUrl(_))));
        assert!(matches!(user.set_preview_service(Some("http://localhost:8080/")), Err(Error::BadServiceUrl(_))));
        user.set_preview_service(Some("http://[::1]:8080/")).unwrap();
        assert_eq!(crate::check_preview_service(" http://127.0.0.1:9/x/ ").as_deref().ok(), Some("http://127.0.0.1:9/x"));
        assert!(matches!(crate::check_preview_service("https://fonts.example.com/?k=v"), Err(Error::BadServiceUrl(_))));
        user.set_preview_service(Some("https://fonts.example.com/")).unwrap();
        assert_eq!(agent.preview_service().as_deref(), Some("https://fonts.example.com"));
        user.set_preview_service(None).unwrap();
        assert_eq!(agent.preview_service(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_preview_service_that_refuses_connections_is_tried_once_per_install() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        // Takes each connection and drops it unanswered: a network failure.
        std::thread::spawn(move || {
            for _ in listener.incoming() {
                count.fetch_add(1, Ordering::Relaxed);
            }
        });
        let server = Server::start();
        let f = fixture();
        server.serve_fixture(&f);
        let index = index_of(&f.index).unwrap();
        let family = index.family("Test Sans").unwrap();
        let dir = temp("down-mirror");
        let client = server.client();
        let user = FontStore::new(dir.clone(), Caller::User).with_client(client.clone()).with_preview_env(None);
        user.enable_network().unwrap();
        user.set_preview_service(Some(&format!("http://127.0.0.1:{port}"))).unwrap();
        user.install_family(&index, family, &Cancel::new(), &mut none).unwrap();
        // Three files and a licence, one attempt at the mirror.
        assert_eq!(accepted.load(Ordering::Relaxed), 1);
        assert!(client.service_is_down(&format!("http://127.0.0.1:{port}")));
        assert!(!client.service_is_down("https://fonts.example.com"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mirror_bytes_that_fail_the_check_are_not_a_corrupt_file_when_the_index_is_unreachable() {
        let server = Server::start();
        let f = fixture();
        let index = index_of(&f.index).unwrap();
        let face = index.find_face("Test Sans", "Bold").unwrap();
        server.serve("mirror", &format!("v1/files/{}", face.file.sha256), Reply::Ok(b"not the font".to_vec()));
        let dir = temp("bad-mirror");
        let user = FontStore::new(dir.clone(), Caller::User).with_client(server.client()).with_preview_env(None);
        user.enable_network().unwrap();
        user.set_preview_service(Some(&format!("{}mirror/", server.base))).unwrap();
        // The index's URLs are not served: they fail, so every reason is reported.
        match user.install_face(&index, face, &Cancel::new(), &mut none) {
            Err(Error::Download { reasons, .. }) => assert!(reasons.len() > 1 && reasons[0].contains("127.0.0.1"), "{reasons:?}"),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_client_with_other_timeouts_shares_the_down_state() {
        let client = Client::default();
        let short =
            client.with_timeouts(Timeouts { connect: Duration::from_secs(1), response: Duration::from_secs(1), overall: Duration::from_secs(2) });
        client.mark_service_down("https://fonts.example.com");
        assert!(short.service_is_down("https://fonts.example.com/v1/x"));
    }

    #[test]
    fn a_service_marked_down_does_not_block_another() {
        let server = Server::start();
        server.serve("b", "x", Reply::Ok(b"ok".to_vec()));
        let client = server.client();
        client.mark_service_down("https://fonts.example.com/a");
        assert!(client.service_is_down("https://Fonts.example.com/b"));
        let url = format!("{}b/x", server.base);
        assert_eq!(client.get_from_service(&url, 100, &Cancel::new(), &mut |_| {}).unwrap(), b"ok");
        client.mark_service_down("https://other.example.com");
        assert!(client.service_is_down("https://fonts.example.com/a"));
    }

    /// A request fails on the network after the user asked again: it started before that, so the service is not down.
    /// Asking another service again has no part in it.
    #[test]
    fn a_request_from_before_a_retry_does_not_mark_the_service_down() {
        for (retried, other) in [(false, false), (true, false), (false, true)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/v1/x", listener.local_addr().unwrap());
            let client = Client::default();
            let (retry, service) = (client.clone(), url.clone());
            let server = std::thread::spawn(move || {
                let (request, _) = listener.accept().unwrap();
                if retried {
                    retry.clear_service_down(&service);
                }
                if other {
                    retry.clear_service_down("https://other.example.com");
                }
                // Closes both without an answer.
                drop((request, listener));
            });
            assert!(client.get_from_service(&url, 100, &Cancel::new(), &mut |_| {}).is_err_and(|e| e.is_network()));
            server.join().unwrap();
            assert_eq!(client.service_is_down(&url), !retried);
        }
    }

    #[test]
    fn loopback_http_is_refused_outside_the_preview_service() {
        let server = Server::start();
        server.serve("user", "index.json", Reply::Ok(b"{}".to_vec()));
        let mut client = Client::new(Timeouts::default());
        client.rewrite = vec![("https://fonts.example.org/".into(), server.base.clone())];
        let url = "https://fonts.example.org/user/index.json";
        let got = client.get(url, 1000, &Cancel::new(), &mut |_| {});
        assert!(matches!(got, Err(FetchError::Failed(_))), "{got:?}");
        assert!(server.requests().is_empty());
        assert_eq!(client.get_from_service(url, 1000, &Cancel::new(), &mut |_| {}).unwrap(), b"{}");
    }

    #[test]
    fn previews_are_on_by_default_and_only_the_user_turns_them_off() {
        let dir = temp("previews-setting");
        let user = FontStore::new(dir.clone(), Caller::User);
        let agent = FontStore::new(dir.clone(), Caller::Agent);
        assert!(user.previews_enabled());
        assert!(matches!(agent.set_previews_enabled(false), Err(Error::NotAllowed)));
        user.set_previews_enabled(false).unwrap();
        assert!(!agent.previews_enabled());
        // Other settings don't bring it back.
        user.set_preview_service(Some("https://fonts.example.com")).unwrap();
        assert!(!user.previews_enabled());
        user.set_previews_enabled(true).unwrap();
        assert!(user.previews_enabled());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn preview_service_env_beats_the_setting() {
        let (env, setting) = (Some("https://a.example.com/"), Some("https://b.example.com"));
        assert_eq!(crate::store::resolve_preview_service(env, setting).as_deref(), Some("https://a.example.com"));
        assert_eq!(crate::store::resolve_preview_service(Some(""), setting).as_deref(), Some("https://b.example.com"));
        assert_eq!(crate::store::resolve_preview_service(None, None), None);
        let source = |env, setting| crate::store::resolve_preview_source(env, setting, None).1;
        assert_eq!(
            (source(env, setting), source(Some(" "), setting), source(None, None)),
            (PreviewServiceSource::Env, PreviewServiceSource::Saved, PreviewServiceSource::None)
        );
        assert_eq!(source(Some("http://fonts.example.com"), setting), PreviewServiceSource::None);
        assert_eq!(crate::store::resolve_preview_service(Some("http://fonts.example.com"), setting), None);
        assert_eq!(crate::store::resolve_preview_service(Some("http://127.0.0.1:9"), None).as_deref(), Some("http://127.0.0.1:9"));
        assert_eq!(crate::store::resolve_preview_service(Some("http://[::1]:9/x/"), None).as_deref(), Some("http://[::1]:9/x"));
    }

    #[test]
    fn host_default_preview_service_comes_after_env_and_setting_and_is_never_saved() {
        let dir = temp("preview-default");
        let store =
            |env| FontStore::new(dir.clone(), Caller::User).with_default_preview_service("https://default.example.com/").with_preview_env(env);
        let user = store(None);
        let in_effect = |s: &FontStore| (s.preview_service(), s.preview_service_source());
        assert_eq!(in_effect(&user), (Some("https://default.example.com".into()), PreviewServiceSource::Default));
        user.set_preview_service(Some("https://saved.example.com")).unwrap();
        assert_eq!(in_effect(&user), (Some("https://saved.example.com".into()), PreviewServiceSource::Saved));
        assert_eq!(in_effect(&store(Some("https://env.example.com"))), (Some("https://env.example.com".into()), PreviewServiceSource::Env));
        user.set_preview_service(None).unwrap();
        assert_eq!(in_effect(&user), (Some("https://default.example.com".into()), PreviewServiceSource::Default));
        assert!(!std::fs::read_to_string(dir.join("settings.json")).unwrap().contains("default.example.com"));
        // Another app sharing the store without a default has no service.
        assert_eq!(FontStore::new(dir.clone(), Caller::User).with_preview_env(None).preview_service(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saved_network_choice_beats_the_host_default_which_beats_off() {
        let dir = temp("network-default");
        let host = |network| FontStore::new(dir.clone(), Caller::User).with_default_network(network);
        assert_eq!(FontStore::new(dir.clone(), Caller::User).network(), Network::Off);
        assert_eq!(host(Network::On).network(), Network::On);
        assert_eq!(FontStore::new(dir.clone(), Caller::Agent).with_default_network(Network::On).network(), Network::Off);
        // Another setting saved meanwhile is not a network choice.
        host(Network::On).set_previews_enabled(false).unwrap();
        assert_eq!(host(Network::On).network(), Network::On);
        assert!(!std::fs::read_to_string(dir.join("settings.json")).unwrap().contains("network"));
        host(Network::On).disable_network().unwrap();
        assert_eq!(host(Network::On).network(), Network::Off);
        host(Network::Off).enable_network().unwrap();
        assert_eq!(host(Network::Off).network(), Network::On);
        // A file from before the choice could be absent: its "off" is the user's.
        std::fs::write(dir.join("settings.json"), br#"{"network":"off","user_sources":[]}"#).unwrap();
        assert_eq!(host(Network::On).network(), Network::Off);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An index file of no families, as a user's source serves it.
    fn studio_index() -> Vec<u8> {
        let index = json!({
            "schema": 1, "version": "1.3", "source": "studio/fonts", "commit": COMMIT,
            "source_info": {"id": "studio/fonts", "name": "Studio", "file_urls": ["https://cdn.jsdelivr.net/gh/studio/fonts@{ref}/{path}"]},
            "languages": [], "scripts": [], "families": []
        });
        index.to_string().into_bytes()
    }

    #[test]
    fn canceling_a_source_download_stops_waiting_for_the_store_lock() {
        let (server, dir) = (Server::start(), temp("source-cancel-lock"));
        server.serve("user", "a.json", Reply::Ok(studio_index()));
        let mut store = user_store(&server, &dir);
        store.add_user_source("https://fonts.example.org/a.json").unwrap();
        let source = store.user_sources().remove(0);
        let holder = FontStore::new(dir.clone(), Caller::User);
        let lock = holder.lock().unwrap();
        let cancel = Cancel::new();
        let flag = cancel.clone();
        let (contended, waiting) = std::sync::mpsc::channel();
        store.lock_contended = Some(contended);
        let download = std::thread::spawn(move || store.fetch_user(&source, &flag));

        cancel_the_wait(&cancel, &waiting);
        let result = download.join().unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        drop(lock);
        assert!(!dir.join(crate::store::INDEX_CACHE).exists(), "a canceled download saves no index");
        assert_eq!(holder.user_sources().remove(0).last_sha256, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The list is in `settings.json`: while it can't be read no change is made, so the sources in it are not lost.
    #[test]
    fn an_unreadable_source_list_refuses_every_change() {
        let dir = temp("source-list-unreadable");
        let store = FontStore::new(dir.clone(), Caller::User);
        let (listed, new) = ("https://example.com/a.json", "https://example.com/b.json");
        store.add_user_source(listed).unwrap();
        let settings = dir.join("settings.json");
        std::fs::write(&settings, b"{not json").unwrap();
        for (change, result) in [
            ("add", store.add_user_source(new)),
            ("replace", store.replace_user_source(listed, new)),
            ("replace with itself", store.replace_user_source(listed, listed)),
            ("remove", store.remove_user_source(listed)),
        ] {
            assert!(matches!(&result, Err(Error::Io { what, .. }) if what == "reading settings.json"), "{change}: {result:?}");
            assert_eq!(std::fs::read(&settings).unwrap(), b"{not json", "{change}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A download for an address that left the list returns and saves no index.
    #[test]
    fn a_download_of_a_changed_source_saves_nothing() {
        use crate::store::INDEX_CACHE;
        let (server, dir) = (Server::start(), temp("source-during-download"));
        let store = user_store(&server, &dir);
        std::fs::create_dir_all(dir.join(INDEX_CACHE)).unwrap();
        server.serve("user", "a.json", Reply::Ok(studio_index()));
        let url = "https://fonts.example.org/a.json";
        let saved = || entries(&dir.join(INDEX_CACHE)).into_iter().filter(|name| name.starts_with("user-")).count();
        store.add_user_source(url).unwrap();
        let source = store.user_sources().remove(0);
        let settings = dir.join("settings.json");
        let contents = std::fs::read(&settings).unwrap();
        std::fs::write(&settings, b"{not json").unwrap();
        assert!(matches!(store.fetch_user(&source, &Cancel::new()), Err(Error::Io { what, .. }) if what == "reading settings.json"));
        assert_eq!(saved(), 0);
        std::fs::write(&settings, contents).unwrap();

        store.replace_user_source(url, "https://fonts.example.org/b.json").unwrap();
        assert!(store.fetch_user(&source, &Cancel::new()).unwrap().is_none());
        assert_eq!(saved(), 0, "the old address keeps no index");
        assert_eq!(store.user_sources().remove(0).last_sha256, None, "the new address is not marked as downloaded");

        store.replace_user_source("https://fonts.example.org/b.json", url).unwrap();
        assert!(store.fetch_user(&source, &Cancel::new()).unwrap().is_some());
        assert_eq!(saved(), 1);
        assert!(store.user_sources().remove(0).last_sha256.is_some());

        let fragment = format!("{url}#top");
        store.replace_user_source(url, &fragment).unwrap();
        assert_eq!(saved(), 0);
        let changed = store.user_sources().remove(0);
        assert_eq!(changed.url, fragment);
        assert_eq!(changed.last_sha256, None);

        store.replace_user_source(&fragment, url).unwrap();
        assert!(store.fetch_user(&source, &Cancel::new()).unwrap().is_some());
        store.remove_user_source(url).unwrap();
        assert!(store.fetch_user(&source, &Cancel::new()).unwrap().is_none());
        assert_eq!(saved(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_refused_source_address_leaves_the_list_as_it_was() {
        use crate::store::INDEX_CACHE;
        const MAX_USER_SOURCES: usize = 64;

        let dir = temp("source-addresses");
        let mut store = FontStore::new(dir.clone(), Caller::User);
        let urls = |store: &FontStore| store.user_sources().into_iter().map(|source| source.url).collect::<Vec<_>>();
        let address = |n: usize| format!("https://example.com/{n}.json");
        for n in 0..3 {
            store.add_user_source(&address(n)).unwrap();
        }
        store.replace_user_source(&address(1), " https://example.com/new.json ").unwrap();
        let changed = [address(0), "https://example.com/new.json".to_owned(), address(2)];
        assert_eq!(urls(&store), changed, "a changed source keeps its place");

        let key: String = sha256_hex(address(0).as_bytes()).chars().take(16).collect();
        let cache = dir.join(INDEX_CACHE).join(format!("user-{key}"));
        std::fs::create_dir_all(dir.join(INDEX_CACHE)).unwrap();
        std::fs::write(&cache, b"cached index").unwrap();
        let listed = store.user_sources();
        for bad in [
            "https://:/index.json",
            "https://example.com:99999/x.json",
            "https://example.com:port/x.json",
            "https://fonts[abc]/x.json",
            "https://example.com/%zz",
        ] {
            assert!(matches!(store.add_user_source(bad), Err(Error::BadUrl(_))), "{bad}");
            assert!(matches!(store.replace_user_source(&address(0), bad), Err(Error::BadUrl(_))), "{bad}");
            assert_eq!(store.user_sources(), listed);
            assert_eq!(std::fs::read(&cache).unwrap(), b"cached index");
        }

        assert!(matches!(store.replace_user_source(&address(0), "http://example.com/0.json"), Err(Error::BadUrl(_))));
        assert!(matches!(store.replace_user_source(&address(0), &address(2)), Err(Error::SourceListed(_))));
        assert!(matches!(store.replace_user_source(&address(1), &address(9)), Err(Error::SourceNotListed(_))));
        assert!(matches!(store.replace_user_source(&address(1), &address(1)), Err(Error::SourceNotListed(_))));
        assert!(matches!(store.add_user_source(&address(0)), Err(Error::SourceListed(_))));
        let agent = FontStore::new(dir.clone(), Caller::Agent);
        assert!(matches!(agent.replace_user_source(&address(0), &address(9)), Err(Error::NotAllowed)));
        assert!(matches!(agent.remove_user_source(&address(0)), Err(Error::NotAllowed)));
        let fragment = |n: usize| format!("{}#top", address(n));
        assert!(matches!(store.add_user_source(&fragment(0)), Err(Error::SourceListed(_))));
        assert!(matches!(store.replace_user_source(&address(0), &fragment(2)), Err(Error::SourceListed(_))));
        store.replace_user_source(&address(0), &address(0)).unwrap();
        assert_eq!(urls(&store), changed);
        assert_eq!(std::fs::read(&cache).unwrap(), b"cached index");
        store.replace_user_source(&address(2), &fragment(2)).unwrap();
        assert_eq!(urls(&store).last(), Some(&fragment(2)), "a source's own address can take a fragment");
        store.replace_user_source(&fragment(2), &address(2)).unwrap();
        let listed = store.user_sources();

        let settings = dir.join("settings.json");
        let backup = settings.with_extension("backup");
        store.before_write = Some(Box::new({
            let backup = backup.clone();
            move |path| {
                if path.ends_with("settings.json") {
                    std::fs::rename(path, &backup).unwrap();
                    std::fs::create_dir(path).unwrap();
                }
            }
        }));
        let replaced = store.replace_user_source(&address(0), &address(1));
        store.before_write = None;
        std::fs::remove_dir(&settings).unwrap();
        std::fs::rename(&backup, &settings).unwrap();
        assert!(matches!(replaced, Err(Error::Io { what, .. }) if what == "saving settings.json"));
        assert_eq!(store.user_sources(), listed);
        assert_eq!(std::fs::read(&cache).unwrap(), b"cached index");

        // The cached index can't be moved over a folder on its way out.
        let aside = cache.with_extension("old");
        std::fs::create_dir(&aside).unwrap();
        for dropped in [store.replace_user_source(&address(0), &address(1)), store.remove_user_source(&address(0))] {
            assert!(matches!(dropped, Err(Error::Io { .. })));
            assert_eq!(store.user_sources(), listed);
            assert_eq!(std::fs::read(&cache).unwrap(), b"cached index");
        }
        std::fs::remove_dir(&aside).unwrap();

        for n in changed.len()..MAX_USER_SOURCES {
            store.add_user_source(&address(n)).unwrap();
        }
        assert!(matches!(store.add_user_source(&address(MAX_USER_SOURCES)), Err(Error::TooManySources(MAX_USER_SOURCES))));
        assert_eq!(urls(&store).len(), MAX_USER_SOURCES);
        store.replace_user_source(&address(0), &address(1)).unwrap();
        assert_eq!(urls(&store).first(), Some(&address(1)), "a full list still takes a changed address");
        assert_eq!(entries(&dir.join(INDEX_CACHE)), [""; 0], "the old address's index is gone");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn source_addresses_accept_ports_and_ipv6() {
        let dir = temp("source-hosts");
        let store = FontStore::new(dir.clone(), Caller::User);
        let addresses = ["https://sub.example.com:8443/index%2ejson?of[]=1", "https://[::1]/index.json", "https://[2001:db8::1]:8443/index.json"];
        for address in addresses {
            store.add_user_source(address).unwrap();
        }
        assert_eq!(store.user_sources().into_iter().map(|source| source.url).collect::<Vec<_>>(), addresses);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_settings_file_that_does_not_parse_fails_closed() {
        let dir = temp("settings-broken");
        let host = |network| FontStore::new(dir.clone(), Caller::User).with_default_network(network);
        std::fs::write(dir.join("settings.json"), b"{not json").unwrap();
        // No network and no preview service, not even the host's; a setting saved over the file
        // keeps the network off.
        let broken = host(Network::On).with_default_preview_service("https://default.example.com").with_preview_env(None);
        assert_eq!((broken.network(), broken.preview_service(), broken.previews_enabled()), (Network::Off, None, true));
        broken.set_previews_enabled(true).unwrap();
        assert_eq!(host(Network::On).network(), Network::Off);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_in_an_archive_is_unpacked_from_a_checked_archive_and_a_plain_member() {
        use craft_zip::{Compression, Writer};

        use crate::store::archive::unpack_member;

        let regular = font("Test Sans", "Regular", 400);
        let bold = font("Test Sans", "Bold", 700);
        let licence = b"SIL Open Font License".to_vec();
        let mut w = Writer::new();
        w.add_directory("ttf/").unwrap();
        w.add("ttf/TestSans-Regular.ttf", &regular, Compression::Deflated).unwrap();
        w.add("ttf/TestSans-Bold.ttf", &bold, Compression::Stored).unwrap();
        w.add("OFL.txt", &licence, Compression::Deflated).unwrap();
        let zip = w.finish().unwrap();

        // Only a file member, within the size asked for, comes out.
        assert_eq!(unpack_member(&zip, "ttf/TestSans-Bold.ttf", 1 << 20).unwrap(), bold);
        assert!(unpack_member(&zip, "ttf/", 1 << 20).is_err(), "a folder");
        assert!(unpack_member(&zip, "ttf/Missing.ttf", 1 << 20).is_err(), "a missing member");
        assert!(unpack_member(&zip, "ttf/TestSans-Regular.ttf", regular.len() as u64 - 1).is_err(), "a member over the size");
        assert!(unpack_member(b"not a zip", "OFL.txt", 1 << 20).is_err());

        // An install fetches the archive once, after the mirror's 404, and checks each file.
        let server = Server::start();
        server.serve("user", "release.zip", Reply::Ok(zip.clone()));
        let archive = |member: &str| json!({"url": "https://fonts.example.org/release.zip", "sha256": sha256_hex(&zip), "member": member});
        let entry = |path: &str, bytes: &[u8], weight: u16| {
            let mut e = file_entry(path, bytes, "normal", weight, json!([]), &[]);
            e["archive"] = archive(path);
            e
        };
        let mut v = json!({
            "schema": 1, "version": "1.3", "source": "artcraft-fonts", "commit": COMMIT,
            "source_info": {"id": "artcraft-fonts", "name": "ArtCraft Fonts", "curated": true,
                "file_urls": ["https://fonts.example.org/v1/files/{sha256}", "https://raw.githubusercontent.com/{repo}/{ref}/{path}"]},
            "families": [{"family": "Test Sans", "license": "OFL", "license_spdx": "OFL-1.1", "repo": "owner/name", "ref": "v1",
                "license_file": {"path": "OFL.txt", "size": licence.len(), "sha256": sha256_hex(&licence), "archive": archive("OFL.txt"),
                    "file_urls": ["https://fonts.example.org/v1/licences/{sha256}"]},
                "files": [entry("ttf/TestSans-Bold.ttf", &bold, 700), entry("ttf/TestSans-Regular.ttf", &regular, 400)]}]
        });
        let index = index_of(&v).unwrap();
        let dir = temp("archive");
        let store = user_store(&server, &dir);
        let family = index.family("Test Sans").unwrap();
        let mut seen = Vec::new();
        store.install_family(&index, family, &Cancel::new(), &mut |p| seen.push(p)).unwrap();
        assert_eq!(entries(&dir.join(family.dir())), ["OFL.txt", "TestSans-Bold.ttf", "TestSans-Regular.ttf"]);
        assert_eq!(server.requests().iter().filter(|r| r.as_str() == "/user/release.zip").count(), 1, "{:?}", server.requests());
        assert!(server.requests().iter().all(|r| !r.starts_with("/raw/")), "a file in an archive has no URL by path");
        // Files from the archive count towards the progress.
        assert_eq!(seen.last().map(|p| p.done), Some(family.size()));
        store.remove_family(&family.source, &family.family).unwrap();

        // Downloading without installing gets every file, from the archive too.
        let files: Vec<&FontFile> = family.files.iter().collect();
        assert_eq!(store.download_files(&index, family, &files, &Cancel::new(), &mut |_| {}).unwrap(), [bold.clone(), regular.clone()]);
        // A cancel stops the next file even when it comes from the archive already downloaded.
        let mut by_path = v.clone();
        by_path["source_info"]["file_urls"] = json!(["https://raw.githubusercontent.com/{repo}/{ref}/{path}"]);
        let index = index_of(&by_path).unwrap();
        let family = index.family("Test Sans").unwrap();
        let files: Vec<&FontFile> = family.files.iter().collect();
        let cancel = Cancel::new();
        let got = store.download_files(&index, family, &files, &cancel, &mut |_| cancel.cancel());
        assert!(matches!(got, Err(Error::Cancelled)), "{got:?}");

        // Each file's own declared archive size holds, also when another file downloaded the archive.
        let mut sized = v.clone();
        sized["families"][0]["files"][1]["archive"]["size"] = json!(zip.len() + 1);
        let index = index_of(&sized).unwrap();
        let family = index.family("Test Sans").unwrap();
        assert!(store.install_family(&index, family, &Cancel::new(), &mut none).is_err());
        sized["families"][0]["files"][1]["archive"]["size"] = json!(zip.len());
        let index = index_of(&sized).unwrap();
        store.install_family(&index, index.family("Test Sans").unwrap(), &Cancel::new(), &mut none).unwrap();
        store.remove_family(&family.source, &family.family).unwrap();

        // An archive that isn't the one the index names is not unpacked.
        v["families"][0]["files"][0]["archive"]["sha256"] = json!(sha256_hex(b"another archive"));
        let index = index_of(&v).unwrap();
        let family = index.family("Test Sans").unwrap();
        let face = index.find_face("Test Sans", "Bold").unwrap();
        assert!(store.install_face(&index, face, &Cancel::new(), &mut none).is_err());
        assert!(!dir.join(family.dir()).join("TestSans-Bold.ttf").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_archives_one_install_keeps_stay_within_a_budget() {
        use crate::store::archive::Archives;

        let mut archives = Archives::with_budget(15);
        archives.insert("a".into(), Ok(vec![0; 10]));
        archives.insert("failed".into(), Err("404".into()));
        archives.make_room(5);
        assert_eq!(archives.retained(), 10);
        archives.make_room(6);
        assert_eq!(archives.retained(), 0);
    }

    #[test]
    fn install_verify_and_remove_a_family() {
        let server = Server::start();
        let f = fixture();
        server.serve_fixture(&f);
        let index = index_of(&f.index).unwrap();
        let dir = temp("install");
        let root = temp("install-root");
        let env = FontEnv { os: Os::Unix, root: root.clone(), font_store: Some(dir.clone()), ..Default::default() };
        let catalog = Arc::new(Catalog::new(env).with_font_service(false));
        catalog.rescan();
        assert!(catalog.by_postscript_name("TestSans-Bold").is_none());
        let store = user_store(&server, &dir).with_catalog(catalog.clone());
        let host = host_index_read();
        let refused = store.install_family(&host, host.family("Test Sans").unwrap(), &Cancel::new(), &mut none);
        assert!(matches!(refused, Err(Error::HostFamily(_))), "{refused:?}");

        let mut seen = Vec::new();
        let family = index.family("Test Sans").unwrap();
        let installed = store.install_family(&index, family, &Cancel::new(), &mut |p| seen.push(p)).unwrap();
        assert_eq!(entries(&dir.join("testsans")), ["OFL.txt", "TestSans-Bold.ttf", "TestSans-Italic.ttf", "TestSans-Regular.ttf"]);
        assert_eq!(installed.files.len(), 3);
        assert_eq!((installed.dir.as_str(), installed.license_file.as_deref()), ("testsans", Some("OFL.txt")));
        assert!(installed.files.iter().all(|x| x.commit == COMMIT && x.sha256.len() == 64));
        assert_eq!(store.installed(), std::slice::from_ref(&installed));
        let last = seen.last().unwrap();
        assert_eq!((last.done, last.total, last.files), (family.size(), family.size(), 3));
        assert!(seen.windows(2).all(|w| w[0].done <= w[1].done));
        // The catalog was rescanned.
        assert_eq!(catalog.by_postscript_name("TestSans-Bold").unwrap().family, "Test Sans");
        assert!(store.verify().is_empty());
        assert!(store.is_installed(family, index.find_face("Test Sans", "Italic").unwrap().file));

        // Installed files aren't downloaded again.
        let before = server.requests().len();
        store.install_face(&index, index.find_face("Test Sans", "Bold").unwrap(), &Cancel::new(), &mut none).unwrap();
        assert_eq!(server.requests().len(), before);

        // Damaged and missing files are reported.
        std::fs::write(dir.join("testsans/TestSans-Italic.ttf"), b"damaged").unwrap();
        std::fs::remove_file(dir.join("testsans/TestSans-Regular.ttf")).unwrap();
        let problems = store.verify();
        assert_eq!(problems.len(), 2);
        assert!(problems.iter().any(|p| p.file == "TestSans-Italic.ttf" && matches!(p.error, Some(VerifyError::Size { .. }))));
        assert!(problems.iter().any(|p| p.file == "TestSans-Regular.ttf" && p.error.is_none()));

        // A single face of another family, with its licence.
        let face = index.find_face("Test Var", "Bold").unwrap();
        store.install_face(&index, face, &Cancel::new(), &mut none).unwrap();
        assert_eq!(entries(&dir.join("testvar")), ["LICENSE.txt", "TestVar[wght].ttf"]);
        assert_eq!(store.installed().iter().map(|f| f.family.as_str()).collect::<Vec<_>>(), ["Test Sans", "Test Var"]);

        // One style out, then the last one takes its family with it.
        store.remove_files(GOOGLE_FONTS, "Test Sans", &["TestSans-Bold.ttf".into()]).unwrap();
        assert!(!dir.join("testsans/TestSans-Bold.ttf").exists());
        assert_eq!(store.installed_family(GOOGLE_FONTS, "Test Sans").unwrap().files.len(), 2);
        store.remove_files(GOOGLE_FONTS, "Test Var", &["TestVar[wght].ttf".into()]).unwrap();
        assert!(!dir.join("testvar").exists());
        assert!(store.installed_family(GOOGLE_FONTS, "Test Var").is_none());

        store.remove_family(GOOGLE_FONTS, "test sans").unwrap();
        assert!(!dir.join("testsans").exists());
        assert!(store.installed().is_empty());
        assert!(catalog.by_postscript_name("TestSans-Bold").is_none());
        assert!(matches!(store.remove_family(GOOGLE_FONTS, "Test Sans"), Err(Error::NotInstalled(_))));
        assert!(entries(&dir.join(".staging")).is_empty());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_downloads_are_rejected_and_leave_nothing() {
        let server = Server::start();
        let f = fixture();
        server.serve_fixture(&f);
        let index = index_of(&f.index).unwrap();
        let dir = temp("corrupt");
        let store = user_store(&server, &dir);

        // Wrong bytes of the right size on both hosts: rejected on the sha256.
        let mut other = font("Test Sans", "Italic", 400);
        *other.last_mut().unwrap() ^= 1;
        for (host, path) in [("cdn", format!("gh/google/fonts@{COMMIT}")), ("raw", format!("google/fonts/{COMMIT}"))] {
            server.serve(host, &format!("{path}/ofl/testsans/TestSans-Italic.ttf"), Reply::Ok(other.clone()));
        }
        let family = index.family("Test Sans").unwrap();
        let r = store.install_family(&index, family, &Cancel::new(), &mut none);
        assert!(matches!(r, Err(Error::Verify { error: VerifyError::Sha256, .. })), "{r:?}");
        assert_no_family_files(&dir);
        assert!(store.installed().is_empty());

        // Bytes that match the index but aren't a font.
        let junk = b"this is not a font file".to_vec();
        let mut v = f.index.clone();
        v["families"][2]["files"][0]["sha256"] = json!(sha256_hex(&junk));
        v["families"][2]["files"][0]["size"] = json!(junk.len());
        server.serve("cdn", &format!("gh/google/fonts@{COMMIT}/ofl/testsans/TestSans-Bold.ttf"), Reply::Ok(junk.clone()));
        server.serve("raw", &format!("google/fonts/{COMMIT}/ofl/testsans/TestSans-Bold.ttf"), Reply::Ok(junk));
        let junk_index = index_of(&v).unwrap();
        let r = store.install_face(&junk_index, junk_index.find_face("Test Sans", "Bold").unwrap(), &Cancel::new(), &mut none);
        assert!(matches!(r, Err(Error::Verify { error: VerifyError::NotAFont, .. })), "{r:?}");
        assert_no_family_files(&dir);

        // A file missing on both hosts, after others downloaded: nothing of the family is written.
        server.serve_fixture(&f);
        for (host, path) in [("cdn", format!("gh/google/fonts@{COMMIT}")), ("raw", format!("google/fonts/{COMMIT}"))] {
            server.serve(host, &format!("{path}/ofl/testsans/TestSans-Regular.ttf"), Reply::Status(404));
        }
        let r = store.install_family(&index, family, &Cancel::new(), &mut none);
        assert!(matches!(&r, Err(Error::Download { reasons, .. }) if reasons.len() == 2), "{r:?}");
        assert_no_family_files(&dir);
        assert!(!dir.join("manifest.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        use flate2::write::GzEncoder;
        let mut e = GzEncoder::new(Vec::new(), flate2::Compression::best());
        e.write_all(bytes).unwrap();
        e.finish().unwrap()
    }

    /// `sources.json` listing the Google Fonts fixture (gzipped) and the Noto fixture (plain
    /// JSON), with the index bytes each path serves.
    fn sources_fixture(noto_sha256: Option<&str>) -> (Vec<u8>, Vec<(String, Vec<u8>)>) {
        let google = fixture().index.to_string().into_bytes();
        let google_gz = gzip(&google);
        let noto = noto_fixture().index.to_string().into_bytes();
        let sources = json!({"schema": 1, "version": "1.1", "indexes": [
            {"source": GOOGLE_FONTS, "name": "Google Fonts", "curated": true, "path": "indexes/google-fonts.json",
             "size": google.len(), "sha256": sha256_hex(&google), "gz_path": "indexes/google-fonts.json.gz",
             "gz_size": google_gz.len(), "gz_sha256": sha256_hex(&google_gz), "commit": COMMIT, "families": 4, "files": 6},
            {"source": "notofonts", "name": "Noto", "curated": true, "path": "indexes/noto.json",
             "size": noto.len(), "sha256": noto_sha256.map_or_else(|| sha256_hex(&noto), str::to_string), "commit": NOTO_COMMIT}
        ]});
        let files = vec![("indexes/google-fonts.json.gz".into(), google_gz), ("indexes/noto.json".into(), noto)];
        (sources.to_string().into_bytes(), files)
    }

    fn pin_of(sources: &[u8]) -> IndexPin {
        IndexPin { repo: "owner/index", commit: "abc", sha256: Box::leak(sha256_hex(sources).into_boxed_str()) }
    }

    fn serve_sources(server: &Server, sources: &[u8], files: &[(String, Vec<u8>)]) {
        server.serve("cdn", "gh/owner/index@abc/sources.json", Reply::Status(500));
        server.serve("raw", "owner/index/abc/sources.json", Reply::Ok(sources.to_vec()));
        for (path, bytes) in files {
            server.serve("cdn", &format!("gh/owner/index@abc/{path}"), Reply::Ok(bytes.clone()));
        }
    }

    #[test]
    fn the_indexes_are_fetched_only_with_consent_and_checked() {
        let server = Server::start();
        let (sources, files) = sources_fixture(None);
        let pin = pin_of(&sources);
        serve_sources(&server, &sources, &files);
        let dir = temp("index");
        let store = FontStore::new(dir.clone(), Caller::User).with_client(server.client());
        assert!(store.cached_indexes(&pin).is_none());
        assert!(matches!(store.fetch_indexes(&pin, &Cancel::new()), Err(Error::NetworkOff)));
        assert!(server.requests().is_empty());

        store.enable_network().unwrap();
        let index = store.fetch_indexes(&pin, &Cancel::new()).unwrap();
        assert!(index.problems().is_empty(), "{:?}", index.problems());
        assert_eq!(index.sources().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), [GOOGLE_FONTS, "notofonts"]);
        assert_eq!(index.families().len(), 7);
        assert_eq!(entries(&dir.join("indexes")), ["google-fonts.json.gz", "notofonts.json", "sources.json"]);
        let cached = store.cached_indexes(&pin).unwrap();
        assert_eq!((cached.families().len(), cached.sources().len()), (7, 2));

        let wrong = IndexPin { sha256: "0000000000000000000000000000000000000000000000000000000000000000", ..pin };
        assert!(store.cached_indexes(&wrong).is_none());
        assert!(matches!(store.fetch_indexes(&wrong, &Cancel::new()), Err(Error::Verify { error: VerifyError::Sha256, .. })));

        // A cached index that was changed is not used.
        std::fs::write(dir.join("indexes/notofonts.json"), b"{}").unwrap();
        assert!(store.cached_indexes(&pin).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A store with Test Sans installed, its catalog and an OS user font folder, all in temporary
    /// folders: the store, the system root (`<root>/usr/share/fonts`) and the home folder.
    fn shared_store(server: &Server, name: &str) -> (FontStore, PathBuf, PathBuf, PathBuf) {
        let index = index_of(&fixture().index).unwrap();
        let dir = temp(name);
        let root = temp(&format!("{name}-root"));
        let env = FontEnv { os: Os::Unix, root: root.clone(), home: Some(root.join("home")), font_store: Some(dir.clone()), ..Default::default() };
        let catalog = Arc::new(Catalog::new(env).with_font_service(false));
        let shared = root.join("home/.local/share/fonts/Craft");
        let store = user_store(server, &dir).with_catalog(catalog).with_os_fonts(OsFontFolder::at(&shared, OsFontLayout::Folders));
        store.install_family(&index, index.family("Test Sans").unwrap(), &Cancel::new(), &mut none).unwrap();
        (store, dir, root, shared)
    }

    fn ledger(dir: &Path) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(dir.join("os-fonts.json")).unwrap()).unwrap()
    }

    /// Each copy in `family` matches the store's file, and the ledger lists exactly these copies.
    fn assert_copies_match_store_and_ledger(dir: &Path, family: &Path, names: &[&str]) {
        for name in names {
            assert_eq!(std::fs::read(family.join(name)).unwrap(), std::fs::read(dir.join("testsans").join(name)).unwrap());
        }
        let l = ledger(dir);
        assert_eq!((l["version"].as_u64(), l["families"][0]["family"].as_str()), (Some(1), Some("Test Sans")));
        let files = l["families"][0]["files"].as_array().unwrap();
        assert_eq!(files.len(), names.len());
        for f in files {
            let path = PathBuf::from(f["path"].as_str().unwrap());
            assert_eq!(f["sha256"].as_str().unwrap(), sha256_hex(&std::fs::read(&path).unwrap()));
            assert_eq!((f["state"].as_str(), f["mechanism"].as_str()), (Some("active"), Some("copy")));
        }
        assert_eq!(files[0]["postscript"], json!(["TestSans-Bold"]));
    }

    #[test]
    fn read_only_store_files_are_made_available() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, shared) = shared_store(&server, "os-fonts-read-only");
        let set_read_only = |read_only: bool| {
            for name in entries(&dir.join("testsans")) {
                let path = dir.join("testsans").join(name);
                let mut permissions = std::fs::metadata(&path).unwrap().permissions();
                permissions.set_readonly(read_only);
                std::fs::set_permissions(&path, permissions).unwrap();
            }
        };
        set_read_only(true);
        let copies = store.make_available(GOOGLE_FONTS, "Test Sans");
        set_read_only(false);
        assert_eq!(copies.unwrap().len(), 3, "a read-only store file still copies");
        assert!(entries(&shared.join("testsans")).iter().all(|name| !name.starts_with('.')), "no copy is left aside");
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_family_made_available_to_all_apps_is_withdrawn_exactly() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, shared) = shared_store(&server, "os-fonts");
        let family = shared.join("testsans");
        assert!(store.available_to_all_supported());
        assert!(!store.is_available(GOOGLE_FONTS, "Test Sans"));
        assert!(matches!(store.make_available(GOOGLE_FONTS, "Test Var"), Err(Error::NotInstalled(_))));

        let copies = store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        let names = ["TestSans-Bold.ttf", "TestSans-Italic.ttf", "TestSans-Regular.ttf"];
        assert_eq!(entries(&family), names, "fonts only: no licence, no temporary files");
        assert_eq!(copies, names.map(|n| family.join(n)));
        assert_copies_match_store_and_ledger(&dir, &family, &names);
        assert!(store.is_available(GOOGLE_FONTS, "test sans"));
        // Again: the copies, which the catalog now lists as system fonts, aren't conflicts.
        assert_eq!(store.make_available(GOOGLE_FONTS, "Test Sans").unwrap(), copies);

        // A crash after a copy was renamed into place, before the ledger said so: the next change
        // settles the entry and deletes the temporary file.
        std::fs::write(family.join(".craft-TestSans-Regular.ttf.part"), b"half").unwrap();
        let mut l = ledger(&dir);
        l["families"][0]["files"][2]["state"] = json!("adding");
        std::fs::write(dir.join("os-fonts.json"), l.to_string()).unwrap();
        store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        assert_eq!(entries(&family), names);
        assert!(ledger(&dir)["families"][0]["files"].as_array().unwrap().iter().all(|f| f["state"] == "active"));

        // Withdrawing leaves a changed copy and files the store didn't add, and reports the copy.
        let italic = family.join("TestSans-Italic.ttf");
        std::fs::write(&italic, b"the user's own").unwrap();
        std::fs::write(family.join("Unlisted.ttf"), b"x").unwrap();
        assert_eq!(store.withdraw(GOOGLE_FONTS, "Test Sans").unwrap(), std::slice::from_ref(&italic));
        assert_eq!(entries(&family), ["TestSans-Italic.ttf", "Unlisted.ttf"]);
        assert!(!store.is_available(GOOGLE_FONTS, "Test Sans"));
        assert_eq!(ledger(&dir)["families"], json!([]));
        assert!(store.verify().is_empty(), "the store's own files are untouched");

        // The changed file is no longer the store's: it sits where a copy would go.
        match store.make_available(GOOGLE_FONTS, "Test Sans") {
            Err(Error::Conflict(c)) => assert_eq!(c, [Conflict { postscript: None, path: italic.clone() }]),
            other => panic!("{other:?}"),
        }
        std::fs::remove_file(&italic).unwrap();
        std::fs::remove_file(family.join("Unlisted.ttf")).unwrap();

        // Removing the family from the store withdraws it.
        store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        assert!(store.copies_out_of_reach(GOOGLE_FONTS, "Test Sans").is_empty());
        store.remove_family(GOOGLE_FONTS, "Test Sans").unwrap();
        assert!(!family.exists());
        assert!(!store.is_available(GOOGLE_FONTS, "Test Sans"));

        // A build that can't change the OS folder removes the store's files and leaves the copies
        // it can't reach, still listed, for a build that can.
        let index = index_of(&fixture().index).unwrap();
        store.install_family(&index, index.family("Test Sans").unwrap(), &Cancel::new(), &mut none).unwrap();
        store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        let blind = FontStore::new(dir.clone(), Caller::User);
        let out_of_reach = blind.copies_out_of_reach(GOOGLE_FONTS, "Test Sans");
        assert_eq!(out_of_reach, names.map(|n| family.join(n)));
        blind.remove_family(GOOGLE_FONTS, "Test Sans").unwrap();
        assert!(blind.installed_family(GOOGLE_FONTS, "Test Sans").is_none());
        assert!(out_of_reach.iter().all(|c| c.is_file()));
        assert!(blind.is_available(GOOGLE_FONTS, "Test Sans"));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn making_available_refuses_postscript_conflicts_and_agents() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, shared) = shared_store(&server, "os-fonts-conflict");
        let agent = FontStore::new(dir.clone(), Caller::Agent).with_os_fonts(OsFontFolder::at(&shared, OsFontLayout::Folders));
        assert!(matches!(agent.make_available(GOOGLE_FONTS, "Test Sans"), Err(Error::NotAllowed)));
        assert!(matches!(agent.withdraw(GOOGLE_FONTS, "Test Sans"), Err(Error::NotAllowed)));
        assert!(!FontStore::new(dir.clone(), Caller::User).available_to_all_supported());

        // A different font of the same PostScript name in a system folder.
        let system = root.join("usr/share/fonts");
        std::fs::create_dir_all(&system).unwrap();
        let other = system.join("TestSans-Bold.ttf");
        std::fs::write(&other, font("Test Sans", "Bold", 600)).unwrap();
        match store.make_available(GOOGLE_FONTS, "Test Sans") {
            Err(Error::Conflict(c)) => assert_eq!(c, [Conflict { postscript: Some("TestSans-Bold".into()), path: other.clone() }]),
            other => panic!("{other:?}"),
        }
        assert!(!shared.exists(), "nothing copied");
        assert!(!store.is_available(GOOGLE_FONTS, "Test Sans"));

        // The ledger records a reference to the identical system file.
        std::fs::write(&other, std::fs::read(dir.join("testsans/TestSans-Bold.ttf")).unwrap()).unwrap();
        let copies = store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        assert_eq!(copies, ["TestSans-Italic.ttf", "TestSans-Regular.ttf"].map(|n| shared.join("testsans").join(n)));

        assert!(store.has_copies_for_removal(GOOGLE_FONTS, "Test Sans", None).unwrap());
        assert!(!store.has_copies_for_removal(GOOGLE_FONTS, "Test Sans", Some(&["TestSans-Bold.ttf".into()])).unwrap());
        assert!(store.has_copies_for_removal(GOOGLE_FONTS, "Test Sans", Some(&["TestSans-Italic.ttf".into()])).unwrap());

        let pending_removal = copies[0].with_file_name(".craft-TestSans-Italic.ttf.removing");
        std::fs::rename(&copies[0], &pending_removal).unwrap();
        agent.remove_files(GOOGLE_FONTS, "Test Sans", &["TestSans-Bold.ttf".into()]).unwrap();
        assert!(other.is_file());
        assert!(pending_removal.is_file());
        assert!(!copies[0].exists());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn failed_agent_removal_keeps_references_to_system_fonts() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, shared) = shared_store(&server, "os-fonts-failed-agent-removal");
        let system = root.join("usr/share/fonts");
        std::fs::create_dir_all(&system).unwrap();
        let installed = store.installed_family(GOOGLE_FONTS, "Test Sans").unwrap();
        let files: Vec<_> = installed.files.iter().map(|file| file.name.clone()).collect();
        for file in &files {
            std::fs::copy(dir.join(&installed.dir).join(file), system.join(file)).unwrap();
        }
        assert!(store.make_available(GOOGLE_FONTS, "Test Sans").unwrap().is_empty());
        let before = ledger(&dir);
        let family_folder = dir.join(&installed.dir);
        let before_entries = entries(&family_folder);
        let assert_unchanged = |store: &FontStore| {
            assert!(store.is_available(GOOGLE_FONTS, "Test Sans"));
            assert_eq!(ledger(&dir), before);
            assert_eq!(store.installed_family(GOOGLE_FONTS, "Test Sans"), Some(installed.clone()));
            assert_eq!(entries(&family_folder), before_entries);
            assert!(store.verify().is_empty());
        };

        let staging = dir.join(".removing");
        std::fs::write(&staging, b"blocks staging").unwrap();
        let mut agent = FontStore::new(dir.clone(), Caller::Agent);
        let mut with_os_fonts = FontStore::new(dir.clone(), Caller::Agent).with_os_fonts(OsFontFolder::at(&shared, OsFontLayout::Folders));
        for store in [&agent, &with_os_fonts] {
            assert!(matches!(store.remove_family(GOOGLE_FONTS, "Test Sans"), Err(Error::Io { .. })));
            assert!(matches!(store.remove_files(GOOGLE_FONTS, "Test Sans", &files), Err(Error::Io { .. })));
            assert_unchanged(store);
        }
        std::fs::remove_file(staging).unwrap();

        for store in [&mut agent, &mut with_os_fonts] {
            for name in ["os-fonts.json", "manifest.json"] {
                let target = dir.join(name);
                let backup = target.with_extension("backup");
                store.before_write = Some(Box::new({
                    let dir = dir.clone();
                    let target = target.clone();
                    let backup = backup.clone();
                    let family_folder = family_folder.clone();
                    let before_entries = before_entries.clone();
                    move |path| {
                        if path == target.as_path() {
                            assert!(before_entries.iter().all(|file| !family_folder.join(file).exists()));
                            if name == "manifest.json" {
                                assert_eq!(ledger(&dir)["families"], json!([]), "ledger was written first");
                            }
                            // Keep the old contents while a directory blocks atomic replacement.
                            std::fs::rename(path, &backup).unwrap();
                            std::fs::create_dir(path).unwrap();
                        }
                    }
                }));
                for whole_family in [true, false] {
                    let result = if whole_family {
                        store.remove_family(GOOGLE_FONTS, "Test Sans")
                    } else {
                        store.remove_files(GOOGLE_FONTS, "Test Sans", &files)
                    };
                    assert!(matches!(result, Err(Error::Io { what, .. }) if what == format!("saving {name}")));
                    std::fs::remove_dir(&target).unwrap();
                    std::fs::rename(&backup, &target).unwrap();
                    assert_unchanged(store);
                }
            }
            store.before_write = None;
        }

        agent.remove_family(GOOGLE_FONTS, "Test Sans").unwrap();
        assert!(!agent.is_available(GOOGLE_FONTS, "Test Sans"));
        assert!(files.iter().all(|file| system.join(file).is_file()));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_removal_that_cannot_start_keeps_the_copies_in_the_os_folder() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, _) = shared_store(&server, "os-fonts-removal-without-stage");
        let copies = store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        let files: Vec<_> = store.installed_family(GOOGLE_FONTS, "Test Sans").unwrap().files.into_iter().map(|file| file.name).collect();
        let before = ledger(&dir);
        std::fs::write(dir.join(".removing"), b"blocks staging").unwrap();
        assert!(matches!(store.remove_family(GOOGLE_FONTS, "Test Sans"), Err(Error::Io { .. })));
        assert!(matches!(store.remove_files(GOOGLE_FONTS, "Test Sans", &files), Err(Error::Io { .. })));
        assert!(!copies.is_empty() && copies.iter().all(|copy| copy.is_file()));
        assert_eq!(ledger(&dir), before);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_removal_rollback_keeps_the_font_for_recovery() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (mut store, dir, root, _) = shared_store(&server, "font-removal-rollback");
        let installed = store.installed_family(GOOGLE_FONTS, "Test Sans").unwrap();
        let file = &installed.files[0].name;
        let original = dir.join(&installed.dir).join(file);
        let bytes = std::fs::read(&original).unwrap();
        let manifest = dir.join("manifest.json");
        store.before_write = Some(Box::new({
            let original = original.clone();
            move |path| {
                if path == manifest.as_path() {
                    // Directories block both file renames on Unix and Windows.
                    std::fs::create_dir(&original).unwrap();
                    std::fs::rename(path, path.with_extension("backup")).unwrap();
                    std::fs::create_dir(path).unwrap();
                }
            }
        }));

        let error = store.remove_files(GOOGLE_FONTS, "Test Sans", std::slice::from_ref(file)).unwrap_err().to_string();
        let recovery = dir.join(".removing");
        let stages = entries(&recovery);
        assert_eq!(stages.len(), 1);
        let stage = recovery.join(&stages[0]);
        assert!(error.contains("saving manifest.json"), "{error}");
        assert!(error.contains(&stage.display().to_string()), "{error}");
        #[cfg(unix)]
        {
            let old = std::time::SystemTime::now() - Duration::from_secs(7200);
            std::fs::File::open(&stage).unwrap().set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();
        }
        store.sweep_staging();
        assert_eq!(std::fs::read(stage.join(file)).unwrap(), bytes);
        assert!(original.is_dir());
        let catalog = catalog_of(&dir, &root);
        catalog.rescan();
        assert!(!catalog.scanned_faces().iter().any(|face| face.path.as_ref().is_some_and(|path| path.starts_with(&stage))));

        // The next change of the store leaves a kept backup alone, also when it could go back.
        std::fs::remove_dir(dir.join("manifest.json")).unwrap();
        std::fs::rename(dir.join("manifest.backup"), dir.join("manifest.json")).unwrap();
        std::fs::remove_dir(&original).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(entries(&stage), [file.as_str()]);
        assert!(!original.exists());

        // The same files in the folder of interrupted installs and removals that were saved.
        let staging = dir.join(".staging");
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::rename(&recovery, &staging).unwrap();
        catalog.rescan();
        assert!(!catalog.scanned_faces().iter().any(|face| face.path.as_ref().is_some_and(|path| path.starts_with(&staging))));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A catalog of the same system as [`shared_store`]'s, to look at what a scan sees.
    fn catalog_of(dir: &Path, root: &Path) -> Catalog {
        let env = FontEnv {
            os: Os::Unix,
            root: root.to_path_buf(),
            home: Some(root.join("home")),
            font_store: Some(dir.to_path_buf()),
            ..Default::default()
        };
        Catalog::new(env).with_font_service(false)
    }

    #[test]
    #[cfg(unix)]
    fn copies_reached_by_another_path_are_still_the_stores_and_links_are_refused() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, shared) = shared_store(&server, "os-fonts-alias");
        // As Flatpak's /run/host/user-fonts: the user's font folder again, scanned first.
        let fonts = root.join("home/.local/share/fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::create_dir_all(root.join("usr/share/fonts")).unwrap();
        std::os::unix::fs::symlink(&fonts, root.join("usr/share/fonts/user-fonts")).unwrap();

        let copies = store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        assert_eq!(copies.len(), 3);
        let seen = catalog_of(&dir, &root);
        seen.rescan();
        assert!(seen.scanned_faces().iter().any(|f| f.path.as_ref().is_some_and(|p| p.starts_with(root.join("usr/share/fonts/user-fonts")))));
        assert_eq!(store.make_available(GOOGLE_FONTS, "Test Sans").unwrap(), copies);
        assert_eq!(store.make_available(GOOGLE_FONTS, "Test Sans").unwrap(), copies);
        assert!(copies.iter().all(|c| c.is_file()));
        assert!(store.pending_files(GOOGLE_FONTS, "Test Sans").is_empty());

        // A family folder that is a link leads outside: nothing is written or deleted through it.
        let outside = temp("os-fonts-outside");
        let mut l = ledger(&dir);
        l["families"][0]["files"][0]["path"] = json!(outside.join("TestSans-Bold.ttf"));
        std::fs::write(dir.join("os-fonts.json"), l.to_string()).unwrap();
        std::fs::copy(&copies[0], outside.join("TestSans-Bold.ttf")).unwrap();
        let kept = store.withdraw(GOOGLE_FONTS, "Test Sans").unwrap();
        assert_eq!(kept, [outside.join("TestSans-Bold.ttf")], "a path the store doesn't put copies at is left alone");
        assert!(outside.join("TestSans-Bold.ttf").is_file());
        std::fs::remove_file(&copies[0]).unwrap();
        std::fs::remove_dir(shared.join("testsans")).unwrap();
        std::os::unix::fs::symlink(&outside, shared.join("testsans")).unwrap();
        assert!(matches!(store.make_available(GOOGLE_FONTS, "Test Sans"), Err(Error::Conflict(_))));
        assert_eq!(entries(&outside), ["TestSans-Bold.ttf"]);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn a_ledger_that_cant_be_understood_is_kept_and_blocks_changes() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, shared) = shared_store(&server, "os-fonts-bad-ledger");
        store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        let mut l = ledger(&dir);
        l["families"][0]["files"][0]["mechanism"] = json!("hardlink");
        let bytes = l.to_string();
        std::fs::write(dir.join("os-fonts.json"), &bytes).unwrap();

        assert!(!store.is_available(GOOGLE_FONTS, "Test Sans"));
        assert!(matches!(store.make_available(GOOGLE_FONTS, "Test Sans"), Err(Error::Ledger(_))));
        assert!(matches!(store.withdraw(GOOGLE_FONTS, "Test Sans"), Err(Error::Ledger(_))));
        assert!(matches!(store.remove_family(GOOGLE_FONTS, "Test Sans"), Err(Error::Ledger(_))));
        assert_eq!(std::fs::read_to_string(dir.join("os-fonts.json")).unwrap(), bytes);
        assert_eq!(entries(&shared.join("testsans")).len(), 3);
        assert!(store.installed_family(GOOGLE_FONTS, "Test Sans").is_some());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn store_families_and_named_instances_conflict_by_postscript_name() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let index = index_of(&fixture().index).unwrap();
        let (store, dir, root, shared) = shared_store(&server, "os-fonts-families");
        for name in ["Shared One", "Shared Two", "Test Var"] {
            store.install_family(&index, index.family(name).unwrap(), &Cancel::new(), &mut none).unwrap();
        }
        // Both families' index entries name the face Shared-Regular.
        store.make_available(GOOGLE_FONTS, "Shared One").unwrap();
        match store.make_available(GOOGLE_FONTS, "Shared Two") {
            Err(Error::Conflict(c)) => {
                assert_eq!(c, [Conflict { postscript: Some("Shared-Regular".into()), path: shared.join("sharedone/SharedOne-Regular.ttf") }])
            }
            other => panic!("{other:?}"),
        }
        // A static system face named as one of a variable font's instances.
        let system = root.join("usr/share/fonts");
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(system.join("TestVar-Bold.ttf"), font("Test Var", "Bold", 700)).unwrap();
        match store.make_available(GOOGLE_FONTS, "Test Var") {
            Err(Error::Conflict(c)) => assert_eq!(c, [Conflict { postscript: Some("TestVar-Bold".into()), path: system.join("TestVar-Bold.ttf") }]),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_deleted_copy_is_pending_and_copied_again() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let (store, dir, root, _shared) = shared_store(&server, "os-fonts-deleted");
        let copies = store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        std::fs::remove_file(&copies[0]).unwrap();
        assert_eq!(store.pending_files(GOOGLE_FONTS, "Test Sans").len(), 1);
        assert_eq!(store.make_available(GOOGLE_FONTS, "Test Sans").unwrap(), copies);
        assert!(copies.iter().all(|c| c.is_file()));
        assert!(store.pending_files(GOOGLE_FONTS, "Test Sans").is_empty());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reinstalling_an_available_family_checks_cancellation_before_restoring_a_copy() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let index = index_of(&fixture().index).unwrap();
        let family = index.family("Test Sans").unwrap();
        let (mut store, dir, root, _) = shared_store(&server, "os-fonts-reinstall");
        let copies = store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        std::fs::remove_file(&copies[0]).unwrap();

        let canceled = Cancel::new();
        canceled.cancel();
        assert!(matches!(store.install_family(&index, family, &canceled, &mut none), Err(Error::Cancelled)));
        assert!(!copies[0].exists());

        store.after_share = Some(Cancel::cancel);
        let cancel = Cancel::new();
        store.install_family(&index, family, &cancel, &mut none).unwrap();
        assert!(cancel.is_cancelled());
        assert!(copies[0].is_file());
        assert!(store.pending_files(GOOGLE_FONTS, "Test Sans").is_empty());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_agent_never_changes_the_os_font_folder() {
        let server = Server::start();
        server.serve_fixture(&fixture());
        let index = index_of(&fixture().index).unwrap();
        let (store, dir, root, shared) = shared_store(&server, "os-fonts-agent");
        store.remove_files(GOOGLE_FONTS, "Test Sans", &["TestSans-Italic.ttf".into()]).unwrap();
        store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        let family = shared.join("testsans");
        let before = entries(&family);
        assert_eq!(before, ["TestSans-Bold.ttf", "TestSans-Regular.ttf"]);

        // An agent's install stays in the store, listed as not yet available.
        let agent =
            FontStore::new(dir.clone(), Caller::Agent).with_client(server.client()).with_os_fonts(OsFontFolder::at(&shared, OsFontLayout::Folders));
        let italic = index.find_face("Test Sans", "Italic").unwrap();
        let installed = agent.install_face(&index, italic, &Cancel::new(), &mut none).unwrap();
        assert_eq!(installed.available_to_all, None);
        assert_eq!(entries(&family), before);
        assert_eq!(store.pending_files(GOOGLE_FONTS, "Test Sans"), ["TestSans-Italic.ttf"]);

        // An agent can't remove what has copies; the user can.
        assert!(matches!(agent.remove_family(GOOGLE_FONTS, "Test Sans"), Err(Error::NotAllowed)));
        assert!(matches!(agent.remove_files(GOOGLE_FONTS, "Test Sans", &["TestSans-Bold.ttf".into()]), Err(Error::NotAllowed)));
        assert_eq!(store.installed_family(GOOGLE_FONTS, "Test Sans").unwrap().files.len(), 3);
        assert_eq!(entries(&family), before);
        agent.remove_files(GOOGLE_FONTS, "Test Sans", &["TestSans-Italic.ttf".into()]).unwrap();

        store.install_face(&index, italic, &Cancel::new(), &mut none).unwrap();
        assert_eq!(entries(&family), ["TestSans-Bold.ttf", "TestSans-Italic.ttf", "TestSans-Regular.ttf"], "the user's install copies it");
        assert!(store.pending_files(GOOGLE_FONTS, "Test Sans").is_empty());
        store.remove_family(GOOGLE_FONTS, "Test Sans").unwrap();
        assert!(!family.exists());

        let choice = || store.installed_family(GOOGLE_FONTS, "Test Sans").unwrap().available_to_all;
        let regular = index.find_face("Test Sans", "Regular").unwrap();
        let bold = index.find_face("Test Sans", "Bold").unwrap();
        agent.install_face(&index, regular, &Cancel::new(), &mut none).unwrap();
        assert_eq!(choice(), Some(false));
        store.install_face(&index, bold, &Cancel::new(), &mut none).unwrap();
        assert_eq!(choice(), Some(false));
        agent.install_face(&index, italic, &Cancel::new(), &mut none).unwrap();
        assert_eq!(choice(), Some(false));
        assert!(!family.exists());
        assert!(!store.is_available(GOOGLE_FONTS, "Test Sans"));
        agent.remove_files(GOOGLE_FONTS, "Test Sans", &["TestSans-Italic.ttf".into()]).unwrap();

        store.set_available_to_all_choice(GOOGLE_FONTS, "Test Sans", true).unwrap();
        store.make_available(GOOGLE_FONTS, "Test Sans").unwrap();
        let before = ledger(&dir);
        agent.install_face(&index, italic, &Cancel::new(), &mut none).unwrap();
        assert_eq!(choice(), Some(true));
        assert_eq!(entries(&family), ["TestSans-Bold.ttf", "TestSans-Regular.ttf"]);
        assert_eq!(ledger(&dir), before);
        assert_eq!(store.pending_files(GOOGLE_FONTS, "Test Sans"), ["TestSans-Italic.ttf"]);

        store.set_available_to_all_choice(GOOGLE_FONTS, "Test Sans", false).unwrap();
        store.withdraw(GOOGLE_FONTS, "Test Sans").unwrap();
        assert!(!family.exists());
        assert!(!store.is_available(GOOGLE_FONTS, "Test Sans"));
        agent.remove_family(GOOGLE_FONTS, "Test Sans").unwrap();
        assert!(store.installed_family(GOOGLE_FONTS, "Test Sans").is_none());
        assert!(!family.exists());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_os_folder_follows_the_platform_and_flatpak_grants() {
        let root = temp("os-fonts-env");
        let home = root.join("home");
        let flatpak = FontEnv { os: Os::Unix, root: root.clone(), home: Some(home.clone()), flatpak: true, ..Default::default() };
        let with = |vars: &[(&str, &str)], env: &FontEnv| {
            let vars: Vec<(String, String)> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            OsFontFolder::for_env_with(env, &move |k| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.into())).map(|f| f.dir().to_path_buf())
        };
        let info = |filesystems: &str| std::fs::write(root.join(".flatpak-info"), format!("[Context]\nfilesystems={filesystems}\n")).unwrap();

        let unix = FontEnv { flatpak: false, xdg_data_home: Some(root.join("data")), ..flatpak.clone() };
        assert_eq!(with(&[], &unix), Ok(root.join("data/fonts/Craft")));
        assert!(with(&[("SNAP", "/snap/x")], &unix).is_err());
        let mac = FontEnv { os: Os::MacOs, ..unix.clone() };
        assert_eq!(with(&[], &mac), Ok(home.join("Library/Fonts")));
        assert!(with(&[("APP_SANDBOX_CONTAINER_ID", "x")], &mac).is_err());
        let windows = FontEnv { os: Os::Windows, local_app_data: Some(root.join("Local")), ..unix.clone() };
        assert_eq!(with(&[], &windows), Ok(root.join("Local/Microsoft/Windows/Fonts/Craft")));
        assert_eq!(with(&[], &FontEnv { local_app_data: None, ..windows.clone() }), Ok(home.join("AppData/Local/Microsoft/Windows/Fonts/Craft")));

        info("xdg-data/fonts:create;");
        assert_eq!(with(&[], &flatpak), Ok(home.join(".local/share/fonts/Craft")));
        info("xdg-data/fonts:create;!xdg-data/fonts;");
        assert!(with(&[], &flatpak).is_err(), "revoked");
        info("home:ro;");
        assert!(with(&[], &flatpak).is_err(), "read only");
        info("~/.local/share/fonts;");
        assert!(with(&[], &flatpak).is_ok());
        // Absolute on every platform: `/elsewhere` isn't on Windows.
        let elsewhere = root.join("elsewhere");
        let host = [("HOST_XDG_DATA_HOME", elsewhere.to_str().unwrap())];
        assert!(with(&host, &flatpak).is_err(), "the grant is for another folder");
        info("xdg-data/fonts;");
        assert_eq!(with(&host, &flatpak), Ok(elsewhere.join("fonts/Craft")));
        let _ = std::fs::remove_dir_all(root);
    }
}
