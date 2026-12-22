//! Prints a pull request as detente reads it from GitHub, and how long that took on standard
//! error: `cargo run --example pull -- OWNER/NAME#N`.

use detente_core::github;

fn main() -> Result<(), String> {
    let arg = std::env::args().nth(1).ok_or("usage: pull OWNER/NAME#N")?;
    let pull = github::parse_pull(&arg).ok_or(format!("{arg}: not a pull request"))?;
    let repository = pull.repository.ok_or("name the repository: OWNER/NAME#N")?;
    let mut client = github::Connection::new().client(&repository.host)?;
    let started = std::time::Instant::now();
    let pull = client.pull_request_in_stages(&repository, pull.number, &mut |_| {
        eprintln!("overview in {:?}", started.elapsed());
    })?;
    eprintln!("all of it in {:?}", started.elapsed());
    let json = serde_json::to_string_pretty(&pull).map_err(|e| e.to_string())?;
    println!("{json}");
    Ok(())
}
