//! A Markdown file drawn in the editor's place (WORKSP-3): its links to files of the repository
//! open in the view, and its images are read from the work tree.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use detente_core::github::with_dark_pictures;
use detente_core::navigate::Location;
use detente_core::{markdown, pictures};
use gpui::base::input::RopeExt as _;
use gpui::component::ActiveTheme as _;
use gpui::component::text::{TextView, TextViewState};
use gpui::{
    AppContext as _, Context, Entity, ImageSource, ImgResourceLoader, Resource, Window, div,
    prelude::*, px,
};

use super::CodeView;

/// How wide its text is at most.
const WIDTH: f32 = 860.;

/// Where the image `uri` of the Markdown file at `from` is, in its version for the theme: in the
/// work tree at `root` for one relative to the file, which shows nothing when it leads out of
/// there; on the web as in a comment, where only those on GitHub are read.
fn image(root: &Path, from: &Path, uri: &gpui::SharedUri) -> ImageSource {
    let (light, dark) = pictures::versions(uri);
    let find = |link: &str| match markdown::target(from, link) {
        Some((path, _)) => Ok(Resource::from(root.join(path))),
        None => Err(crate::web_pictures::source(&link.to_owned().into())),
    };
    match (find(light), find(dark)) {
        (Ok(light), Ok(dark)) => ImageSource::Custom(Arc::new(move |window, cx| {
            let shown = match cx.theme().mode.is_dark() {
                true => &dark,
                false => &light,
            };
            window.use_asset::<ImgResourceLoader>(shown, cx)
        })),
        (Ok(file), Err(_)) => ImageSource::Resource(file),
        // What is on the web tells its versions apart itself.
        (Err(_), _) => crate::web_pictures::source(uri),
    }
}

/// A Markdown file as drawn.
pub struct Preview {
    text: Entity<TextViewState>,
    /// The byte of the file's text to scroll to once that text is parsed.
    reveal: Option<usize>,
}

impl CodeView {
    /// Whether the shown file is Markdown, which can be drawn.
    pub fn has_preview(&self) -> bool {
        self.unreadable.is_none() && !self.scratch && markdown::is_markdown(&self.location.path)
    }

    /// Whether the shown file is drawn, not its text.
    pub fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    /// The drawn text, while the file is drawn.
    pub fn preview(&self) -> Option<&Entity<TextViewState>> {
        self.preview.as_ref().map(|preview| &preview.text)
    }

    /// Draws the shown Markdown file at the cursor's line, or shows its text again
    /// (`TogglePreview`).
    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.take().is_none() {
            match self.has_preview() {
                true => {
                    self.start_preview(cx);
                    let editor = self.editor.read(cx);
                    let line = editor.cursor_position().line as usize;
                    let at = editor.text().line_start_offset(line);
                    if line > 0 {
                        self.reveal(at, cx);
                    }
                }
                false => self.status = "only a Markdown file has a preview".into(),
            }
        }
        cx.notify();
    }

    fn start_preview(&mut self, cx: &mut Context<Self>) {
        let source = with_dark_pictures(&self.editor.read(cx).text().to_string());
        let text = cx.new(|cx| TextViewState::markdown(&source, cx));
        cx.observe(&text, |view, _, cx| view.reveal_waiting(cx))
            .detach();
        self.preview = Some(Preview { text, reveal: None });
    }

    /// Scrolls the preview to what is drawn from byte `at` of the file's text, or after it.
    fn reveal(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(preview) = &mut self.preview {
            preview.reveal = Some(at);
            self.reveal_waiting(cx);
        }
    }

    /// Carries out a scroll asked for before the text it is in was parsed.
    fn reveal_waiting(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let Some(at) = preview.reveal else { return };
        let source = with_dark_pictures(&self.editor.read(cx).text().to_string());
        let shown = preview.text.read(cx).rendered_text();
        if shown.source() != source {
            return;
        }
        preview.reveal = None;
        if let Some(range) = shown.range_for_source(at..source.len()) {
            // Refused only for a range outside the text, which this one came from.
            let _ = (preview.text).update(cx, |text, cx| {
                text.reveal_range(range.start..range.start, cx)
            });
        }
    }

    /// Has the preview, when there is one, drawn from the text as it is now.
    pub(super) fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = &self.preview {
            let text = with_dark_pictures(&self.editor.read(cx).text().to_string());
            (preview.text).update(cx, |state, cx| state.set_text(&text, cx));
        }
    }

    /// Goes on with the preview as `to` is shown, in another file when `other`: going to a line
    /// shows the text, as does a file with no preview.
    pub(super) fn preview_goes_to(&mut self, to: &Location, other: bool, cx: &mut Context<Self>) {
        if self.preview.is_none() {
            return;
        }
        if to.line > 0 || !markdown::is_markdown(&to.path) {
            self.preview = None;
        } else if other {
            self.start_preview(cx);
        }
    }

    /// Follows a link of the preview to a file of the repository, or a heading.
    pub fn follow_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let from = self.location.path.clone();
        let Some((path, anchor)) = markdown::target(&from, link) else {
            self.status = format!("not opened: {link}");
            return;
        };
        if path != from {
            let line = (anchor.as_deref())
                .filter(|_| !markdown::is_markdown(&path))
                .and_then(line_of)
                .unwrap_or(0);
            let path = match self.is_folder(&path) {
                true => path.join("README.md"),
                false => path,
            };
            let to = Location {
                path: path.clone(),
                line,
                column: 0,
            };
            self.navigate(to, window, cx);
            if self.location.path != path {
                return;
            }
        }
        if let Some(anchor) = anchor.filter(|_| self.preview.is_some()) {
            let text = self.editor.read(cx).text().to_string();
            match markdown::heading(&text, &anchor) {
                Some(range) => self.reveal(range.start, cx),
                None => self.status = format!("no heading #{anchor}"),
            }
        }
    }

    fn is_folder(&self, path: &Path) -> bool {
        self.rev.is_none() && self.repo.root().join(path).is_dir()
    }

    pub(super) fn draw_preview(
        &self,
        preview: &Preview,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let view = cx.entity().downgrade();
        let (root, from): (PathBuf, PathBuf) =
            (self.repo.root().to_path_buf(), self.location.path.clone());
        let text = crate::markdown::styled(TextView::new(&preview.text))
            .scrollable(true)
            .selectable(true)
            .image_source(move |uri| image(&root, &from, uri))
            .on_link_click(move |link, event, window, cx| {
                if !crate::chrome::clicked(event) {
                    return;
                }
                match crate::chrome::link_target(link, None) {
                    Some(page) => crate::markdown::open(page, event, window, cx),
                    None => {
                        let _ = view.update(cx, |view, cx| view.follow_link(link, window, cx));
                    }
                }
            });
        div()
            .debug_selector(|| "preview".into())
            .track_focus(&gpui::Focusable::focus_handle(self.editor.read(cx), cx))
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .justify_center()
            .text_color(cx.theme().foreground)
            .child(div().size_full().max_w(px(WIDTH)).px_6().py_3().child(text))
            .into_any_element()
    }
}

/// The line, from 0, that the anchor of a link to code names, as `L12` or `L12-L20`.
fn line_of(anchor: &str) -> Option<usize> {
    let line = anchor.strip_prefix('L')?.split('-').next()?;
    line.parse::<usize>().ok()?.checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::line_of;

    #[test]
    fn anchors_of_code_name_lines() {
        assert_eq!(line_of("L12"), Some(11));
        assert_eq!(line_of("L3-L9"), Some(2));
        assert_eq!(line_of("L0"), None);
        assert_eq!(line_of("top"), None);
    }
}
