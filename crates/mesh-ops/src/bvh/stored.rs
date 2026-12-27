//! A tree written to a stream and read back for a mesh. Reading takes the corners from the mesh and
//! checks that the whole tree fits them, so a damaged stream never gives wrong hits.

use std::io::{self, Read, Write};

use glam::{Vec3, Vec3A};

use super::{Bvh, LEAF, MAX_BVH_TRIANGLES, Node};

/// Bytes of the header: the node count, then the triangle count (two `u64`).
const HEADER_BYTES: u64 = 16;

/// Bytes of one stored node: its bounds (six `f32`), then `first` and `count` (two `u32`).
const NODE_BYTES: u64 = 32;

/// Bytes of one stored `f32` or `u32`.
const WORD_BYTES: usize = 4;

/// Bytes of one stored triangle index (`u32`).
const TRIANGLE_BYTES: u64 = 4;

impl Bvh {
    /// How many bytes [`Bvh::write_to`] writes for this tree.
    pub fn stored_len(&self) -> u64 {
        HEADER_BYTES + self.nodes.len() as u64 * NODE_BYTES + self.order.len() as u64 * TRIANGLE_BYTES
    }

    /// Writes the tree for [`Bvh::read_for`]: the node count and the triangle count as `u64`, each
    /// node as in [`Bvh::nodes`], then the original index of each triangle in tree order. All values
    /// are little-endian. The corners are not written.
    ///
    /// A tree with no triangles or only part of a mesh can be written, but [`Bvh::read_for`]
    /// refuses it. Reading requires every triangle that [`Bvh::new`] keeps for the mesh, and takes
    /// each index as a triangle of that mesh. A tree from [`Bvh::try_from_triangles`] reads back only
    /// when its indices are those of the mesh's triangles.
    ///
    /// An error of `out` is returned and can leave part of the tree in the stream.
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&(self.nodes.len() as u64).to_le_bytes())?;
        out.write_all(&(self.order.len() as u64).to_le_bytes())?;
        for node in &self.nodes {
            out.write_all(&node_bytes(node))?;
        }
        for triangle in &self.order {
            out.write_all(&triangle.to_le_bytes())?;
        }
        Ok(())
    }

    /// Reads the tree [`Bvh::write_to`] wrote for the mesh with these `positions` and triangle
    /// `indices`. `len` is the number of bytes the tree takes in `input`, and must be exact.
    ///
    /// The corners come from `positions`, and the stream does not name its mesh. A tree written for
    /// another mesh is an error unless its boxes also hold this mesh's triangles. The queries then
    /// give this mesh's hits, but they can open more boxes than in a tree built for it, and find
    /// another one of several equal hits.
    ///
    /// The tree has to hold every triangle that [`Bvh::new`] keeps for the mesh exactly once, inside
    /// the bounds of its nodes, with at most as many triangles in a leaf as [`Bvh::new`] puts there,
    /// and each node has to be reached once from the root. Anything else is an
    /// [`io::ErrorKind::InvalidData`] error, so a tree over some of a mesh's triangles, or over
    /// none, cannot be read back. The sizes are checked before memory is reserved for them, and a
    /// failed reservation is an [`io::ErrorKind::OutOfMemory`] error. An error of `input` is returned
    /// as it is, and a stream that ends early is an [`io::ErrorKind::UnexpectedEof`] error.
    pub fn read_for(positions: &[Vec3], indices: &[u32], input: &mut impl Read, len: u64) -> io::Result<Bvh> {
        // A shorter tree would take its counts from whatever follows it in the stream.
        if len < HEADER_BYTES {
            return Err(invalid("the stored tree is shorter than its counts"));
        }

        let node_count = read_u64(input)?;
        let triangle_count = read_u64(input)?;
        let expected = node_count
            .checked_mul(NODE_BYTES)
            .and_then(|nodes| nodes.checked_add(triangle_count.checked_mul(TRIANGLE_BYTES)?))
            .and_then(|body| body.checked_add(HEADER_BYTES));

        // Each inner node has two children, so a nonempty tree has an odd number of nodes and half
        // as many leaves rounded up. Each leaf holds between one and LEAF triangles.
        if node_count == 0
            || node_count.is_multiple_of(2)
            || node_count >= triangle_count.saturating_mul(2)
            || triangle_count > node_count.div_ceil(2).saturating_mul(LEAF as u64)
            || expected != Some(len)
        {
            return Err(invalid("the stored tree's size does not match its counts"));
        }

        let (corners, _) = indices.as_chunks::<3>();
        let corners = corners.get(..MAX_BVH_TRIANGLES).unwrap_or(corners);
        let kept = corners.iter().filter(|triangle| finite_corners(positions, triangle).is_some()).count();
        if triangle_count != kept as u64 {
            return Err(invalid("the stored tree is for another mesh"));
        }

        let mut nodes = reserved(node_count as usize)?;
        for _ in 0..node_count {
            nodes.push(node_from(read_array(input)?));
        }

        let mut seen = reserved(corners.len())?;
        seen.resize(corners.len(), false);
        let (mut order, mut tris) = (reserved(kept)?, reserved(kept)?);
        for _ in 0..kept {
            let triangle = u32::from_le_bytes(read_array(input)?);
            let index = triangle as usize;
            let stored = corners.get(index).and_then(|triangle| finite_corners(positions, triangle));
            match (stored, seen.get_mut(index)) {
                (Some(triangle_corners), Some(slot)) if !*slot => {
                    *slot = true;
                    order.push(triangle);
                    tris.push(triangle_corners);
                }
                _ => return Err(invalid("the stored triangle order repeats a triangle or names one the mesh lacks")),
            }
        }
        drop(seen);

        check_tree(&nodes, &tris)?;
        Ok(Bvh { nodes, tris, order })
    }
}

/// The corners of a triangle the tree keeps: every index in range and every coordinate finite.
fn finite_corners(positions: &[Vec3], &[a, b, c]: &[u32; 3]) -> Option<[Vec3; 3]> {
    let corner = |index: u32| positions.get(index as usize).copied().filter(|position| position.is_finite());
    Some([corner(a)?, corner(b)?, corner(c)?])
}

/// Checks that each node is reached once from the root, that the leaves cover each triangle once
/// and hold no more triangles than a built leaf, and that a node's bounds hold its children or its triangles.
fn check_tree(nodes: &[Node], tris: &[[Vec3; 3]]) -> io::Result<()> {
    let past_tree = || invalid("a stored node points past the tree");
    let past_triangles = || invalid("a stored leaf points past the triangles");
    // An infinite bound holds everything and would make a search open boxes far from its ray.
    let contains =
        |node: &Node, lo: Vec3A, hi: Vec3A| node.lo.is_finite() && node.hi.is_finite() && node.lo.cmple(lo).all() && hi.cmple(node.hi).all();
    let mut reached = reserved(nodes.len())?;
    reached.resize(nodes.len(), false);
    let mut covered = reserved(tris.len())?;
    covered.resize(tris.len(), false);
    let mut stack = reserved(1)?;
    stack.push(0usize);

    while let Some(index) = stack.pop() {
        let node = nodes.get(index).ok_or_else(past_tree)?;
        let slot = reached.get_mut(index).ok_or_else(past_tree)?;
        if std::mem::replace(slot, true) {
            return Err(invalid("a stored node is reached twice"));
        }

        if node.count == 0 {
            let left = node.first as usize;
            let right = left.checked_add(1).ok_or_else(past_tree)?;
            stack.try_reserve(2).map_err(|_| io::ErrorKind::OutOfMemory)?;
            for child in [left, right] {
                let child_node = nodes.get(child).ok_or_else(past_tree)?;
                if !contains(node, child_node.lo, child_node.hi) {
                    return Err(invalid("a stored node's bounds miss its children"));
                }
                stack.push(child);
            }
            continue;
        }

        // A larger leaf would make a search test all its triangles at once.
        if node.count as usize > LEAF {
            return Err(invalid("a stored leaf holds more triangles than a built one"));
        }
        let start = node.first as usize;
        let range = start..start.checked_add(node.count as usize).ok_or_else(past_triangles)?;
        let leaf = tris.get(range.clone()).ok_or_else(past_triangles)?;
        if !leaf.iter().flatten().all(|&corner| contains(node, corner.into(), corner.into())) {
            return Err(invalid("a stored leaf's bounds miss its triangles"));
        }
        for slot in covered.get_mut(range).ok_or_else(past_triangles)? {
            if std::mem::replace(slot, true) {
                return Err(invalid("the stored leaves overlap"));
            }
        }
    }

    // `Bvh::nodes` gives out every node, also one that no search would open.
    if reached.contains(&false) {
        return Err(invalid("the stored tree has nodes that nothing points to"));
    }
    if covered.contains(&false) {
        return Err(invalid("the stored leaves leave triangles out"));
    }
    Ok(())
}

fn node_bytes(node: &Node) -> [u8; NODE_BYTES as usize] {
    let floats = node.lo.to_array().into_iter().chain(node.hi.to_array()).map(f32::to_le_bytes);
    let words = floats.chain([node.first.to_le_bytes(), node.count.to_le_bytes()]);
    let mut bytes = [0; NODE_BYTES as usize];
    for (slot, word) in bytes.as_chunks_mut::<WORD_BYTES>().0.iter_mut().zip(words) {
        *slot = word;
    }
    bytes
}

/// The node that [`node_bytes`] stored.
fn node_from(bytes: [u8; NODE_BYTES as usize]) -> Node {
    let word = |index: usize| std::array::from_fn(|offset| bytes[index * WORD_BYTES + offset]);
    let float = |index: usize| f32::from_le_bytes(word(index));
    Node {
        lo: Vec3A::new(float(0), float(1), float(2)),
        hi: Vec3A::new(float(3), float(4), float(5)),
        first: u32::from_le_bytes(word(6)),
        count: u32::from_le_bytes(word(7)),
    }
}

/// An empty vector with room for `count` items.
fn reserved<T>(count: usize) -> io::Result<Vec<T>> {
    let mut items = Vec::new();
    items.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
    Ok(items)
}

fn read_array<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_u64(input: &mut impl Read) -> io::Result<u64> {
    read_array(input).map(u64::from_le_bytes)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mesh, primitives};

    const NODE: usize = NODE_BYTES as usize;
    /// Where a stored node keeps its `first` and its `count`.
    const FIRST: usize = 24;
    const COUNT: usize = 28;

    fn stored(bvh: &Bvh) -> Vec<u8> {
        let mut bytes = Vec::new();
        bvh.write_to(&mut bytes).unwrap();
        assert_eq!(bytes.len() as u64, bvh.stored_len());
        bytes
    }

    fn read(bytes: &[u8], mesh: &Mesh) -> io::Result<Bvh> {
        let mut reader = bytes;
        Bvh::read_for(&mesh.positions, &mesh.indices, &mut reader, bytes.len() as u64)
    }

    fn refusal(bytes: &[u8], mesh: &Mesh) -> String {
        let error = read(bytes, mesh).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
        error.to_string()
    }

    fn node_offset(node: usize) -> usize {
        HEADER_BYTES as usize + node * NODE
    }

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + WORD_BYTES].try_into().unwrap())
    }

    fn set_word(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + WORD_BYTES].copy_from_slice(&value.to_le_bytes());
    }

    fn assert_same_tree(read: &Bvh, built: &Bvh) {
        assert!(read.nodes().eq(built.nodes()));
        assert_eq!(read.triangles(), built.triangles());
    }

    fn two_leaf_tree() -> (Bvh, Mesh) {
        let triangle = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let mesh = Mesh { positions: triangle.to_vec(), indices: vec![0, 1, 2, 0, 1, 2], ..Mesh::default() };
        let leaf = Node { lo: Vec3A::ZERO, hi: Vec3A::new(1.0, 1.0, 0.0), first: 0, count: 1 };
        let nodes = vec![Node { first: 1, count: 0, ..leaf }, leaf, Node { first: 1, ..leaf }];
        (Bvh { nodes, tris: vec![triangle; 2], order: vec![0, 1] }, mesh)
    }

    #[test]
    fn a_stored_tree_reads_back_as_it_was_built() {
        let mesh = primitives::material_ball().unwrap();
        let built = Bvh::new(&mesh);
        let mut bytes = stored(&built);
        let tail = b"after the tree";
        bytes.extend_from_slice(tail);
        let mut input = bytes.as_slice();
        let read = Bvh::read_for(&mesh.positions, &mesh.indices, &mut input, built.stored_len()).unwrap();
        assert_same_tree(&read, &built);
        assert_eq!(input, tail);
    }

    #[test]
    fn the_stored_layout_does_not_change() {
        // Apps keep stored trees on disk, so an old one has to stay readable.
        let mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], indices: vec![0, 1, 2], ..Mesh::default() };
        let mut bytes = Vec::new();
        bytes.extend([1_u64, 1].map(u64::to_le_bytes).as_flattened());
        bytes.extend([0.0_f32, 0.0, 0.0, 1.0, 1.0, 0.0].map(f32::to_le_bytes).as_flattened());
        bytes.extend([0_u32, 1, 0].map(u32::to_le_bytes).as_flattened());
        assert_eq!(stored(&Bvh::new(&mesh)), bytes);
        assert_same_tree(&read(&bytes, &mesh).unwrap(), &Bvh::new(&mesh));
    }

    #[test]
    fn writing_returns_the_error_from_a_stream_that_fails_partway() {
        struct LimitedWriter(usize);

        impl Write for LimitedWriter {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.0 == 0 {
                    return Err(io::Error::new(io::ErrorKind::BrokenPipe, "test stream closed"));
                }
                let written = self.0.min(bytes.len());
                self.0 -= written;
                Ok(written)
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let (bvh, _) = two_leaf_tree();
        for limit in [1, node_offset(0) - 1, node_offset(0) + 1, node_offset(bvh.nodes.len()) + 1] {
            let mut writer = LimitedWriter(limit);
            let error = bvh.write_to(&mut writer).unwrap_err();
            assert_eq!(writer.0, 0);
            assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
            assert_eq!(error.to_string(), "test stream closed");
        }
    }

    #[test]
    fn a_stored_tree_leaves_out_the_triangles_the_build_leaves_out() {
        let mut mesh = primitives::plane(2.0, 4);
        mesh.positions[0] = Vec3::new(f32::NAN, 0.0, 0.0);
        let last = mesh.indices.len() - 1;
        mesh.indices[last] = mesh.positions.len() as u32;
        mesh.indices.push(0);
        let built = Bvh::new(&mesh);
        assert!(built.triangles().1.len() < mesh.triangle_count());
        let mut bytes = stored(&built);
        assert_same_tree(&read(&bytes, &mesh).unwrap(), &built);

        // A stored order that names a triangle the build left out.
        let end = bytes.len();
        set_word(&mut bytes, end - WORD_BYTES, mesh.triangle_count() as u32 - 1);
        assert!(refusal(&bytes, &mesh).contains("triangle order"));
    }

    #[test]
    fn a_stream_of_another_length_is_refused() {
        let mesh = primitives::plane(2.0, 4);
        let bytes = stored(&Bvh::new(&mesh));
        assert!(refusal(&bytes[..bytes.len() - 4], &mesh).contains("size"));
        // A length without room for the counts leaves what follows in the stream unread.
        let mut input = &bytes[..];
        assert!(Bvh::read_for(&mesh.positions, &mesh.indices, &mut input, HEADER_BYTES - 1).is_err());
        assert_eq!(input.len(), bytes.len());
    }

    #[test]
    fn an_early_end_with_the_right_length_is_unexpected_eof() {
        let (bvh, mesh) = two_leaf_tree();
        let bytes = stored(&bvh);
        for end in [4, node_offset(0) - 1, node_offset(1) - 1, bytes.len() - WORD_BYTES] {
            let error = Bvh::read_for(&mesh.positions, &mesh.indices, &mut &bytes[..end], bvh.stored_len()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof, "stream ends at byte {end}");
        }
    }

    #[test]
    fn a_read_error_is_returned_as_is() {
        struct FailingReader;

        impl Read for FailingReader {
            fn read(&mut self, _bytes: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::ConnectionReset, "test stream reset"))
            }
        }

        let (bvh, mesh) = two_leaf_tree();
        let bytes = stored(&bvh);
        let mut input = (&bytes[..node_offset(0)]).chain(FailingReader);
        let error = Bvh::read_for(&mesh.positions, &mesh.indices, &mut input, bvh.stored_len()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(error.to_string(), "test stream reset");
    }

    #[test]
    fn a_reservation_that_cannot_fit_returns_out_of_memory() {
        assert_eq!(reserved::<Node>(usize::MAX).unwrap_err().kind(), io::ErrorKind::OutOfMemory);
    }

    #[test]
    fn a_node_count_past_the_triangles_is_refused_before_anything_is_reserved() {
        let mesh = primitives::plane(2.0, 4);
        let bytes = stored(&Bvh::new(&mesh));
        for count in [0, 2 * mesh.triangle_count() as u64 + 1, (1 << 40) + 1, u64::MAX] {
            let mut damaged = bytes.clone();
            damaged[..8].copy_from_slice(&count.to_le_bytes());
            let len = count.wrapping_mul(NODE_BYTES).wrapping_add(HEADER_BYTES + mesh.triangle_count() as u64 * TRIANGLE_BYTES);
            let error = Bvh::read_for(&mesh.positions, &mesh.indices, &mut &damaged[..], len).unwrap_err();
            assert!(error.to_string().contains("size"), "{count}: {error}");
        }
    }

    #[test]
    fn counts_that_cannot_form_a_tree_are_refused_at_the_header() {
        for (nodes, triangles) in [(2_u64, 2_u64), (1, LEAF as u64 + 1)] {
            let counts = [nodes, triangles].map(u64::to_le_bytes);
            let len = HEADER_BYTES + nodes * NODE_BYTES + triangles * TRIANGLE_BYTES;
            let error = Bvh::read_for(&[], &[], &mut counts.as_flattened(), len).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(error.to_string(), "the stored tree's size does not match its counts");
        }
    }

    #[test]
    fn counts_whose_size_wraps_to_the_length_are_refused() {
        let mesh = primitives::plane(2.0, 4);
        // The node bytes wrap to one node and the triangle bytes wrap to zero.
        let bytes = [[(1_u64 << 61) + 1, 1 << 62].map(u64::to_le_bytes).as_flattened(), &[0; NODE]].concat();
        assert!(refusal(&bytes, &mesh).contains("size"));
    }

    #[test]
    fn counts_whose_byte_sizes_overflow_when_added_are_refused() {
        let nodes = u64::MAX / NODE_BYTES;
        let triangles = nodes;
        let counts = [nodes, triangles].map(u64::to_le_bytes);
        let len = (nodes * NODE_BYTES).wrapping_add(triangles * TRIANGLE_BYTES).wrapping_add(HEADER_BYTES);
        let error = Bvh::read_for(&[], &[], &mut counts.as_flattened(), len).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "the stored tree's size does not match its counts");
    }

    #[test]
    fn a_leaf_larger_than_a_built_one_is_refused() {
        let mesh = primitives::plane(2.0, 1);
        let built = Bvh::new(&mesh);
        let triangle = built.tris[0];
        for count in [LEAF, LEAF + 1] {
            let total = count + 1;
            let mesh = Mesh { positions: triangle.to_vec(), indices: [0, 1, 2].repeat(total), ..Mesh::default() };
            let bounds = built.nodes[0];
            let nodes = vec![
                Node { first: 1, count: 0, ..bounds },
                Node { first: 0, count: count as u32, ..bounds },
                Node { first: count as u32, count: 1, ..bounds },
            ];
            let bvh = Bvh { nodes, tris: vec![triangle; total], order: (0..total as u32).collect() };
            if count == LEAF {
                assert_same_tree(&read(&stored(&bvh), &mesh).unwrap(), &bvh);
            } else {
                assert!(refusal(&stored(&bvh), &mesh).contains("more triangles"));
            }
        }
    }

    #[test]
    fn a_tree_for_another_mesh_is_refused() {
        let mesh = primitives::material_ball().unwrap();
        let bytes = stored(&Bvh::new(&mesh));
        assert!(refusal(&bytes, &primitives::sphere(1.0, 8, 4)).contains("another mesh"));

        // The same triangles with one corner moved out of its leaf.
        let mut moved = mesh.clone();
        moved.positions[0] += Vec3::splat(50.0);
        assert!(refusal(&bytes, &moved).contains("miss its triangles"));
    }

    #[test]
    fn a_corner_moved_inside_its_leaf_changes_where_the_tree_hits() {
        let mut mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], indices: vec![0, 1, 2], ..Mesh::default() };
        let built = Bvh::new(&mesh);
        let bytes = stored(&built);
        let origin = Vec3::new(0.625, 0.5625, 1.0);
        assert!(built.closest(origin, Vec3::NEG_Z, 2.0).is_none());

        mesh.positions[2] = Vec3::new(0.75, 0.75, 0.0);
        let read = read(&bytes, &mesh).unwrap();
        let hit = read.closest(origin, Vec3::NEG_Z, 2.0).unwrap();
        assert_eq!(Bvh::new(&mesh).closest(origin, Vec3::NEG_Z, 2.0), Some(hit));
    }

    #[test]
    fn a_tree_over_some_or_none_of_the_triangles_cannot_be_read_back() {
        let mesh = primitives::plane(2.0, 4);
        let some = Bvh::try_from_triangles((0..3).map(|t| (t, mesh.tri(t as usize).unwrap().map(|i| mesh.positions[i])))).unwrap();
        assert!(refusal(&stored(&some), &mesh).contains("another mesh"));
        let empty = Mesh::default();
        assert!(refusal(&stored(&Bvh::new(&empty)), &empty).contains("size"));
    }

    #[test]
    fn links_that_leave_the_tree_or_repeat_a_node_are_refused() {
        let mesh = primitives::plane(2.0, 4);
        let bytes = stored(&Bvh::new(&mesh));
        let root_first = node_offset(0) + FIRST;
        let last = u64::from_le_bytes(bytes[..8].try_into().unwrap()) as u32 - 1;
        // Past the tree, a second child past the tree, and a root that is its own child.
        for (first, reason) in [(u32::MAX, "points past the tree"), (last, "points past the tree"), (0, "reached twice")] {
            let mut damaged = bytes.clone();
            set_word(&mut damaged, root_first, first);
            assert!(refusal(&damaged, &mesh).contains(reason), "{first}");
        }
    }

    #[test]
    fn a_node_nothing_points_to_is_refused() {
        let mesh = primitives::plane(2.0, 4);
        let mut bytes = stored(&Bvh::new(&mesh));
        let nodes = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        bytes[..8].copy_from_slice(&(nodes + 2).to_le_bytes());
        let order = node_offset(nodes as usize);
        bytes.splice(order..order, [0; 2 * NODE]);
        assert!(refusal(&bytes, &mesh).contains("nothing points to"));
    }

    #[test]
    fn overlapping_leaves_are_refused() {
        let (mut bvh, mesh) = two_leaf_tree();
        bvh.nodes[2].first = bvh.nodes[1].first;
        assert_eq!(refusal(&stored(&bvh), &mesh), "the stored leaves overlap");
    }

    #[test]
    fn a_finite_child_box_that_extends_past_its_parent_is_refused() {
        let (mut bvh, mesh) = two_leaf_tree();
        // The larger box still holds the same triangle.
        bvh.nodes[1].hi += Vec3A::Z;
        assert_eq!(refusal(&stored(&bvh), &mesh), "a stored node's bounds miss its children");
    }

    #[test]
    fn a_damaged_leaf_or_triangle_order_is_refused() {
        let mesh = primitives::plane(2.0, 4);
        let bytes = stored(&Bvh::new(&mesh));
        let nodes = u64::from_le_bytes(bytes[..8].try_into().unwrap()) as usize;
        let leaf = node_offset((0..nodes).find(|&node| word(&bytes, node_offset(node) + COUNT) > 1).unwrap());

        let mut short = bytes.clone();
        set_word(&mut short, leaf + COUNT, word(&bytes, leaf + COUNT) - 1);
        assert!(refusal(&short, &mesh).contains("leave triangles out"));

        let mut past = bytes.clone();
        set_word(&mut past, leaf + FIRST, u32::MAX);
        assert!(refusal(&past, &mesh).contains("points past the triangles"));

        let mut repeated = bytes.clone();
        let order = node_offset(nodes);
        repeated.copy_within(order..order + WORD_BYTES, order + WORD_BYTES);
        assert!(refusal(&repeated, &mesh).contains("repeats a triangle"));

        let mut missing = bytes.clone();
        set_word(&mut missing, order, mesh.triangle_count() as u32);
        assert!(refusal(&missing, &mesh).contains("names one the mesh lacks"));

        for bound in [f32::NAN, f32::NEG_INFINITY] {
            // The root's box, so that no box around it refuses the bound first.
            let mut unbounded = bytes.clone();
            set_word(&mut unbounded, node_offset(0), bound.to_bits());
            assert!(refusal(&unbounded, &mesh).contains("bounds miss"), "{bound}");
        }

        let mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], indices: vec![0, 1, 2], ..Mesh::default() };
        let mut leaf = stored(&Bvh::new(&mesh));
        set_word(&mut leaf, node_offset(0), f32::NEG_INFINITY.to_bits());
        assert_eq!(refusal(&leaf, &mesh), "a stored leaf's bounds miss its triangles");
    }
}
