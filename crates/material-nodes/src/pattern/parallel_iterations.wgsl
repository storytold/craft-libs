// A root Iterate with one independent leaf can fill a block in draw order
// Only lane zero runs the root and advances the continuation between blocks
const LANES = 128u;
var<workgroup> first: Visit;
var<workgroup> prefix: u32;
var<workgroup> batch: u32;
var<workgroup> failures: atomic<u32>;
var<workgroup> selectors: atomic<u32>;

// Compose the affine seed recurrence by squaring modulo 2^24
fn advance_iterations(seed: u32, distance: u32) -> u32 {
    var value = seed;
    var a = ITERATION_FACTOR;
    var b = ITERATION_INCREMENT;
    var n = distance;
    while n != 0u {
        if (n & 1u) != 0u { value = value * a + b; }
        b = a * b + b;
        a *= a;
        n >>= 1u;
    }
    return value & 0xffffffu;
}

@compute @workgroup_size(LANES)
fn traverse(@builtin(local_invocation_index) lane: u32) {
    if lane == 0u {
        if state.started == 0u {
            prefix = 1u;
            visit = Visit(vec2f(0.5), 1.0, 0u, 0u, constants[0].x, ROOT, 0u);
            count = 1u;
            step(false);
            state.records[0].words[15] = ROOT << 1u;
            state.started = 1u;
        } else {
            pending_count = 1u;
        }
        if pending_count != 0u && !invalid {
            first = state.pending[0];
            batch = min(first.repeats + 1u, RECORDS - 1u - prefix);
        }
    }
    workgroupBarrier();

    for (var i = lane; i < batch; i += LANES) {
        visit = first;
        visit.number += i;
        visit.seed = advance_iterations(first.seed, i);
        visit.repeats = 0u;
        count = prefix + i + 1u;
        let repeating = i < first.repeats;
        // A suppressed stamp may reuse a slot from an earlier block
        state.records[count - 1u] = DrawRecord();
        step(repeating);
        state.records[count - 1u].words[14] |= u32(repeating) << 1u;
        state.records[count - 1u].words[15] |= first.node << 1u;
    }
    if invalid { atomicStore(&failures, 1u); }
    if runtime_selector { atomicStore(&selectors, 1u); }
    workgroupBarrier();

    if lane == 0u {
        let more = batch != 0u && batch <= first.repeats;
        if more {
            var next = first;
            next.number += batch;
            next.seed = advance_iterations(first.seed, batch);
            next.repeats -= batch;
            state.pending[0] = next;
        }
        atomicStore(&state.header[0], prefix + batch);
        atomicStore(&state.header[1], select(select(1u, 2u, more), 0u, atomicLoad(&failures) != 0u));
        atomicStore(&state.header[2], atomicLoad(&selectors));
    }
}
