# Pull Request Review

Reviewing GitHub pull requests (ARCH-3), built for very large ones (ARCH-5).

## REVIEW-1 Opening a pull request

By number in the current repository, by URL, or from a list: review requested from me, mine,
and recently viewed. `detente review 1234` opens one from the CLI.

Built: `detente review` (CLI-4), the command `open_pr`, and the MCP tool `open_pr`. The client
(the CLI or the MCP server) reads the pull request and fetches its base and head commits
(`detente_core::github::load`), so the app only reads git. A pull request of a repository
named in full (`OWNER/NAME#N`, a URL) belongs in the first work tree with a remote of that
repository: the one the command ran in, then the folders opened lately. With none, it is
fetched by URL into the first of them that shares history with it (a fork, or a fork's
upstream: one of the pull request's commits, or a commit a branch or tag there is at, is
here); when none does, nothing is fetched and the error names the pull request's page, so a
repository is never downloaded into an unrelated one. The base and head fetched are kept under
`refs/detente/pull/OWNER/NAME/N/{base,head}` (in no branch list, never pushed), so a later
fetch brings only what is new and `git gc` keeps them; when the lists are read, those of pull
requests with no kept copy (ARCH-5), or closed with a copy over 30 days old, are removed
(`detente_core::saved::prune`). The window shows it as a diff view
(WORKSP-8) from the merge base to the head, under a header with its state, number, title,
author, branches, and file and line counts (in this header and every view's, a button has a border, its own or
that of its group, `chrome::group`, and what only informs has none); its description is the first card of the
conversation (REVIEW-2), which opens with the pull request when it has one, so the diff starts
under the header. Opening it again updates its tab (`crates/detente-gui/tests/pulls.rs`). `detente review`
without a pull request, and the MCP tool `list_pull_requests`, list the repository's open pull
requests that ask for the viewer's review and the viewer's own, most recently updated first with
those of a stack together, the highest first (`detente_core::github::list`, `stack_order`), and then
those of the repository opened lately with `detente
review` or `open_pr`, open or not, latest first. The latest 50 are kept in
`$XDG_STATE_HOME/detente/recent.json` (`~/.local/state` without it, or the file
`DETENTE_RECENT` names) (`detente_core::recent`). In the window, secondary-alt-p lists the same
three groups in the side panel for the repository of the focused pane's view (else the first
view's), read off the UI thread, with refresh and close icon buttons, and after those that ask for
review a fourth, shown when it has any: those the viewer reviewed and does not have to again, whose
head is not the commit of their latest review (`PullLists::pushed`, in the same request). Each group is headed by its
count, and each row has its state icon and title over its number and author, and at the right how it
stands: a chip when it conflicts, its comment count, its place in a stack, how many approve (a
green check in a circle) and ask for changes (a red cross in one) by each reviewer's latest review
that does either (`detente_core::github::Reviews`), the combined state of its checks (a check, a
cross, or a clock while they run, `checks_state`; left out when it has none or the token may not
read them), and the lines it adds and deletes. A search result adds its labels, in their colors.
The author is only the login here, to leave the labels room. The viewer's own say their
branch in its place. What is between backticks in a title
shows as code, here, in the header, and on an issue (`chrome::title`). How long
ago it was last updated is at the right of its title (`3d`; the minute in the tooltip). The
recently viewed show from the disk at once, their icon muted, then as GitHub has them now, merged
and closed ones too, read in one request after the lists (`Client::viewed`); one GitHub does not
give stays as it was. A group that could not be read is left out, the error over them saying why.
While the app is in front the groups are read again every 3 minutes without
showing it, and soon after coming back to it (`Workspace::reread_lists`); a read that fails
leaves them as they were, and the keys stay on the pull request they were at. When all the
groups are empty, one line says so in place of the groups, with a button
to All pull requests. The tabs are one
segmented control (All pull requests is Pulls there in a narrow panel, `NARROW_TABS`) and the search box has a search icon. The row of the pull request shown in the
focused pane is filled, and a row's icon is a spinner while a tab reads it. Choosing one shows it
at once in the focused pane, with the number, title, author, and state the list has, records it
as viewed, and brings its conversation forward in the side panel (its threads, when its tab has
those open). It is read in its tab (`DiffView::for_pull`, `crates/detente-gui/src/diff/opening.rs`):
it is asked for in two requests at once (`detente_core::github::read_pull_in_stages`), its
overview with the first of its files and checks, and its threads and timeline, which GitHub takes
longer over. The header and the description show when the overview is read, then the files and the
diff when its commits are fetched (`Unfetched::fetch`), the diff's place saying what it waits for
and for how long, then the threads and timeline, whose place says they are being read
(`PullViewState::partial`). Until then a diff from an earlier commit, `get_threads`, and a tour's
places say it is still being read, and no copy is kept. A failure shows in the header, with Try
again in the diff's place; one of the threads and timeline leaves the diff. One read before, also before the app last quit, shows from its copy (ARCH-5)
until it is read, its diff too when its commits are still in the repository. A For You tab lists
the open pull requests of every repository that ask for the viewer's review, without those of
archived repositories (`Client::concerning`, the 50 updated last, with how many there are), or with its Reviewed
those they reviewed that are not theirs and do not ask for their review now, the ones pushed to
since that review first, with the chip "pushed since your review" (`Item::pushed`), or with its Assigned and
Mentioned those assigned to the viewer or mentioning them, or with Created the viewer's own
(NextReview then goes by the listed repository's requests),
each row naming its repository. To review and Reviewed are read in one request, whichever shows, as NextReview goes
through both. A box over these searches the pull requests of every repository the viewer can see, 300 ms
after typing stops, in place of the one chosen (`Client::pulls_matching`,
`crates/detente-gui/src/pulls/everywhere.rs`): what it says goes to GitHub as it is, `org:`, `repo:`, and
`label:` included, with `is:open`, `archived:false`, and the newest updated first unless it says otherwise,
and the first 50 are listed. Up from the first row goes to it. A choice, the Inbox, or an empty box ends the
search. The star in the box, or KeepSearch, keeps what it says in `[github] searches` (WORKSP-12), or takes it
out, and each kept has a button beside the choices. NextReview goes by the listed repository's requests
while a search shows. Its Inbox lists the viewer's unread notifications, the 50 updated
last (`Client::notices`, `crates/detente-gui/src/pulls/inbox.rs`): a click opens what one is about, at its latest comment unless a review is asked for,
in the browser when the app has no tab for it, and marks it read on GitHub, and its Done button
takes it out (back, with why, when GitHub refuses). GitHub gives them to a classic token only (the
`gh` CLI's too), and with another the tab says so. Those of a repository are together under its
name and how many it has, whose Done takes them all out, one after the other; `e` takes out the one
at the keys (`FinishNotice`), which are at the first once the Inbox is opened, at one that was
clicked, and back at one that GitHub kept. One taken out is not listed again until something new happens there,
though GitHub's list may lag. The Inbox button says how many are unread, read with For You's
pull requests. The tab is read again with the lists and stays when another work tree
is listed. Opening one shows it from the listed work tree, else from a folder shown lately, whose
remote is its repository, or its clone (`Workspace::open_request`); with none, the tab says so
and offers to clone it (REVIEW-11) or its page in the browser
(`crates/detente-gui/tests/pull_list.rs`). A row of a
pull request that changed since it was viewed has a dot: the recently viewed are kept with when
(`Viewed::viewed_at`), a pull request showing in front counts as viewed each time it is read,
and one never viewed has no dot. Above a search's results, Author puts `author:` at the end of
the box for a login, Label lists the repository's labels in their colors, under a box that
narrows them (`enter` picks the first), each adding or taking out its `label:"NAME"`, and
Assigned and Draft (of pull requests) do the same with `assignee:@me` and `draft:true`. The sort button beside the count puts a
`sort:VALUE` in the box; without one the newest updated come first (`Client::search`). What the
box says is the whole filter. NextReview
(`secondary-alt-n`) opens the pull request after the shown one, around the list's end, of those
that ask for the viewer's review: For You's while that tab shows, else the listed repository's,
which are listed first when they are not (`crates/detente-gui/src/pulls/queue.rs`). Those of a
stack come the lowest first, and the one on what was just reviewed is next. Those pushed to since the
viewer's review follow them. A review
submitted here, the user's or an agent's (`ReviewSent`), takes its pull request out of both, and
its header then names the next with how many are left (`PullViewState::next_review`,
`crates/detente-gui/tests/review_flow.rs`). Once the lists are
read, the first 10 pull requests that ask for the viewer's review are read ahead, one after the
other off the UI thread: each is read, its commits fetched (leaving `FETCH_HEAD`), and its copy
kept, so it opens as one read before does. The viewer's own among the first 10 listed that they
opened before, so have a copy, follow when they changed. Those open in a tab or whose copy is as new as the
list are passed over, one is tried once until it changes, a failure ends it and is only logged,
and closing the list stops it. `[github] read_ahead = false` (WORKSP-12) turns it off
(`Workspace::read_ahead`, `detente_core::saved::read_ahead`).

An avatar is the picture of the account on github.com, asked for without a token
(`https://github.com/LOGIN.png`) as it is first drawn, 4 at a time off the UI thread, and kept for a
week in `avatars` beside the recently viewed's file, at most 500 (`detente_core::avatars`). A name that
leads to no picture there may be an app's (`github-actions`): its `avatar_url` is asked for at
`https://api.github.com/users/LOGIN[bot]`. It is a letter in a color of the name while it is read, when
the account has none, for a team or a git author,
and for an account on another host, whose name is not sent to github.com
(`crates/detente-gui/src/avatars.rs`, `crates/detente-gui/tests/pulls.rs`). `[github] avatars =
false` (WORKSP-12) shows letters only.

Descriptions and comments show their pictures, attached or linked, as Markdown or `<img>`. Only those
GitHub serves are read: attachments, files in a repository or on `*.githubusercontent.com`, and the
badges of workflows, Dependabot, and Copilot's reviews (`github.githubassets.com`), the only ones
taken as SVG. A `<picture>` shows its version for the theme. Any other host would learn who
reads the comment, so its pictures show their text. They are read as they are first drawn, 4 at a
time off the UI thread, up to 10 MB each, and one that fails is asked for again after 5 minutes. An
attachment that answers 404 (of a private repository) is asked for again with the token, which only
github.com is sent (`detente_core::pictures`). One is scaled down to 1600 by 6400 pixels, an
animated one shows its first frame, and past 192 MB decoded those off the screen are dropped. A
click opens the original in the browser (`detente_core::github::references`,
`crates/detente-gui/src/web_pictures.rs`, `crates/detente-gui/tests/pulls.rs`).

Others can be chosen meanwhile, each read in its own tab, and a tab that finishes
does not come forward; one whose tab is open comes forward and is read again
(`Workspace::start_pull`, `crates/detente-gui/src/pulls.rs`,
`crates/detente-gui/tests/pull_list.rs`). The base and head commits are fetched in one `git
fetch`, and earlier heads in another, each falling back to one commit at a time. The
panel's other tabs, All pull requests and Issues, search every pull request or issue of the
repository on GitHub (`Client::items`, 50 at a time, most recently updated first) as the box
is typed in, once typing pauses for 300 ms, with Open, Closed, and All filters; while GitHub
has more, Load more under the results (or down from the last row) reads the next 50 and adds
those not listed yet (`Workspace::load_more_items`); the box takes
GitHub's search syntax (`label:bug`, `author:ann`), less the qualifiers that would leave the
repository or kind (`repo:`, `org:`, `user:`, `owner:`, `type:`, `is:pr`, `is:issue`), which are
dropped. Refresh reads the lists and the shown tab's search again. A pull request opens in the
window as above. An issue opens in the panel in place of the lists (`Client::issue`, read off the UI
thread): its state as a chip, number and title, labels, and assignees, its description and every
comment as Markdown in a card headed by the author's avatar, name, and date, between them a line for
each thing that happened (labels, assignments, closing and what closed it, mentions: `Issue::events`,
`crates/detente-gui/src/happened.rs`, as in a pull request's timeline, REVIEW-5), and a box whose
Comment (or secondary-enter) posts a comment and adds it below once GitHub has it. A comment written and not posted is kept for the issue while the window
is open (`Workspace::issue_drafts`) and given back when it is shown again, and the window asks
before closing or quitting with one. Comment is disabled while the box is blank. The description and
each comment have Quote, which adds them to the box quoted, and reactions. The box and its buttons stay
in view under the rest, which scrolls, in the panel and in a tab (`issue::IssuePage`), with why something
could not be read or sent over it (`sign_in::error_line`). An open issue is read again, showing nothing of
that but what is new, when its tab is chosen, its window is come back to, or a comment was posted, 60 s or
more after it was read, unless something about it is being sent (`Workspace::refresh_issue`). Actions of
the window are about the issue in front: that of the shown tab, or the list panel's when it was clicked in
last. Close issue asks why,
Close as completed, Close as not planned, or Close as duplicate, which asks for the other issue by
number or link (Not yet drops it), and Reopen issue opens it again. With something written in the box
they say Close with comment and Reopen with comment, and post it first (`Workspace::end_issue`). The
chip says `not planned` or `duplicate` for one closed so. Only its author and those with triage
access close or reopen it, and only the latter label and assign it (`Issue::may_close`,
`Issue::may_triage`): the controls are left out for others, and shown when what the viewer may do is
not known. When the viewer can edit it, a pencil opens boxes for its title and description (Save or
secondary-enter sends what was changed in them, `Client::save_texts`, REVIEW-5, and closes them unless
more was typed meanwhile; text not saved is kept for the issue as a comment is,
`Workspace::issue_texts`). Its assignees are pills that take them off, and a button lists who to
add (`Workspace::pick_for_issue`); while it has none, Assign yourself assigns the viewer. Open in Tab moves the issue to a tab of the focused
pane (`Workspace::open_issue_tab`), with what is written in it; opening it from the list shows that
tab, and closing the tab keeps what is written (`Workspace::issue_tabs`). Its assignees and its labels
are a row each of one card, as a pull request's are (REVIEW-2). A tab at least 960 pixels
wide has them and its details beside the conversation, where they stay in
view as it scrolls. Each label
is a pill whose x removes it, and a button lists the repository's other labels as pills under a box
that narrows them, and stays open to add more than one, as the assignees' does: each picked shows at once,
and one picked while another is sent is sent after it (`picker::Changes`). Each change is made off the UI
thread and then the issue is read again, and a failure shows in the panel (`Client::close_issue`,
`Client::close_as_duplicate`, `Client::reopen_issue`, `Client::set_labels`). Issues (a back arrow) goes back to the list, Refresh reads it again, and GitHub
opens it in the browser (`crates/detente-gui/src/issue.rs`). The list opens on the tab shown
last while the app runs (`LastTab`); secondary-alt-o (ListIssues, Review > Issues) opens it on
Issues, or closes it when it shows them, and closing the list focuses the shown view. Either
key brings a list that is behind another section, or in a hidden panel, to the front in place of
closing it (`Workspace::list_in_front`), and gives the list the keys: the search box on the searched tabs, else the rows. Up and down
(j and k, g g and G in vim mode) move a ring over the rows, scrolling it into view; down
from the search box goes to the first result and up from it goes back; enter (o in vim
mode) opens the row; escape goes back from an issue to the list, else to the focused pane
(`Workspace::list_move`, `PullList::rows`). The plus on the Issues tab, or Review > New
Issue... (`NewIssue`), shows a form in the panel in place of the lists
(`Workspace::start_new_issue`, `crates/detente-gui/src/new_issue.rs`): title and description, with
a button for each of the repository's Markdown templates (`Client::issue_target`; YAML issue forms
are not offered). A template fills the title and description, asking first when
that would replace what is written, and one without a title keeps a title typed. With triage access
the form also lists assignees and labels (`picker::Chosen`), each a pill that takes it back beside a
button that lists what to add, as REVIEW-9's does, and a template's take the place of the last
one's. Without it they are left out, the form says what the template gives, and GitHub adds that
(`NewIssue::template`). A button opens GitHub's page for a new issue, which has the forms. Open (or
secondary-enter) creates the issue (`Client::create_issue`) and shows it in the panel; a refusal
shows in the form, which keeps its text. Escape or Back keeps the text too, and closing the
window asks before losing it (`crates/detente-gui/tests/new_issue.rs`). The
header's GitHub opens the pull request's URL in the browser, and Refresh (f5 or secondary-r)
reads it and fetches its commits again off the UI thread, then shows it in place, keeping the
shown file, whether the conversation is open, the reply box when its thread remains, and the
threads open in the conversation panel; a failure shows in the header and leaves the view as it was
(`DiffView::refresh_asked`, `DiffView::update_pull`, `crates/detente-gui/tests/pulls.rs`).
While its window is in use, a shown pull request is asked every minute when it last changed, its
checks' combined state, and whether it can be merged (`Client::pull_status`, a small query; while
GitHub is still working out the last, up to 5 times more 4 s apart, what was known before showing until
then). Whether it can be merged shows
at once; when either of the others moves, it is read again as Refresh does,
unless the diff is limited to some commits, a reply or new comment box is open, or a comment is
being sent, when the header says it changed and it is read once that ends, or on Refresh
(`DiffView::polled`). What was read while one of these began is held the same way, and so is reading it
again after anything done to it here, whose outcome shows at once (`DiffView::read_again`). Such a read,
which the user did not ask for, leaves what the header says failed or was done, and one wanted while
another is under way follows it. When it then has
other commits while a merge waits to be confirmed or the review's box is open, the question is taken
back and the header says that commits were pushed (`DiffView::pushed`).

In the background, while the checks of the pull request in front run and `notify.checks` is on,
it is asked every fifth of those times. Checks seen to pass or fail send a notification
(WORKSP-7); the pull request is not read again until its window is active, or the notification is
clicked (`crates/detente-gui/tests/pulls.rs`).

The header's Actions opens a panel under it. Its first line says how an open pull request stands,
each part with an icon: its approvals (of those needed) or who requested changes, how many of its
checks failed or are to finish, and whether it conflicts with or is behind its base (`stands`,
`crates/detente-gui/src/diff/actions.rs`). Then come a row to merge it, one to change it (draft,
base, closed), and one to work on it locally, with what the pull request's state allows: Squash N
commits and merge, Merge N commits, and Rebase N commits and merge (`merge_button`; N is
`PullRequest::commits`) for an open one that is not a draft, those its
repository allows (`PullRequest::merge_methods`), the one the user merged by last first, each
asking to confirm (`Confirm: squash N commits into BASE` or Not yet) and expecting the head shown,
so it fails if the branch has moved (`Client::merge`). While a merge or squash waits, boxes hold the
title and message of its commit, filled as GitHub would (`PullRequest::message_for`), and are sent as they
then are; a blank title is refused, and edited text counts as not sent (`has_unsent`): it is there again
when the merge is asked for next, also after Not yet or another action (`drop_unedited_merge`). Delete the
branch after merging, unchecked, shows when the viewer can delete the head branch and it is in the
repository, not a fork: after the merge it is deleted on GitHub (`Client::delete_merged_branch`), and when
that fails the merge stands and the notice says the branch was not deleted. Local branches are not
touched. The open pull requests opened into the branch are opened into its base first, as GitHub closes them when
their base is deleted over its API; when one can not be, the branch stays, and those that were moved are named with the error. The box and
Delete branch name those to move. A branch with commits pushed since the merge stays too, which the error says.
A viewer known to have only read or triage access (`PullRequest::permission`) is offered no
merge and told who can (`may_merge`); converting to a draft and back is offered to the author and those
who can write (`may_edit`), and closing to those with triage access too (`may_close`). When the
permission is not known everything is offered, and GitHub's refusal is shown. Nothing moves under the mouse
as GitHub answers: what may come and go meanwhile, such as Update branch, is last in its row, and the notes are
under the rows. There a line says what GitHub says of merging, where the first line does not
(`PullRequest::merge_state`): conflicts with the base, which disable the merge buttons; a branch
behind the base; what its base branch's rules still want (`PullRequest::missing`, from the
rulesets and branch protection in `PullRequest::rules`: approving reviews needed and given, who
requested changes, also once asked to review again (`Reviewer::against`), the required checks that
failed or have not finished, by name, threads to
resolve, a code owner's approval), or that a required review or check is missing when they cannot
be read; checks that are not required failing or running; or that it is still being worked out.
Agents read the same as `missing` in `get_checks` and `get_pull_request`. The first three also show as a chip beside the
header's state (conflicts, behind, blocked), which opens the row. The row also has Ready for review for a draft (`Client::ready_for_review`); Close
for an open one and Reopen for a closed one (`Client::set_open`), which are beside Comment in the conversation
too, as Close with comment and Reopen with comment, while something is written there (it is posted first, and
the pull request stays as it is when that fails or waits for a connection); Check out (REVIEW-8); and
Resolve conflicts and Push (REVIEW-10). Update branch shows for an open one behind its base, or
that the viewer can update (`PullRequest::can_update_branch`), without conflicts: GitHub merges
the base into its branch, at the head shown (`Client::update_branch`). Rebase branch beside it, which
asks to confirm as it replaces the branch's commits, has GitHub rebase the branch onto the base.
While merging is blocked or the branch is behind and the viewer can turn auto-merge on
(`PullRequest::can_enable_auto_merge`), the waiting merge also offers Merge when ready, which has
GitHub make it once the requirements are met, with the same message
(`Client::enable_auto_merge`); it deletes no branch. While auto-merge is on, the header shows an
auto-merge chip, the row says how it will be merged and who turned it on, and has Turn off
auto-merge when the viewer can (`Client::disable_auto_merge`). An open one that is not a draft
has Convert to draft (`Client::convert_to_draft`).
When the viewer can edit it (`PullRequest::can_edit`), the header's Edit button opens the title in
a box in its place and the description in a box in the conversation; ctrl-enter or Save sends what
was changed (`Client::save_texts`, REVIEW-5), Cancel drops it, and while open they hold a re-read, and
edited text counts as not sent (`crates/detente-gui/tests/pulls.rs`). The actions row then has
Change base for an open one, which lists the branches of its repository fetched here, less its own,
and asks to confirm the one chosen.
Each change is sent off the UI thread, then the pull request is read again and the notice says
what was done; when GitHub refuses, or its answer is lost, it is read again too, the error shows, and
the row stays open (`crates/detente-gui/tests/pulls.rs`). When GitHub's answer to a merge, close,
reopen, ready, draft, restore, or delete of a branch is lost (`github::Failure::Unknown`), the pull
request is looked at (`Client::pull_look`): when it shows the change, it goes on as if the answer
had come, deleting the branch as asked after a merge; else the error says that the pull request may
have been merged (or the like) and to look before sending it again. A lost answer to Revert is
looked for among the viewer's pull requests of the last minutes titled `Revert "TITLE"`, and that
one is opened (`crates/detente-gui/tests/about.rs`).

A pull request stacked with others says its place in the header after its base, a stack's icon and
`2 of 3` (`DiffView::stack_button`). Those are the ones of its stack on GitHub, merged or not, and
the open ones opened into its top's branch; where it is in none (or the host has none, as GitHub
Enterprise Server), the open one whose branch it is opened into and those opened into its own.
It is read once the pull request shows and each time it is read again (`Client::stack`), one
request for a whole stack on GitHub, else one for each step: down to the one opened into the
default branch, and up through those opened into each branch; a fork's branch has none on it.
Clicking it lists the stack in the palette, the highest first, each with its base and where it stands
(draft, approved, checks fail, conflicts); choosing one shows it as one of the
lists is.
The conversation's Stack card (`DiffView::stack_card`) has a row for each, the highest first, over
the branch the lowest is opened into: its state, title, whether it conflicts or is behind, its
reviews, checks, and lines. Clicking one shows it. For one the user may edit, Link on GitHub makes
a single line of open ones a stack there, Add N to stack M puts those on top of a stack in it, and
Unlink, which asks to confirm, takes those not merged yet out of it.
Merging one in a stack on GitHub merges the open ones below it too, by the only way GitHub takes
for one (`Client::merge_stacked`), asked every 2 seconds for up to 90 whether it is done; the
actions say which those are and what is in the way of each, and the question before it names them all and the
branch they go into (`DiffView::merged_what`). Its base is not merged into its branch,
which leaves a stack GitHub does not merge: the actions lead to GitHub's page, which rebases it.
The branch of one that others of its stack on GitHub are opened into is not deleted after merging it: GitHub
moves those by itself. One opened into a branch that was merged itself says so in the actions and in the card's
last row, and Change base to BASE there has it follow: merged as it is, it would go into the dead branch alone
(`Stack::landed`: the branch is not the default one, one pull request of the repository was merged from it,
and nothing came to it since). The rows of the lists of pull requests have the place in a stack on GitHub, as `2/3`.
One opened into the branch of another open one listed (`github::Branches::on`; not a fork's branch,
nor the default one) has a line from its icon to that one's when it is the next row, else `on #N`.
`PullAbove` and `PullBelow` go one up and one down (`crates/detente-gui/src/diff/stack.rs`,
`crates/detente-gui/tests/review_flow.rs`).

## REVIEW-2 Overview

The pull request's description (rendered Markdown), state, checks, reviewers, and labels, beside
a timeline of events oldest first: commits, force-pushes (with a link to the range diff),
reviews, top-level comments, review requests, label and state changes. Top-level comments can be
replied to from the timeline.

The reviewers, the assignees, and the labels are a row each of one card (`DiffView::people_rows`,
`chrome::field`), those with none left out unless the viewer may add to them. A reviewer has an icon
for what their review says, or a clock while it is waited for, which the tooltip says in words. When
the viewer can edit the pull request, each row has a button that lists what can be added, narrowed
by what is typed: the users who can be assigned (`Client::assignable_users`), less the author and
those already asked for reviewers, and the repository's labels. Choosing one adds it
(`Client::set_labels`, `Client::set_assignees`, `Client::request_review`); an assignee's and a
label's pill remove them, and Assign yourself, while it has no assignees, assigns the viewer. It
shows at once, the list stays open, and one chosen while another is sent is sent after it
(`picker::Changes`), then the pull request is read again. In the box that narrows the list, enter
chooses the first match not chosen yet and escape closes the list; a click on one leaves the keys in the box.
One chosen stays where it is in the list, marked with a check (`picked-ID`), and a second click takes it
off (`picker::Applied`); the author is not listed as a reviewer. A reviewer who is waited for has a button that takes
the request back (`Client::unrequest_review`). The reviewers GitHub suggests are listed first
(`Client::suggested_reviewers`): those who changed or reviewed the code, and bots that review, as
Copilot. A classic token without `read:org` may not read the names of teams, and GitHub refuses it the whole query for one:
that is asked again without them (`without_teams`), and the teams asked to review are not shown.
Teams are not listed, as that takes more access (`read:org`): one typed as `org/team` is
offered as it is, and GitHub says if there is none. A bot is requested by its login and a team by its
name, a user by their node id (`Reviewer::user_id`).

Built: the state and branches in the pull request's header (REVIEW-1). The
labels, reviewers (latest review state, or requested), the head commit's checks, and every page
of the timeline (commits, force-pushes, submitted reviews, comments, review requests, labels,
closing, reopening, merging, draft changes, renames, dismissals, assignments, base changes,
stacks, auto-merge, the merge queue, milestones, the branch's deletion, and mentions) are read with
the pull request (`detente_core::github::TimelineItem`, with a one-line `summary`). Stack events are
asked for only of a host that has stacks (`timeline::fields`), closing and leaving the merge queue
by merging are not said beside the merge, and a bot's mention in another repository is left out.
The header shows
the state as a chip with its icon, then a chip for who approved and one for who requested
changes (an icon and up to 2 reviewers' avatars and logins, the rest counted and named in the
tooltip; an approval or request for changes stands when its reviewer only comments after it,
`DiffView::review_chips`), the branches as chips (a fork's head as `owner/branch`,
`diff::checkout_branch`), and icon buttons with tooltips:
Threads (unresolved / all), Conversation (its event count), refresh, and GitHub, then Actions
(REVIEW-1) and Review. A check with a page opens it in the browser when clicked (its run and
logs). One that shares its name with another shows its workflow and event, `CI / build (push)`, which
is also its `label` in `get_checks` and names it in `get_check_log` (`Check::shown`). A failed check of
GitHub Actions also has Show Log, which opens its log as text in a tab at its first error
(`Client::check_log`; `ShowCheckLog`). A log reads as GitHub's page shows it, without the marks Actions gives a line (`detente_core::job_log`): a group's title, an error (Actions' or a
tool's, `results::tone`), and a warning fill their line instead, and NextProblem, Problems, the status bar, and the marks
beside the scrollbar take the errors and warnings for a file's (`crates/detente-gui/src/code/job_log.rs`).
The first error is the first line that is one in the step Actions says failed. Agents read it with
`get_check_log` (the lines around the first error and the last ones, 200 unless told otherwise).
Re-run failed, over the checks, starts the failed jobs of each Actions run with a failed or
cancelled check again (`PullAction::RerunFailed`, `Client::rerun_failed_jobs`), once per run, then
reads the pull request; GitHub's refusal of one is shown, and does not keep the others from it. Agents
have no tool for it.
A check the base branch's rules require says so (`PullRequest::requires_check`).
With a token GitHub lets read no checks, as a fine-grained personal access token (it has no permission
for them), the pull request opens all the same (`PullRequest::checks_unread`): the Checks card says so,
with a button for the page on GitHub, `missing` names the required checks as unread, and agents get
`checks_unread`. A check GitHub failed to answer for is an error, as before.
A check that a later run of the same workflow has again, for the same event, is left out,
as on GitHub, but not for one of another workflow with the same name (`timeline::latest`); with a token that may not read workflow runs, every run's checks are listed. GitHub's
combined state counts those left out, so with such ones, and no more than 100 checks, the state is
that of the checks listed (`timeline::checks`); the lists show GitHub's. A
reviewer who reviewed has a button requesting their review again
(`Client::request_review`; of the bots, only the one that reviews with Copilot, shown as `Copilot`), after which they show as
requested, or, when they had requested changes, as that with a clock, since it stands until they
review again (`Reviewer::still_against`).
A commit in the timeline is a line: its author's picture, its subject, cut with the whole on hover,
and its hash.
The Conversation button shows them in the workspace's side panel (REVIEW-5), led by the
description as Markdown in a card, with review and comment bodies as
Markdown cards, and a box at its foot posts a top-level comment (`addComment`) that ends the
timeline once GitHub has it. Each comment or review card has Quote (with a comment's other
buttons), which adds its lines
after `> ` to the box. The right-click menu of a comment that was sent, in a thread, the timeline, or
an issue, and of a description, has Copy Link (its `url`) and New Issue from This Comment
(`QuoteInNewIssue`, `Workspace::quote_in_new_issue`), which shows the form for a new issue of the
repository (REVIEW-1) with the comment quoted at the end of its description over `Originally posted by
@LOGIN in URL`, and gives its title the keys (`comments::with_menu`). In a fork's clone that has a
remote of its parent too, issues are the parent's: for a comment of the fork the window says so instead.
CopyCommentLink and
NewIssueFromComment do the same, from the palette, for the first comment of the thread at the diff's
cursor, else the one a link led to, and in an issue for that one, else its description. Clicking a force-push limits the diff to the heads before and after it
(REVIEW-7). A review that approves or requests changes has Dismiss while the pull request is open
and the viewer can write to its repository (`PullRequest::can_write`): a box asks why, which
GitHub requires, enter or Dismiss review sends it (`Client::dismiss_review`), and the pull
request is read again; agents have no tool for it. In descriptions, comments, and issue bodies `#N` links to issue or pull request N
of the repository, `OWNER/NAME#N` to another's, `@name` to the user, and a whole commit hash to the
commit, an address of one of these on the same host is shown by its name, and `:name:` is its
emoji, as on GitHub, leaving code, links, other URLs, and HTML alone (`github::link_references`).
A click on a link to a pull request, an issue, a comment on one, an Actions run, a commit, a comparison, or a file opens it here
when a folder known has its repository (WORKSP-17), GitHub being asked which of the first two N is;
with secondary held or the middle button, and for any other page, it
opens in the browser (`crates/detente-gui/src/markdown.rs`). GitHub's alerts (`> [!NOTE]`) have
their title, icon, and color, in Markdown files and agents' text too, and a `<details>` shows its
summary until it is clicked (`github::fold_details`), which holds until the app closes; one in a
list or a quote is shown whole. A code block has its language and a button that copies it
(`chrome::CopyButton`), which says so for 2 seconds. The box of a task in the description of a pull request or an issue
the viewer may edit is ticked with a click (`Client::tick`): it shows so at once, the description is
read again and written with only that box changed, one at a time, and the box is put back, with why,
when GitHub refuses or the task is not in it any more. Those in a `<details>` and in comments are
not clickable. A line under the header saying what failed or was done has a button
dismissing it.

## REVIEW-3 Files

A tree of changed files with additions/deletions, a viewed checkbox synced with GitHub's viewed
state, and filters: unviewed only, by extension, by path. Generated, vendored, and lock files
(by `.gitattributes` `linguist-generated` and common names) are collapsed by default.
Progress (files and lines viewed) is shown.

Built: the diff view's file list with each file's added and removed lines (`git diff --numstat`;
an untracked file's lines), an icon of the file's kind colored by its change (added, modified,
deleted, renamed), its directory after its name, and a viewed circle (a check once viewed, shown
under the mouse until then); a dot marks files changed since they were viewed, and a comment icon
gives the number of the file's unresolved threads, or of its resolved ones, muted, when none are
(`DiffView::file_threads`). Over the list of
a pull request's files, the files viewed of the files listed, the share viewed as a bar (its lines, and
one more for each file, as a picture or a rename may change none: `Progress::share`), and
icon toggles for Unviewed and the directory tree. A box over the list filters it, ignoring case, by words that must all match: `*.ext` by
extension, `@name` by a code owner, `!word` excluding, anything else a substring of the path (`!@`
is the files without an owner). The owners, also in a file's tooltip, are those of `CODEOWNERS` at the
commit the diff's base names now, or at the pull request's base also while the diff is limited to some
of its commits (`detente_core::owners`, `DiffView::find_owners`), the file GitHub asks for reviews by. For
a pull request Unviewed leaves out viewed files. t (`FilterFiles`) gives it the keys: up and down
step through the files listed, enter gives them back to the diff, on the first file listed when the
shown one is not, and escape does with the filter taken off. With no file listed it says why. F8 and shift-F8, and F7 and shift-F7 past a
file's ends, step through the files listed (`crates/detente-gui/tests/diff.rs`). Checking a file, or alt-v on the shown one, marks it viewed (or
unviewed) at once and then on GitHub in the background; when GitHub refuses, the file goes back
and the header shows why (`crates/detente-gui/tests/pulls.rs`). Viewed in the diff's heading, or
alt-shift-v (MarkViewedAndNext), marks the shown file and goes to the next listed one not viewed,
around the list's end; on a viewed file the button takes the mark back
(`DiffView::mark_viewed_and_next`). In a part of the changes (a commit, a range, since a review) nothing is marked,
as the file has others: it only goes on. The mark is sent with the commit shown: when the pull request was pushed to
since and the file is another there, the mark is taken back and that is said (`Client::set_viewed`). MarkChangeRead (`alt-x`) marks the hunk at the cursor, or
those the selection touches, read, and goes to the file's next unread one, around its end; after
the last the file is marked viewed and the next one shows. On hunks that are all read it takes the
marks off, and the file's viewed mark with them. Read hunks are dimmed, their lines count in the
progress, and a file's row gives the part of it read. A hunk is known by its lines
(`Diff::numbered_hunks`), so it stays read wherever they are, and is not once they change. The
marks are of this machine: a pull request's in `N.read` beside its copy (ARCH-5), a work tree
diff's with its files marked viewed (WORKSP-8, `diff/read_hunks.rs`). Not while the diff is limited to some commits.
MarkGeneratedViewed marks each generated file, and
MarkListedViewed each the list shows, that is not viewed yet: here at once, then on GitHub one
after another in one task, listed as one entry of the activity. The first GitHub refuses ends
it: that one and those after it go back (`diff/flow.rs`). While no box in the diff has the focus
(`DIFF_ROWS_CONTEXT`), a review takes one key a step: space and shift-space (NextChange,
PreviousChange), `v` (MarkViewedAndNext), `x` (MarkChangeRead), `c` (NewComment), `r` (ReplyToThread), `e`
(ResolveThread), `a` (ApprovePull, REVIEW-6), and `?` (the command palette, which lists what
applies with its keys). Tests: `crates/detente-gui/tests/review_flow.rs`.
Moved code: once a diff's files are listed, `git diff -U0` of them all is read off the UI thread
(`Repo::hunks`), and lines removed in one hunk and added in another are matched
(`detente_core::moved`), ignoring their indentation: blocks of at least 3 lines and 40 letters and
digits, or 5 lines when lines were edited in it (up to 3 in a row), of which two thirds are the
same. Generated files, and diffs of over 200,000 changed lines, are left out. Both ends have a line
over them saying where the other is, which a click or FollowMove (`m`) goes to; lines that are the
same are gray, and those edited keep their color, with the words that differ from the line they
were (`diff/moved.rs`, `crates/detente-gui/tests/diff.rs`).
`ChangedDeclarations` lists the declarations (ARCH-4) the listed files' changes are in, by file, in
the palette: each with the names it is in, its kind, whether it was added or removed, and its
lines added and removed (`declarations::in_diff`, `diff/declarations.rs`). A line counts for the
innermost declaration it is in, a removed one for the old version's when the new has none of its
name. Choosing one goes to its first changed line. `NextDeclaration` and `PreviousDeclaration`
step through them across files (`crates/detente-gui/tests/diff.rs`). Files marked `linguist-generated`
or `linguist-vendored` in the work tree's attributes, else lock files, `.min.js`/`.min.css`, and
files under `vendor`, `node_modules`, `third_party`, or `dist`, are tagged `gen` and show a
placeholder until Show diff; F7 passes over their changes. So do large files: over 5,000 changed
lines, or over 1 MiB on a side (`LARGE_LINES`, `LARGE_BYTES`). A folded file's diff is not
computed until shown, and an agent going to one of its lines shows it. So is one of text that has its
`diff` attribute unset, which git calls binary: `git --attr-source` with the empty tree (git 2.41)
tells the two apart and counts its lines (`Changed::left_out`). A binary file (by
`git diff --numstat`) shows a placeholder with no Show diff, except an image (WORKSP-3's
formats), shown as its old version beside its new one, or the one it has, labelled added or
deleted, each read when the file is selected (`diff/images.rs`). Buttons over the two, and
`NextImageMode`, lay the new one over the old one instead, at one scale from the same corner:
swipe shows the old one left of a line and the new one right of it, onion skin blends them, and
dragging across moves the line or the blend. See-through parts are over squares, as in WORKSP-3. The choice is every diff's until the app closes
(`crates/detente-gui/tests/diff.rs`). A file that is not UTF-8 text
shows an error in place of its diff. Tree, over the list, shows it as a tree of directories, each
before its files; clicking one collapses or expands it, and showing a file expands the
directories it is in.

## REVIEW-4 Diff view

Each file's diff, split or unified, with syntax highlighting and expandable context. Review
threads show inline at their lines, with replies, resolve/unresolve, and outdated threads
marked. Selecting a line or range adds a comment; a comment can include a suggested change.
A comment can also be on a whole file. The files show one at a time or all in one scroll
(WORKSP-8).

Built: the review threads are read with the pull request (`detente_core::github::ReviewThread`:
side, lines, resolved, outdated, and the first 100 comments of each). The shown file's threads
show under the last line each is on (outdated ones after the last line), each with its lines,
its comments as Markdown under each author's avatar, name, and date, and chips for resolved,
outdated, and pending comments. The ruler beside the rows marks each thread at its first row,
yellow or, resolved, muted, and clicking a mark goes to it (`DiffView::thread_marks`). The thread at the cursor,
which the keys act on, is outlined, and clicking one goes to its first line. Each thread has Resolve (or Unresolve),
which changes it at once and then on GitHub, going back with the error shown when GitHub
refuses, and Reply, which opens a box under its comments: Reply now posts the reply right away
and Add to review adds it to the pending review (REVIEW-6); either adds it to the thread once
GitHub has it, and when GitHub refuses, the box keeps the text and the error is shown
(`crates/detente-gui/tests/pulls.rs`). Resolved threads show one line (where, the first
author, and the comment count) with a show button, which expands them, and a hide button
collapses them again;
a thread resolved here collapses, and one being replied to shows in full. New comments are
REVIEW-6; the new comment box's Suggest adds the new lines it is on in a `suggestion` block
(refused when the last line is removed). The block's fence is longer than any run of backticks
in its lines (`github::suggestion_block`), and a block is read with a fence of three or more,
closed by one at least as long (`github::body_parts`). Comments draw such a block headed
"Suggested change", the thread's lines as removed and the suggested ones as added; the lines
removed are those of the shown file (`DiffView::replaced_lines`), so an outdated thread, or one
on a file that is not shown, draws the added ones alone. A comment with a suggestion on a current,
unresolved thread on the new lines has Commit suggestion, under the thread's lines and in the
conversation, which replaces the thread's lines with it in the file at the head shown and commits
that to the head branch on GitHub, expecting that head (so it fails if the branch has moved) and that the
comment still says what is shown (`Client::still_say`). The commit's message credits who suggested it, unless that is the user (`Client::credit`). Of several
blocks in a comment that is the first, as the button then says. The pull
request is then read again (or, while a reply or comment box is open, once it closes) and the notice
names the commit. Another suggestion can be committed once that read has the new head. Add to batch
beside it chooses the suggestion instead (`DiffView::choose_suggestion`), and the header says how many
are chosen, in any file, with a button that makes one commit of them and one that drops them. Two for
the same line are refused, and none is committed then (`github::apply_suggestions`). The reply box and the box
editing a thread's comment have Suggest (REVIEW-5), which puts a block holding the thread's
lines at the cursor, on a thread a suggestion could be committed on whose lines are shown
(`crates/detente-gui/tests/pulls.rs`, `crates/detente-core/src/github.rs`).

Comments of threads and top-level comments show their reactions (an emoji and a count, marked
when the user is one of them), each a button adding the user's reaction or taking it away, and
a React button listing GitHub's eight to add; the change shows at once and goes back with the
error shown when GitHub refuses. One the mouse rests on says who left it in its tooltip
(`Client::who_reacted`): the logins GitHub names (11 at most for each reaction, though 30 are asked for), the user
as "you", and how many more. That is asked for then, one comment at a time, as with every comment it would cost much
of GitHub's limit, and an error shows in its place. A comment GitHub lets the user edit (`viewerCanUpdate`) has
Edit, which opens a box holding its text in its place, with Save (or secondary-enter) and
Cancel: the comment shows the new text once GitHub has it, and when GitHub refuses, the box
keeps the text and the error is shown. One GitHub lets the user delete (`viewerCanDelete`) has
Delete, which asks again (Delete it, Keep it; the second click of a double click answers no question of the
app's, `chrome::Answers`); the comment goes once GitHub has deleted it,
with its thread when it was the only comment (`crates/detente-gui/tests/pulls.rs`). While an edit is
not saved, another comment's Edit is refused with that, and its own gives the box the keys. What a
submitted review says as a whole has the same, but for Delete, which GitHub does not do (one that says
nothing is a line, without buttons; `crates/detente-gui/tests/about.rs`). An issue's
comments have the same (`crates/detente-gui/src/comments.rs`), an error showing under its
comment; an edit not saved is kept for the issue while the window is open
(`Workspace::issue_edits`) and, as one on a pull request, asked about before closing
(`crates/detente-gui/tests/pull_list.rs`).

A title, a description, or a comment is written only over the text its edit was made to
(`Client::save_texts` reads it first), so an edit made on GitHub meanwhile is not undone. Of a title and
description only what was changed here is written, whatever became of the other. When the same text was
changed there too, nothing is sent: the box gets both changes, merged by line and then by word
(`github::join`), the item shows what GitHub has, and the error line says to look at the box and save
again. Where both changed the same words, both versions are in the box between conflict marks, and it is
not saved while those are there (`github::has_marks`). A title changed there too is only said, and
replaced when saved again. When the thread of a reply not sent, or the comment being edited, is deleted on
GitHub, what is written goes at the end of the box for a comment on the pull request or issue, which is
said; an open edit holds the reading of a changed pull request as a reply does
(`crates/detente-gui/tests/edits.rs`).

## REVIEW-5 Conversation panel

While reading code, a side panel lists the top-level comments and reviews, newest first, and
can be collapsed. Selecting a review thread there jumps to its line. Every Markdown box for
GitHub (comments, replies, edits, the review summary, and descriptions) has Write and Preview,
the preview drawn as comments are; a box emptied or closed is in Write again. In Write, a
word starting `@` or `#` at the start or after a space, with something typed after it, lists up
to 8 completions under the box: for `@`, the people of the pull request or issue (author,
reviewers, assignees, commenters) and then the users GitHub offers to assign, read once per
repository; for `#`, the pull requests and issues listed or shown, by number or title. Up,
down, enter, tab, and escape act on the list only while it shows, and a click takes a row
(`crates/detente-gui/src/complete.rs`, `crates/detente-gui/tests/pulls.rs`). In Write, a button at the
right lists the replies the user saved on GitHub, read each time it is pressed
(`Client::saved_replies`), and a click on one writes it at the cursor. A token without the
`read:user` scope, or a GitHub App's, says what it takes
(`crates/detente-gui/src/replies.rs`, `crates/detente-gui/tests/about.rs`).

Built: the panel lists the review threads (where, the first author and comment line, its state:
open, outdated, or resolved, pending when it has a pending comment, and its comment count). Over them
are the choices All, Open, and Waiting for you, each with how many there are (`ThreadsOf`). A thread
waits for the user while it is unresolved, they wrote in it or opened the pull request, and its last
comment is someone else's; their own answers not sent or in the pending review count
(`PullRequest::waits_for_viewer`). The choice is offered only when a thread waits. One whose reply box
or edited comment is open in the list stays listed (`DiffView::lists`).
ToggleWaitingThreads (in the Pull Request menu and the palette) turns it on and off, on with the
Threads panel when neither panel lists them (`threads_that_wait_for_the_user_are_listed_and_stepped_through`).
More than 5 resolved ones not open there
are left out until Show N resolved is clicked. The description, checks, threads, and the timeline
are cards under bold headings on a tinted panel, so the areas tell apart, as are who reviews it and
its labels (REVIEW-2). A click on a heading but the timeline's folds the section to that line,
in every pull request and after a restart (`layout::toggle_fold`). The comments and reviews of the
timeline, and an issue's comments, are laid out and drawn only while in view once their height is
known, so a long conversation takes no longer to draw than a short one (`in_view::in_view`). Checks are
listed failed first, then those cancelled or unfinished, then the rest, and lead with an icon for their
state. Those skipped are last. More than 2 that were skipped, and more than 8 that passed, are left out
until Show 57 passed, 3 skipped is clicked, and the heading counts them all by state, folded too. The
checks are cancelled where GitHub counts them as failed though none did. States and thread states are
chips; reviewers, thread authors, comments, and reviews
lead with the author's avatar, and other timeline events with an icon for their kind, and when
it was on the right. Labels one account added or removed one after the other are in one row, in
their colors, and so are the reviews it requested, the people it assigned, its reviews that say
nothing as a whole, and its force-pushes, which open as one range (`github::rows`). A
click on a mention opens the issue or pull request here (`links::FollowLink`). When is written `3d ago` within a month, else its day, with the minute in the tooltip
(`chrome::ago`, as on comments, issues, runs, and the commit graph). A user shows as `login (Display
Name)` where GitHub gives a name different from the login (`timeline::handle`), but by the login alone
beside what happened in a timeline. The header's
Threads button (`DiffView::show_threads`) opens a panel of only the threads, grouped by file under
its path, then by line, outdated ones last (`DiffView::threads_order`), with the same rows
and filter, in the conversation's place; the two take turns
(`crates/detente-gui/tests/pulls.rs`). Either shows at the top of the workspace's side panel
(WORKSP-8) while its pull request is the active view, above the pull request list and the
activity, and keeps the side panel shown until it is closed, so the diff keeps the window's
width (`crates/detente-gui/tests/pulls.rs`). Clicking one opens it in the list,
with its comments as Markdown, Go to code, Reply, and Resolve (or Unresolve), without moving
the diff; the reply box opens in the list, with REVIEW-4's Reply now and Add to review, and
closes when the thread is closed. Go to code shows its file at its first line, expanding the
thread and the file when collapsed, and gives the diff the focus
(`crates/detente-gui/tests/pulls.rs`). NextComment and PreviousComment (f6, shift-f6, or the
arrows by the header's Threads button) go to the unresolved threads in the panel's order, across
files and around its ends, from the one last gone to or from the cursor once it moved, and only to
those that wait for the user while only they are listed and there is one (`DiffView::step_comment`). The timeline is REVIEW-2's. ReplyToThread (`r`) and ResolveThread
(`shift-r`, which unresolves a resolved one) act on the thread at the cursor: the one last gone to or
clicked while the cursor is where that left it, else the first unresolved of those on its line, or the
first (`DiffView::thread_at_cursor`). Going to one without a line puts the cursor at the end of the file it shows at. Their keys apply in
the diff only while no box in it has the focus (`DIFF_ROWS_CONTEXT`). ResolveOutdatedThreads, or
Resolve outdated over the panel's list, resolves every unresolved outdated thread as REVIEW-3's
marks are made (`DiffView::resolve_outdated`). ShowConversation and
ShowThreads open the two panels, and CheckOutPull and MergePull do what Actions offers; MergePull
only opens it (`threads_are_replied_to_and_resolved_by_key`).

## REVIEW-6 Pending review

New comments go into a pending review until submitted as Comment, Approve, or Request changes
with a summary. Single comments can also be posted immediately.

Built: the viewer's pending review is read with the pull request
(`PullRequest::pending_review`, and `ReviewComment::pending` on its comments). Rows are selected
with shift-up/down, shift-click, or a click or drag on the line numbers, which are filled on every
row a selection touches. alt-c, the status bar's Comment, or the `+` beside the numbers opens a
box under them for a new comment, on the new side unless the last selected row was removed; a
selection that starts on a removed row and ends on a new line is sent with `startSide` LEFT
(`NewThread::start_side`), and without its removed rows when the text has a suggestion. The
`+` shows on the row under the mouse and on a selection's last row, and comments on the selection
when its row is in it, else on its row (`DiffView::comment_on`,
`crates/detente-gui/tests/diff.rs`). The box closes when another file shows, keeping its text, and is open
again when the lines it was begun on show and say what they did, also after a crash
(`DiffView::open_draft_again`, `crates/detente-gui/tests/unsent.rs`). Opened on other lines meanwhile it has
the text too, and says where that was begun. With no review
pending, Comment now posts it at once (`Client::comment`: a review of just it, submitted as
Comment) and Start a review starts one; with one pending (GitHub keeps one per reviewer), Add
to review adds it. Both are of the head that was read (`commitOID`), not of what was pushed since. When
GitHub refuses to start one as the viewer has started one elsewhere, that is looked up
(`review::elsewhere`): a comment for the review joins it, one to post at once offers that, and a review
is not submitted until the pull request is read again with the comments it has.
The comment shows as a new thread once GitHub has it. Pending comments are
marked `pending`. The header's Review (with the count pending) opens a summary box with
Comment, Approve, Request changes, and Discard (with a review pending): submitting starts a
review when there is none, then clears the pending marks; discarding deletes the review and
drops its comments, and threads left empty. `secondary-shift-enter` (FinishReview) opens the box,
and SuggestChange adds a suggestion to the open new comment box. `secondary-enter` in the summary
submits it as the button that leads: Comment, or Approve when ApprovePull (`a`) opened the box
(`PullViewState::finish`). Approve and merge N commits (ApproveAndMerge; for an open pull request that is
no draft, the viewer's own, or in conflict, for those who may merge it) turns the box's buttons into one that confirms it,
naming the way to merge: the first the repository allows, or its base's merge queue, with those below it in
its stack that merge with it. It submits the approval, then asks
GitHub how the pull request stands (`Client::pull_status`), every 2 s and up to 6 times while
the approval is not counted. A clean one is merged at the head that was approved, or added to the queue; one that waits
for a requirement gets auto-merge, where the viewer can turn it on; anything else, or commits
pushed since, leaves it approved and says why (`DiffView::merge_approved`,
`crates/detente-gui/tests/review_flow.rs`). This and the other changes go on when the tab is closed: the
window's notice then says what came of it, with the pull request's number (`diff::ChangeSaid`). Quitting, or
closing the last window, while a change of several requests or with text of the user's is sent asks first
(`busy::change`), as while changes are stashed (GITOPS-5): Quit When Done waits for it, and does not quit when it failed. While a change to the pull request is under way (a
merge, with the wait before it, a close, a checkout), the header says which with a spinner in place of the
Actions panel and the review's box, whose buttons wait (`PullViewState::acting`), and its state changes as
soon as GitHub has it, before it is read again. What GitHub refuses is not offered, and is refused without being sent, to
`submit_review` too: Comment with no summary and no pending comments, and Approve or Request
changes on the viewer's own pull request (`PullRequest::viewer_is_author`; test:
`a_review_github_would_refuse_is_not_sent_and_secondary_enter_comments` in
`crates/detente-gui/tests/pulls.rs`). Discard, the actions' Close, and Close with comment ask to confirm first. Once a
comment, reply, or review is sent, its box closes and the diff has the focus again, unless the user went on
to type elsewhere; what was typed after it meanwhile stays, without what was sent (`comments::take_sent`), and after a review the pull request is read again.

Text not sent is kept: the summary while its box is closed, and each thread's reply while
another thread is replied to or its thread is collapsed; Cancel in a reply box drops that
reply. All of it counts as unsent when the tab or window closes
(`crates/detente-gui/tests/pulls.rs`).

## REVIEW-7 Incremental review

Diffs can be limited to one commit, a commit range, or the changes since my last review
(across force-pushes, by comparing the reviewed head to the current head), without what only the
base branch changed.

Built: the commit the viewer's latest submitted review was on is read with the pull request
(`PullRequest::reviewed_oid`). The header says how many commits it has (`PullRequest::commits`),
with an icon where the word has no room (`DiffView::pull_summary`), and a click there, or
PullCommits, lists them, newest last, with All changes first and the one shown marked, to limit the
diff to the one chosen (`Workspace::list_pull_commits`). Clicking a commit in the conversation's
timeline does the same, and shift-clicking another extends that to the commits between. While one
commit is shown its whole message is over the diff, until a click on the revisions hides it. The
header's Since my review (when the reviewed commit is not the head) limits it to the reviewed commit
through the head, and says how many files that is (`PullViewState::since_review`), or that there
are none. A merge of the base branch or a rebase onto it brings changes that were not made in the
pull request: they are left out, as the head is compared with what the reviewed commit makes merged
with the commit the branch left its base at now (`Repo::since`, a commit of detente's own that no
branch leads to, made without touching a file). A file that conflicts in that merge is compared
with the reviewed commit's, so the base's changes to it show too. The header says how many files
are left out and how many of those there are ("since your review: 1234567..89abcde, without 12
files only main changed"). Before git 2.38 everything that differs shows. A click on a force-push in
the timeline shows what it changed the same way. Where the user was, the file, the cursor's line, and the head, is kept as a pull
request's tab closes or the app quits (`detente_core::saved::Left`, `pulls/OWNER/NAME/N.at` beside
its copy): opened again, also by a command, it shows that file at that line, or its first file when
that one is no longer changed (`DiffView::note_left`). When its head is another by then, "N files
changed since you were here" limits the diff to the changes between the two heads, as Since my
review does; when the one left was the reviewed one, only that shows (`PullViewState::since_left`).
NextCommit and PreviousCommit (f4, shift-f4, arrows beside what is shown, or a click on the
revisions over the diff) limit it to one commit after the other (`DiffView::step_commit`), pressed
again before one shows on from that one. The changes are read off the UI thread, what is shown
staying until they are (`DiffView::limit_then`); a commit that changed nothing shows as that, and a
comment being written is kept as its draft. While limited, the header shows which commits it is
limited to (`DiffView::limited_to`) with All changes, the commits shown are marked in the timeline.
A range that ends at the head (since my review, since you were here, the newest commit) shows the
review threads on the file and on its new lines, whose numbers are the head's, and takes comments
there (`DiffView::takes_thread`). Old lines are those of another commit than the base, so theirs are
left out and a comment on one is refused, as is one on a file that is not among the pull request's
changes (a merge of the base brought it). Any other range shows no threads and takes no comments.
Going to a thread that is not in the range shows all the changes again
(`crates/detente-gui/tests/pulls.rs`). The reviewed commit and the commits before and after each
force-push are fetched when missing, since a force-push drops them from the branch: after the diff
shows, off the UI thread, once for each head commit (`Repo::fetch_earlier`; a command fetches them
before it opens the pull request). They are asked for together; when one of them is no longer
served, the reviewed commit is asked for alone and the rest by halves, in 8 connections at most.
Meanwhile Since my review is disabled and a force-push's range says "fetching earlier commits...";
one whose commit could not be fetched says "that commit is no longer on GitHub" (`Earlier`).

## REVIEW-8 Code navigation

Diffs support NAVIGA-1 to NAVIGA-7 within the PR's head and base revisions (NAVIGA-8), without
checking the branch out. A Checkout action checks out the PR branch (GITOPS-4) for running it.

Built: secondary-clicking an identifier in a diff view's row (a pull request's or any other)
searches for its definitions (NAVIGA-1) off the UI thread in the revision the row is from:
`base` for a removed row, else the diff's `rev` (the work tree when `None`). They show in a code
view tab of the focused pane, the shown file's first, with the picker when there are several,
and the diff's status bar says `searching for NAME...` while it looks, then what was found
(`crates/detente-gui/tests/diff.rs`). F12
(`OpenInCode`) shows the cursor's line in a code view at the row's revision (the old path of a
renamed file for a removed row), where definitions and references are a key away. A click on
a row's text places a caret there, drawn under its character, and left and right move it in the
cursor's line; escape removes it. With the caret on an identifier, F12 searches for its
definitions instead, and shift-F12 (`FindReferences`) for its references (NAVIGA-2), in the
row's revision, listed in a code view's picker. Alt-F12 peeks at the definition by the row
(NAVIGA-4), and a rest of the mouse on an identifier shows what its language server says of it
(NAVIGA-7). A right-click places the cursor and the caret
(keeping the selection when the row is in it) and offers Comment, Copy, Go to Definition, Peek Definition, and
Find References when the caret is on an identifier, Open in Code View (`OpenLineInCode`), and
Open in GitHub (`DiffView::menu_items`). In a diff of the work tree, an identifier in a row of the work
tree's file asks its language server first (NAVIGA-8), at its place in the file on disk, and
showing such a file starts the server (`crates/detente-gui/tests/lsp.rs`). Actions > Start language
server has one on the pull request's head (NAVIGA-8). Actions > Check out
(REVIEW-1) switches the work tree to the pull request's head branch, named after the fork's
owner when it is from a fork (`checkout_branch`, `Repo::check_out_pull`): it makes the branch at the
head when there is none, and moves one that is behind the head forward to it, saying the commit it was
at, also the one checked out (a fast-forward merge). One with commits over the head is switched to as it
is. One that has commits of its own and lacks some of the head's is left alone and refused, saying how
many of each. Changes in the work tree carry over. When that would lose some, it offers to stash them
first, as SwitchBranch does (GITOPS-4), and moves nothing until then.

The branch follows the one it is from, as `gh pr checkout` sets it (`branch.NAME.remote`, `pushRemote`,
and `merge`, unless it follows something already): that of the remote here that names its repository, else
of the repository's URL, reached as the other remotes are (ssh or https). A fork the viewer may not push to
(`PullRequest::can_push`) is followed as `refs/pull/N/head` of the base repository, which can be pulled
from and not pushed to. For what git keeps no tracking branch of, detente has the commit it was last seen
at in `refs/detente/upstream/BRANCH` (`crates/detente-core/src/github/upstream.rs`), set when it is
checked out, fetched, pulled, and pushed, and renamed and deleted with the branch. GITOPS-3 has how it is
pushed.

In a new folder, beside it (`CheckOutPullBeside`), leaves the work tree alone: the branch is checked out
in a work tree of its own (`Repo::check_out_pull_beside`, `git worktree add`), `NAME-BRANCH` beside the
repository's first one, or `BRANCH` beside the shown one when the repository is bare. That opens in a
window (`start::show_folder`), or in the one that shows it already, as it does when the branch has a
folder, where it is moved forward as above. GITOPS-4 has how it goes away again.

## REVIEW-9 Opening a new pull request

From the branch checked out, with a title and description, after pushing it.

Built: the plus in the list panel's header, or Review > New Pull Request... (`NewPull`), shows a
form in place of the lists (`crates/detente-gui/src/new_pull.rs`) for the work tree the panel
lists. It has the branch (`owner:branch` from a fork), a button choosing the branch it is opened
into from those fetched (the repository's default until one is chosen), and the commits
the base does not have, the first 8 until the rest are asked for, as last fetched (`Repo::head_branch`, `Repo::commits_over`,
`Client::pull_target`, read off the UI thread). The title and description start as a single
commit's message, else the first commit's subject and a list of them; the repository's
`pull_request_template.md` takes the description's place (`github::suggest`). When it has templates,
that one or a folder of others, a button for each and one for the commits choose what the
description starts from (`Workspace::use_pull_template`), asking first when that would replace what
is written. Reading the branch again, or choosing another base, replaces the title and description
only while nothing else is typed. It says when changes are
not committed, with a button showing them, when the branch has nothing the base lacks or is the
base, and when a pull request is open from the branch, with a button showing that one.

Over the commits it says how many there are, the files they change and the lines added and deleted
since the branch left the base (`Repo::brings`), and Changes shows that diff in a tab, as a click on
a commit shows the commit's (`Workspace::show_new_pull_changes`). It names the files that conflict
with the base (`Repo::conflicting`, `git merge-tree`, git 2.38 or later). The branch is read again
when another is checked out, it moves, or its changes are committed (`Workspace::follow_new_pull`).
Once GitHub has the branch, a button opens GitHub's page comparing the two
(`HeadBranch::compare_url`).

When the branch is on top of another open pull request's, as last fetched, a button opens it into
that one's (`Repo::pull_under`, the nearest). Opened into one's branch, the form names that one, and
Stack it on #N links the two on GitHub once it is opened, or adds it to the stack of that one
(`Client::stack_opened`). It is checked at first when that one is in a stack, and left out where
GitHub cannot link them: from a fork, below others of a stack, or on a server without stacks.

The form also lists reviewers, assignees, and labels, each with a button that lists what to add
(`Workspace::pick_for_new_pull`), the author not offered as a reviewer, a team by typing it as
`org/team`, and the bots suggested for the repository's last pull requests first;
Assign yourself assigns the author. Those without triage access to the repository are not shown them
(`PullTarget::may_triage`). They are added once the pull request is opened (`picker::Chosen`); one
that cannot be added is reported, and the pull request stands.

Open, Push and open when the remote does not have the branch at its commit, or secondary-enter
in either box, pushes the branch under its own name (`Repo::push_head`, never forced; to the
remote `git push` would pick, `origin` when it tracks none) and opens the pull request
(`Client::create_pull`), a draft when Draft is checked, then shows it in a tab. It is refused
when the branch has moved since it was read, and a failure shows in the form, which keeps its
text. When GitHub's answer to the opening is lost, `create_pull` looks for the open pull request of
the same head and base that the viewer opened since the send (a minute of leeway for the clocks; one
from before is not taken) and goes on with it, adding the chosen people; else the form says that it
may have been opened, to look before trying again (`NewPullForm::failed`, kept through a read of the
branch, which shows a pull request GitHub has for it) (`crates/detente-gui/tests/new_pull.rs`). Pull requests (a back arrow) and escape go back to the lists; what is written is kept per
work tree while the window is open (`Workspace::new_pulls`), and the window asks before closing
or quitting with it (`crates/detente-gui/tests/new_pull.rs`). An agent can fill the form and
leave opening it to the user (AGENT-8).

## REVIEW-10 Resolving a pull request's conflicts

Merge its base into its branch in the work tree, settle the conflicts (CONFLI-1), and push it.

Built: when the pull request conflicts with its base, the header's Actions (REVIEW-1) has Resolve
conflicts. Off the UI thread it fetches the base branch, checks the pull request's branch out as
Check out does (REVIEW-8), and merges the base
into it (`Repo::merge_pull_base`, `crates/detente-core/src/github/resolve.rs`). The conflicts show
in a tab, where Continue commits the merge (GITOPS-6). It is refused with changes not committed
to tracked files, which Abort could lose, and during another operation; a merge stopped on the
branch already is shown again. A merge that has no conflicts is committed, and the notice says
so. Nothing is pushed until asked: Actions has Push N commits while the branch here has commits
over the pull request's head (`Repo::unpushed`, read when the panel opens), which pushes it to
the branch the pull request is from, in the fork when it is from one, never forced
(`Repo::push_pull`), then reads the pull request again (`crates/detente-gui/tests/pulls.rs`).

## REVIEW-11 Cloning

Get a repository that is not on disk, to review its pull requests.

Built: `detente_core::clones` clones `OWNER/NAME` to that path under `[clone] dir` (`~/src`), with
the host before it for an Enterprise one, by https and then ssh (`[clone] ssh = true`: the other
way around), with git's own credentials. It is a blobless partial clone: every commit and tree,
and a file's contents when first read, which a diff gets all at once. It is made in a folder beside
and moved into place whole, so a failed or cancelled one leaves nothing. A folder already there is
used when a remote of it is the repository, and otherwise left alone. The For You tab's Clone
(`Workspace::clone_unfound`, cancelled from the activity indicator) and `detente clone` (CLI-14) use
it, and the clone is then among the folders opened lately, where pull requests are looked for.
Asking whether a commit is here never fetches it (`GIT_NO_LAZY_FETCH`).

## REVIEW-12 Running the tests

Run the tests of a pull request's code, or of the work tree, and go from a failure to its line.

Built: `RunTests` (Actions > Run tests, Review > Run Tests) opens a tab
(`crates/detente-gui/src/test_run.rs`), one for each work tree and pull request in a window. For the
pull request in front it runs in a hidden work tree at its head (NAVIGA-8), shared with the language
server on it, and held until the tab closes, so what was built is used again; else in the shown
repository's work tree, once its files with unsaved edits, in any window, are saved
(`code::save_work_tree`). With one changed on disk since, nothing runs and the tab says so. Another run
asked for while one is going is not started, and the notice bar says which is. Code that is not the
viewer's is asked about first, unless a language server
was allowed on it. The command is the one in the tab's box, else the last typed for the repository
in this run of the app, else the `[tests]` settings' for it, else theirs for any, else the usual one
for the files at the root (`detente_core::runs::command`); with none it asks for one. It is run by
the user's login shell, in a process group of its own, which Stop asks to end, and makes end when
pressed again (`runs::Run`); quitting the app stops it. It ends with the command, not with what that leaves
running in the background. `CI` is set for one that runs `react-scripts test`, which waits for keys
otherwise. Output is read
every 100 ms with colors left out, the last 100,000 lines of it, and the end stays in view while it
is. The places it names in the repository's files are links: a path from the root, a full one, or
the end of only one file's, with a line (`runs::Files::places`). When the run fails, the first of
them about a failure is selected (`runs::first_failure`), unless the user went to a line of the output
meanwhile. They open in a code view at the revision tested
(`crates/detente-gui/tests/test_run.rs`). When the pull request has another head since, where it
is open, the tab says which and Run tests that one (`Workspace::run_newest`). The tab is not shown again
after a restart.

The output is read for how many tests passed, failed, and were skipped, and which failed
(`detente_core::results::Results`): as they are named one by one, then as each run's summary counts
them. It knows cargo's, nextest's, Go's, pytest's, Jest's, Vitest's, Mocha's, Node's, Elixir's, and
RSpec's; of others the exit status is said. The status line says the counts, the failed tests are
listed under it, and a click on one goes to the first place its failure names, else to where it is
said to have failed. One that ends well without a test having run says so (`Results::none_ran`). Lines are colored by what they say (`results::tone`), those of tests that
passed muted. Once a run ended with failures, Run failed (`RunFailedTests`, Review > Run Failed Tests
Again) runs only those, where the command is one that can be asked to (`Results::again`); the box
keeps its command. The tab's icon has the color of the result, and an inactive window sends a
notification (`notify.checks`, WORKSP-7).

## REVIEW-13 Writing without a connection

Comments, replies, and viewed marks made while GitHub cannot be reached are kept, shown as not sent
yet, and sent once it can be. With the copies kept of pull requests (ARCH-5), one read before can
be reviewed on a flight.

Built: a new thread, a reply, a comment on the pull request, or a viewed mark whose request was not
sent for want of a connection (`github::unreached`: no address, no route, refused, not connected
within 15 s, or answered by another server, whose certificate is not GitHub's) goes to the outbox
(`detente_core::outbox`, `crates/detente-gui/src/outbox.rs`): one list for the app, in `outbox.json`
beside `recent.json`, readable by the user only. One whose answer was lost after the request went out
may be on GitHub, and does not wait, but for a viewed mark, which can be made twice. A comment is looked
for there at once, among the user's of the last minutes (`outbox::Sending`), as one on an issue is, and a
new issue (`Client::create_issue`). Found, it counts as sent. Else the box keeps its text, the error says
that it may have been posted, and the pull request or issue, or the lists for a new one, is read again,
also while the box is open (`PullViewState::lost`). A review whose submitting got no answer is said and
read again the same way; kept as sent (`SentReview`: state, text, head, time), it is looked for in each
read, among the viewer's reviews of that state and text since ten minutes before it was sent. Found,
the summary box is emptied, the warning goes, and a merge asked for with it goes on at the head sent, when it was
asked for less than two minutes ago (`review::MERGE_WITHIN`). Later it is not merged, which is said. Other changes say
that they may have been made (`outbox::lost`): titles, descriptions, bases, dismissals, stacks, committed
suggestions, and what is changed of an issue.
The error of a lost connection and that of an answer that is no JSON are said in words (`github::plainly`,
`github::json_of`), never as the library's text or a link to its docs. A thread whose reply waits has
the `not sent yet` mark in the Threads list (`crates/detente-gui/tests/pulls.rs`). Each write that waits keeps the head commit that was read: a comment is sent
as of it, and a file that is another one in the head by then (`Client::changed_since`) is not marked
viewed. The pull request shows what waits (`outbox::show`): comments with a `not sent yet` mark and
ids starting with `not-sent-`, which can be edited and deleted but not replied to, resolved, or
reacted to, and files as marked. A reply whose thread is gone is shown as a comment on the pull
request, with a Post as a comment button (`Outbox::post_as_comment`, `Write::as_comment`) that has
it sent as one. The header counts them, with Send now. They are sent in order, those whose answer
was lost or a server error after the others, as GitHub may fail at one each time, tried again every
15 s and at the next start, whether the pull request is open or not; a comment for the review goes
into the pending one, or starts one, and one being edited waits for that. Only what GitHub refuses
(`github::Failure`) is not tried again by itself: a comment is marked `refused`, with the reason,
until it is edited, deleted, or sent with Send now, which is for the shown pull request, and a
viewed mark goes back. A rate limit, a token that is missing, expired, or not known, and an answer that is
lost keep them waiting, and the header says why. Each keeps the login of who wrote it
(`Waiting::by`), and is not sent while someone else is signed in (`Client::viewer`, asked once a round):
the header says whose it is, and it is looked at again every 5 minutes, or with Send now. A comment whose answer was lost is marked `maybe
sent`, and looked for among the user's on GitHub before it is sent again. Discarding the review
drops its comments that wait. A window that does not show the pull request says it in its notice. A
review with comments that wait is not submitted (`crates/detente-gui/tests/unsent.rs`). Other
changes (submitting, resolving, reactions, edits of comments on GitHub) need a connection.

## REVIEW-14 GitHub Actions runs

A run is read, approved, stopped, and started again without going to GitHub.

Built: a tab of a run (`crates/detente-gui/src/run_page.rs`, read by `Client::action_run` in
`crates/detente-core/src/github/actions.rs`): how it stands, links to its workflow file, pull
requests, and commit, how long it ran, how many of its jobs passed and failed, its jobs, those that
failed first and those skipped last, with their steps and logs, its artifacts (which open
in the browser: GitHub serves them to those signed in), and each environment it waits to deploy to,
with who can approve it. In a job that failed, was cancelled, or goes on, more than two steps in a row
that passed or were skipped are a line with their count (`run_page::listed`) until it is clicked. A
step opens the job's log at the line where it began
(`Client::check_log_since`, by the times of the log's lines), one that failed at its first error
(`JobLog::error_from`), and Show Log at that of the first step that failed. Buttons approve or reject a
deployment with a comment, let a run of a contributor new to the repository start, cancel the run,
and start all of it, its failed jobs, or one job again. Those that start or stop a run are left out
for a user without write access (`Client::can_write`), and shown when that could not be read. Rejecting, approving a deployment, and
cancelling ask first. While the run goes on or waits, or could not be read yet, the shown tab of the
focused app reads it again every 12 s, and sooner after it was acted on. What was done to it last is said
over its jobs until it has ended since. A log read once the user went
to another tab opens behind it.

ListRuns lists the repository's latest runs in the pull request list's place: all, those that wait
for an approval, those that go on, and those that failed (also to start, or by running out of time), and of these only one workflow's or the
checked out branch's, each with how long it ran (`crates/detente-gui/src/pulls/runs.rs`). It lists 50
(`github::RUNS_LISTED`), and says so when there are as many, with a link to GitHub's page. A pull
request's Checks list the runs of its head that wait for an approval, with Review, and a check of
GitHub Actions opens its run (`crates/detente-gui/src/diff/waiting_runs.rs`). A link to a run opens it (WORKSP-17), and an agent
can show one (AGENT-12) but has no tool that approves. A tab of a run shows again after a restart.
Approving a deployment needs the token's Deployments permission and the rest that of Actions; a
refusal names it. Not verified against GitHub: approving or rejecting a deployment
(`crates/detente-gui/tests/action_runs.rs` answers in its place).

Run over the list shows a form that starts a workflow by hand (`crates/detente-gui/src/start_run.rs`):
the workflow (first the one whose runs are listed), the branch or tag (first the default one), and the
workflow's inputs as its file at that branch says (`crates/detente-core/src/github/start.rs`): text,
a number, a check box, one of its options, or one of the repository's environments. Another branch
written is read before anything is started from it, and none written is the default one. A required
input left empty is named, and nothing sent. What is filled in stays for the input of that name of
another workflow; a box left as it was takes that one's default. The run it became opens, or when the
form was closed meanwhile, what came of it is told at the foot of the window; a GitHub Enterprise
Server does not say which it is, so there the list
is read again. A user without write access is told so. A workflow that cannot be read is left out.

Once a run is over, the first 5 of its jobs that failed or were cancelled, those that never started
first, show the annotations GitHub has on the job itself (`Job::notes`), but for the exit code. One
that never started says so, and has no Show Log. Not verified against GitHub: starting a workflow.

| Action | Keys |
|--------|------|
| ListRuns | ctrl-alt-u (cmd-alt-u on macOS) |

## REVIEW-15 What GitHub's page has besides

What is done from the sidebar and the menus of a pull request's or an issue's page on GitHub is
done here.

Built: a Details card in the conversation of a pull request and on an issue
(`crates/detente-gui/src/about_card.rs`), read after the rest shows (`Client::about` in
`crates/detente-core/src/github/about.rs`), so that a token which cannot read it loses only the
card, which says why and has Try Again. It has the issues a pull request closes or the pull requests
that close an issue, an issue's parent and sub-issues, the issue it is a duplicate of, those it is
blocked by and those it blocks (each opens here, WORKSP-17), its type, the latest deployment of a
pull request's last commit to each environment (`Deployment`), which opens in the browser when it
succeeded and has an `http` or `https` address, the milestone,
what the viewer is notified of, and whether only collaborators can comment. An issue lists the
branches made for it on GitHub: Check Out fetches one and switches to it as Git > Switch Branch... does
(`Repo::branch_on`), and those who can write make one with New branch, at the last commit of the
default branch, whose name is offered as GitHub does (`github::branch_for_issue`). Those who can triage
change the milestone and those who can write lock it, which asks first. It folds as the other
sections do (REVIEW-5).

Actions (REVIEW-1) offers what the card read: Revert for a merged pull request, which asks first and
opens the pull request GitHub makes, Restore branch for a deleted head branch of the repository's
own, Delete branch beside Revert for a merged one whose head branch is still there in the repository
and the viewer may delete (asked first, not while others are opened into it), and where the base has
a merge queue, Add to merge queue before the ways to merge, or its place
in the queue with Take out of the queue. A comment the viewer may hide has Hide, which asks for one
of GitHub's reasons, and Unhide. A hidden one, here or on GitHub, shows its reason in place of its
text until Show is pressed.

Not here: pinning and transferring an issue, and projects. Not verified against GitHub: what
changes something (`crates/detente-gui/tests/about.rs` answers in its place).

## REVIEW-16 Running one test

Run the test being read, without typing its name.

Built: `RunTestHere` (`secondary-shift-r`, Review > Run Test Here, and the menu of a file and of a
diff) runs the test at the cursor in the tab of REVIEW-12: of the work tree for a work tree file,
whose unsaved edits are saved first, and for the work tree's changes; of the pull request for its
diff and for a file at its head, asked about first as there. Outside of a test it is the module,
class, or group the cursor is in, else the file. In a work tree file each line that names a test has
a mark in the gutter that runs it (`CodeView::paint_tests`). In the tab the box keeps the command
that runs all, the status line names the test, Run again and the same key run it again, and Run all
runs all.

`detente_core::test_here::Test` tells the test from the file's text (its declarations and what is
said right above them; the titles and the indentation of Jest's and Vitest's) and makes the command
from the usual one: what chooses packages, targets, and tests in it is replaced, the rest is kept.
One that is not of the file's language, or is several, gives way to the language's own. For Rust it
names the package's manifest, the target the file is part of, and the test's whole name with
`--exact`, but for tests that run as several and files that are parts of others, which go by the end
or the start of their name; one that is `#[ignore]`d is run too. Of Go it takes what `go test -run`
finds: no methods, so none of a testify suite's, nor `TestMain`, nor examples without an output.
Elixir's and RSpec's go by their line. Tests of Node, Mocha, Java, and others cannot be run by
themselves here.

The mark of a test that passed when it was last run in the work tree is a tick, and of one that failed a
cross, until the mouse is on it (`detente_core::test_here::outcomes`, `CodeView::test_passed`). They are
told by where the output says a test failed, inside the test, by the names that cargo and nextest give those
that ran (`Results::named`), and by what was run: one by itself; a group or
file none of whose tests was skipped; those that failed before, run again. A test that goes unnamed in a run
that passed has no other mark than before: a cross stays, as it may not have been run (cargo stops at the
first crate with a failure, and tests only the package it is in). Of a runner that names none, the usual command
makes the crosses ticks when it passed with nothing skipped, and takes them back otherwise; one typed in the box
leaves them. When a failure cannot be placed in a test, the marks it could be
of are taken back. They go by the test's name and line's text, so they stay with it as the file is edited,
and are forgotten when detente quits.

## REVIEW-17 Tickets of other trackers

A team that keeps its tickets elsewhere (Jira, Linear) names them in titles, branches, and commits.

Built: the setting `[tickets]` has the page of each kind by what it starts with, `<num>` in place of
the number, as GitHub's autolinks have. GitHub gives a repository's own only to who administers it.
A ticket is that start with digits, not in the middle of a word (`detente_core::tickets::Tickets`).
It is a link in what is written on GitHub (`github::link_references`), in a commit's message
(`github::plain_links`), and in files, job logs, and diffs (NAVIGA-1). The card of a pull request
lists those its title and branch name, and that of an issue those of its title, in a Tickets row
(`links::tickets_row`). A page opens in the browser, or here when it is one of GitHub's that the app
shows (WORKSP-17). The settings tab adds, changes, and removes them.

## REVIEW-18 Comments on a commit

GitHub takes comments on a commit itself, apart from any pull request.

Built: a button in the bar over a commit's diff (NAVIGA-12) shows them over its files
(`crates/detente-gui/src/diff/commit_talk.rs`), read then and not before
(`Client::commit_comments`, the last 100), with how many came before, and again each time they are
shown. One on a line leads to it: GitHub
says how far below the first header of the file's patch it is, which is looked for in the patch git
makes (`Repo::line_of_comment`); of one on a removed line the line after it is gone to. One hidden on
GitHub shows why in place of its text. A box posts a comment on the whole commit
(`Client::comment_on_commit`); refused, it stays in the box, and the comments are read again, as the
answer may have been lost. What is being written stays with its commit while others are stepped to,
and closing asks about it (`crates/detente-gui/tests/about.rs`). Not here: writing one on a line, and
editing, deleting, and reacting to them, which the button on each opens GitHub for.
