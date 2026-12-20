# GitHub token

Pull request commands (`detente review`, `open_pr`, and the review actions) read and write GitHub with a token. Only `github.com` is supported. An ssh remote may name it by a `Host` alias from `~/.ssh/config`, e.g. `git@github-work:OWNER/NAME.git`.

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
| `keychain` | the system keychain only |

With a single source, the error names what is missing, for example `no GitHub token in GITHUB_TOKEN`.

## Proxies

Requests to GitHub use the proxy `HTTPS_PROXY` or `ALL_PROXY` names, except for hosts in `NO_PROXY`. Certificates are checked against the system's trust store, so a proxy that re-signs TLS works when its certificate authority is installed there. On Linux, `SSL_CERT_FILE` names another bundle.

## Storing a personal access token

```sh
detente auth set-token     # hidden prompt, or read from standard input
detente auth clear-token   # remove it from the keychain
detente auth status        # where it comes from and whose it is; exits 1 when none or refused
```

```sh
printf '%s\n' "$TOKEN" | detente auth set-token
```

The token is kept in the platform's keychain: Keychain Services on macOS, the Credential Manager on Windows, and the Secret Service (GNOME Keyring, KWallet) on Linux. It is under the service `detente` and the user `github.com`.

Under `auto`, a stored token is used before `gh auth token` and the environment. `set-token` says so when the setting names another source.

`detente auth status` never prints the token. It asks GitHub whose the token is, and exits 1 when GitHub refuses it; not reaching GitHub is not a failure. `--offline` does not ask.

## Permissions

The token needs to read and write pull requests, for reviews, comments, and viewed marks. Committing a suggestion to the head branch also needs write access to the repository's contents. Reading a check's log also needs read access to Actions, and running failed checks again write access to them.
