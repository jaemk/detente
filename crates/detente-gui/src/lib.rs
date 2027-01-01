#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![doc = include_str!("../README.md")]

pub mod about_card;
pub mod account;
pub mod activity;
pub mod appearance;
pub mod assets;
pub mod avatars;
pub mod bookmarks;
pub mod branches;
pub mod busy;
pub mod chrome;
pub mod code;
mod comments;
mod complete;
pub mod conflicts;
pub mod diff;
mod edits;
mod excerpt;
pub mod files;
pub mod find_bar;
pub mod findings;
pub mod first_run;
pub mod follow;
pub mod graph;
pub mod guard;
mod happened;
pub mod hidden;
pub mod highlights;
mod ids;
mod in_view;
pub mod instance;
pub mod issue;
pub mod keys;
pub mod layout;
pub mod links;
mod logger;
pub mod looks;
pub mod lsp;
pub mod markdown;
pub mod menu_bar;
pub mod messages;
pub mod new_issue;
pub mod new_pull;
pub mod news;
mod notify;
pub mod outbox;
pub mod palette;
pub mod panes;
pub mod peek;
pub mod picker;
pub mod picture;
pub mod prompts;
pub mod proposals;
pub mod pulls;
pub mod questions;
pub mod remotes;
pub mod reopen;
mod replies;
pub mod requests;
pub mod restore;
pub mod run_page;
pub mod settings;
pub mod settings_view;
pub mod sign_in;
pub mod start;
pub mod start_agent;
pub mod start_run;
pub mod tab_stops;
mod templates;
pub mod test_run;
pub mod tours;
pub mod tree;
pub mod unsent;
pub mod update;
pub mod used;
pub mod vim;
pub mod web_pictures;
mod welcome;
pub mod workspace;
pub mod your_editor;

use gpui::component::input::{GoToDefinition, ShowHover};

use std::path::Path;

use detente_core::git::Repo;
pub use detente_core::language::language_for;
use detente_core::resolution::Session;
use gpui::{
    AnyWindowHandle, App, Context, Entity, KeyBinding, Menu, MenuItem, QuitMode, SharedString,
    Task, TitlebarOptions, Window, WindowOptions, actions, prelude::*, px, size,
};

/// How long a notice of something done stays, or of why an action did nothing.
pub(crate) const NOTICE_LASTS: std::time::Duration = std::time::Duration::from_secs(12);

actions!(
    detente,
    [
        /// Quit the application.
        Quit,
        /// List the actions the focused view can take, with their keys, to run one by typing
        /// its name (WORKSP-12).
        CommandPalette,
        /// Open an empty workspace window (WORKSP-1).
        NewWindow,
        /// Make the text larger in every window, until the app quits.
        ZoomIn,
        /// Make the text smaller in every window, until the app quits.
        ZoomOut,
        /// Show the text at the sizes the settings give.
        ResetZoom,
        /// Settle every conflict that merges cleanly word by word (CONFLI-3).
        MagicWand,
        /// Go to the next open conflict, across files.
        NextConflict,
        /// Go to the next conflict, settled ones too.
        NextAnyConflict,
        /// Go to the previous conflict, settled ones too.
        PreviousAnyConflict,
        /// Undo the last choice made in the conflict view.
        UndoChoice,
        /// Go to the previous open conflict, across files.
        PreviousConflict,
        /// Resolve the current conflict with our side.
        AcceptOurs,
        /// Resolve the current conflict with their side.
        AcceptTheirs,
        /// Resolve the current conflict with our side, then theirs.
        AcceptOursThenTheirs,
        /// Resolve the current conflict with their side, then ours.
        AcceptTheirsThenOurs,
        /// Resolve the current conflict with the merge base.
        AcceptBase,
        /// Show or hide the merge base as a column of the conflict view.
        ToggleBase,
        /// Reopen the current conflict.
        Reopen,
        /// Show the conflicts of the repository shown (CONFLI-7).
        ShowConflicts,
        /// Write and stage the shown file when it has no open conflicts.
        MarkResolved,
        /// Edit the current conflict's result.
        EditResult,
        /// Edit the shown file's whole result, open conflicts with their markers.
        EditWholeResult,
        /// Resolve the current conflict with the edited result.
        ApplyEdit,
        /// Close the result editor without changing the conflict; asks first when it was edited.
        CancelEdit,
        /// Close the result editor and drop its edits.
        DiscardEdit,
        /// Stage every resolved file and continue the operation in progress (GITOPS-6).
        ContinueOperation,
        /// Skip the commit the operation in progress stopped on.
        SkipOperation,
        /// Abort the operation in progress; the first press asks.
        AbortOperation,
        /// Take the stash whose changes conflict out of the files again; the first press asks.
        TakeStashOut,
        /// Go back to the previous location (NAVIGA-3).
        GoBack,
        /// Go forward to the location gone back from (NAVIGA-3).
        GoForward,
        /// List the references to the identifier at the cursor (NAVIGA-2).
        FindReferences,
        /// List where the identifier at the cursor is implemented (NAVIGA-2).
        GoToImplementation,
        /// List where the type of the identifier at the cursor is defined (NAVIGA-2).
        GoToTypeDefinition,
        /// List the callers of the function at the cursor (NAVIGA-2).
        ShowCallers,
        /// Show the definition of the identifier at the cursor below its line, without leaving the
        /// view (NAVIGA-4).
        PeekDefinition,
        /// List the errors and warnings the work tree's language servers reported, by file
        /// (NAVIGA-10).
        Problems,
        /// Go to the next error or warning the language servers reported, across the work tree's
        /// files, or in a diff, on the shown file's rows (NAVIGA-10). In a job's log, to the next
        /// line that is one.
        NextProblem,
        /// Go to the previous error or warning.
        PreviousProblem,
        /// Go to the next of the places last listed, once the list is closed: definitions,
        /// references, implementations, or callers, or the lines Find Everywhere found (NAVIGA-2).
        NextResult,
        /// Go to the previous of the places last listed.
        PreviousResult,
        /// End the shown file's language server and start another (NAVIGA-8).
        RestartLanguageServer,
        /// Search the files and lines of the repository as one types, listing the results in a picker.
        FindEverywhere,
        /// Replace text in the files of the work tree: type both, then choose the files in a diff
        /// of the changes (NAVIGA-13).
        ReplaceEverywhere,
        /// Finding in a file or everywhere matches only the same case, or any again.
        MatchCase,
        /// Finding in a file or everywhere matches only whole words, or any text again.
        MatchWholeWord,
        /// Finding in a file or everywhere reads the text as a regular expression, or as it is
        /// again.
        MatchExpression,
        /// List the shown file's declarations, or a Markdown file's headings, in a picker,
        /// filtered as one types (NAVIGA-6).
        Outline,
        /// List the repository's declarations whose name holds what is typed, in a picker: the
        /// language servers' workspace symbols, else those found by name.
        GoToSymbol,
        /// Ask for a new name for the identifier at the cursor and rename it everywhere the
        /// file's language server finds it (NAVIGA-11).
        Rename,
        /// List the edits the file's language server offers at the cursor or for the selection,
        /// such as quick fixes, in a picker; picking one makes it (NAVIGA-11).
        CodeActions,
        /// Lay out the shown work tree file as its language server's formatter does
        /// (NAVIGA-11). It is not saved.
        FormatDocument,
        /// Comment the lines the cursors or selections are in, or take the comments out when all
        /// of them are commented (NAVIGA-9).
        ToggleComment,
        /// Move the lines the cursors or selections are in up by one (NAVIGA-9).
        MoveLinesUp,
        /// Move the lines the cursors or selections are in down by one (NAVIGA-9).
        MoveLinesDown,
        /// Put a copy of the lines the cursors or selections are in above them, and go to it
        /// (NAVIGA-9).
        DuplicateLinesUp,
        /// Put a copy of the lines the cursors or selections are in below them, and go to it
        /// (NAVIGA-9).
        DuplicateLinesDown,
        /// Delete the lines the cursors or selections are in (NAVIGA-9).
        DeleteLines,
        /// Show beside the shown file's lines the date and author of the commit each last
        /// changed in, or stop showing them; clicking one shows that commit (NAVIGA-12).
        ToggleBlame,
        /// List the commits that changed the shown file, following renames; choosing one shows
        /// what it changed in the file (NAVIGA-12).
        FileHistory,
        /// List the commits of the checked out branch, newest first; choosing one shows what it
        /// changed (NAVIGA-12).
        ShowHistory,
        /// Show the shown file as it was before the commit that last changed the cursor's line,
        /// with blame on (NAVIGA-12).
        BlameBefore,
        /// Open the pull request that the commit which last changed the cursor's line came from
        /// (NAVIGA-12).
        PullOfLine,
        /// Soft wrap the shown file's lines, or stop wrapping them. Files over 5,000 lines or
        /// 1 MiB are shown unwrapped.
        ToggleWrap,
        /// Draw the shown Markdown file, or show its text again (WORKSP-3).
        TogglePreview,
        /// Ask for a line number, or LINE:COLUMN, and go there in the shown file (NAVIGA-3).
        GoToLine,
        /// Write the shown file to the work tree (NAVIGA-9).
        Save,
        /// Write every file with unsaved edits to the work tree (NAVIGA-9).
        SaveAll,
        /// Open the shown work tree file in the editor of the settings (`$VISUAL` or `$EDITOR`), at
        /// the cursor's line (WORKSP-19).
        OpenInEditor,
        /// Open a terminal at the shown repository (WORKSP-19).
        OpenTerminal,
        /// Highlight the previous item of a picker or list.
        SelectPrevious,
        /// Highlight the next item of a picker or list.
        SelectNext,
        /// Take the highlighted item of a picker or list, or answer yes to a question.
        Confirm,
        /// Close a picker, or leave a list.
        Cancel,
        /// Dismiss what the bar at the window's foot says.
        DismissNotice,
        /// Close the focused pane's shown tab (WORKSP-2).
        CloseTab,
        /// Open the tab closed last again, where it was (WORKSP-2).
        ReopenTab,
        /// List what this window showed, last first, to go to one; again, choose the next
        /// (WORKSP-2).
        GoToRecent,
        /// Show what was shown before what is shown now, and with the same key again go back.
        ShowPrevious,
        /// Show the focused pane's next tab, wrapping.
        NextTab,
        /// Show the focused pane's previous tab, wrapping.
        PreviousTab,
        /// Show the focused pane's first tab.
        ShowTab1,
        /// Show the focused pane's second tab.
        ShowTab2,
        /// Show the focused pane's third tab.
        ShowTab3,
        /// Show the focused pane's fourth tab.
        ShowTab4,
        /// Show the focused pane's fifth tab.
        ShowTab5,
        /// Show the focused pane's sixth tab.
        ShowTab6,
        /// Show the focused pane's seventh tab.
        ShowTab7,
        /// Show the focused pane's eighth tab.
        ShowTab8,
        /// Show the focused pane's last tab.
        ShowLastTab,
        /// Move the focused pane's shown tab into a new pane to the right, or show its only file in
        /// both.
        SplitRight,
        /// Move the focused pane's shown tab into a new pane below, or show its only file in both.
        SplitDown,
        /// Show the focused pane's file in a new pane to the right as well. Without a file, as
        /// `SplitRight`.
        SplitFileRight,
        /// Show the focused pane's file in a new pane below as well. Without a file, as `SplitDown`.
        SplitFileDown,
        /// Focus the next pane.
        NextPane,
        /// Focus the previous pane.
        PreviousPane,
        /// Focus the pane to the left, or from the leftmost the file tree.
        FocusPaneLeft,
        /// Focus the pane to the right, or from the file tree the pane focused last.
        FocusPaneRight,
        /// Focus the pane above.
        FocusPaneAbove,
        /// Focus the pane below.
        FocusPaneBelow,
        /// Move the focused pane's shown tab to the next pane.
        MoveTabToNextPane,
        /// Move the focused pane's shown tab to the previous pane.
        MoveTabToPreviousPane,
        /// Go to the next change: of a diff, across files (WORKSP-8), or in a work tree file,
        /// of its changes from HEAD (WORKSP-3).
        NextChange,
        /// Go to the previous change.
        PreviousChange,
        /// List the functions, types, and other declarations a diff changes, in all of its
        /// files, in a picker (REVIEW-3).
        ChangedDeclarations,
        /// Go to the next declaration a diff changes, across files.
        NextDeclaration,
        /// Go to the previous declaration a diff changes, across files.
        PreviousDeclaration,
        /// Go to a pull request's next unresolved thread, across files, or only to those that
        /// wait for you while those are listed (REVIEW-5).
        NextComment,
        /// Go to a pull request's previous unresolved thread, across files.
        PreviousComment,
        /// Go to the next commit from a commit's diff, or a pull request's to its next one (REVIEW-7).
        NextCommit,
        /// Go to the previous commit from a commit's diff, or a pull request's to its last one.
        PreviousCommit,
        /// List a pull request's commits, to show what one of them changes (REVIEW-7).
        PullCommits,
        /// Move a diff's cursor down a line, or scroll the conflicts.
        LineDown,
        /// Move a diff's cursor up a line, or scroll the conflicts.
        LineUp,
        /// Move a diff's cursor down a page, or scroll the conflicts.
        PageDown,
        /// Move a diff's cursor up a page, or scroll the conflicts.
        PageUp,
        /// Show the next file of a diff.
        NextFile,
        /// Show the previous file of a diff.
        PreviousFile,
        /// Type in the box that filters a diff's changed files.
        FilterFiles,
        /// Mark the shown file of a pull request or work tree diff viewed, or unviewed when
        /// it is (REVIEW-3).
        ToggleViewed,
        /// Mark the shown file of a pull request or work tree diff viewed and show the next
        /// one not viewed
        /// (REVIEW-3).
        MarkViewedAndNext,
        /// Mark the change at a diff's cursor, or those selected, read, and go to the file's next
        /// one that is not; after its last, mark the file viewed and show the next one not
        /// viewed. On a change that is read, take the mark off (REVIEW-3).
        MarkChangeRead,
        /// Go from code that a diff moves to where it was, or from there to where it is
        /// (REVIEW-3).
        FollowMove,
        /// Stage the selected changed lines of a work tree diff, or the change its cursor is in;
        /// unstage them when they are (GITOPS-1).
        ToggleStaged,
        /// Stage the shown file of a work tree diff, or unstage it when it is (GITOPS-1).
        ToggleFileStaged,
        /// Ask to put the selected changed lines of a work tree diff, or the change its cursor
        /// is in, back as `HEAD` has them (GITOPS-1).
        DiscardLines,
        /// Ask to put the shown file of a work tree diff back as `HEAD` has it (GITOPS-1).
        DiscardFile,
        /// Put back what was discarded last in a work tree diff, then what was before it
        /// (GITOPS-1).
        PutBackDiscarded,
        /// Go to the box the message of a commit is written in, in the changes since `HEAD`
        /// (GITOPS-2).
        WriteCommit,
        /// Fetch from the remote of the shown repository's branch (GITOPS-3).
        FetchBranch,
        /// Bring the shown repository's branch up to its upstream, merging or rebasing as git
        /// is configured (GITOPS-3).
        PullBranch,
        /// Push the shown repository's branch to its upstream, or to a new branch of its name
        /// (GITOPS-3).
        PushBranch,
        /// Ask to push the shown repository's branch in place of what its upstream has
        /// (GITOPS-3).
        ForcePush,
        /// Ask to push the shown repository's branch with those at the commits below it, as the
        /// branches of a stack are (GITOPS-3).
        PushStack,
        /// Run the tests of the pull request in front, else of the shown repository's work tree,
        /// in a tab (REVIEW-12).
        RunTests,
        /// Run again only the tests that failed in the run shown.
        RunFailedTests,
        /// Run the test at the cursor, else those of its file, in a tab; in the tab, that one
        /// again (REVIEW-16).
        RunTestHere,
        /// Show the shown repository's commit graph (GITOPS-8).
        ShowGraph,
        /// List branches to merge one into the one checked out (GITOPS-5).
        MergeBranch,
        /// List branches to rebase the one checked out onto one (GITOPS-5).
        RebaseBranch,
        /// List the commits the branch's upstream does not have, to reorder, reword, join, or
        /// drop (GITOPS-5).
        InteractiveRebase,
        /// Take the selected commit of a rebase as it is.
        PickCommit,
        /// Write another message for the selected commit of a rebase.
        RewordCommit,
        /// Add the selected commit of a rebase to the one before, with both messages.
        SquashCommit,
        /// Add the selected commit of a rebase to the one before, dropping its message.
        FixupCommit,
        /// Leave the selected commit out of a rebase.
        DropCommit,
        /// Move the other branches at the commits of a rebase along, or leave them where they are.
        MoveBranches,
        /// Move the selected commit of a rebase before the one over it.
        MoveCommitUp,
        /// Move the selected commit of a rebase after the one under it.
        MoveCommitDown,
        /// Rebase the commits as they are listed.
        StartRebase,
        /// List the shown repository's branches to switch to one, or make one of the name typed
        /// (GITOPS-4).
        SwitchBranch,
        /// Ask for the name of a branch to make from what is checked out (GITOPS-4).
        NewBranch,
        /// List the shown repository's branches to rename one (GITOPS-4).
        RenameBranch,
        /// List the shown repository's branches to delete one (GITOPS-4).
        DeleteBranch,
        /// Take the last commit back, keeping its changes staged and its message to commit them
        /// with; asks when it is pushed (GITOPS-2).
        UndoCommit,
        /// Ask for a message and set the work tree's changes aside (GITOPS-7).
        StashChanges,
        /// List what was stashed, to look at, apply, or drop (GITOPS-7).
        ListStashes,
        /// Ask for the path of a file to make, in the directory at the file tree's cursor or of
        /// the shown file (WORKSP-18).
        NewFile,
        /// Ask for the path of a directory to make, as for a file (WORKSP-18).
        NewFolder,
        /// Ask for the new path of the file or directory at the file tree's cursor, or of the
        /// shown file (WORKSP-18).
        RenameFile,
        /// Ask where to copy the file at the file tree's cursor, or the shown one (WORKSP-18).
        DuplicateFile,
        /// Move the file or directory at the file tree's cursor, or the shown file, to the
        /// trash, once confirmed (WORKSP-18).
        TrashFile,
        /// Read the shown pull request from GitHub again (REVIEW-1), or what another diff is of.
        RefreshPull,
        /// Show the definitions of the identifier at a diff's caret, or without one the line
        /// its cursor is on in a code view, at its revision (REVIEW-8).
        OpenInCode,
        /// Show the line a diff's cursor is on in a code view, at its revision (REVIEW-8).
        OpenLineInCode,
        /// Open the selected lines (the cursor's when nothing is selected) of the focused view's
        /// file on GitHub, at the shown revision's commit, or `HEAD`'s for the work tree.
        OpenInGitHub,
        /// Copy the link that `OpenInGitHub` opens.
        CopyGitHubLink,
        /// Move a diff's caret a character left in the cursor's line.
        CaretLeft,
        /// Move a diff's caret a character right in the cursor's line.
        CaretRight,
        /// Show a diff's old and new versions side by side, or unified again (WORKSP-8).
        ToggleSplit,
        /// Show every file of a diff in one scroll, or one file at a time again (WORKSP-8).
        ToggleAllFiles,
        /// Compare the two versions of an image the next way: side by side, by swiping between
        /// them, or one blended over the other (REVIEW-4).
        NextImageMode,
        /// Leave lines that differ only in whitespace out of a diff, or show them again.
        ToggleWhitespace,
        /// Move a diff's cursor down a line, selecting the lines it passes.
        ExtendDown,
        /// Move a diff's cursor up a line, selecting the lines it passes.
        ExtendUp,
        /// Open the box for a new comment on a diff's selected lines: a pull request's (REVIEW-6),
        /// else one for the agent.
        NewComment,
        /// Open the box submitting or discarding the pull request review (REVIEW-6).
        FinishReview,
        /// Open the box submitting the pull request review with Approve leading, so that
        /// `secondary-enter` approves (REVIEW-6).
        ApprovePull,
        /// Ask to approve the pull request and merge it, now or once its checks pass
        /// (REVIEW-6).
        ApproveAndMerge,
        /// Resolve every unresolved thread on lines a pull request has changed since
        /// (REVIEW-5).
        ResolveOutdatedThreads,
        /// Mark every generated, vendored, and lock file of the diff viewed (REVIEW-3).
        MarkGeneratedViewed,
        /// Mark every file the file list shows, those its filter matches, viewed (REVIEW-3).
        MarkListedViewed,
        /// Reply to the pull request thread at a diff's cursor (REVIEW-5).
        ReplyToThread,
        /// Resolve the pull request thread at a diff's cursor, or unresolve it (REVIEW-5).
        ResolveThread,
        /// Copy the web address of the comment at a diff's cursor, or of the one a link led to
        /// (REVIEW-5).
        CopyCommentLink,
        /// Open an issue that quotes the comment at a diff's cursor, or the one a link led to
        /// (REVIEW-1).
        NewIssueFromComment,
        /// Suggest other text for the lines the new comment box is on (REVIEW-6).
        SuggestChange,
        /// Show a pull request's conversation in the side panel (REVIEW-5).
        ShowConversation,
        /// Show a pull request's threads in the side panel (REVIEW-5).
        ShowThreads,
        /// List only the threads of a pull request that wait for your answer, or all of them
        /// again (REVIEW-5).
        ToggleWaitingThreads,
        /// Check out the shown pull request's branch (REVIEW-8).
        CheckOutPull,
        /// Check out the shown pull request's branch in a folder of its own, and show that (REVIEW-8).
        CheckOutPullBeside,
        /// Start a language server on the shown pull request's code, checked out beside the
        /// work tree, or stop it (NAVIGA-8).
        TogglePullServer,
        /// Show the buttons that merge or close the shown pull request (REVIEW-2).
        MergePull,
        /// Dismiss the agent's open question without answering (AGENT-4).
        DismissQuestion,
        /// Clear a diff's selection.
        ClearSelection,
        /// Copy a diff's selected rows, or the cursor's row, to the clipboard.
        CopyRows,
        /// Find text in the shown file of a diff, filling each match (WORKSP-8).
        FindInDiff,
        /// Find text in the shown file across the conflict view's columns.
        FindInConflicts,
        /// Search the commit graph's commits (GITOPS-8).
        SearchCommits,
        /// Open the menu of the commit chosen in the commit graph.
        OpenCommitMenu,
        /// Go to the next match of what was found last in the shown file or diff, wrapping.
        FindNext,
        /// Go to the previous match of what was found last in the shown file or diff, wrapping.
        FindPrevious,
        /// Go to the next step of the tour under way, or end it at the last (AGENT-5).
        NextStep,
        /// Go to the previous step of the tour under way.
        PreviousStep,
        /// Select the next finding, in the list's order (AGENT-6).
        NextFinding,
        /// Select the previous finding.
        PreviousFinding,
        /// Accept the selected finding, or reopen it when accepted; in a tour, agree with its
        /// step.
        AcceptFinding,
        /// Dismiss the selected finding, or reopen it when dismissed; in a tour, dismiss its
        /// step.
        DismissFinding,
        /// Hide the side panel, or show it again (WORKSP-10).
        ToggleSidePanel,
        /// Collapse the file tree to a strip, or show it again (WORKSP-13).
        ToggleFileTree,
        /// Show the focused view's file in the file tree, opening the directories above it
        /// (WORKSP-13).
        RevealInTree,
        /// Give the file tree the keys, at the shown file.
        FocusFileTree,
        /// Open the file tree's directory at the cursor, or go into it when open.
        OpenDirectory,
        /// Close the file tree's directory at the cursor, or go to the one holding the row.
        CloseDirectory,
        /// Go to the next entry of the activity list (WORKSP-10).
        NextActivity,
        /// Go to the previous entry of the activity list.
        PreviousActivity,
        /// Write a message to the agent with the selection (AGENT-9).
        MessageAgent,
        /// Start the agent of the settings (`claude`) in a terminal at the shown repository, with
        /// this window as its own (AGENT-11).
        StartAgent,
        /// List the shown repository's pull requests, bring the list to the front, or close the one
        /// in front (REVIEW-1).
        ListPulls,
        /// Open the next pull request that asks for your review, then those pushed to since you
        /// reviewed them (REVIEW-1).
        NextReview,
        /// Take the notification at the inbox's cursor out of it (REVIEW-1).
        FinishNotice,
        /// Keep the search typed in For You beside its choices, or stop keeping it (REVIEW-1).
        KeepSearch,
        /// Open the pull request opened into this one's branch (REVIEW-1).
        PullAbove,
        /// Open the pull request whose branch this one is opened into (REVIEW-1).
        PullBelow,
        /// List the shown repository's issues, or close the list (REVIEW-1).
        ListIssues,
        /// List the shown repository's GitHub Actions runs, or close the list (REVIEW-14).
        ListRuns,
        /// Open a pull request from the branch checked out in the repository the side panel
        /// lists, with a form there (REVIEW-9).
        NewPull,
        /// Open an issue of the repository the side panel lists, with a form there (REVIEW-1).
        NewIssue,
        /// Sign in to GitHub with a code typed on its site, and install the GitHub App (ARCH-3).
        SignIn,
        /// Remove GitHub's token from the keychain, after asking (ARCH-3).
        SignOut,
        /// Look for a newer release of detente, and install it (WORKSP-16).
        CheckForUpdates,
        /// Record the shown repository's work tree as reviewed (WORKSP-9).
        MarkReviewed,
        /// Show what changed in the shown repository's work tree since `HEAD` (WORKSP-8).
        ShowChanges,
        /// Show what changed in the shown repository's work tree since it was last marked
        /// reviewed (WORKSP-9).
        ChangesSinceReviewed,
        /// Choose a branch or recent commit and show what changed in the work tree since its
        /// merge base with `HEAD` (WORKSP-8).
        CompareWith,
        /// Go where the agent moved while its moves were held (WORKSP-7).
        GoToAgent,
        /// Highlight the selected lines as the user's, or remove that highlight (WORKSP-4).
        ToggleHighlight,
        /// Highlight the selected lines as the user's with a note, or change its note
        /// (WORKSP-4).
        NoteLines,
        /// List the shown repository's lines highlighted by the user, to go to one (WORKSP-4).
        GoToHighlight,
        /// Choose the open question's first option (AGENT-4).
        ChooseOption1,
        /// Choose the open question's second option.
        ChooseOption2,
        /// Choose the open question's third option.
        ChooseOption3,
        /// Choose the open question's fourth option.
        ChooseOption4,
        /// Choose the open question's fifth option.
        ChooseOption5,
        /// Choose the open question's sixth option.
        ChooseOption6,
        /// Choose the open question's seventh option.
        ChooseOption7,
        /// Choose the open question's eighth option.
        ChooseOption8,
        /// Choose the open question's ninth option.
        ChooseOption9,
        /// Answer the open question with the options chosen and the text written.
        AnswerQuestion,
        /// Open the settings file in the system's editor, first writing one with every option
        /// commented out when there is none (WORKSP-12).
        OpenSettings,
        /// Show the settings in a tab, as switches and lists over the settings file
        /// (WORKSP-12).
        ShowSettings,
        /// Type what to find a setting by, in the settings tab (WORKSP-12).
        FindSetting,
        /// Show the GitHub account, where the token is from, and the hosts in the settings tab.
        ShowGitHubSettings,
        /// Choose the light or dark theme, or the system's, and keep it in the settings file
        /// (WORKSP-11).
        ChooseTheme,
        /// Choose the syntax colors of the theme shown, and keep them in the settings file.
        ChooseSyntaxColors,
        /// Choose the code's font from those installed, and keep it in the settings file
        /// (WORKSP-11).
        ChooseCodeFont,
        /// Choose the code's text size, and keep it in the settings file.
        ChooseCodeFontSize,
        /// Choose the window's font from those installed, and keep it in the settings file.
        ChooseWindowFont,
        /// Choose the window's text size, and keep it in the settings file.
        ChooseWindowFontSize,
        /// Choose a file in the system's dialog and show it, in this window (WORKSP-14).
        OpenFile,
        /// Choose a folder in the system's dialog and open its repository as `detente PATH` does,
        /// in this window.
        OpenFolder,
        /// Open a link to a pull request, a file, or a repository, typed or pasted: GitHub's, or
        /// detente's own (WORKSP-17).
        OpenLink,
        /// Open the documentation in the browser.
        OpenDocs,
        /// Open the documentation's list of every default key binding in the browser.
        OpenKeyBindings,
        /// Open the issue tracker in the browser.
        ReportIssue,
    ]
);

/// Show `path` (from the repository's `root`) in the file tree, opening it when it is a directory
/// (WORKSP-13): a path bar segment's click, and a tab's menu.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct RevealPath {
    pub root: std::path::PathBuf,
    pub path: std::path::PathBuf,
    pub dir: bool,
}

/// List the commits that changed `path` (from the repository root), as the file tree has it: of a
/// file in the palette, of a directory in the commit graph.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct PathHistory {
    pub path: std::path::PathBuf,
    pub dir: bool,
}

/// Search everywhere in the folder at `path` (from the repository root) alone: a tree row's
/// right-click menu.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct FindInFolder {
    pub path: std::path::PathBuf,
}

/// Open the page of the file or folder at `path` (from the repository root) on GitHub, at the
/// commit the file tree lists.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct PathInGitHub {
    pub path: std::path::PathBuf,
    pub dir: bool,
}

/// Open file `path` (from the repository root) as the file tree does, in a new pane when
/// `beside`, to the right of the focused one or below it when `down`, at line and column `at`
/// (from 0): a tree row's right-click menu, and vim's `:e`, `:sp`, and `:vs`, which say the
/// repository's root and the revision the file is `of`.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct OpenFromTree {
    pub path: std::path::PathBuf,
    pub beside: bool,
    pub down: bool,
    pub at: Option<(usize, usize)>,
    pub of: Option<(std::path::PathBuf, Option<String>)>,
}

/// Limit the shown pull request's diff to commit `oid`, or show all its changes with `None`: the
/// choice of the list of its commits.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct LimitToCommit {
    pub oid: Option<String>,
}

/// Show what changed in the work tree at `root` since the merge base of `rev` and `HEAD`: Compare
/// With's choice.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct CompareWithRevision {
    pub root: std::path::PathBuf,
    pub rev: String,
}

/// Show what changed in the work tree at `root` since `base`, `HEAD` or `reviewed`: Compare With's
/// first choices.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowChangesSince {
    pub root: std::path::PathBuf,
    pub base: &'static str,
}

/// Show what commit `rev` of the repository at `root` changed in file `path` (its path in that
/// commit), in a diff tab (NAVIGA-12).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowCommit {
    pub root: std::path::PathBuf,
    pub rev: String,
    pub path: std::path::PathBuf,
}

/// Show the log of GitHub Actions job `job`, the check named `name`, in a code view
/// (REVIEW-2).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowCheckLog {
    pub root: std::path::PathBuf,
    pub repository: detente_core::github::Repository,
    pub job: u64,
    pub name: String,
    /// When the step to show it at started, else it is shown at its first error.
    pub step: Option<String>,
    /// Whether that step failed: it is shown at the step's first error, not where it began.
    pub failed: bool,
}

/// Show GitHub Actions run `id` in its tab (REVIEW-14).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct OpenRun {
    pub root: std::path::PathBuf,
    pub repository: detente_core::github::Repository,
    pub id: u64,
}

/// Show what commit `rev` of the repository at `root` changed, in a diff tab (NAVIGA-12).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowCommitDiff {
    pub root: std::path::PathBuf,
    pub rev: String,
}

/// Check out branch `name` of `repository` on GitHub in the work tree at `root` (REVIEW-15).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct CheckOutLinked {
    pub root: std::path::PathBuf,
    pub repository: detente_core::github::Repository,
    pub name: String,
}

/// Open the pull request that commit `rev` of the repository at `root` came from (NAVIGA-12).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct PullOfCommit {
    pub root: std::path::PathBuf,
    pub rev: String,
}

/// List the syntax color schemes to choose the dark theme's, else the light one's, from
/// (WORKSP-11).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ChooseSyntaxColorsOf {
    pub dark: bool,
}

/// List the commits of `rev` (of `HEAD` without one) that changed `path` after the newest `skip`
/// (NAVIGA-12).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct MoreFileHistory {
    pub root: std::path::PathBuf,
    pub rev: Option<String>,
    pub path: std::path::PathBuf,
    pub skip: usize,
}

/// List the commits of the branch checked out in the work tree at `root` after the newest `skip`
/// (NAVIGA-12).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct MoreHistory {
    pub root: std::path::PathBuf,
    pub skip: usize,
}

/// Show what changed in file `path` of the work tree at `root` since `HEAD`, in a diff tab.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowFileChanges {
    pub root: std::path::PathBuf,
    pub path: std::path::PathBuf,
}

/// Open `path` of the work tree in the user's own editor: the file tree's right-click menu.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct EditPath {
    pub path: std::path::PathBuf,
}

/// Open a terminal in the directory `path`: the file tree's right-click menu.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct TerminalAt {
    pub path: std::path::PathBuf,
}

/// Show `path` in the system's file manager.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct RevealInFileManager {
    pub path: std::path::PathBuf,
}

/// Open a file or folder as `detente PATH` does: the welcome page's recent folders.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct OpenPath {
    pub path: std::path::PathBuf,
}

/// Which tabs a tab's Close menu items close, beside the one right-clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TabsToClose {
    This,
    Others,
    ToTheRight,
    All,
}

/// Close tabs of the pane holding view `view`: a tab's right-click menu.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct CloseTabs {
    pub view: u64,
    pub which: TabsToClose,
}

/// What vim's `:wa`, `:qa`, and `:wqa` do to the files of the window: save those with unsaved edits
/// (`write`), and close the window (`quit`), with `force` dropping the edits.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct AllFiles {
    pub write: bool,
    pub quit: bool,
    pub force: bool,
}

/// Do the action of this name: an item of a right-click menu that says its keys itself
/// (`chrome::fill_menu`).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct DoNamed {
    pub name: &'static str,
}

/// Put `text` on the clipboard: a path bar's Copy Path and Copy Relative Path.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct CopyText {
    pub text: String,
}

/// Start an issue that quotes a comment on GitHub: New Issue from This Comment in the comment's
/// right-click menu (REVIEW-1).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct QuoteInNewIssue {
    /// The work tree the issue is written for.
    pub root: std::path::PathBuf,
    /// The repository the comment is of, when that is known.
    pub repository: Option<detente_core::github::Repository>,
    /// Who wrote the comment, their name after the login when they gave one; `None` for a
    /// deleted account.
    pub author: Option<String>,
    /// The comment's own address.
    pub url: String,
    /// In Markdown.
    pub body: String,
}

/// Key context of the diff view.
pub const DIFF_CONTEXT: &str = "Diff";

/// Key context a diff view has beside [`DIFF_CONTEXT`] while no box in it has the focus, so
/// that keys bound in it, such as single letters, are never taken from typing.
pub const DIFF_ROWS_CONTEXT: &str = "DiffRows";

/// The contexts of a diff view whose rows have the focus, to find the keys of its actions in.
pub const DIFF_KEYS: &str = "Diff DiffRows";

/// Key context of a workspace window.
pub const WORKSPACE_CONTEXT: &str = "Workspace";

/// Key context a window has beside [`WORKSPACE_CONTEXT`] while it shows the panel of a new
/// release.
pub const UPDATE_CONTEXT: &str = "Update";

/// Where escape dismisses the notice when nothing else takes it. In a file with vim's keys, vim's
/// own escape does, once there is no mode to leave.
const NOTICE_CONTEXT: &str = "Workspace && !VimFile";

/// Key context of the file tree.
pub const TREE_CONTEXT: &str = "FileTree";

/// The key context of the settings tab.
pub const SETTINGS_CONTEXT: &str = "Settings";

/// Key context of the pull request and issue list.
pub const PULL_LIST_CONTEXT: &str = "PullList";

/// Key context the list has beside [`PULL_LIST_CONTEXT`] while it shows the inbox and no box in
/// it has the focus.
pub const INBOX_CONTEXT: &str = "Inbox";

/// Key context around the list's search box.
pub const PULL_SEARCH_CONTEXT: &str = "PullSearch";

/// The list's search box.
const PULL_SEARCH_INPUT_CONTEXT: &str = "PullSearch > Input";

/// Key context of the commit graph.
pub const GRAPH_CONTEXT: &str = "CommitGraph";
pub const TEST_RUN_CONTEXT: &str = "TestRun";

/// Key context of the commits of a rebase being edited, in the commit graph's tab.
pub const REBASE_CONTEXT: &str = "Rebase";

/// Key context of the definition picker.
pub const PICKER_CONTEXT: &str = "Picker";

/// Key context of a question asked over the window, within [`PICKER_CONTEXT`].
pub const QUESTION_CONTEXT: &str = "Question";

/// Key context of the code view.
pub const CODE_CONTEXT: &str = "Code";

/// Key context of the code view's editor (gpui-kit's `Input` context).
const CODE_EDITOR_CONTEXT: &str = "Code > Input";

/// A picker's box.
const PICKER_INPUT_CONTEXT: &str = "Picker > Input";

/// The box of a diff's find bar.
const DIFF_FIND_INPUT_CONTEXT: &str = "DiffFind > Input";

/// Key context of the conflict view, outside the result editor.
pub const CONFLICTS_CONTEXT: &str = "Conflicts";

/// Key context of a conflict view once the operation it was for is over.
pub const CONFLICTS_ENDED_CONTEXT: &str = "ConflictsEnded";
/// Key context of the result editor panel.
pub const RESULT_EDITOR_CONTEXT: &str = "ResultEditor";

/// The key bindings (CONFLI-4) on this platform.
pub fn key_bindings() -> Vec<KeyBinding> {
    key_bindings_for(cfg!(target_os = "macos"))
}

/// The key bindings (CONFLI-4) on macOS (`mac`) or elsewhere, in the same order either way.
/// `secondary` is Cmd on macOS and Ctrl elsewhere. The conflict bindings apply outside the
/// result editor only, so they never take keys being typed.
pub fn key_bindings_for(mac: bool) -> Vec<KeyBinding> {
    let secondary = |cmd: &'static str, ctrl: &'static str| if mac { cmd } else { ctrl };
    let c = Some(CONFLICTS_CONTEXT);
    let w = Some(WORKSPACE_CONTEXT);
    let d = Some(DIFF_CONTEXT);
    // Alt with a letter types one on macOS, so in a diff only while no box has the focus.
    let rows = Some(DIFF_ROWS_CONTEXT);
    // What counts as a match, in the find bars and the finder.
    let matching = [
        code::find::FIND_CONTEXT,
        find_bar::FIND_CONTEXT,
        PICKER_CONTEXT,
    ]
    .map(|context| {
        [
            KeyBinding::new(secondary("cmd-alt-c", "alt-c"), MatchCase, Some(context)),
            KeyBinding::new(
                secondary("cmd-alt-w", "alt-w"),
                MatchWholeWord,
                Some(context),
            ),
            KeyBinding::new(
                secondary("cmd-alt-r", "alt-r"),
                MatchExpression,
                Some(context),
            ),
        ]
    });
    vec![
        KeyBinding::new(secondary("cmd-q", "ctrl-q"), Quit, None),
        KeyBinding::new(secondary("cmd-shift-n", "ctrl-shift-n"), NewWindow, None),
        KeyBinding::new(secondary("cmd-,", "ctrl-,"), ShowSettings, None),
        KeyBinding::new(secondary("cmd-=", "ctrl-="), ZoomIn, None),
        KeyBinding::new(secondary("cmd--", "ctrl--"), ZoomOut, None),
        KeyBinding::new(secondary("cmd-0", "ctrl-0"), ResetZoom, None),
        KeyBinding::new(secondary("cmd-shift-m", "ctrl-shift-m"), MagicWand, c),
        KeyBinding::new("f7", NextConflict, c),
        KeyBinding::new("alt-down", NextConflict, c),
        KeyBinding::new("shift-f7", PreviousConflict, c),
        KeyBinding::new("alt-up", PreviousConflict, c),
        KeyBinding::new("shift-n", NextAnyConflict, c),
        KeyBinding::new("shift-p", PreviousAnyConflict, c),
        KeyBinding::new(secondary("cmd-z", "ctrl-z"), UndoChoice, c),
        KeyBinding::new("alt-left", AcceptOurs, c),
        KeyBinding::new("alt-right", AcceptTheirs, c),
        KeyBinding::new("alt-shift-left", AcceptOursThenTheirs, c),
        KeyBinding::new("alt-shift-right", AcceptTheirsThenOurs, c),
        KeyBinding::new("alt-b", AcceptBase, c),
        KeyBinding::new("alt-shift-b", ToggleBase, c),
        KeyBinding::new("alt-backspace", Reopen, c),
        KeyBinding::new(secondary("cmd-s", "ctrl-s"), MarkResolved, c),
        KeyBinding::new(secondary("cmd-]", "ctrl-]"), GoForward, c),
        KeyBinding::new(secondary("cmd-alt-right", "ctrl-alt-right"), GoForward, c),
        KeyBinding::new("enter", EditResult, c),
        KeyBinding::new("enter", Confirm, Some(CONFLICTS_ENDED_CONTEXT)),
        KeyBinding::new("shift-enter", EditWholeResult, c),
        KeyBinding::new("down", LineDown, c),
        KeyBinding::new("up", LineUp, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("home", vim::FileStart, c),
        KeyBinding::new("end", vim::FileEnd, c),
        KeyBinding::new("f12", GoToDefinition, c),
        KeyBinding::new("shift-f12", FindReferences, c),
        KeyBinding::new("alt-f12", PeekDefinition, c),
        KeyBinding::new(secondary("cmd-f", "ctrl-f"), FindInConflicts, c),
        KeyBinding::new("f3", FindNext, c),
        KeyBinding::new("shift-f3", FindPrevious, c),
        KeyBinding::new("alt-enter", ApplyEdit, Some(RESULT_EDITOR_CONTEXT)),
        KeyBinding::new("f12", GoToDefinition, Some(CODE_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-alt-left", "ctrl-alt-left"),
            GoBack,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-alt-right", "ctrl-alt-right"),
            GoForward,
            Some(CODE_CONTEXT),
        ),
        // Also over the editor's indent and outdent on these keys: bound later at the same
        // depth, these win.
        KeyBinding::new(secondary("cmd-[", "ctrl-["), GoBack, Some(CODE_CONTEXT)),
        KeyBinding::new(secondary("cmd-]", "ctrl-]"), GoForward, Some(CODE_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-[", "ctrl-["),
            GoBack,
            Some(CODE_EDITOR_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-]", "ctrl-]"),
            GoForward,
            Some(CODE_EDITOR_CONTEXT),
        ),
        KeyBinding::new("shift-f12", FindReferences, Some(CODE_CONTEXT)),
        KeyBinding::new("ctrl-f12", GoToImplementation, Some(CODE_CONTEXT)),
        KeyBinding::new("alt-f12", PeekDefinition, Some(CODE_CONTEXT)),
        // VS Code's keys. Shift-alt and the arrows are the editor's but on macOS, to add cursors.
        KeyBinding::new(
            secondary("cmd-/", "ctrl-/"),
            ToggleComment,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new("alt-up", MoveLinesUp, Some(CODE_CONTEXT)),
        KeyBinding::new("alt-down", MoveLinesDown, Some(CODE_CONTEXT)),
        KeyBinding::new(
            secondary("alt-shift-up", "ctrl-alt-shift-up"),
            DuplicateLinesUp,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(
            secondary("alt-shift-down", "ctrl-alt-shift-down"),
            DuplicateLinesDown,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-shift-k", "ctrl-shift-k"),
            DeleteLines,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new("f7", NextChange, Some(CODE_CONTEXT)),
        KeyBinding::new("shift-f7", PreviousChange, Some(CODE_CONTEXT)),
        // In a diff f8 goes to the next file.
        KeyBinding::new("f8", NextProblem, Some(CODE_CONTEXT)),
        KeyBinding::new("shift-f8", PreviousProblem, Some(CODE_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-shift-m", "ctrl-shift-m"),
            Problems,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-k cmd-i", "ctrl-k ctrl-i"),
            ShowHover,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-shift-f", "ctrl-shift-f"),
            FindEverywhere,
            Some(CODE_CONTEXT),
        ),
        // Over the editor's replace on macOS, which moves to cmd-alt-f (as in VS Code).
        KeyBinding::new(
            secondary("cmd-shift-f", "ctrl-shift-f"),
            FindEverywhere,
            Some(CODE_EDITOR_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-alt-f", "ctrl-h"),
            gpui::component::input::Replace,
            Some(CODE_EDITOR_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-shift-o", "ctrl-shift-o"),
            Outline,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(secondary("cmd-t", "ctrl-t"), GoToSymbol, Some(CODE_CONTEXT)),
        KeyBinding::new("f2", Rename, Some(CODE_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-.", "ctrl-."),
            CodeActions,
            Some(CODE_CONTEXT),
        ),
        // Over the editor's own code actions, which have no source here.
        KeyBinding::new(
            secondary("cmd-.", "ctrl-."),
            CodeActions,
            Some(CODE_EDITOR_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-shift-i", "ctrl-shift-i"),
            FormatDocument,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(secondary("cmd-s", "ctrl-s"), Save, Some(CODE_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-alt-z", "alt-z"),
            ToggleWrap,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-shift-v", "ctrl-shift-v"),
            TogglePreview,
            Some(CODE_CONTEXT),
        ),
        KeyBinding::new("ctrl-g", GoToLine, Some(CODE_CONTEXT)),
        KeyBinding::new("f3", FindNext, Some(CODE_CONTEXT)),
        KeyBinding::new("shift-f3", FindPrevious, Some(CODE_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(code::find::FIND_CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(PICKER_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(PICKER_CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(PICKER_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(PICKER_CONTEXT)),
        KeyBinding::new("left", SelectPrevious, Some(QUESTION_CONTEXT)),
        KeyBinding::new("right", SelectNext, Some(QUESTION_CONTEXT)),
        KeyBinding::new("shift-tab", SelectPrevious, Some(QUESTION_CONTEXT)),
        KeyBinding::new("tab", SelectNext, Some(QUESTION_CONTEXT)),
        // Over the box's own keys (on macOS, line moves).
        KeyBinding::new("ctrl-n", SelectNext, Some(PICKER_INPUT_CONTEXT)),
        KeyBinding::new("ctrl-p", SelectPrevious, Some(PICKER_INPUT_CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(GRAPH_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(GRAPH_CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(GRAPH_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(GRAPH_CONTEXT)),
        KeyBinding::new("shift-f10", OpenCommitMenu, Some(GRAPH_CONTEXT)),
        KeyBinding::new("menu", OpenCommitMenu, Some(GRAPH_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-f", "ctrl-f"),
            SearchCommits,
            Some(GRAPH_CONTEXT),
        ),
        KeyBinding::new(
            secondary("cmd-f", "ctrl-f"),
            FindSetting,
            Some(SETTINGS_CONTEXT),
        ),
        KeyBinding::new("escape", Cancel, Some(SETTINGS_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(UPDATE_CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(TEST_RUN_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(TEST_RUN_CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(TEST_RUN_CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(REBASE_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(REBASE_CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(REBASE_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(REBASE_CONTEXT)),
        KeyBinding::new("p", PickCommit, Some(REBASE_CONTEXT)),
        KeyBinding::new("r", RewordCommit, Some(REBASE_CONTEXT)),
        KeyBinding::new("s", SquashCommit, Some(REBASE_CONTEXT)),
        KeyBinding::new("f", FixupCommit, Some(REBASE_CONTEXT)),
        KeyBinding::new("d", DropCommit, Some(REBASE_CONTEXT)),
        KeyBinding::new("b", MoveBranches, Some(REBASE_CONTEXT)),
        KeyBinding::new("alt-up", MoveCommitUp, Some(REBASE_CONTEXT)),
        KeyBinding::new("alt-down", MoveCommitDown, Some(REBASE_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-enter", "ctrl-enter"),
            StartRebase,
            Some(REBASE_CONTEXT),
        ),
        KeyBinding::new("f7", NextChange, d),
        KeyBinding::new("alt-down", NextChange, d),
        KeyBinding::new("shift-f7", PreviousChange, d),
        KeyBinding::new("alt-up", PreviousChange, d),
        KeyBinding::new("alt-shift-down", NextDeclaration, d),
        KeyBinding::new("alt-shift-up", PreviousDeclaration, d),
        KeyBinding::new(
            secondary("cmd-shift-o", "ctrl-shift-o"),
            ChangedDeclarations,
            d,
        ),
        KeyBinding::new("f6", NextComment, d),
        KeyBinding::new("shift-f6", PreviousComment, d),
        KeyBinding::new("f4", NextCommit, d),
        KeyBinding::new("shift-f4", PreviousCommit, d),
        KeyBinding::new("down", LineDown, d),
        KeyBinding::new("up", LineUp, d),
        KeyBinding::new("pagedown", PageDown, d),
        KeyBinding::new("pageup", PageUp, d),
        KeyBinding::new("f8", NextFile, d),
        KeyBinding::new("shift-f8", PreviousFile, d),
        KeyBinding::new("alt-f8", NextProblem, d),
        KeyBinding::new("alt-shift-f8", PreviousProblem, d),
        KeyBinding::new("alt-v", ToggleViewed, rows),
        KeyBinding::new("alt-shift-v", MarkViewedAndNext, rows),
        KeyBinding::new("alt-x", MarkChangeRead, rows),
        KeyBinding::new("alt-i", ToggleStaged, rows),
        KeyBinding::new("alt-shift-i", ToggleFileStaged, rows),
        KeyBinding::new("alt-backspace", DiscardLines, rows),
        KeyBinding::new("alt-shift-backspace", PutBackDiscarded, rows),
        // The answer to whether to discard.
        KeyBinding::new("enter", Confirm, rows),
        KeyBinding::new("alt-m", WriteCommit, rows),
        KeyBinding::new("f5", RefreshPull, d),
        KeyBinding::new(secondary("cmd-r", "ctrl-r"), RefreshPull, d),
        KeyBinding::new("f12", OpenInCode, d),
        KeyBinding::new("shift-f12", FindReferences, d),
        KeyBinding::new("alt-f12", PeekDefinition, d),
        KeyBinding::new(secondary("cmd-k cmd-i", "ctrl-k ctrl-i"), ShowHover, d),
        KeyBinding::new("ctrl-f12", GoToImplementation, d),
        KeyBinding::new("left", CaretLeft, d),
        KeyBinding::new("right", CaretRight, d),
        KeyBinding::new("alt-s", ToggleSplit, rows),
        KeyBinding::new("alt-a", ToggleAllFiles, rows),
        KeyBinding::new("alt-w", ToggleWhitespace, rows),
        KeyBinding::new("shift-down", ExtendDown, d),
        KeyBinding::new("shift-up", ExtendUp, d),
        KeyBinding::new("alt-c", NewComment, rows),
        KeyBinding::new(
            secondary("cmd-shift-enter", "ctrl-shift-enter"),
            FinishReview,
            d,
        ),
        // Reviewing with one key each, while no box has the focus (REVIEW-3).
        KeyBinding::new("space", NextChange, rows),
        KeyBinding::new("shift-space", PreviousChange, rows),
        KeyBinding::new("t", FilterFiles, rows),
        KeyBinding::new("v", MarkViewedAndNext, rows),
        KeyBinding::new("x", MarkChangeRead, rows),
        KeyBinding::new("m", FollowMove, rows),
        KeyBinding::new("c", NewComment, rows),
        KeyBinding::new("r", ReplyToThread, rows),
        KeyBinding::new("shift-r", ResolveThread, rows),
        KeyBinding::new("e", ResolveThread, rows),
        KeyBinding::new("a", ApprovePull, rows),
        KeyBinding::new("?", CommandPalette, rows),
        KeyBinding::new("escape", ClearSelection, d),
        KeyBinding::new(secondary("cmd-c", "ctrl-c"), CopyRows, d),
        KeyBinding::new(secondary("cmd-f", "ctrl-f"), FindInDiff, d),
        KeyBinding::new("f3", FindNext, d),
        KeyBinding::new("shift-f3", FindPrevious, d),
        KeyBinding::new("escape", Cancel, Some(find_bar::FIND_CONTEXT)),
        KeyBinding::new("f3", FindNext, Some(find_bar::FIND_CONTEXT)),
        KeyBinding::new("shift-f3", FindPrevious, Some(find_bar::FIND_CONTEXT)),
        // Over the box's own enter.
        KeyBinding::new("shift-enter", FindPrevious, Some(DIFF_FIND_INPUT_CONTEXT)),
        // In a diff f4 goes to the next commit.
        KeyBinding::new("f4", NextResult, w),
        KeyBinding::new("shift-f4", PreviousResult, w),
        KeyBinding::new("f9", NextStep, w),
        KeyBinding::new("shift-f9", PreviousStep, w),
        KeyBinding::new("f10", NextFinding, w),
        KeyBinding::new("shift-f10", PreviousFinding, w),
        KeyBinding::new(secondary("cmd-alt-a", "ctrl-alt-a"), AcceptFinding, w),
        KeyBinding::new(secondary("cmd-alt-d", "ctrl-alt-d"), DismissFinding, w),
        KeyBinding::new(secondary("cmd-alt-b", "ctrl-alt-b"), ToggleSidePanel, w),
        KeyBinding::new(secondary("cmd-b", "ctrl-b"), ToggleFileTree, w),
        KeyBinding::new(secondary("cmd-ctrl-b", "ctrl-shift-b"), OpenInGitHub, w),
        KeyBinding::new(secondary("cmd-shift-e", "ctrl-shift-e"), FocusFileTree, w),
        KeyBinding::new("up", SelectPrevious, Some(TREE_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(TREE_CONTEXT)),
        KeyBinding::new("right", OpenDirectory, Some(TREE_CONTEXT)),
        KeyBinding::new("left", CloseDirectory, Some(TREE_CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(TREE_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(TREE_CONTEXT)),
        KeyBinding::new("f2", RenameFile, Some(TREE_CONTEXT)),
        KeyBinding::new("delete", TrashFile, Some(TREE_CONTEXT)),
        KeyBinding::new(
            secondary("cmd-backspace", "ctrl-backspace"),
            TrashFile,
            Some(TREE_CONTEXT),
        ),
        KeyBinding::new("up", SelectPrevious, Some(PULL_LIST_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(PULL_LIST_CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(PULL_LIST_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(PULL_LIST_CONTEXT)),
        KeyBinding::new("e", FinishNotice, Some(INBOX_CONTEXT)),
        // Over the box's own down: to the results.
        KeyBinding::new("down", SelectNext, Some(PULL_SEARCH_INPUT_CONTEXT)),
        KeyBinding::new(secondary("cmd-shift-p", "ctrl-shift-p"), CommandPalette, w),
        KeyBinding::new(secondary("cmd-shift-f", "ctrl-shift-f"), FindEverywhere, w),
        KeyBinding::new(secondary("cmd-p", "ctrl-p"), FindEverywhere, w),
        KeyBinding::new(
            secondary("cmd-shift-h", "ctrl-shift-h"),
            ReplaceEverywhere,
            w,
        ),
        KeyBinding::new(secondary("cmd-t", "ctrl-t"), GoToSymbol, w),
        KeyBinding::new(secondary("cmd-o", "ctrl-o"), OpenFile, w),
        KeyBinding::new(secondary("cmd-k cmd-o", "ctrl-k ctrl-o"), OpenFolder, w),
        KeyBinding::new(secondary("cmd-k cmd-l", "ctrl-k ctrl-l"), OpenLink, w),
        KeyBinding::new(secondary("cmd-shift-m", "ctrl-shift-m"), Problems, w),
        KeyBinding::new(secondary("cmd-alt-]", "alt-]"), NextActivity, w),
        KeyBinding::new(secondary("cmd-alt-[", "alt-["), PreviousActivity, w),
        KeyBinding::new(secondary("cmd-alt-m", "ctrl-alt-m"), MessageAgent, w),
        KeyBinding::new(secondary("cmd-alt-p", "ctrl-alt-p"), ListPulls, w),
        KeyBinding::new(secondary("cmd-alt-n", "ctrl-alt-n"), NextReview, w),
        KeyBinding::new(secondary("cmd-alt-o", "ctrl-alt-o"), ListIssues, w),
        KeyBinding::new(secondary("cmd-alt-u", "ctrl-alt-u"), ListRuns, w),
        KeyBinding::new(secondary("cmd-shift-r", "ctrl-shift-r"), RunTestHere, w),
        KeyBinding::new(secondary("cmd-alt-r", "ctrl-alt-r"), MarkReviewed, w),
        KeyBinding::new(secondary("cmd-alt-s", "ctrl-alt-s"), SwitchBranch, w),
        KeyBinding::new(secondary("cmd-alt-g", "ctrl-alt-g"), ShowGraph, w),
        KeyBinding::new("ctrl-shift-g", ShowChanges, w),
        KeyBinding::new(secondary("cmd-ctrl-h", "alt-h"), ToggleHighlight, w),
        KeyBinding::new(secondary("cmd-ctrl-shift-h", "alt-shift-h"), NoteLines, w),
        KeyBinding::new(secondary("cmd-ctrl-g", "alt-g"), GoToAgent, w),
        KeyBinding::new(secondary("cmd-[", "ctrl-["), GoBack, w),
        KeyBinding::new(secondary("cmd-]", "ctrl-]"), GoForward, w),
        KeyBinding::new(secondary("cmd-alt-left", "ctrl-alt-left"), GoBack, w),
        KeyBinding::new(secondary("cmd-alt-right", "ctrl-alt-right"), GoForward, w),
        KeyBinding::new(secondary("cmd-w", "ctrl-w"), CloseTab, w),
        KeyBinding::new(secondary("cmd-shift-t", "ctrl-shift-t"), ReopenTab, w),
        KeyBinding::new(secondary("cmd-e", "ctrl-e"), GoToRecent, w),
        KeyBinding::new(secondary("cmd-k s", "ctrl-k s"), SaveAll, w),
        KeyBinding::new(secondary("cmd-k e", "ctrl-k e"), OpenInEditor, w),
        KeyBinding::new(secondary("cmd-k t", "ctrl-k t"), OpenTerminal, w),
        KeyBinding::new("ctrl-tab", NextTab, w),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, w),
        KeyBinding::new(secondary("cmd-}", "ctrl-pagedown"), NextTab, w),
        KeyBinding::new(secondary("cmd-{", "ctrl-pageup"), PreviousTab, w),
        KeyBinding::new(secondary("cmd-1", "ctrl-1"), ShowTab1, w),
        KeyBinding::new(secondary("cmd-2", "ctrl-2"), ShowTab2, w),
        KeyBinding::new(secondary("cmd-3", "ctrl-3"), ShowTab3, w),
        KeyBinding::new(secondary("cmd-4", "ctrl-4"), ShowTab4, w),
        KeyBinding::new(secondary("cmd-5", "ctrl-5"), ShowTab5, w),
        KeyBinding::new(secondary("cmd-6", "ctrl-6"), ShowTab6, w),
        KeyBinding::new(secondary("cmd-7", "ctrl-7"), ShowTab7, w),
        KeyBinding::new(secondary("cmd-8", "ctrl-8"), ShowTab8, w),
        KeyBinding::new(secondary("cmd-9", "ctrl-9"), ShowLastTab, w),
        // Where nothing else takes escape.
        KeyBinding::new("escape", DismissNotice, Some(NOTICE_CONTEXT)),
        KeyBinding::new(secondary("cmd-\\", "ctrl-\\"), SplitRight, w),
        KeyBinding::new(secondary("cmd-alt-\\", "ctrl-alt-\\"), SplitDown, w),
        KeyBinding::new(
            secondary("cmd-k cmd-right", "ctrl-k ctrl-right"),
            NextPane,
            w,
        ),
        KeyBinding::new(
            secondary("cmd-k cmd-left", "ctrl-k ctrl-left"),
            PreviousPane,
            w,
        ),
        KeyBinding::new(
            secondary("cmd-k shift-right", "ctrl-k shift-right"),
            MoveTabToNextPane,
            w,
        ),
        KeyBinding::new(
            secondary("cmd-k shift-left", "ctrl-k shift-left"),
            MoveTabToPreviousPane,
            w,
        ),
        KeyBinding::new(secondary("cmd-alt-1", "alt-1"), ChooseOption1, w),
        KeyBinding::new(secondary("cmd-alt-2", "alt-2"), ChooseOption2, w),
        KeyBinding::new(secondary("cmd-alt-3", "alt-3"), ChooseOption3, w),
        KeyBinding::new(secondary("cmd-alt-4", "alt-4"), ChooseOption4, w),
        KeyBinding::new(secondary("cmd-alt-5", "alt-5"), ChooseOption5, w),
        KeyBinding::new(secondary("cmd-alt-6", "alt-6"), ChooseOption6, w),
        KeyBinding::new(secondary("cmd-alt-7", "alt-7"), ChooseOption7, w),
        KeyBinding::new(secondary("cmd-alt-8", "alt-8"), ChooseOption8, w),
        KeyBinding::new(secondary("cmd-alt-9", "alt-9"), ChooseOption9, w),
        KeyBinding::new(secondary("cmd-enter", "ctrl-enter"), AnswerQuestion, w),
    ]
    .into_iter()
    .chain(matching.into_iter().flatten())
    .chain(vim::bindings())
    .collect()
}

/// The keys bound to `action` in key context `context` (e.g. `Workspace`), as the platform
/// writes them: `ctrl-k ctrl-o`, or symbols on macOS; the last binding wins, as the keymap's precedence goes.
pub fn key_text(
    action: &dyn gpui::Action,
    context: &str,
    window: &gpui::Window,
    cx: &gpui::App,
) -> Option<String> {
    let context = gpui::KeyContext::parse(context).ok()?;
    let binding = window.highest_precedence_binding_for_action_in_context(action, context)?;
    let os = cx.platform_info().os;
    Some(
        binding
            .keystrokes()
            .iter()
            .map(|k| match os {
                // Symbols, as macOS menus show keys.
                gpui::OperatingSystem::Mac => k.display(os).to_string(),
                // As the keymap and the docs write them.
                _ => k.unparse(os),
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// `text`'s first `chars` characters, with `...` after when it has more.
pub fn truncate(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

/// `base..rev` for display, without `rev` to the work tree; `...` between them when `base` was
/// given with it, as where `rev` left it.
pub(crate) fn range(base: &str, rev: Option<&str>) -> String {
    let (base, dots) = match base.strip_suffix("...") {
        Some(fork) => (fork, "..."),
        None => (base, ".."),
    };
    let rev = rev.map_or("work tree".into(), short_rev);
    format!("{}{dots}{rev}", short_rev(base))
}

/// `rev` for display: a full commit id (40 or 64 hex digits) shortened to 7, keeping any
/// suffix (`^`, `~2`); the tree with no files as `nothing`; a branch or a tag without the
/// directory of its ref; any other revision as is.
pub fn short_rev(rev: &str) -> String {
    if detente_core::history::is_empty_tree(rev) {
        return "nothing".into();
    }
    let hex = rev.bytes().take_while(u8::is_ascii_hexdigit).count();
    if hex == 40 || hex == 64 {
        format!("{}{}", &rev[..7], &rev[hex..])
    } else {
        let named = ["refs/remotes/", "refs/heads/", "refs/tags/"]
            .iter()
            .find_map(|directory| rev.strip_prefix(directory));
        named.unwrap_or(rev).to_owned()
    }
}

/// The name `language` (from [`language_for`]) is shown by, e.g. `Rust`; `Plain Text` for none.
pub fn language_name(language: Option<&str>) -> &'static str {
    match language.unwrap_or_default() {
        "rust" => "Rust",
        "python" => "Python",
        "javascript" => "JavaScript",
        "typescript" => "TypeScript",
        "tsx" => "TSX",
        "go" => "Go",
        "c" => "C",
        "cpp" => "C++",
        "csharp" => "C#",
        "java" => "Java",
        "kotlin" => "Kotlin",
        "scala" => "Scala",
        "swift" => "Swift",
        "ruby" => "Ruby",
        "php" => "PHP",
        "lua" => "Lua",
        "zig" => "Zig",
        "elixir" => "Elixir",
        "sql" => "SQL",
        "graphql" => "GraphQL",
        "proto" => "Protocol Buffers",
        "make" => "Makefile",
        "cmake" => "CMake",
        "diff" => "Diff",
        "bash" => "Shell",
        "json" => "JSON",
        "toml" => "TOML",
        "yaml" => "YAML",
        "markdown" => "Markdown",
        "html" => "HTML",
        "css" => "CSS",
        _ => "Plain Text",
    }
}

/// The platform's secondary modifier, as written in keystrokes.
pub const SECONDARY: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

/// The app's menus (WORKSP-1): the platform shows them where it has a menu bar (macOS), with
/// each item's key from [`key_bindings`]. The first is the app's own menu. Items that turn
/// something on or off have a check mark while it is on ([`menu_bar::Marks`]).
pub fn menus(cx: &App) -> Vec<Menu> {
    fn mark(items: &mut [MenuItem], on: &[&'static str]) {
        for item in items {
            match item {
                MenuItem::Action {
                    action, checked, ..
                } => *checked = on.contains(&action.name()),
                MenuItem::Submenu(menu) => mark(&mut menu.items, on),
                MenuItem::Separator | MenuItem::SystemMenu(_) => {}
            }
        }
    }
    let mut menus = unmarked_menus(cx);
    if let Some(on) = cx.try_global::<menu_bar::Marks>() {
        for menu in &mut menus {
            mark(&mut menu.items, &on.0);
        }
    }
    menus
}

/// [`menus`] without check marks.
fn unmarked_menus(cx: &App) -> Vec<Menu> {
    let menu = |name: &'static str, items: Vec<MenuItem>| Menu {
        name: name.into(),
        items,
        disabled: false,
    };
    // File > Open Recent: the repositories shown lately.
    let recent: Vec<MenuItem> = cx
        .try_global::<start::RecentFolders>()
        .map(|r| r.folders.clone())
        .unwrap_or_default()
        .into_iter()
        .take(RECENT_IN_MENU)
        .map(|path| MenuItem::action(start::home_relative(&path), OpenPath { path }))
        .collect();
    use gpui::OsAction;
    use gpui::component::input;
    let mut app = vec![];
    if cfg!(target_os = "macos") {
        app.push(MenuItem::os_submenu(
            "Services",
            gpui::SystemMenuType::Services,
        ));
        app.push(MenuItem::separator());
    }
    app.push(MenuItem::action("Settings", ShowSettings));
    app.push(MenuItem::action("Open Settings File", OpenSettings));
    app.push(MenuItem::separator());
    app.push(MenuItem::action("Quit detente", Quit));
    vec![
        menu("detente", app),
        menu(
            "File",
            vec![
                MenuItem::action("New Window", NewWindow),
                MenuItem::action("Open File...", OpenFile),
                MenuItem::action("Open Folder...", OpenFolder),
            ]
            .into_iter()
            .chain((!recent.is_empty()).then(|| MenuItem::submenu(menu("Open Recent", recent))))
            .chain([
                MenuItem::action("Open Link...", OpenLink),
                MenuItem::separator(),
                MenuItem::action("New File...", NewFile),
                MenuItem::action("New Folder...", NewFolder),
                MenuItem::action("Rename File...", RenameFile),
                MenuItem::action("Duplicate File...", DuplicateFile),
                MenuItem::action("Move File to Trash...", TrashFile),
                MenuItem::separator(),
                MenuItem::action("Save", Save),
                MenuItem::action("Save All", SaveAll),
                MenuItem::separator(),
                MenuItem::action("Open in Your Editor", OpenInEditor),
                MenuItem::action("Open Terminal Here", OpenTerminal),
                MenuItem::separator(),
                MenuItem::action("Close Tab", CloseTab),
                MenuItem::action("Reopen Closed Tab", ReopenTab),
            ])
            .collect(),
        ),
        menu(
            "Edit",
            vec![
                MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
                MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
                MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
                MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
                MenuItem::separator(),
                MenuItem::action("Toggle Line Comment", ToggleComment),
                MenuItem::action("Move Lines Up", MoveLinesUp),
                MenuItem::action("Move Lines Down", MoveLinesDown),
                MenuItem::action("Duplicate Lines Up", DuplicateLinesUp),
                MenuItem::action("Duplicate Lines Down", DuplicateLinesDown),
                MenuItem::action("Delete Lines", DeleteLines),
                MenuItem::separator(),
                MenuItem::action("Copy Lines", CopyRows),
                MenuItem::action("Highlight Lines", ToggleHighlight),
                MenuItem::action("Highlight with a Note...", NoteLines),
                MenuItem::separator(),
                MenuItem::action("Find in File", input::Search),
                MenuItem::action("Replace in File", input::Replace),
                MenuItem::action("Find Everywhere", FindEverywhere),
                MenuItem::action("Replace Everywhere...", ReplaceEverywhere),
                MenuItem::separator(),
                MenuItem::action("Rename Symbol...", Rename),
                MenuItem::action("Code Actions...", CodeActions),
                MenuItem::action("Format Document", FormatDocument),
            ],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Command Palette...", CommandPalette),
                MenuItem::separator(),
                MenuItem::action("File Tree", ToggleFileTree),
                MenuItem::action("Focus File Tree", FocusFileTree),
                MenuItem::action("Reveal in File Tree", RevealInTree),
                MenuItem::action("Side Panel", ToggleSidePanel),
                MenuItem::separator(),
                MenuItem::action("Side by Side", ToggleSplit),
                MenuItem::action("All Files in One Scroll", ToggleAllFiles),
                MenuItem::action("Ignore Whitespace", ToggleWhitespace),
                MenuItem::action("Next Image Comparison", NextImageMode),
                MenuItem::separator(),
                MenuItem::action("Outline", Outline),
                MenuItem::action("Wrap Lines", ToggleWrap),
                MenuItem::action("Preview Markdown", TogglePreview),
                MenuItem::action("Blame", ToggleBlame),
                MenuItem::action("File History...", FileHistory),
                MenuItem::action("Problems", Problems),
                MenuItem::action("Restart Language Server", RestartLanguageServer),
                MenuItem::separator(),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Actual Size", ResetZoom),
                MenuItem::submenu(menu(
                    "Appearance",
                    vec![
                        MenuItem::action("Theme...", ChooseTheme),
                        MenuItem::action("Syntax Colors...", ChooseSyntaxColors),
                        MenuItem::action("Code Font...", ChooseCodeFont),
                        MenuItem::action("Code Font Size...", ChooseCodeFontSize),
                        MenuItem::action("Window Font...", ChooseWindowFont),
                        MenuItem::action("Window Font Size...", ChooseWindowFontSize),
                    ],
                )),
            ],
        ),
        menu(
            "Go",
            vec![
                MenuItem::action("Back", GoBack),
                MenuItem::action("Forward", GoForward),
                MenuItem::action("Go to Recent...", GoToRecent),
                MenuItem::separator(),
                MenuItem::action("Go to Line...", GoToLine),
                MenuItem::action("Go to Symbol...", GoToSymbol),
                MenuItem::action("Go to Highlight...", GoToHighlight),
                MenuItem::separator(),
                MenuItem::action("Go to Definition", GoToDefinition),
                MenuItem::action("Peek Definition", PeekDefinition),
                MenuItem::action("Find References", FindReferences),
                MenuItem::action("Go to Implementation", GoToImplementation),
                MenuItem::action("Go to Type Definition", GoToTypeDefinition),
                MenuItem::action("Show Callers", ShowCallers),
                MenuItem::action("Show Hover", ShowHover),
                MenuItem::separator(),
                MenuItem::action("Next Change", NextChange),
                MenuItem::action("Previous Change", PreviousChange),
                MenuItem::action("Next Problem", NextProblem),
                MenuItem::action("Previous Problem", PreviousProblem),
                MenuItem::action("Next Result", NextResult),
                MenuItem::action("Previous Result", PreviousResult),
                MenuItem::submenu(menu(
                    "In a Diff",
                    vec![
                        MenuItem::action("Next File", NextFile),
                        MenuItem::action("Previous File", PreviousFile),
                        MenuItem::action("Filter Files", FilterFiles),
                        MenuItem::separator(),
                        MenuItem::action("Next Comment", NextComment),
                        MenuItem::action("Previous Comment", PreviousComment),
                        MenuItem::action("Next Commit", NextCommit),
                        MenuItem::action("Previous Commit", PreviousCommit),
                        MenuItem::separator(),
                        MenuItem::action("Changed Declarations...", ChangedDeclarations),
                        MenuItem::action("Next Changed Declaration", NextDeclaration),
                        MenuItem::action("Previous Changed Declaration", PreviousDeclaration),
                        MenuItem::action("Other End of Moved Code", FollowMove),
                    ],
                )),
                MenuItem::separator(),
                MenuItem::action("Open in Code", OpenInCode),
                MenuItem::action("Open in GitHub", OpenInGitHub),
                MenuItem::action("Copy GitHub Link", CopyGitHubLink),
                MenuItem::action("Pull Request of Line", PullOfLine),
                MenuItem::action("Blame Before Line's Commit", BlameBefore),
                MenuItem::action("History...", ShowHistory),
            ],
        ),
        menu(
            "Review",
            vec![
                MenuItem::action("Pull Requests", ListPulls),
                MenuItem::action("Next Review", NextReview),
                MenuItem::action("Issues", ListIssues),
                MenuItem::action("Action Runs", ListRuns),
                MenuItem::separator(),
                MenuItem::action("New Pull Request...", NewPull),
                MenuItem::action("New Issue...", NewIssue),
                MenuItem::separator(),
                MenuItem::action("Show Changes", ShowChanges),
                MenuItem::action("Changes Since Reviewed", ChangesSinceReviewed),
                MenuItem::action("Compare With...", CompareWith),
                MenuItem::action("Mark Work Tree Reviewed", MarkReviewed),
                MenuItem::action("Run Tests", RunTests),
                MenuItem::action("Run Test Here", RunTestHere),
                MenuItem::action("Run Failed Tests Again", RunFailedTests),
                MenuItem::separator(),
                MenuItem::action("Mark File Viewed", ToggleViewed),
                MenuItem::action("Mark File Viewed and Go to Next", MarkViewedAndNext),
                MenuItem::action("Mark Change Read or Unread", MarkChangeRead),
                MenuItem::action("Mark Generated Files Viewed", MarkGeneratedViewed),
                MenuItem::action("Mark Listed Files Viewed", MarkListedViewed),
                MenuItem::separator(),
                MenuItem::action("Sign In to GitHub...", SignIn),
                MenuItem::action("Sign Out of GitHub...", SignOut),
            ],
        ),
        menu(
            "Pull Request",
            vec![
                MenuItem::action("Show Conversation", ShowConversation),
                MenuItem::action("Show Threads", ShowThreads),
                MenuItem::action("Only Threads Waiting for You", ToggleWaitingThreads),
                MenuItem::action("Refresh", RefreshPull),
                MenuItem::separator(),
                MenuItem::action("Comment on Lines", NewComment),
                MenuItem::action("Suggest a Change", SuggestChange),
                MenuItem::action("Reply to Thread", ReplyToThread),
                MenuItem::action("Resolve or Unresolve Thread", ResolveThread),
                MenuItem::action("Resolve Outdated Threads", ResolveOutdatedThreads),
                MenuItem::separator(),
                MenuItem::action("Finish Review...", FinishReview),
                MenuItem::action("Approve...", ApprovePull),
                MenuItem::action("Approve and Merge...", ApproveAndMerge),
                MenuItem::action("Merge or Close Pull Request...", MergePull),
                MenuItem::separator(),
                MenuItem::action("Commits...", PullCommits),
                MenuItem::action("Next in the Stack", PullAbove),
                MenuItem::action("Previous in the Stack", PullBelow),
                MenuItem::separator(),
                MenuItem::action("Check Out Pull Request", CheckOutPull),
                MenuItem::action("Check Out in a New Folder", CheckOutPullBeside),
                MenuItem::action("Start or Stop Its Language Server", TogglePullServer),
            ],
        ),
        menu(
            "Agent",
            vec![
                MenuItem::action("Start Agent Here", StartAgent),
                MenuItem::action("Message the Agent", MessageAgent),
                MenuItem::action("Dismiss Question", DismissQuestion),
                MenuItem::separator(),
                MenuItem::action("Next Tour Step", NextStep),
                MenuItem::action("Previous Tour Step", PreviousStep),
                MenuItem::separator(),
                MenuItem::action("Next Finding", NextFinding),
                MenuItem::action("Previous Finding", PreviousFinding),
                MenuItem::action("Accept Finding", AcceptFinding),
                MenuItem::action("Dismiss Finding", DismissFinding),
                MenuItem::separator(),
                MenuItem::action("Next Activity", NextActivity),
                MenuItem::action("Previous Activity", PreviousActivity),
                MenuItem::action("Go to the Agent's Move", GoToAgent),
            ],
        ),
        menu(
            "Git",
            vec![
                MenuItem::action("Stage or Unstage Lines", ToggleStaged),
                MenuItem::action("Stage or Unstage File", ToggleFileStaged),
                MenuItem::action("Discard Lines...", DiscardLines),
                MenuItem::action("Discard File...", DiscardFile),
                MenuItem::action("Put Back Discarded", PutBackDiscarded),
                MenuItem::action("Write Commit Message", WriteCommit),
                MenuItem::action("Undo Last Commit", UndoCommit),
                MenuItem::separator(),
                MenuItem::action("Fetch", FetchBranch),
                MenuItem::action("Pull", PullBranch),
                MenuItem::action("Push", PushBranch),
                MenuItem::action("Push with Force...", ForcePush),
                MenuItem::action("Push Stack...", PushStack),
                MenuItem::separator(),
                MenuItem::action("Switch Branch...", SwitchBranch),
                MenuItem::action("New Branch...", NewBranch),
                MenuItem::action("Rename Branch...", RenameBranch),
                MenuItem::action("Delete Branch...", DeleteBranch),
                MenuItem::action("Merge Branch...", MergeBranch),
                MenuItem::action("Rebase onto Branch...", RebaseBranch),
                MenuItem::action("Interactive Rebase...", InteractiveRebase),
                MenuItem::action("Commit Graph", ShowGraph),
                MenuItem::separator(),
                MenuItem::action("Stash Changes...", StashChanges),
                MenuItem::action("Stashes...", ListStashes),
            ],
        ),
        menu(
            "Conflicts",
            vec![
                MenuItem::action("Show Conflicts", ShowConflicts),
                MenuItem::separator(),
                MenuItem::action("Magic Wand", MagicWand),
                MenuItem::action("Next Conflict", NextConflict),
                MenuItem::action("Previous Conflict", PreviousConflict),
                MenuItem::action("Next Conflict, Settled Too", NextAnyConflict),
                MenuItem::action("Previous Conflict, Settled Too", PreviousAnyConflict),
                MenuItem::action("Undo Choice", UndoChoice),
                MenuItem::action("Show Base", ToggleBase),
                MenuItem::separator(),
                MenuItem::action("Take Ours", AcceptOurs),
                MenuItem::action("Take Theirs", AcceptTheirs),
                MenuItem::action("Take Ours, then Theirs", AcceptOursThenTheirs),
                MenuItem::action("Take Theirs, then Ours", AcceptTheirsThenOurs),
                MenuItem::action("Take Base", AcceptBase),
                MenuItem::action("Edit Result", EditResult),
                MenuItem::action("Edit Whole Result", EditWholeResult),
                MenuItem::action("Find in Columns", FindInConflicts),
                MenuItem::action("Reopen", Reopen),
                MenuItem::action("Mark Resolved", MarkResolved),
                MenuItem::separator(),
                MenuItem::action("Continue", ContinueOperation),
                MenuItem::action("Skip", SkipOperation),
                MenuItem::action("Abort", AbortOperation),
                MenuItem::action("Take the Stash Back Out", TakeStashOut),
            ],
        ),
        menu(
            "Window",
            vec![
                MenuItem::action("Next Tab", NextTab),
                MenuItem::action("Previous Tab", PreviousTab),
                MenuItem::separator(),
                MenuItem::action("Split Right", SplitRight),
                MenuItem::action("Split Down", SplitDown),
                MenuItem::action("Next Pane", NextPane),
                MenuItem::action("Previous Pane", PreviousPane),
                MenuItem::action("Move Tab to Next Pane", MoveTabToNextPane),
                MenuItem::action("Move Tab to Previous Pane", MoveTabToPreviousPane),
            ],
        ),
        menu(
            "Help",
            vec![
                MenuItem::action("Documentation", OpenDocs),
                MenuItem::action("Key Bindings", OpenKeyBindings),
                MenuItem::action("Report an Issue", ReportIssue),
                MenuItem::separator(),
                MenuItem::action("Check for Updates...", CheckForUpdates),
            ],
        ),
    ]
}

/// How many recent folders File > Open Recent lists.
pub const RECENT_IN_MENU: usize = 10;

/// The documentation, which Help > Documentation opens.
pub const DOCS_URL: &str = "https://jaemk.github.io/detente/guide/";

/// The issue tracker, which Help > Report an Issue opens.
pub const ISSUES_URL: &str = "https://github.com/jaemk/detente/issues";

/// Initializes GPUI Kit and registers key bindings, the menus, and app-wide actions.
pub fn init(cx: &mut App) {
    gpui::init(cx);
    markdown::color_by_paragraph();
    busy::init(cx);
    cx.set_global(vim::Shared::default());
    // Notifications are sent under this name.
    cx.set_app_identity("detente", "detente");
    cx.bind_keys(key_bindings());
    cx.set_menus(menus(cx));
    cx.on_action(|_: &OpenDocs, cx| cx.open_url(DOCS_URL));
    cx.on_action(|_: &OpenKeyBindings, cx| cx.open_url(&format!("{DOCS_URL}keys.html")));
    cx.on_action(|copy: &CopyText, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.text.clone()))
    });
    cx.on_action(
        |_: &OpenSettings, cx| match detente_core::settings::path() {
            Some(path) => match detente_core::settings::start_file(&path) {
                Ok(()) => cx.open_with_system(&path),
                Err(error) => instance::tell_in_front(format!("{}: {error}", path.display()), cx),
            },
            None => {
                let why = "no settings file: neither XDG_CONFIG_HOME nor HOME is set";
                instance::tell_in_front(why.into(), cx)
            }
        },
    );
    cx.on_action(|_: &ReportIssue, cx| cx.open_url(ISSUES_URL));
    cx.on_action(|reveal: &RevealInFileManager, cx| cx.reveal_path(&reveal.path));
    cx.on_action(|_: &Quit, cx| guard::quit(cx));
    cx.on_action(|_: &ZoomIn, cx| settings::zoom(Some(1), cx));
    cx.on_action(|_: &ZoomOut, cx| settings::zoom(Some(-1), cx));
    cx.on_action(|_: &ResetZoom, cx| settings::zoom(None, cx));
    cx.on_action(|_: &NewWindow, cx| {
        cx.spawn(async move |cx| {
            if let Err(error) = instance::new_window(cx).await {
                log::error!("{error}");
            }
        })
        .detach();
    });
    // A workspace window handles these; with none focused (the macOS menu bar), they open in a
    // new one.
    cx.on_action(|open: &OpenPath, cx| open_elsewhere(open.path.clone(), cx));
    cx.on_action(|_: &OpenFile, cx| choose_elsewhere(false, cx));
    cx.on_action(|_: &OpenFolder, cx| choose_elsewhere(true, cx));
    cx.on_action(|_: &OpenLink, cx| {
        cx.spawn(async move |cx| match instance::new_window(cx).await {
            Ok(window) => {
                let workspace = window.workspace.clone();
                let _ = window.handle.update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.ask_for_link(window, cx))
                });
            }
            Err(error) => log::error!("{error}"),
        })
        .detach();
    });
    // A key press in a workspace window is the user using it (WORKSP-7).
    cx.observe_keystrokes(|event, window, cx| {
        let handle = window.window_handle();
        let workspace = cx.try_global::<instance::Instance>().and_then(|instance| {
            let window = instance.windows.iter().find(|w| w.handle == handle)?;
            Some(window.workspace.clone())
        });
        if let Some(workspace) = workspace {
            let keys = &event.keystroke;
            let wrote = keys.key_char.is_some()
                && !(keys.modifiers.control || keys.modifiers.platform)
                && chrome::in_text(window)
                && !vim::commands(window);
            workspace.update(cx, |ws, _| ws.pressed(wrote));
        }
    })
    .detach();
}

/// Asks for a file, or a folder when `folder`, then opens it as [`open_elsewhere`] does.
fn choose_elsewhere(folder: bool, cx: &mut App) {
    let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: !folder,
        directories: folder,
        multiple: false,
        prompt: Some("Open".into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = chosen.await
            && let Some(path) = paths.into_iter().next()
        {
            cx.update(|cx| open_elsewhere(path, cx));
        }
    })
    .detach();
}

/// Opens `path` as `detente PATH` does, outside a workspace window: its conflicts in a
/// conflict tab of a new workspace window, else in a new workspace window, which says what
/// stops it.
fn open_elsewhere(path: std::path::PathBuf, cx: &mut App) {
    let finding = start::finding(path, cx);
    cx.spawn(async move |cx| {
        let start = match finding.await {
            conflicts @ Start::Conflicts(..) => {
                if let Err(error) = cx.update(|cx| conflicts.open(cx)).await {
                    log::error!("could not open a window: {error:#}");
                }
                return;
            }
            start => start,
        };
        let window = match instance::new_window(cx).await {
            Ok(window) => window,
            Err(error) => return log::error!("{error}"),
        };
        let shown = window.handle.update(cx, |_, w, cx| {
            window
                .workspace
                .update(cx, |ws, cx| ws.open_start(start, w, cx))
        });
        if let Err(error) = shown {
            log::error!("{error:#}");
        }
    })
    .detach();
}

/// Opens a window titled `title` with the view `build` makes. The window opens on a later
/// turn of the app's loop: the task gives it once it has.
pub fn open_window<V: Render>(
    title: &str,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Task<anyhow::Result<(AnyWindowHandle, Entity<V>)>> {
    let size = size(px(1400.0), px(860.0));
    let options = WindowOptions {
        window_bounds: Some(layout::window_bounds(size, cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(title.to_owned())),
            ..Default::default()
        }),
        app_id: Some("detente".into()),
        ..Default::default()
    };
    gpui::open_window(options, cx, |window, cx| {
        settings::apply_theme(Some(window), cx);
        window
            .observe_window_appearance(|window, cx| settings::apply_theme(Some(window), cx))
            .detach();
        cx.new(|cx| {
            cx.observe_window_bounds(window, |_, window, cx| layout::bounds_changed(window, cx))
                .detach();
            build(window, cx)
        })
    })
}

/// Reads the settings file, and again whenever it changes.
fn watch_settings(cx: &mut App) {
    if let Some(path) = detente_core::settings::path() {
        settings::watch(path, cx);
    }
}

/// What to show for the repository containing `dir`: its unmerged files, or a message.
pub fn load(dir: &Path) -> Result<(Session, Repo), String> {
    let repo = Repo::discover(dir).map_err(|e| e.to_string())?;
    let session = Session::load(&repo).map_err(|e| e.to_string())?;
    if session.files.is_empty() && session.other.is_empty() {
        return Err(format!("no unmerged files in {}", repo.root().display()));
    }
    Ok((session, repo))
}

/// Starts serving the user's socket (ARCH-6), unless another app already does.
#[cfg(unix)]
fn serve_socket(cx: &mut App) -> anyhow::Result<bool> {
    use detente_core::ipc;

    let path = ipc::socket_path()?;
    match ipc::bind(&path)? {
        ipc::Bound::Server(server) => {
            instance::serve(server, cx);
            Ok(true)
        }
        ipc::Bound::Running => Ok(false),
    }
}

#[cfg(not(unix))]
fn serve_socket(_cx: &mut App) -> anyhow::Result<bool> {
    Ok(false)
}

/// Has panics written to the crash log (`detente_core::crash`).
fn crash_log() {
    if let Some(log) = detente_core::crash::path() {
        detente_core::crash::install(log);
    }
}

fn application() -> gpui::Application {
    logger::init();
    let application = gpui::application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    let application = match x11_environment() {
        Some(environment) => {
            application.with_windowing(gpui::WindowingRequest::Windowed(environment))
        }
        None => application,
    };
    application
}

/// The graphical session without its Wayland compositor, when the settings choose the X server
/// over it (`Settings::uses_x11`, WORKSP-7).
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn x11_environment() -> Option<gpui::GraphicalEnvironment> {
    let mut environment = gpui::GraphicalEnvironment::detect();
    let is_set = |value: &Option<std::ffi::OsString>| value.as_ref().is_some_and(|v| !v.is_empty());
    let wayland = is_set(&environment.wayland_display);
    if !wayland {
        return None;
    }
    let settings = detente_core::settings::path()
        .and_then(|path| detente_core::settings::Settings::load(&path).ok())
        .unwrap_or_default();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !settings.uses_x11(wayland, is_set(&environment.x11_display), &desktop) {
        return None;
    }
    environment.wayland_display = None;
    Some(environment)
}

/// Sets up what every start of the app has, before it serves the socket: tests set up what they
/// need of it. The first window says `warning`.
fn ready(warning: Option<String>, cx: &mut App) {
    detente_core::ui_thread::claim();
    init(cx);
    instance::say_first(warning, cx);
    watch_settings(cx);
    lsp::init(cx);
    hidden::init(cx);
    cx.set_global(links::StandIns(detente_core::stand_in::dir()));
    start::init_recent(cx);
    layout::init(cx);
    restore::init(cx);
    bookmarks::init(cx);
    crash_log();
    cx.set_global(diff::PullCopies(detente_core::saved::path()));
    requests::init(cx);
    let pictures = detente_core::pictures::Pictures::default();
    web_pictures::init(move |url| pictures.read(url), cx);
    avatars::init(
        detente_core::avatars::Avatars::new(detente_core::avatars::dir()),
        cx,
    );
    if let Some(file) = detente_core::recent::window_path() {
        instance::continue_window_ids(file, cx);
    }
    account::init(cx);
    update::watch(cx);
    news::watch(cx);
    // macOS has dialogs of its own.
    if cfg!(not(target_os = "macos")) {
        prompts::init(cx);
    }
}

/// Runs the app with no window until a client opens one and the last window closes. Exits at
/// once when another app already serves the socket. The first window says `warning`.
pub fn serve(warning: Option<String>) -> anyhow::Result<()> {
    let failed = std::rc::Rc::new(std::cell::RefCell::new(None));
    let report = failed.clone();
    application().run(move |cx| {
        ready(warning, cx);
        match serve_socket(cx) {
            Ok(true) => {
                unsent::init(cx);
                outbox::init(cx);
            }
            Ok(false) => cx.quit(),
            Err(error) => {
                *report.borrow_mut() = Some(error);
                cx.quit();
            }
        }
    });
    match failed.borrow_mut().take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// What `detente PATH` opens: what a link is to, else for the repository containing `path` (a
/// directory, or a file to show): conflicts show in their view; without any, the repository opens as a workspace
/// showing its current state. A session that can't be read is said, not passed over.
pub enum Start {
    Conflicts(Session, Repo),
    Workspace(Repo, Option<std::path::PathBuf>),
    /// What a link is to (WORKSP-17), in the window in front: looked for first in the folder it
    /// was asked for in.
    Link {
        link: String,
        from: Option<std::path::PathBuf>,
    },
    /// The welcome page (WORKSP-14), with why the path asked for could not be opened.
    Welcome(Option<String>),
}

impl Start {
    /// [`Start::for_path`], or the welcome page without a path.
    pub fn new(path: Option<&Path>) -> Self {
        path.map_or(Start::Welcome(None), Start::for_path)
    }

    /// The same, asked for in the folder `dir`.
    pub fn asked_in(mut self, dir: Option<std::path::PathBuf>) -> Self {
        if let Start::Link { from, .. } = &mut self {
            *from = dir;
        }
        self
    }

    pub fn for_path(path: &Path) -> Self {
        if let Some(link) = path
            .to_str()
            .filter(|path| detente_core::links::is_url(path))
        {
            return Start::Link {
                link: link.to_owned(),
                from: None,
            };
        }
        let (dir, file) = match path.parent() {
            Some(parent) if path.is_file() => (parent, Some(path)),
            _ => (path, None),
        };
        // `Path::parent` of a bare file name is empty.
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        match Repo::discover(dir) {
            Err(_) if Repo::is_outside(dir) => Start::Welcome(Some(format!(
                "{} is not in a git repository",
                start::home_relative(path)
            ))),
            Err(error) => Start::Welcome(Some(error.to_string())),
            Ok(repo) => match Session::load(&repo) {
                Err(error) => Start::Welcome(Some(error.to_string())),
                Ok(session) if session.files.is_empty() && session.other.is_empty() => {
                    let file = file.and_then(|file| start::within(&repo, file));
                    Start::Workspace(repo, file)
                }
                Ok(session) => Start::Conflicts(session, repo),
            },
        }
    }

    /// Opens its window.
    pub fn open(self, cx: &mut App) -> Task<anyhow::Result<()>> {
        match self {
            Start::Conflicts(session, repo) => {
                start::record_recent(repo.root(), cx);
                let opening = conflicts::open(session, Some(repo), cx);
                cx.spawn(async move |_| opening.await.map(drop))
            }
            Start::Workspace(repo, file) => {
                let opening = start::open_window(repo, file, cx);
                cx.spawn(async move |_| opening.await.map_err(anyhow::Error::msg))
            }
            Start::Link { link, from } => cx.spawn(async move |cx| {
                (links::open_url(link, from, cx).await).map_err(anyhow::Error::msg)
            }),
            Start::Welcome(notice) => cx.spawn(async move |cx| {
                let target = (instance::new_window(cx).await).map_err(anyhow::Error::msg)?;
                cx.update(|cx| {
                    target.workspace.update(cx, |ws, cx| {
                        ws.notice = notice;
                        cx.notify();
                    })
                });
                Ok(())
            }),
        }
    }
}

/// Runs the app on the repository containing `path` (a directory, or a file to show) until its
/// window is closed; without a path, on the welcome page. The first window says `warning`.
pub fn run(path: Option<&Path>, warning: Option<String>) {
    let start = Start::new(path).asked_in(std::env::current_dir().ok());
    let application = application();
    // Links to the app (`detente://`), which macOS hands to the one that runs.
    let (link, links) = async_channel::unbounded();
    application.on_open_urls(move |urls| drop(link.try_send(urls)));
    application.run(move |cx| {
        ready(warning, cx);
        match serve_socket(cx) {
            Ok(true) => {
                unsent::init(cx);
                outbox::init(cx);
            }
            // Another app keeps what is written in its windows there.
            Ok(false) => {}
            Err(error) => log::error!("not serving the socket: {error:#}"),
        }
        let opening = start.open(cx);
        cx.spawn(async move |cx| {
            let opened = opening.await;
            cx.update(|cx| match opened {
                Ok(()) => cx.activate(true),
                Err(error) => {
                    log::error!("could not open a window: {error:#}");
                    cx.quit();
                }
            });
            // After its window is there for them to open in.
            while let Ok(urls) = links.recv().await {
                cx.update(|cx| links::open_all(urls, cx));
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::component::highlighter::LanguageRegistry;

    #[test]
    fn full_commit_ids_are_shortened() {
        let oid = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(short_rev(oid), "0123456");
        assert_eq!(short_rev(&format!("{oid}^")), "0123456^");
        assert_eq!(short_rev(&"a".repeat(64)), "aaaaaaa");
        assert_eq!(short_rev("main"), "main");
        assert_eq!(short_rev("HEAD~2"), "HEAD~2");
        assert_eq!(short_rev("refs/remotes/origin/fix/x"), "origin/fix/x");
        assert_eq!(short_rev("abc1234"), "abc1234");
    }

    #[test]
    fn every_file_type_has_a_grammar() {
        let registry = LanguageRegistry::singleton();
        let names = [
            "a.rs",
            "a.py",
            "a.pyi",
            "a.js",
            "a.ts",
            "a.tsx",
            "a.go",
            "a.c",
            "a.cpp",
            "a.hh",
            "a.hxx",
            "a.cs",
            "a.java",
            "a.kt",
            "a.scala",
            "a.swift",
            "a.rb",
            "a.php",
            "a.lua",
            "a.zig",
            "a.ex",
            "a.sql",
            "a.graphql",
            "a.proto",
            "a.mk",
            "a.cmake",
            "a.patch",
            "a.sh",
            "a.zsh",
            "a.json",
            "a.jsonc",
            "a.toml",
            "a.yaml",
            "a.md",
            "a.htm",
            "a.css",
            "a.sbt",
            "a.gemspec",
            "a.ipynb",
            "Cargo.lock",
            "flake.lock",
            "Makefile",
            "CMakeLists.txt",
            "Gemfile",
        ];
        for name in names {
            let language = language_for(Path::new(name), "").unwrap();
            assert!(
                registry.language(language).is_some(),
                "no grammar for {language} ({name})"
            );
            assert_ne!(
                language_name(Some(language)),
                "Plain Text",
                "no name for {language}"
            );
        }
        assert_eq!(
            language_name(language_for(Path::new("a.txt"), "")),
            "Plain Text"
        );
    }
}
