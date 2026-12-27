//! The app's socket path (ARCH-6): the setting `socket`, and a socket the command may not
//! reach, as in a sandbox.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use assert_cmd::Command;
use detente_core::command::{Command as Cmd, Outcome};
use detente_core::ipc::{self, Bound};

/// A stand-in app on `socket` that opens files in window 5.
fn app(socket: &Path) {
    let Ok(Bound::Server(server)) = ipc::bind(socket) else {
        panic!("bind {}", socket.display());
    };
    std::thread::spawn(move || {
        server.serve(|request| match request.command {
            Cmd::SessionWindow { .. } => Ok(Outcome::Session { window: None }),
            Cmd::Open { .. } => Ok(Outcome::Opened {
                window: 5,
                view: 1,
                highlight: None,
                held: false,
                edits: Default::default(),
            }),
            _ => Err("unsupported".into()),
        })
    });
}

/// `detente ARGS` with `home` as the home directory, the settings file `config` there, and no
/// socket from the environment.
fn detente(home: &Path, config: &str, args: &[&str]) -> Command {
    std::fs::write(home.join("config.toml"), config).unwrap();
    let mut command = Command::cargo_bin("detente").unwrap();
    command
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("DETENTE_CONFIG", home.join("config.toml"))
        .env("XDG_RUNTIME_DIR", home.join("runtime"))
        .env_remove(ipc::SOCKET_ENV)
        .env_remove("DETENTE_SESSION");
    command
}

fn stderr(command: &mut Command, code: i32) -> String {
    let out = command.assert().code(code).get_output().stderr.clone();
    String::from_utf8(out).unwrap()
}

#[test]
fn the_setting_fixes_the_socket_for_the_app_and_the_commands() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let config = "socket = \"~/.detente/detente.sock\"\n";
    let socket = home.join(".detente/detente.sock");

    let out = detente(home, config, &["config", "socket"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("{}\n", socket.display())
    );
    let mode = std::fs::metadata(home.join(".detente"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o777,
        0o700,
        "its directory is made private to the user"
    );

    app(&socket);
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(git.success());
    detente(home, config, &["agent", "open", r#"{"path":"a.rs"}"#])
        .assert()
        .success();

    std::fs::create_dir(home.join("runtime")).unwrap();
    let unset = detente(home, "", &["config", "socket"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(
        String::from_utf8(unset).unwrap(),
        format!("{}\n", home.join("runtime/detente/detente.sock").display()),
        "without the setting, the default place"
    );
}

#[test]
fn a_socket_setting_that_cannot_be_used_is_named() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();

    let relative = stderr(
        &mut detente(home, "socket = \"detente.sock\"\n", &["config", "socket"]),
        2,
    );
    assert!(
        relative.contains(
            "socket: `detente.sock` is not a file path that is absolute or starts with ~/"
        ),
        "{relative}"
    );

    let shared = home.join("shared");
    std::fs::create_dir(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = format!("socket = \"{}/detente.sock\"\n", shared.display());
    let open = stderr(&mut detente(home, &config, &["config", "socket"]), 2);
    assert!(
        open.contains("is not a directory private to this user; give the setting `socket` a directory of its own"),
        "{open}"
    );
}

#[test]
fn a_socket_the_command_may_not_reach_names_the_sandbox_settings() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let config = "socket = \"~/.detente/detente.sock\"\n";
    let socket = home.join(".detente/detente.sock");
    detente(home, config, &["config", "socket"])
        .assert()
        .success();
    app(&socket);
    // A sandbox's refusal, as connecting to a socket without write permission gives.
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        return; // Running as root, which permissions do not stop.
    }

    for args in [
        ["agent", "open", r#"{"path":"a.rs"}"#],
        ["agent", "end", "{}"],
    ] {
        let error = stderr(&mut detente(home, config, &args), 1);
        assert!(
            error.contains(&format!(
                "not allowed to connect to the app's socket {}",
                socket.display()
            )) && error.contains("sandbox.network.allowUnixSockets")
                && error.contains("sandbox.network.allowAllUnixSockets"),
            "{args:?}: {error}"
        );
    }
    let wait = stderr(
        &mut detente(home, config, &["wait", "question", "1", "--window", "5"]),
        2,
    );
    assert!(wait.contains("allowUnixSockets"), "{wait}");
}
