//! `detente auth` (ARCH-3) with the settings file in a temporary directory. The keychain is not
//! used: test machines have none.

use assert_cmd::Command;
use predicates::str::contains;

/// `detente auth ARGS` with the settings file `config` and no `gh` on the path.
fn auth(dir: &tempfile::TempDir, config: &str, args: &[&str]) -> Command {
    let path = dir.path().join("config.toml");
    std::fs::write(&path, config).unwrap();
    let mut cmd = Command::cargo_bin("detente").unwrap();
    cmd.arg("auth")
        .args(args)
        .env("DETENTE_CONFIG", &path)
        .env("PATH", dir.path())
        .env_remove("GITHUB_TOKEN")
        // No Secret Service to reach, so a token stored on this machine is not found.
        .env("DBUS_SESSION_BUS_ADDRESS", dir.path().join("no-bus"));
    cmd
}

#[test]
fn status_names_where_the_token_comes_from() {
    let dir = tempfile::tempdir().unwrap();
    let env = "[github]\ntoken = \"env\"\ntoken_env = \"DETENTE_TEST_PAT\"\n";
    auth(&dir, env, &["status", "--offline"])
        .env("DETENTE_TEST_PAT", "secret")
        .assert()
        .success()
        .stdout("the GitHub token comes from DETENTE_TEST_PAT\n");
    auth(&dir, env, &["status", "--offline"])
        .assert()
        .code(1)
        .stderr("no GitHub token in DETENTE_TEST_PAT\n");
    auth(&dir, "[github]\ntoken = \"gh\"\n", &["status", "--offline"])
        .env("GITHUB_TOKEN", "secret")
        .assert()
        .code(1)
        .stderr("no GitHub token from `gh auth token`: run `gh auth login`\n");
    auth(&dir, "", &["status", "--offline"])
        .env("GITHUB_TOKEN", "secret")
        .assert()
        .success()
        .stdout("the GitHub token comes from GITHUB_TOKEN\n");
    auth(
        &dir,
        "[github]\ntoken = \"file\"\n",
        &["status", "--offline"],
    )
    .assert()
    .code(2)
    .stderr(contains("config.toml"));
}

#[test]
fn a_broken_settings_file_is_said_before_reaching_github() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["remote", "add", "origin", "https://github.com/o/n.git"]);
    let config = dir.path().join("config.toml");
    // It names the environment as the source, but does not parse.
    std::fs::write(&config, "[github]\ntoken = \"env\"\ntoken_env = 5\n").unwrap();
    Command::cargo_bin("detente")
        .unwrap()
        .arg("issues")
        .current_dir(&repo)
        .env("DETENTE_CONFIG", &config)
        .env("DBUS_SESSION_BUS_ADDRESS", dir.path().join("no-bus"))
        .assert()
        .code(2)
        .stderr(contains("the settings cannot be read"));
}

#[test]
fn a_github_that_takes_long_is_said_to_be_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status();
    assert!(init.unwrap().success());
    // It takes the connection, and never answers.
    let github = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("detente"))
        .args(["review", "o/n#12"])
        .current_dir(&dir)
        .env("DETENTE_CONFIG", dir.path().join("config.toml"))
        .env("GITHUB_TOKEN", "secret")
        .env(
            "ALL_PROXY",
            format!("http://{}", github.local_addr().unwrap()),
        )
        .env_remove("NO_PROXY")
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = String::new();
    let mut stderr = std::io::BufReader::new(child.stderr.take().unwrap());
    std::io::BufRead::read_line(&mut stderr, &mut said).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(said, "reading pull request o/n#12 from GitHub...\n");
}

#[test]
fn a_host_s_token_is_read_from_its_own_table() {
    let dir = tempfile::tempdir().unwrap();
    let config =
        "[github.hosts.\"ghe.example.com\"]\ntoken = \"env\"\ntoken_env = \"DETENTE_GHE\"\n";
    let status = ["status", "--host", "ghe.example.com"];
    auth(&dir, config, &[&status[..], &["--offline"]].concat())
        .env("DETENTE_GHE", "secret")
        .assert()
        .success()
        .stdout("the GitHub token for ghe.example.com comes from DETENTE_GHE\n");
    auth(&dir, config, &status)
        .env("GITHUB_TOKEN", "secret")
        .assert()
        .code(1)
        .stderr("no GitHub token in DETENTE_GHE\n");
    auth(&dir, "", &status)
        .env("GITHUB_TOKEN", "secret")
        .assert()
        .code(1)
        .stderr("ghe.example.com is not in [github.hosts] in the settings\n");
}

#[test]
fn a_repository_on_a_listed_host_takes_that_host_s_token() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["remote", "add", "origin", "git@ghe.example.com:o/n.git"]);
    let config = dir.path().join("config.toml");
    let issues = |settings: &str| {
        std::fs::write(&config, settings).unwrap();
        let mut cmd = Command::cargo_bin("detente").unwrap();
        cmd.arg("issues")
            .current_dir(&repo)
            .env("DETENTE_CONFIG", &config)
            .env("GITHUB_TOKEN", "github.com's")
            .env_remove("DETENTE_GHE")
            .env("DBUS_SESSION_BUS_ADDRESS", dir.path().join("no-bus"));
        cmd.assert().code(2)
    };
    issues("[github.hosts.\"ghe.example.com\"]\ntoken = \"env\"\ntoken_env = \"DETENTE_GHE\"\n")
        .stderr("error: no GitHub token in DETENTE_GHE\n");
    // A host the settings do not list is not GitHub's.
    issues("").stderr(contains("has no github.com remote"));
}

#[test]
fn an_empty_token_is_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    auth(&dir, "", &["set-token"])
        .write_stdin("\n")
        .assert()
        .code(2)
        .stderr("error: no token given\n");
}

#[test]
fn signing_in_to_another_host_needs_its_app() {
    let dir = tempfile::tempdir().unwrap();
    let hosts = "[github.hosts.\"ghe.example.com\"]\ntoken = \"keychain\"\n";
    let out = auth(&dir, hosts, &["login", "--host", "ghe.example.com"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("ghe.example.com needs --client-id"), "{said}");
}

/// No Secret Service here, as with a locked keychain: found before a code is asked for.
#[cfg(target_os = "linux")]
#[test]
fn signing_in_stops_first_when_the_keychain_cannot_be_used() {
    let dir = tempfile::tempdir().unwrap();
    let out = auth(&dir, "", &["login"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("unlock the keychain"), "{said}");
    assert!(!said.contains("enter the code"), "{said}");
}

#[test]
fn logout_is_clear_token() {
    let dir = tempfile::tempdir().unwrap();
    let cleared = auth(&dir, "", &["clear-token"]).output().unwrap();
    let out = auth(&dir, "", &["logout"]).output().unwrap();
    assert_ne!(out.status.code(), None);
    assert_eq!(out.status.code(), cleared.status.code());
    assert_eq!(out.stdout, cleared.stdout);
    assert_eq!(out.stderr, cleared.stderr);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!said.contains("unrecognized subcommand"), "{said}");
}
