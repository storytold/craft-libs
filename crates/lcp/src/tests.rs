use super::*;

fn xml(models: &str) -> String {
    format!(
        r#"<photoshop:CameraProfiles xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:c="http://ns.adobe.com/photoshop/1.0/camera-profile"><rdf:RDF><rdf:Description c:LensPrettyName="Synthetic" c:FocalLength="50">{models}</rdf:Description></rdf:RDF></photoshop:CameraProfiles>"#
    )
}

fn perspective(k: f64) -> String {
    format!(r#"<c:PerspectiveModel c:FocalLengthX="1" c:FocalLengthY="1" c:ImageXCenter="0.5" c:ImageYCenter="0.5" c:RadialDistortParam1="{k}"/>"#)
}

#[test]
fn parses_attributes_and_rdf_child_properties() {
    let input = xml(
        r#"<c:PerspectiveModel><rdf:Description><c:FocalLengthX>1.2</c:FocalLengthX><c:FocalLengthY>1.1</c:FocalLengthY><c:RadialDistortParam1>-0.2</c:RadialDistortParam1><c:RadialDistortParam2>0.01</c:RadialDistortParam2><c:RadialDistortParam3>0.001</c:RadialDistortParam3><c:TangentialDistortParam1>0.003</c:TangentialDistortParam1></rdf:Description></c:PerspectiveModel><c:VignetteModel c:FocalLengthX="1" c:FocalLengthY="1" c:VignetteModelParam1="-0.4"/><c:ChromaticRedGreenModel c:FocalLengthX="1" c:FocalLengthY="1" c:ScaleFactor="1.01"/><c:ChromaticBlueGreenModel c:FocalLengthX="1" c:FocalLengthY="1" c:ScaleFactor="0.99"/>"#,
    );
    let p = parse(input.as_bytes()).unwrap();
    assert_eq!(p.name, "Synthetic");
    assert_eq!(p.distortion.focal, [1.2, 1.1]);
    assert_eq!(p.distortion.radial, [-0.2, 0.01, 0.001]);
    assert_eq!(p.distortion.tangential, [0.003, 0.0]);
    assert_eq!(p.vignette.unwrap().radial, [-0.4, 0.0, 0.0]);
    assert_eq!(p.red.unwrap().scale, 1.01);
    assert_eq!(p.blue.unwrap().scale, 0.99);
}

#[test]
fn rejects_malformed_hostile_and_ambiguous_profiles() {
    for input in [
        "<CameraProfiles><PerspectiveModel></CameraProfiles>".to_owned(),
        "<!DOCTYPE CameraProfiles [<!ENTITY x SYSTEM 'file:///private'>]><CameraProfiles>&x;</CameraProfiles>".to_owned(),
        xml(&perspective(f64::NAN)),
        xml(&perspective(f64::INFINITY)),
        xml(&perspective(1e50)),
        xml(&format!("{}{}", perspective(0.0), perspective(0.1))),
        xml(r#"<c:PerspectiveModel c:FocalLengthX="0"/>"#),
        xml("<c:FisheyeModel/>"),
        xml(&format!("{}{}{}", "<x>".repeat(35), perspective(0.0), "</x>".repeat(35))),
        " ".repeat(MAX_BYTES + 1),
    ] {
        assert!(parse(input.as_bytes()).is_err(), "accepted hostile LCP");
    }
}

#[test]
fn omitted_normalized_intrinsics_are_rejected_instead_of_using_exif_millimetres() {
    for model in [
        r#"<c:PerspectiveModel c:RadialDistortParam1="-0.4"/>"#,
        r#"<c:PerspectiveModel c:FocalLengthX="1"/>"#,
        r#"<c:PerspectiveModel c:FocalLengthY="1"/>"#,
    ] {
        assert!(parse(xml(model).as_bytes()).unwrap_err().contains("explicit normalized"));
    }
    let explicit = parse(xml(&perspective(-0.4)).as_bytes()).unwrap();
    assert_eq!(explicit.distortion.focal, [1.0, 1.0]);
    let optional = xml(&format!(r#"{}<c:VignetteModel c:VignetteModelParam1="-0.2"/>"#, perspective(0.0)));
    assert!(parse(optional.as_bytes()).unwrap_err().contains("explicit normalized"));
}

#[test]
fn models_from_distinct_entries_cannot_be_combined_even_at_the_same_focal_length() {
    let distortion = perspective(-0.2);
    let vignette = r#"<c:VignetteModel c:FocalLengthX="1" c:FocalLengthY="1" c:VignetteModelParam1="-0.4"/>"#;
    let split = xml(&format!(
        r#"<rdf:Seq><rdf:li><rdf:Description c:FocalLength="50" c:ApertureValue="4">{distortion}</rdf:Description></rdf:li><rdf:li><rdf:Description c:FocalLength="50" c:ApertureValue="8">{vignette}</rdf:Description></rdf:li></rdf:Seq>"#
    ));
    assert!(parse(split.as_bytes()).unwrap_err().contains("multiple LCP calibration entries"));
    let single = xml(&format!(
        r#"<rdf:Seq><rdf:li><rdf:Description c:FocalLength="50" c:ApertureValue="4">{distortion}{vignette}</rdf:Description></rdf:li></rdf:Seq>"#
    ));
    assert!(parse(single.as_bytes()).unwrap().vignette.is_some());
}

#[test]
fn nested_optional_models_belong_to_the_enclosing_calibration_entry() {
    let optional = r#"<c:VignetteModel c:FocalLengthX="1" c:FocalLengthY="1" c:VignetteModelParam1="-0.4"/><c:ChromaticRedGreenModel c:FocalLengthX="1" c:FocalLengthY="1" c:ScaleFactor="1.01"/>"#;
    for description in [false, true] {
        let contents = if description {
            format!(r#"<rdf:Description c:FocalLengthX="1" c:FocalLengthY="1" c:RadialDistortParam1="-0.2">{optional}</rdf:Description>"#)
        } else {
            optional.to_owned()
        };
        let nested =
            format!(r#"<c:PerspectiveModel c:FocalLengthX="1" c:FocalLengthY="1" c:RadialDistortParam1="-0.2">{contents}</c:PerspectiveModel>"#);
        let profile = parse(xml(&nested).as_bytes()).unwrap();
        assert_eq!(profile.distortion.radial[0], -0.2);
        assert_eq!(profile.vignette.unwrap().radial[0], -0.4);
        assert_eq!(profile.red.unwrap().scale, 1.01);
        let duplicate = xml(&format!("{nested}{optional}"));
        assert!(parse(duplicate.as_bytes()).is_err(), "nested and sibling copies of the same correction remain ambiguous");
    }
}
