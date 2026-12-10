//! Any text read as a file with conflict markers.
#![no_main]

use detente_core::conflict;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    if let Ok(hunks) = conflict::parse(text) {
        let lines = text.split_inclusive('\n').count();
        let mut after = 0;
        for hunk in hunks {
            assert!(after < hunk.start && hunk.start < hunk.end && hunk.end <= lines);
            after = hunk.end;
        }
    }
});
