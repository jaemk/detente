//! Markdown as the app draws it: what agents write, and what is written on GitHub, with its
//! alerts (`> [!NOTE]`) and its `<details>`, which show only their summary until clicked.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher as _};
use std::sync::OnceLock;

use detente_core::github::{DETAILS, Details, fold_details, link_references, task_at};
use gpui::component::highlighter::LanguageRegistry;
use gpui::component::text::{
    MarkdownExtensions, MarkdownNode, TextView, TextViewStyle, markdown_ast,
};
use gpui::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui::{
    AnyElement, App, ClickEvent, ElementId, Global, Hsla, MouseButton, SharedString,
    StyleRefinement, Window, div, prelude::*, px, rems,
};

use crate::chrome::{CopyButton, clicked, link_target};

/// How many texts [`linked`] keeps.
const KEPT: usize = 512;

/// One of GitHub's alerts: the name in its marker, its title, its icon's path, and its color.
type Alert = (&'static str, &'static str, &'static str, fn(&App) -> Hsla);

/// GitHub's alerts.
const ALERTS: [Alert; 5] = [
    ("note", "Note", "icons/info.svg", |cx| cx.theme().blue),
    ("tip", "Tip", "icons/lightbulb.svg", |cx| cx.theme().success),
    (
        "important",
        "Important",
        "icons/message-square-warning.svg",
        |cx| cx.theme().magenta,
    ),
    ("warning", "Warning", "icons/triangle-alert.svg", |cx| {
        cx.theme().warning
    }),
    ("caution", "Caution", "icons/octagon-alert.svg", |cx| {
        cx.theme().danger
    }),
];

/// The `<details>` clicked open, or closed when they say to be open, by the hash of each.
#[derive(Default)]
struct Turned(HashSet<u64>);

impl Global for Turned {}

/// `markdown` of an agent's or the app's own, whose links open as those of [`github`] do.
pub(crate) fn text(id: impl Into<ElementId>, markdown: &str) -> TextView {
    github(id, markdown, "")
}

/// Markdown from GitHub page `page` (a pull request's or an issue's URL), with what it names
/// linked. Its links, those relative to `page` resolved against it, open here when the app shows
/// what they are to, else on the web or as mail; others, such as `file:` links, do nothing.
pub fn github(id: impl Into<ElementId>, markdown: &str, page: &str) -> TextView {
    let base = page.to_owned();
    styled(TextView::markdown(id, linked(markdown, page)))
        .image_source(crate::web_pictures::source)
        .on_link_click(
            move |url, event, window, cx| match link_target(url, Some(&base)) {
                Some(url) if clicked(event) => open(url, event, window, cx),
                Some(_) => {}
                None => log::info!("not opened: {url}"),
            },
        )
}

/// [`text`] a language server says of a name, in a panel by it: compact, its signatures as plain
/// lines, for the panel is a box already.
pub(crate) fn hover(id: impl Into<ElementId>, markdown: &str, cx: &App) -> TextView {
    let signature = StyleRefinement::default()
        .bg(cx.theme().transparent)
        .p_0()
        .border_0()
        .rounded_none();
    let style = TextViewStyle::default()
        .paragraph_gap(rems(0.5))
        .heading_font_size(|_, base| base)
        .code_block(signature);
    text(id, markdown)
        .style(style)
        .code_block_actions(|_, _, _| gpui::Empty)
}

/// [`github`] of a description the viewer may edit: a click on the box of a task calls `tick` with
/// which one it is ([`Task::new`](detente_core::github::Task::new)), and whether it is to be ticked.
pub(crate) fn with_tasks(
    id: impl Into<ElementId>,
    markdown: &str,
    page: &str,
    tick: impl Fn(usize, bool, &mut Window, &mut App) + Send + Sync + 'static,
) -> TextView {
    let drawn = linked(markdown, page);
    github(id, markdown, page).on_task_toggle(move |event, window, cx| {
        if let Some(nth) = task_at(&drawn, event.marker_range().start) {
            tick(nth, event.checked(), window, cx);
        }
    })
}

/// Opens `url`, clicked with `event`: in the app when it shows what is there, unless clicked with
/// the middle button or secondary held, else in the browser.
pub(crate) fn open(url: String, event: &ClickEvent, window: &mut Window, cx: &mut App) {
    let middle =
        matches!(event, ClickEvent::Mouse(click) if click.up.button == MouseButton::Middle);
    match middle || event.modifiers().secondary(cx) {
        true => cx.open_url(&url),
        false => crate::links::go_to(url, window, cx),
    }
}

/// `view` with alerts, `<details>`, and code drawn as the app does, code with a button that copies
/// it.
pub(crate) fn styled(view: TextView) -> TextView {
    static EXTENSIONS: OnceLock<MarkdownExtensions> = OnceLock::new();
    // Without a padding the box behind code is measured by the font's capitals, whose height
    // some fonts do not give (DejaVu Sans Mono): it then covers the lower half of the text.
    let code = StyleRefinement::default().pt(px(0.)).pb(px(0.));
    // In a block it is as large as in text, not as in the files, which has a setting of its own.
    let block = StyleRefinement::default().text_size(rems(0.875));
    view.inline_code_style(code)
        .style(TextViewStyle::default().code_block(block))
        .code_block_actions(|block, _, cx| {
            // In place of the language the block names in this corner.
            let lang = block.lang().filter(|lang| !lang.is_empty());
            let lang = lang.map(|lang| {
                let muted = cx.theme().muted_foreground;
                div().text_xs().text_color(muted).child(lang)
            });
            h_flex()
                .gap_1()
                .children(lang)
                .child(CopyButton::new("copy-code", block.code()))
        })
        .markdown_extensions(EXTENSIONS.get_or_init(extensions).clone())
}

/// `markdown` of `page` as it is given to be drawn. Views draw it anew each frame, so the texts
/// drawn last are kept.
fn linked(markdown: &str, page: &str) -> SharedString {
    thread_local! {
        static LINKED: RefCell<HashMap<u64, SharedString>> = RefCell::default();
    }
    let tickets = crate::links::tickets();
    let key = hash((markdown, page, &tickets));
    LINKED.with_borrow_mut(|kept| {
        if let Some(text) = kept.get(&key) {
            return text.clone();
        }
        if kept.len() >= KEPT {
            kept.clear();
        }
        let text: SharedString =
            link_references(&fold_details(markdown, page), page, &tickets).into();
        kept.insert(key, text.clone());
        text
    })
}

fn hash(of: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

fn extensions() -> MarkdownExtensions {
    let extensions = MarkdownExtensions::default()
        .block_parser(|node, _| {
            let markdown_ast::Node::Code(code) = node else {
                return None;
            };
            let named = code.lang.as_deref() == Some(DETAILS);
            let details = named.then(|| Details::parse(&code.value))??;
            let (text, source) = (details.summary.clone(), details.source());
            Some(
                MarkdownNode::new(DETAILS, details)
                    .text(text)
                    .markdown(source),
            )
        })
        .block_renderer(DETAILS, details);
    (ALERTS.into_iter()).fold(extensions, |all, (name, title, icon, color)| {
        all.block_surface(name, move |_, cx| alert(title, icon, color(cx)))
    })
}

/// What an alert's text is put in, under its title.
fn alert(title: &'static str, icon: &'static str, color: Hsla) -> gpui::Div {
    v_flex()
        .w_full()
        .gap_1()
        .pl_3()
        .pr_2()
        .py_1()
        .border_l_2()
        .border_color(color)
        .bg(crate::chrome::tint(color, 0.06))
        .child(
            h_flex()
                .gap_1()
                .text_color(color)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(Icon::empty().path(icon).small())
                .child(title),
        )
}

/// A `<details>`: its summary, and under it what it holds while it is open.
fn details(node: &MarkdownNode, _: &mut Window, cx: &mut App) -> AnyElement {
    let Some(details) = node.data::<Details>() else {
        return div().into_any_element();
    };
    let at = node.source_range().map_or(0, |range| range.start);
    let key = hash((&details.page, at, &details.summary, &details.body));
    let turned = (cx.try_global::<Turned>()).is_some_and(|turned| turned.0.contains(&key));
    let open = details.open != turned;
    let chevron = match open {
        true => IconName::ChevronDown,
        false => IconName::ChevronRight,
    };
    let theme = cx.theme();
    let selector = format!("details-{}", details.summary);
    let summary = github(("summary", key), &details.summary, &details.page).selectable(false);
    let heading = h_flex()
        .id(("details", key))
        .debug_selector(move || selector)
        .gap_1()
        .items_start()
        .rounded_sm()
        .cursor_pointer()
        .hover(|d| d.bg(theme.list_hover))
        .on_click(move |_, window, cx| {
            let turned = &mut cx.default_global::<Turned>().0;
            if !turned.remove(&key) {
                turned.insert(key);
            }
            window.refresh();
        })
        .child(
            div()
                .flex_none()
                .pt(px(6.))
                .text_color(theme.muted_foreground)
                .child(Icon::from(chevron).xsmall()),
        )
        .child(div().flex_1().min_w_0().child(summary));
    v_flex()
        .w_full()
        .gap_1()
        .child(heading)
        .when(open && !details.body.is_empty(), |d| {
            let body = github(("body", key), &details.body, &details.page);
            d.child(div().pl(px(18.)).child(body))
        })
        .into_any_element()
}

/// Has each paragraph, item, and heading of a Markdown file's source colored by itself: read as
/// one text, a backtick without its other took the rest of the file, and a long file had no time
/// for any.
pub(crate) fn color_by_paragraph() {
    let registry = LanguageRegistry::singleton();
    let together = "(#set! injection.combined)";
    if let Some(mut markdown) = registry.language("markdown")
        && markdown.injections.contains(together)
    {
        markdown.injections = markdown.injections.replace(together, "").into();
        registry.register("markdown", &markdown);
    }
}

#[cfg(test)]
mod tests {
    use gpui::prelude::*;
    use gpui::{AssetSource as _, TestAppContext, Window, div, px};

    struct Shown;

    impl Render for Shown {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let text = super::text("text", "Text\n\n```\na\nb\nc\n```\n");
            div().child(div().debug_selector(|| "text".into()).child(text))
        }
    }

    #[gpui::test]
    fn each_paragraph_of_a_source_is_colored_by_itself(cx: &mut TestAppContext) {
        use gpui::component::ActiveTheme as _;
        use gpui::component::highlighter::SyntaxHighlighter;

        cx.update(crate::init);
        let items = "- an item with `some` code\n".repeat(1500);
        let text = format!("One ` alone.\n\nThen `first` here.\n\n{items}- and `last` too\n");
        let mut highlighter = SyntaxHighlighter::new("markdown");
        // With as long for a part as an editor gives it.
        let took = std::time::Duration::from_secs(20);
        assert!(highlighter.update(None, &ropey::Rope::from_str(&text), Some(took)));
        cx.update(|cx| {
            let color = |word: &str| {
                let at = text.find(word).unwrap();
                let range = at..at + word.len();
                let styles = highlighter.styles(&range, &*cx.theme().highlight_theme);
                styles.first().and_then(|(_, style)| style.color)
            };
            assert_eq!(color("Then"), color("alone"));
            assert_ne!(color("first"), color("Then"));
            assert_eq!(color("last"), color("first"));
        });
    }

    #[gpui::test]
    fn a_code_block_is_as_large_as_its_text_and_not_as_code_in_files(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Shown);
        let mut height = |settings: &str| {
            let settings = detente_core::settings::Settings::parse(settings).unwrap();
            cx.update(|window, cx| {
                crate::settings::set(settings, cx);
                window.refresh();
            });
            cx.run_until_parked();
            cx.debug_bounds("text").unwrap().size.height
        };
        let of_default = height("");
        assert!(of_default > px(40.), "{of_default:?}");
        assert_eq!(height("[font]\ncode_size = 40\n"), of_default);
    }

    #[test]
    fn the_icons_of_alerts_load() {
        for (_, _, icon, _) in super::ALERTS {
            assert!(
                crate::assets::Assets.load(icon).unwrap().is_some(),
                "{icon}"
            );
        }
    }
}
