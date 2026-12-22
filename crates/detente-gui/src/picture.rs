//! Image files drawn as images (WORKSP-3): in place of the code view's editor, and old beside
//! new in a diff.

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

use gpui::component::ActiveTheme;
use gpui::{
    AnyElement, App, Image, ImageFormat, IntoElement, ObjectFit, ParentElement, RenderImage,
    Styled, StyledImage, Window, div, img,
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

/// An image read to be drawn. It claims its decoded form until [`Picture::release`], which a
/// view calls when it closes or shows something else.
pub struct Picture {
    image: Arc<Image>,
    /// The width and height the last draw found.
    pixels: Cell<Option<(i32, i32)>>,
}

impl Picture {
    pub fn new(format: ImageFormat, bytes: Vec<u8>, cx: &mut App) -> Self {
        let image = Arc::new(Image::from_bytes(format, bytes));
        image.claim_asset(cx);
        Picture {
            image,
            pixels: Cell::new(None),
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
        Some(decoded)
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
        gpui::component::v_flex()
            .size_full()
            .min_h_0()
            .items_center()
            .gap_2()
            .p_2()
            .child(
                // Out of the flow, so the image's own size does not stretch the space it has.
                div().relative().flex_1().min_h_0().w_full().child(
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
