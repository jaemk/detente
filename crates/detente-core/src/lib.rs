#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![doc = include_str!("../README.md")]
// The list of MCP tools is one `json!`.
#![recursion_limit = "256"]

pub mod avatars;
pub mod bookmarks;
pub mod brackets;
pub mod branches;
pub mod clones;
pub mod command;
pub mod conflict;
pub mod crash;
pub mod declarations;
pub mod diff;
pub mod editor;
pub mod files;
pub mod filetree;
pub mod git;
pub mod github;
pub mod github_app;
pub mod graph;
pub mod hidden_trees;
pub mod history;
pub mod invisible;
#[cfg(unix)]
pub mod ipc;
pub mod job_log;
pub mod language;
pub mod line_shift;
pub mod lines;
pub mod links;
pub mod lsp;
pub mod markdown;
pub mod matching;
pub mod mcp;
pub mod merge;
pub mod moved;
pub mod navigate;
pub mod operation;
pub mod outbox;
pub mod owners;
pub mod palette;
pub mod patch;
pub mod pictures;
pub mod pulse;
pub mod rebase;
pub mod recent;
pub mod remotes;
pub mod replace;
pub mod resolution;
pub mod results;
pub mod runs;
pub mod saved;
pub mod settings;
#[cfg(unix)]
pub mod shell_env;
pub mod since;
pub mod stack;
pub mod staging;
pub mod stand_in;
pub mod stash_out;
pub mod terminal;
pub mod test_here;
pub mod threads;
pub mod tickets;
pub mod ui_thread;
pub mod unsent;
pub mod update;
pub mod vim;
pub mod wait;
pub mod within;
pub mod work_trees;
