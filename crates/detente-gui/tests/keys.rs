//! The docs' key page lists every default binding (WORKSP-12): it is written from the keymap,
//! and this fails when it is not current. `DETENTE_BLESS=1` writes it.

use gpui::TestAppContext;

#[gpui::test]
fn the_key_page_is_current(cx: &mut TestAppContext) {
    let page = cx.update(|cx| {
        let docs = cx.action_documentation().clone();
        detente_gui::keys::markdown(|name| {
            let doc = docs
                .get(name)?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            // The spec's names for things mean nothing to who reads the page.
            let doc = detente_core::palette::without_refs(&doc);
            Some(match doc.find(". ") {
                Some(end) => doc[..=end].to_owned(),
                None => doc,
            })
        })
    });
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/src/keys.md");
    if std::env::var_os("DETENTE_BLESS").is_some() {
        std::fs::write(&path, &page).unwrap();
        return;
    }
    let written = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        written == page,
        "docs/src/keys.md is not current: run `DETENTE_BLESS=1 cargo test -p detente-gui --test keys`"
    );
}

#[test]
fn bindings_pair_up_across_platforms() {
    let rows = detente_gui::keys::reference();
    let find = |action: &str| {
        rows.iter()
            .find(|r| r.action == action)
            .map(|r| r.keys.as_str())
    };
    assert_eq!(find("FindEverywhere"), Some("secondary-shift-f"));
    assert_eq!(find("OpenInGitHub"), Some("ctrl-cmd-b / ctrl-shift-b"));
    assert_eq!(find("vim::NextWord"), Some("w"));
    assert!(
        detente_gui::keys::text()
            .lines()
            .any(|l| l.contains("FindEverywhere"))
    );
}
