# GitHub token

detente reads and writes GitHub with a token. There are three ways to give it one:

| Way | Reaches | Do |
|-----|---------|----|
| The `gh` CLI | every repository you can use | nothing, when `gh` is signed in |
| detente's GitHub App | the repositories the app is installed on | `detente auth login`, or Sign In to GitHub... in the Review menu |
| A [personal access token](#storing-a-personal-access-token) | what the token allows | `detente auth set-token` |

## Signing in with the GitHub App

```sh
detente auth login
```

It opens github.com/login/device in the browser with a code to enter there, and keeps the token in the system's keychain, where it renews itself. Install the app on the repositories to review: when it is installed nowhere, `login` opens its install page and waits until it is. The token is then used in place of `gh`'s, until `detente auth logout`.

Review > Sign In to GitHub... does the same in the window, for github.com. Either replaces a token stored before, also a personal one. When the settings take the token from `gh` or a variable, the window says so and does not start.

The list of pull requests shows the login GitHub is asked as, and its tooltip where the token comes from. The settings tab (GitHub) shows both, with Sign Out....

Where the GitHub App is not installed, nothing can be posted and a private repository cannot be read. The error then has Install the GitHub App..., and Use gh's Token, which sets `token = "gh"`, or when `gh` is not signed in, Use Another Token..., which opens the section below.

A permission added to the app after it was installed works only once it is accepted there. Until then the login in the list of pull requests is in the warning color, and the settings tab (GitHub) and a refused action have Accept Permissions on NAME..., which opens the installation's page on GitHub. `detente auth status` lists them too.

## Which token is used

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

`detente auth status` prints which one is in effect. With a single source, the error names what is missing, for example `no GitHub token in GITHUB_TOKEN`.

## Where the app cannot be installed

An organization may not allow the app. Only an owner installs it there; GitHub's install page sends them a request when you are not one. Without it, use one of these, which act as you, in every repository you can use:

- `gh`'s token: `gh auth login`, then in the settings tab (GitHub) set Token from to gh, or in the settings file `token = "gh"`.
- A [personal access token](#storing-a-personal-access-token): `detente auth set-token` stores it in place of the app's. See the [permissions](#permissions) it needs.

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

`detente auth login --host ghe.example.com --client-id ID` signs in with an app there that allows the device flow.

A repository whose remote is on the host uses it, as do `HOST/OWNER/NAME#N` and the URL of one of its pull requests. Each token is sent to its own host only: a host without a table gets nothing. Data residency hosts (`*.ghe.com`) are not supported. An ssh remote may name a host by a `Host` alias from `~/.ssh/config`, e.g. `git@github-work:OWNER/NAME.git`.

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

| To | A fine-grained token needs |
|----|----------------------------|
| review, comment, and mark files viewed | Pull requests: read and write |
| merge, or commit a suggestion | Contents: read and write |
| write issues | Issues: read and write |
| read a check's log | Actions: read |
| start a workflow, run checks again, cancel a run, or let one start | Actions: read and write |
| approve a deployment | Deployments: read and write |
| see what a pull request was deployed to | Deployments: read |

A classic token needs the `repo` scope. With `read:org` too, the teams asked to review are shown. With `read:user`, the replies you saved on GitHub are offered in comment boxes. To add it to `gh`'s token:

```sh
gh auth refresh -h github.com -s read:user
```

GitHub does not let a fine-grained personal access token read checks. With one, a pull request says so in place of its checks, and the lists show none. The GitHub App, `gh`'s token, and a classic one read them.
