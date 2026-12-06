use std::{env, fs, path::Path, process::Command};

/// Exercise the production matcher against every tracked bridge in the eight
/// editor checkouts without compiling their GUIs or writing to their trees.
#[test]
#[ignore = "requires WINGMAN_EDITORS_DIR with all eight editor checkouts"]
fn current_editor_bridges() -> Result<(), Box<dyn std::error::Error>> {
    let parent = fs::canonicalize(env::var("WINGMAN_EDITORS_DIR")?)?;
    for app in super::EDITORS {
        let root = parent.join(app);
        let matches = Command::new("git").current_dir(&root).args(["grep", "-l", "-z", "-F", crate::OPEN, "--", "*.rs"]).output()?;
        assert!(matches.status.success(), "{app}: no tracked host bridges: {}", String::from_utf8_lossy(&matches.stderr));
        let mut checked = 0;
        for name in std::str::from_utf8(&matches.stdout)?.split_terminator('\0') {
            let rel = Path::new(name);
            let file = root.join(rel);
            let package = file.ancestors().skip(1).take_while(|p| *p != root).find(|p| p.join("Cargo.toml").is_file()).ok_or(name)?;
            let files = crate::delta::apply(app, &root, package.strip_prefix(&root)?, rel)?;
            let wrapped = fs::read_to_string(&file)?;
            let (head, body) = crate::unwrap_root(&wrapped)?;
            let native = files.get(rel).map_or_else(|| Ok(format!("{head}{body}")), |b| std::str::from_utf8(b).map(str::to_owned))?;
            crate::projected_body(&wrapped, &native)?;
            checked += 1;
        }
        eprintln!("{app}: {checked} native target(s)");
    }
    Ok(())
}
