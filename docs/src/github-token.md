# GitHub token

Pull request commands (`detente review`, `open_pr`, and the review actions) read and write GitHub with a token, on `github.com` and on the [GitHub Enterprise hosts](#github-enterprise) the settings list. An ssh remote may name a host by a `Host` alias from `~/.ssh/config`, e.g. `git@github-work:OWNER/NAME.git`.

When `gh` is signed in, there is nothing to do: its token is used. Without it, or to use a token that reaches only the repositories you choose, sign in through detente's GitHub App:

```sh
detente auth login
```

It opens github.com/login/device in the browser with a code to enter there, then keeps the token in the keychain (as [a stored token](#storing-a-personal-access-token) is), where it renews itself: GitHub's tokens of the app last 8 hours, and a refresh token gets the next. The app reads and writes only the repositories it is installed on, so install it on the ones to review: when it is installed nowhere, `login` opens its install page and waits until it is. From then on it is used in place of `gh`'s; `detente auth logout` goes back. On a [GitHub Enterprise host](#github-enterprise), `--client-id` names an app there that allows the device flow.

The `[github]` table of the [settings file](settings.md) picks where the token comes from:

```toml
[github]
token = "auto"            # or "gh", "env", "keychain"
token_env = "GITHUB_TOKEN"
```

| `token` | Source |
|---------|--------|
| `auto` (default) | the keychain, else `gh auth token`, else the variable `token_env` names |
| `gh` | `gh auth token` only |
| `env` | the variable `token_env` names only |
| `keychain` | the system keychain only (`detente auth login` or `set-token`) |

With a single source, the error names what is missing, for example `no GitHub token in GITHUB_TOKEN`.

## Signing in from the window

Review > Sign In to GitHub... does what `detente auth login` does for github.com: it shows the code, opens GitHub, and waits, then offers the page to install the app on when it is installed nowhere. An error for want of a token has a button that opens it. A token stored before, personal ones included, is replaced. When the settings take the token from `gh` or a variable, it says so and does not start.

The list of pull requests shows the login github.com is asked as, and its tooltip where the token comes from. The settings tab (GitHub) shows both, with Sign Out..., which removes the token from the keychain, as does Review > Sign Out of GitHub....

Where the GitHub App is not installed, nothing can be posted and a private repository cannot be read. The error then has Install the GitHub App..., and Use gh's Token, which sets `token = "gh"`, or when `gh` is not signed in, Use Another Token..., which opens the section below.

A permission added to the app after it was installed works only once it is accepted there. Until then the login in the list of pull requests is in the warning color, and the settings tab (GitHub) and a refused action have Accept Permissions on NAME..., which opens the installation's page on GitHub. `detente auth status` lists them too.

## Where the app cannot be installed

An organization may not allow the app. Only an owner installs it there; GitHub's install page sends them a request when you are not one. Without it, use one of these, which act as you, in every repository you can use:

- `gh`'s token: `gh auth login`, then in the settings tab (GitHub) set Token from to gh, or in the settings file `token = "gh"`.
- A [personal access token](#storing-a-personal-access-token): `detente auth set-token` stores it in place of the app's. A classic one needs the `repo` scope, a fine-grained one the [permissions](#permissions) below.

The token is used for every repository on github.com, not only that organization's. An organization that uses SAML single sign-on has to have the token authorized for it (on GitHub: Settings, Developer settings, Personal access tokens, Configure SSO), and one that restricts personal access tokens may have to approve it.

## GitHub Enterprise

Each host has a table in the settings file:

```toml
[github.hosts."ghe.example.com"]
token = "auto"            # or "gh", "env", "keychain"
token_env = "GHE_TOKEN"   # no variable unless set
```

```sh
gh auth login --hostname ghe.example.com             # or:
detente auth set-token --host ghe.example.com
detente auth status --host ghe.example.com
```

A repository whose remote is on the host uses it, as do `HOST/OWNER/NAME#N` and the URL of one of its pull requests. Each token is sent to its own host only: a host without a table gets nothing. Data residency hosts (`*.ghe.com`) are not supported.

## Proxies

Requests to GitHub use the proxy `HTTPS_PROXY` or `ALL_PROXY` names, except for hosts in `NO_PROXY`. Certificates are checked against the system's trust store, so a proxy that re-signs TLS works when its certificate authority is installed there. On Linux, `SSL_CERT_FILE` names another bundle.

## Storing a personal access token

```sh
detente auth set-token     # hidden prompt, or read from standard input
detente auth clear-token   # or logout: remove it from the keychain
detente auth status        # where it comes from and whose it is; exits 1 when none or refused
```

```sh
printf '%s\n' "$TOKEN" | detente auth set-token
```

The token is kept in the platform's keychain: Keychain Services on macOS, and the Secret Service (GNOME Keyring, KWallet) on Linux. It is under the service `detente` and, as the user, the host's name.

Under `auto`, a stored token is used before `gh auth token` and the environment. `set-token` says so when the setting names another source.

`detente auth status` never prints the token. It asks GitHub whose the token is, and exits 1 when GitHub refuses it; not reaching GitHub is not a failure. `--offline` does not ask.

## Permissions

The token needs to read and write pull requests, for reviews, comments, and viewed marks. Committing a suggestion to the head branch also needs write access to the repository's contents. Reading a check's log also needs read access to Actions, and running checks again, cancelling a run, or letting one start needs write access to them. Approving a deployment needs write access to Deployments.

GitHub does not let a fine-grained personal access token read checks. With one, a pull request says so in place of its checks, and the lists show none. The GitHub App, `gh`'s token, and a classic one read them.
