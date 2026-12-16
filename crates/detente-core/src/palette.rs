//! The command palette's names and matching (WORKSP-12): actions by title, filtered as one
//! types.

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

/// The indices of `titles` that match `query`, best first: titles starting with it, then those
/// holding each of its words, then those with each word's characters in order, the closest
/// first; ties keep their order. Case is ignored. Every title, in order, for an empty query.
pub fn rank(query: &str, titles: &[String]) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return (0..titles.len()).collect();
    }
    let mut ranked: Vec<((u8, usize), usize)> = titles
        .iter()
        .enumerate()
        .filter_map(|(i, title)| {
            let title = title.to_lowercase();
            let tier = if title.starts_with(&query) {
                (0, 0)
            } else if words.iter().all(|w| title.contains(w)) {
                (1, 0)
            } else {
                let spread = words
                    .iter()
                    .map(|w| crate::navigate::subsequence_spread(&title, w))
                    .sum::<Option<usize>>()?;
                (2, spread)
            };
            Some((tier, i))
        })
        .collect();
    ranked.sort();
    ranked.into_iter().map(|(_, i)| i).collect()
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
        assert_eq!(ranked("split"), ["Split Right", "Toggle Split"]);
        assert_eq!(ranked("tab next"), ["Next Tab"]);
        assert_eq!(ranked("NXT"), ["Next Tab", "Next Pane"]);
        assert_eq!(ranked("zzz"), Vec::<&str>::new());
    }
}
