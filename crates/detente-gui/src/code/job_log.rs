//! The marks of a job's log (REVIEW-2): its errors, warnings, and titles filled across the editor,
//! and the first two gone through and listed as a file's problems are.

use std::cell::RefCell;
use std::rc::Rc;

use detente_core::job_log::Mark;
use detente_core::lsp::Problem;
use detente_core::navigate::Location;
use gpui::component::ActiveTheme;
use gpui::component::input::{
    LineDecoration, LineDecorationProvider, OverviewRulerDecoration, OverviewRulerLane, RopeExt,
};
use gpui::{App, Context};
use lsp_types::DiagnosticSeverity;

use super::CodeView;

/// The rows marked, in order.
#[derive(Default)]
pub(super) struct Marked(RefCell<Vec<(usize, Mark)>>);

impl LineDecorationProvider for Marked {
    fn line_decorations(&self, rows: std::ops::Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let theme = cx.theme();
        let marks = self.0.borrow();
        let first = marks.partition_point(|(row, _)| *row < rows.start);
        (marks[first..].iter())
            .take_while(|(row, _)| *row < rows.end)
            .map(|(row, mark)| {
                LineDecoration::new(*row).with_background(match mark {
                    Mark::Title => theme.muted,
                    Mark::Error => crate::chrome::tint(theme.danger, 0.15),
                    Mark::Warning => crate::chrome::tint(theme.warning, 0.12),
                })
            })
            .collect()
    }
}

fn severity(mark: Mark) -> Option<DiagnosticSeverity> {
    match mark {
        Mark::Error => Some(DiagnosticSeverity::ERROR),
        Mark::Warning => Some(DiagnosticSeverity::WARNING),
        Mark::Title => None,
    }
}

impl CodeView {
    /// Marks the lines of the job's log shown.
    pub(crate) fn mark_log(&mut self, marks: Vec<(usize, Mark)>, cx: &mut Context<Self>) {
        let marked = match &self.log {
            Some(marked) => marked.clone(),
            None => {
                let marked = Rc::new(Marked::default());
                self.editor.update(cx, |state, cx| {
                    state.create_line_decorations_collection(marked.clone(), cx);
                });
                self.log = Some(marked.clone());
                marked
            }
        };
        let text = self.editor.read(cx).text();
        let mut ruled: Vec<_> = marks.iter().filter(|m| severity(m.1).is_some()).collect();
        // The errors are drawn over the warnings.
        ruled.sort_by_key(|(_, mark)| *mark == Mark::Error);
        let ruler = (ruled.into_iter())
            .map(|(row, mark)| {
                let at = text.line_start_offset(*row);
                OverviewRulerDecoration::new(at..at)
                    .with_lane(OverviewRulerLane::Right)
                    .with_color(crate::lsp::severity_color(severity(*mark), cx))
            })
            .collect();
        *marked.0.borrow_mut() = marks;
        self.decorations.problems.set(ruler, cx);
        cx.notify();
    }

    /// The errors and warnings of the job's log shown, when one is.
    pub(super) fn log_problems(&self, cx: &App) -> Option<Vec<Problem>> {
        let marked = self.log.as_ref()?;
        let text = self.editor.read(cx).text();
        let marks = marked.0.borrow();
        let problems = marks.iter().filter_map(|(row, mark)| {
            let severity = Some(severity(*mark)?);
            let line = text.slice_line(*row).to_string();
            // Its severity is said beside it.
            let said = line.trim();
            let message = ["Error: ", "error: ", "Warning: ", "warning: "]
                .iter()
                .find_map(|start| said.strip_prefix(start))
                .unwrap_or(said);
            Some(Problem {
                location: Location {
                    path: self.location.path.clone(),
                    line: *row,
                    column: 0,
                },
                severity,
                message: message.to_owned(),
                source: None,
            })
        });
        Some(problems.collect())
    }

    /// How many errors and warnings the job's log shown has, when one is.
    pub(super) fn log_counts(&self) -> Option<(usize, usize)> {
        let marks = self.log.as_ref()?.0.borrow();
        let count = |of| marks.iter().filter(|(_, mark)| *mark == of).count();
        Some((count(Mark::Error), count(Mark::Warning)))
    }
}
