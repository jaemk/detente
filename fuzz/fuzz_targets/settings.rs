//! Any text read as the settings file. Any answer will do: it must not panic.
#![no_main]

use detente_core::settings::Settings;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let _ = Settings::parse(text);
});
