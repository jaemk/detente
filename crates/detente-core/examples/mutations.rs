//! Sends each review mutation with node ids that do not exist, printing GitHub's answer: an
//! unresolvable id means the mutation parsed and validated against the schema, and nothing
//! changes. `scripts/probe.sh mutations`.

use detente_core::github::{self, Client, NewThread, ReviewEvent, Side};

fn main() -> Result<(), String> {
    let mut client = Client::new(github::http(github::token()?));
    let missing = "PRR_doesnotexist";
    let new = NewThread {
        path: "a.rs".into(),
        side: Side::Right,
        line: 2,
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
    ];
    for (name, result) in results {
        println!("{name}: {result:?}");
    }
    Ok(())
}
