//! What the command line prints. A path, a title, and a name can hold the escapes a terminal acts
//! on, so control characters are written as JSON writes them.

use std::io::{ErrorKind, Write};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// `std::print`, for text of others.
macro_rules! print {
    ($($text:tt)*) => {
        $crate::say::out(&format!($($text)*))
    };
}

/// `std::println`, for text of others.
macro_rules! println {
    ($($text:tt)*) => {
        $crate::say::out(&(format!($($text)*) + "\n"))
    };
}

/// `std::eprintln`, for text of others.
macro_rules! eprintln {
    ($($text:tt)*) => {
        $crate::say::error(&(format!($($text)*) + "\n"))
    };
}

/// Writes `text` to stdout. A reader that has read enough (`| head`) is no error.
pub fn out(text: &str) {
    let mut out = std::io::stdout().lock();
    let written = (out.write_all(shown(text).as_bytes())).and_then(|()| out.flush());
    if let Err(why) = written
        && why.kind() != ErrorKind::BrokenPipe
    {
        eprintln!("error: could not write to stdout: {why}");
        std::process::exit(2);
    }
}

/// Writes `text` to stderr.
pub fn error(text: &str) {
    let _ = std::io::stderr().write_all(shown(text).as_bytes());
}

/// How long GitHub may take before it is said that it is waited for.
const SLOW: Duration = Duration::from_secs(2);

/// Runs `read`, which reads `what` from GitHub, and says so on stderr when that takes a while: a
/// slow answer would look like a command that hangs.
pub fn while_reading<T>(what: &str, read: impl FnOnce() -> T) -> T {
    let said = format!("reading {what} from GitHub...\n");
    let (reading, ended) = channel::<()>();
    std::thread::spawn(move || {
        if ended.recv_timeout(SLOW) == Err(RecvTimeoutError::Timeout) {
            error(&said);
        }
    });
    let answer = read();
    drop(reading);
    answer
}

/// `text` without what a terminal would act on. Line breaks and tabs stay, and what is escaped in
/// JSON still reads as the same JSON.
fn shown(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\r' if rest.peek() == Some(&'\n') => {}
            '\n' | '\t' => shown.push(c),
            c if c.is_control() => shown.push_str(&format!("\\u{:04x}", c as u32)),
            c => shown.push(c),
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_terminal_would_act_on_is_escaped() {
        let title = "a\u{1b}]0;b\u{7} \u{9b}2J\u{7f} c\rd";
        assert_eq!(
            shown(title),
            "a\\u001b]0;b\\u0007 \\u009b2J\\u007f c\\u000dd"
        );
        assert_eq!(shown("one\r\n\ttwo \u{e9}\n"), "one\n\ttwo \u{e9}\n");

        // JSON itself leaves some of them as they are.
        let json = serde_json::json!({ "title": title });
        let read: serde_json::Value = serde_json::from_str(&shown(&json.to_string())).unwrap();
        assert_eq!(read, json);
    }
}
