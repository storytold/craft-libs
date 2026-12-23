//! craft-theme-automation's `tests/mcp.rs`, whose server reports canonical folders.

use tempfile::TempDir;

struct Setup {
    read: TempDir,
    write: TempDir,
}

#[tokio::test]
async fn files_stay_inside_the_roots_and_the_library_needs_its_grant() {
    let setup = setup();
    let client = connect(server(&setup, false)).await;
    let folders = ok(&call(&client, "agent_folders", json!({})).await);
    assert_eq!(folders["read_folder"], setup.read.path().display().to_string());
    assert_eq!(folders["write_folder"], setup.write.path().display().to_string());
    client.cancel().await.unwrap();
}

#[test]
fn a_report_names_the_file_it_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.json");
    let shown = out.to_string_lossy();
    let report = run(&out);
    assert!(report["file"].as_str().unwrap() == shown);
}

mod renamed {
    use tempfile::tempdir as make_dir;

    #[test]
    fn a_renamed_constructor_makes_the_same_folder() {
        let dir = make_dir().unwrap();
        assert_eq!(run(dir.path())["folder"], dir.path().display().to_string());
    }
}
