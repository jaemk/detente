//! The command palette's names and matching (WORKSP-12): actions by title, filtered as one
//! types.

use crate::navigate::{apart, part_starts};

/// The title an action named `name` (`namespace::CamelCase`) is listed by: its words, with the
/// small words lowercase and the namespace before them unless it is the app's own, e.g. `detente::SplitRight` is
/// `Split Right` and `vim::NextWord` is `Vim: Next Word`.
pub fn title(name: &str) -> String {
    let (namespace, action) = name.rsplit_once("::").unwrap_or(("", name));
    let mut words = String::new();
    let mut previous: Option<char> = None;
    for c in action.chars() {
        let boundary = match previous {
            Some(p) => {
                (c.is_uppercase() && !p.is_uppercase())
                    || (c.is_ascii_digit() && !p.is_ascii_digit())
            }
            None => false,
        };
        if boundary {
            words.push(' ');
        }
        words.push(c);
        previous = Some(c);
    }
    // A name written as one word.
    let words = words.replace("Git Hub", "GitHub");
    // Small words in lowercase after the first, as menus write them.
    let words = words
        .split(' ')
        .enumerate()
        .map(|(i, word)| match word {
            "To" | "In" | "Of" | "The" | "A" | "An" | "And" | "Or" | "On" | "For" | "At"
                if i > 0 =>
            {
                word.to_lowercase()
            }
            _ => word.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ");
    match namespace {
        "" | "detente" => words,
        "input" => format!("Editor: {words}"),
        namespace => {
            let mut chars = namespace.chars();
            let first = chars.next().map(|c| c.to_uppercase().collect::<String>());
            format!("{}{}: {words}", first.unwrap_or_default(), chars.as_str())
        }
    }
}

/// What `title` acts on, for one that says how in its first word: `blame` for `toggle blame`.
fn object(title: &str) -> &str {
    let acts = ["toggle", "show", "open", "go to", "find", "close"];
    let after = |act: &&str| title.strip_prefix(*act)?.strip_prefix(' ');
    acts.iter().find_map(after).unwrap_or(title)
}

/// The indices of `titles` that match `query`, best first: the title it is, or is of (`blame`
/// for `Toggle Blame`), then titles starting with it, those having each of its words, those
/// with words starting with them, those holding them within others, then those with each word's
/// characters in order, near each other or at the starts of words, the closest first; ties keep
/// their order. Case is ignored. Every title, in order, for an empty query.
pub fn rank(query: &str, titles: &[String]) -> Vec<usize> {
    rank_also(query, titles, &[])
}

/// [`rank`] of `titles` that have other names, by index in `also`: one that only another name
/// finds comes after the titles found the same way, and one that is the text, or starts with it,
/// is as good as one with its words.
pub fn rank_also(query: &str, titles: &[String], also: &[Vec<String>]) -> Vec<usize> {
    // As a menu ends the name of what asks for more.
    let query = query.trim().trim_end_matches("...").to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return (0..titles.len()).collect();
    }
    let mut ranked: Vec<((u8, bool, usize), usize)> = titles
        .iter()
        .enumerate()
        .filter_map(|(i, named)| {
            let title = named.to_lowercase();
            let own = by_words(&query, &words, &title).map(|tier| (tier, false, 0));
            let other = also.get(i).into_iter().flatten();
            let other = other.filter_map(|name| by_words(&query, &words, &name.to_lowercase()));
            let other = other.min().map(|tier| (tier.max(HAS_WORDS), true, 0));
            if let Some(found) = own.into_iter().chain(other).min() {
                return Some((found, i));
            }
            let starts = part_starts(named);
            let letters = |word: &&str| apart(&title, &starts, word);
            let spread = words.iter().map(letters).sum::<Option<usize>>()?;
            Some(((LETTERS, false, spread), i))
        })
        .collect();
    ranked.sort();
    ranked.into_iter().map(|(_, i)| i).collect()
}

/// Which of `docs`, what each entry does, have a word starting with each of `query`'s: `dark`
/// finds the command that chooses "the light or dark theme". Words of one or two letters, which
/// start too many, find nothing.
pub fn rank_docs(query: &str, docs: &[Option<&str>]) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() || words.iter().any(|word| word.chars().count() < 3) {
        return Vec::new();
    }
    let has = |doc: &str| {
        let doc = doc.to_lowercase();
        let own: Vec<&str> = doc.split(|c: char| !c.is_alphanumeric()).collect();
        (words.iter()).all(|word| own.iter().any(|own| own.starts_with(word)))
    };
    let found = docs.iter().enumerate();
    let found = found.filter(|(_, doc)| doc.is_some_and(has));
    found.map(|(i, _)| i).collect()
}

/// What [`by_words`] gives a title with each word.
const HAS_WORDS: u8 = 2;

/// The rank of a title with only the letters in order, after all [`by_words`] gives.
const LETTERS: u8 = 5;

/// How `title` has the `words` of `query`, best first from 0, or `None` when it lacks one; all
/// in lowercase.
fn by_words(query: &str, words: &[&str], title: &str) -> Option<u8> {
    let own = || title.split(' ');
    let has = |word: &&str| own().any(|own| own.trim_end_matches(':') == *word);
    let begins = |word: &&str| own().any(|own| own.starts_with(*word));
    if title == query || object(title) == query {
        Some(0)
    } else if title.starts_with(query) {
        Some(1)
    } else if words.iter().all(has) {
        Some(HAS_WORDS)
    } else if words.iter().all(begins) {
        Some(3)
    } else {
        words.iter().all(|w| title.contains(w)).then_some(4)
    }
}

/// `doc` without the spec references in parentheses that the code's documentation carries
/// (`(AGENT-4)`, `(NAVIGA-2, NAVIGA-6)`), which mean nothing in the app.
pub fn without_refs(doc: &str) -> String {
    let is_ref = |r: &str| {
        r.split_once('-').is_some_and(|(area, n)| {
            !area.is_empty()
                && area.chars().all(|c| c.is_ascii_uppercase())
                && !n.is_empty()
                && n.chars().all(|c| c.is_ascii_digit())
        })
    };
    let mut out = String::with_capacity(doc.len());
    let mut rest = doc;
    while let Some(open) = rest.find(" (") {
        let inside = &rest[open + 2..];
        match inside.find(')') {
            Some(close) if inside[..close].split(", ").all(is_ref) => {
                out.push_str(&rest[..open]);
                rest = &inside[close + 1..];
            }
            _ => {
                out.push_str(&rest[..open + 2]);
                rest = inside;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Puts the entries named in `recent` (most recent first) before the rest, keeping each
/// group's order. Returns how many came first.
pub fn recent_first<T>(entries: &mut [T], name: impl Fn(&T) -> &str, recent: &[String]) -> usize {
    let at = |e: &T| {
        recent
            .iter()
            .position(|r| r == name(e))
            .unwrap_or(usize::MAX)
    };
    entries.sort_by_key(|e| at(e));
    entries.iter().take_while(|e| at(e) != usize::MAX).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_split_words() {
        assert_eq!(title("detente::SplitRight"), "Split Right");
        assert_eq!(title("detente::ShowTab1"), "Show Tab 1");
        assert_eq!(title("detente::OpenInGitHub"), "Open in GitHub");
        assert_eq!(title("detente::MoveTabToNextPane"), "Move Tab to Next Pane");
        assert_eq!(title("vim::NextWord"), "Vim: Next Word");
        assert_eq!(title("input::Search"), "Editor: Search");
    }

    #[test]
    fn ranks_prefixes_then_words_then_letters() {
        let titles: Vec<String> = [
            "Close Tab",
            "Next Tab",
            "Split Right",
            "Show Tab 1",
            "Toggle Split",
            "Next Pane",
        ]
        .map(String::from)
        .to_vec();
        let ranked = |q: &str| -> Vec<&str> {
            rank(q, &titles)
                .into_iter()
                .map(|i| titles[i].as_str())
                .collect()
        };
        assert_eq!(ranked("").len(), 6);
        assert_eq!(ranked("split r"), ["Split Right"]);
        assert_eq!(ranked("split right..."), ["Split Right"]);
        assert_eq!(
            ranked("s"),
            ["Split Right", "Show Tab 1", "Toggle Split", "Close Tab"]
        );
        assert_eq!(ranked("tab next"), ["Next Tab"]);
        assert_eq!(ranked("NXT"), ["Next Tab", "Next Pane"]);
        assert_eq!(ranked("zzz"), Vec::<&str>::new());
        let commits = [
            "Bump the codeql-actions group across".to_owned(),
            "Fix it".to_owned(),
        ];
        assert_eq!(rank("script", &commits), [0; 0], "only somewhere in it");
        assert_eq!(rank("btca", &commits), [0], "the starts of its words");
    }

    #[test]
    fn ranks_what_is_meant_first() {
        let titles: Vec<String> = [
            "Blame Before",
            "File History",
            "Show Blamed Lines",
            "Open the Blame",
            "Toggle Blame",
            "Show History",
        ]
        .map(String::from)
        .to_vec();
        let ranked = |q: &str| -> Vec<&str> {
            let ranked = rank(q, &titles).into_iter();
            ranked.map(|i| titles[i].as_str()).collect()
        };
        assert_eq!(
            ranked("blame"),
            [
                "Toggle Blame",
                "Blame Before",
                "Open the Blame",
                "Show Blamed Lines"
            ]
        );
        assert_eq!(ranked("history"), ["Show History", "File History"]);
        let titles = ["Reset Zoom", "Show Settings"].map(String::from);
        assert_eq!(rank("set", &titles), [1, 0]);
    }

    #[test]
    fn ranks_other_names_after_titles() {
        let titles = ["Side by Side", "Split Right", "Pull", "Pull Requests"].map(String::from);
        let also = [
            vec!["Toggle Split".to_owned(), "View: Side by Side".to_owned()],
            vec!["Window: Split Right".to_owned()],
            vec!["Pull Branch".to_owned(), "Git: Pull".to_owned()],
            vec!["List Pulls".to_owned(), "Review: Pull Requests".to_owned()],
        ];
        let ranked = |q: &str| -> Vec<&str> {
            let ranked = rank_also(q, &titles, &also).into_iter();
            ranked.map(|i| titles[i].as_str()).collect()
        };
        assert_eq!(ranked("split"), ["Split Right", "Side by Side"]);
        assert_eq!(ranked("git pull"), ["Pull"]);
        assert_eq!(ranked("rev"), ["Pull Requests"], "the start of its menu");
        assert_eq!(ranked("pull"), ["Pull", "Pull Requests"]);
        assert_eq!(ranked("list pulls"), ["Pull Requests"]);
        // A menu's name before a word of a title that only starts with it.
        let titles = ["Open in GitHub", "Fetch"].map(String::from);
        let menus = [
            vec!["Go: Open in GitHub".to_owned()],
            vec!["Git: Fetch".to_owned()],
        ];
        assert_eq!(rank_also("git", &titles, &menus), [1, 0]);
        // Letters in order are those of the title.
        assert_eq!(ranked("sbs"), ["Side by Side"]);
        assert_eq!(ranked("tglspl"), Vec::<&str>::new());
    }

    #[test]
    fn what_a_command_does_finds_it() {
        let docs = [
            Some("Choose the light or dark theme."),
            Some("Darken it, or go to the light."),
            None,
        ];
        assert_eq!(rank_docs("dark", &docs), [0, 1]);
        assert_eq!(rank_docs("Dark THEME", &docs), [0]);
        assert!(rank_docs("ark", &docs).is_empty(), "not within a word");
        for short in ["", "or", "dark or"] {
            assert!(rank_docs(short, &docs).is_empty(), "{short}");
        }
    }

    #[test]
    fn spec_references_are_dropped() {
        assert_eq!(
            super::without_refs("Choose the first option (AGENT-4)."),
            "Choose the first option."
        );
        assert_eq!(
            super::without_refs("Opens the outline (NAVIGA-2, NAVIGA-6), filtered."),
            "Opens the outline, filtered."
        );
        assert_eq!(
            super::without_refs("Goes to a line (or `LINE:COLUMN`) (x-1)."),
            "Goes to a line (or `LINE:COLUMN`) (x-1)."
        );
    }

    #[test]
    fn recent_entries_come_first() {
        let mut names = vec!["a", "b", "c", "d"];
        let recent = ["c".to_owned(), "zz".to_owned(), "a".to_owned()];
        assert_eq!(super::recent_first(&mut names, |n| n, &recent), 2);
        assert_eq!(names, ["c", "a", "b", "d"]);
    }
}
