//! A Markdown file drawn in the editor's place (WORKSP-3): its links to files of the repository
//! open in the view, and its images are read from the work tree.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use detente_core::github::with_dark_pictures;
use detente_core::navigate::Location;
use detente_core::{markdown, pictures};
use gpui::base::input::RopeExt as _;
use gpui::base::text::CaretAffinity;
use gpui::component::ActiveTheme as _;
use gpui::component::input::Position;
use gpui::component::text::{TextView, TextViewState};
use gpui::{
    App, AppContext as _, Asset, Context, Entity, ImageAssetLoader, ImageCacheError, ImageSource,
    Pixels, RenderImage, Resource, Window, div, point, prelude::*, px,
};
use ropey::LineType;

use super::CodeView;
use super::place::Landing;

/// How wide its text is at most.
const WIDTH: f32 = 860.;
/// How far down it the line is that it is at: one above is cut off.
const TOP: Pixels = px(8.);

/// Reads a picture of the repository, by the root of that and the path in it.
enum PictureFile {}

impl Asset for PictureFile {
    /// With its size and time, for one that changes to be read again.
    type Source = (PathBuf, PathBuf, Option<(u64, SystemTime)>);
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        (root, path, _): Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let read = ImageAssetLoader::load(Resource::from(root.join(&path)), cx);
        async move {
            if let Err(why) = can_read(&root, &path) {
                log::info!("could not show the picture {}: {why}", path.display());
                return Err(ImageCacheError::Asset(why.into()));
            }
            read.await
        }
    }
}

/// The picture at `path` in the repository at `root`, once it is read.
fn picture_file(
    (root, path): &(PathBuf, PathBuf),
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    let meta = std::fs::metadata(root.join(path)).ok();
    let stamp = meta.and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    window.use_asset::<PictureFile>(&(root.clone(), path.clone(), stamp), cx)
}

/// Whether the picture at `path` in the repository at `root` can be read whole, else why not. A
/// symbolic link in it may lead to any file, and to what has no end.
fn can_read(root: &Path, path: &Path) -> Result<(), String> {
    let real = |path: &Path| path.canonicalize().map_err(|error| error.to_string());
    let file = real(&root.join(path))?;
    if !file.starts_with(real(root)?) {
        return Err("it is not in the repository".into());
    }
    let meta = file.metadata().map_err(|error| error.to_string())?;
    match (meta.is_file(), meta.len() <= crate::picture::LIMIT) {
        (true, true) => Ok(()),
        (false, _) => Err("it is not a file".into()),
        (true, false) => Err("it is too large".into()),
    }
}

/// Where the image `uri` of the Markdown file at `from` is, in its version for the theme: in the
/// work tree at `root` for one relative to the file, which shows nothing when it leads out of
/// there; on the web as in a comment, where only those on GitHub are read.
fn image(root: &Path, from: &Path, uri: &gpui::SharedUri) -> ImageSource {
    let (light, dark) = pictures::versions(uri);
    let find = |link: &str| match markdown::target(from, link) {
        Some((path, _)) => Ok((root.to_owned(), path)),
        None => Err(crate::web_pictures::source(&link.to_owned().into())),
    };
    match (find(light), find(dark)) {
        (Ok(light), Ok(dark)) => ImageSource::Custom(Arc::new(move |window, cx| {
            let shown = match cx.theme().mode.is_dark() {
                true => &dark,
                false => &light,
            };
            picture_file(shown, window, cx)
        })),
        (Ok(file), Err(_)) => {
            ImageSource::Custom(Arc::new(move |window, cx| picture_file(&file, window, cx)))
        }
        // What is on the web tells its versions apart itself.
        (Err(_), _) => crate::web_pictures::source(uri),
    }
}

/// A Markdown file as drawn.
pub struct Preview {
    text: Entity<TextViewState>,
    /// The byte of the file's text to scroll to once that text is parsed.
    reveal: Option<usize>,
    /// The byte scrolled to, to be put at the top once it is drawn, and since when: scrolling to
    /// it only brings it into view.
    top: Option<(usize, CaretAffinity, Instant)>,
}

/// How long after scrolling to a place it may still be put at the top.
const SETTLES: Duration = Duration::from_secs(1);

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
    /// (`TogglePreview`): where the preview was, once that was scrolled away from the cursor.
    pub fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.preview.take() {
            Some(preview) => {
                if let Some(line) = self.previewed_line(&preview, cx) {
                    let at = Position::new(line as u32, 0);
                    self.place(at, Landing::at_top(line), false, window, cx);
                }
            }
            None if self.has_preview() => {
                self.start_preview(cx);
                let (line, at) = self.cursor_line(cx);
                if line > 0 {
                    self.reveal(at, cx);
                }
            }
            None => self.status = "only a Markdown file has a preview".into(),
        }
        cx.notify();
    }

    /// The cursor's line, and the byte it starts at.
    fn cursor_line(&self, cx: &App) -> (usize, usize) {
        let editor = self.editor.read(cx);
        let line = editor.cursor_position().line as usize;
        (line, editor.text().line_start_offset(line))
    }

    /// The line of the text at the top of `preview`, unless what is drawn from the cursor's is in
    /// view.
    fn previewed_line(&self, preview: &Preview, cx: &App) -> Option<usize> {
        let shown = preview.text.read(cx);
        let view = shown.bounds();
        let (_, at) = self.cursor_line(cx);
        let cursor = shown.bounds_for_source_offset(at, CaretAffinity::Downstream);
        if cursor.is_some_and(|cursor| cursor.intersects(&view)) {
            return None;
        }
        let top = shown.source_offset_for_point(view.origin + point(px(1.), TOP))?;
        let text = self.editor.read(cx).text();
        Some(text.byte_to_line_idx(top.offset().min(text.len()), LineType::LF))
    }

    fn start_preview(&mut self, cx: &mut Context<Self>) {
        let source = with_dark_pictures(&self.editor.read(cx).text().to_string());
        let text = cx.new(|cx| TextViewState::markdown(&source, cx).hit_testable(true));
        cx.observe(&text, |view, _, cx| view.reveal_waiting(cx))
            .detach();
        self.preview = Some(Preview {
            text,
            reveal: None,
            top: None,
        });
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
        let drawn = shown.as_str();
        let before = shown.range_for_source(0..at).map_or(0, |range| range.end);
        let after = (shown.range_for_source(at..source.len())).map(|range| range.start);
        let line = source[at..].find('\n').map_or(source.len(), |end| at + end);
        // What HTML draws has no place in the source: it is after the text before it.
        let html = shown.range_for_source(at..line).is_none()
            && (drawn.get(before..after.unwrap_or(drawn.len())))
                .is_some_and(|between| !between.trim().is_empty());
        let (to, side) = match html {
            true => (Some(before), CaretAffinity::Upstream),
            false => (after, CaretAffinity::Downstream),
        };
        // With no text before it, it is at the start.
        let settles = !html || before > 0;
        preview.top = settles.then(|| (at, side, cx.background_executor().now()));
        cx.notify();
        if let Some(to) = to {
            // Refused only for a range outside the text, which this one came from.
            let _ = (preview.text).update(cx, |text, cx| text.reveal_range(to..to, cx));
        }
    }

    /// Puts the place scrolled to at the top, once it is drawn.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let Some((at, side, since)) = preview.top else {
            return;
        };
        let shown = preview.text.read(cx);
        let drawn = shown.bounds_for_source_offset(at, side);
        if let Some(drawn) = drawn {
            let top = shown.bounds().top();
            let by = match side {
                CaretAffinity::Downstream => drawn.top() - top - TOP,
                CaretAffinity::Upstream => drawn.bottom() - top,
            };
            shown.list_state().scroll_by(by);
            preview.text.update(cx, |_, cx| cx.notify());
        }
        if drawn.is_some() || cx.background_executor().now() > since + SETTLES {
            preview.top = None;
        }
        cx.notify();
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

    /// Goes to `to`, a section of the shown file, which stays drawn when it is.
    pub(super) fn go_to_section(
        &mut self,
        to: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drawn = self.preview.take();
        self.navigate(to, window, cx);
        if drawn.is_some() {
            self.preview = drawn;
            let (_, at) = self.cursor_line(cx);
            self.reveal(at, cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if preview.top.is_some() {
            cx.on_next_frame(window, |view, _, cx| view.settle(cx));
        }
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
    use std::path::{Path, PathBuf};

    use gpui::{Context, TestAppContext, VisualTestContext, Window, div, img, prelude::*};

    use super::{can_read, image, line_of};

    /// Draws `pic.svg` of a repository, in a box of its size.
    struct Drawn(PathBuf);

    impl Render for Drawn {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let source = image(&self.0, Path::new("README.md"), &"pic.svg".into());
            let of_its_size = div()
                .flex_none()
                .debug_selector(|| "picture".into())
                .child(img(source));
            div().size_full().flex().items_start().child(of_its_size)
        }
    }

    #[gpui::test]
    fn a_picture_that_changes_is_read_again(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let write = |width: u32| {
            let size = format!("width=\"{width}\" height=\"40\"");
            let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {size}></svg>\n");
            std::fs::write(dir.path().join("pic.svg"), svg).unwrap();
        };
        write(40);
        cx.update(crate::init);
        let root = dir.path().to_owned();
        let window = cx.add_window(|_, _| Drawn(root));
        let vcx = VisualTestContext::from_window(window.into(), cx).into_mut();
        // How many times as wide as high it is drawn.
        let mut shape = || {
            // Read once it is drawn, and then drawn.
            for _ in 0..2 {
                vcx.update(|window, _| window.refresh());
                vcx.run_until_parked();
            }
            let size = vcx.debug_bounds("picture").unwrap().size;
            size.width / size.height
        };
        assert_eq!(shape(), 1.);
        write(120);
        assert_eq!(shape(), 3.);
    }

    #[test]
    fn pictures_are_read_from_the_repository_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(dir.path().join("out.png"), "p").unwrap();
        std::fs::write(root.join("docs/a.png"), "p").unwrap();
        let large = std::fs::File::create(root.join("large.png")).unwrap();
        large.set_len(crate::picture::LIMIT + 1).unwrap();
        let link = |to: &str, name: &str| std::os::unix::fs::symlink(to, root.join(name)).unwrap();
        link("docs/a.png", "in.png");
        link("../out.png", "out.png");
        link("/dev/zero", "endless.png");
        link("docs", "folder.png");

        let read = |path: &str| can_read(&root, Path::new(path));
        assert_eq!(read("docs/a.png"), Ok(()));
        assert_eq!(read("in.png"), Ok(()));
        let outside = Err("it is not in the repository".to_owned());
        assert_eq!(read("out.png"), outside);
        assert_eq!(read("endless.png"), outside);
        assert_eq!(read("folder.png"), Err("it is not a file".into()));
        assert_eq!(read("large.png"), Err("it is too large".into()));
        assert!(read("missing.png").is_err());
    }

    #[test]
    fn anchors_of_code_name_lines() {
        assert_eq!(line_of("L12"), Some(11));
        assert_eq!(line_of("L3-L9"), Some(2));
        assert_eq!(line_of("L0"), None);
        assert_eq!(line_of("top"), None);
    }
}
