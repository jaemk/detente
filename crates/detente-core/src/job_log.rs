//! The log of an Actions job as it is read here (REVIEW-2): what Actions marks a line with taken for
//! what it says, as GitHub's page does, and the lines that are errors, warnings, and titles.

use crate::results::{Tone, tone};

/// What a line of a log is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The title of a group of lines, as a step's command is.
    Title,
    Error,
    Warning,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobLog {
    pub text: String,
    /// The lines that are something, by row (from 0), in order.
    pub marks: Vec<(usize, Mark)>,
    /// The row of the first error the step that failed wrote, when one did.
    pub first_error: Option<usize>,
    /// The rows of the log as Actions has it that are not in `text`.
    left_out: Vec<usize>,
}

impl JobLog {
    /// `log` without its timestamps and terminal colors, as `Client::check_log` gives it.
    pub fn new(log: &str) -> JobLog {
        let mut read = JobLog::default();
        // The row of the first error Actions itself marks: a step ends at one when it fails.
        let mut failed = None;
        // Where the step it is of begins.
        let mut step = 0;
        let mut row = 0;
        for (at, line) in log.lines().enumerate() {
            let marked = line
                .strip_prefix("##[")
                .and_then(|rest| rest.split_once(']'));
            let (says, rest, mark) = match marked {
                Some(("endgroup", _)) => {
                    read.left_out.push(at);
                    continue;
                }
                Some(("group" | "section", title)) => ("", title, Some(Mark::Title)),
                Some(("error", rest)) => ("Error: ", rest, Some(Mark::Error)),
                Some(("warning", rest)) => ("Warning: ", rest, Some(Mark::Warning)),
                Some(("notice", rest)) => ("Notice: ", rest, None),
                Some(("debug", rest)) => ("Debug: ", rest, None),
                Some(("command", rest)) => ("", rest, None),
                _ => {
                    let mark = match tone(line) {
                        Some(Tone::Bad) => Some(Mark::Error),
                        Some(Tone::Warning) => Some(Mark::Warning),
                        _ => None,
                    };
                    ("", line.strip_prefix("[command]").unwrap_or(line), mark)
                }
            };
            read.text.extend([says, rest, "\n"]);
            read.marks.extend(mark.map(|mark| (row, mark)));
            if failed.is_none() {
                match marked {
                    Some(("error", _)) => failed = Some(row),
                    Some(("group", title)) if title.starts_with("Run ") => step = row,
                    _ => {}
                }
            }
            row += 1;
        }
        read.first_error = failed.and_then(|failed| {
            let in_step = |&&(row, mark): &&(usize, Mark)| {
                mark == Mark::Error && (step..=failed).contains(&row)
            };
            read.marks.iter().find(in_step).map(|(row, _)| *row)
        });
        read
    }

    /// The row of the first error at `row` or after it.
    pub fn error_from(&self, row: usize) -> Option<usize> {
        let mut marks = self.marks.iter();
        let found = marks.find(|(at, mark)| *at >= row && *mark == Mark::Error);
        found.map(|(at, _)| *at)
    }

    /// The row here of row `at` of the log as Actions has it: the next one's when it is left out.
    pub fn row_of(&self, at: usize) -> usize {
        at - self.left_out.partition_point(|out| *out < at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_reads_without_the_marks_of_actions() {
        let log = JobLog::new(
            "##[group]Run actions/checkout@v7\nwith:\n##[endgroup]\n\
             [command]/usr/bin/git version\nerror: none of this step\n\
             ##[group]Run cargo test\ncargo test\n##[endgroup]\n##[warning]old\n\
             warning: unused\ntest a ... ok\ntest b ... FAILED\n##[notice]so\n\
             ##[error]Process completed with exit code 101.\n##[group]Run rm\n##[endgroup]\n\
             ##[other]kept\n",
        );
        assert_eq!(
            log.text,
            "Run actions/checkout@v7\nwith:\n/usr/bin/git version\nerror: none of this step\n\
             Run cargo test\ncargo test\nWarning: old\nwarning: unused\ntest a ... ok\n\
             test b ... FAILED\nNotice: so\nError: Process completed with exit code 101.\n\
             Run rm\n##[other]kept\n"
        );
        use Mark::{Error, Title, Warning};
        let marks = [
            (0, Title),
            (3, Error),
            (4, Title),
            (6, Warning),
            (7, Warning),
            (9, Error),
            (11, Error),
            (12, Title),
        ];
        assert_eq!(log.marks, marks);
        // What failed in the step, over where Actions says that it did.
        assert_eq!(log.first_error, Some(9));
        // The second step's title, and a line left out.
        assert_eq!((log.row_of(0), log.row_of(5), log.row_of(7)), (0, 4, 6));
        let from = [0, 4, 11, 12].map(|row| log.error_from(row));
        assert_eq!(from, [Some(3), Some(9), Some(11), None]);
    }

    #[test]
    fn a_log_of_a_job_that_passed_has_no_first_error() {
        let log = JobLog::new("error: tried again\ntest result: ok. 3 passed\n");
        assert_eq!(log.marks, [(0, Mark::Error)]);
        assert_eq!(log.first_error, None);
        assert_eq!(JobLog::new(""), JobLog::default());
    }
}
