//! craft-theme-automation's `tests/mcp.rs`, comparing both sides canonical.

use tempfile::TempDir;

struct Setup {
    read: TempDir,
    write: TempDir,
    id: Id,
}

#[tokio::test]
async fn files_stay_inside_the_roots_and_the_library_needs_its_grant() {
    let setup = setup();
    let client = connect(server(&setup, false)).await;
    let folders = ok(&call(&client, "agent_folders", json!({})).await);
    let canonical = |folder: &Value| {
        let path = std::path::Path::new(folder.as_str().unwrap());
        assert!(path.is_absolute(), "{folders}");
        path.canonicalize().unwrap()
    };
    assert_eq!(canonical(&folders["read_folder"]), setup.read.path().canonicalize().unwrap(), "{folders}");
    assert_eq!(canonical(&folders["write_folder"]), setup.write.path().canonicalize().unwrap(), "{folders}");
    // The text of something else, and the text of a canonical folder.
    assert_eq!(folders["id"], setup.id.to_string());
    assert_eq!(folders["read_folder"], setup.read.path().canonicalize().unwrap().display().to_string());
    // A path the test passed in and reads back, not one that a program reports.
    assert_eq!(line_value(&output, "ROOT"), setup.read.path().display().to_string());
    client.cancel().await.unwrap();
}

/// craft-testkit's folder has a canonical path.
#[test]
fn a_report_names_the_canonical_file_it_wrote() {
    let dir = craft_testkit::TempDir::new("report").unwrap();
    let out = dir.path().join("out.json");
    assert_eq!(run(&out)["file"], out.display().to_string());
}
