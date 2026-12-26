//! The problems language servers report (NAVIGA-10): the shown file's in the editor, beside its
//! scrollbar, and in the status bar, the work tree's in the picker, and going from one to the
//! next. Those of a job's log are its lines that are errors and warnings.

use std::ops::Range;

use detente_core::lsp::Problem;
use detente_core::navigate::Location;
use gpui::base::input::{DiagnosticEntry, DiagnosticSeverity};
use gpui::component::input::{OverviewRulerDecoration, OverviewRulerLane, RopeExt};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, h_flex};
use gpui::{App, Context, Hsla, Window, div, prelude::*, rems};

use super::CodeView;
use crate::lsp::{plural, severity_color, severity_name, severity_rank};

/// The most of the view the text of the problem at the cursor takes, in rems: about four lines.
const PROBLEM_HEIGHT: f32 = 6.5;

/// The server's name for one of the editor's severities.
fn published(severity: DiagnosticSeverity) -> Option<lsp_types::DiagnosticSeverity> {
    Some(match severity {
        DiagnosticSeverity::Error => lsp_types::DiagnosticSeverity::ERROR,
        DiagnosticSeverity::Warning => lsp_types::DiagnosticSeverity::WARNING,
        DiagnosticSeverity::Info => lsp_types::DiagnosticSeverity::INFORMATION,
        DiagnosticSeverity::Hint => lsp_types::DiagnosticSeverity::HINT,
    })
}

impl CodeView {
    /// Gives the file's language server the shown text when it changed, and shows the
    /// diagnostics it last published for the file when they are new (NAVIGA-10).
    pub fn check_diagnostics(&mut self, cx: &mut Context<Self>) {
        let changed = self.read_server_state(cx);
        // A library's problems are not the user's, and its server has it once it is asked about
        // a symbol there.
        if self.unreadable.is_some() || self.outside().is_some() {
            return;
        }
        let path = self.shown.borrow().clone();
        let Some(root) = self.server_root(cx) else {
            // The server on the pull request was stopped, or reads a newer head.
            if self.diagnostics_shown.take().is_some() {
                self.lsp_synced = false;
                self.show_diagnostics(Vec::new(), cx);
            }
            return;
        };
        let Some(client) = crate::lsp::running(&root, &path, cx) else {
            if self.diagnostics_shown.take().is_some() {
                self.show_diagnostics(Vec::new(), cx);
            }
            // The next one is given the text once it runs.
            self.lsp_synced = false;
            if let Some((again, said)) = crate::lsp::revive(&root, &path, cx)
                && (again || changed)
            {
                self.status = said;
                cx.notify();
            }
            return;
        };
        // A server restarted elsewhere has not been given the file.
        if !self.lsp_synced || !client.is_open(&path) {
            self.lsp_synced = true;
            self.diagnostics_stale = true;
            let text = self.editor.read(cx).text().to_string();
            crate::lsp::give(client.clone(), path.clone(), text, cx);
        }
        let shown = Some((path.clone(), client.published()));
        if self.diagnostics_shown == shown && !self.diagnostics_stale {
            return;
        }
        let text = self.editor.read(cx).text().to_string();
        // Only diagnostics of this text: another view of the file may have given the server
        // its own, or this view's is still on its way.
        if !client.holds(&path, &text) {
            return;
        }
        self.diagnostics_shown = shown;
        self.diagnostics_stale = false;
        let found = client.diagnostics(&path, &text);
        self.show_diagnostics(found, cx);
    }

    pub(super) fn show_diagnostics(
        &mut self,
        found: Vec<lsp_types::Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        let count = |severity| {
            found
                .iter()
                .filter(|d| d.severity == Some(severity))
                .count()
        };
        self.problem_tally = (
            count(lsp_types::DiagnosticSeverity::ERROR),
            count(lsp_types::DiagnosticSeverity::WARNING),
        );
        let marks = self.problem_marks(&found, cx);
        self.decorations.problems.set(marks, cx);
        self.editor.update(cx, |state, cx| {
            let text = state.text().clone();
            if let Some(diagnostics) = state.diagnostics_mut() {
                diagnostics.reset(&text);
                diagnostics.extend(crate::lsp::for_editor(found, &text));
            }
            cx.notify();
        });
        cx.notify();
    }

    /// A mark beside the scrollbar for each of the errors and warnings `found`, the errors over
    /// the warnings of the same line.
    fn problem_marks(
        &self,
        found: &[lsp_types::Diagnostic],
        cx: &App,
    ) -> Vec<OverviewRulerDecoration> {
        let text = self.editor.read(cx).text();
        let mut marked: Vec<_> = found.iter().filter(|d| is_problem(d.severity)).collect();
        marked.sort_by_key(|d| std::cmp::Reverse(severity_rank(d.severity)));
        marked
            .into_iter()
            .map(|d| {
                // Its first line, which is where going to it goes.
                let at = text.position_to_offset(&d.range.start);
                OverviewRulerDecoration::new(at..at)
                    .with_lane(OverviewRulerLane::Right)
                    .with_color(severity_color(d.severity, cx))
            })
            .collect()
    }

    /// The bytes the marks of problems beside the scrollbar are at.
    pub fn problems_marked(&self, cx: &App) -> Vec<Range<usize>> {
        self.decorations.problems.get_ranges(cx)
    }

    /// The most severe diagnostic at the cursor.
    pub fn problem(&self, cx: &App) -> Option<DiagnosticEntry> {
        let editor = self.editor.read(cx);
        let cursor = editor.cursor();
        let at_cursor = (editor.diagnostics()?.iter())
            .filter(|d| d.range.contains(&cursor) || d.range.end == cursor);
        let mut problem = at_cursor
            .min_by_key(|d| severity_rank(published(d.severity)))
            .cloned()?;
        problem.diagnostic.message = crate::lsp::said(&problem);
        Some(problem)
    }

    /// The shown file's errors and warnings.
    pub fn problem_counts(&self, cx: &App) -> (usize, usize) {
        if let Some(counts) = self.log_counts() {
            return counts;
        }
        // The editor drops them on an edit, until the server publishes again.
        match self.editor.read(cx).diagnostics() {
            Some(shown) if !shown.is_empty() => self.problem_tally,
            _ => (0, 0),
        }
    }

    /// The problems of the job's log shown, else those the revision's language servers published,
    /// with what is wrong with one of the servers. Or why there are none.
    fn problems_here(&self, cx: &App) -> Result<(Vec<Problem>, Option<String>), String> {
        if let Some(problems) = self.log_problems(cx) {
            return match problems.is_empty() {
                true => Err("no problems".into()),
                false => Ok((problems, None)),
            };
        }
        let root = (self.server_root(cx)).ok_or(crate::lsp::NONE_READS)?;
        let problems = crate::lsp::problems(&root, cx)?;
        Ok((problems, crate::lsp::trouble(&root, cx)))
    }

    /// Lists the diagnostics the revision's language servers published in the picker, each
    /// with its severity and message (NAVIGA-10).
    pub fn show_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (problems, trouble) = match self.problems_here(cx) {
            Ok(found) => found,
            Err(why) => {
                self.status = why;
                cx.notify();
                return;
            }
        };
        let labels: Vec<String> = problems.iter().map(crate::lsp::problem_label).collect();
        let mut title = crate::lsp::problem_counts(&problems);
        if let Some(trouble) = trouble {
            title += &format!(" ({trouble})");
        }
        self.close_find();
        self.found_query.clear();
        let severities = problems.iter().map(|p| p.severity).collect();
        let places = problems.into_iter().map(|p| p.location).collect();
        self.list(places, Some(labels), cx);
        self.listed.severities = severities;
        window.focus(&self.picker, cx);
        self.status = title.clone();
        self.choices_title = title;
        cx.notify();
    }

    /// Goes to the next of the errors and warnings the revision's language servers published, by
    /// file and place, or to the previous one, and past the last to the first. With neither, to
    /// what else they published.
    pub fn step_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let problems = match self.problems_here(cx) {
            Ok((problems, _)) => problems,
            Err(why) => {
                self.status = why;
                cx.notify();
                return;
            }
        };
        let here = self.here(cx);
        let places: Vec<&Location> = worst(&problems).iter().map(|p| &p.location).collect();
        let Some(to) = step(&places, &here, forward) else {
            return;
        };
        let (at, of, to) = (to + 1, places.len(), places[to].clone());
        // A place in another file is one to come back from.
        let shown = match to.path == here.path {
            true => self.show(to, window, cx),
            false => {
                self.navigate(to.clone(), window, cx);
                self.location == to
            }
        };
        if shown {
            self.status = format!("problem {at} of {of}");
        }
        cx.notify();
    }

    /// The problem at the cursor, over the status bar. A long one scrolls. The one under the mouse is
    /// in a box of the editor's, and not here, where it would move the text as the mouse does.
    pub(super) fn problem_line(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let problem = self.problem(cx)?;
        let severity = published(problem.severity);
        let source = (problem.source.as_ref())
            .map(|source| format!(" ({source})"))
            .unwrap_or_default();
        // A popover sets paragraphs apart; here each is a line.
        let message = (problem.message.lines())
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let line = h_flex()
            .id("problem-line")
            .debug_selector(|| "problem-line".into())
            .flex_none()
            .max_h(rems(PROBLEM_HEIGHT))
            .overflow_y_scroll()
            .px_2()
            .py_1()
            .gap_2()
            .items_start()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_none()
                    .text_color(severity_color(severity, cx))
                    .child(severity_name(severity)),
            )
            .child(div().flex_1().min_w_0().child(format!("{message}{source}")));
        Some(line)
    }

    /// The shown file's errors and warnings in the status bar. A click lists the work tree's.
    pub(super) fn problems_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (errors, warnings) = self.problem_counts(cx);
        if errors + warnings == 0 {
            return None;
        }
        let theme = cx.theme();
        let count = |n: usize, what: &str, color: Hsla| {
            (n > 0).then(|| div().text_color(color).child(plural(n, what)))
        };
        let chip = h_flex()
            .id("problem-counts")
            .debug_selector(|| "problem-counts".into())
            .flex_none()
            .gap_3()
            .cursor_pointer()
            .hover(|d| d.opacity(0.8))
            .children(count(errors, "error", theme.danger))
            .children(count(warnings, "warning", theme.warning))
            .tooltip(|window, cx| {
                Tooltip::new("Show Problems")
                    .action(&crate::Problems, Some(crate::CODE_CONTEXT))
                    .build(window, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.show_problems(window, cx)));
        Some(chip)
    }
}

/// Whether a severity is an error or a warning, which are gone through and marked.
fn is_problem(severity: Option<lsp_types::DiagnosticSeverity>) -> bool {
    severity_rank(severity) <= severity_rank(Some(lsp_types::DiagnosticSeverity::WARNING))
}

/// The errors and warnings of `problems`, or with neither all of them.
fn worst(problems: &[Problem]) -> Vec<&Problem> {
    let found: Vec<&Problem> = (problems.iter())
        .filter(|p| is_problem(p.severity))
        .collect();
    match found.is_empty() {
        true => problems.iter().collect(),
        false => found,
    }
}

/// Which of `places`, in order, is the next one after `here`, or the last one before it, going
/// around at the ends.
fn step(places: &[&Location], here: &Location, forward: bool) -> Option<usize> {
    let last = places.len().checked_sub(1)?;
    Some(match forward {
        true => places.iter().position(|at| *at > here).unwrap_or(0),
        false => places.iter().rposition(|at| *at < here).unwrap_or(last),
    })
}
