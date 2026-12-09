use super::*;

#[test]
fn coalesced_frames_pair_each_rotation_mask_with_its_own_sample() {
    let contact = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    let base = Frame { pointer_flags: contact, pen_mask: PEN_MASK_PRESSURE, pressure: 512, ..Default::default() };
    let zero = Frame { pen_mask: base.pen_mask | PEN_MASK_ROTATION, rotation: 0, ..base };
    let flags = ((contact as usize) << 16) | 7;
    let frames = [base, zero]; // Windows supplies newest first.
    let (_, old) = step(PenState::default(), WM_POINTERUPDATE, flags, &frames, false);
    let (_, readings) = step_readings(PenState::default(), WM_POINTERUPDATE, flags, &frames, false);
    assert_eq!(
        readings.iter().map(|reading| reading.map(|reading| reading.rotation_available)).collect::<Vec<_>>(),
        [Some(Some(true)), Some(Some(false))]
    );
    assert_eq!(readings.into_iter().map(|reading| reading.map(|reading| reading.sample)).collect::<Vec<_>>(), old);
}

#[test]
fn another_pointer_and_leaving_clear_the_whole_reading() {
    let contact = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    let zero = Frame { pointer_flags: contact, pen_mask: PEN_MASK_PRESSURE | PEN_MASK_ROTATION, pressure: 512, ..Default::default() };
    let flags = ((contact as usize) << 16) | 7;
    let (state, _) = step_readings(PenState::default(), WM_POINTERUPDATE, flags, &[zero], false);
    assert_eq!(step_readings(state, WM_POINTERUPDATE, 8, &[], false).1, [None]);
    assert_eq!(step_readings(state, WM_POINTERLEAVE, 7, &[], false).1, [None]);
}
