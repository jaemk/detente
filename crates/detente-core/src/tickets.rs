//! The tickets of other trackers that text names, as `ABC-123`, and their pages, as the
//! `[tickets]` setting gives them (REVIEW-16).

use std::collections::BTreeMap;
use std::ops::Range;

/// What stands for a ticket's number in the address of its page.
pub const NUMBER: &str = "<num>";

/// What tickets start with, and the address of their pages, with [`NUMBER`] in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Tickets(Vec<(String, String)>);

impl Tickets {
    /// Those of the setting.
    pub fn new(setting: &BTreeMap<String, String>) -> Tickets {
        let mut kinds: Vec<_> = (setting.iter())
            .map(|(start, address)| (start.clone(), address.clone()))
            .collect();
        // `AB-` before `A`, which it starts with too.
        kinds.sort_by_key(|(start, _)| std::cmp::Reverse(start.len()));
        Tickets(kinds)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The length of the ticket that `rest` starts with, after `before`, and its page.
    pub fn starting(&self, rest: &str, before: Option<char>) -> Option<(usize, String)> {
        let goes_on = |c: char| c.is_alphanumeric() || c == '_';
        if before.is_some_and(goes_on) {
            return None;
        }
        self.0.iter().find_map(|(start, address)| {
            let after = rest.strip_prefix(start.as_str())?;
            let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let (number, after) = after.split_at(digits);
            let whole = !number.is_empty() && !after.starts_with(goes_on);
            whole.then(|| (start.len() + digits, address.replace(NUMBER, number)))
        })
    }

    /// Where `text` names tickets, and their pages.
    pub fn named_in(&self, text: &str) -> Vec<(Range<usize>, String)> {
        let mut found = Vec::new();
        if self.is_empty() {
            return found;
        }
        let (mut at, mut before) = (0, None);
        while let Some(c) = text[at..].chars().next() {
            let mut length = c.len_utf8();
            if let Some((ticket, page)) = self.starting(&text[at..], before) {
                found.push((at..at + ticket, page));
                length = ticket;
            }
            before = text[..at + length].chars().next_back();
            at += length;
        }
        found
    }
}

/// Whether tickets can start with `start` and have their pages at `address`, else why not.
pub fn check(start: &str, address: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_+=:/#.".contains(c);
    let ends = |c: char| c.is_ascii_digit();
    if !start.starts_with(|c: char| c.is_ascii_alphabetic())
        || !start.chars().all(plain)
        || start.ends_with(ends)
    {
        return Err(format!(
            "tickets: `{start}` is not what comes before a ticket's number, as `ABC-`"
        ));
    }
    let web = ["https://", "http://"]
        .iter()
        .any(|s| address.starts_with(s));
    let taken = |c: char| c.is_whitespace() || c.is_control() || "()[]\\\"'`".contains(c);
    let rest = address.replace(NUMBER, "1");
    if !web || !address.contains(NUMBER) || rest.contains(|c| taken(c) || "<>".contains(c)) {
        return Err(format!(
            "tickets.{start}: `{address}` is not a web address with {NUMBER} in it, as \
             `https://example.com/{start}{NUMBER}`"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tickets(kinds: &[(&str, &str)]) -> Tickets {
        let kinds = kinds.iter().map(|(s, a)| (s.to_string(), a.to_string()));
        Tickets::new(&kinds.collect())
    }

    #[test]
    fn tickets_are_found_where_text_names_them() {
        let tickets = tickets(&[
            ("AB-", "https://a.b/AB-<num>"),
            ("AB-X", "https://x.y/?id=<num>&of=<num>"),
        ]);
        let text = "AB-1: é AB-22, (AB-X3) me/AB-4-fix [AB-5]AB-6";
        let found: Vec<_> = (tickets.named_in(text).into_iter())
            .map(|(range, page)| (&text[range], page))
            .collect();
        let of = |number: u32| format!("https://a.b/AB-{number}");
        assert_eq!(
            found,
            [
                ("AB-1", of(1)),
                ("AB-22", of(22)),
                ("AB-X3", "https://x.y/?id=3&of=3".into()),
                ("AB-4", of(4)),
                ("AB-5", of(5)),
                ("AB-6", of(6)),
            ]
        );
        for text in ["CAB-1", "éAB-1", "_AB-1", "AB-", "AB-1a", "AB-1_", "ab-1"] {
            assert_eq!(tickets.named_in(text), [], "{text}");
        }
        assert_eq!(Tickets::default().named_in("AB-1"), []);
    }

    #[test]
    fn what_cannot_be_a_kind_of_ticket_is_said() {
        assert_eq!(check("AB-", "https://a.b/AB-<num>"), Ok(()));
        assert_eq!(check("task/", "http://a.b:80/<num>?x=1&y=<num>#z"), Ok(()));
        assert_eq!(
            check("task/", "https://a.b/<number>"),
            Err(
                "tickets.task/: `https://a.b/<number>` is not a web address with <num> in it, as \
                 `https://example.com/task/<num>`"
                    .into()
            )
        );
        for start in ["", "-", "1A-", "AB-1", "A B-", "é-"] {
            assert!(check(start, "https://a.b/<num>").is_err(), "{start}");
        }
        for address in [
            "https://a.b/",
            "a.b/<num>",
            "https://a b/<num>",
            "https://a.b/(<num>)",
        ] {
            assert!(check("AB-", address).is_err(), "{address}");
        }
    }
}
