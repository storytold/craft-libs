use super::{Assembly, Error, Input, Limits, Member, Package, Value, ValueType, description, is_archive};
use crate::sevenz::tests::{build, stored};

const SOLID: &[u8] = include_bytes!("../../tests/data/solid.sbsar");
const COMPILED: &[u8] = include_bytes!("../../tests/data/package/assemblies/content/0000/bricks.sbsasm");
const ICON: &[u8] = include_bytes!("../../tests/data/package/assemblies/content/0000/icon.png");

fn package() -> Package {
    Package::read(SOLID).expect("a valid package")
}

fn input<'a>(package: &'a Package, identifier: &str) -> &'a Input {
    package.assemblies()[0].graphs[0].inputs.iter().find(|input| input.identifier == identifier).expect("the input is there")
}

/// The reason why a description with `graph` as its only graph is refused.
fn reason(graph: &str) -> String {
    let xml = format!("<sbsdescription formatversion=\"2.1\"><graphs>{graph}</graphs></sbsdescription>");
    match description::read("a.xml", xml.as_bytes(), &Limits::default()) {
        Err(Error::Description { path, reason }) if path == "a.xml" => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_package_gives_its_graph_with_the_icon_and_the_compiled_bytes() {
    assert!(is_archive(SOLID));
    let package = package();
    let [assembly] = package.assemblies() else { panic!("one assembly") };
    let [graph] = assembly.graphs.as_slice() else { panic!("one graph") };
    assert_eq!((assembly.format_version.as_str(), assembly.uid), ("2.1", Some(4_000_000_001)));
    assert_eq!(assembly.global_inputs[0].identifier, "$time");
    assert_eq!((graph.url.as_str(), graph.label.as_str()), ("pkg://tests/bricks", "Garden bricks"));
    assert_eq!(graph.description.as_deref(), Some("Bricks & mortar"));
    assert_eq!(graph.category.as_deref(), Some("tests/walls"));
    assert_eq!(graph.keywords.as_deref(), Some("brick, garden wall,,red"));
    assert_eq!(graph.physical_size.as_deref(), Some("100,100,2"));
    assert_eq!(graph.author_url, None);
    assert!(graph.hidden_in_library);
    assert_eq!(graph.groups[0].label, "Brick shape");
    assert_eq!(package.icon(assembly, graph), Some(ICON));
    assert_eq!(package.compiled(assembly), Some(COMPILED));
    assert_eq!(package.member("resources/1/empty.txt"), Some(&b""[..]));
    assert_eq!(package.member("bricks.xml"), None);
}

#[test]
fn compiled_bytes_use_the_description_name_or_the_only_file_beside_it() {
    let assembly =
        Assembly { path: "assemblies/bricks.xml".into(), format_version: "2.1".into(), uid: None, global_inputs: Vec::new(), graphs: Vec::new() };
    let other = "assemblies/other.sbsasm";
    let matching = "assemblies/bricks.sbsasm";
    for (paths, expected) in [
        (&[other][..], Some(other)),
        (&[other, "assemblies/extra.sbsasm"][..], None),
        (&[other, matching][..], Some(matching)),
        (&["assemblies/nested/bricks.sbsasm"][..], None),
    ] {
        let package = Package {
            members: paths.iter().map(|&path| Member { path: path.into(), data: path.as_bytes().to_vec() }).collect(),
            assemblies: vec![assembly.clone()],
        };
        assert_eq!(package.compiled(&package.assemblies()[0]), expected.map(str::as_bytes), "{paths:?}");
    }
}

#[test]
fn inputs_give_typed_defaults_and_their_controls() {
    let package = package();
    let size = input(&package, "$outputsize");
    assert_eq!((&size.default, &size.gui), (&Some(Value::Integers(vec![8, 9])), &None));
    assert_eq!(size.alters, [11, 12]);

    let wear = input(&package, "wear");
    let gui = wear.gui.as_ref().expect("a slider");
    assert_eq!(wear.default, Some(Value::Floats(vec![0.25])));
    assert_eq!((gui.min.as_slice(), gui.max.as_slice(), gui.step, gui.clamp), (&[0.0][..], &[1.0][..], Some(0.01), true));
    assert_eq!((gui.group.as_deref(), gui.visible_if.as_deref()), (Some("Shape"), Some("input.kind == 2")));

    let kind = input(&package, "kind");
    let choices: Vec<_> = kind.gui.as_ref().expect("a combo box").choices.iter().map(|choice| (choice.value, choice.text.as_str())).collect();
    assert_eq!(choices, [(1, "Clay"), (2, "Stone")]);
    assert!(kind.alters.is_empty());

    let mask = input(&package, "mask");
    let gui = mask.gui.as_ref().expect("an image");
    assert_eq!((mask.value_type, &mask.default), (ValueType::Image, &None));
    assert_eq!((gui.color_type.as_deref(), gui.usages[0].name.as_str()), (Some("grayscale"), "opacity"));

    assert_eq!(input(&package, "sign").default, Some(Value::Text("Garden".into())));
    let other = input(&package, "offset");
    assert_eq!((other.value_type, &other.default), (ValueType::Other(77), &Some(Value::Text("1;2".into()))));
    assert_eq!(other.gui.as_ref().expect("a button").labels, ["Off", "On"]);

    let sparse = br#"<sbsdescription formatversion="2.1"><graphs><graph pkgurl="a"><inputs>
        <input uid="1" identifier="toggle" type="4"><inputgui><guibutton label1="On"/></inputgui></input>
        <input uid="2" identifier="slider" type="2"><inputgui><guislider label0="X" label2="Z"/></inputgui></input>
    </inputs></graph></graphs></sbsdescription>"#;
    let assembly = description::read("a.xml", sparse, &Limits::default()).expect("a description with sparse labels");
    let [toggle, slider] = assembly.graphs[0].inputs.as_slice() else { panic!("two inputs") };
    assert_eq!(toggle.gui.as_ref().expect("a button").labels, ["", "On"]);
    assert_eq!(slider.gui.as_ref().expect("a slider").labels, ["X", "", "Z"]);
}

#[test]
fn outputs_and_presets_name_the_inputs_and_usages() {
    let package = package();
    let graph = &package.assemblies()[0].graphs[0];
    let [color, height] = graph.outputs.as_slice() else { panic!("two outputs") };
    assert_eq!((color.value_type, color.format, color.width, color.dynamic_size), (Some(ValueType::Image), Some(16), Some(256), true));
    assert_eq!((color.label.as_deref(), color.usages[0].name.as_str()), (Some("Base Color"), "baseColor"));
    assert_eq!((height.value_type, height.width, height.dynamic_size, height.usages.len()), (None, None, false, 0));

    let [preset] = graph.presets.as_slice() else { panic!("one preset") };
    assert_eq!(preset.label, "Old wall");
    let values: Vec<_> = preset.values.iter().map(|value| (value.uid, value.value.clone())).collect();
    let expected = [
        (21, Value::Floats(vec![0.75])),
        (22, Value::Floats(vec![0.5, 0.25, 0.0, 1.0])),
        (25, Value::Text("Mind the wall, please".into())),
        // No input has this uid. The preset keeps the value.
        (99, Value::Integers(vec![-3])),
    ];
    assert_eq!(values, expected);
}

#[test]
fn a_malformed_value_is_an_error_that_names_it() {
    let input = |attributes: &str| reason(&format!("<graph pkgurl=\"a\"><inputs><input identifier=\"wear\" {attributes}/></inputs></graph>"));
    for attributes in [
        r#"uid="1" type="0" default="""#,
        r#"uid="1" type="0" default="nan""#,
        r#"uid="1" type="0" default="1e60""#,
        r#"uid="1" type="1" default="1""#,
        r#"uid="1" type="4" default="0.5""#,
        r#"uid="1" type="8" default="1,2,3""#,
    ] {
        assert_eq!(input(attributes), "the default of <input> \"wear\" is not valid", "{attributes}");
    }
    assert_eq!(input(r#"uid="1""#), "<input> has no type");
    assert_eq!(input(r#"type="0""#), "<input> has no uid");
    assert_eq!(input(r#"uid="-1" type="0""#), "the uid of <input> \"wear\" is not valid");
    assert_eq!(input(r#"uid="1" type="0" alteroutputs="1,x""#), "the alteroutputs of <input> \"wear\" is not valid");
    assert_eq!(reason("<graph/>"), "<graph> has no pkgurl");
    let preset = r#"<graph pkgurl="a"><sbspresets><sbspreset><presetinput identifier="a" uid="1" type="0"/></sbspreset></sbspresets></graph>"#;
    assert_eq!(reason(preset), "<presetinput> has no value");
}

#[test]
fn a_uid_is_used_once_in_each_list_of_inputs_or_outputs() {
    let input = r#"<input uid="7" identifier="a" type="0"/>"#;
    let output = r#"<output uid="7" identifier="a"/>"#;
    let graph = |inputs: &str, outputs: &str| format!(r#"<graph pkgurl="a"><inputs>{inputs}</inputs><outputs>{outputs}</outputs></graph>"#);
    assert_eq!(reason(&graph(&input.repeat(2), "")), "more than one <input> has the uid 7");
    assert_eq!(reason(&graph("", &output.repeat(2))), "more than one <output> has the uid 7");

    let read = |global: &str, graphs: &str| {
        let xml =
            format!(r#"<sbsdescription formatversion="2.1"><global><inputs>{global}</inputs></global><graphs>{graphs}</graphs></sbsdescription>"#);
        description::read("a.xml", xml.as_bytes(), &Limits::default())
    };
    let repeated = Error::Description { path: "a.xml".into(), reason: "more than one <input> has the uid 7".into() };
    assert_eq!(read(&input.repeat(2), ""), Err(repeated));

    // Each list has its own uids, so the same number may appear once in every one of them.
    let assembly = read(input, &graph(input, output).repeat(2)).expect("lists that do not repeat a uid");
    assert_eq!(assembly.global_inputs[0].uid, 7);
    let uids: Vec<_> = assembly.graphs.iter().map(|graph| (graph.inputs[0].uid, graph.outputs[0].uid)).collect();
    assert_eq!(uids, [(7, 7), (7, 7)]);
}

#[test]
fn the_range_of_a_control_has_one_number_or_one_for_each_component() {
    let graph = |value_type: u32, control: &str, range: &str| {
        format!(
            r#"<graph pkgurl="a"><inputs><input uid="1" identifier="a" type="{value_type}"><inputgui><{control} {range}/></inputgui></input></inputs></graph>"#
        )
    };
    let bounds = |value_type: u32, control: &str, range: &str| {
        let xml = format!("<sbsdescription formatversion=\"2.1\"><graphs>{}</graphs></sbsdescription>", graph(value_type, control, range));
        let mut assembly = description::read("a.xml", xml.as_bytes(), &Limits::default()).expect("a valid range");
        let gui = assembly.graphs[0].inputs[0].gui.take().expect("a control");
        (gui.min, gui.max)
    };
    for control in ["guislider", "guiangle"] {
        for (value_type, range, name) in [
            (0, r#"min="0,1" max="2,3""#, "min"),
            (0, r#"min="0" max="2,3""#, "max"),
            (1, r#"min="0,0,0""#, "min"),
            (2, r#"max="1,1""#, "max"),
            (3, r#"min="0,0,0""#, "min"),
            (4, r#"max="1,2""#, "max"),
            (8, r#"min="1,2,3""#, "min"),
        ] {
            let expected = format!("the {name} of <{control}> \"\" is not valid");
            assert_eq!(reason(&graph(value_type, control, range)), expected, "type {value_type}, {range}");
        }
        assert_eq!(bounds(2, control, ""), (vec![], vec![]));
        assert_eq!(bounds(2, control, r#"min="0" max="1,2,3""#), (vec![0.0], vec![1.0, 2.0, 3.0]));
        assert_eq!(bounds(8, control, r#"min="1,2" max="9""#), (vec![1.0, 2.0], vec![9.0]));
        // The number of components of this type is not known, so any count is kept.
        assert_eq!(bounds(77, control, r#"min="0,1" max="2,3,4""#), (vec![0.0, 1.0], vec![2.0, 3.0, 4.0]));
    }
}

#[test]
fn a_document_type_may_name_a_dtd_but_not_declare_entities() {
    let read = |doctype: &str| {
        let xml = format!("\u{feff}<?xml version=\"1.0\"?><!-- a --> {doctype}\n<sbsdescription formatversion=\"2.1\"/>");
        description::read("a.xml", xml.as_bytes(), &Limits::default())
    };
    for doctype in ["", "<!DOCTYPE sbsdescription>", "<!DOCTYPE sbsdescription SYSTEM \"a>[.dtd\" [ ] >"] {
        assert!(read(doctype).is_ok(), "{doctype}");
    }
    for doctype in [
        "<!DOCTYPE>",
        "<!DOCTYPE >",
        "<!DOCTYPEsbsdescription>",
        "<!DOCTYPE sbsdescription other>",
        "<!DOCTYPE sbsdescription [<!ENTITY a \"b\">]>",
        "<!DOCTYPE sbsdescription",
        "<!DOCTYPE sbsdescription [",
    ] {
        assert!(matches!(read(doctype), Err(Error::Description { .. })), "{doctype}");
    }
    let root = r#"<sbsdescription formatversion="2.1"/>"#;
    for prolog in [
        r#"<?xml version="1.0" version="1.0"?><!DOCTYPE sbsdescription>"#,
        r#"<!DOCTYPE sbsdescription><?xml version="1.0"?>"#,
        "<!-- a--b --><!DOCTYPE sbsdescription>",
        "<??><!DOCTYPE sbsdescription>",
    ] {
        let xml = format!("{prolog}{root}");
        assert!(matches!(description::read("a.xml", xml.as_bytes(), &Limits::default()), Err(Error::Description { .. })), "{prolog}");
    }
}

#[test]
fn a_description_over_its_limits_or_of_another_kind_is_refused() {
    let small = Limits { description_bytes: 100, ..Limits::default() };
    assert!(matches!(Package::read_with_limits(SOLID, &small), Err(Error::TooLarge { limit: 100, .. })));
    let few = Limits { description_nodes: 10, ..Limits::default() };
    assert!(matches!(Package::read_with_limits(SOLID, &few), Err(Error::Description { .. })));
    assert!(matches!(description::read("a.xml", b"<package/>", &Limits::default()), Err(Error::Description { .. })));
}

#[test]
fn an_archive_without_a_description_is_not_a_package() {
    let archive = build(&[stored("resources/other.xml", b"<other/>")]);
    assert_eq!(Package::read(&archive).err(), Some(Error::NoDescription));
}

#[test]
fn assemblies_are_read_in_archive_order_and_errors_name_the_member() {
    let first = "assemblies/z.xml";
    let second = "assemblies/a.xml";
    let first_xml = br#"<sbsdescription formatversion="2.1" asmuid="1"/>"#;
    let second_xml = br#"<sbsdescription formatversion="2.1" asmuid="2"/>"#;
    let archive = build(&[stored(first, first_xml), stored(second, second_xml)]);
    let package = Package::read(&archive).expect("a package with two assemblies");
    let [a, b] = package.assemblies() else { panic!("two assemblies") };
    assert_eq!((a.path.as_str(), a.uid, b.path.as_str(), b.uid), (first, Some(1), second, Some(2)));

    let archive = build(&[stored(first, first_xml), stored(second, b"<sbsdescription")]);
    assert!(matches!(Package::read(&archive), Err(Error::Description { path, .. }) if path == second));
}
