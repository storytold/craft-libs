use craft_image_codecs::{
    Limits,
    pds4::{Encoding, images},
};

fn product(areas: &str) -> String {
    format!(r#"<Product_Observational xmlns="http://pds.nasa.gov/pds4/pds/v1">{areas}</Product_Observational>"#)
}

fn area(name: &str, objects: &str) -> String {
    format!("<File_Area_Observational><File><file_name>{name}</file_name></File>{objects}</File_Area_Observational>")
}

fn array(id: &str, offset: usize, kind: &str) -> String {
    format!(
        r#"<Array_2D_Image><local_identifier>{id}</local_identifier>
        <offset unit="byte">{offset}</offset><axes>2</axes>
        <axis_index_order>Last Index Fastest</axis_index_order>
        <Element_Array><data_type>{kind}</data_type><scaling_factor>2</scaling_factor></Element_Array>
        <Axis_Array><axis_name>Sample</axis_name><elements>3</elements><sequence_number>2</sequence_number></Axis_Array>
        <Axis_Array><axis_name>Line</axis_name><elements>2</elements><sequence_number>1</sequence_number></Axis_Array>
        </Array_2D_Image>"#
    )
}

fn label() -> String {
    product(&area("sky.img", &array("sky", 0, "UnsignedByte")))
}

#[test]
fn choose_by_file_and_identifier_among_headers_and_other_objects() {
    let first = array("sky", 5, "SignedMSB2");
    let second = array("quality", 18, "UnsignedByte");
    let header = r#"<Header><offset unit="byte">0</offset><object_length unit="byte">5</object_length></Header>"#;
    let a = area("sky.img", &format!("{header}{first}<Table_Binary/>{second}"));
    let b = area("dark.bin", &array("dark", 0, "UnsignedLSB2"));
    let xml = product(&format!("<File_Area_Observational><Table_Character/></File_Area_Observational>{a}{b}"));
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    assert_eq!(list.len(), 3);
    let file = [9, 9, 9, 9, 9, 0x80, 0, 0xff, 0xff, 0, 0, 0, 1, 1, 2, 0x7f, 0xff, 7, 1, 2, 3, 4, 5, 6, 8];
    assert_eq!(list[0].file_name(), "sky.img");
    assert_eq!(list[0].byte_range(), 5..17);
    assert_eq!(list[0].dimensions(), (3, 2));
    assert_eq!(list[0].encoding(), Encoding::SignedMSB2);
    let sky = list[0].read("sky.img", &file).unwrap();
    assert_eq!(sky.bytes(), &file[5..17]);
    assert_eq!(sky.samples().collect::<Vec<_>>(), [-32768., -1., 0., 1., 258., 32767.]);
    assert_eq!(list[1].local_identifier(), Some("quality"));
    assert_eq!(list[1].read("sky.img", &file).unwrap().bytes(), [1, 2, 3, 4, 5, 6]);
    assert!(list[2].read("sky.img", &file).is_err());
    assert_eq!(list[2].read("dark.bin", &file).unwrap().samples().next(), Some(2313.));
    for end in 0..24 {
        assert!(list[1].read("sky.img", &file[..end]).is_err());
    }
}

#[test]
fn unscaled_signed_unsigned_and_ieee_values() {
    for (kind, bytes, expected) in [
        ("SignedByte", vec![0x81], -127.),
        ("UnsignedByte", vec![0x81], 129.),
        ("SignedMSB2", vec![0xff, 0xfe], -2.),
        ("SignedLSB2", vec![1, 0x80], -32767.),
        ("UnsignedMSB2", vec![0xff, 0xfe], 65534.),
        ("UnsignedLSB2", vec![0xfe, 0xff], 65534.),
        ("SignedMSB4", vec![0x80, 0, 0, 1], -2147483647.),
        ("SignedLSB4", vec![1, 0, 0, 0x80], -2147483647.),
        ("UnsignedMSB4", vec![0xff, 0xff, 0xff, 0xfe], 4294967294.),
        ("UnsignedLSB4", vec![0xfe, 0xff, 0xff, 0xff], 4294967294.),
        ("IEEE754MSBSingle", vec![0xbf, 0xc0, 0, 0], -1.5),
        ("IEEE754LSBSingle", vec![0, 0, 0xc0, 0xbf], -1.5),
        ("IEEE754MSBDouble", vec![0x3f, 0xe0, 0, 0, 0, 0, 0, 0], 0.5),
        ("IEEE754LSBDouble", vec![0, 0, 0, 0, 0, 0, 0xe0, 0x3f], 0.5),
    ] {
        let xml = label().replace("UnsignedByte", kind);
        let list = images(xml.as_bytes(), Limits::default()).unwrap();
        let data = bytes.repeat(6);
        let r = list[0].read("sky.img", &data).unwrap();
        assert_eq!(r.samples().collect::<Vec<_>>(), [expected; 6], "{kind}");
        assert_eq!(r.bytes(), data);
    }
}

#[test]
fn verifies_whole_file_identity_when_available() {
    let xml =
        label().replace("</File>", r#"<file_size unit="byte">6</file_size><md5_checksum>E10ADC3949BA59ABBE56E057F20F883E</md5_checksum></File>"#);
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    assert!(list[0].read("sky.img", b"123456").is_ok());
    assert!(list[0].read("sky.img", b"123457").is_err());
    assert!(list[0].read("sky.img", b"1234567").is_err());
    assert!(list[0].read("SKY.IMG", b"123456").is_err());
    refuse(&xml.replace(">6<", ">5<"));
    refuse(&xml.replace("E10ADC", "xx"));
}

fn refuse(xml: &str) {
    assert!(images(xml.as_bytes(), Limits::default()).is_err(), "{xml}");
}

#[test]
fn use_only_core_namespace_and_direct_image_objects() {
    let xml = label()
        .replace("<Array_2D_Image>", r#"<m:Array_2D_Image xmlns:m="urn:other"/><Array_2D_Image>"#)
        .replace("<axes>2</axes>", r#"<z:axes xmlns:z="http://pds.nasa.gov/pds4/pds/v1">2</z:axes>"#)
        .replace("<local_identifier>sky</local_identifier>", "");
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].local_identifier(), None);
    for (old, new) in [
        ("pds/v1", "pds/v2"),
        ("File_Area_Observational", "File_Area_Browse"),
        ("Array_2D_Image", "Array_3D_Image"),
        ("Array_2D_Image", "Array_2D_Spectrum"),
        ("<axes>", "<axes>2</axes><axes>"),
        ("<File>", "<File/><File>"),
        ("<axes>2", "<axes><b>2</b>"),
        ("sky.img", "sky&unknown;.img"),
        ("UnsignedByte", "ComplexMSB8"),
        ("<offset ", "<offset unit=\"byte\" "),
        ("unit=\"byte\"", "unit=\"bit\""),
        ("Last Index", "First Index"),
        ("Sample", "Line"),
        (">2</sequence_number>", ">1</sequence_number>"),
        (">3</elements>", ">0</elements>"),
        ("</File>", "</File><Header><offset unit=\"byte\">0</offset><object_length unit=\"byte\">1</object_length></Header>"),
    ] {
        refuse(&label().replace(old, new));
    }
    refuse(&format!("<!DOCTYPE Product_Observational>{}", label()));
    refuse(&label().repeat(2));
}

#[test]
fn refuse_paths_device_names_and_ambiguous_file_or_image_selection() {
    for name in ["../x", "..&#47;x", r"C:\x", "a:b", "COM1.bin", "AUX", "NUL.img", "http://a", "x.", "a b", ""] {
        refuse(&label().replace("sky.img", name));
    }
    let a = array("a", 0, "SignedByte");
    for b in [array("a", 6, "SignedByte"), array("b", 5, "SignedByte")] {
        refuse(&product(&area("a.img", &format!("{a}{b}"))));
    }
    refuse(&product(&(area("a.img", &a) + &area("A.IMG", &array("b", 0, "SignedByte")))));
}

#[test]
fn bound_label_dimensions_bytes_and_extent_arithmetic() {
    for limits in [Limits::new(2, 2, 6, 6), Limits::new(3, 1, 6, 6), Limits::new(3, 2, 5, 6), Limits::new(3, 2, 6, 5)] {
        assert!(images(label().as_bytes(), limits).is_err());
    }
    let big = label()
        .replace("UnsignedByte", "IEEE754MSBDouble")
        .replace(">3</elements>", ">4294967295</elements>")
        .replace(">2</elements>", ">4294967295</elements>");
    assert!(images(big.as_bytes(), Limits::none()).is_err());
    refuse(&product(&area("a.img", &array("a", usize::MAX, "SignedByte"))));
    refuse(&label().replace("</offset>", "</offset><object_length unit=\"byte\">5</object_length>"));
    assert!(images(format!("{}{}", label(), " ".repeat(4 << 20)).as_bytes(), Limits::none()).is_err());
    refuse(&product(&area("x", &(0..257).map(|i| array(&i.to_string(), i * 6, "SignedByte")).collect::<String>())));
}

#[test]
fn nil_values_are_not_measurements_even_if_text_survives() {
    let xml = label().replace("<Product_Observational ", r#"<Product_Observational xmlns:x="http://www.w3.org/2001/XMLSchema-instance" "#);
    for name in [
        "Product_Observational",
        "File_Area_Observational",
        "File",
        "file_name",
        "Array_2D_Image",
        "Axis_Array",
        "axes",
        "elements",
        "data_type",
        "offset",
    ] {
        let end = if matches!(name, "Product_Observational" | "offset") { " " } else { ">" };
        let nil = xml.replacen(&format!("<{name}{end}"), &format!("<{name} x:nil=\"true\"{end}"), 1);
        refuse(&nil);
        assert!(images(nil.replace("true", "false").as_bytes(), Limits::default()).is_ok());
    }
    refuse(&xml.replace("</File>",r#"</File><Header><local_identifier>sky</local_identifier><offset unit="byte">6</offset><object_length unit="byte">1</object_length></Header>"#));
}

#[test]
fn planar_storage_is_independent_of_the_display_band_mapping() {
    let cube = array("scene", 6, "UnsignedByte")
        .replace("Array_2D_Image", "Array_3D_Image")
        .replace(">2</axes>", ">3</axes>")
        .replace(">2</sequence_number>", ">3</sequence_number>")
        .replace(">1</sequence_number>", ">2</sequence_number>")
        .replace(
            "</Element_Array>",
            "</Element_Array><Axis_Array><axis_name>Band</axis_name><elements>3</elements><sequence_number>1</sequence_number></Axis_Array>",
        );
    let objects = area("multi.img", &(array("mask", 0, "UnsignedByte") + &cube));
    let display = r#"<Observation_Area><Discipline_Area><d:Display_Settings xmlns:d="http://pds.nasa.gov/pds4/disp/v1">
        <Local_Internal_Reference><local_identifier_reference>scene</local_identifier_reference>
        <local_reference_type>display_settings_to_array</local_reference_type></Local_Internal_Reference>
        <d:Color_Display_Settings><d:color_display_axis>Band</d:color_display_axis><d:red_channel_band>3</d:red_channel_band>
        <d:green_channel_band>1</d:green_channel_band><d:blue_channel_band>2</d:blue_channel_band></d:Color_Display_Settings>
        </d:Display_Settings></Discipline_Area></Observation_Area>"#;
    let xml = product(&format!("{display}{objects}"));
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    assert_eq!(list[0].rgb_bands(), None);
    assert_eq!(list[1].dimensions(), (3, 2));
    assert_eq!(list[1].bands(), 3);
    assert_eq!(list[1].rgb_bands(), Some([3, 1, 2]));
    let data: Vec<_> = (0..24).collect();
    assert_eq!(list[1].read("multi.img", &data).unwrap().bytes(), &data[6..]);
    assert!(list[1].read("multi.img", &data[..23]).is_err());
    assert!(images(xml.as_bytes(), Limits::new(3, 2, 6, 17)).is_err());
    let plain = images(product(&objects).as_bytes(), Limits::default()).unwrap();
    assert_eq!(plain[1].rgb_bands(), None);
    refuse(&xml.replace(">3</d:red_channel_band>", ">4</d:red_channel_band>"));
    refuse(&xml.replace(">1</d:green_channel_band>", ">0</d:green_channel_band>"));
    refuse(&xml.replace("Band</axis_name>", "Time</axis_name>"));
    refuse(&xml.replace("d:blue_channel_band", "d:green_channel_band"));
    let settings =
        display.strip_prefix("<Observation_Area><Discipline_Area>").unwrap().strip_suffix("</Discipline_Area></Observation_Area>").unwrap();
    refuse(&xml.replace(settings, &settings.repeat(2)));
}

#[test]
fn mutated_xml_and_short_companions() {
    craft_media_testkit::hostile::hammer("PDS4", label().as_bytes(), 1000, |data| {
        if let Ok(list) = images(data, Limits::default()) {
            for image in list {
                if let Ok(r) = image.read(image.file_name(), b"123456") {
                    let _ = r.samples().count();
                }
            }
        }
    });
}

#[test]
fn refuses_same_name_camera_substitution_without_a_checksum() {
    let xml=label().replace("</File>",r#"</File><Header><offset unit="byte">0</offset><object_length unit="byte">192</object_length><parsing_standard_id>VICAR2</parsing_standard_id></Header>"#)
        .replace(">0</offset><axes>",">192</offset><axes>");
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    let file = |id: &str| {
        let mut b = format!(
            "LBLSIZE=192 FORMAT='BYTE' TYPE='IMAGE' RECSIZE=3 ORG='BSQ' NL=2 NS=3 NB=1 NBB=0 NLB=0 PROPERTY='IDENTIFICATION' PRODUCT_ID='{id}'"
        )
        .into_bytes();
        b.resize(192, 0);
        b.extend_from_slice(b"123456");
        b
    };
    assert_eq!(list[0].read("sky.img", &file("sky")).unwrap().bytes(), b"123456");
    assert!(list[0].read("sky.img", &file("sea")).is_err());
    assert!(list[0].read("sky.img", &[0; 198]).is_err());
    assert!(list[0].read_verified("sky.img", &file("sea"), None).is_err());
    assert!(list[0].read_verified("sky.img", &file("sky"), None).is_ok());
    assert!(list[0].read_verified("sky.img", &file("sky"), Some(&[0; 32])).is_err());
    let anonymous = images(label().as_bytes(), Limits::default()).unwrap();
    assert!(anonymous[0].read_verified("sky.img", b"123456", None).is_err());
    use sha2::{Digest, Sha256};
    let expected = Sha256::digest(b"123456").into();
    assert!(anonymous[0].read_verified("sky.img", b"123457", Some(&expected)).is_err());
    assert_eq!(anonymous[0].read_verified("sky.img", b"123456", Some(&expected)).unwrap().bytes(), b"123456");
}

#[test]
fn rejects_ambiguous_display_directions() {
    let settings = r#"<Observation_Area><Discipline_Area><d:Display_Settings xmlns:d="http://pds.nasa.gov/pds4/disp/v1">
        <Local_Internal_Reference><local_identifier_reference>sky</local_identifier_reference>
        <local_reference_type>display_settings_to_array</local_reference_type></Local_Internal_Reference>
        <d:Display_Direction><d:horizontal_display_axis>Sample</d:horizontal_display_axis>
        <d:horizontal_display_direction>Right to Left</d:horizontal_display_direction>
        <d:vertical_display_axis>Line</d:vertical_display_axis><d:vertical_display_direction>Bottom to Top</d:vertical_display_direction>
        </d:Display_Direction></d:Display_Settings></Discipline_Area></Observation_Area>"#;
    let xml = product(&format!("{}{}", settings, area("sky.img", &array("sky", 0, "UnsignedByte"))));
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    assert_eq!(list[0].read("sky.img", b"123456").unwrap().bytes(), b"123456");
    let d = list[0].display_direction().unwrap();
    assert!(!d.transpose && d.flip_vertical && d.flip_horizontal);
    let swap = xml.replace("Sample</d:horizontal", "Line</d:horizontal").replace("Line</d:vertical", "Sample</d:vertical");
    assert!(images(swap.as_bytes(), Limits::default()).unwrap()[0].display_direction().unwrap().transpose);
    refuse(&xml.replace("Bottom to Top", "Unknown"));
    refuse(&xml.replace("Line</d:vertical", "Sample</d:vertical"));
    refuse(&xml.replace("sky</local_identifier_reference>", "absent</local_identifier_reference>"));
    refuse(&xml.replace("d:vertical_display_direction", "d:other"));
}

#[test]
fn associates_flags_with_their_own_array_before_scaling() {
    refuse(&label().replace("</Element_Array>", "<scaling_factor>-2</scaling_factor></Element_Array>"));
    let xml=label().replace("<scaling_factor>2</scaling_factor></Element_Array>","<scaling_factor>-2</scaling_factor><value_offset>3.5</value_offset></Element_Array>\
        <Special_Constants><missing_constant>0.0</missing_constant><invalid_constant>255</invalid_constant><valid_minimum>1</valid_minimum></Special_Constants>");
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    let im = &list[0];
    assert_eq!(im.scaling(), (-2.0, 3.5));
    assert_eq!(im.special_constants(), [0.0, 255.0]);
    assert_eq!(im.valid_range(), (Some(1.0), None));
    assert!(!im.is_valid_sample(255.0));
    assert!(im.is_valid_sample(1.0));
    let stored = im.read("sky.img", &[0, 1, 255, 3, 4, 5]).unwrap();
    assert_eq!(stored.samples().collect::<Vec<_>>(), [0., 1., 255., 3., 4., 5.]);
    refuse(&xml.replace("0.0", "0.2"));
    refuse(&xml.replace(">255<", ">256<"));
    refuse(&xml.replace(">255<", ">-1<"));
    refuse(&xml.replace(">3.5<", ">NaN<"));
    refuse(&xml.replace("invalid_constant", "missing_constant"));
    refuse(&xml.replace("</Special_Constants>", "<valid_maximum>0</valid_maximum></Special_Constants>"));
    let float = xml.replace("UnsignedByte", "IEEE754MSBSingle").replace("0.0", "-3.4e38");
    assert_eq!(images(float.as_bytes(), Limits::default()).unwrap()[0].special_constants()[0], f64::from(-3.4e38_f32));
}

#[test]
fn separates_saturation_codes_from_inclusive_range_bounds() {
    let xml = label().replace(
        "</Array_2D_Image>",
        "<Special_Constants><valid_maximum>200</valid_maximum>\
        <high_instrument_saturation>201</high_instrument_saturation><high_representation_saturation>202</high_representation_saturation>\
        <valid_minimum>10</valid_minimum><low_instrument_saturation>8</low_instrument_saturation>\
        <low_representation_saturation>7</low_representation_saturation></Special_Constants></Array_2D_Image>",
    );
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    let im = &list[0];
    for value in [201.0, 202.0, 8.0, 7.0] {
        assert!(im.special_constants().contains(&value));
    }
    for v in [9.0, 203.0, f64::NAN, f64::INFINITY] {
        assert!(!im.is_valid_sample(v));
    }
    for v in [10.0, 105.0, 200.0] {
        assert!(im.is_valid_sample(v));
    }
}

#[test]
fn respects_sequence_numbers_for_all_image_storage_orders() {
    let cube = label().replace("Array_2D_Image", "Array_3D_Image").replace(">2</axes>", ">3</axes>").replace(
        "</Element_Array>",
        "</Element_Array><Axis_Array><axis_name>Band</axis_name><elements>4</elements><sequence_number>3</sequence_number></Axis_Array>",
    );
    // The array dimensions are 2 lines by 3 samples by 4 bands. Visit (line 1, sample 0, band 2).
    for (positions, index) in [([1, 2, 3], 14), ([1, 3, 2], 18), ([2, 1, 3], 6), ([2, 3, 1], 15), ([3, 1, 2], 5), ([3, 2, 1], 13)] {
        let mut xml = cube.clone();
        for i in 1..=3 {
            xml = xml.replace(&format!(">{i}</sequence_number>"), &format!(">seq{i}</sequence_number>"));
        }
        for (i, pos) in positions.iter().enumerate() {
            xml = xml.replace(&format!("seq{}", i + 1), &pos.to_string());
        }
        let list = images(xml.as_bytes(), Limits::default()).unwrap();
        let im = &list[0];
        assert_eq!(im.sample_index(0, 1, 2), Some(index));
        assert_eq!(im.sample_index(3, 0, 0), None);
        assert_eq!(im.sample_index(0, 2, 0), None);
        assert_eq!(im.sample_index(0, 0, 4), None);
        let data: Vec<_> = (0..24).collect();
        let raster = im.read("sky.img", &data).unwrap();
        assert_eq!(raster.bytes(), data);
        assert_eq!(raster.samples().nth(index), Some(index as f64));
    }
    refuse(&cube.replace(">3</sequence_number>", ">0</sequence_number>"));
    refuse(&cube.replace(">3</sequence_number>", ">4</sequence_number>"));
}

#[test]
fn check_array_checksum_even_with_a_pinned_file() {
    use sha2::{Digest, Sha256};
    let tag = "<md5_checksum>e10adc3949ba59abbe56e057f20f883e</md5_checksum>";
    let xml = product(&area("test.img", &array("sky", 1, "UnsignedByte").replace("<offset", &format!("{tag}<offset"))));
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    let raw = b"X123456Y";
    assert_eq!(list[0].read("test.img", raw).unwrap().bytes(), b"123456");
    let damaged = b"X123457Y";
    assert!(list[0].read_verified("test.img", damaged, Some(&Sha256::digest(damaged).into())).is_err());
    refuse(&xml.replace(tag, &tag.repeat(2)));
    refuse(&xml.replace("e10adc", "xyz"));
}

#[test]
fn fits_dimensions_must_agree_even_for_equal_sized_images() {
    let header = r#"<Header><offset unit="byte">0</offset><object_length unit="byte">2880</object_length><parsing_standard_id>FITS 4.0</parsing_standard_id></Header>"#;
    let img = array("sky", 2880, "UnsignedByte").replace("<scaling_factor>2</scaling_factor>", "");
    let xml = product(&area("sky.fits", &format!("{header}{img}")));
    let list = images(xml.as_bytes(), Limits::default()).unwrap();
    let file = |x, y, more: &str| {
        let mut b = Vec::new();
        for s in [
            "SIMPLE  =                    T",
            "BITPIX  =                    8",
            "NAXIS   =                    2",
            &format!("NAXIS1  = {x:>20}"),
            &format!("NAXIS2  = {y:>20}"),
            more,
            "END",
        ] {
            b.extend_from_slice(format!("{s:<80}").as_bytes());
        }
        b.resize(2880, b' ');
        b.extend_from_slice(b"123456");
        b.resize(5760, 0);
        b
    };
    assert_eq!(list[0].read("sky.fits", &file(3, 2, "")).unwrap().bytes(), b"123456");
    assert!(list[0].read("sky.fits", &file(2, 3, "")).is_err());
    refuse(&xml.replace("FITS 4.0", "other"));
    let scaled = xml.replace("</Element_Array>", "<scaling_factor>2</scaling_factor></Element_Array>");
    let scaled = images(scaled.as_bytes(), Limits::default()).unwrap();
    assert!(scaled[0].read("sky.fits", &file(3, 2, "")).is_err());
    assert!(scaled[0].read("sky.fits", &file(3, 2, "BSCALE  =                    2")).is_ok());
    for extra in [
        "NAXIS3  =                    1",
        "NAXIS2  =                    2",
        "BITPIX  =                   16",
        "BZERO   =                  100",
        "BSCALE  =                    0",
        "ZIMAGE  =                    T",
        "BLANK   =                   42",
        "GCOUNT  =                    2",
    ] {
        assert!(list[0].read("sky.fits", &file(3, 2, extra)).is_err(), "{extra}");
    }
    assert!(list[0].read("sky.fits", &file(3, 2, "")[..2886]).is_err());
    refuse(&xml.replace(">2880</offset>", ">2881</offset>"));
}

#[test]
fn spatial_arrays_keep_their_class_and_never_infer_axes_from_shape() {
    for name in ["Array_2D_Map", "Array_2D"] {
        let xml = label().replace("Array_2D_Image", name);
        let list = images(xml.as_bytes(), Limits::default()).unwrap();
        assert_eq!(list[0].array_class(), name);
        assert_eq!(list[0].read("sky.img", b"abcdef").unwrap().bytes(), b"abcdef");
        refuse(&xml.replace("Sample", "Wavelength"));
    }
}

#[test]
fn non_spatial_display_settings_do_not_hide_other_images() {
    let reference = |id: &str| {
        format!(
            "<Local_Internal_Reference><local_identifier_reference>{id}</local_identifier_reference><local_reference_type>display_settings_to_array</local_reference_type></Local_Internal_Reference>"
        )
    };
    let settings = |refs: &str, axis: &str| {
        format!(
            r#"<d:Display_Settings xmlns:d="http://pds.nasa.gov/pds4/disp/v1">{refs}
        <d:Display_Direction><d:horizontal_display_axis>{axis}</d:horizontal_display_axis>
        <d:horizontal_display_direction>Right to Left</d:horizontal_display_direction>
        <d:vertical_display_axis>Line</d:vertical_display_axis><d:vertical_display_direction>Top to Bottom</d:vertical_display_direction>
        </d:Display_Direction></d:Display_Settings>"#
        )
    };
    let sky_array = array("sky", 0, "UnsignedByte");
    let spectrum = array("spec", 6, "UnsignedByte").replace("Array_2D_Image", "Array_2D_Spectrum").replace("Sample", "Wavelength");
    let with_settings =
        |display: &str, data: &str| product(&format!("<Observation_Area><Discipline_Area>{display}</Discipline_Area></Observation_Area>{data}"));
    let separate = area("sky.img", &sky_array) + &area("spec.img", &spectrum);
    let xml = |display: &str| with_settings(display, &separate);
    let spec = settings(&reference("spec"), "Wavelength");
    let sky = settings(&reference("sky"), "Sample");
    let mixed = xml(&format!("{spec}{sky}"));
    let parsed = images(mixed.as_bytes(), Limits::default()).unwrap();
    assert_eq!(parsed.len(), 1);
    assert!(parsed[0].display_direction().unwrap().flip_horizontal);
    let together = with_settings(&spec, &area("sky.img", &(sky_array + &spectrum)));
    assert_eq!(images(together.as_bytes(), Limits::default()).unwrap().len(), 1);
    refuse(&mixed.replace("Array_2D_Spectrum", "Table_Binary"));
    let both = reference("spec") + &reference("sky");
    assert!(images(xml(&settings(&both, "Sample")).as_bytes(), Limits::default()).unwrap()[0].display_direction().is_some());
    refuse(&xml(&settings(&both, "Wavelength")));
    refuse(&xml(&settings(&reference("missing"), "Sample")));
    refuse(&mixed.replace(">spec<", ">sky<"));
}

#[test]
fn fits_extension_must_follow_complete_data_units() {
    fn block(cards: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for s in cards.iter().copied().chain(["END"]) {
            bytes.extend_from_slice(format!("{s:<80}").as_bytes());
        }
        bytes.resize(2880, b' ');
        bytes
    }
    let image = block(&["XTENSION= 'IMAGE   '", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 3", "NAXIS2  = 2", "PCOUNT  = 0", "GCOUNT  = 1"]);
    let empty = block(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T"]);
    let pixels = block(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 1", "NAXIS1  = 5760", "EXTEND  = T"]);
    let read = |mut bytes: Vec<u8>| {
        let offset = bytes.len();
        let header = format!(
            r#"<Header><offset unit="byte">{offset}</offset><object_length unit="byte">2880</object_length><parsing_standard_id>FITS 4.0</parsing_standard_id></Header>"#
        );
        let img = array("sky", offset + 2880, "UnsignedByte").replace("<scaling_factor>2</scaling_factor>", "");
        let xml = product(&area("sky.fits", &format!("{header}{img}")));
        let list = images(xml.as_bytes(), Limits::default()).unwrap();
        bytes.extend_from_slice(&image);
        bytes.extend_from_slice(b"123456");
        bytes.resize(offset + 5760, 0);
        use sha2::{Digest, Sha256};
        let verified = list[0].read_verified("sky.fits", &bytes, Some(&Sha256::digest(&bytes).into()));
        let plain = list[0].read("sky.fits", &bytes);
        assert_eq!(verified.is_ok(), plain.is_ok());
        plain.map(|r| r.bytes().to_vec())
    };
    // Same alignment and identical extension cards, but here both blocks are primary pixels.
    assert!(read(pixels.clone()).is_err());
    assert_eq!(read(empty.clone()).unwrap(), b"123456");
    let short = block(&["SIMPLE  = T", "BITPIX  = 16", "NAXIS   = 1", "NAXIS1  = 1", "EXTEND  = T"]);
    assert_eq!(read([short, vec![0; 2880]].concat()).unwrap(), b"123456");
    assert_eq!(read([pixels, vec![0; 5760]].concat()).unwrap(), b"123456");
    let table = block(&["XTENSION= 'BINTABLE'", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 8", "NAXIS2  = 360", "PCOUNT  = 1", "GCOUNT  = 1"]);
    let mut file = [empty, table, vec![0; 2880]].concat();
    assert!(read(file.clone()).is_err());
    file.extend([0; 2880]);
    assert_eq!(read(file).unwrap(), b"123456");
    for bad in [
        &["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 1", "NAXIS1  = 0", "NAXIS1  = 10"][..],
        &["SIMPLE  = T", "BITPIX  = 16", "NAXIS   = 2", "NAXIS1  = 0", "NAXIS2  = 5", "GROUPS  = T", "PCOUNT  = 0", "GCOUNT  = 1"],
        &["SIMPLE  = T", "BITPIX  = 64", "NAXIS   = 2", "NAXIS1  = 9223372036854775807", "NAXIS2  = 2"],
        &["XTENSION= 'IMAGE'", "BITPIX  = 8", "NAXIS   = 0"],
    ] {
        assert!(read(block(bad)).is_err());
    }
}
