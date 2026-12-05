use craft_pcap::strip_userinfo;

#[test]
fn absolute_form_userinfo_is_removed() {
    assert_eq!(strip_userinfo("http://user:pw@example.com/x"), "http://example.com/x");
    assert_eq!(strip_userinfo("https://alice:secret@host.example/p?q=1"), "https://host.example/p?q=1");
}

#[test]
fn origin_form_targets_are_preserved_byte_for_byte() {
    for target in ["/redir?url=http://user:pw@example.com/x", "/proxy/http://user:pw@example.com/x", "/?next=https://alice:secret@host.example/p"] {
        assert_eq!(strip_userinfo(target), target, "{target:?}");
    }
}

#[test]
fn requests_keep_origin_form_targets_with_embedded_authority_like_text() {
    // Origin-form targets have no authority, so any "://" stays literal.
    for target in ["/a://b@c", "/?x=http://u:p@h/"] {
        assert_eq!(strip_userinfo(target), target);
    }
}
