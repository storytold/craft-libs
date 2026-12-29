fn scope_index(slot: u32) -> u32 {
    return state.locals[slot * LOCAL_STRIDE].x;
}

fn scope_enter(slot: u32, kind: u32, undefined_value: bool) {
    let head = slot * LOCAL_STRIDE;
    let previous = state.locals[head].x;
    let index = head + 1u + 2u * visit.depth;
    if index == previous { return; }
    if index + 1u >= head + LOCAL_STRIDE { invalid = true; return; }
    if state.locals[index].z == 0u {
        state.locals[index].z = kind;
        state.locals[index + 1u] = vec4u(select(0u, 0x7fc00000u, undefined_value));
    }
    state.locals[index].x = previous;
    state.locals[index].y = pending_count;
    state.locals[head].x = index;
}

fn scope_read(slot: u32, kind: u32, seed: bool) -> vec4u {
    let index = scope_index(slot);
    if index == 0u { return vec4u(0u); }
    let stored = state.locals[index].z;
    var words = state.locals[index + 1u];
    if seed && stored == 16u { words.x = bitcast<u32>(f32(bitcast<i32>(words.x))); }
    if stored != kind && !(stored == 16u && kind == 4u) { invalid = true; }
    return words;
}

fn scope_write(slot: u32, kind: u32, words: vec4u) {
    let index = scope_index(slot);
    state.locals[index].z = kind;
    state.locals[index + 1u] = words;
}

fn resume_scopes() {
    for (var slot = 0u; slot < LOCAL_COUNT; slot += 1u) {
        let head = slot * LOCAL_STRIDE;
        var index = state.locals[head].x;
        while index != 0u && pending_count < state.locals[index].y {
            index = state.locals[index].x;
        }
        state.locals[head].x = index;
        if SEPARATE_CHILD_VARIABLES && visit.depth == 1u {
            // A root declaration stays visible to children in each independent task
            for (var i = head + 1u; i < head + LOCAL_STRIDE; i += 2u) {
                if i != index { state.locals[i].z = 0u; }
            }
        }
    }
}
