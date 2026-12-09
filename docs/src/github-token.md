# GitHub token

Pull request commands (`detente review`, `open_pr`, and the review actions) read and write GitHub with a token. Only `github.com` is supported.

The `[github]` table of the [settings file](settings.md) picks where the token comes from:

```toml
[github]
token = "auto"            # or "gh", "env", "keychain"
token_env = "GITHUB_TOKEN"
```

| `token` | Source |
|---------|--------|
| `auto` (default) | `gh auth token`, else the variable `token_env` names, else the keychain |
| `gh` | `gh auth token` only |
| `env` | the variable `token_env` names only |
| `keychain` | the system keychain only |

With a single source, the error names what is missing, for example `no GitHub token in GITHUB_TOKEN`.

## Storing a personal access token

```sh
detente auth set-token     # hidden prompt, or read from standard input
detente auth clear-token   # remove it from the keychain
detente auth status        # where the token comes from; exits 1 when there is none
```

```sh
printf '%s\n' "$TOKEN" | detente auth set-token
```

The token is kept in the platform's keychain: Keychain Services on macOS, the Credential Manager on Windows, and the Secret Service (GNOME Keyring, KWallet) on Linux. It is under the service `detente` and the user `github.com`.

Under `auto`, `gh auth token` and the environment come first, so a stored token is used only when neither has one. Set `token = "keychain"` to use the stored one always. `set-token` says so when the setting is not `keychain`.

`detente auth status` never prints the token.

## Permissions

The token needs to read and write pull requests, for reviews, comments, and viewed marks. Committing a suggestion to the head branch also needs write access to the repository's contents.
