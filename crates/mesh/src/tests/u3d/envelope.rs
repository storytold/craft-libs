use super::*;

fn metadata_block(mut data: Vec<u8>, metadata: &[u8]) -> Vec<u8> {
    data[8..12].copy_from_slice(&(metadata.len() as u32).to_le_bytes());
    data.extend(metadata);
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    data
}

#[test]
fn metadata_fields_are_bounded_without_executing_or_importing_them() {
    let mut metadata = Vec::new();
    u32s(&mut metadata, &[2, 0]);
    string(&mut metadata, "note");
    string(&mut metadata, "neutral");
    u32s(&mut metadata, &[1]);
    string(&mut metadata, "bytes");
    u32s(&mut metadata, &[3]);
    metadata.extend([7, 8, 9]);
    let declarations = [declaration("shape", 1, 3, 3)];
    let good = file(&declarations, &[metadata_block(base("shape"), &metadata)]);
    assert!(crate::u3d::read(&good, &Limits::default()).is_ok());
    let bad = file(&declarations, &[metadata_block(base("shape"), &1u32.to_le_bytes())]);
    assert!(crate::u3d::read(&bad, &Limits::default()).is_err(), "an in-bounds section still needs its declared fields");
}

#[test]
fn a_caller_cannot_remove_the_modifier_chain_stack_safety_limit() {
    let mut nested = declaration("shape", 1, 3, 3);
    for _ in 0..70 {
        nested = resources::chain("shape", 1, &[nested]);
    }
    let bytes = file(&[nested], &[base("shape")]);
    assert!(matches!(crate::u3d::read(&bytes, &Limits { max_depth: usize::MAX, ..Limits::default() }), Err(Error::TooLarge(_))));
}

#[test]
fn animation_and_extension_blocks_are_skipped_and_reported() {
    let mut animation = Vec::new();
    string(&mut animation, "part");
    u32s(&mut animation, &[0, 0]);
    let model = resources::chain("part", 0, &[node("part", "", Some("shape"), 0.0), block(0xffff_ff43, &animation)]);
    let b = file(&[declaration("shape", 1, 3, 3), model, block(0xffff_ff16, &[0; 8])], &[base("shape"), block(0x0000_0100, &[0; 8])]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    assert_eq!(scene.meshes[0].triangle_count(), 1);
    assert!(scene.warnings.iter().any(|w| w.contains("animation")), "{:?}", scene.warnings);
    assert!(scene.warnings.iter().any(|w| w.contains("extension")), "{:?}", scene.warnings);
}

#[test]
fn bytes_after_the_declared_file_size_are_reported_and_not_read() {
    let mut padded = triangle();
    padded.extend([0xff; 8]);
    let scene = crate::u3d::read(&padded, &Limits::default()).unwrap();
    assert_eq!(scene.meshes[0].triangle_count(), 1);
    assert!(scene.warnings.iter().any(|w| w.contains("after the declared file size")), "{:?}", scene.warnings);
    let whole = triangle();
    assert!(crate::u3d::read(&whole[..whole.len() - 4], &Limits::default()).is_err(), "a stream shorter than its file size is cut");
}

/// The free-form type (§11.4) with a file-local declaration type and one continuation type, 0x101 (§9.4.5).
fn free_form_type(kind: u32) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, "Free-Form Object");
    u32s(&mut b, &[1, 0x0954_67df]); // model resource modifier chain; Extension ID A
    b.extend(0xee24_u16.to_le_bytes());
    b.extend(0x4c59_u16.to_le_bytes());
    b.extend([0x9a, 0xa5, 0x76, 0x8e, 0x39, 0xe2, 0x68, 0xde]);
    u32s(&mut b, &[kind, 1, 0x0000_0101]);
    string(&mut b, "Ecma International");
    u32s(&mut b, &[1]);
    string(&mut b, "http://www.ecma-international.org/publications/standards/Ecma-363.htm");
    string(&mut b, "Free-form surfaces");
    block(0xffff_ff16, &b)
}

/// A free-form object declared as clause 11 declares it, at the head of a model resource chain,
/// with a model node that uses it or a separate triangle mesh that does not. The file uses the
/// extensible, no-compression profile, as §9.4.5 requires of files with New Object Types.
pub(super) fn extension_geometry(used: bool) -> Vec<u8> {
    extension_with_type(0x0000_0100, used)
}

fn extension_with_type(kind: u32, used: bool) -> Vec<u8> {
    let mut object = Vec::new();
    string(&mut object, "shape");
    // Chain index 0, attributes, no surfaces, faces, edges or shadings, and no bones (§11.5).
    u32s(&mut object, &[0, 0, 0, 0, 0, 0, 0]);
    let geometry = resources::chain("shape", 1, &[block(kind, &object)]);
    if used {
        file_profile(6, &[free_form_type(kind), geometry, node("part", "", Some("shape"), 0.0)], &[])
    } else {
        file_profile(6, &[free_form_type(kind), geometry, declaration("other", 1, 3, 3)], &[base("other")])
    }
}

#[test]
fn a_registered_extension_can_reuse_the_header_block_type() {
    let read = |used| crate::u3d::read(&extension_with_type(0x0044_3355, used), &Limits::default());
    let scene = read(false).unwrap();
    assert_eq!(scene.meshes[0].triangle_count(), 1);
    assert!(scene.warnings.iter().any(|w| w.contains("extension")));
    assert!(matches!(read(true), Err(Error::Unsupported(_))));
}

#[test]
fn a_model_whose_geometry_is_an_extension_block_is_unsupported() {
    // Unused, such a block is skipped; a model that uses it is refused, not drawn empty.
    assert!(matches!(crate::u3d::read(&extension_geometry(true), &Limits::default()), Err(Error::Unsupported(_))));
    let scene = crate::u3d::read(&extension_geometry(false), &Limits::default()).unwrap();
    assert!(scene.warnings.iter().any(|w| w.contains("extension")), "{:?}", scene.warnings);
}
