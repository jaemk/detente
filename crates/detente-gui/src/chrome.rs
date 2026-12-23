//! Small pieces drawn the same way across views: a path as a breadcrumb, the status bar, a
//! chip, and an avatar.

use std::ops::Range;
use std::path::{Path, PathBuf};

use detente_core::github::{PullState, Reviews, StackPlace};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::native_menu::NativeMenu;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClickEvent, HighlightStyle, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

/// `path` (from the repository at `root`) as its directories, muted, each followed by a
/// chevron, then its file name. Clicking a part shows it in the file tree (`RevealPath`); a
/// right-click offers to copy the path, absolute or from the root, or to reveal the file.
pub fn breadcrumb(root: &Path, path: &Path, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (muted, fg) = (theme.muted_foreground, theme.foreground);
    let parts: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let last = parts.len().saturating_sub(1);
    let (absolute, relative) = (root.join(path), path.to_path_buf());
    h_flex()
        .id("breadcrumb")
        .min_w_0()
        .gap_1()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            let text = |path: &Path| crate::CopyText {
                text: path.to_string_lossy().into_owned(),
            };
            let reveal = crate::RevealPath {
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
        .children(parts.into_iter().enumerate().map(move |(at, part)| {
            let to: PathBuf = path.components().take(at + 1).collect();
            let dir = at != last;
            let name = div()
                .id(("crumb", at))
                .flex_none()
                .cursor_pointer()
                .hover(|d| d.underline())
                .child(part)
                .on_click(move |_, window, cx| {
                    let reveal = crate::RevealPath {
                        path: to.clone(),
                        dir,
                    };
                    window.dispatch_action(Box::new(reveal), cx);
                });
            if !dir {
                h_flex().min_w_0().child(name.text_color(fg))
            } else {
                h_flex()
                    .flex_none()
                    .gap_1()
                    .text_color(muted)
                    .child(name)
                    .child(
                        Icon::from(IconName::ChevronRight)
                            .xsmall()
                            .text_color(muted.opacity(0.6)),
                    )
            }
        }))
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
}

/// The right end of a status bar: `place`, the cursor's (`Ln 4, Col 9`), then the file's
/// language and line ending, muted.
pub fn status_end(place: impl IntoElement, kind: FileKind, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .flex_none()
        .ml_auto()
        .gap_3()
        .child(place)
        .when(!kind.language.is_empty(), |d| {
            d.child(div().text_color(muted).child(kind.language)).child(
                div().text_color(muted).child(match kind.crlf {
                    true => "CRLF",
                    false => "LF",
                }),
            )
        })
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
pub fn chip(text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(6.))
        .rounded_sm()
        .text_xs()
        .bg(color.opacity(0.15))
        .text_color(color)
        .child(text.into())
}

/// What stands for an open or closed issue, and its color.
pub fn issue_icon(open: bool, cx: &App) -> (IconName, Hsla) {
    match open {
        true => (IconName::CircleDot, cx.theme().success),
        false => (IconName::CircleCheck, cx.theme().info),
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
        .child(name.into())
}

/// The state of a pull request or an issue, as its page says it.
pub fn state(icon: IconName, name: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    h_flex()
        .flex_none()
        .gap_1()
        .px(px(6.))
        .py(px(1.))
        .rounded_full()
        .bg(color.opacity(0.15))
        .text_color(color)
        .text_xs()
        .child(Icon::from(icon).xsmall())
        .child(name.into())
}

/// The title of a pull request or an issue, with what is between backticks as code.
pub fn title(text: &str, cx: &App) -> gpui::StyledText {
    let (text, code) = code_spans(text);
    let style = HighlightStyle {
        background_color: Some(cx.theme().muted_foreground.opacity(0.15)),
        ..Default::default()
    };
    gpui::StyledText::new(text).with_highlights(code.into_iter().map(|at| (at, style)))
}

/// The title `text` without the backticks [`title`] leaves out.
pub fn plain_title(text: &str) -> String {
    code_spans(text).0
}

/// `text` without the backticks around code, and where the code is in it. One without its pair
/// stays.
fn code_spans(text: &str) -> (String, Vec<Range<usize>>) {
    let (mut shown, mut code) = (String::with_capacity(text.len()), Vec::new());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('`') {
        shown.push_str(before);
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
    shown.push_str(rest);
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
    title: &'static str,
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
    let typing = |context: &gpui::KeyContext| context.contains("Input");
    !focus.is_focused(window) && !window.context_stack().last().is_some_and(typing)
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

/// `view` opening its links only on the web or as mail, those relative to `base` (the page
/// its text is from, e.g. a pull request's URL) resolved against it; others, such as
/// `file:` links or ones relative to no page, do nothing.
pub fn web_links(
    view: gpui::component::text::TextView,
    base: Option<String>,
) -> gpui::component::text::TextView {
    view.on_link_click(
        move |url, event, _, cx| match link_target(url, base.as_deref()) {
            Some(target) if clicked(event) => cx.open_url(&target),
            Some(_) => {}
            None => log::info!("not opened: {url}"),
        },
    )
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

/// Markdown from GitHub page `page` (a pull request's or an issue's URL), its `#N` and `@name`
/// linked and its links opening as [`web_links`] does.
pub fn github_markdown(
    id: impl Into<gpui::ElementId>,
    markdown: &str,
    page: &str,
) -> gpui::component::text::TextView {
    let linked = detente_core::github::link_references(markdown, page);
    let view = gpui::component::text::TextView::markdown(id, linked)
        .image_source(crate::web_pictures::source);
    web_links(view, Some(page.to_owned()))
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

#[cfg(test)]
mod tests {
    use super::*;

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
