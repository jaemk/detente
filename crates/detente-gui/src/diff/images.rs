//! A binary file that is an image, shown in a diff as its two versions (REVIEW-4): side by
//! side, or one over the other to swipe between them or blend them.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use detente_core::diff::{Changed, Status};
use detente_core::git::Repo;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, Bounds, Context, Corners, ImageFormat, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, RenderImage, Size, Window, canvas, div, fill, point, prelude::*,
    px, size,
};

use super::DiffView;
use crate::picture::{self, Picture};

const TOO_LARGE: &str = "This image is over 20 MB, so it is not shown.";

/// The images kept with every file in one scroll; past it, those furthest from the view go.
const KEPT: usize = 12;

/// The height an image has among all the files.
pub(super) const CARD: Pixels = px(360.);

/// How an image's two versions are compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImageMode {
    /// The old one beside the new one.
    #[default]
    Sides,
    /// The old one left of a line that is dragged, the new one right of it.
    Swipe,
    /// The new one over the old one, as opaque as it is dragged to.
    Blend,
}

impl ImageMode {
    const ALL: [ImageMode; 3] = [ImageMode::Sides, ImageMode::Swipe, ImageMode::Blend];

    fn label(self) -> &'static str {
        match self {
            ImageMode::Sides => "Side by side",
            ImageMode::Swipe => "Swipe",
            ImageMode::Blend => "Onion skin",
        }
    }
}

/// How images are compared, in every diff, until the app closes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageCompare {
    pub mode: ImageMode,
    /// How far across the images the line is, or how opaque the new one is: 0 to 1.
    pub at: f32,
}

impl gpui::Global for ImageCompare {}

impl ImageCompare {
    pub fn of(cx: &App) -> Self {
        let start = ImageCompare {
            mode: ImageMode::Sides,
            at: 0.5,
        };
        cx.try_global().copied().unwrap_or(start)
    }

    fn set(change: impl FnOnce(&mut Self), cx: &mut App) {
        let mut compare = Self::of(cx);
        change(&mut compare);
        cx.set_global(compare);
        cx.refresh_windows();
    }

    /// Compares images the next way.
    pub fn next(cx: &mut App) {
        Self::set(
            |compare| {
                let modes = ImageMode::ALL;
                let at = modes.iter().position(|mode| *mode == compare.mode);
                compare.mode = modes[at.map_or(0, |at| (at + 1) % modes.len())];
            },
            cx,
        );
    }
}

/// One version of an image.
pub enum ImageSide {
    Drawn(Picture),
    /// Why it is not drawn.
    Not(String),
}

/// An image's versions; `None` for the side it is not on.
pub struct Images {
    pub old: Option<ImageSide>,
    pub new: Option<ImageSide>,
    /// Where they were last drawn one over the other.
    over: Rc<Cell<Bounds<Pixels>>>,
}

impl Images {
    fn release(self, cx: &mut App) {
        for side in [self.old, self.new].into_iter().flatten() {
            if let ImageSide::Drawn(picture) = side {
                picture.release(cx);
            }
        }
    }

    /// Both versions, when both are drawn.
    fn both(&self) -> Option<(&Picture, &Picture)> {
        match (&self.old, &self.new) {
            (Some(ImageSide::Drawn(old)), Some(ImageSide::Drawn(new))) => Some((old, new)),
            _ => None,
        }
    }
}

/// The images a [`DiffView`] has read, by path: the shown file's, or with every file in one
/// scroll those near the view.
#[derive(Default)]
pub(super) struct Pictures {
    kept: HashMap<PathBuf, Images>,
    /// The files being read, and which read it is: a late one is dropped.
    asked: HashMap<PathBuf, u64>,
    reads: u64,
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

/// Where versions `old` and `new` pixels large go in `space`, one over the other: at one scale,
/// that fits both and enlarges neither, from the same corner, and centered together.
fn over(
    space: Bounds<Pixels>,
    old: (i32, i32),
    new: (i32, i32),
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let large = (old.0.max(new.0) as f32, old.1.max(new.1) as f32);
    let scale = (space.size.width / px(large.0.max(1.)))
        .min(space.size.height / px(large.1.max(1.)))
        .clamp(0., 1.);
    let scaled = |w: f32, h: f32| size(px(w * scale), px(h * scale));
    let all = scaled(large.0, large.1);
    let corner = space.origin
        + point(
            (space.size.width - all.width) / 2.,
            (space.size.height - all.height) / 2.,
        );
    let at = |(w, h): (i32, i32)| Bounds::new(corner, scaled(w as f32, h as f32));
    (at(old), at(new))
}

impl DiffView {
    /// The shown file's versions, when it is an image.
    pub fn images(&self) -> Option<&Images> {
        self.pictures.kept.get(self.path())
    }

    /// How many files' images are kept.
    pub fn images_kept(&self) -> usize {
        self.pictures.kept.len()
    }

    /// Frees the images read, but those `keep` picks.
    pub(super) fn release_images(&mut self, keep: impl Fn(&Path) -> bool, cx: &mut App) {
        self.pictures.asked.retain(|path, _| keep(path));
        let gone: Vec<Images> = (self.pictures.kept)
            .extract_if(|path, _| !keep(path))
            .map(|(_, images)| images)
            .collect();
        for images in gone {
            images.release(cx);
        }
    }

    /// Reads the shown file's versions when it is an image. With one file shown, only its are
    /// kept.
    pub(super) fn load_images(&mut self, cx: &mut Context<Self>) {
        if self.all.is_none() {
            let shown = self.path().to_path_buf();
            self.release_images(|path| path == shown, cx);
        }
        if let Some(file) = (self.files.get(self.selected)).filter(|f| is_image(f)) {
            self.read_images(file.clone(), cx);
        }
    }

    /// Reads the shown file's versions, among all the files, unless they are or are being.
    pub(super) fn want_images(&mut self, cx: &mut Context<Self>) {
        let path = self.path();
        if self.images().is_none() && !self.pictures.asked.contains_key(path) {
            self.load_images(cx);
        }
    }

    /// Reads the versions of `file`, which changed, again when they were read.
    pub(super) fn images_changed(&mut self, file: &Changed, cx: &mut Context<Self>) {
        let pictures = &self.pictures;
        let had = pictures.kept.contains_key(&file.path) || pictures.asked.contains_key(&file.path);
        if had && is_image(file) {
            self.read_images(file.clone(), cx);
        }
    }

    /// Reads the versions of `file` off the UI thread. Those read before are kept until then.
    fn read_images(&mut self, file: Changed, cx: &mut Context<Self>) {
        // A later call replaces a read still running.
        self.pictures.reads += 1;
        let wanted = self.pictures.reads;
        self.pictures.asked.insert(file.path.clone(), wanted);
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
        cx.spawn(async move |this, cx| {
            let (path, old, new) = sides.await;
            let _ = this.update(cx, |this, cx| {
                if this.pictures.asked.get(&path) != Some(&wanted) {
                    return;
                }
                this.pictures.asked.remove(&path);
                let mut side = |read: Option<Bytes>| {
                    read.map(|read| match read {
                        Ok((format, bytes)) => ImageSide::Drawn(Picture::new(format, bytes, cx)),
                        Err(why) => ImageSide::Not(why),
                    })
                };
                // Made before the old ones are released, so a side that did not change keeps
                // its decoded form.
                let images = Images {
                    old: side(old),
                    new: side(new),
                    over: Default::default(),
                };
                if let Some(before) = this.pictures.kept.insert(path, images) {
                    before.release(cx);
                }
                this.drop_far_images(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Frees the images of the files furthest from the top of the view past [`KEPT`].
    fn drop_far_images(&mut self, cx: &mut App) {
        while self.pictures.kept.len() > KEPT {
            let far = (self.pictures.kept.keys())
                .max_by_key(|path| self.distance(path))
                .cloned();
            self.release_images(|path| Some(path) != far.as_deref(), cx);
        }
    }

    /// An image's two versions, with how they are compared over them; one side alone says it was
    /// added or deleted.
    pub(super) fn draw_images(
        &self,
        images: &Images,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let compare = ImageCompare::of(cx);
        let Some((old, new)) = images.both() else {
            return beside(images, window, cx);
        };
        let modes = h_flex()
            .flex_none()
            .justify_center()
            .gap_1()
            .pt_2()
            .children(ImageMode::ALL.into_iter().enumerate().map(|(i, mode)| {
                Button::new(("image-mode", i))
                    .debug_selector(move || format!("image-mode-{i}"))
                    .ghost()
                    .xsmall()
                    .label(mode.label())
                    .selected(mode == compare.mode)
                    .on_click(move |_, _, cx| ImageCompare::set(|c| c.mode = mode, cx))
            }));
        let decoded = match compare.mode {
            ImageMode::Sides => None,
            // One that does not decode says so beside the other.
            _ => old.decoded(window, cx).zip(new.decoded(window, cx)),
        };
        let shown = match decoded {
            None => beside(images, window, cx),
            Some(both) => {
                let captions = (old.caption(), new.caption());
                draw_over(both, captions, compare, images.over.clone(), cx)
            }
        };
        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .child(modes)
            .child(shown)
            .into_any_element()
    }
}

/// The old version beside the new one.
fn beside(images: &Images, window: &mut Window, cx: &mut App) -> AnyElement {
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
        .size_full()
        .flex_1()
        .min_h_0()
        .items_stretch()
        .children(old)
        .children(new.map(|new| new.when(both, |d| d.border_l_1().border_color(border))))
        .into_any_element()
}

/// The new version over the old one, compared as dragging across them says. `place` is told
/// where they are.
fn draw_over(
    (old, new): (Arc<RenderImage>, Arc<RenderImage>),
    captions: (String, String),
    compare: ImageCompare,
    place: Rc<Cell<Bounds<Pixels>>>,
    cx: &App,
) -> AnyElement {
    let (muted, line) = (cx.theme().muted_foreground, cx.theme().primary);
    let sizes = [&old, &new].map(|image| {
        let size = image.size(0);
        (size.width.0, size.height.0)
    });
    let swipe = compare.mode == ImageMode::Swipe;
    let at = compare.at;
    let paint = move |image: Arc<RenderImage>, clip: Bounds<Pixels>, to, window: &mut Window| {
        let _ = window.paint_image(clip, to, Corners::default(), image, 0, false);
    };
    let below = {
        let place = place.clone();
        canvas(
            |_, _, _| (),
            move |space, _, window, _| {
                let (old_at, new_at) = over(space, sizes[0], sizes[1]);
                let all = old_at.union(&new_at);
                place.set(all);
                // Transparent parts of the new one show nothing of the old one at the end.
                if !swipe && at < 1. {
                    paint(old, old_at, old_at, window);
                } else if swipe {
                    let left = Size::new(all.size.width * at, all.size.height);
                    paint(old, Bounds::new(all.origin, left), old_at, window);
                }
            },
        )
        .absolute()
        .size_full()
    };
    let above = canvas(
        |_, _, _| (),
        move |space, _, window, _| {
            let (old_at, new_at) = over(space, sizes[0], sizes[1]);
            if !swipe {
                return paint(new, new_at, new_at, window);
            }
            let all = old_at.union(&new_at);
            let x = all.origin.x + all.size.width * at;
            let right = Size::new(all.size.width * (1. - at), all.size.height);
            paint(
                new,
                Bounds::new(point(x, all.origin.y), right),
                new_at,
                window,
            );
            let bar = Bounds::new(
                point(x - px(1.), all.origin.y),
                size(px(2.), all.size.height),
            );
            window.paint_quad(fill(bar, line));
        },
    )
    .absolute()
    .size_full();
    let drag = move |to: Point<Pixels>, cx: &mut App| {
        let all = place.get();
        if all.size.width > px(0.) {
            let at = ((to.x - all.origin.x) / all.size.width).clamp(0., 1.);
            ImageCompare::set(|compare| compare.at = at, cx);
        }
    };
    let moved = drag.clone();
    let says = match swipe {
        true => "drag across: before on the left, after on the right".to_owned(),
        false => format!("drag across to blend: {:.0}% after", at * 100.),
    };
    v_flex()
        .size_full()
        .flex_1()
        .min_h_0()
        .items_center()
        .gap_2()
        .p_2()
        .child(
            div()
                .debug_selector(|| "image-over".into())
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .cursor_col_resize()
                .child(below)
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .when(!swipe, |d| d.opacity(at))
                        .child(above),
                )
                .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                    drag(event.position, cx)
                })
                .on_mouse_move(move |event: &MouseMoveEvent, _, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        moved(event.position, cx);
                    }
                }),
        )
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(muted)
                .child(format!("{} -> {}; {says}", captions.0, captions.1)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_laid_over_each_other_at_one_scale() {
        let space = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(100.)));
        let at = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        // Both fit as they are: from one corner, the larger centered.
        assert_eq!(
            over(space, (100, 50), (50, 20)),
            (at(60., 45., 100., 50.), at(60., 45., 50., 20.))
        );
        // Scaled down by the same, for the one that does not.
        assert_eq!(
            over(space, (400, 50), (200, 200)),
            (at(10., 20., 200., 25.), at(10., 20., 100., 100.))
        );
        let (old, new) = over(space, (0, 0), (0, 0));
        assert!(old.size.width == px(0.) && new.size.height == px(0.));
    }
}
