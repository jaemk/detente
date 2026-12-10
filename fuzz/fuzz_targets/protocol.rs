//! The socket protocol: any line that reads as a request or a response reads back the same
//! after it is written.
#![no_main]

use std::fmt::Debug;

use detente_core::command::{Request, Response};
use libfuzzer_sys::fuzz_target;
use serde::Serialize;
use serde::de::DeserializeOwned;

fn round_trips<T: Serialize + DeserializeOwned + PartialEq + Debug>(line: &str) {
    let Ok(value) = serde_json::from_str::<T>(line) else {
        return;
    };
    let written = serde_json::to_string(&value).expect("writes");
    assert!(!written.contains('\n'), "one line");
    let read: T = serde_json::from_str(&written).expect("reads back");
    assert_eq!(read, value);
}

fuzz_target!(|input: &str| {
    round_trips::<Request>(input);
    round_trips::<Response>(input);
});
