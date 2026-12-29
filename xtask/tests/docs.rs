//! The docs site: what its copy buttons copy, and that links to it lead to a page.

use std::path::{Path, PathBuf};
use std::process::Command;

const SITE: &str = "https://jaemk.github.io/detente/";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

/// What is between `from` and `to`, each time.
fn between<'a>(text: &'a str, from: &str, to: &str) -> Vec<&'a str> {
    text.split(from)
        .skip(1)
        .map(|rest| rest.split(to).next().unwrap())
        .collect()
}

#[test]
fn the_copy_buttons_copy_the_commands_shown() {
    let page = read("docs/landing/index.html");
    let boxes = between(&page, "<div class=\"cmd\">", "</div>");
    let mut copied = Vec::new();
    for shown in boxes {
        let Some(copies) = between(shown, "data-copy=\"", "\"").pop() else {
            assert!(shown.contains("<a class=\"copy\" href="), "{shown}");
            continue;
        };
        let code = between(shown, "<code>", "</code>")[0];
        assert_eq!(code.replace("<span class=\"prompt\">$</span> ", ""), copies);
        copied.push(copies);
    }
    assert_eq!(copied.len(), page.matches("data-copy=").count());
    // The guide and the readme give the same ones.
    for doc in ["docs/src/install.md", "README.md"] {
        let doc = read(doc);
        for command in copied.iter().filter(|c| c.contains("jaemk/detente/main")) {
            assert!(doc.contains(command), "{command}");
        }
    }
    let guide = read("docs/src/install.md");
    for command in copied.iter().filter(|c| c.contains("install")) {
        assert!(
            guide.contains(&format!("```sh\n{command}\n```")),
            "{command}"
        );
    }
}

#[test]
fn each_install_tab_shows_a_panel() {
    let page = read("docs/landing/index.html");
    let tabs = between(&page, "aria-controls=\"", "\"");
    assert_eq!(
        tabs,
        [
            "panel-brew",
            "panel-curl",
            "panel-app",
            "panel-github",
            "panel-cargo"
        ]
    );
    for panel in &tabs {
        assert!(page.contains(&format!("role=\"tabpanel\" id=\"{panel}\"")));
    }
    assert_eq!(page.matches("role=\"tabpanel\"").count(), tabs.len());
}

/// Homebrew first, then the script, which gets a release's binary, and cargo, which builds it, last.
#[test]
fn the_ways_to_install_are_in_order() {
    let guide = read("docs/src/install.md");
    let sections: Vec<_> = (guide.lines())
        .filter_map(|line| line.strip_prefix("## "))
        .take(4)
        .collect();
    assert_eq!(
        sections,
        ["Homebrew", "Install script", "GitHub releases", "cargo"]
    );
    let readme = read("README.md");
    let at = |text: &str| readme.find(text).unwrap_or_else(|| panic!("no {text}"));
    assert!(at("brew install detente") < at("scripts/install.sh | sh"));
    assert!(at("scripts/install.sh | sh") < at("with cargo"));
    // What the landing page shows without a click.
    let page = read("docs/landing/index.html");
    let shown: Vec<_> = between(&page, "role=\"tabpanel\" id=\"", ">")
        .into_iter()
        .filter(|panel| !panel.ends_with(" hidden"))
        .collect();
    assert_eq!(shown, ["panel-brew\" aria-labelledby=\"tab-brew\""]);
    assert_eq!(between(&page, "aria-selected=\"true\">", "<"), ["brew"]);
}

/// The app, the skill, the script, and the readme link to the guide's pages, which are under
/// `guide/`.
#[test]
fn links_to_the_site_lead_to_a_page() {
    let files = Command::new("git")
        .args(["grep", "-lI", "--untracked", "-F", SITE, "--"])
        .args(["README.md", "crates", "docs", "scripts", "skills"])
        .current_dir(root())
        .output()
        .unwrap();
    let files = String::from_utf8(files.stdout).unwrap();
    assert!(files.lines().count() >= 6, "{files}");
    for file in files.lines() {
        for link in between(&read(file), SITE, "\n") {
            let end = link
                .find(|c: char| !(c.is_ascii_alphanumeric() || "/.-_#".contains(c)))
                .unwrap_or(link.len());
            let link = link[..end].trim_end_matches('.');
            let page = link.split('#').next().unwrap();
            if page.is_empty() || page == "guide/" {
                continue;
            }
            let source = page
                .strip_prefix("guide/")
                .and_then(|p| p.strip_suffix(".html"))
                .map(|p| root().join(format!("docs/src/{p}.md")));
            assert!(
                source.is_some_and(|s| s.is_file()),
                "{file} links to {link}, which is not a page"
            );
        }
    }
}
