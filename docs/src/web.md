# Web app

<https://detente.sh> reviews GitHub pull requests in a phone's browser, with nothing to install. It works on a wide screen too. It is separate from the desktop app: it does not reach your work tree or an agent.

![A pull request on a phone: its state and description, and a comment being written on a line of its diff](images/web.png)

## Review on a phone

1. Choose a pull request from the first page's lists: waiting for your review, your own, or reviewed. The box there opens a link or `OWNER/NAME#N`, and searches for anything else.
2. Read down the page: the description, checks, and conversation, then every file's diff.
3. Tap a line and Comment to write on it. Tap a second line first to take those between them.
4. At the end of a file, mark it viewed. The buttons at the bottom go to the next open thread, the next file not viewed, and the review box.
5. Approve or request changes in the review box, and merge.

After a push it can show only what changed since your last review, and it can show one commit at a time.

## What else it has

- **Merging**: update the branch, merge, squash, or rebase, at once or when the checks pass. A stack of pull requests is shown in order and merged together.
- **Suggestions, threads, and pending reviews**, as in the desktop app.
- **Actions**: a run's jobs and logs, running them again or cancelling them, approving a deployment that waits for you, and starting a workflow by hand.
- **Issues**: read, write, label, assign, and close them, and make a branch for one.
- **Files by owner**: the files of a pull request can be narrowed to those of one owner in `CODEOWNERS`.
- **Saved replies**: the replies you saved on GitHub are in the menu over a comment box, when you signed in with OAuth.
- **Commits**: what a commit changed, and comments on it.
- **Code**: a repository's files, their history and blame, its branches, and its releases. A file of a branch can be edited there.

## Signing in

There are two ways, both offered on the first page:

- **With the GitHub App** (as [`detente auth login`](github-token.md#signing-in-with-the-github-app) does): it reads what your account can read, and writes only in the repositories the app is installed on. The web app leads to the installation where one is missing.
- **With OAuth**: it reads and writes in every repository your account can, with nothing to install, and shows your notifications, which GitHub does not give to apps.

The web app keeps no data. Your sign in is an encrypted cookie in your browser. Its [About page](https://detente.sh/about) says what the browser stores and how to take the access away.

## Links

Replace `github.com` by `detente.sh` in an address to open the page there, for a repository, its files, commits, comparisons, pull requests, and issues. Its own addresses are:

| Page | Address |
| --- | --- |
| Pull request | `/pr/OWNER/NAME/N` |
| Pull requests of a repository | `/pr/OWNER/NAME` |
| Issue | `/issue/OWNER/NAME/N` |
| Actions run | `/run/OWNER/NAME/ID` |
| Repository and its files | `/code/OWNER/NAME`, `/code/OWNER/NAME?ref=BRANCH&path=PATH#L12` |
| Commit | `/commit/OWNER/NAME/SHA` |
| Comparison | `/compare/OWNER/NAME/A...B` |
| Its issues, runs, releases, commits, branches | `/issues/OWNER/NAME`, `/runs/...`, `/releases/...`, `/commits/...`, `/branches/...` |

From the desktop app, "Copy Web App Link" in the menu of a pull request's tab copies its address. `detente link --to web URL...` prints the one for a GitHub link, and `links = "web"` under `[agent]` in the [settings](settings.md) has agents give these in place of GitHub's. `[web] url` names another address, or none.

## On the home screen

"Add to Home Screen" in the phone's browser opens it like an app. On Android, a GitHub link shared to it opens there.
