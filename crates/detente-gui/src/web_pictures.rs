//! The pictures in descriptions and comments from GitHub (REVIEW-1), read as they are first drawn
//! ([`detente_core::pictures`]).

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use detente_core::pictures::{Format, Picture};
use gpui::component::ActiveTheme as _;
use gpui::{
    App, AppContext as _, Global, Image, ImageCacheError, ImageFormat, ImageSource, RenderImage,
    SharedUri, SvgRenderer,
};
use image::{DynamicImage, Frame, ImageReader};

/// How many are read at a time.
const AT_ONCE: usize = 4;
/// How long after one could not be read it is asked for again.
const AGAIN: Duration = Duration::from_secs(5 * 60);
/// The most pixels of one drawn: more take over 160 MB to decode.
const PIXELS: u64 = 40_000_000;
/// What a larger one is scaled down to fit: wider than a view shows it.
const SIDES: (u32, u32) = (1600, 6400);
/// How much is kept decoded, in bytes, of those not on the screen.
const KEPT: usize = 192 << 20;
/// How long one was not drawn before it counts as off the screen.
const UNSEEN: Duration = Duration::from_secs(10);

/// Reads the picture at a URL.
type Read = dyn Fn(&str) -> Result<Picture, String> + Send + Sync;

enum Known {
    Reading,
    Drawn(Arc<RenderImage>, Instant),
    Failed(String, Instant),
}

/// The pictures read, by their URL, and those to read.
struct Pictures {
    read: Arc<Read>,
    known: HashMap<SharedUri, Known>,
    waiting: VecDeque<SharedUri>,
    reading: usize,
}

impl Global for Pictures {}

/// Has comments show their pictures, read by `read`; without this they show what stands for one
/// that could not be read.
pub fn init(read: impl Fn(&str) -> Result<Picture, String> + Send + Sync + 'static, cx: &mut App) {
    cx.set_global(Pictures {
        read: Arc::new(read),
        known: HashMap::new(),
        waiting: VecDeque::new(),
        reading: 0,
    });
}

/// What draws the picture at `url` of a comment, in its version for the theme.
pub(crate) fn source(url: &SharedUri) -> ImageSource {
    let (light, dark) = detente_core::pictures::versions(url);
    let (light, dark) = (light.to_owned().into(), dark.to_owned().into());
    ImageSource::Custom(Arc::new(move |_, cx| {
        let url = match cx.theme().mode.is_dark() {
            true => &dark,
            false => &light,
        };
        let shown = picture(url, cx)?;
        Some(shown.map_err(|error| ImageCacheError::Asset(error.into())))
    }))
}

/// The picture at `url`, or why there is none; `None` while it is read, which this starts.
fn picture(url: &SharedUri, cx: &mut App) -> Option<Result<Arc<RenderImage>, String>> {
    if !detente_core::pictures::is_read(url) {
        return Some(Err("not a picture on GitHub".into()));
    }
    let Some(pictures) = cx.try_global::<Pictures>() else {
        return Some(Err("pictures are not read".into()));
    };
    match pictures.known.get(url) {
        Some(Known::Reading) => return None,
        Some(Known::Failed(error, at)) if at.elapsed() < AGAIN => return Some(Err(error.clone())),
        Some(Known::Drawn(..)) => {
            if let Some(Known::Drawn(image, at)) = cx.global_mut::<Pictures>().known.get_mut(url) {
                *at = Instant::now();
                return Some(Ok(image.clone()));
            }
        }
        Some(Known::Failed(..)) | None => {}
    }
    let pictures = cx.global_mut::<Pictures>();
    pictures.known.insert(url.clone(), Known::Reading);
    pictures.waiting.push_back(url.clone());
    read_next(cx);
    None
}

/// Reads those waiting, [`AT_ONCE`] at a time.
fn read_next(cx: &mut App) {
    let svg = cx.svg_renderer();
    let pictures = cx.global_mut::<Pictures>();
    if pictures.reading == AT_ONCE {
        return;
    }
    let Some(url) = pictures.waiting.pop_front() else {
        return;
    };
    pictures.reading += 1;
    let read = pictures.read.clone();
    cx.spawn(async move |cx| {
        let asked = url.clone();
        let drawn = cx.background_spawn(async move { decode(read(&asked)?, svg) });
        let drawn = drawn.await;
        cx.update(|cx| {
            let now = Instant::now();
            let known = match drawn {
                Ok(image) => Known::Drawn(image, now),
                Err(error) => {
                    log::info!("could not show the picture {url}: {error}");
                    Known::Failed(error, now)
                }
            };
            let pictures = cx.global_mut::<Pictures>();
            pictures.known.insert(url, known);
            pictures.reading -= 1;
            for image in pictures.drop_unseen(KEPT, now) {
                cx.drop_image(image, None);
            }
            cx.refresh_windows();
            read_next(cx);
        });
    })
    .detach();
}

impl Pictures {
    /// Takes out those drawn longest ago, of those not on the screen at `now`, until the rest
    /// take at most `kept` bytes.
    fn drop_unseen(&mut self, kept: usize, now: Instant) -> Vec<Arc<RenderImage>> {
        let mut all: Vec<(Instant, usize, SharedUri)> = (self.known.iter())
            .filter_map(|(url, known)| match known {
                Known::Drawn(image, at) => Some((*at, bytes(image), url.clone())),
                _ => None,
            })
            .collect();
        all.sort_by_key(|(at, ..)| *at);
        let mut total: usize = all.iter().map(|(_, bytes, _)| bytes).sum();
        let mut dropped = Vec::new();
        for (at, bytes, url) in all {
            if total <= kept || now.saturating_duration_since(at) < UNSEEN {
                break;
            }
            total -= bytes;
            if let Some(Known::Drawn(image, _)) = self.known.remove(&url) {
                dropped.push(image);
            }
        }
        dropped
    }
}

/// How much memory `image` takes, in bytes.
fn bytes(image: &RenderImage) -> usize {
    let size = image.size(0);
    size.width.0.max(0) as usize * size.height.0.max(0) as usize * 4
}

/// `picture` to draw, scaled down to [`SIDES`]. An animated one shows its first frame: all of a
/// recording's decoded take gigabytes.
fn decode(picture: Picture, svg: SvgRenderer) -> Result<Arc<RenderImage>, String> {
    let format = match picture.format {
        Format::Png => image::ImageFormat::Png,
        Format::Jpeg => image::ImageFormat::Jpeg,
        Format::Gif => image::ImageFormat::Gif,
        Format::Webp => image::ImageFormat::WebP,
        Format::Svg => {
            let image = Image::from_bytes(ImageFormat::Svg, picture.bytes);
            return image.to_image_data(svg).map_err(|e| e.to_string());
        }
    };
    let reader = || ImageReader::with_format(Cursor::new(&picture.bytes), format);
    let (width, height) = reader().into_dimensions().map_err(|e| e.to_string())?;
    if u64::from(width) * u64::from(height) > PIXELS {
        return Err(format!("{width} x {height} is too large"));
    }
    let mut decoder = reader().into_decoder().map_err(|e| e.to_string())?;
    let turned = image::ImageDecoder::orientation(&mut decoder).map_err(|e| e.to_string())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    image.apply_orientation(turned);
    if image.width() > SIDES.0 || image.height() > SIDES.1 {
        image = image.thumbnail(SIDES.0, SIDES.1);
    }
    let mut pixels = image.into_rgba8();
    // Drawn as BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Picture {
        let mut bytes = Vec::new();
        DynamicImage::new_rgb8(width, height)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        Picture::new(bytes).unwrap()
    }

    fn size(picture: Picture) -> Result<(i32, i32), String> {
        let image = decode(picture, SvgRenderer::new(Arc::new(())))?;
        let size = image.size(0);
        Ok((size.width.0, size.height.0))
    }

    #[test]
    fn a_large_picture_is_scaled_down() {
        assert_eq!(size(png(30, 20)), Ok((30, 20)));
        assert_eq!(size(png(3200, 1000)), Ok((1600, 500)));
        assert!(size(Picture::new(b"GIF89a".to_vec()).unwrap()).is_err());
    }

    #[test]
    fn a_picture_that_says_it_is_huge_is_not_decoded() {
        let mut huge = png(1, 1);
        // The header's width and height, then its checksum.
        huge.bytes[16..24].copy_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0xff, 0xff]);
        let mut crc = u32::MAX;
        for byte in &huge.bytes[12..29] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
        huge.bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
        assert_eq!(size(huge), Err("65535 x 65535 is too large".into()));
    }

    #[test]
    fn those_drawn_longest_ago_are_dropped_first() {
        let image = || decode(png(10, 10), SvgRenderer::new(Arc::new(()))).unwrap();
        let start = Instant::now();
        let after = |secs| start + Duration::from_secs(secs);
        let mut pictures = Pictures {
            read: Arc::new(|_: &str| Err(String::new())),
            known: [(1, 0), (2, 5), (3, 18)]
                .map(|(n, at)| (n.to_string().into(), Known::Drawn(image(), after(at))))
                .into(),
            waiting: VecDeque::new(),
            reading: 0,
        };
        assert!(pictures.drop_unseen(1200, after(20)).is_empty(), "they fit");
        assert_eq!(pictures.drop_unseen(800, after(20)).len(), 1);
        assert!(!pictures.known.contains_key(&SharedUri::from("1")));
        // One just drawn stays, however much it takes.
        assert_eq!(pictures.drop_unseen(0, after(20)).len(), 1);
        assert!(pictures.known.contains_key(&SharedUri::from("3")));
    }
}
