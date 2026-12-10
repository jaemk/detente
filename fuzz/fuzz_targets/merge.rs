//! Three-way merges of any three texts, given as `base\0ours\0theirs`.
#![no_main]

use std::path::PathBuf;

use detente_core::conflict;
use detente_core::merge::Merge;
use detente_core::resolution::{Choice, FileResolution, Region, State};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &str| {
    let mut parts = input.splitn(3, '\0');
    let mut next = || parts.next().unwrap_or("");
    let (base, ours, theirs) = (next(), next(), next());

    let merged = Merge::lines(base, ours, theirs);
    assert_eq!(merged.text(), Merge::lines(base, theirs, ours).text());
    let wand = merged.clone().magic_wand();
    assert!(wand.conflicts().count() <= merged.conflicts().count());

    let mut file = FileResolution::new(PathBuf::from("f"), base, ours, theirs);
    let side = |of: fn(&Region) -> &str, file: &FileResolution| -> String {
        file.regions.iter().map(of).collect()
    };
    assert_eq!(side(Region::base, &file), base);
    assert_eq!(side(Region::ours, &file), ours);
    assert_eq!(side(Region::theirs, &file), theirs);

    // Markers read back as the same hunks, unless a side has marker lines of its own.
    let marked = [base, ours, theirs].iter().any(|text| {
        text.lines().any(|line| {
            ["<<<<<<<", "|||||||", "=======", ">>>>>>>"]
                .iter()
                .any(|marker| line.starts_with(marker))
        })
    });
    if !marked {
        let hunks = conflict::parse(&file.result()).expect("markers parse");
        assert_eq!(hunks.len(), file.open().count());
    }

    file.magic_wand();
    let conflicts: Vec<usize> = file.conflicts().collect();
    let choices = [
        Choice::Ours,
        Choice::Theirs,
        Choice::OursThenTheirs,
        Choice::TheirsThenOurs,
        Choice::Base,
    ];
    for (index, choice) in conflicts.into_iter().zip(choices.iter().cycle()) {
        assert!(file.set(index, State::Chosen(choice.clone())));
    }
    assert!(file.is_resolved());
    file.result();
});
