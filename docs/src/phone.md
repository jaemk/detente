# On a phone

<https://detente.kominick.com> is a site for reviewing pull requests on a phone: your lists, a pull request's conversation, checks, and files, comments and suggestions on lines, reviews, and merging. It is separate from the app: it does not reach your work tree or an agent.

It signs in with the same GitHub App as `detente auth login` ([GitHub token](github-token.md)), so the repositories the app is installed on are the ones it writes to. The site keeps no data; its [About page](https://detente.kominick.com/about) says what the browser stores and how to take its access away.

A pull request's page there is `https://detente.kominick.com/pr/OWNER/NAME/N`. "Copy Phone Link" in the menu of a pull request's tab copies it; `[web] url` in the [settings](settings.md) names another site, or none.
