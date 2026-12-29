@compute @workgroup_size(1)
fn traverse() {
    if state.started == 0u {
        push(Visit(vec2f(0.5), 1.0, 0u, 0u, constants[0].x, ROOT, 0u));
        state.started = 1u;
    } else {
        pending_count = state.remaining;
    }
    for (var i = 1u; i < RECORDS; i += 1u) {
        if pending_count == 0u || invalid { break; }
        pending_count -= 1u;
        visit = state.pending[pending_count];
        resume_scopes();
        let siblings = pending_count;
        let repeating = visit.repeats != 0u;
        let node = visit.node;
        if repeating {
            var next = visit;
            next.repeats -= 1u;
            next.number += 1u;
            next.seed = iteration_seed(next.seed);
            push(next);
            visit.repeats = 0u;
        }
        count = i;
        // Routing visits carry no shape. They delimit compositing runs even when a subtree emits no stamps.
        state.records[i - 1u].words[9] = visit.depth;
        state.records[i - 1u].words[10] = 0u;
        state.records[i - 1u].words[14] = 0u;
        state.records[i - 1u].words[15] = 0u;
        step(repeating);
        state.records[i - 1u].words[14] |= (siblings << 2u) | (u32(repeating) << 1u);
        state.records[i - 1u].words[15] |= node << 1u;
    }
    atomicStore(&state.header[2], u32(runtime_selector));
    state.remaining = pending_count;
    atomicStore(&state.header[0], count);
    atomicStore(&state.header[1], select(select(1u, 2u, pending_count != 0u), 0u, invalid));
}
