//! Liturgical Latin (`la-x-liturgic`) hyphenates with its own pack only, and spells with Latin's.

use craft_proof::ProofLang;
use craft_proof::hyphen::{Source, word_breaks_in};
use std::path::PathBuf;

struct Packs(PathBuf);
impl Drop for Packs {
    fn drop(&mut self) {
        craft_proof::packs::set_packs_dir(None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pack(dir: &std::path::Path, locale: &str, hyphenation: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("pack.toml"), format!("locale = '{locale}'\nlicence = 'MIT'\n")).unwrap();
    std::fs::write(dir.join("hyphenation.pat"), hyphenation).unwrap();
}

#[test]
fn liturgical_latin_parses_hyphenates_apart_and_spells_with_latin() {
    let _lock = crate::packs_lock();
    let root = std::env::temp_dir().join(format!("craft-la-packs-{}", std::process::id()));
    let _packs = Packs(root.clone());
    let packs = root.join("packs");
    std::fs::create_dir_all(&packs).unwrap();
    craft_proof::packs::set_packs_dir(Some(packs.clone()));

    let latin = ProofLang::from_tag(Some("la"));
    let liturgical = ProofLang::from_tag(Some("la-x-liturgic"));
    assert_eq!(liturgical.pack_locale().unwrap().as_str(), "la-x-liturgic");
    for tag in ["la-X-liturgic", "la_x_liturgic", "LA_X_LITURGIC"] {
        assert_eq!(ProofLang::from_tag(Some(tag)), liturgical, "{tag}");
    }
    for tag in ["la-x", "la-x-", "la-x-classic", "la-x-litur", "la-x-liturgic-extra"] {
        assert_eq!(ProofLang::from_tag(Some(tag)), latin, "{tag}");
    }
    assert_eq!(ProofLang::from_tag(Some("x-none")), ProofLang::Other);
    let latin_without_pack = word_breaks_in("maison", latin);
    let liturgical_without_pack = word_breaks_in("maison", liturgical);

    // A liturgical pack alone hyphenates liturgical Latin, not plain Latin.
    let edition = packs.join("la-x-liturgic");
    pack(&edition, "la-x-liturgic", "ma1ison\n");
    craft_proof::packs::reload();
    // The embedded fallback can also report Patterns; check the exact break positions.
    assert_eq!(word_breaks_in("maison", latin), latin_without_pack);
    assert_eq!(word_breaks_in("maison", liturgical), (vec![2], Source::Patterns));

    // A plain Latin pack hyphenates plain Latin only, and spells both.
    let generic = packs.join("la");
    pack(&generic, "la", "mai1son\n");
    std::fs::write(generic.join("spelling.aff"), "SET UTF-8\n").unwrap();
    std::fs::write(generic.join("spelling.dic"), "2\nliturgia\nmissa\n").unwrap();
    craft_proof::packs::reload();
    assert_eq!(word_breaks_in("maison", latin), (vec![3], Source::Patterns));
    assert_eq!(word_breaks_in("maison", liturgical), (vec![2], Source::Patterns));

    // With only the plain Latin pack, liturgical Latin keeps its spelling but not its patterns.
    std::fs::remove_dir_all(&edition).unwrap();
    craft_proof::packs::reload();
    assert_eq!(word_breaks_in("maison", liturgical), liturgical_without_pack);
    for lang in [latin, liturgical] {
        assert!(lang.is_proofed(), "{lang:?}");
        assert!(craft_proof::is_correct_in("liturgia", lang), "{lang:?}");
        assert!(!craft_proof::is_correct_in("xyzzyq", lang), "{lang:?}");
    }
}
