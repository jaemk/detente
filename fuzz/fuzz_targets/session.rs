//! Moving between and settling the conflicts of several files. The input is steps and then
//! texts: `\0` splits the texts, three to a file.
#![no_main]

use detente_core::resolution::{Choice, Cursor, FileResolution, Session, State};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (Vec<u8>, &str)| {
    let (steps, texts) = input;
    let texts: Vec<&str> = texts.splitn(9, '\0').collect();
    let mut session = Session::default();
    for versions in texts.chunks(3) {
        if let [base, ours, theirs] = versions {
            let file = FileResolution::new("f".into(), base, ours, theirs);
            session.files.push(file);
        }
    }

    let mut cursor: Option<Cursor> = None;
    for step in steps.into_iter().take(64) {
        match step % 8 {
            0 => cursor = session.next_open(cursor),
            1 => cursor = session.previous_open(cursor),
            2 => {
                session.magic_wand();
            }
            kind => {
                let Some(at) = cursor else { continue };
                let state = match kind {
                    3 => State::Open,
                    4 => State::Chosen(Choice::Ours),
                    5 => State::Chosen(Choice::TheirsThenOurs),
                    6 => State::Chosen(Choice::Base),
                    _ => State::Chosen(Choice::Custom(texts[0].to_owned())),
                };
                assert!(session.files[at.file].set(at.region, state));
            }
        }

        // Stepping visits every open conflict once, and goes around.
        let open = session.open_count();
        let first = session.next_open(None);
        assert_eq!(first.is_some(), open > 0);
        let mut at = first;
        for _ in 0..open {
            let c = at.expect("open conflicts left");
            assert!(session.files[c.file].open().any(|r| r == c.region));
            let next = session.next_open(at);
            assert_eq!(session.previous_open(next), at);
            at = next;
        }
        assert_eq!(at, first);
        for file in &session.files {
            file.result();
        }
    }
});
