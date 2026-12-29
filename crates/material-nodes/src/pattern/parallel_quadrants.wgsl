// A workgroup owns a four-level subtree. Lane zero replays the
// ancestor path for the inherited seed and branch offsets. Each ancestor
// writes only in the first workgroup below it
struct TraversalState {
    header: array<atomic<u32>, 16>,
    records: array<DrawRecord>,
}

fn quadrants(children: vec4u) {
    // Connected slots share one definition, but slot zero can be empty
    visit.node = children.x | children.y | children.z | children.w;
}

var<private> tree_depth: u32;
var<private> leaves: u32;
var<private> prefix_depth: u32;
var<private> root_children: vec4u;
var<workgroup> subtree: u32;
var<workgroup> parents: array<Visit, 21>;

// Each base-four digit selects a child. Its value counts the preceding
// siblings, whose whole subtrees precede the child in depth-first order
fn digit_sum(path: u32) -> u32 {
    return countOneBits(path) + countOneBits(path & 0xaaaaaaaau);
}

fn record_index(path: u32, depth: u32) -> u32 {
    let span = 1u << (2u * (tree_depth + 1u - depth));
    // Subtract the missing leaves under every preceding parent.
    let omitted = (path * (span / 16u)) * (4u - leaves);
    return depth + (path * span - digit_sum(path)) / 3u - omitted;
}

// Include each shared ancestor exactly once, in the block with its first child
fn block_start(first: u32) -> u32 {
    var offset = first * (21u + 16u * leaves);
    var ancestors = first;
    for (var i = 0u; i < prefix_depth; i++) {
        ancestors = (ancestors + 3u) / 4u;
        offset += ancestors;
    }
    return offset;
}

fn descend(parent: Visit, slot: u32) -> Visit {
    let depth = parent.depth + 1u;
    let factors = constants[1u + (depth & 15u)];
    var seed = parent.seed;
    for (var i = 0u; i <= slot; i++) {
        seed = (seed * factors.x + factors.y) & 0xffffffu;
    }
    let centers = quadrant_centers(parent);
    return Visit(centers[slot], parent.extent * 0.5, depth, 0u, seed, select(parent.node, root_children[slot], depth == 1u), 0u);
}

@compute @workgroup_size(64)
fn traverse(@builtin(local_invocation_index) lane: u32, @builtin(workgroup_id) group: vec3u) {
    let tree = constants[TREE_ROW];
    let root = tree.x;
    tree_depth = tree.y;
    let leaf_mask = tree.z;
    let quadrant_groups = tree.w;
    leaves = countOneBits(leaf_mask);
    prefix_depth = tree_depth - 3u;
    let subtrees = 1u << (2u * prefix_depth);
    root_children = constants[constants[TREE_ROW + root].y];

    if lane == 0u {
        if subtrees == quadrant_groups {
            subtree = group.x;
        } else {
            // The first three words reset between blocks. Keep the cursor in the fourth
            subtree = atomicAdd(&state.header[3], 1u);
        }
    }
    workgroupBarrier();

    let first = subtree - subtree % quadrant_groups;
    let start = block_start(first);
    if lane == 0u && subtree == first {
        let end = first + quadrant_groups;
        atomicStore(&state.header[0], block_start(end) - start);
        atomicOr(&state.header[1], select(1u, 2u, end < subtrees));
    }

    for (var depth = 0u; depth <= tree_depth; depth++) {
        let level = max(depth, prefix_depth) - prefix_depth;
        let width = 1u << (2u * level);
        let partial_leaf = leaves < 4u && depth == tree_depth;
        if lane < select(width, 16u * leaves, partial_leaf) {
            let shift = 2u * (max(depth, prefix_depth) - depth);
            let path = (subtree >> shift) * width + lane;
            var ordinal = record_index(path, depth);
            var pending = depth * 3u - digit_sum(path);
            if depth == 0u {
                visit = Visit(vec2f(0.5), 1.0, 0u, 0u, constants[0].x, root, 0u);
            } else if depth <= prefix_depth {
                visit = descend(visit, path & 3u);
            } else if partial_leaf {
                let parent = subtree * 16u + lane / leaves;
                let child = lane % leaves;
                // Skip disconnected slots for record order, but preserve their seed steps.
                var slots = leaf_mask;
                for (var i = 0u; i < child; i++) { slots &= slots - 1u; }
                visit = descend(parents[5u + lane / leaves], firstTrailingBit(slots));
                ordinal = record_index(parent, depth - 1u) + 1u + child;
                pending = (depth - 1u) * 3u - digit_sum(parent) + leaves - 1u - child;
            } else {
                let prior = (width / 4u - 1u) / 3u;
                visit = descend(parents[prior + lane / 4u], path & 3u);
            }

            let node = visit.node;
            let write = ((subtree >> shift) << shift) == subtree;
            count = 0u;
            if write {
                count = ordinal - start + 1u;
                state.records[count - 1u] = DrawRecord();
                state.records[count - 1u].words[9] = depth;
            }
            step(false);
            if write {
                state.records[count - 1u].words[14] |= pending << 2u;
                state.records[count - 1u].words[15] |= node << 1u;
            }
            if depth >= prefix_depth && depth < tree_depth {
                parents[(width - 1u) / 3u + lane] = visit;
            }
        }
        workgroupBarrier();
    }
    if invalid { atomicOr(&state.header[1], 4u); }
    if runtime_selector { atomicOr(&state.header[2], 1u); }
}
