use super::AttachmentResolver;
use craft_mime::{Limits, Message, parse};

const ROOT: &str = "https://archive.example/pages/index.html";

// Handwritten MIME parts with distinct IDs make the chosen attachment observable.
fn archive(attachments: &[(&str, &str)]) -> Message {
    let mut data = String::from("MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=test\r\n\r\n");
    for (id, location) in attachments {
        data.push_str(&format!("--test\r\nContent-ID: <{id}>\r\nContent-Location: {location}\r\nContent-Type: text/plain\r\n\r\n{id}\r\n"));
    }
    data.push_str("--test--\r\n");
    parse(data.as_bytes(), &Limits::DEFAULT)
}

fn attachment<'a>(resolver: &AttachmentResolver<'a>, reference: &str) -> Option<&'a str> {
    resolver.find(reference).and_then(|part| part.content_id())
}

#[test]
fn first_base_href_resolves_only_attached_resources_in_lookup_order() {
    let message = archive(&[
        ("relative", "https://archive.example/assets/logo.png"),
        ("raw", "override.png"),
        ("shadowed", "https://archive.example/assets/override.png"),
        ("root", "https://archive.example/pages/logo.png"),
        ("id+tag", "https://archive.example/elsewhere.png"),
        ("id%2Btag", "https://archive.example/encoded.png"),
        ("literal%2Fid", "https://archive.example/literal.png"),
    ]);
    let html = r#"<head><base target="_blank"><base href="../assets/"><base href="./"></head>"#;
    let resolver = AttachmentResolver::new(&message.root, html, ROOT);
    assert_eq!(attachment(&resolver, " logo.png "), Some("relative"));
    assert_eq!(attachment(&resolver, "override.png"), Some("raw"));
    assert_eq!(attachment(&resolver, "cid:id%2Btag"), Some("id+tag"));
    assert_eq!(attachment(&resolver, "cid:literal%2Fid"), Some("literal%2Fid"));
    assert_eq!(attachment(&resolver, "https://elsewhere.example/logo.png"), None);
}

#[test]
fn inert_and_late_markup_cannot_supply_a_base() {
    let message = archive(&[("root", "https://archive.example/pages/logo.png"), ("head", "https://archive.example/assets/logo.png")]);
    let hidden = r#"<template><textarea></template></textarea><base href="../"></template><script>"<base href='../'>"</script>"#;
    let active = r#"<base href="../assets/">"#;
    let plaintext = r#"<template><plaintext></template><base href="../assets/"></plaintext></template>"#;
    let late = r#"<p>content</p><base href="../assets/">"#;
    for (html, expected) in [(format!("{hidden}{active}"), "head"), (plaintext.to_owned(), "root"), (late.to_owned(), "root")] {
        let resolver = AttachmentResolver::new(&message.root, &html, ROOT);
        assert_eq!(attachment(&resolver, "logo.png"), Some(expected), "{html}");
    }
}

#[test]
fn head_compatible_void_elements_do_not_end_the_base_scan() {
    let message = archive(&[("root", "https://archive.example/pages/logo.png"), ("head", "https://archive.example/assets/logo.png")]);
    for tag in ["basefont", "bgsound"] {
        let base = format!(r#"<{tag}><base href="../assets/">"#);
        let head = format!("<head>{base}</head>");
        let body = format!("<body><p>Body content</p>{base}</body>");
        let in_head = AttachmentResolver::new(&message.root, &head, ROOT);
        let in_body = AttachmentResolver::new(&message.root, &body, ROOT);
        assert_eq!(attachment(&in_head, "logo.png"), Some("head"), "{tag}");
        assert_eq!(attachment(&in_body, "logo.png"), Some("root"), "{tag}");
    }
}

#[test]
fn invalid_first_href_leaves_the_mime_location_as_base() {
    let message = archive(&[
        ("root", "https://archive.example/pages/logo.png"),
        ("later", "https://archive.example/assets/logo.png"),
        ("relative-root", "assets/logo.png"),
    ]);
    for href in ["", "https://[oops/", "java&#9;script:ignored", "data:text/plain,ignored"] {
        let html = format!(r#"<base href="{href}"><base href="../assets/">"#);
        let resolver = AttachmentResolver::new(&message.root, &html, ROOT);
        assert_eq!(attachment(&resolver, "logo.png"), Some("root"), "{href}");
    }
    let resolver = AttachmentResolver::new(&message.root, r#"<base href="../assets/">"#, "pages/index.html");
    assert_eq!(attachment(&resolver, "logo.png"), Some("relative-root"));
}

#[test]
fn archive_spelling_precedes_normalized_absolute_base_but_relative_paths_use_separators() {
    let message = archive(&[
        ("original", r"https://archive.example/assets/charts\weekly/logo.png"),
        ("normalized", "https://archive.example/assets/charts/weekly/logo.png"),
        ("alternate", "https://archive.example/assets/charts/weekly/other.png"),
    ]);
    let absolute = AttachmentResolver::new(&message.root, r#"<base href="https://archive.example/assets/charts\weekly/">"#, ROOT);
    assert_eq!(attachment(&absolute, "logo.png"), Some("original"));
    assert_eq!(attachment(&absolute, "other.png"), Some("alternate"));

    let relative = AttachmentResolver::new(&message.root, r#"<base href="../assets/charts\weekly/">"#, ROOT);
    assert_eq!(attachment(&relative, "logo.png"), Some("normalized"));
}

#[test]
fn spaced_base_falls_back_to_serialized_url_after_literal_locations() {
    let message = archive(&[
        ("literal", "https://archive.example/My Images/logo.png"),
        ("encoded-shadow", "https://archive.example/My%20Images/logo.png"),
        ("encoded", "https://archive.example/My%20Images/other.png"),
        ("raw", "override.png"),
        ("encoded-override", "https://archive.example/My%20Images/override.png"),
        ("relative", "My Images/logo.png"),
        ("placeholder", "https://mhtml.invalid/My%20Images/other.png"),
    ]);
    for (html, mime_location) in
        [(r#"<base href="../My Images/">"#, ROOT), (r#"<base href="https://archive.example/My Images/">"#, "pages/index.html")]
    {
        let resolver = AttachmentResolver::new(&message.root, html, mime_location);
        assert_eq!(attachment(&resolver, "logo.png"), Some("literal"));
        assert_eq!(attachment(&resolver, "other.png"), Some("encoded"));
        assert_eq!(attachment(&resolver, "override.png"), Some("raw"));
    }

    let relative = AttachmentResolver::new(&message.root, r#"<base href="../My Images/">"#, "pages/index.html");
    assert_eq!(attachment(&relative, "logo.png"), Some("relative"));
    assert_eq!(attachment(&relative, "other.png"), None);
}
