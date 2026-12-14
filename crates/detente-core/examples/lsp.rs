//! Asks the language server of a work tree about a symbol, as the code view does:
//! `cargo run --example lsp -- ROOT FILE LINE COLUMN` (FILE in ROOT, LINE and COLUMN from 1,
//! the column in characters). Waits up to a minute for the server to index.

use std::path::Path;
use std::time::{Duration, Instant};

use detente_core::lsp::Servers;
use detente_core::settings::Lsp;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, file, line, column] = args.as_slice() else {
        return Err("usage: lsp ROOT FILE LINE COLUMN".into());
    };
    let (root, file) = (Path::new(root), Path::new(file));
    let number = |s: &str| s.parse::<usize>().map_err(|e| format!("{s}: {e}"));
    let (line, column) = (number(line)?, number(column)?);
    let text = std::fs::read_to_string(root.join(file)).map_err(|e| e.to_string())?;
    let start: usize = text
        .split_inclusive('\n')
        .take(line - 1)
        .map(str::len)
        .sum();
    let offset = start
        + text[start..]
            .chars()
            .take(column - 1)
            .map(char::len_utf8)
            .sum::<usize>();

    let servers = Servers::new(Lsp::default());
    let started = Instant::now();
    let client = servers
        .get(root, file)?
        .ok_or("no server for the file's language")?;
    println!("started in {:?}", started.elapsed());
    let wait = Duration::from_secs(10);
    let deadline = Instant::now() + Duration::from_secs(60);
    let definitions = loop {
        match client.definitions(file, &text, offset, wait) {
            Ok(found) if !found.is_empty() => break found,
            answer if Instant::now() > deadline => break answer?,
            _ => std::thread::sleep(Duration::from_millis(500)),
        }
    };
    println!("definitions after {:?}:", started.elapsed());
    for l in definitions {
        println!("  {}:{}:{}", l.path.display(), l.line + 1, l.column + 1);
    }
    println!("references:");
    for l in client.references(file, &text, offset, wait)? {
        println!("  {}:{}:{}", l.path.display(), l.line + 1, l.column + 1);
    }
    let hover = client.hover(file, &text, offset, wait)?;
    println!(
        "hover: {}",
        serde_json::to_string(&hover).map_err(|e| e.to_string())?
    );
    Ok(())
}
