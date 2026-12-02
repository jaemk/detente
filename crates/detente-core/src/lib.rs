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

pub mod conflict;
pub mod git;
pub mod merge;
pub mod navigate;
pub mod operation;
pub mod resolution;
