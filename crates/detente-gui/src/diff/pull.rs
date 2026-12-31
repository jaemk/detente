//! A diff view of a pull request (REVIEW-1): the state it keeps for it, reading it again when
//! it changes on GitHub, its review threads and their replies, and files marked viewed.

use detente_core::github::{MergeState, Texts};
use detente_core::outbox::{Sending, Write};
use gpui::ScrollHandle;
use gpui::component::spinner::Spinner;

use super::*;

/// Whether checks in `state` passed, once they finished.
fn checks_passed(state: &str) -> Option<bool> {
    match state {
        "success" => Some(true),
        "failure" | "error" => Some(false),
        _ => None,
    }
}

/// The notice when a change on GitHub is not read, as something is being written.
const CHANGED: &str = "the pull request changed on GitHub; Refresh reads it";

/// How a view was when it began to read its pull request again.
struct Asked {
    /// How many writes it had counted.
    writes: u64,
    /// When it had seen the pull request change last.
    seen: Option<String>,
    /// What held reading it already: it was asked for all the same.
    holding: Holding,
}

/// What a view is in the middle of that holds reading its pull request again: showing what was
/// read would drop it, or may miss it.
struct Holding {
    /// The commits the diff is limited to, or is about to be.
    range: Option<(String, Option<String>)>,
    /// Whether a reply is written, a comment is, the title and description are, a comment is
    /// edited, one of these is being sent, and any write runs.
    rest: [bool; 6],
}

impl Holding {
    /// Whether something does.
    fn any(&self) -> bool {
        self.range.is_some() || self.rest.contains(&true)
    }

    /// Whether something does that did not `before`.
    fn began_since(&self, before: &Holding) -> bool {
        let limited = self.range.is_some() && self.range != before.range;
        let mut rest = self.rest.iter().zip(before.rest);
        limited || rest.any(|(now, before)| *now && !before)
    }
}

/// What a [`DiffView`] keeps for its pull request; unused for other diffs.
pub struct PullViewState {
    /// The language server on its code (NAVIGA-8).
    pub server: super::pull_server::PullServer,
    /// Where each of the pull request's files is in its `files`, by path.
    pub(super) pull_files: HashMap<String, usize>,
    /// Why the last change sent to GitHub failed, or reading the pull request again.
    pub sync_error: Option<String>,
    /// What the last read that failed had `sync_error` say.
    read_failed: Option<String>,
    /// The thread (an index into the pull request's) the reply box is open on.
    pub replying: Option<usize>,
    /// Text typed in reply boxes no longer open, by thread node id.
    pub replies: HashMap<String, String>,
    /// Whether the reply box is in the conversation panel rather than under the thread's lines.
    pub reply_in_panel: bool,
    /// Threads open in the conversation panel's list, by node id (REVIEW-5).
    pub panel_threads: HashSet<String>,
    /// Which threads the panels list, and NextComment goes through.
    pub threads_of: ThreadsOf,
    /// Whether the conversation lists every resolved thread, when there are many of them.
    pub(super) resolved_shown: bool,
    /// Whether the conversation lists every skipped check, when there are many of them.
    pub(super) done_checks_shown: bool,
    /// The thread last gone to, by node id, with the file and the cursor's row it left them at:
    /// while those stay, the next one is counted from it.
    pub(super) at_thread: Option<(String, PathBuf, usize)>,
    /// The first row of each thread on the shown file's rows, with its index, as last laid out.
    pub(super) thread_rows: Vec<(usize, usize)>,
    /// What the view waits for while its pull request opens, until its diff shows.
    pub opening: Option<Opening>,
    /// Where to go once it is read.
    pub(super) go_to: Option<GoTo>,
    /// Where the user was when they left it, until its diff shows there.
    pub(super) left: Option<detente_core::saved::Left>,
    /// The head it was shown at then.
    pub(super) left_head: Option<String>,
    /// What changed since, when something did.
    pub since_left: Option<SinceLeft>,
    /// How many files changed since the viewer's review, once counted; none when it is of the
    /// head.
    pub since_review: Option<usize>,
    /// The open pull requests it is stacked with, once read.
    pub stack: detente_core::github::Stack,
    /// The Actions runs of its head that wait for a person, once read (REVIEW-14).
    pub waiting_runs: Vec<detente_core::github::ActionRun>,
    /// Its milestone, links, and notifications (REVIEW-15).
    pub about: Option<Entity<crate::about_card::AboutCard>>,
    /// The pull request to review next, once the review of this one is sent.
    pub next_review: Option<crate::pulls::NextUp>,
    /// Whether what is said on the pull request (its threads and timeline) and what is past the
    /// first 100 of its files and checks is still to be read, or could not be.
    pub partial: bool,
    /// Whether the pull request is being read, for the first time or again.
    pub refreshing: bool,
    /// The pull request's earlier heads, fetched after its diff shows.
    pub earlier: Earlier,
    /// Counts each write to GitHub's start and end, and is held by each write in flight: a
    /// refresh that read the pull request while one ran may be missing it.
    pub(super) writes: Rc<std::cell::Cell<u64>>,
    /// When GitHub last said the pull request changed, to tell when it did again.
    pub updated_seen: Option<String>,
    /// Whether a change on GitHub waits for what held it (see [`DiffView::polled`]) to end.
    pub held: bool,
    /// Whether that is a comment or review whose answer was lost, which its box does not hold.
    pub(super) lost: bool,
    /// Whether the loop checking for a change on GitHub is going.
    pub(super) polling: bool,
    /// Whether a check is out.
    pub(super) asking: bool,
    /// The ticks of the loop so far.
    ticks: u64,
    /// Whether the checks were seen to finish in the background, and the pull request is not
    /// read since.
    checks_told: bool,
    /// Resolved threads shown in full, by node id; the others show one line (REVIEW-4).
    pub expanded: HashSet<String>,
    /// The box a reply to a thread is typed in.
    pub(super) reply: Entity<TextareaState>,
    /// Whether the box submitting the review is open.
    pub finishing: bool,
    /// What `secondary-enter` in that box submits the review as, whose button leads.
    pub finish: Finish,
    /// Whether discarding the pending review waits to be confirmed.
    pub discarding: bool,
    /// The box the review's summary is typed in.
    pub(super) summary: Entity<TextareaState>,
    /// The comments whose suggestions were committed here (REVIEW-4), by node id, with the
    /// commit; `None` while it is being sent.
    pub committed: HashMap<String, Option<String>>,
    /// The comments whose suggestions were chosen to be committed together, by node id.
    pub chosen: Vec<String>,
    /// Whether the pull request's conversation shows in the workspace's side panel.
    pub conversation: bool,
    /// Whether the pull request's list of threads shows in the workspace's side panel
    /// (instead of the conversation).
    pub threads_open: bool,
    /// The box a comment on the whole pull request is typed in.
    pub(super) comment: Entity<TextareaState>,
    pub(super) timeline_scroll: ScrollHandle,
    /// The comment of the timeline a link led to.
    pub(super) led_to: Option<crate::comments::LedTo>,
    /// Whether the file list leaves out files marked viewed.
    pub unviewed_only: bool,
    /// The pull request's full range, while the diff is limited to part of it (REVIEW-7).
    pub full_range: Option<(String, Option<String>)>,
    /// Since when the changes shown are, when they are those since an earlier head.
    pub since: Option<super::range::SinceShown>,
    /// The part of it being read, to be shown.
    pub limiting: Option<super::range::Limiting>,
    /// The first commit of the commits the diff is limited to, when it is.
    pub range_start: Option<String>,
    /// The comment (node id) the edit box is open on, and whether in the conversation panel.
    pub editing: Option<(String, bool)>,
    /// The box a comment is edited in.
    pub(super) edit: Entity<TextareaState>,
    /// The comment's text as that opened.
    pub(super) edit_from: String,
    /// The comment whose Delete button asks to confirm.
    pub deleting: Option<String>,
    /// The review (node id) being dismissed, while the box asking why is open.
    pub dismissing: Option<String>,
    /// Why it is dismissed.
    pub dismiss_why: Entity<InputState>,
    /// The comment showing the reactions to choose from.
    pub reacting: Option<String>,
    /// The comment listing the reasons to hide it.
    pub hiding: Option<String>,
    /// Whether the actions panel (merge, close, check out) shows under the header.
    pub actions_open: bool,
    /// The merge waiting to be confirmed.
    pub merging: Option<github::MergeMethod>,
    /// The title and message of the commit a merge makes, edited while it waits.
    pub merge_title: Entity<InputState>,
    pub merge_body: Entity<TextareaState>,
    /// What the two were filled with, and for which method.
    pub(super) merge_filled: Option<(github::MergeMethod, github::MergeMessage)>,
    /// Whether to delete the head branch after merging.
    pub delete_branch: bool,
    /// Whether the title and description are open in `pull_title` and `pull_description`.
    pub editing_pull: bool,
    /// The title and description those opened with.
    pub(super) pull_from: Texts,
    pub pull_title: Entity<InputState>,
    pub pull_description: Entity<TextareaState>,
    /// The base waiting to be confirmed.
    pub rebasing: Option<String>,
    /// The labels or users listed to add.
    pub(super) picking: Option<crate::picker::Picking>,
    /// The changes of labels, assignees, and reviewers to send after the one being sent, while
    /// one is.
    pub(super) people: Option<crate::picker::Changes>,
    /// Whether closing the pull request waits to be confirmed.
    pub closing: bool,
    /// Whether closing it with the comment written does.
    pub(super) closing_with: bool,
    /// Whether reverting it is asked about.
    pub reverting: bool,
    /// Whether rebasing its branch on GitHub is asked about.
    pub rebasing_branch: bool,
    /// Whether taking its stack on GitHub apart is asked about.
    pub unstacking: bool,
    /// Asks GitHub again whether it can be merged, while it is working that out.
    pub(super) merge_asked: Option<Task<()>>,
    /// What is being done to the pull request, as the header says it in place of its panels
    /// ([`DiffView::begin`]).
    pub acting: Option<SharedString>,
    /// The button that began what is being sent, which shows so ([`DiffView::pending`]).
    pub(super) pressed: Option<gpui::ElementId>,
    /// How many commits the pull request's branch here has that GitHub's lacks, as read when
    /// the actions panel opened.
    pub unpushed: Option<usize>,
}

/// The commits a pull request's head was at before (the one the viewer reviewed, and the ends
/// of force-pushes): fetched in the background once its diff shows, as only "Since my review"
/// and the force-pushes' ranges need them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Earlier {
    /// Not asked for by this view: the client that opened it fetched what it could.
    #[default]
    Unasked,
    /// Being fetched, for this head.
    Fetching(String),
    /// Fetched for this head, but for those GitHub no longer serves.
    Here { head: String, missing: Vec<String> },
}

impl Earlier {
    /// Why a diff from or to `oids` cannot be shown now, if it cannot.
    pub fn unready(&self, oids: &[&str]) -> Option<&'static str> {
        match self {
            Earlier::Fetching(_) => Some("fetching earlier commits..."),
            Earlier::Here { missing, .. }
                if oids.iter().any(|oid| missing.iter().any(|m| m == oid)) =>
            {
                Some("that commit is no longer on GitHub")
            }
            _ => None,
        }
    }
}

impl PullViewState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DiffView>) -> Self {
        let dismiss_why =
            cx.new(|cx| InputState::new(window, cx).placeholder("Why it is dismissed"));
        cx.subscribe_in(&dismiss_why, window, |this, _, event, window, cx| {
            if matches!(event, gpui::component::input::InputEvent::PressEnter { .. }) {
                let result = this.dismiss_review(window, cx);
                this.report(result, cx);
            }
        })
        .detach();
        PullViewState {
            pull_files: HashMap::new(),
            sync_error: None,
            read_failed: None,
            replying: None,
            replies: HashMap::new(),
            reply_in_panel: false,
            panel_threads: HashSet::new(),
            threads_of: ThreadsOf::default(),
            resolved_shown: false,
            done_checks_shown: false,
            at_thread: None,
            thread_rows: Vec::new(),
            opening: None,
            go_to: None,
            left: None,
            left_head: None,
            since_left: None,
            since_review: None,
            stack: Default::default(),
            waiting_runs: Vec::new(),
            about: None,
            next_review: None,
            partial: false,
            refreshing: false,
            earlier: Earlier::default(),
            writes: Rc::default(),
            updated_seen: None,
            held: false,
            lost: false,
            polling: false,
            asking: false,
            ticks: 0,
            checks_told: false,
            expanded: HashSet::new(),
            reply: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(4, 16)
                    .placeholder("Reply to this thread")
            }),
            finishing: false,
            finish: Finish::Comment,
            discarding: false,
            summary: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 12)
                    .placeholder("Summary (optional)")
            }),
            committed: HashMap::new(),
            chosen: Vec::new(),
            conversation: false,
            threads_open: false,
            comment: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 12)
                    .placeholder("Comment on the pull request")
            }),
            timeline_scroll: ScrollHandle::new(),
            led_to: None,
            unviewed_only: false,
            full_range: None,
            since: None,
            limiting: None,
            range_start: None,
            editing: None,
            edit: cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 16)),
            edit_from: String::new(),
            deleting: None,
            dismissing: None,
            dismiss_why,
            reacting: None,
            hiding: None,
            server: Default::default(),
            actions_open: false,
            merging: None,
            merge_title: cx.new(|cx| InputState::new(window, cx).placeholder("Commit title")),
            merge_body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(5, 16)
                    .placeholder("Commit message")
            }),
            merge_filled: None,
            delete_branch: false,
            editing_pull: false,
            pull_from: Texts::default(),
            pull_title: cx.new(|cx| InputState::new(window, cx).placeholder("Title")),
            pull_description: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(8, 24)
                    .placeholder("Description, in Markdown")
            }),
            rebasing: None,
            picking: None,
            people: None,
            closing: false,
            closing_with: false,
            reverting: false,
            rebasing_branch: false,
            unstacking: false,
            merge_asked: None,
            acting: None,
            pressed: None,
            unpushed: None,
        }
    }
}

/// The commits a pull request goes between: its base's and its head's.
type Commits = (String, String);

/// What a pull request's diff starts from, and what was read of it.
type Fetched = Result<(String, Read), String>;

fn commits_of(pull: &PullRequest) -> Commits {
    (pull.base_oid.clone(), pull.head_oid.clone())
}

/// The button that takes away what is said, by `clear`.
fn dismiss(id: &'static str, cx: &Context<DiffView>, clear: fn(&mut DiffView)) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .icon(IconName::X)
        .tooltip("Dismiss")
        .debug_selector(move || id.into())
        .on_click(cx.listener(move |this, _, _, cx| {
            clear(this);
            cx.notify();
        }))
}

/// What fetching the commits of pull request `number` is called while it lasts.
pub(super) fn fetching(number: u64) -> String {
    format!("Fetching the commits of #{number}...")
}

/// What reading `pull` is called while it lasts.
pub(super) fn reading(pull: &PullRequest) -> String {
    format!("Reading {}#{} from GitHub...", pull.repository, pull.number)
}

/// Fetches the commits of `unfetched` off the UI thread, then reads its diff: its first file
/// too when the view is `opening`, else only the list of them.
fn fetch(unfetched: github::Unfetched, opening: bool, cx: &App) -> Task<Fetched> {
    let label = fetching(unfetched.pull.number);
    crate::busy::read(label, cx, async move {
        let started = std::time::Instant::now();
        let loaded = unfetched.fetch()?;
        let (repo, base) = (&loaded.repo, &loaded.base);
        let head = Some(loaded.pull.head_oid.as_str());
        let read = match opening {
            true => Read::new(repo, base, head, None)?,
            false => Read::listed(repo, base, head, None)?,
        };
        let number = loaded.pull.number;
        log::info!("#{number}: fetched in {:?}", started.elapsed());
        Ok((loaded.base, read))
    })
}

impl DiffView {
    /// The pull request's URL, empty without one.
    pub(super) fn page_url(&self) -> String {
        self.pull
            .as_ref()
            .map_or_else(String::new, |p| p.url.clone())
    }

    /// Shows the view as pull request `pull`.
    pub fn set_pull(&mut self, mut pull: PullRequest, window: &mut Window, cx: &mut Context<Self>) {
        // The reply box stays on its thread, found by id: thread indexes change with the list.
        let replied = self.replied_thread();
        match replied.and_then(|id| pull.threads.iter().position(|t| t.id == id)) {
            Some(thread) => self.pr.replying = Some(thread),
            None => self.set_reply_aside(cx),
        }
        // Checks compare against when it changed as read: a change before the first check is
        // one too.
        if pull.updated_at.is_some() {
            self.pr.updated_seen = pull.updated_at.clone();
        }
        crate::complete::shown_pull(&pull, cx);
        if self.pull.as_ref().map(|p| &p.head_oid) != Some(&pull.head_oid) {
            self.pr.committed.clear();
        }
        self.pr.pull_files = (pull.files.iter().enumerate())
            .map(|(at, file)| (file.path.clone(), at))
            .collect();
        let state = pull.merge_state;
        if let Some(shown) = (self.pull.as_ref()).filter(|shown| shown.head_oid == pull.head_oid) {
            pull.merge_state = shown.merge_state;
        }
        self.pull = Some(pull);
        self.find_owners(cx);
        self.take_merge_state(state, window, cx);
        self.show_waiting(cx);
        self.pr.checks_told = false;
        (self.pr.full_range, self.pr.limiting, self.pr.since) = (None, None, None);
        self.pr.range_start = None;
        self.commit = None;
        self.take_read_marks(cx);
        // Read again (Refresh, a change on GitHub), it stays where it was scrolled to.
        self.lay_out();
        window.set_window_title(&self.title());
        if !self.pr.polling {
            self.pr.polling = true;
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(PULL_POLL).await;
                    let alive = this.update_in(cx, |this, window, cx| this.tick_pull(window, cx));
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// Shows `state` as whether the pull request can be merged. GitHub works that out once asked,
    /// so while it is unknown what was known stays, and GitHub is asked again soon, a few times.
    fn take_merge_state(
        &mut self,
        state: Option<MergeState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pull) = self.pull.as_mut() else {
            return;
        };
        let unknown = state == Some(MergeState::Unknown);
        if pull.merge_state != state && !(unknown && pull.merge_state.is_some()) {
            pull.merge_state = state;
            cx.notify();
        }
        if !unknown {
            self.pr.merge_asked = None;
            return;
        }
        if self.pr.merge_asked.is_some() {
            return;
        }
        self.pr.merge_asked = Some(cx.spawn_in(window, async move |this, cx| {
            for _ in 0..MERGE_POLLS {
                cx.background_executor().timer(MERGE_POLL).await;
                let asked = this.update_in(cx, |this, window, cx| this.poll_pull(window, cx));
                if asked.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, _| this.pr.merge_asked = None);
        }));
    }

    /// One [`PULL_POLL`] of the pull request: asks GitHub about it. With the window in the
    /// background, only every [`BACKGROUND_TICKS`]th does, and only while its checks run and
    /// notifications of them are on.
    fn tick_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pr.ticks += 1;
        if window.is_window_active() {
            self.poll_pull(window, cx);
            return;
        }
        let running = self
            .pull
            .as_ref()
            .and_then(|p| p.checks_state.as_deref())
            .is_some_and(|state| checks_passed(state).is_none());
        let due = self.pr.ticks.is_multiple_of(BACKGROUND_TICKS);
        if due && running && !self.pr.checks_told && crate::settings::settings(cx).notify.checks {
            self.ask_pull_status(window, cx);
        }
    }

    /// Asks GitHub about the pull request while the window is active; see
    /// [`DiffView::ask_pull_status`].
    pub(super) fn poll_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.ask_pull_status(window, cx);
        }
    }

    /// Asks GitHub when the pull request last changed, with its checks' state and whether it can
    /// be merged, which change without that, unless its tab is behind another or a comment is
    /// being sent (a read then could show it twice), and passes the answer to
    /// [`DiffView::polled`]. Failures are ignored: the next check tries again.
    fn ask_pull_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pull.as_ref().map(|p| p.id.clone()) else {
            return;
        };
        let busy = self.pr.asking || self.pr.refreshing || self.sending;
        if id.is_empty() || busy || !self.in_front.get() {
            return;
        }
        self.pr.asking = true;
        let (connect, host) = (cx.default_global::<GitHub>().clone(), self.host());
        let asked = cx.background_spawn(async move { connect.0(&host)?.pull_status(&id) });
        cx.spawn_in(window, async move |this, cx| {
            let asked = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.asking = false;
                if let Ok(status) = asked {
                    this.polled(status, window, cx);
                }
            });
        })
        .detach();
    }

    /// Reads the pull request again when its checks were seen to finish in the background,
    /// unless [`DiffView::holds_refresh`].
    pub(crate) fn read_finished_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pr.checks_told && !self.pr.refreshing && !self.holds_refresh() {
            self.read_again(window, cx);
        }
    }

    /// Takes GitHub's answer for when the pull request last changed. The baseline is when it
    /// changed as read, else the first answer. A later one that differs, or another state of its
    /// checks, reads the pull request again, unless that would drop something the user is in the
    /// middle of (a diff limited to some commits, a reply or new comment box open, a comment
    /// being sent): then the header says it changed, and it is read once that ends, or on
    /// Refresh. Whether it can be merged shows at once.
    ///
    /// With the window in the background, it is not read again: checks that finished are
    /// emitted as [`ChecksFinished`], and the baseline stays, so that the next check with the
    /// window active reads the change.
    pub fn polled(
        &mut self,
        status: github::PullStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = status.updated_at;
        let mut checks_changed = false;
        if let Some(pull) = self.pull.as_mut() {
            checks_changed = pull.checks_state != status.checks_state;
        }
        self.take_merge_state(status.merge_state, window, cx);
        if !window.is_window_active() {
            let was = self.pull.as_ref().and_then(|p| p.checks_state.as_deref());
            let running = was.is_some_and(|state| checks_passed(state).is_none());
            let now = status.checks_state.as_deref().and_then(checks_passed);
            if let (true, Some(passed), Some(pull)) = (running, now, self.pull.as_ref())
                && !self.pr.checks_told
            {
                self.pr.checks_told = true;
                cx.emit(ChecksFinished {
                    number: pull.number,
                    title: pull.title.clone(),
                    passed,
                });
            }
            return;
        }
        let Some(seen) = self.pr.updated_seen.replace(at.clone()) else {
            return;
        };
        if seen == at && !checks_changed {
            return;
        }
        if self.sending {
            // Asked before a comment went out: the next check, after it, sees the change again.
            self.pr.updated_seen = Some(seen);
            return;
        }
        if self.holds_refresh() {
            self.pr.held = true;
            self.notice = Some(CHANGED.into());
            cx.notify();
        } else {
            // A read that fails keeps the baseline from before this answer, so the next
            // check tries again.
            self.pr.updated_seen = Some(seen);
            self.read_again(window, cx);
        }
    }

    /// What holds reading the pull request again now.
    fn holding(&self) -> Holding {
        let limiting = self.pr.limiting.as_ref().map(|to| to.range.clone());
        let limited = self.pr.full_range.is_some();
        Holding {
            range: limiting.or_else(|| limited.then(|| (self.base.clone(), self.rev.clone()))),
            rest: [
                self.pr.replying.is_some(),
                self.drafting.is_some(),
                self.pr.editing_pull,
                self.pr.editing.is_some(),
                self.sending,
                self.writing(),
            ],
        }
    }

    /// Whether reading the pull request again now would drop something the user is in the
    /// middle of, or miss a write still running.
    pub(super) fn holds_refresh(&self) -> bool {
        self.holding().any()
    }

    /// Reads the pull request again, now or once nothing holds that: for all that changed it, or
    /// found it changed.
    pub(super) fn read_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.holds_refresh() {
            self.pr.held = true;
            // This drops nothing, and may be what changed: a merge queue, a deleted branch.
            self.read_about(cx);
            return;
        }
        self.read_once_more(window, cx);
    }

    /// Reads the pull request again, after the read under way when there is one: that may have
    /// asked before what this is for. The user asked for neither, so what they did that failed, or
    /// was just done, is still said.
    fn read_once_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pr.refreshing {
            self.pr.held = true;
            return;
        }
        let of_reading = self.pr.read_failed.take();
        (self.pr.sync_error).take_if(|error| of_reading.as_ref() == Some(&*error));
        let done = self.notice_leaves.as_ref().map(|(done, _)| done);
        self.notice.take_if(|notice| done != Some(&*notice));
        self.read(window, cx);
    }

    /// Reads the pull request again when a held change (see [`DiffView::polled`]) is no
    /// longer held. Runs whenever the view changes.
    pub(super) fn release_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pr.held || self.pr.refreshing {
            return;
        }
        let mut holding = self.holding();
        if self.pr.lost {
            // The boxes stay open when it is read.
            let [replying, drafting, ..] = &mut holding.rest;
            (*replying, *drafting) = (false, false);
        }
        if !holding.any() {
            self.read_once_more(window, cx);
        }
    }

    /// Reads the shown pull request from GitHub, with its commits, off the UI thread, then
    /// shows it with [`DiffView::update_pull`]. The commits are fetched as soon as its overview
    /// is read, while GitHub answers the rest, and one that is opening shows each as it comes:
    /// the overview, the diff, then the threads and timeline. When it cannot be read, the error
    /// is shown and the view stays as it was.
    ///
    /// Only for what the user does to have it read (Refresh, Try Again, a link to a comment that
    /// is not among those read): it is read though something holds that, and a diff limited to
    /// some commits then shows all the changes. Anything else calls [`DiffView::read_again`].
    pub fn refresh_asked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pull.is_none() {
            return Err("not a pull request".into());
        }
        if self.pr.refreshing {
            return Err("the pull request is being read".into());
        }
        self.pr.sync_error = None;
        self.notice = None;
        self.read(window, cx);
        Ok(())
    }

    /// Reads the pull request, as [`Self::refresh_asked`] says.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = &self.pull else {
            return;
        };
        let root = self.repo.root().to_path_buf();
        let named = format!("{}#{}", pull.repository, pull.number);
        self.pr.refreshing = true;
        (self.pr.held, self.pr.lost) = (false, false);
        let holding = self.holding();
        let writes = self.pr.writes.get();
        // What this reads sets the baseline again (or, without it, the next check); a read
        // that fails keeps the old one, so the next check tries again.
        let seen = self.pr.updated_seen.take();
        cx.notify();
        let (connect, host) = (cx.default_global::<GitHub>().clone(), self.host());
        let reading = reading(pull);
        let (first, overviews) = async_channel::unbounded();
        let read = crate::busy::read(reading, cx, async move {
            let started = std::time::Instant::now();
            let mut client = connect.0(&host)?;
            let read = github::read_pull_in_stages(&root, &named, &mut client, &mut |overview| {
                log::info!("{named}: overview in {:?}", started.elapsed());
                let _ = first.try_send(overview);
            });
            log::info!("{named}: read in {:?}", started.elapsed());
            read
        });
        self.count_opening(cx);
        cx.spawn_in(window, async move |this, cx| {
            // Its commits are fetched, and its diff shows, while the rest of it is read.
            let mut early: Option<(Commits, Task<Fetched>)> = None;
            while let Ok(overview) = overviews.recv().await {
                let commits = commits_of(&overview.pull);
                let fetching = this.update_in(cx, |this, window, cx| {
                    let opening = this.read_while_opening(&overview.pull, true, writes, window, cx);
                    let fetching = fetch(overview, opening, cx);
                    cx.spawn_in(window, async move |this, cx| {
                        let (base, read) = fetching.await?;
                        let files = read.files.clone();
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.show_overview(&base, read, window, cx)
                        });
                        let read = Read {
                            files,
                            since_reviewed: false,
                            first: None,
                        };
                        Ok((base, read))
                    })
                });
                match fetching {
                    Ok(fetching) => early = Some((commits, fetching)),
                    Err(_) => return,
                }
            }
            let loaded = match read.await {
                Ok(unfetched) => {
                    let pull = unfetched.pull.clone();
                    let fetched = match early {
                        Some((commits, early)) if commits == commits_of(&pull) => early.await,
                        _ => {
                            let fetching = this.update_in(cx, |this, window, cx| {
                                let opening =
                                    this.read_while_opening(&pull, false, writes, window, cx);
                                fetch(unfetched, opening, cx)
                            });
                            let Ok(fetching) = fetching else {
                                return;
                            };
                            fetching.await
                        }
                    };
                    fetched.map(|(base, read)| (pull, base, read))
                }
                Err(error) => {
                    // The diff of what was read of it still shows.
                    if let Some((_, early)) = early {
                        let _ = early.await;
                    }
                    Err(error)
                }
            };
            let asked = Asked {
                writes,
                seen,
                holding,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.refreshed(loaded, asked, window, cx)
            });
        })
        .detach();
    }

    /// Reads the pull request again, now that another token is used, when it failed for want of
    /// one or for what the one before may do.
    pub(crate) fn signed_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.pr.sync_error.as_deref();
        if wanted.is_some_and(crate::sign_in::of_token) && !self.holds_refresh() {
            self.pr.sync_error = None;
            self.read_again(window, cx);
        }
        if let Some(card) = &self.pr.about {
            card.update(cx, |card, cx| card.signed_in(cx));
        }
    }

    /// Why the diff from or to the earlier commits `oids` cannot be shown now.
    pub(super) fn unready(&self, oids: &[&str]) -> Option<&'static str> {
        match self.pr.partial {
            true => Some("the pull request is still being read"),
            false => self.pr.earlier.unready(oids),
        }
    }

    /// Fetches `pull`'s earlier heads off the UI thread, once for each head, after its base
    /// and head were ([`Repo::fetch_earlier`]).
    fn fetch_earlier(&mut self, pull: &PullRequest, cx: &mut Context<Self>) {
        let head = pull.head_oid.clone();
        let asked = match &self.pr.earlier {
            Earlier::Fetching(head) | Earlier::Here { head, .. } => Some(head),
            Earlier::Unasked => None,
        };
        if asked == Some(&head) || (pull.reviewed_oid.is_none() && !pull.force_pushed()) {
            return;
        }
        self.pr.earlier = Earlier::Fetching(head.clone());
        let (repo, pull) = (self.repo.clone(), pull.clone());
        let fetched = crate::busy::transfer("Fetching earlier commits...", cx, async move {
            let started = std::time::Instant::now();
            let source = github::source_for(&repo, &pull.repository);
            let missing = repo.fetch_earlier(&source, &pull);
            log::info!(
                "#{}: earlier commits in {:?}",
                pull.number,
                started.elapsed()
            );
            missing
        });
        cx.spawn(async move |this, cx| {
            let missing = fetched.await;
            let _ = this.update(cx, |this, cx| {
                if this.pr.earlier == Earlier::Fetching(head.clone()) {
                    this.pr.earlier = Earlier::Here { head, missing };
                    this.count_since(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Takes what [`DiffView::refresh_asked`] read, `asked` for when the view was so.
    fn refreshed(
        &mut self,
        loaded: Result<(PullRequest, String, Read), String>,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Asked {
            writes,
            seen,
            holding,
        } = asked;
        self.pr.refreshing = false;
        cx.notify();
        let (pull, base, read) = match loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                self.pr.updated_seen = match self.pr.partial {
                    // The next check reads the rest again.
                    true => Some(seen.unwrap_or_default()),
                    false => self.pr.updated_seen.take().or(seen),
                };
                // Said so that it holds when a copy of it shows next.
                let what = match self.pr.opening {
                    Some(_) => "read the pull request",
                    None => "refresh",
                };
                // Not over what went wrong since it began.
                let failed = format!("could not {what}: {error}");
                self.pr.read_failed = Some(failed.clone());
                self.pr.sync_error.get_or_insert(failed);
                self.open_draft_again(cx);
                return;
            }
        };
        // What shows in front is seen, the user's own writes with it.
        if self.in_front.get() {
            super::opening::record_viewed(&pull, cx);
        }
        self.fetch_earlier(&pull, cx);
        // A write ran meanwhile: what was read may be from before it, and would undo what the
        // view shows of it.
        let wrote = self.pr.writes.get() != writes;
        // The user began something since, which showing it now would drop.
        let began = self.pr.opening.is_none() && self.holding().began_since(&holding);
        if !wrote {
            if began {
                self.pr.updated_seen = self.pr.updated_seen.take().or(seen);
                self.pr.held = true;
                if self.pull.as_ref() != Some(&pull) {
                    self.notice = Some(CHANGED.into());
                }
                return;
            }
            self.update_pull(pull, base, read, window, cx);
            return;
        }
        // One that is opening still shows its diff, with the pull request it shows already.
        if self.pr.opening.is_some() {
            let shown = (self.pull.clone()).filter(|shown| shown.head_oid == pull.head_oid);
            self.update_pull(shown.unwrap_or(pull), base, read, window, cx);
        }
        // Read again once no write runs, and what was begun since is done.
        self.pr.updated_seen = self.pr.updated_seen.take().or(seen);
        match began || self.writing() {
            true => self.pr.held = true,
            false => self.read_once_more(window, cx),
        }
    }

    /// Shows `pull`, opened again in this view, diffed from `base` to its head, with what
    /// `read` read of that diff. When a write of this view still runs, it may be missing it:
    /// the pull request is read again instead, once nothing holds that (see
    /// [`DiffView::polled`]).
    pub fn reopen(
        &mut self,
        pull: PullRequest,
        base: String,
        read: Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.writing() {
            self.pr.held = true;
            self.notice = Some(CHANGED.into());
            cx.notify();
            return Ok(());
        }
        self.update_pull(pull, base, read, window, cx);
        Ok(())
    }

    /// Shows `pull`, diffed from `base` to its head as `read` read it, in place of the pull
    /// request shown, keeping the shown file, the reply box (when its thread is still there),
    /// and the threads open in the conversation. A diff limited to some commits shows all the
    /// changes again.
    pub fn update_pull(
        &mut self,
        pull: PullRequest,
        base: String,
        read: Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.base = base;
        self.rev = Some(pull.head_oid.clone());
        self.pr.partial = false;
        let pushed = self.pushed(&pull);
        self.set_pull(pull, window, cx);
        if let Some(pushed) = pushed {
            // What is confirmed is what was looked at.
            self.pr.merging = None;
            self.pr.finish = Finish::Comment;
            self.notice = Some(pushed);
        }
        let threads = self.pull.as_ref().map_or(&[][..], |p| &p.threads[..]);
        let ids: HashSet<&String> = threads.iter().map(|t| &t.id).collect();
        self.pr.panel_threads.retain(|id| ids.contains(id));
        self.give_back_what_is_on_nothing(window, cx);
        self.keep_unsent(cx);
        self.find_sent_review(window, cx);
        self.find_dismissed(window, cx);
        if let Some(pull) = &self.pull {
            keep_copy(pull, &self.base, cx);
        }
        self.count_since(cx);
        self.read_stack(cx);
        self.read_waiting_runs(cx);
        self.read_about(cx);
        match self.pr.opening.take() {
            Some(_) => self.show_read(read, window, cx),
            None => self.reload_with(read.files, window, cx),
        }
        self.go_to_wanted(window, cx);
        self.follow_head(cx);
    }

    /// What to say when `pull`, read again, has another head than the one shown while the user is
    /// about to merge or review that.
    fn pushed(&self, pull: &PullRequest) -> Option<String> {
        let shown = self.pull.as_ref()?;
        let about_to = self.pr.merging.is_some() || self.pr.finishing;
        if !about_to || self.pr.opening.is_some() || shown.head_oid == pull.head_oid {
            return None;
        }
        Some(match pull.commits.checked_sub(shown.commits) {
            None | Some(0) => "its commits were replaced: look at the changes again".into(),
            Some(1) => "a commit was pushed: look at it before you go on".into(),
            Some(new) => format!("{new} commits were pushed: look at them before you go on"),
        })
    }

    /// The pull request's review threads on the shown file (REVIEW-4), as indexes into its
    /// `threads` with the diff rows each is on: in row order, then outdated ones (no rows) by
    /// their original line. Those [`Self::takes_thread`] says while the diff is limited to part
    /// of the pull request.
    pub fn threads(&self) -> Vec<(usize, Option<Range<usize>>)> {
        let Some(pull) = &self.pull else {
            return Vec::new();
        };
        let path = self.path();
        let mut threads: Vec<_> = pull
            .threads
            .iter()
            .enumerate()
            .filter(|(_, t)| Path::new(&t.path) == path && self.takes_thread(t))
            .map(|(i, t)| (i, self.thread_rows(t)))
            .collect();
        threads.sort_by_key(|(i, rows)| {
            let thread = &pull.threads[*i];
            let start = rows.as_ref().map(|r| r.start);
            (!thread.file, rows.is_none(), start, thread.original_line)
        });
        threads
    }

    /// The rows of the shown diff thread `thread` is on, unless it is outdated.
    pub(super) fn thread_rows(&self, thread: &ReviewThread) -> Option<Range<usize>> {
        let row_of = |line: u64, side: Side| {
            let line = line as usize;
            self.diff.rows.iter().position(|row| match (side, row) {
                (Side::Right, Row::Same { new, .. } | Row::Added { new }) => *new == line,
                (Side::Left, Row::Same { old, .. } | Row::Removed { old }) => *old == line,
                _ => false,
            })
        };
        let end = row_of(thread.line?, thread.side)?;
        // The first line is in the old version when the thread starts on a removed line.
        let start_side = thread.start_side.unwrap_or(thread.side);
        let start = (thread.start_line)
            .filter(|_| start_side == Side::Right || self.pr.full_range.is_none())
            .and_then(|line| row_of(line, start_side))
            .unwrap_or(end)
            .min(end);
        Some(start..end + 1)
    }

    /// Moves the cursor to the first line of thread `index` of the pull request, when it is on
    /// the shown file and not outdated.
    pub fn show_thread(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rows) = self.rows_of_thread(index) {
            self.jump_to(rows, window, cx);
        }
    }

    /// [`Self::show_thread`] for a click in the thread: what is in view stays there.
    fn pick_thread(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(rows) = self.rows_of_thread(index) {
            self.clear_selection(cx);
            self.close_hover(cx);
            self.stop_following();
            self.cursor = rows.start;
        }
        self.stay_at_thread(index);
        cx.notify();
    }

    /// The rows of the shown file that thread `index` is on.
    fn rows_of_thread(&self, index: usize) -> Option<Range<usize>> {
        let threads = self.threads();
        threads.into_iter().find(|(i, _)| *i == index)?.1
    }

    /// Whether the user marked file `path` viewed: on GitHub for a pull request, here for a
    /// diff of the work tree, else `None`.
    pub fn viewed(&self, path: &Path) -> Option<Viewed> {
        if self.local() {
            return Some(self.local_viewed(path));
        }
        let pull = self.pull.as_ref()?;
        let path = path.to_str()?;
        // Asked for every listed file on every frame: by the index, checked, else searched.
        let indexed = (self.pr.pull_files.get(path))
            .and_then(|at| pull.files.get(*at))
            .filter(|f| f.path == path);
        indexed
            .or_else(|| pull.files.iter().find(|f| f.path == path))
            .map(|f| f.viewed)
    }

    /// The review progress of a pull request or work tree diff (REVIEW-3): files viewed of
    /// the files listed, and their changed lines, with those of the changes marked read in the
    /// others, of all changed lines.
    pub fn progress(&self) -> Option<Progress> {
        if self.pull.is_none() && !self.local() {
            return None;
        }
        let mut progress = Progress::default();
        // Every file on every frame, so not by `lines_read` of each.
        let marks = self.read_marks.borrow();
        let mut read: HashMap<&Path, usize> = HashMap::new();
        for mark in marks.iter() {
            *read.entry(&mark.path).or_default() += mark.lines;
        }
        for file in &self.files {
            let lines = file.additions + file.deletions;
            progress.files += 1;
            progress.lines += lines;
            if self.viewed(&file.path) == Some(Viewed::Viewed) {
                progress.viewed_files += 1;
                progress.viewed_lines += lines;
            } else {
                progress.viewed_lines += read.get(&*file.path).map_or(0, |read| lines.min(*read));
            }
        }
        Some(progress)
    }

    /// Marks file `path` viewed, or not: in a pull request here and then on GitHub, going back
    /// to how it was and showing the error when GitHub refuses; in a diff of the work tree
    /// for the app's run.
    pub fn set_viewed(
        &mut self,
        path: &Path,
        viewed: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.local() {
            return self.set_local_viewed(path, viewed, cx);
        }
        let shown = path.display().to_string();
        let pull = (self.pull.as_mut())
            .ok_or("only a pull request's files and the work tree's are marked viewed")?;
        let file = pull
            .files
            .iter_mut()
            .find(|f| f.path == shown)
            .ok_or(format!("{shown} is not a file of the pull request"))?;
        let was = file.viewed;
        let now = if viewed {
            Viewed::Viewed
        } else {
            Viewed::Unviewed
        };
        if was == now {
            return Ok(());
        }
        file.viewed = now;
        let (id, number) = (pull.id.clone(), pull.number);
        let head = Some(pull.head_oid.clone()).filter(|head| !head.is_empty());
        self.forget_waiting_mark(&shown, cx);
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = writer(&self.pr.writes, self.host(), cx);
        let (path, read) = (shown.clone(), head);
        let sent = crate::busy::spawn("Saving the viewed mark...", cx, async move {
            (connect.client()?).set_viewed(&id, &path, viewed, read.as_deref())
        });
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                let write = Write::Viewed {
                    path: shown.clone(),
                    viewed,
                };
                let Some(error) = sent.err().filter(|e| this.wait(e, write, cx).is_none()) else {
                    let did = Did::Viewed { number, viewed };
                    let path = Some(PathBuf::from(&shown));
                    cx.emit(UserDid { path, did });
                    // A refresh held for the write runs now.
                    cx.notify();
                    return;
                };
                let file = this
                    .pull
                    .as_mut()
                    .and_then(|p| p.files.iter_mut().find(|f| f.path == shown));
                if let Some(file) = file.filter(|f| f.viewed == now) {
                    file.viewed = was;
                }
                let mark = if viewed { "viewed" } else { "not viewed" };
                this.pr.sync_error = Some(format!("could not mark the file {mark}: {error}"));
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Marks the shown file viewed, or unviewed when it is.
    pub fn toggle_viewed(&mut self, cx: &mut Context<Self>) {
        let path = self.path().to_path_buf();
        let viewed = self.viewed(&path) == Some(Viewed::Viewed);
        let result = match viewed || self.shows_whole() {
            true => self.check_viewed(&path, !viewed, cx),
            false => {
                Err("these are not all the file's changes: show all commits to mark it".into())
            }
        };
        self.report(result, cx);
    }

    /// Marks the shown file viewed and shows the next listed one that is not (REVIEW-3), around
    /// the list's end. Of some commits' changes it marks none, as others can have changed the file
    /// too, and shows the next listed one.
    pub fn mark_viewed_and_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.selected;
        if !self.shows_whole() {
            let next = self.listed(cx).into_iter().find(|&i| i > shown);
            return match next {
                Some(next) => self.select_later(next, false, window, cx),
                None => self.say_done("no file after this one", cx),
            };
        }
        // Listed before it is marked: a list of only unviewed files leaves it out after.
        let mut listed = self.listed(cx);
        let after = listed.iter().filter(|&&i| i <= shown).count();
        listed.rotate_left(after);
        let next = listed.into_iter().find(|&i| {
            i != shown
                && !matches!(
                    self.viewed(&self.files[i].path),
                    None | Some(Viewed::Viewed)
                )
        });
        let path = self.path().to_path_buf();
        if let Err(error) = self.set_viewed(&path, true, cx) {
            return self.report(Err(error), cx);
        }
        match next {
            Some(next) => self.select_later(next, false, window, cx),
            None => self.say_done("no other file left to view", cx),
        }
    }

    /// How many unresolved and resolved review threads file `path` has, of those the range shown
    /// takes.
    pub fn file_threads(&self, path: &Path) -> (usize, usize) {
        let Some(pull) = &self.pull else {
            return (0, 0);
        };
        let on_file =
            (pull.threads.iter()).filter(|t| Path::new(&t.path) == path && self.takes_thread(t));
        let (resolved, open): (Vec<_>, Vec<_>) = on_file.partition(|t| t.resolved);
        (open.len(), resolved.len())
    }

    /// The node id of thread `index` of the pull request.
    pub(super) fn thread_id(&self, index: usize) -> Result<String, String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let thread = pull
            .threads
            .get(index)
            .ok_or(format!("no review thread {index}"))?;
        Ok(thread.id.clone())
    }

    /// The node id of the thread the reply box is on: its index changes with the threads.
    pub(super) fn replied_thread(&self) -> Option<String> {
        self.pr.replying.and_then(|i| self.thread_id(i).ok())
    }

    /// Whether thread `index` of the pull request shows one line: resolved, not expanded, and
    /// not being replied to.
    pub fn collapsed(&self, index: usize) -> bool {
        self.pull
            .as_ref()
            .and_then(|p| p.threads.get(index))
            .is_some_and(|t| t.resolved && !self.pr.expanded.contains(&t.id))
            && self.pr.replying != Some(index)
    }

    /// Shows resolved thread `index` in full, or collapses it again.
    pub fn toggle_thread(&mut self, index: usize, cx: &mut Context<Self>) -> Result<(), String> {
        let id = self.thread_id(index)?;
        if !self.pr.expanded.remove(&id) {
            self.pr.expanded.insert(id);
        }
        self.lay_out();
        cx.notify();
        Ok(())
    }

    /// Whether a write to GitHub from this view is still running.
    pub fn writing(&self) -> bool {
        Rc::strong_count(&self.pr.writes) > 1
    }

    /// The index of the pull request's thread with node id `id`.
    pub fn thread_index(&self, id: &str) -> Result<usize, String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        pull.threads
            .iter()
            .position(|thread| thread.id == id)
            .ok_or(format!(
                "pull request #{} has no review thread {id}",
                pull.number
            ))
    }

    /// Resolves thread `index` of the pull request, or unresolves it, here and then on GitHub,
    /// as the user. When GitHub refuses, the thread goes back to how it was and the error is
    /// shown.
    pub fn set_resolved(
        &mut self,
        index: usize,
        resolved: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let done = self.resolve(index, resolved, cx)?;
        cx.spawn(async move |this, cx| {
            if let Some(done) = done.await {
                let _ = this.update(cx, |_, cx| cx.emit(done));
            }
        })
        .detach();
        Ok(())
    }

    /// Resolves thread `index` of the pull request, or unresolves it, as
    /// [`Self::set_resolved`] does. The task ends with what was done once GitHub has it, and
    /// with `None` when the thread already was so or GitHub refused.
    pub fn resolve(
        &mut self,
        index: usize,
        resolved: bool,
        cx: &mut Context<Self>,
    ) -> Result<Task<Option<UserDid>>, String> {
        let id = self.thread_id(index)?;
        if self.thread_waits(index) {
            return Err(outbox::UNSENT.into());
        }
        let pull = self.pull.as_mut().ok_or("not a pull request")?;
        let number = pull.number;
        let thread = &mut pull.threads[index];
        if thread.resolved == resolved {
            return Ok(Task::ready(None));
        }
        thread.resolved = resolved;
        let done = UserDid {
            path: Some(PathBuf::from(&thread.path)),
            did: Did::Resolved {
                number,
                lines: thread_lines(thread),
                resolved,
                thread: id.clone(),
            },
        };
        // A thread resolved here collapses.
        self.pr.expanded.remove(&id);
        self.lay_out();
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = writer(&self.pr.writes, self.host(), cx);
        let thread = id.clone();
        let sent = crate::busy::spawn("Saving the thread...", cx, async move {
            connect.client()?.set_resolved(&thread, resolved)
        });
        Ok(cx.spawn(async move |this, cx| {
            let sent = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let Err(error) = sent else {
                // A refresh held for the write runs now.
                let _ = this.update(cx, |_, cx| cx.notify());
                return Some(done);
            };
            let _ = this.update(cx, |this, cx| {
                let thread = this
                    .pull
                    .as_mut()
                    .and_then(|p| p.threads.iter_mut().find(|t| t.id == id));
                if let Some(thread) = thread.filter(|t| t.resolved == resolved) {
                    thread.resolved = !resolved;
                }
                this.lay_out();
                let verb = if resolved { "resolve" } else { "unresolve" };
                this.pr.sync_error = Some(format!("could not {verb} the thread: {error}"));
                cx.notify();
            });
            None
        }))
    }

    /// Opens the reply box on thread `index` of the pull request, under its lines, or closes it
    /// with `None`.
    pub fn open_reply(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.open_reply_in(index, false, window, cx)
    }

    /// Opens the reply box on thread `index` of the pull request in the conversation panel's
    /// list of threads, opening the thread there, or closes it with `None` (REVIEW-5).
    pub fn open_panel_reply(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(index) = index {
            let id = self.thread_id(index)?;
            self.pr.panel_threads.insert(id);
        }
        self.open_reply_in(index, true, window, cx)
    }

    /// Closes the reply box, keeping what was typed there for when its thread is replied to
    /// again.
    pub(super) fn set_reply_aside(&mut self, cx: &App) {
        let Some(id) = self.replied_thread() else {
            return;
        };
        let text = self.reply_text(cx);
        match text.trim().is_empty() {
            true => self.pr.replies.remove(&id),
            false => self.pr.replies.insert(id, text),
        };
        self.pr.replying = None;
        self.pr.reply_in_panel = false;
    }

    /// Puts the replies to threads the pull request no longer has, and an edit of a comment it no
    /// longer has, in the box for a comment on all of it, and says so.
    pub(super) fn give_back_what_is_on_nothing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let threads = self.pull.as_ref().map_or(&[][..], |p| &p.threads[..]);
        let there: HashSet<&String> = threads.iter().map(|t| &t.id).collect();
        let replies = std::mem::take(&mut self.pr.replies);
        let (kept, gone): (HashMap<_, _>, HashMap<_, _>) =
            (replies.into_iter()).partition(|(id, _)| there.contains(id));
        self.pr.replies = kept;
        let mut texts: Vec<String> = gone.into_values().collect();
        texts.sort();
        let mut on = "the thread you were replying to";
        let edited = self.pr.editing.clone().map(|(id, _)| id);
        if edited.is_some_and(|id| self.find_comment(&id).is_none()) {
            if self.unsaved_edit(cx) {
                on = "the comment you were editing";
                texts.push(self.edit_text(cx));
            }
            self.pr.editing = None;
            self.hold_edited(cx);
        }
        if texts.is_empty() {
            return;
        }
        crate::comments::add(&self.pr.comment, &texts.join("\n\n"), window, cx);
        self.notice = Some(format!(
            "{on} was deleted: what you wrote is in the box for a comment on the pull request"
        ));
    }

    /// Opens the reply box on thread `index`, or closes it with `None`, which drops its text
    /// (Cancel). The box of another thread keeps its text for later.
    pub(super) fn open_reply_in(
        &mut self,
        index: Option<usize>,
        panel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = index.map(|index| self.thread_id(index)).transpose()?;
        if index.is_some_and(|index| self.thread_waits(index)) {
            return Err(outbox::UNSENT.into());
        }
        if self.pr.replying != index {
            let text = id.and_then(|id| {
                self.set_reply_aside(cx);
                self.pr.replies.remove(&id)
            });
            self.pr.reply.update(cx, |state, cx| {
                state.set_value(text.unwrap_or_default(), window, cx)
            });
        }
        self.pr.replying = index;
        self.pr.reply_in_panel = panel && index.is_some();
        self.lay_out();
        match index {
            Some(_) if panel => self
                .pr
                .reply
                .update(cx, |state, cx| state.focus(window, cx)),
            Some(index) => {
                let item = self.items.iter().position(|item| match item {
                    Item::Threads(threads) | Item::Outdated(threads) => threads.contains(&index),
                    Item::Row(_)
                    | Item::Fold(_)
                    | Item::Moved(..)
                    | Item::Draft
                    | Item::Notes(_)
                    | Item::ForAgent(_)
                    | Item::Pair(..) => false,
                });
                if let Some(item) = item {
                    self.reveal_item_later(item, window);
                }
                self.pr
                    .reply
                    .update(cx, |state, cx| state.focus(window, cx));
            }
            None => window.focus(&self.focus, cx),
        }
        cx.notify();
        Ok(())
    }

    /// The text written in the reply box.
    pub fn reply_text(&self, cx: &App) -> String {
        self.pr.reply.read(cx).value().to_string()
    }

    /// Sets the text of the reply box.
    pub fn set_reply_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.pr
            .reply
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    }

    /// Sends the reply box's text as a reply to its thread: at once, or in the pending review
    /// when `in_review` (starting one when there is none). Once GitHub has it, the comment
    /// shows in the thread and, unless more was typed meanwhile, the box closes and the diff
    /// has the focus again; when GitHub refuses, the box keeps the text and the error is shown.
    pub fn send_reply(
        &mut self,
        in_review: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self.pr.replying.ok_or("no reply is open")?;
        let sent_body = self.reply_text(cx).trim().to_owned();
        let id = self.thread_id(index)?;
        let done = self.reply(index, &sent_body, in_review, cx)?;
        cx.spawn_in(window, async move |this, cx| {
            let Some(done) = done.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                cx.emit(done);
                // Another thread was replied to meanwhile: what was posted is not kept.
                let kept = this.pr.replies.get(&id);
                let rest = kept.and_then(|text| crate::comments::typed_since(text, &sent_body));
                if let Some(rest) = rest.map(str::to_owned) {
                    match rest.is_empty() {
                        true => this.pr.replies.remove(&id),
                        false => this.pr.replies.insert(id.clone(), rest),
                    };
                    this.keep_unsent(cx);
                }
                // Closed once nothing is left in it: text typed while it was sent stays, in the
                // box still open.
                let open = this.replied_thread().as_ref() == Some(&id);
                if open && crate::comments::take_sent(&this.pr.reply, &sent_body, window, cx) {
                    this.pr.replying = None;
                    this.pr.reply_in_panel = false;
                    this.refocus(window, cx);
                    this.lay_out();
                    cx.notify();
                }
            });
        })
        .detach();
        Ok(())
    }

    /// Sends `body` as a reply to thread `index`: at once, or in the pending review when
    /// `in_review` (starting one when there is none). Once GitHub has it, the comment shows in
    /// the thread and the task ends with what was done; when GitHub refuses, the error is
    /// shown and the task ends with `None`.
    pub fn reply(
        &mut self,
        index: usize,
        body: &str,
        in_review: bool,
        cx: &mut Context<Self>,
    ) -> Result<Task<Option<UserDid>>, String> {
        let id = self.thread_id(index)?;
        let body = body.trim().to_owned();
        if body.is_empty() {
            return Err("the reply is empty".into());
        }
        if self.thread_waits(index) {
            return Err(outbox::UNSENT.into());
        }
        let target = self.review_target()?;
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = writer(&self.pr.writes, self.host(), cx);
        let thread = id.clone();
        let write = Write::Reply {
            thread: id.clone(),
            body: body.clone(),
            in_review,
        };
        let sending = Sending::new(write.clone(), &target.pull);
        let reply = move |client: &mut Client, review: Option<&str>| {
            let sent = client.reply(&thread, &body, review);
            sending.made(sent, client)
        };
        let sent = crate::busy::change("Posting reply...", cx, async move {
            if in_review {
                review::send_in_review(connect, target, |client, pending| {
                    reply(client, Some(&pending.review))
                })
            } else {
                let sent = connect.client().and_then(|mut c| reply(&mut c, None));
                (None, sent)
            }
        });
        Ok(cx.spawn(async move |this, cx| {
            let (review, result) = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            this.update(cx, |this, cx| {
                this.sending = false;
                this.set_pending_review(review);
                let done = match this.taken(result, write, cx) {
                    Ok(comment) => {
                        let number = this.pull.as_ref().map_or(0, |p| p.number);
                        let thread = this
                            .pull
                            .as_mut()
                            .and_then(|p| p.threads.iter_mut().find(|t| t.id == id));
                        let (path, lines) = match thread {
                            Some(thread) => {
                                thread.comments.extend(comment);
                                (Some(PathBuf::from(&thread.path)), thread_lines(thread))
                            }
                            None => (None, None),
                        };
                        this.lay_out();
                        Some(UserDid {
                            path,
                            did: Did::Replied {
                                number,
                                lines,
                                thread: id,
                            },
                        })
                    }
                    Err(error) => {
                        this.say_failed("reply", "the reply may have been posted", &error);
                        None
                    }
                };
                cx.notify();
                done
            })
            .ok()
            .flatten()
        }))
    }

    /// What [`Self::said`] has for a window that shows it together with its own notices.
    pub(crate) fn said_by_window(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.window_says = true;
        self.said(cx)
    }

    /// What goes over the foot of the diff: a discard asked about or done, why the last thing asked
    /// for failed, and what was done or happened.
    pub(super) fn said(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let discards = self.discards(cx);
        let theme = cx.theme();
        let (muted, red, success) = (theme.muted_foreground, theme.red, theme.success);
        let error = self.pr.sync_error.as_ref().map(|error| {
            let (text, button) = crate::sign_in::said("pull-sign-in", error, cx);
            crate::chrome::said_bar(red)
                .child(
                    div()
                        .min_w_0()
                        .child(crate::chrome::Said::new("pull-error", text)),
                )
                .children(button)
                .child(dismiss("dismiss-pull-error", cx, |this| {
                    this.pr.sync_error = None;
                }))
        });
        let notice = self.notice.as_ref().map(|notice| {
            let good = (self.notice_leaves.as_ref()).is_some_and(|(done, _)| done == notice);
            crate::chrome::said_bar(if good { success } else { muted })
                .when(good, |d| {
                    d.child(
                        Icon::from(IconName::CircleCheck)
                            .small()
                            .text_color(success),
                    )
                })
                .child(div().min_w_0().child(notice.clone()))
                .child(dismiss("dismiss-pull-notice", cx, |this| {
                    this.notice = None;
                }))
        });
        let messages = (error.into_iter().chain(notice)).map(IntoElement::into_any_element);
        discards.into_iter().chain(messages).collect()
    }

    /// The lines of the header that say what is being done to the pull request, what waits to be
    /// sent, and which review comes next.
    pub(super) fn header_messages(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        let acting = self.pr.acting.clone().map(|what| {
            h_flex()
                .debug_selector(|| "acting".into())
                .gap_2()
                .px_3()
                .pb_2()
                .text_sm()
                .text_color(fg)
                .child(Spinner::new().small().color(fg))
                .child(div().flex_1().min_w_0().child(what))
        });
        let next = self.pr.next_review.clone().map(|next| {
            let button = Button::new("next-review")
                .debug_selector(|| "next-review".into())
                .primary()
                .xsmall()
                .label("Next review")
                .tooltip_with_action(
                    "Open it",
                    &crate::NextReview,
                    Some(crate::WORKSPACE_CONTEXT),
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::NextReview), cx);
                })
                .into_any_element();
            h_flex()
                .gap_2()
                .px_3()
                .pb_2()
                .text_sm()
                .text_color(muted)
                .child(div().flex_1().min_w_0().child(next.text()))
                .child(button)
                .child(dismiss("dismiss-next-review", cx, |this| {
                    this.pr.next_review = None;
                }))
        });
        let waiting = self.waiting_message(cx).map(|(text, button)| {
            h_flex()
                .debug_selector(|| "waiting".into())
                .gap_2()
                .px_3()
                .pb_2()
                .text_sm()
                .text_color(muted)
                .child(div().flex_1().min_w_0().child(text))
                .child(button)
        });
        (acting.into_iter())
            .chain(waiting)
            .chain(self.chosen_message(cx))
            .chain(next)
            .map(IntoElement::into_any_element)
            .collect()
    }

    /// The pull request in a line: `author  head -> base  N commits  N files  +a -d`, the author
    /// alone until it is read. Without room for the words, icons take their place.
    fn pull_summary(&self, pull: &PullRequest, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        /// The least the author and the branches take, and the stack's button.
        const WHO: Pixels = px(280.);
        const STACK: Pixels = px(60.);
        let theme = cx.theme();
        let (success, red, fg, muted) = (
            theme.success,
            theme.red,
            theme.foreground,
            theme.muted_foreground,
        );
        let author = pull.author.clone().unwrap_or_else(|| "ghost".into());
        let badge = self.badge(&author);
        let login = crate::chrome::login(&author).to_owned();
        let whole = SharedString::from(author);
        let who = h_flex()
            .id("pull-author")
            .flex_none()
            .gap_1()
            .text_color(fg)
            .child(div().flex_none().child(badge))
            .child(div().min_w_0().truncate().child(login))
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)
            });
        if self.unread() {
            return who.into_any_element();
        }
        let branch = |name: String| {
            let (selector, whole) = (format!("head-{name}"), name.clone());
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .px(px(6.))
                .rounded_sm()
                .text_xs()
                .bg(muted.opacity(0.15))
                .truncate()
                .child(name)
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)
                })
        };
        // The head's gives way to what follows it, then the base's.
        let head = branch(checkout_branch(pull))
            .min_w(px(40.))
            .flex_shrink(100.);
        let base = branch(pull.base_ref.clone()).min_w(px(40.)).flex_shrink(1.);
        let stack = self.stack_button(cx);
        let (commits, files) = (self.commit_count(), pull.files.len());
        let (added, deleted) = (pull.additions, pull.deletions);
        let view = cx.entity();
        let counts = move |words: bool| {
            let said = |count: usize, noun: &str| match words {
                true => crate::activity::counted(count, noun),
                false => count.to_string(),
            };
            let view = view.clone();
            let commits = (commits > 0).then(|| {
                let button = Button::new("pull-commits")
                    .outline()
                    .xsmall()
                    .when(!words, |b| b.icon(IconName::GitCommitHorizontal))
                    .label(said(commits, "commit"))
                    .tooltip_with_action(
                        format!(
                            "{}: list them, to show what one changes",
                            crate::activity::counted(commits, "commit")
                        ),
                        &crate::PullCommits,
                        Some(crate::DIFF_CONTEXT),
                    )
                    .on_click(move |_, _, cx| {
                        view.update(cx, |_, cx| cx.emit(super::ListCommits));
                    });
                div().debug_selector(|| "pull-commits".into()).child(button)
            });
            let whole = crate::activity::counted(files, "changed file");
            let files = h_flex()
                .id("pull-files")
                .debug_selector(|| "pull-files".into())
                .gap_1()
                .when(!words, |d| d.child(Icon::from(IconName::File).xsmall()))
                .child(said(files, "file"))
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)
                });
            h_flex()
                .debug_selector(|| "pull-counts".into())
                .flex_none()
                .gap_2()
                .children(commits)
                .child(files)
                .child(div().text_color(success).child(format!("+{added}")))
                .child(div().text_color(red).child(format!("-{deleted}")))
        };
        gpui::container_query(move |size, window, cx| {
            let counted = crate::chrome::width_of(counts(true), window, cx);
            let stacked = if stack.is_some() { STACK } else { px(0.) };
            let words = counted + stacked + WHO <= size.width;
            h_flex()
                .size_full()
                .gap_2()
                .overflow_hidden()
                .child(who.max_w(px(if words { 160. } else { 100. })))
                .child(head)
                .child(
                    Icon::from(IconName::ArrowRight)
                        .xsmall()
                        .text_color(muted)
                        .flex_none(),
                )
                .child(base.max_w(px(if words { 160. } else { 90. })))
                .children(stack)
                .child(counts(words))
        })
        .into_any_element()
    }

    /// The pull request's title, state, and branches.
    pub(super) fn pull_header(&self, pull: &PullRequest, cx: &mut Context<Self>) -> AnyElement {
        let (review, finish) = (self.review_button(cx), self.finish_panel(cx));
        let (actions, actions_panel) = (self.actions_button(cx), self.actions_panel(cx));
        let conversation = self.conversation_button(pull, cx);
        let reviews = self.review_chips(pull, cx);
        let merge = self.merge_chip(pull, cx);
        let auto_merge = self.auto_merge_chip(pull, cx);
        let summary = self.pull_summary(pull, cx);
        let (threads_button, arrows) =
            (self.threads_button(pull, cx), self.comment_arrows(pull, cx));
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (state_icon, color) = crate::chrome::pull_icon(pull.state, pull.draft, cx);
        let state = match (pull.state, pull.draft) {
            (PullState::Open, true) => "draft",
            (PullState::Open, false) => "open",
            (PullState::Merged, _) => "merged",
            (PullState::Closed, _) => "closed",
        };
        let unread = self.unread();
        // While limited: what is shown and All changes; else Since my review, when there is a
        // review of an older head.
        let range = if self.pr.full_range.is_some() {
            let step = |id: &'static str, by: isize, icon, words, action: &dyn gpui::Action| {
                Button::new(id)
                    .debug_selector(move || id.into())
                    .ghost()
                    .xsmall()
                    .icon(icon)
                    .tooltip_with_action(words, action, Some(crate::DIFF_CONTEXT))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let result = this.step_commit(by, window, cx);
                        this.report(result, cx);
                    }))
            };
            let steps = (self.commits().len() > 1).then(|| {
                crate::chrome::group(cx)
                    .child(step(
                        "previous-commit",
                        -1,
                        IconName::ChevronUp,
                        "Previous commit",
                        &crate::PreviousCommit,
                    ))
                    .child(step(
                        "next-commit",
                        1,
                        IconName::ChevronDown,
                        "Next commit",
                        &crate::NextCommit,
                    ))
            });
            Some(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.warning)
                            .child(self.limited_to()),
                    )
                    .children(steps)
                    .child(
                        Button::new("all-changes")
                            .outline()
                            .xsmall()
                            .label("All changes")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let result = this.limit(None, window, cx);
                                this.report(result, cx);
                            })),
                    ),
            )
        } else {
            let reviewed = (pull.reviewed_oid.as_ref()).filter(|oid| **oid != pull.head_oid);
            let since = self.pr.since_left.as_ref();
            // Left at the head reviewed: one button says both.
            let left = since.filter(|since| Some(&since.from) != reviewed);
            let base = &pull.base_ref;
            let review = reviewed.map(|reviewed| {
                let unready = self.unready(&[reviewed.as_str()]);
                let none = self.pr.since_review == Some(0);
                let label = match self.pr.since_review {
                    Some(0) => "No changes since my review".to_owned(),
                    Some(files) => {
                        let files = crate::activity::counted(files, "file");
                        format!("Since my review ({files})")
                    }
                    None => "Since my review".to_owned(),
                };
                let about = match (unready, none) {
                    (Some(why), _) => why.to_owned(),
                    (None, true) => {
                        format!("The commits since change no file, except for what {base} changed")
                    }
                    (None, false) => format!(
                        "Changes since the commit you last reviewed, without those of {base}"
                    ),
                };
                Button::new("since-review")
                    .debug_selector(|| "since-review".into())
                    .outline()
                    .xsmall()
                    .label(label)
                    .disabled(unready.is_some() || none)
                    .tooltip(about)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let result = this.since_review(window, cx);
                        this.report(result, cx);
                    }))
            });
            let left = left.map(|since| {
                let files = crate::activity::counted(since.files, "file");
                Button::new("since-left")
                    .debug_selector(|| "since-left".into())
                    .outline()
                    .xsmall()
                    .label(format!("{files} changed since you were here"))
                    .tooltip(format!(
                        "Changes since you last had it open, without those of {base}"
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let result = this.since_left(window, cx);
                        this.report(result, cx);
                    }))
            });
            (review.is_some() || left.is_some())
                .then(|| h_flex().gap_2().children(review).children(left))
        };
        let messages = self.header_messages(cx);
        let [threads, talk, page] = std::array::from_fn(|_| crate::chrome::group(cx));
        let url = pull.url.clone();
        let github = Button::new("open-on-github")
            .ghost()
            .xsmall()
            .icon(IconName::ExternalLink)
            .tooltip(format!("Open {url}"))
            .on_click(move |_, _, cx| cx.open_url(&url));
        let refresh = Button::new("refresh-pull")
            .ghost()
            .xsmall()
            .icon(IconName::RefreshCw)
            .loading(self.pr.refreshing)
            .disabled(self.pr.refreshing)
            .tooltip("Read the pull request again (F5)")
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.refresh_asked(window, cx);
                this.report(result, cx);
            }));
        let edit = pull.can_edit.then(|| {
            Button::new("edit-pull")
                .debug_selector(|| "edit-pull".into())
                .ghost()
                .xsmall()
                .icon(IconName::Pencil)
                .selected(self.pr.editing_pull)
                .tooltip("Edit the title and description")
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.edit_pull(window, cx);
                    this.report(result, cx);
                }))
        });
        v_flex()
            .border_b_1()
            .border_color(border)
            // The title has its own line, so the buttons do not cut it short.
            .child(
                h_flex()
                    .gap_2()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .child(crate::chrome::state(state_icon, state, color))
                    .children(reviews)
                    .children(merge)
                    .children(auto_merge)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(muted)
                                    .child(format!("#{}", pull.number)),
                            )
                            .map(|d| match self.pr.editing_pull {
                                true => d
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .debug_selector(|| "pull-title-box".into())
                                            .child(Input::new(&self.pr.pull_title)),
                                    )
                                    .children(self.pull_edit_buttons("title", cx)),
                                false => d.child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .font_semibold()
                                        .child(crate::chrome::title_line(&pull.title, cx)),
                                ),
                            }),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_2()
                    .px_3()
                    .pb_2()
                    .child(
                        div()
                            .debug_selector(|| "pull-summary".into())
                            .flex_1()
                            .min_w(px(320.))
                            .h_6()
                            .text_xs()
                            .text_color(muted)
                            .child(summary),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .when(!unread, |d| {
                                d.child(threads.child(threads_button).children(arrows))
                                    .child(talk.child(conversation))
                            })
                            .child(page.child(refresh).child(github).children(edit))
                            .when(!unread, |d| d.child(actions).child(review)),
                    ),
            )
            // Its own line, so it is not cut short.
            .children(range.map(|range| range.px_3().pb_2().text_sm()))
            .children(messages)
            .children(actions_panel)
            .children(finish)
            .into_any_element()
    }

    /// Review thread `i` of the pull request: its lines, whether it is resolved or outdated,
    /// and its comments.
    pub(super) fn thread_card(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(thread) = self.pull.as_ref().and_then(|p| p.threads.get(i)) else {
            return div().into_any_element();
        };
        let rows = self.thread_rows(thread);
        let theme = cx.theme();
        let (muted, border, active, info, bg, warning) = (
            theme.muted_foreground,
            theme.border,
            theme.list_active,
            theme.info,
            theme.background,
            theme.warning,
        );
        {
            let lines = match thread.lines() {
                Some(lines) if thread.line.is_some() => lines,
                _ if thread.file => "on the file".into(),
                Some(lines) => format!("was {lines}"),
                None => "was line ?".into(),
            };
            let (success, fg) = (theme.success, theme.foreground);
            let tags = || {
                [
                    thread
                        .outdated
                        .then(|| crate::chrome::chip("outdated", warning)),
                    thread
                        .resolved
                        .then(|| crate::chrome::chip("resolved", success)),
                ]
                .into_iter()
                .flatten()
            };
            let here = self.is_at_cursor(i, rows.as_ref());
            let toggle = thread.resolved.then(|| {
                let collapsed = self.collapsed(i);
                Button::new(("toggle-thread", i))
                    .ghost()
                    .xsmall()
                    .icon(if collapsed {
                        IconName::ChevronsUpDown
                    } else {
                        IconName::ChevronsDownUp
                    })
                    .tooltip(if collapsed {
                        "Show the thread"
                    } else {
                        "Hide the thread"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let result = this.toggle_thread(i, cx);
                        this.report(result, cx);
                    }))
            });
            if self.collapsed(i) {
                // One line: where, the tags, the first comment's author, and the comment count.
                let first = thread.comments.first();
                let author = first
                    .and_then(|c| c.author.clone())
                    .unwrap_or("ghost".into());
                let count = match thread.comments.len() {
                    1 => "1 comment".to_string(),
                    n => format!("{n} comments"),
                };
                return h_flex()
                    .id(("thread", i))
                    .w_full()
                    .max_w(px(720.))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_1()
                    .rounded_md()
                    .bg(bg)
                    .border_color(if here { info } else { border })
                    .when(here, |d| d.bg(active))
                    .opacity(0.7)
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(IconName::MessageSquare).xsmall())
                    .child(div().flex_none().child(lines))
                    .children(tags())
                    .child(self.badge(&author))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!("{author}   {count}")),
                    )
                    .children(toggle.map(|t| div().flex_none().child(t)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_thread(i, cx)))
                    .into_any_element();
            }
            let comments: Vec<_> = thread
                .comments
                .iter()
                .enumerate()
                .map(|(j, comment)| {
                    let commit = self
                        .suggestion(i, j)
                        .map(|_| self.commit_button(i, j, &comment.id, cx));
                    let author = comment.author.clone().unwrap_or("ghost".into());
                    crate::comments::with_menu(v_flex(), self.review_comment_menu(comment))
                        .debug_selector(move || format!("comment-{i}-{j}"))
                        .gap_1()
                        .when(j > 0, |d| d.pt_2().border_t_1().border_color(border))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .text_xs()
                                .child(self.badge(&author))
                                .child(div().font_semibold().text_color(fg).child(author))
                                .child(
                                    div()
                                        .text_color(muted)
                                        .child(crate::chrome::ago(&comment.created_at)),
                                )
                                .when(comment.pending, |d| {
                                    d.child(crate::chrome::chip("pending", warning))
                                })
                                .children(crate::outbox::chip(&comment.id, cx)),
                        )
                        .child(
                            v_flex()
                                .pl(px(26.))
                                .gap_1()
                                .child(self.comment_body(
                                    &comment.id,
                                    false,
                                    self.drawn_body(
                                        &format!("thread-comment-{i}-{j}"),
                                        i,
                                        &comment.body,
                                        cx,
                                    ),
                                    comment.hiding.hidden.as_deref(),
                                    cx,
                                ))
                                .children(commit)
                                .child(self.comment_footer(&comment.into(), false, None, cx)),
                        )
                })
                .collect();
            v_flex()
                .id(("thread", i))
                .w_full()
                .max_w(px(720.))
                .gap_2()
                .p_2()
                .border_1()
                .rounded_md()
                .bg(bg)
                .border_color(if here { info } else { border })
                .when(here, |d| d.bg(active))
                .when(rows.is_none() || thread.resolved, |d| d.opacity(0.7))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(muted)
                        .child(Icon::new(IconName::MessageSquare).xsmall())
                        .child(lines)
                        .children(tags())
                        .child(div().flex_1())
                        .children(toggle),
                )
                .children(comments)
                .child(self.thread_actions(i, thread.resolved, false, cx))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.pick_thread(i, cx)))
                .into_any_element()
        }
    }

    /// Thread `i`'s reply box when it is open here (in the conversation panel when `panel`,
    /// else under the thread's lines), else its Reply button, and its Resolve or Unresolve
    /// button.
    pub(super) fn thread_actions(
        &self,
        i: usize,
        resolved: bool,
        panel: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.thread_waits(i) {
            return div().into_any_element();
        }
        let resolve = Button::new(("resolve", i))
            .ghost()
            .small()
            .icon(if resolved {
                IconName::Undo2
            } else {
                IconName::Check
            })
            .label(if resolved { "Unresolve" } else { "Resolve" })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Err(error) = this.set_resolved(i, !resolved, cx) {
                    this.pr.sync_error = Some(error);
                    cx.notify();
                }
            }));
        if self.pr.replying != Some(i) || self.pr.reply_in_panel != panel {
            let reply = Button::new(("reply", i))
                .ghost()
                .small()
                .icon(IconName::Reply)
                .label("Reply")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let result = if panel {
                        this.open_panel_reply(Some(i), window, cx)
                    } else {
                        this.open_reply(Some(i), window, cx)
                    };
                    this.report(result, cx);
                }));
            return h_flex()
                .flex_wrap()
                .gap_1()
                .child(reply)
                .child(resolve)
                .into_any_element();
        }
        let in_review = self.review_pending();
        let sending = self.sending;
        let send =
            |id: &'static str, label: &'static str, in_review: bool, cx: &mut Context<Self>| {
                Button::new((id, i))
                    .small()
                    .label(label)
                    .loading(self.pending((id, i)))
                    .disabled(sending)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let result = this.send_reply(in_review, window, cx);
                        this.pressed((id, i), result, cx);
                    }))
            };
        // With a review pending, adding to it leads.
        let (now, review) = (
            send("send-reply", "Reply now", false, cx),
            send("add-reply", "Add to review", true, cx),
        );
        let (now, review) = if in_review {
            (now.ghost(), review.primary())
        } else {
            (now.primary(), review.ghost())
        };
        let cancel = Button::new(("cancel-reply", i))
            .ghost()
            .small()
            .label("Cancel")
            .on_click(cx.listener(move |this, _, window, cx| {
                let result = this.open_reply(None, window, cx);
                this.report(result, cx);
            }));
        let buttons = if in_review {
            h_flex().flex_wrap().gap_2().child(review).child(now)
        } else {
            h_flex().flex_wrap().gap_2().child(now).child(review)
        };
        let suggest = self.lines_to_suggest_on(i).is_ok().then(|| {
            Button::new(("suggest-reply", i))
                .ghost()
                .small()
                .label("Suggest")
                .tooltip("Add a suggested change of these lines")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let result = this.suggest_in_reply(window, cx);
                    this.report(result, cx);
                }))
        });
        v_flex()
            .gap_2()
            .child(crate::comments::markdown_box(
                "reply",
                &self.pr.reply,
                self.page_url(),
            ))
            .child(
                buttons
                    .items_center()
                    .children(suggest)
                    .child(cancel)
                    .child(crate::chrome::send_hint(cx))
                    .child(div().flex_1())
                    .child(resolve),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Earlier;

    #[test]
    fn earlier_commits_are_waited_for_and_missing_ones_said() {
        let (reviewed, other) = ("r1", "r2");
        assert_eq!(Earlier::Unasked.unready(&[reviewed]), None);
        assert_eq!(
            Earlier::Fetching("h".into()).unready(&[reviewed]),
            Some("fetching earlier commits...")
        );
        let here = Earlier::Here {
            head: "h".into(),
            missing: vec![reviewed.into()],
        };
        assert_eq!(
            here.unready(&[other, reviewed]),
            Some("that commit is no longer on GitHub")
        );
        assert_eq!(here.unready(&[other]), None);
    }
}
