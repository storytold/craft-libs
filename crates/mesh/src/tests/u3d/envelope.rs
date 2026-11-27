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
