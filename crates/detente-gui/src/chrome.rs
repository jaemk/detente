//! Small pieces drawn the same way across views: a path as a breadcrumb, the status bar, a
//! chip, and an avatar.

use std::ops::Range;
use std::path::{Path, PathBuf};

use detente_core::github::{PullState, Reviews, StackPlace, with_emoji};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::native_menu::NativeMenu;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AvailableSpace, ClickEvent, Entity, Focusable, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

/// Between the parts of a breadcrumb.
const CRUMB_GAP: Pixels = px(4.);

/// How long a [`CopyButton`] says that it copied.
const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

/// A button that copies a text, and says so for a moment.
#[derive(IntoElement)]
pub(crate) struct CopyButton {
    id: &'static str,
    text: SharedString,
    label: Option<&'static str>,
}

impl CopyButton {
    /// One of an icon, which copies `text`.
    pub(crate) fn new(id: &'static str, text: impl Into<SharedString>) -> Self {
        Self {
            id,
            text: text.into(),
            label: None,
        }
    }

    /// Outlined and labeled `label`, in place of the icon.
    pub(crate) fn label(mut self, label: &'static str) -> Self {
        self.label = Some(label);
        self
    }
}

impl gpui::RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let CopyButton { id, text, label } = self;
        // When it last copied, while it says so.
        let key = SharedString::from(format!("{id}-copied"));
        let at = window.use_keyed_state(key, cx, |_, _| None::<std::time::Instant>);
        let copied = at.read(cx).is_some();
        let done = Icon::from(IconName::Check).text_color(cx.theme().success);
        Button::new(id)
            .debug_selector(move || match copied {
                true => format!("{id}-copied"),
                false => id.into(),
            })
            .map(|button| match (label, copied) {
                (Some(_), true) => button.outline().small().icon(done).label("Copied"),
                (Some(label), false) => button.outline().small().label(label),
                (None, true) => button.ghost().xsmall().icon(done).tooltip("Copied"),
                (None, false) => button
                    .ghost()
                    .xsmall()
                    .icon(Icon::from(IconName::Copy).text_color(cx.theme().muted_foreground))
                    .tooltip("Copy"),
            })
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
                let now = std::time::Instant::now();
                at.update(cx, |at, cx| {
                    *at = Some(now);
                    cx.notify();
                });
                let at = at.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    // Not when it copied again since.
                    let _ = at.update(cx, |at, cx| {
                        if at.take_if(|at| *at == now).is_some() {
                            cx.notify();
                        }
                    });
                })
                .detach();
            })
    }
}

/// The most of [`Said`] in view, and the most of its lines drawn.
const SAID_HEIGHT: Pixels = px(160.);
const SAID_LINES: usize = 1000;

/// What git or a hook said, which can be long: it scrolls in the room of some lines, from its end,
/// where the reason is, and has a button that copies it then.
#[derive(IntoElement)]
pub(crate) struct Said {
    id: &'static str,
    text: SharedString,
}

impl Said {
    pub(crate) fn new(id: &'static str, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self { id, text }
    }
}

impl gpui::RenderOnce for Said {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Said { id, text } = self;
        // The text it was scrolled to the end of.
        let key = SharedString::from(format!("{id}-scroll"));
        let new = |_: &mut Window, _: &mut gpui::Context<_>| {
            (SharedString::default(), ScrollHandle::new())
        };
        let state = window.use_keyed_state(key, cx, new);
        let scroll = state.read(cx).1.clone();
        if state.read(cx).0 != text {
            scroll.scroll_to_bottom();
            state.update(cx, |state, _| state.0 = text.clone());
        }
        let lines = text.lines().count();
        let shown = match lines.checked_sub(SAID_LINES).filter(|before| *before > 0) {
            None => text.clone(),
            Some(before) => {
                let last: Vec<&str> = text.lines().skip(before).collect();
                format!("... {before} lines before\n{}", last.join("\n")).into()
            }
        };
        h_flex()
            .items_start()
            .w_full()
            .gap_2()
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .flex_1()
                    .min_w_0()
                    .max_h(SAID_HEIGHT)
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(
                        div()
                            .debug_selector(move || format!("{id}-text"))
                            .child(shown),
                    ),
            )
            .when(lines > 3, |d| d.child(CopyButton::new("copy-said", text)))
    }
}

/// A line that says something in [`over_foot`], tinted in `color`.
pub(crate) fn said_bar(color: gpui::Hsla) -> gpui::Div {
    h_flex()
        // The buttons of one with many lines are at its top.
        .items_start()
        .gap_2()
        .px_3()
        .py_1()
        .text_sm()
        .bg(tint(color, 0.15))
}

/// `bars` over the foot of the view they are put in, clear of its status line: what is under them
/// stays where it is as they come and go.
pub(crate) fn over_foot(bars: Vec<gpui::AnyElement>, cx: &App) -> Option<gpui::AnyElement> {
    if bars.is_empty() {
        return None;
    }
    let theme = cx.theme();
    let (border, bg, fg) = (theme.border, theme.background, theme.foreground);
    let bars = bars.into_iter().map(|bar| {
        div()
            .occlude()
            .max_w(px(760.))
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .shadow_md()
            .overflow_hidden()
            .child(bar)
    });
    let stack = v_flex()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(36.))
        .px_4()
        .gap_2()
        .items_center()
        .children(bars);
    Some(gpui::deferred(stack).into_any_element())
}

/// One part of a breadcrumb: clicked, it shows `to` of the repository at `root` in the file tree.
fn crumb(
    at: usize,
    name: String,
    (root, to): (&Path, PathBuf),
    dir: bool,
) -> gpui::Stateful<gpui::Div> {
    let root = root.to_path_buf();
    div()
        .id(("crumb", at))
        .cursor_pointer()
        .hover(|d| d.underline())
        .child(name)
        .on_click(move |_, window, cx| {
            let reveal = crate::RevealPath {
                root: root.clone(),
                path: to.clone(),
                dir,
            };
            window.dispatch_action(Box::new(reveal), cx);
        })
}

/// `part`, a directory of a breadcrumb, and the chevron after it.
fn crumb_dir(part: impl IntoElement, muted: gpui::Hsla) -> gpui::Div {
    h_flex().flex_none().gap(CRUMB_GAP).child(part).child(
        Icon::from(IconName::ChevronRight)
            .flex_none()
            .xsmall()
            .text_color(muted.opacity(0.6)),
    )
}

/// How many of the parts of `widths`, in order, fit in `room` with `gap` between each, and with
/// `more`, which stands for the others, beside them when not all do.
pub(crate) fn that_fit(widths: &[Pixels], more: Pixels, gap: Pixels, room: Pixels) -> usize {
    // Widths are rounded to the display's pixels.
    let room = room + px(1.);
    let all = widths.iter().fold(px(0.), |all, width| all + *width);
    if all + gap * widths.len().saturating_sub(1) as f32 <= room {
        return widths.len();
    }
    let mut taken = more;
    (widths.iter())
        .take_while(|width| {
            taken += gap + **width;
            taken <= room
        })
        .count()
}

/// How wide `part` is with all the room it wants.
pub(crate) fn width_of(part: impl IntoElement, window: &mut Window, cx: &mut App) -> Pixels {
    let space = gpui::size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
    (part.into_any_element().layout_as_root(space, window, cx)).width
}

/// `path` (from the repository at `root`) as its directories, muted, each followed by a
/// chevron, then its file name. Without room for all, the directories go first, from the root on.
/// Clicking a part shows it in the file tree (`RevealPath`); a
/// right-click offers to copy the path, absolute or from the root, or to reveal the file.
pub fn breadcrumb(root: &Path, path: &Path, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (muted, fg) = (theme.muted_foreground, theme.foreground);
    let mut parts: Vec<(String, PathBuf)> = Vec::new();
    for part in path.components() {
        let to = parts.last().map_or(PathBuf::new(), |(_, to)| to.clone());
        parts.push((path_text(part.as_ref()), to.join(part)));
    }
    let file = parts.pop();
    let (absolute, relative) = (root.join(path), path.to_path_buf());
    let (of, of_dirs, of_file) = (root.to_path_buf(), root.to_path_buf(), root.to_path_buf());
    // As wide as all of them when there is room; what is drawn is over it, once the width is known.
    let names = parts.iter().map(|(name, _)| crumb_dir(name.clone(), muted));
    let whole = h_flex().invisible().gap(CRUMB_GAP).children(names);
    let at_file = parts.len();
    let shown = gpui::container_query(move |size, window, cx| {
        let mut width = |name: String| width_of(crumb_dir(name, muted), window, cx);
        // The last ones are kept.
        let widths = parts.iter().rev().map(|(name, _)| width(name.clone()));
        let widths: Vec<Pixels> = widths.collect();
        let more = width("\u{2026}".into());
        let fit = that_fit(&widths, more, CRUMB_GAP, size.width);
        let cut = parts.len() - fit;
        // What is left of the room shows the end of those cut.
        let rest: Vec<&str> = parts[..cut].iter().map(|(name, _)| name.as_str()).collect();
        let rest = (cut > 0 && size.width >= more).then(|| {
            let rest = div().min_w_0().truncate_path().child(rest.join("/"));
            crumb_dir(rest, muted).flex_shrink(1.).min_w_0()
        });
        let dirs = (parts.into_iter().enumerate().skip(cut)).map(|(at, (name, to))| {
            let part =
                crumb(at, name, (&of_dirs, to), true).debug_selector(move || format!("crumb-{at}"));
            crumb_dir(part, muted)
        });
        h_flex()
            .gap(CRUMB_GAP)
            .size_full()
            .children(rest)
            .children(dirs)
    });
    let mut dirs = div()
        .relative()
        .min_w_0()
        .overflow_hidden()
        .text_color(muted)
        .child(whole)
        .child(shown.absolute().top_0().left_0());
    dirs.style().flex_shrink = Some(1000.);
    h_flex()
        .id("breadcrumb")
        .min_w_0()
        .gap(CRUMB_GAP)
        .overflow_hidden()
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            let text = |path: &Path| crate::CopyText {
                text: path.to_string_lossy().into_owned(),
            };
            let reveal = crate::RevealPath {
                root: of.clone(),
                path: relative.clone(),
                dir: false,
            };
            NativeMenu::new()
                .menu("Copy Path", Box::new(text(&absolute)))
                .menu("Copy Relative Path", Box::new(text(&relative)))
                .separator()
                .menu("Reveal in File Tree", Box::new(reveal))
                .show(event.position, window, cx);
            cx.stop_propagation();
        })
        .when(at_file > 0, |d| d.child(dirs))
        .children(file.map(|(name, to)| {
            crumb(at_file, name, (&of_file, to), false)
                .debug_selector(|| "breadcrumb-file".into())
                .min_w_0()
                .truncate()
                .text_color(fg)
        }))
}

/// The title `text` (see [`title`]) on one line, taking the room there is. Cut short, it shows whole
/// on hover.
pub fn title_line(text: &str, cx: &App) -> impl IntoElement + use<> {
    let (text, whole) = (text.to_owned(), plain_title(text));
    whole_on_hover(
        whole,
        move |cx| div().truncate().child(title(&text, cx)),
        cx,
    )
}

/// The file or directory `name` on one line, taking the room there is. Cut short, it keeps its
/// extension, and shows whole on hover.
pub fn file_name(name: &str, cx: &App) -> gpui::Div {
    let name = &*detente_core::invisible::name(name);
    /// The most characters an extension has, with its dot: a longer one is cut with the rest.
    const EXTENSION: usize = 8;
    let dot = (name.rfind('.')).filter(|dot| *dot > 0 && name[*dot..].chars().count() <= EXTENSION);
    let (stem, extension) = name.split_at(dot.unwrap_or(name.len()));
    let (stem, extension) = (stem.to_owned(), extension.to_owned());
    let line = move |_: &App| {
        h_flex()
            .child(div().min_w_0().truncate().child(stem.clone()))
            .child(
                div()
                    .debug_selector(|| "file-extension".into())
                    .flex_none()
                    .child(extension.clone()),
            )
    };
    whole_on_hover(name.to_owned(), line, cx)
}

/// `path` as it is shown, on one line with nothing hidden in it.
pub(crate) fn path_text(path: &Path) -> String {
    detente_core::invisible::name(&path.to_string_lossy()).into_owned()
}

/// The name of the file or folder at `path` as it is shown, as [`path_text`].
pub(crate) fn name_text(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| path_text(name.as_ref()))
}

/// `text` on one line, taking the room there is. Cut short, it shows whole on hover.
pub(crate) fn one_line(text: &str, cx: &App) -> gpui::Div {
    let shown = SharedString::from(text.to_owned());
    whole_on_hover(
        text.to_owned(),
        move |_| div().truncate().child(shown.clone()),
        cx,
    )
}

/// What `line` makes, on one line taking the room there is. When it needs more, `whole` shows on
/// hover.
pub(crate) fn whole_on_hover(
    whole: String,
    line: impl Fn(&App) -> gpui::Div + 'static,
    cx: &App,
) -> gpui::Div {
    let whole = SharedString::from(whole);
    // Gives the line its height; what is drawn is over it, once the width is known.
    let sized = div().invisible().truncate().child(line(cx));
    let shown = gpui::container_query(move |size, window, cx| {
        let cut = width_of(line(cx), window, cx) > size.width + px(1.);
        (div().id("title").w_full().child(line(cx).w_full())).when(cut, |d| {
            d.debug_selector(|| "title-cut".into())
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)
                })
        })
    });
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .child(sized)
        .child(shown.absolute().top_0().left_0())
}

/// The keys a text box takes to send what is written, `secondary-enter`, as the platform
/// writes them, muted beside its buttons.
pub fn send_hint(cx: &App) -> impl IntoElement + use<> {
    let keys = match cx.platform_info().os {
        gpui::OperatingSystem::Mac => "\u{2318}\u{21a9}",
        _ => "ctrl-enter",
    };
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(keys)
}

/// What a view's status bar says of its file after the cursor's place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FileKind {
    /// The language's name, e.g. `Rust` (`Plain Text` for none); empty for no file.
    pub language: &'static str,
    /// Whether its lines end in CRLF rather than LF.
    pub crlf: bool,
}

impl FileKind {
    /// The kind of file `path` holding `text`.
    pub fn of(path: &Path, text: &str) -> Self {
        FileKind {
            language: crate::language_name(crate::language_for(path, text)),
            crlf: text.contains("\r\n"),
        }
    }
}

/// Gives `take` how wide the view it is put in is drawn; when that says so the view is drawn again,
/// with what there is room for.
pub fn measured<V: 'static>(
    cx: &gpui::Context<V>,
    take: impl Fn(&mut V, Pixels) -> bool + 'static,
) -> gpui::Canvas<()> {
    let view = cx.entity().downgrade();
    let measure = move |bounds: gpui::Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let again = view.update(cx, |view, _| take(view, bounds.size.width));
        if again.unwrap_or(false) {
            // Asked for while drawing, it would be dropped.
            window.defer(cx, move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        }
    };
    gpui::canvas(measure, |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// A view's status bar, the same height and edge in every view: its message and actions go
/// first, then [`status_end`] at the right.
pub fn status_bar(cx: &App) -> gpui::Div {
    h_flex()
        .flex_none()
        .h(px(28.))
        .gap_3()
        .px_2()
        .border_t_1()
        .border_color(cx.theme().border)
        // As large as the labels of its buttons.
        .text_sm()
}

/// The right end of a status bar: the file's language and line ending, muted. They are the first
/// to go when the bar is narrow, the line ending before the language.
pub fn status_end(kind: FileKind, cx: &App) -> impl IntoElement {
    let line = px(20.);
    let part = |text: &'static str, selector: &'static str| {
        h_flex()
            .debug_selector(move || selector.into())
            .flex_none()
            .h(line)
            .whitespace_nowrap()
            .child(text)
    };
    let ending = match kind.crlf {
        true => "CRLF",
        false => "LF",
    };
    // What has no room wraps to a second line, out of view. The first starts with nothing, so
    // the language can go too.
    h_flex()
        .flex_wrap()
        .justify_end()
        .h(line)
        .min_w_0()
        .overflow_hidden()
        .map(|d| gives_way(d, 1000.))
        .text_color(cx.theme().muted_foreground)
        .when(!kind.language.is_empty(), |d| {
            d.child(div().h(line))
                .child(part(kind.language, "file-language"))
                .child(part(ending, "file-ending").ml_3())
        })
}

/// `text` in a status bar: of a message too long for its place, the first words that fit.
pub fn status_text(text: impl Into<SharedString>) -> gpui::Div {
    // The rest wraps to a second line, out of view.
    let line = px(20.);
    div()
        .min_w_0()
        .h(line)
        .line_height(line)
        .overflow_hidden()
        .child(text.into())
}

/// `element`, giving `by` times as much of its width as another where a line is too narrow.
pub fn gives_way<E: Styled>(mut element: E, by: f32) -> E {
    element.style().flex_shrink = Some(by);
    element
}

/// `bytes` as a size is written: `12 bytes`, `1.5 KB`, `3.0 MB`.
pub fn size_text(bytes: u64) -> String {
    let units = [(1u64 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")];
    match units.iter().find(|(size, _)| bytes >= *size) {
        Some((size, unit)) => format!("{:.1} {unit}", bytes as f64 / *size as f64),
        None if bytes == 1 => "1 byte".into(),
        None => format!("{bytes} bytes"),
    }
}

/// A short label in a rounded fill of `color`, e.g. a revision or a state.
pub fn chip(text: impl Into<SharedString>, color: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded_sm()
        .text_xs()
        .bg(tint(color, 0.15))
        .text_color(color)
        .child(text.into())
}

/// A [`chip`] that is pressed: with the border a button has, which one that only informs has not.
pub(crate) fn pressed_chip(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    div()
        .debug_selector(|| "pressed-chip".into())
        .flex_none()
        .px(px(6.))
        .rounded(theme.radius)
        .text_xs()
        .border_1()
        .border_color(theme.input)
        .text_color(theme.foreground)
        .cursor_pointer()
        .hover(|d| d.bg(cx.theme().secondary_hover))
        .child(text.into())
}

/// A box around the buttons of a header that belong together, and what is said between them. A button
/// with words alone has a border of its own (`outline`), so that it does not read as something said.
pub(crate) fn group(cx: &App) -> gpui::Div {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.input)
}

/// A line between the parts of a header.
pub(crate) fn separator(cx: &App) -> gpui::Div {
    let border = cx.theme().border;
    div().flex_none().w(px(1.)).h(px(16.)).mx_1().bg(border)
}

/// A fill of `share` of `color`, one of the theme's for what is good, bad, or to be seen. In the light
/// theme these are dark, for text to read well in, and a fill of one as dark would be dull.
pub fn tint(color: Hsla, share: f32) -> Hsla {
    let light = if color.s < 0.1 {
        color.l
    } else {
        color.l.max(0.45)
    };
    Hsla { l: light, ..color }.opacity(share)
}

/// The icon of an issue closed for `reason`: `completed`, `not planned`, or `duplicate`.
pub fn closed_icon(reason: Option<&str>) -> IconName {
    match reason {
        Some("not planned" | "duplicate") => IconName::CircleSlash,
        _ => IconName::CircleCheck,
    }
}

/// What stands for an issue that is open, or closed for `reason` ([`closed_icon`]), and its color.
pub fn issue_icon(open: bool, reason: Option<&str>, cx: &App) -> (IconName, Hsla) {
    let icon = closed_icon(reason);
    match icon {
        _ if open => (IconName::CircleDot, cx.theme().success),
        IconName::CircleSlash => (icon, cx.theme().muted_foreground),
        _ => (icon, cx.theme().info),
    }
}

/// The login of `name`, a login with the user's name after it.
pub fn login(name: &str) -> &str {
    name.split(' ').next().unwrap_or(name)
}

/// Label color `hex` (RGB, without `#`), or the muted color when it is not one.
pub fn label_color(hex: &str, cx: &App) -> Hsla {
    u32::from_str_radix(hex, 16)
        .ok()
        .filter(|_| hex.len() == 6)
        .map_or(cx.theme().muted_foreground, |c| gpui::rgb(c).into())
}

/// A label of a pull request or an issue, in its color `hex`.
pub fn label(name: impl Into<SharedString>, hex: &str, cx: &App) -> gpui::Div {
    label_box(hex, cx).child(name.into())
}

/// A label without its name.
fn label_box(hex: &str, cx: &App) -> gpui::Div {
    let color = label_color(hex, cx);
    h_flex()
        .flex_none()
        .gap_1()
        .px(px(6.))
        .rounded_md()
        .text_xs()
        .text_color(cx.theme().foreground)
        .border_1()
        .border_color(color)
        .bg(color.opacity(0.2))
}

/// How wide [`field`] names what it shows, so that those under each other are in line.
const FIELD_NAME: Pixels = px(84.);

/// The height of a [`field`]'s first line.
const FIELD_LINE: Pixels = px(20.);

/// A row of a card about a pull request or an issue: `name`, and `shown` of it beside that, on as
/// many lines as it takes. A button to change it goes after it, at the right.
pub(crate) fn field(name: &'static str, shown: Vec<gpui::AnyElement>, cx: &App) -> gpui::Div {
    let muted = cx.theme().muted_foreground;
    let name = h_flex().flex_none().w(FIELD_NAME).h(FIELD_LINE).child(name);
    let shown = (h_flex().flex_1().min_w_0().min_h(FIELD_LINE))
        .flex_wrap()
        .gap_1()
        .children(shown);
    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .text_xs()
        .child(name.text_color(muted))
        .child(shown)
}

/// The buttons at the end of a [`field`], level with its first line.
pub(crate) fn field_end(buttons: impl IntoIterator<Item = gpui::AnyElement>) -> gpui::Div {
    (h_flex().flex_none().h(FIELD_LINE).gap_2()).children(buttons)
}

/// What [`field`] shows where there is nothing.
pub(crate) fn none(cx: &App) -> gpui::AnyElement {
    let muted = cx.theme().muted_foreground;
    div().text_color(muted).child("none").into_any_element()
}

/// The least room a label cut short is shown in.
const LABEL_LEAST: Pixels = px(48.);

/// The `labels` (each its name and color) of a row, on one line: those that fit, then how many
/// more there are, which names them on hover. The first is cut short when not even it fits, and
/// left out with little room.
pub fn labels(labels: Vec<(String, String)>, cx: &App) -> impl IntoElement + use<> {
    let gap = px(4.);
    let muted = cx.theme().muted_foreground;
    // Gives the line its height; what is drawn is over it, once the width is known.
    let sized = labels
        .first()
        .map(|(name, color)| label(name.clone(), color, cx).invisible());
    let shown = gpui::container_query(move |size, window, cx| {
        let more = |count: usize| {
            div()
                .flex_none()
                .text_color(muted)
                .child(format!("+{count}"))
        };
        let mut widths = Vec::new();
        for (name, color) in &labels {
            widths.push(width_of(
                label(name.clone(), color, cx).text_xs(),
                window,
                cx,
            ));
        }
        let plus = width_of(more(labels.len()).text_xs(), window, cx);
        let fit = that_fit(&widths, plus, gap, size.width);
        let others = if labels.len() > 1 { plus + gap } else { px(0.) };
        let short = fit == 0 && size.width - others >= LABEL_LEAST;
        let fit = if short { 1 } else { fit };
        let rest: Vec<&str> = labels
            .iter()
            .skip(fit)
            .map(|(name, _)| name.as_str())
            .collect();
        let (count, named) = (rest.len(), SharedString::from(rest.join(", ")));
        h_flex()
            .size_full()
            .gap(gap)
            .children(
                labels
                    .iter()
                    .take(fit)
                    .enumerate()
                    .map(|(at, (name, color))| {
                        let label = match short {
                            true => (label_box(color, cx).flex_shrink(1.).min_w_0())
                                .child(div().min_w_0().truncate().child(name.clone())),
                            false => label(name.clone(), color, cx),
                        };
                        label.debug_selector(move || format!("label-{at}"))
                    }),
            )
            .when(count > 0, |d| {
                d.child(
                    more(count)
                        .id("more-labels")
                        .debug_selector(|| "more-labels".into())
                        .tooltip(move |window, cx| {
                            gpui::component::tooltip::Tooltip::new(named.clone()).build(window, cx)
                        }),
                )
            })
    });
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_xs()
        .children(sized)
        .child(shown.absolute().top_0().left_0())
}

/// The state of a pull request or an issue, as its page says it.
pub fn state(icon: IconName, name: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    h_flex()
        .flex_none()
        .gap_1()
        .px(px(6.))
        .py(px(1.))
        .rounded_full()
        .bg(tint(color, 0.15))
        .text_color(color)
        .text_xs()
        .child(Icon::from(icon).xsmall())
        .child(name.into())
}

/// The title of a pull request or an issue, with what is between backticks as code and `:name:`
/// as its emoji.
pub fn title(text: &str, cx: &App) -> gpui::StyledText {
    let (text, code) = code_spans(text);
    let style = HighlightStyle {
        background_color: Some(cx.theme().muted_foreground.opacity(0.15)),
        ..Default::default()
    };
    gpui::StyledText::new(text).with_highlights(code.into_iter().map(|at| (at, style)))
}

/// For the text of a path or a directory: without room for all of it, its start is cut, as the end
/// tells it from others.
pub trait PathText: Styled + Sized {
    fn truncate_path(self) -> Self {
        (self.min_w_0().overflow_hidden())
            .whitespace_nowrap()
            .text_ellipsis_start()
    }
}

impl<E: Styled> PathText for E {}

/// Where the file at `to` was moved from, short beside its path: only the directory it left when it
/// kept its name (`src/old/`), only its old name in the same directory, else the path `from`.
pub fn moved_from(from: &Path, to: &Path) -> String {
    let dir = from.parent().filter(|dir| !dir.as_os_str().is_empty());
    match (dir, from.file_name()) {
        (Some(dir), name) if name == to.file_name() => format!("{}/", path_text(dir)),
        (Some(dir), Some(name)) if to.parent() == Some(dir) => name_text(Path::new(name)),
        _ => path_text(from),
    }
}

/// The title `text` without the backticks [`title`] leaves out.
pub fn plain_title(text: &str) -> String {
    code_spans(text).0
}

/// `text` without the backticks around code and with each `:name:` out of it as its emoji, and
/// where the code is in it. A backtick without its pair stays.
fn code_spans(text: &str) -> (String, Vec<Range<usize>>) {
    let (mut shown, mut code) = (String::with_capacity(text.len()), Vec::new());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('`') {
        shown.push_str(&with_emoji(before));
        rest = match after.split_once('`') {
            Some((inside, after)) if !inside.trim().is_empty() => {
                let start = shown.len();
                shown.push_str(inside);
                code.push(start..shown.len());
                after
            }
            _ => {
                shown.push('`');
                after
            }
        };
    }
    shown.push_str(&with_emoji(rest));
    (shown, code)
}

/// How many reviewers approve, with a check, and how many ask for changes, with a cross. `None`
/// when no one does either.
pub fn review_counts(reviews: Reviews, cx: &App) -> Option<impl IntoElement + use<>> {
    let theme = cx.theme();
    let counts = [
        (reviews.approved, IconName::CircleCheck, theme.success),
        (reviews.changes_requested, IconName::CircleX, theme.red),
    ];
    (!reviews.is_none()).then(|| {
        h_flex().flex_none().gap_1().children(
            counts
                .into_iter()
                .filter(|(count, ..)| *count > 0)
                .map(|(count, icon, color)| {
                    h_flex()
                        .gap_0p5()
                        .text_color(color)
                        .child(Icon::from(icon).xsmall())
                        .child(count.to_string())
                }),
        )
    })
}

/// A pull request's icon and its color, by its state.
pub fn pull_icon(state: PullState, draft: bool, cx: &App) -> (IconName, Hsla) {
    let theme = cx.theme();
    match (state, draft) {
        (PullState::Open, true) => (IconName::GitPullRequestDraft, theme.muted_foreground),
        (PullState::Open, false) => (IconName::GitPullRequest, theme.success),
        (PullState::Merged, _) => (IconName::GitMerge, theme.info),
        (PullState::Closed, _) => (IconName::GitPullRequestClosed, theme.red),
    }
}

/// A listed pull request's place in its stack on GitHub, as `2/3`. `None` when it is in none.
pub fn stack_mark(place: Option<StackPlace>, cx: &App) -> Option<impl IntoElement + use<>> {
    let place = place?;
    let (at, size) = (place.position, place.size);
    let text = format!("{at} of {size} in stack {}", place.stack);
    Some(
        h_flex()
            .id("stack-mark")
            .debug_selector(|| "stack-mark".into())
            .flex_none()
            .gap_0p5()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::from(IconName::Layers).xsmall())
            .child(format!("{at}/{size}"))
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
            }),
    )
}

/// How long before `now` the RFC 3339 time `at` was, e.g. `3d`; none when it is not one (the
/// recently viewed have none).
pub fn since(at: &str, now: jiff::Timestamp) -> Option<String> {
    let at: jiff::Timestamp = at.parse().ok()?;
    let elapsed = std::time::Duration::try_from(now.duration_since(at)).unwrap_or_default();
    Some(crate::activity::age(elapsed))
}

/// The local day and minute of an RFC 3339 time: `2026-12-12 09:30`.
pub fn moment(at: &str) -> String {
    match at.parse::<jiff::Timestamp>() {
        Ok(time) => (time.to_zoned_datetime(jiff::tz::TimeZone::system()))
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
        Err(_) => at.to_owned(),
    }
}

/// When the RFC 3339 time `at` was, as read at a glance: `3d ago` within a month of `now`, else
/// its day.
pub fn when(at: &str, now: jiff::Timestamp) -> String {
    let within = (at.parse::<jiff::Timestamp>().ok())
        .is_some_and(|at| now.duration_since(at).as_secs() < 30 * 86400);
    match since(at, now).filter(|_| within) {
        Some(age) if age == "now" => "just now".into(),
        Some(age) => format!("{age} ago"),
        None => crate::issue::date(at),
    }
}

/// [`when`] the RFC 3339 time `at` was, with the minute in a tooltip.
pub fn ago(at: &str) -> impl IntoElement + use<> {
    let exact = moment(at);
    div()
        .id(SharedString::from(format!("at-{at}")))
        .flex_none()
        .child(when(at, jiff::Timestamp::now()))
        .tooltip(move |window, cx| {
            gpui::component::tooltip::Tooltip::new(exact.clone()).build(window, cx)
        })
}

/// The lines a change adds and deletes, in their colors.
pub fn line_counts(added: u64, deleted: u64, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    h_flex()
        .debug_selector(|| "line-counts".into())
        .flex_none()
        .gap_1()
        .child((div().text_color(theme.success)).child(format!("+{added}")))
        .child((div().text_color(theme.red)).child(format!("-{deleted}")))
}

/// The icon of a listed pull request's combined check state: a check, a cross, or a clock while
/// they run, saying which in a tooltip. `None` when it has no checks.
pub fn checks_mark(state: Option<&str>, cx: &App) -> Option<impl IntoElement + use<>> {
    let theme = cx.theme();
    let state = state?;
    let (icon, color) = match state {
        "success" => (IconName::Check, theme.success),
        "failure" | "error" => (IconName::X, theme.red),
        _ => (IconName::Clock, theme.warning),
    };
    let text = match detente_core::github::checks_text(state) {
        "checks pass" => "Checks pass",
        "checks fail" => "Checks fail",
        _ => "Checks are running",
    };
    Some(
        div()
            .id("checks")
            .debug_selector(|| "checks".into())
            .flex_none()
            .child(Icon::from(icon).xsmall().text_color(color))
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(text).build(window, cx)
            }),
    )
}

/// A panel named `title` to show with [`over_window`], which has the keys while `focus` does.
pub(crate) fn panel(
    id: &'static str,
    title: impl IntoElement,
    width: gpui::Pixels,
    focus: &gpui::FocusHandle,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let title = div()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(theme.border)
        .child(title);
    v_flex()
        .id(id)
        .debug_selector(move || id.into())
        .occlude()
        .track_focus(focus)
        .key_context(crate::PICKER_CONTEXT)
        .w(width)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded_md()
        .shadow_lg()
        .child(title)
}

/// Whether a button (or a checkbox, a link) within the view that `focus` is of has the focus,
/// as after tab: enter presses it then, and is not for the view's selected row. The view's
/// handler of enter passes it on (`cx.propagate()`), as a handled key presses nothing.
pub(crate) fn on_button(focus: &gpui::FocusHandle, window: &gpui::Window) -> bool {
    !focus.is_focused(window) && !in_text(window)
}

/// Whether a text box or an editor has the focus.
pub(crate) fn in_text(window: &gpui::Window) -> bool {
    let input = |context: &gpui::KeyContext| context.contains("Input");
    window.context_stack().last().is_some_and(input)
}

/// The items of a right-click menu in a group: what each says and does.
pub(crate) type Items = Vec<(&'static str, Box<dyn gpui::Action>)>;

/// The right-click menu of `groups`, for what has the focus.
pub(crate) fn menu_of(groups: Vec<Items>, window: &gpui::Window, cx: &App) -> NativeMenu {
    let groups = groups.into_iter().map(|items| {
        let enabled = items
            .into_iter()
            .map(|(label, action)| (label, true, action));
        enabled.collect()
    });
    fill_menu(NativeMenu::new(), groups.collect(), window, cx)
}

/// Items of a menu: what each says, whether it is enabled, and what it does.
pub(crate) type MaybeItems = Vec<(&'static str, bool, Box<dyn gpui::Action>)>;

/// `menu` with `groups` of items. The kit shows the first key alone of an action's keys, so where
/// there are more the item says them.
pub(crate) fn fill_menu(
    mut menu: NativeMenu,
    groups: Vec<MaybeItems>,
    window: &gpui::Window,
    cx: &App,
) -> NativeMenu {
    let place = window.focused(cx);
    for (i, items) in groups.into_iter().enumerate() {
        if i > 0 {
            menu = menu.separator();
        }
        for (label, enabled, action) in items {
            let binding = (place.as_ref()).and_then(|place| {
                window.highest_precedence_binding_for_action_in(action.as_ref(), place)
            });
            let chord = binding.filter(|binding| binding.keystrokes().len() > 1);
            menu = match chord {
                Some(chord) => {
                    let label = format!("{label} ({})", crate::palette::binding_text(&chord, cx));
                    let name = action.name();
                    menu.menu_with_disabled(label, !enabled, Box::new(crate::DoNamed { name }))
                }
                None => menu.menu_with_disabled(label.to_owned(), !enabled, action),
            };
        }
    }
    menu
}

/// Does what an item of [`fill_menu`] that says its keys itself is for.
pub(crate) fn do_named(named: &crate::DoNamed, window: &mut gpui::Window, cx: &mut App) {
    match cx.build_action(named.name, None) {
        Ok(action) => window.dispatch_action(action, cx),
        Err(error) => log::warn!("{}: {error}", named.name),
    }
}

/// `panel`, `width` wide, over the middle of `window`.
pub(crate) fn over_window(
    panel: gpui::Stateful<gpui::Div>,
    width: gpui::Pixels,
    window: &gpui::Window,
) -> gpui::AnyElement {
    let left = ((window.viewport_size().width - width) / 2.).max(px(0.));
    let placed = gpui::anchored()
        .position(gpui::point(left, px(96.)))
        .snap_to_window()
        .child(panel);
    gpui::deferred(placed).with_priority(1).into_any_element()
}

/// What the button that answers a question does.
pub(crate) trait Answers {
    /// Has a click `act`, but for the second of a double click: the first may have asked the
    /// question, with this button where that click was.
    fn on_answer(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self;
}

impl Answers for Button {
    fn on_answer(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click(move |event, window, cx| match event.click_count() {
            0 | 1 => act(event, window, cx),
            _ => cx.stop_propagation(),
        })
    }
}

/// Whether `event` on a link follows it: not a right-click or a long press.
pub(crate) fn clicked(event: &gpui::ClickEvent) -> bool {
    match event {
        gpui::ClickEvent::Mouse(click) => {
            matches!(
                click.up.button,
                gpui::MouseButton::Left | gpui::MouseButton::Middle
            )
        }
        gpui::ClickEvent::Keyboard(_) => true,
        gpui::ClickEvent::Touch(click) => !click.long_press,
    }
}

/// Where link `url` goes, relative to page `base` when it is relative: only `http`, `https`,
/// and `mailto` ones.
pub(crate) fn link_target(url: &str, base: Option<&str>) -> Option<String> {
    let url = url.trim();
    let scheme = (url.split_once(':').map(|(s, _)| s)).filter(|s| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    if let Some(scheme) = scheme {
        let web = ["http", "https", "mailto"]
            .iter()
            .any(|w| scheme.eq_ignore_ascii_case(w));
        return web.then(|| url.to_owned());
    }
    let base = base?;
    let scheme_end = base.find("://")?;
    if let Some(rest) = url.strip_prefix("//") {
        return Some(format!("{}//{rest}", &base[..=scheme_end]));
    }
    let page = base.split(['#', '?']).next().unwrap_or(base);
    let host = scheme_end + 3;
    let origin_end = page[host..].find('/').map_or(page.len(), |i| host + i);
    let (origin, page_path) = page.split_at(origin_end);
    if url.starts_with('#') || url.starts_with('?') {
        return Some(format!("{page}{url}"));
    }
    let (dir, rest) = match url.strip_prefix('/') {
        Some(rest) => ("", rest),
        None => (page_path.rsplit_once('/').map_or("", |(dir, _)| dir), url),
    };
    let (path, tail) = rest.split_at(rest.find(['?', '#']).unwrap_or(rest.len()));
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let slash = if path.ends_with('/') && !parts.is_empty() {
        "/"
    } else {
        ""
    };
    Some(format!("{origin}/{}{slash}{tail}", parts.join("/")))
}

/// `name` cut after `most` characters, for a button's label.
pub(crate) fn cut_name(name: &str, most: usize) -> String {
    match name.char_indices().nth(most) {
        Some((end, _)) => format!("{}...", &name[..end]),
        None => name.to_owned(),
    }
}

/// The middle of a side panel's section: it scrolls when there is not room for all of it, so that
/// the section's heading and [`section_foot`] stay in view. It is scrolled to its start for each
/// new `id`.
pub(crate) fn section_body(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    (v_flex().id(id))
        .flex_shrink(1.)
        .min_h_0()
        .overflow_y_scroll()
}

/// What can be done in a side panel's section, under its [`section_body`].
pub(crate) fn section_foot(cx: &App) -> gpui::Div {
    (v_flex().flex_none().gap_2().pt_2())
        .border_t_1()
        .border_color(cx.theme().border)
}

/// The foot of a section that the agent took back while the user wrote in its box, `text`: what
/// they wrote stays there until they press Close.
pub(crate) fn withdrawn(
    said: &'static str,
    text: &Entity<TextareaState>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui::Div {
    let said = div().text_sm().text_color(cx.theme().warning).child(said);
    let close = Button::new("close-withdrawn")
        .label("Close")
        .debug_selector(|| "close-withdrawn".into())
        .on_click(close);
    section_foot(cx)
        .child(said)
        .child(Textarea::new(text))
        .child(h_flex().child(close))
}

/// The text written in `text`, trimmed, when there is any.
pub(crate) fn written(text: &Entity<TextareaState>, cx: &App) -> Option<String> {
    let text = text.read(cx).value().trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Whether `text` has the focus.
pub(crate) fn focused(text: &Entity<TextareaState>, window: &Window, cx: &App) -> bool {
    text.focus_handle(cx).is_focused(window)
}

/// "2 of 3" between buttons to the previous and next `what`, for a panel showing one of
/// several. `at` is the shown one's position, from 0.
pub(crate) fn pager(
    what: &'static str,
    at: usize,
    count: usize,
    previous: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    next: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let button = |way: &'static str, label: &'static str, icon: IconName| {
        let id = SharedString::from(format!("{way}-{what}"));
        let selector = id.to_string();
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(icon)
            .tooltip(SharedString::from(format!("{label} {what}")))
            .debug_selector(move || selector)
    };
    h_flex()
        .gap_1()
        .items_center()
        .child(button("previous", "Previous", IconName::ChevronLeft).on_click(previous))
        .child(format!("{} of {count}", at + 1))
        .child(button("next", "Next", IconName::ChevronRight).on_click(next))
}

/// `styles` with `fills` over them, both in order and apart. Where they overlap the fill's color
/// is the background: `gpui::combine_highlights` alone takes either's.
pub(crate) fn fill_over(
    styles: Vec<(Range<usize>, HighlightStyle)>,
    fills: Vec<(Range<usize>, Hsla)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if fills.is_empty() {
        return styles;
    }
    let mut under = Vec::with_capacity(styles.len());
    for (range, style) in styles {
        let mut start = range.start;
        for (fill, _) in &fills {
            let (from, to) = (fill.start.max(start), fill.end.min(range.end));
            if from < to {
                under.push((start..from, style));
                let plain = HighlightStyle {
                    background_color: None,
                    ..style
                };
                under.push((from..to, plain));
                start = to;
            }
        }
        under.push((start..range.end, style));
    }
    let fills = fills.into_iter().map(|(range, color)| {
        let fill = HighlightStyle {
            background_color: Some(color),
            ..Default::default()
        };
        (range, fill)
    });
    gpui::combine_highlights(under, fills).collect()
}

/// Half as many of `list`'s `rows` as are in view.
pub(crate) fn half_page(list: &gpui::UniformListScrollHandle, rows: usize) -> isize {
    let shown = list.0.borrow().last_item_size.map_or(0., |size| {
        let row = size.contents.height / rows.max(1) as f32;
        size.item.height / row.max(gpui::px(1.))
    });
    ((shown / 2.) as isize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_file_names_what_changed_of_its_path() {
        let from = |from: &str, to: &str| moved_from(Path::new(from), Path::new(to));
        assert_eq!(from("src/old/a.rs", "src/new/a.rs"), "src/old/");
        assert_eq!(from("src/a.rs", "src/b.rs"), "a.rs");
        assert_eq!(from("src/old/a.rs", "src/new/b.rs"), "src/old/a.rs");
        assert_eq!(from("a.rs", "src/a.rs"), "a.rs");
        assert_eq!(from("a.rs", "b.rs"), "a.rs");
    }

    #[test]
    fn a_long_name_is_cut() {
        assert_eq!(cut_name("fix/caf\u{e9}", 8), "fix/caf\u{e9}");
        assert_eq!(cut_name("fix/caf\u{e9}s", 8), "fix/caf\u{e9}...");
    }

    #[test]
    fn the_first_parts_with_room_are_shown() {
        let widths = [40., 20., 30.].map(px);
        let fit = |room: f32| that_fit(&widths, px(10.), px(4.), px(room));
        // All of them: 90 and two gaps of 4.
        assert_eq!((fit(98.), fit(200.)), (3, 3));
        // What stands for the others, a gap, and the first: 54. With the next: 78.
        assert_eq!((fit(90.), fit(78.), fit(70.), fit(54.)), (2, 2, 1, 1));
        assert_eq!((fit(40.), fit(0.)), (0, 0));
        assert_eq!(that_fit(&[], px(10.), px(4.), px(0.)), 0);
    }

    #[test]
    fn code_in_a_title_loses_its_backticks() {
        let spans = |text: &str| {
            let (shown, code) = code_spans(text);
            let code: Vec<String> = code.into_iter().map(|at| shown[at].to_owned()).collect();
            (shown, code)
        };
        let code = |code: &[&str]| code.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        for (text, shown, inside) in [
            ("plain", "plain", &[][..]),
            (
                "Speed up `gh é` and `b`",
                "Speed up gh é and b",
                &["gh é", "b"],
            ),
            ("`a`", "a", &["a"]),
            ("an odd ` one", "an odd ` one", &[]),
            ("none in `` here", "none in `` here", &[]),
        ] {
            assert_eq!(spans(text), (shown.to_owned(), code(inside)), "{text}");
        }
    }

    #[test]
    fn links_go_to_the_web_relative_to_their_page() {
        let page = Some("https://github.com/o/r/pull/12");
        let to = |url: &str| link_target(url, page);
        assert_eq!(to("https://x.y/z").as_deref(), Some("https://x.y/z"));
        assert_eq!(to("mailto:a@b.c").as_deref(), Some("mailto:a@b.c"));
        assert_eq!(to("file:///etc/passwd"), None);
        assert_eq!(to("smb://host/share"), None);
        assert_eq!(to("javascript:alert(1)"), None);
        assert_eq!(
            to("../blob/main/y.md").as_deref(),
            Some("https://github.com/o/r/blob/main/y.md")
        );
        assert_eq!(
            to("docs/x.md").as_deref(),
            Some("https://github.com/o/r/pull/docs/x.md")
        );
        assert_eq!(
            to("/o/r/issues/3").as_deref(),
            Some("https://github.com/o/r/issues/3")
        );
        assert_eq!(
            to("#issuecomment-1").as_deref(),
            Some("https://github.com/o/r/pull/12#issuecomment-1")
        );
        assert_eq!(
            to("//example.com/a").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(link_target("docs/x.md", None), None, "relative to no page");
    }

    #[test]
    fn a_fill_is_over_the_background_under_it() {
        let (word, found) = (gpui::red(), gpui::blue());
        let style = |background| HighlightStyle {
            background_color: background,
            color: Some(gpui::green()),
            ..Default::default()
        };
        let styles = vec![(0..6, style(Some(word))), (8..10, style(None))];
        let over = fill_over(styles.clone(), vec![(2..4, found), (5..9, found)]);
        let shown: Vec<_> = (over.into_iter())
            .map(|(r, s)| (r, s.background_color, s.color.is_some()))
            .collect();
        assert_eq!(
            shown,
            [
                (0..2, Some(word), true),
                (2..4, Some(found), true),
                (4..5, Some(word), true),
                (5..6, Some(found), true),
                (6..8, Some(found), false),
                (8..9, Some(found), true),
                (9..10, None, true),
            ]
        );
        assert_eq!(fill_over(styles.clone(), Vec::new()), styles);
    }

    #[test]
    fn rows_say_how_long_ago_they_were_updated() {
        let now = "2026-12-19T12:00:00Z".parse().unwrap();
        let since = |at: &str| since(at, now);
        assert_eq!(since("2026-12-19T11:57:00Z").as_deref(), Some("3m"));
        assert_eq!(since("2026-12-16T11:00:00Z").as_deref(), Some("3d"));
        assert_eq!(since("2026-09-01T00:00:00Z").as_deref(), Some("3mo"));
        assert_eq!(since("2024-12-01T00:00:00Z").as_deref(), Some("2y"));
        // GitHub's clock ahead of this one.
        assert_eq!(since("2026-12-19T12:00:30Z").as_deref(), Some("now"));
        assert_eq!(since(""), None);
    }

    #[test]
    fn a_time_long_ago_is_said_as_its_day() {
        let now = "2026-12-19T12:00:00Z".parse().unwrap();
        assert_eq!(when("2026-12-19T11:59:58Z", now), "just now");
        assert_eq!(when("2026-12-16T11:00:00Z", now), "3d ago");
        assert_eq!(when("2026-10-02T12:00:00Z", now), "2026-10-02");
        assert_eq!(when("t", now), "t");
    }
}
