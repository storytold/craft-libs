//! The facade's `mesh` feature alone brings craft-mesh's default readers, whatever other
//! members ask of craft-mesh.

#[cfg(feature = "mesh")]
#[test]
fn the_mesh_feature_alone_reads_stl() -> Result<(), Box<dyn std::error::Error>> {
    let stl = b"solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n";
    let scene = craft::mesh::stl::read(stl, &craft::mesh::Limits::default())?;
    assert_eq!(scene.meshes.iter().map(|m| m.parts.iter().map(|p| p.triangle_count()).sum::<usize>()).sum::<usize>(), 1);
    Ok(())
}
