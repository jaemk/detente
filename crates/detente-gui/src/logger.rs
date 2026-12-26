//! Writes what goes wrong in the app to the standard error, which is `serve.log` beside the socket
//! when a command started the app. Only what the app itself says, from warnings on, or from the
//! level `RUST_LOG` names.

use log::{LevelFilter, Log, Metadata, Record};

struct Stderr;

impl Log for Stderr {
    fn enabled(&self, of: &Metadata) -> bool {
        of.target().starts_with("detente")
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            // One that is closed is no reason to panic, as `eprintln!` would.
            let _ = std::io::Write::write_all(&mut std::io::stderr(), line(record).as_bytes());
        }
    }

    fn flush(&self) {}
}

fn line(record: &Record) -> String {
    let level = record.level().as_str().to_lowercase();
    // What others wrote, as a title, must not drive a terminal.
    let said = record.args().to_string().replace('\u{1b}', "\\u001b");
    format!("{level}: {said}\n")
}

pub(crate) fn init() {
    if log::set_logger(&Stderr).is_ok() {
        log::set_max_level(level(std::env::var("RUST_LOG").ok().as_deref()));
    }
}

fn level(asked: Option<&str>) -> LevelFilter {
    (asked.and_then(|level| level.trim().parse().ok())).unwrap_or(LevelFilter::Warn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_app_says_is_written() {
        let of = |target| Metadata::builder().target(target).build();
        assert!(Stderr.enabled(&of("detente_gui::lsp")));
        assert!(!Stderr.enabled(&of("gpui::window")));
        let said = Record::builder()
            .level(log::Level::Warn)
            .args(format_args!("no \u{1b}[2Jserver"))
            .build();
        assert_eq!(line(&said), "warn: no \\u001b[2Jserver\n");
        assert_eq!(level(None), LevelFilter::Warn);
        assert_eq!(level(Some("info")), LevelFilter::Info);
        assert_eq!(level(Some("detente=debug")), LevelFilter::Warn);
    }
}
