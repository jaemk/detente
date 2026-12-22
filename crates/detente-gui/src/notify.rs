//! Desktop notifications (WORKSP-7): sent about a window that is not active, for a question,
//! tour, or patch from the agent, and when the checks of its pull request finish. Clicking one
//! activates the window and shows what it is about. What others did on GitHub is in
//! [`crate::news`].

use gpui::{App, Global, SystemNotification};

use crate::instance::Instance;
use crate::workspace::Workspace;

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subject {
    Question(u64),
    Tour(u64),
    Patch(u64),
    /// A pull request, by number.
    Pull(u64),
}

impl Subject {
    fn parts(self) -> (&'static str, u64) {
        match self {
            Subject::Question(id) => ("question", id),
            Subject::Tour(id) => ("tour", id),
            Subject::Patch(id) => ("patch", id),
            Subject::Pull(number) => ("pull", number),
        }
    }
}

/// The notification's tag, `window-ID/KIND-ID`: a newer one with the same tag replaces it.
fn tag(window: u64, subject: Subject) -> String {
    let (kind, id) = subject.parts();
    format!("window-{window}/{kind}-{id}")
}

/// The window and subject of `tag`, as [`tag`] writes it.
fn parse(tag: &str) -> Option<(u64, Subject)> {
    let (window, subject) = tag.strip_prefix("window-")?.split_once('/')?;
    let (kind, id) = subject.split_once('-')?;
    let id = id.parse().ok()?;
    let subject = match kind {
        "question" => Subject::Question(id),
        "tour" => Subject::Tour(id),
        "patch" => Subject::Patch(id),
        "pull" => Subject::Pull(id),
        _ => return None,
    };
    Some((window.parse().ok()?, subject))
}

/// Notifies about `subject` in workspace window `window`, unless that window is `active` or the
/// settings turn notifications of its kind off.
pub(crate) fn notify(
    active: bool,
    window: u64,
    subject: Subject,
    title: &str,
    body: &str,
    cx: &mut App,
) {
    let settings = &crate::settings::settings(cx).notify;
    let on = match subject {
        Subject::Pull(_) => settings.checks,
        _ => settings.agent,
    };
    if active || !on {
        return;
    }
    listen(cx);
    cx.show_system_notification(SystemNotification {
        tag: tag(window, subject).into(),
        title: title.to_string().into(),
        body: body.to_string().into(),
        actions: Vec::new(),
    });
}

struct Listening;

impl Global for Listening {}

/// Takes clicks on notifications, from the first one sent.
pub(crate) fn listen(cx: &mut App) {
    if cx.has_global::<Listening>() {
        return;
    }
    cx.set_global(Listening);
    cx.on_system_notification_response(|response, cx| clicked(&response.tag, cx));
}

/// Activates the window the tag names, and shows what it is about. Nothing happens when the
/// window was closed.
fn clicked(tag: &str, cx: &mut App) {
    if let Some(about) = crate::news::About::read(tag) {
        return crate::news::clicked(about, cx);
    }
    let Some((id, subject)) = parse(tag) else {
        return;
    };
    let target = cx.try_global::<Instance>().and_then(|instance| {
        let mut windows = instance.windows.iter();
        windows.find(|w| w.workspace.read(cx).id == id).cloned()
    });
    let Some(target) = target else {
        return;
    };
    cx.activate(true);
    let _ = target.handle.update(cx, |_, window, cx| {
        window.activate_window();
        target.workspace.update(cx, |ws: &mut Workspace, cx| {
            ws.show_notified(subject, window, cx)
        });
    });
}
