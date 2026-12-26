//! GitHub's answers: any JSON, one document per `\0`-separated part, served in turn to each
//! request. The same input is also read as a comment, a remote URL, and a pull request name.
#![no_main]

use detente_core::github::{self, Client, Repository};
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

fn client(input: &str) -> Client {
    let mut pages: Vec<Value> = input
        .split('\0')
        .filter_map(|part| serde_json::from_str(part).ok())
        .collect();
    pages.reverse();
    // The error once the pages run out also ends paging that would not end.
    Client::new(Box::new(move |_| {
        pages.pop().ok_or_else(|| "no more".to_owned())
    }))
}

fuzz_target!(|input: &str| {
    let repository = Repository {
        owner: "o".into(),
        name: "n".into(),
    };
    let _ = client(input).pull_request(&repository, 1);
    if let Ok(lists) = client(input).pulls(&repository) {
        lists.text();
    }
    let _ = client(input).reply("T", "body", None);
    let _ = client(input).add_comment("PR", "body");
    let _ = client(input).start_review("PR");
    let _ = client(input).commit_file("o/n", "b", "h", "p", input.as_bytes(), "m");

    github::parse_remote(input);
    github::parse_pull(input);
    github::link_references(input, "https://github.com/o/n/pull/1");
    github::with_dark_pictures(input);
    if let Some(suggested) = github::suggestion(input) {
        let _ = github::apply_suggestion(input, 1, 2, &suggested);
    }
});
