# Web app

<https://detente.kominick.com> reviews GitHub pull requests in a browser, with nothing to install. It is made for a phone and also lays itself out for a wide screen. It is separate from the desktop app: it does not reach your work tree or an agent.

![A pull request on a phone: its state and description, and a comment being written on a line of its diff](images/web.png)

## What it does

- **Lists**: the pull requests asking for your review, your own, and those of a repository or a search. Issues, repositories, and accounts too.
- **Pull requests**: the description, checks, commits, conversation, and every file's diff in one scroll. The buttons at the bottom go on and back through the open threads and the files.
- **Reviews**: comment on lines and files, suggest changes, reply to and resolve threads, mark files viewed, and approve or request changes. After a push it can show only what changed since your last review, and it can show one commit at a time.
- **Merging**: update the branch, merge, squash, or rebase, now or once the checks pass. A stack of pull requests is shown in order and merged together.
- **Actions**: a run's jobs and logs, running them again or cancelling them, and approving a deployment that waits for you.
- **Issues**: read, write, label, assign, and close them.
- **Code**: a repository's files, their history and blame, its branches, and its releases.

## Signing in

There are two ways, both offered on the first page:

- **With the GitHub App** (as `detente auth login` does, see [GitHub token](github-token.md)): it reads what your account can read, and writes only in the repositories the app is installed on. The site leads to the installation where one is missing.
- **With OAuth**: it reads and writes in every repository your account can, with nothing to install, and shows your notifications, which GitHub does not give to apps.

The site keeps no data. Your sign in is an encrypted cookie in your browser. Its [About page](https://detente.kominick.com/about) says what the browser stores and how to take the access away.

## Links

An address at GitHub works there with `github.com` replaced by `detente.kominick.com`, for a repository, its files, commits, comparisons, pull requests, and issues. The site's own addresses are:

| Page | Address |
| --- | --- |
| Pull request | `/pr/OWNER/NAME/N` |
| Pull requests of a repository | `/pr/OWNER/NAME` |
| Issue | `/issue/OWNER/NAME/N` |
| Actions run | `/run/OWNER/NAME/ID` |
| Repository and its files | `/code/OWNER/NAME`, `/code/OWNER/NAME?ref=BRANCH&path=PATH#L12` |
| Its issues, runs, releases, commits, branches | `/issues/OWNER/NAME`, `/runs/...`, `/releases/...`, `/commits/...`, `/branches/...` |

From the desktop app, "Copy Web App Link" in the menu of a pull request's tab copies its address. `detente link --to web URL...` prints the one for a GitHub link, and `links = "web"` under `[agent]` in the [settings](settings.md) has agents give these in place of GitHub's. `[web] url` names another site, or none.

## On the home screen

"Add to Home Screen" in the phone's browser opens it like an app. On Android, a GitHub link shared to it opens there.
