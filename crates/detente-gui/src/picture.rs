//! Image files drawn as images (WORKSP-3): in place of the code view's editor, and old beside
//! new in a diff.

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

use gpui::component::ActiveTheme;
use gpui::{
    AnyElement, App, Bounds, Hsla, Image, ImageFormat, IntoElement, ObjectFit, ParentElement,
    Pixels, RenderImage, Styled, StyledImage, Window, canvas, checkerboard, div, fill, img, point,
    px, size,
};

/// The largest image file read to be drawn.
pub const LIMIT: u64 = 20 << 20;

/// What the image at `path` is encoded as, by its extension; `None` for a file that is no
/// image the app draws.
pub fn format_of(path: &Path) -> Option<ImageFormat> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        "svg" => ImageFormat::Svg,
        _ => return None,
    })
}

/// How wide the squares under a see-through image are.
const SQUARE: f32 = 8.;

/// Whether an image with `pixels`, four bytes each and the alpha last, shows what is under it.
fn sees_through(pixels: &[u8]) -> bool {
    let (pixels, _) = pixels.as_chunks::<4>();
    pixels.iter().any(|pixel| pixel[3] < u8::MAX)
}

/// Paints the squares that show where the image over them, at `at`, is see-through: gray, so that
/// black and white both show on them.
pub fn paint_squares(at: Bounds<Pixels>, gray: Hsla, window: &mut Window) {
    window.paint_quad(fill(at, gray.opacity(0.3)));
    window.paint_quad(fill(at, checkerboard(gray.opacity(0.3), SQUARE)));
}

/// Where versions `old` and `new` pixels large go in `space`, one over the other: at one scale,
/// that fits both and enlarges neither, from the same corner, and centered together.
pub fn over(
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

/// An image read to be drawn. It claims its decoded form until [`Picture::release`], which a
/// view calls when it closes or shows something else.
pub struct Picture {
    image: Arc<Image>,
    /// The width and height the last draw found.
    pixels: Cell<Option<(i32, i32)>>,
    /// Whether it is see-through somewhere, once it was drawn decoded.
    clear: Cell<Option<bool>>,
}

impl Picture {
    pub fn new(format: ImageFormat, bytes: Vec<u8>, cx: &mut App) -> Self {
        let image = Arc::new(Image::from_bytes(format, bytes));
        image.claim_asset(cx);
        Picture {
            image,
            pixels: Cell::new(None),
            clear: Cell::new(None),
        }
    }

    /// Frees the decoded image, unless another picture of the same bytes still claims it.
    pub fn release(self, cx: &mut App) {
        self.image.release_asset(cx);
    }

    /// The image's size in bytes.
    pub fn bytes(&self) -> u64 {
        self.image.bytes.len() as u64
    }

    /// The image's width and height in pixels, once it was drawn decoded.
    pub fn pixels(&self) -> Option<(i32, i32)> {
        self.pixels.get()
    }

    /// The image decoded, once it is, noting its size.
    pub fn decoded(&self, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
        let decoded = self.image.clone().use_render_image(window, cx)?;
        let size = decoded.size(0);
        self.pixels.set(Some((size.width.0, size.height.0)));
        if self.clear.get().is_none() {
            let clear = decoded.as_bytes(0).is_some_and(sees_through);
            self.clear.set(Some(clear));
        }
        Some(decoded)
    }

    /// Whether what is under the image shows through it somewhere, once known.
    pub fn sees_through(&self) -> bool {
        self.clear.get() == Some(true)
    }

    /// The image's size in pixels, once known, and bytes.
    pub fn caption(&self) -> String {
        let size = crate::chrome::size_text(self.bytes());
        match self.pixels() {
            Some((width, height)) => format!("{width} x {height}, {size}"),
            None => size,
        }
    }

    /// The image, scaled down to fit and never enlarged, over its size in pixels and bytes. One
    /// that does not decode says so.
    pub fn draw(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        self.decoded(window, cx);
        let muted = cx.theme().muted_foreground;
        let caption = self.caption();
        let squares = self.pixels().filter(|_| self.sees_through()).map(|pixels| {
            canvas(
                |_, _, _| (),
                move |space, _, window, _| {
                    paint_squares(over(space, pixels, pixels).0, muted, window)
                },
            )
            .absolute()
            .size_full()
        });
        gpui::component::v_flex()
            .size_full()
            .min_h_0()
            .items_center()
            .gap_2()
            .p_2()
            .child(
                // Out of the flow, so the image's own size does not stretch the space it has.
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(squares)
                    .child(
                        img(self.image.clone())
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .object_fit(ObjectFit::ScaleDown)
                            .with_fallback(move || {
                                div()
                                    .text_color(muted)
                                    .child("This image cannot be drawn.")
                                    .into_any_element()
                            }),
                    ),
            )
            .child(div().flex_none().text_xs().text_color(muted).child(caption))
            .into_any_element()
    }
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
    #[test]
    fn an_image_is_see_through_when_a_pixel_is() {
        assert!(!sees_through(&[0, 0, 0, 255, 9, 9, 9, 255]));
        assert!(sees_through(&[0, 0, 0, 255, 9, 9, 9, 254]));
        assert!(!sees_through(&[]));
    }
}
