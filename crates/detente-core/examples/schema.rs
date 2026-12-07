//! Prints the fields of GitHub GraphQL types by introspection (read-only), e.g.
//! `scripts/probe.sh schema AddPullRequestReviewThreadInput PullRequestReviewComment`.

use detente_core::github::{self, Client};
use serde_json::json;

fn main() -> Result<(), String> {
    let mut client = Client::new(github::http(github::token()?));
    let query = "query($name: String!) { __type(name: $name) { name kind
        fields { name type { name kind ofType { name kind ofType { name kind } } } }
        inputFields { name type { name kind ofType { name kind ofType { name kind } } } }
        enumValues { name } } }";
    for name in std::env::args().skip(1) {
        let data = client.graphql(query, json!({ "name": name }))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&data["__type"]).map_err(|e| e.to_string())?
        );
    }
    Ok(())
}
