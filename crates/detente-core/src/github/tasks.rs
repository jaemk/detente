//! The boxes of task lists (`- [ ]`) in descriptions, ticked as GitHub's page does it: by writing
//! the text again with the box changed.

use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use serde_json::json;

use super::Client;
use super::details::{pieces, step_fence};

/// A task of a description: which of its boxes, counted from 0 without those in a `<details>`,
/// and what is after it on its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    nth: usize,
    text: String,
}

/// What a description is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Described {
    Pull,
    Issue,
}

impl Task {
    /// The `nth` task of `markdown`.
    pub fn new(markdown: &str, nth: usize) -> Option<Task> {
        let marker = tasks(markdown).nth(nth)?;
        Some(Task {
            nth,
            text: after(markdown, &marker).to_owned(),
        })
    }

    /// `markdown` with the task ticked, or not. `None` when it does not have the task (any more).
    pub fn tick(&self, markdown: &str, ticked: bool) -> Option<String> {
        let marker = (tasks(markdown).nth(self.nth))
            .filter(|marker| after(markdown, marker) == self.text)?;
        let mut markdown = markdown.to_owned();
        markdown.replace_range(marker, if ticked { "[x]" } else { "[ ]" });
        Some(markdown)
    }
}

/// Which task's box is at `marker` in `drawn`, what [`super::fold_details`] and
/// [`super::link_references`] made of a description. Its tasks are the description's, in order.
pub fn task_at(drawn: &str, marker: usize) -> Option<usize> {
    tasks(drawn).position(|task| task.start == marker)
}

/// What is after `marker` on its line.
fn after<'a>(markdown: &'a str, marker: &Range<usize>) -> &'a str {
    (markdown[marker.end..].lines().next().unwrap_or("")).trim()
}

/// Where the boxes of `markdown` are that are neither in code nor in a `<details>`.
fn tasks(markdown: &str) -> impl Iterator<Item = Range<usize>> {
    let mut fence = None;
    (pieces(markdown).into_iter())
        .flat_map(|piece| {
            let mut at = piece.start;
            let lines: Vec<_> = (markdown[piece].split_inclusive('\n'))
                .map(|line| {
                    at += line.len();
                    (at - line.len(), line)
                })
                .collect();
            lines
        })
        .filter_map(move |(at, line)| {
            let coded = fence.is_some();
            step_fence(line, &mut fence);
            let start = at + marker(line).filter(|_| !coded && fence.is_none())?;
            Some(start..start + 3)
        })
}

/// Where the box is in `line`, when it starts a task.
fn marker(line: &str) -> Option<usize> {
    let item = line.trim_start_matches([' ', '\t', '>']);
    let digits = item.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = match item.len() - digits.len() {
        0 => item.strip_prefix(['-', '*', '+'])?,
        _ => digits.strip_prefix(['.', ')'])?,
    };
    let task = rest.trim_start_matches([' ', '\t']);
    let boxed = ["[ ]", "[x]", "[X]"].iter().any(|b| task.starts_with(b));
    let spaced = task.len() < rest.len() && task[3.min(task.len())..].starts_with([' ', '\t']);
    (boxed && spaced).then(|| line.len() - task.len())
}

impl Client {
    /// Ticks `task` of the description of the pull request or issue with node id `id`, or takes
    /// its tick off. The description is read first, so what was changed in it since stays.
    /// Returns it as it now is.
    pub fn tick(
        &mut self,
        of: Described,
        id: &str,
        task: &Task,
        ticked: bool,
    ) -> Result<String, String> {
        // One at a time: each writes the whole text, and would undo another's.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let query = "query($id: ID!) { node(id: $id) { \
             ... on PullRequest { body } ... on Issue { body } } }";
        let read = self.graphql(query, json!({ "id": id }))?;
        let body = read["node"]["body"].as_str().ok_or("it is not there")?;
        let changed = (task.tick(body, ticked))
            .ok_or("its description was changed on GitHub since it was read")?;
        if changed == body {
            return Ok(changed);
        }
        match of {
            Described::Pull => self.update_pull(id, None, Some(&changed), None)?,
            Described::Issue => {
                let query = "mutation($issue: ID!, $body: String!) { \
                     updateIssue(input: {id: $issue, body: $body}) { clientMutationId } }";
                self.graphql(query, json!({ "issue": id, "body": changed }))?;
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::Value;

    use super::super::{fold_details, link_references};
    use super::*;
    use crate::tickets::Tickets;

    const TEXT: &str = "Fixes #3\n\n- [ ] one #4\n- [x] two\n  1. [X] three\n\n\
                        ```md\n- [ ] code\n```\n\n<details>\n\n- [ ] folded\n\n</details>\n\n\
                        > * [ ] four\n\n- [y] no\n- [ ]no\n[ ] no\n";

    #[test]
    fn tasks_are_ticked_in_place() {
        let texts: Vec<_> = (0..5)
            .map(|nth| Task::new(TEXT, nth).map(|task| task.text))
            .collect();
        let text = |text: &str| Some(text.to_owned());
        assert_eq!(
            texts,
            [
                text("one #4"),
                text("two"),
                text("three"),
                text("four"),
                None
            ]
        );
        let ticked = |nth, ticked| Task::new(TEXT, nth).unwrap().tick(TEXT, ticked).unwrap();
        assert_eq!(
            ticked(0, true),
            TEXT.replace("- [ ] one #4", "- [x] one #4")
        );
        assert_eq!(ticked(1, false), TEXT.replace("[x] two", "[ ] two"));
        assert_eq!(ticked(3, true), TEXT.replace("[ ] four", "[x] four"));
        // Another text at its place is not ticked for it.
        let task = Task::new(TEXT, 1).unwrap();
        assert_eq!(task.tick(&TEXT.replace("two", "2"), true), None);
        assert_eq!(task.tick("none", true), None);
    }

    #[test]
    fn a_box_drawn_is_found_in_the_description() {
        let page = "https://github.com/o/n/pull/1";
        let drawn = link_references(&fold_details(TEXT, page), page, &Tickets::default());
        assert_ne!(drawn, TEXT);
        for (nth, item) in ["[ ] one", "[x] two", "[X] three", "[ ] four"]
            .iter()
            .enumerate()
        {
            let marker = drawn.find(item).unwrap();
            assert_eq!(task_at(&drawn, marker), Some(nth), "{item}");
        }
        assert_eq!(task_at(&drawn, 0), None);
    }

    #[test]
    fn ticking_keeps_what_was_written_since() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let record = sent.clone();
        let mut client = Client::new(Box::new(move |body: Value| {
            if body["query"].as_str().unwrap().starts_with("mutation") {
                record.lock().unwrap().push(body["variables"].clone());
                return Ok(json!({"data": {}}));
            }
            Ok(json!({"data": {"node": {"body": "New words.\n- [ ] one\n- [x] two"}}}))
        }));
        let one = Task::new("- [ ] one", 0).unwrap();
        let body = "New words.\n- [x] one\n- [x] two";
        for of in [Described::Pull, Described::Issue] {
            assert_eq!(client.tick(of, "I", &one, true).unwrap(), body);
        }
        // As it is already, or gone, nothing is written.
        client.tick(Described::Pull, "I", &one, false).unwrap();
        let gone = Task::new("- [ ] three", 0).unwrap();
        assert!(client.tick(Described::Pull, "I", &gone, true).is_err());
        assert_eq!(
            *sent.lock().unwrap(),
            [
                json!({"pull": "I", "body": body}),
                json!({"issue": "I", "body": body})
            ]
        );
    }
}
