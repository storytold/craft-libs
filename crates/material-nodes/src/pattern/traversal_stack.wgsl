// Only the prefix of this buffer is read back. Stack and local variables stay on device.
struct TraversalState {
    header: array<atomic<u32>, 16>,
    records: array<DrawRecord, RECORDS - 1u>,
    pending: array<Visit, STACK_SIZE>,
    remaining: u32,
    started: u32,
    // SCOPE_FIELDS
}

fn push(next: Visit) {
    if next.node == 0u { return; }
    if pending_count >= STACK_SIZE { invalid = true; return; }
    state.pending[pending_count] = next;
    pending_count += 1u;
}

fn quadrants(children: vec4u) {
    if all(children == vec4u(0u)) { return; }
    let centers = quadrant_centers(visit);
    let child_extent = visit.extent * 0.5;
    let depth = visit.depth + 1u;
    let factors = constants[1u + (depth & 15u)];
    var seeds: array<u32, 4>;
    var seed = visit.seed;
    for (var i = 0u; i < 4u; i += 1u) {
        seed = (seed * factors.x + factors.y) & 0xffffffu;
        seeds[i] = seed;
    }
    for (var i = 4u; i > 0u; i -= 1u) {
        let slot = i - 1u;
        push(Visit(centers[slot], child_extent, depth, visit.number, seeds[slot], children[slot], 0u));
    }
}
