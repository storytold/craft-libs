#[test]
fn muz_checks_stdin_and_never_saves_over_its_source() {
    let original = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/muz/windowlight.muz"));
    let mut child = bin().args(["muz", "check", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(original.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let tracks = report["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0]["span_ticks"], tracks[1]["span_ticks"]);
    assert!(tracks[0]["notes"].as_u64().unwrap() > tracks[1]["notes"].as_u64().unwrap());

    let dir = tmpdir("muz-input");
    let path = dir.join("source.muz");
    std::fs::write(&path, original).unwrap();
    let refused = bin().args(["muz", "apply"]).arg(&path).arg("--save").arg(&path).output().unwrap();
    assert!(!refused.status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    std::fs::remove_dir_all(dir).unwrap();
}
