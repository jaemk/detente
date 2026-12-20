//! Sends each review mutation with node ids that do not exist, printing GitHub's answer: an
//! unresolvable id means the mutation parsed and validated against the schema, and nothing
//! changes. `scripts/probe.sh mutations`.

use detente_core::github::{self, Client, CommentKind, MergeMethod, NewThread, ReviewEvent, Side};

fn main() -> Result<(), String> {
    let mut client = Client::new(github::http(github::token()?));
    let missing = "PRR_doesnotexist";
    let new = NewThread {
        path: "a.rs".into(),
        side: Side::Right,
        line: Some(2),
        start_line: Some(1),
        body: "probe".into(),
    };
    let results = [
        (
            "reply",
            client.reply(missing, "probe", Some(missing)).map(drop),
        ),
        ("set_resolved", client.set_resolved(missing, true)),
        ("start_review", client.start_review(missing).map(drop)),
        ("add_thread", client.add_thread(missing, &new).map(drop)),
        ("comment", client.comment(missing, &new).map(drop)),
        (
            "add_comment",
            client.add_comment(missing, "probe").map(drop),
        ),
        (
            "submit_review",
            client.submit_review(missing, ReviewEvent::Comment, "probe"),
        ),
        ("discard_review", client.discard_review(missing)),
        (
            "edit_comment review",
            client.edit_comment(CommentKind::Review, missing, "probe"),
        ),
        (
            "edit_comment issue",
            client.edit_comment(CommentKind::Issue, missing, "probe"),
        ),
        (
            "delete_comment review",
            client.delete_comment(CommentKind::Review, missing),
        ),
        (
            "delete_comment issue",
            client.delete_comment(CommentKind::Issue, missing),
        ),
        ("react", client.react(missing, "thumbs_up", true)),
        ("unreact", client.react(missing, "thumbs_up", false)),
        (
            "merge",
            client.merge(
                missing,
                MergeMethod::Squash,
                "0000000000000000000000000000000000000000",
                None,
            ),
        ),
        ("close", client.set_open(missing, false)),
        ("reopen", client.set_open(missing, true)),
        ("ready_for_review", client.ready_for_review(missing)),
        ("request_review", client.request_review(missing, missing)),
        (
            "update_branch",
            client.update_branch(missing, "0000000000000000000000000000000000000000"),
        ),
        ("delete_ref", client.delete_ref(missing)),
        (
            "enable_auto_merge",
            client.enable_auto_merge(
                missing,
                MergeMethod::Squash,
                "0000000000000000000000000000000000000000",
                Some(("probe", "probe")),
            ),
        ),
        ("disable_auto_merge", client.disable_auto_merge(missing)),
        ("convert_to_draft", client.convert_to_draft(missing)),
        (
            "set_assignees",
            client.set_assignees(missing, &[missing.to_owned()], true),
        ),
        (
            "unset_assignees",
            client.set_assignees(missing, &[missing.to_owned()], false),
        ),
        (
            "update_pull",
            client.update_pull(missing, Some("probe"), Some("probe"), Some("main")),
        ),
    ];
    for (name, result) in results {
        println!("{name}: {result:?}");
    }
    Ok(())
}
