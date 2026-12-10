//! JSON-RPC lines to the MCP server. The first line is the app's answer to the first command
//! sent to it; the rest are requests. Run it with an empty `PATH`, so that no tool runs git.
#![no_main]

use std::io;
use std::path::PathBuf;

use detente_core::command::Outcome;
use detente_core::mcp::Server;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &str| {
    let mut lines = input.lines();
    let mut answer: Option<Outcome> = lines
        .next()
        .and_then(|line| serde_json::from_str(line).ok());
    // One answer, then the app is gone: a tool that waits for the user stops waiting.
    let mut server = Server::new(PathBuf::from("/nonexistent"), move |_, _| {
        answer
            .take()
            .map(Ok)
            .ok_or_else(|| io::Error::other("no app"))
    })
    .with_github(|| Err("offline".to_owned()));
    for line in lines {
        server.handle(line);
    }
});
