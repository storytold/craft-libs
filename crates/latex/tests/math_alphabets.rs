//! A math alphabet (`\mathbb`, `\mathcal`, `\mathbf`, `\mathsf`) is part of the symbol: opening and
//! saving a document keeps it, and the export stays plain ASCII so pdfLaTeX can build it.

use craft_latex::{export, import};

fn body(tex: &str) -> String {
    let out = export(&import(tex.as_bytes()));
    let after = out.split("\\begin{document}").nth(1).unwrap_or(&out);
    after.split("\\end{document}").next().unwrap_or("").trim().to_string()
}

#[test]
fn alphabet_letters_differ_from_plain_letters_and_round_trip() {
    for (tex, plain) in [
        (r"Let $n:\mathbb{N}$ and $z:\mathbb{Z}$.", "n:N"),
        (r"For $A,B:\mathcal{U}$.", "A,B:U"),
        (r"The types $\mathbf{0}$ and $\mathbf{1}$.", "types 0 and 1"),
        (r"Then $\mathsf{ap}_f(p)$.", "ap_f(p)"),
    ] {
        let doc = import(tex.as_bytes());
        let text = doc.plain_text(Default::default());
        assert!(!text.contains(plain), "{tex}: the alphabet was lost: {text}");
        let exported = body(tex);
        assert!(exported.is_ascii(), "{tex}: not plain ASCII for pdfLaTeX: {exported}");
        // Saving and opening again gives the same text.
        let again = import(export(&doc).as_bytes()).plain_text(Default::default());
        assert_eq!(again, text, "{tex}");
    }
    assert!(body(r"$n:\mathbb{N}$").contains("\\mathbb{N}"));
}
