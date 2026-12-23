//! The round badge beside a name (REVIEW-1): the account's picture on GitHub, or the first letter
//! of the name while there is none.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use detente_core::avatars::Avatars;
use detente_core::github::GITHUB;
use detente_core::pictures::{Format, Picture};
use gpui::{
    App, AppContext, Global, Image, ImageFormat, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, Styled, StyledImage, Window, div, img, px,
};

/// How many pictures are read at a time.
const AT_ONCE: usize = 4;
/// How long after a picture could not be read it is asked for again.
const AGAIN: Duration = Duration::from_secs(5 * 60);
/// The badge's width and height.
const SIZE: f32 = 18.;

/// What is known of an account's picture.
enum Known {
    Reading,
    Picture(Arc<Image>),
    /// The account has none.
    Missing,
    Failed(Instant),
}

/// The pictures read, and those to read.
struct Pictures {
    source: Arc<Avatars>,
    known: HashMap<String, Known>,
    waiting: VecDeque<String>,
    reading: usize,
}

impl Global for Pictures {}

/// Has badges show pictures from `source`; without this they show letters.
pub fn init(source: Avatars, cx: &mut App) {
    cx.set_global(Pictures {
        source: Arc::new(source),
        known: HashMap::new(),
        waiting: VecDeque::new(),
        reading: 0,
    });
}

/// The picture of github.com's `login`, once it is read, which this starts.
fn picture(login: &str, cx: &mut App) -> Option<Arc<Image>> {
    if !crate::settings::settings(cx).github.avatars {
        return None;
    }
    match cx.try_global::<Pictures>()?.known.get(login) {
        Some(Known::Picture(image)) => return Some(image.clone()),
        Some(Known::Reading | Known::Missing) => return None,
        Some(Known::Failed(at)) if at.elapsed() < AGAIN => return None,
        Some(Known::Failed(_)) | None => {}
    }
    let pictures = cx.global_mut::<Pictures>();
    pictures.known.insert(login.to_owned(), Known::Reading);
    pictures.waiting.push_back(login.to_owned());
    read_next(cx);
    None
}

/// Reads those waiting, [`AT_ONCE`] at a time.
fn read_next(cx: &mut App) {
    let pictures = cx.global_mut::<Pictures>();
    if pictures.reading == AT_ONCE {
        return;
    }
    let Some(login) = pictures.waiting.pop_front() else {
        return;
    };
    pictures.reading += 1;
    let source = pictures.source.clone();
    cx.spawn(async move |cx| {
        let asked = login.clone();
        let read = cx
            .background_spawn(async move { source.read(&asked) })
            .await;
        cx.update(|cx| {
            let known = match read {
                Ok(Some(avatar)) => Known::Picture(Arc::new(image(avatar))),
                Ok(None) => Known::Missing,
                Err(error) => {
                    log::info!("could not read the picture of {login}: {error}");
                    Known::Failed(Instant::now())
                }
            };
            let drawn = matches!(known, Known::Picture(_));
            let pictures = cx.global_mut::<Pictures>();
            pictures.known.insert(login, known);
            pictures.reading -= 1;
            if drawn {
                cx.refresh_windows();
            }
            read_next(cx);
        });
    })
    .detach();
}

fn image(avatar: Picture) -> Image {
    let format = match avatar.format {
        Format::Png => ImageFormat::Png,
        Format::Jpeg => ImageFormat::Jpeg,
        Format::Gif => ImageFormat::Gif,
        Format::Webp => ImageFormat::Webp,
        Format::Svg => ImageFormat::Svg,
    };
    Image::from_bytes(format, avatar.bytes)
}

/// The badge of a name; see [`badge`].
#[derive(IntoElement)]
pub struct Badge {
    name: String,
    /// The account on github.com it is of.
    login: Option<String>,
}

/// A badge with the first letter of `name`, in a color that name always gets.
pub fn badge(name: &str) -> Badge {
    Badge {
        name: name.to_owned(),
        login: None,
    }
}

impl Badge {
    /// Shows the picture of the account of this name on `host`. Only github.com is asked for
    /// pictures: an Enterprise host's names are not sent there.
    pub fn on(mut self, host: &str) -> Self {
        self.login = (host.eq_ignore_ascii_case(GITHUB))
            .then(|| detente_core::avatars::login(&self.name))
            .flatten();
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Badge { name, login } = self;
        let Some((login, image)) = login.and_then(|l| picture(&l, cx).map(|image| (l, image)))
        else {
            return letter(&name).into_any_element();
        };
        let (loading, fallback) = (name.clone(), name);
        img(image)
            .debug_selector(move || format!("picture-{login}"))
            .flex_none()
            .size(px(SIZE))
            .rounded_full()
            .with_loading(move || letter(&loading).into_any_element())
            .with_fallback(move || letter(&fallback).into_any_element())
            .into_any_element()
    }
}

fn letter(name: &str) -> impl IntoElement + use<> {
    let hue = name.bytes().fold(0u32, |hash, b| {
        hash.wrapping_mul(31).wrapping_add(u32::from(b))
    }) % 360;
    let initial: String = name
        .chars()
        .next()
        .map_or_else(|| "?".into(), |c| c.to_uppercase().collect());
    div()
        .flex_none()
        .size(px(SIZE))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .bg(gpui::hsla(hue as f32 / 360., 0.45, 0.45, 1.))
        .text_color(gpui::white())
        .child(initial)
}
