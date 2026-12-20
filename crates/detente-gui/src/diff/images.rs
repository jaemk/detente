//! A binary file that is an image, shown in a diff as its old version beside its new one
//! (REVIEW-4).

use std::path::Path;

use detente_core::diff::{Changed, Status};
use detente_core::git::Repo;
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{AnyElement, App, Context, ImageFormat, Window, div, prelude::*};

use super::DiffView;
use crate::picture::{self, Picture};

const TOO_LARGE: &str = "This image is over 20 MB, so it is not shown.";

/// One version of the shown image.
pub enum ImageSide {
    Drawn(Picture),
    /// Why it is not drawn.
    Not(String),
}

/// The shown image's versions; `None` for the side it is not on.
pub struct Images {
    path: std::path::PathBuf,
    pub old: Option<ImageSide>,
    pub new: Option<ImageSide>,
}

impl Images {
    fn release(self, cx: &mut App) {
        for side in [self.old, self.new].into_iter().flatten() {
            if let ImageSide::Drawn(picture) = side {
                picture.release(cx);
            }
        }
    }
}

/// A version as read: its format and bytes, or why it is not drawn.
type Bytes = Result<(ImageFormat, Vec<u8>), String>;

/// Reads `path` at `rev` (the work tree when `None`). With `filtered`, `rev` is read as a
/// checkout would write it, to compare with the work tree.
fn read(repo: &Repo, rev: Option<&str>, path: &Path, filtered: bool) -> Bytes {
    let format = picture::format_of(path).ok_or("Binary file, diff not shown")?;
    if repo
        .size(rev, path)
        .is_some_and(|size| size > picture::LIMIT)
    {
        return Err(TOO_LARGE.into());
    }
    let bytes = match rev {
        Some(rev) if filtered => repo.read_checked_out_bytes(rev, path),
        _ => repo.read_bytes(rev, path),
    }
    .map_err(|error| error.to_string())?;
    // A filter can make more of a small blob, e.g. Git LFS.
    if bytes.len() as u64 > picture::LIMIT {
        return Err(TOO_LARGE.into());
    }
    Ok((format, bytes))
}

/// Whether `file` is shown as images.
pub(super) fn is_image(file: &Changed) -> bool {
    file.binary && picture::format_of(&file.path).is_some()
}

impl DiffView {
    /// The shown file's versions, when it is an image.
    pub fn images(&self) -> Option<&Images> {
        self.images
            .as_ref()
            .filter(|images| images.path == self.path())
    }

    /// Frees the pictures shown.
    pub(super) fn release_images(&mut self, cx: &mut App) {
        if let Some(images) = self.images.take() {
            images.release(cx);
        }
    }

    /// Reads the shown file's versions off the UI thread when it is an image; only the shown
    /// file's are kept.
    pub(super) fn load_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A later call replaces a read still running.
        self.images_read += 1;
        // Among all the files an image is named, not drawn.
        let file = (self.files.get(self.selected)).filter(|f| self.all.is_none() && is_image(f));
        let Some(file) = file.cloned() else {
            self.release_images(cx);
            return;
        };
        // The same file keeps its pictures until the new ones are read.
        if self.images().is_none() {
            self.release_images(cx);
        }
        let wanted = self.images_read;
        let (repo, base, rev) = (self.repo.clone(), self.base.clone(), self.rev.clone());
        let sides = cx.background_spawn(async move {
            let old = (file.status != Status::Added).then(|| {
                let path = file.from.as_deref().unwrap_or(&file.path);
                read(&repo, Some(&base), path, rev.is_none())
            });
            let new = (file.status != Status::Deleted)
                .then(|| read(&repo, rev.as_deref(), &file.path, false));
            (file.path, old, new)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (path, old, new) = sides.await;
            let _ = this.update(cx, |this, cx| {
                if this.images_read != wanted {
                    return;
                }
                let mut side = |read: Option<Bytes>| {
                    read.map(|read| match read {
                        Ok((format, bytes)) => ImageSide::Drawn(Picture::new(format, bytes, cx)),
                        Err(why) => ImageSide::Not(why),
                    })
                };
                // Made before the old ones are released, so a side that did not change keeps
                // its decoded form.
                let images = Images {
                    path,
                    old: side(old),
                    new: side(new),
                };
                this.release_images(cx);
                this.images = Some(images);
                cx.notify();
            });
        })
        .detach();
    }

    /// The old version beside the new one; one side alone says it was added or deleted.
    pub(super) fn draw_images(
        &self,
        images: &Images,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let both = images.old.is_some() && images.new.is_some();
        let (before, after) = match both {
            true => ("Before", "After"),
            false => ("Deleted", "Added"),
        };
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let mut column = |side: &Option<ImageSide>, label: &'static str, id: &'static str| {
            side.as_ref().map(|side| {
                let shown = match side {
                    ImageSide::Drawn(picture) => picture.draw(window, cx),
                    ImageSide::Not(why) => v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .text_color(muted)
                        .child(why.clone())
                        .into_any_element(),
                };
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .debug_selector(move || id.into())
                    .child(div().pt_2().text_xs().text_color(muted).child(label))
                    .child(v_flex().flex_1().min_h_0().w_full().child(shown))
            })
        };
        let old = column(&images.old, before, "image-old");
        let new = column(&images.new, after, "image-new");
        h_flex()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .children(old)
            .children(new.map(|new| new.when(both, |d| d.border_l_1().border_color(border))))
            .into_any_element()
    }
}
