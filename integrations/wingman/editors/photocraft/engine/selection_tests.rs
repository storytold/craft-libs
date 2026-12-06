#[cfg(test)]
#[test]
fn multi_object_selection_matches_individual_ctrl_clicks_and_rejects_a_bad_tail() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8,"height":8})).unwrap();
    let ids = (0..3).map(|_| s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap()).collect::<Vec<_>>();
    let selected = |s: &Session| {
        let d = s.active().unwrap();
        (d.selected_layers().to_vec(), d.active_layer, d.layer_anchor)
    };
    s.execute("layer.select", json!({"layer":ids[0]})).unwrap();
    for id in [ids[1], ids[0], ids[2]] {
        s.execute("layer.select", json!({"layer":id,"mode":"toggle"})).unwrap();
    }
    let expected = selected(&s);
    s.execute("layer.select", json!({"layer":ids[0]})).unwrap();
    let initial = selected(&s);
    assert!(s.execute("layer.select", json!({"layers":[ids[1],u64::MAX],"mode":"add"})).is_err());
    assert_eq!(selected(&s), initial);
    s.execute("layer.select", json!({"layers":[ids[1],ids[0],ids[2]],"mode":"toggle"})).unwrap();
    assert_eq!(selected(&s), expected);
}
