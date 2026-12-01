# Pull Request Review *(planned)*

Reviewing GitHub pull requests (ARCH-3), built for very large ones (ARCH-5).

## REVIEW-1 Opening a pull request

By number in the current repository, by URL, or from a list: review requested from me, mine,
and recently viewed. `detente review 1234` opens one from the CLI.

## REVIEW-2 Overview

The pull request's description (rendered Markdown), state, checks, reviewers, and labels, beside
a timeline of events oldest first: commits, force-pushes (with a link to the range diff),
reviews, top-level comments, review requests, label and state changes. Top-level comments can be
replied to from the timeline.

## REVIEW-3 Files

A tree of changed files with additions/deletions, a viewed checkbox synced with GitHub's viewed
state, and filters: unviewed only, by extension, by path. Generated, vendored, and lock files
(by `.gitattributes` `linguist-generated` and common names) are collapsed by default.
Progress (files and lines viewed) is shown.

## REVIEW-4 Diff view

Each file's diff, split or unified, with syntax highlighting and expandable context. Review
threads show inline at their lines, with replies, resolve/unresolve, and outdated threads
marked. Selecting a line or range adds a comment; a comment can include a suggested change.

## REVIEW-5 Conversation panel

While reading code, a side panel lists the top-level comments and reviews, newest first, and
can be collapsed. Selecting a review thread there jumps to its line.

## REVIEW-6 Pending review

New comments go into a pending review until submitted as Comment, Approve, or Request changes
with a summary. Single comments can also be posted immediately.

## REVIEW-7 Incremental review

Diffs can be limited to one commit, a commit range, or the changes since my last review
(across force-pushes, by comparing the reviewed head to the current head).

## REVIEW-8 Code navigation

Diffs support NAVIGA-1 to NAVIGA-7 within the PR's head and base revisions (NAVIGA-8), without
checking the branch out. A Checkout action checks out the PR branch (GITOPS-4) for running it.
