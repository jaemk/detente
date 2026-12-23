//! `scripts/install.sh`, which runs on users' machines, against stub `uname`, `curl`, and `gh`
//! placed first on `PATH`.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;

use tempfile::TempDir;

/// Serializes writing a stub executable against forking a child. A child
/// forked while another test thread holds a stub open for writing inherits that
/// fd until it execs, and exec'ing the stub in that window fails with ETXTBSY,
/// so the shell would skip the stub and run the real command.
static EXEC_LOCK: Mutex<()> = Mutex::new(());

fn exec_lock() -> std::sync::MutexGuard<'static, ()> {
    EXEC_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// `Command::output` with the fork taken under [`EXEC_LOCK`].
fn output(cmd: &mut Command) -> Output {
    let child = {
        let _guard = exec_lock();
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn")
    };
    child.wait_with_output().expect("wait")
}

fn write_exec(path: &Path, content: &str) {
    let _guard = exec_lock();
    std::fs::write(path, content).expect("write stub");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("make stub executable");
}

/// The SHA-256 of `path` in hex, from `sha256sum` or, on macOS, `shasum`.
fn sha256(path: &Path) -> String {
    let out = output(Command::new("shasum").args(["-a", "256"]).arg(path));
    let out = if out.status.success() {
        out
    } else {
        output(Command::new("sha256sum").arg(path))
    };
    assert!(out.status.success(), "{}", stderr(&out));
    stdout(&out).split_whitespace().next().unwrap().to_owned()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A `detente` that starts and says `mark`.
fn starts(mark: &str) -> String {
    format!("#!/bin/sh\necho {mark}\n")
}

/// Stub `uname`, `curl`, and `gh` in `bin/`, the release assets the stub `curl` serves in
/// `assets/`, and a log of the URLs it was asked for.
struct Install {
    dir: TempDir,
}

impl Install {
    fn new(os: &str, arch: &str) -> Install {
        let fx = Install {
            dir: TempDir::new().unwrap(),
        };
        for d in ["bin", "assets"] {
            std::fs::create_dir_all(fx.path(d)).unwrap();
        }
        write_exec(
            &fx.path("bin/uname"),
            &format!("#!/bin/sh\ncase \"$1\" in\n-s) echo {os} ;;\n-m) echo {arch} ;;\nesac\n"),
        );
        // Serves assets/<basename> (or the latest-release JSON), else exits
        // 22 like `curl -f` on a 404.
        write_exec(
            &fx.path("bin/curl"),
            &format!(
                r#"#!/bin/sh
url=""; dest=""; prev=""
for a in "$@"; do
  [ "$prev" = "-o" ] && dest="$a"
  case "$a" in https://*) url="$a" ;; esac
  prev="$a"
done
printf '%s\n' "$url" >> "{dir}/urls.log"
case "$url" in
*/releases/latest) echo '{{"url": "x", "tag_name": "v9.9.9"}}' > "$dest" ;;
*) f="{dir}/assets/${{url##*/}}"; [ -f "$f" ] || exit 22; cp "$f" "$dest" ;;
esac
"#,
                dir = fx.dir.path().display()
            ),
        );
        write_exec(&fx.path("bin/gh"), "#!/bin/sh\nexit 1\n");
        fx
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    /// Publishes an archive holding a `detente` that is `script`, listed in SHA256SUMS.
    fn publish(&self, target: &str, script: &str) -> String {
        let name = format!("detente-9.9.9-{target}.tar.gz");
        std::fs::write(self.path("detente"), script).unwrap();
        let out = output(
            Command::new("tar")
                .arg("-czf")
                .arg(self.path("assets").join(&name))
                .arg("-C")
                .arg(self.dir.path())
                .arg("detente"),
        );
        assert!(out.status.success(), "{}", stderr(&out));
        self.sums(&sha256(&self.path("assets").join(&name)), &name);
        name
    }

    fn sums(&self, digest: &str, name: &str) {
        std::fs::write(
            self.path("assets/SHA256SUMS"),
            format!("{digest}  {name}\n"),
        )
        .unwrap();
    }

    /// Puts a `detente` that says `old` where the script installs.
    fn installed_before(&self) {
        std::fs::create_dir_all(self.path("install")).unwrap();
        write_exec(&self.path("install/detente"), &starts("old"));
    }

    fn run(&self, env: &[(&str, &str)]) -> Output {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/install.sh");
        let path = std::env::var("PATH").unwrap_or_default();
        let mut cmd = Command::new("sh");
        cmd.arg(script)
            .env("PATH", format!("{}:{path}", self.path("bin").display()))
            .env("DETENTE_INSTALL_DIR", self.path("install"))
            .env_remove("DETENTE_VERSION");
        for (k, v) in env {
            cmd.env(k, v);
        }
        output(&mut cmd)
    }

    /// Runs the script, which must fail with `message` and leave what was installed.
    fn refuses(&self, env: &[(&str, &str)], message: &str) {
        let out = self.run(env);
        assert!(!out.status.success(), "{}", stdout(&out));
        assert!(stderr(&out).contains(message), "{}", stderr(&out));
        assert_eq!(read(&self.path("install/detente")), starts("old"));
        assert_eq!(std::fs::read_dir(self.path("install")).unwrap().count(), 1);
    }

    fn urls(&self) -> String {
        std::fs::read_to_string(self.path("urls.log")).unwrap_or_default()
    }
}

#[test]
fn installs_the_platforms_binary_of_the_latest_release() {
    for (os, arch, target) in [
        ("Linux", "x86_64", "x86_64-unknown-linux-gnu"),
        ("Linux", "aarch64", "aarch64-unknown-linux-gnu"),
        ("Darwin", "arm64", "aarch64-apple-darwin"),
        ("Darwin", "x86_64", "x86_64-apple-darwin"),
    ] {
        let fx = Install::new(os, arch);
        let name = fx.publish(target, &starts("new"));
        let out = fx.run(&[]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(stdout(&out).contains("installed detente 9.9.9 to "));
        assert!(stdout(&out).contains("to your PATH"), "{}", stdout(&out));
        let installed = fx.path("install/detente");
        assert_eq!(read(&installed), starts("new"));
        let mode = std::fs::metadata(&installed).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert!(fx.urls().ends_with(&format!("/v9.9.9/{name}\n")));
    }
}

/// The release workflow builds an archive for every platform the script installs on.
#[test]
fn the_release_builds_what_the_script_downloads() {
    let workflow =
        read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/release.yml"));
    for arch in ["x86_64", "aarch64"] {
        for os in ["unknown-linux-gnu", "apple-darwin"] {
            assert!(workflow.contains(&format!("- target: {arch}-{os}\n")));
        }
    }
}

#[test]
fn a_named_version_is_installed_without_asking_for_the_latest() {
    for version in ["9.9.9", "v9.9.9"] {
        let fx = Install::new("Linux", "x86_64");
        fx.publish("x86_64-unknown-linux-gnu", &starts("new"));
        let out = fx.run(&[("DETENTE_VERSION", version)]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(!fx.urls().contains("releases/latest"), "{}", fx.urls());
        assert!(!fx.urls().contains("/vv"), "{}", fx.urls());
    }
}

#[test]
fn a_version_that_is_not_one_is_refused_before_any_request() {
    for version in ["../1.0.0", "1.0.0/x", "1.0.0?x", "-1", "v"] {
        let fx = Install::new("Linux", "x86_64");
        fx.installed_before();
        fx.refuses(&[("DETENTE_VERSION", version)], "invalid version");
        assert_eq!(fx.urls(), "");
    }
}

#[test]
fn a_bad_or_missing_checksum_is_refused() {
    let fx = Install::new("Linux", "x86_64");
    let name = fx.publish("x86_64-unknown-linux-gnu", &starts("new"));
    fx.installed_before();
    fx.sums(&"0".repeat(64), &name);
    fx.refuses(&[], &format!("checksum mismatch for {name}"));
    fx.sums(&"0".repeat(64), "another.tar.gz");
    fx.refuses(&[], &format!("SHA256SUMS has no entry for {name}"));
}

#[test]
fn a_failed_download_is_an_error() {
    let fx = Install::new("Linux", "x86_64");
    fx.installed_before();
    fx.refuses(&[], "download failed: ");
    let name = fx.publish("x86_64-unknown-linux-gnu", &starts("new"));
    std::fs::remove_file(fx.path("assets").join(&name)).unwrap();
    fx.refuses(&[], &format!("/v9.9.9/{name}"));
}

/// E.g. where the system's glibc is too old. The one there keeps working.
#[test]
fn a_binary_that_does_not_start_is_not_installed() {
    for (os, target, hint) in [
        ("Linux", "x86_64-unknown-linux-gnu", true),
        ("Darwin", "x86_64-apple-darwin", false),
    ] {
        let fx = Install::new(os, "x86_64");
        fx.publish(target, "#!/bin/sh\necho no GLIBC_2.39 >&2\nexit 1\n");
        fx.installed_before();
        fx.refuses(&[], "does not start here, so it was not installed");
        let said = stderr(&fx.run(&[]));
        assert!(said.contains("no GLIBC_2.39"), "{said}");
        assert_eq!(said.contains("install.html#linux-libraries"), hint);
    }
}

#[test]
fn a_symlink_is_replaced_without_writing_its_target() {
    let fx = Install::new("Linux", "x86_64");
    fx.publish("x86_64-unknown-linux-gnu", &starts("new"));
    std::fs::create_dir_all(fx.path("install")).unwrap();
    std::fs::write(fx.path("other"), "keep").unwrap();
    std::os::unix::fs::symlink(fx.path("other"), fx.path("install/detente")).unwrap();
    let out = fx.run(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(read(&fx.path("other")), "keep");
    assert_eq!(read(&fx.path("install/detente")), starts("new"));
}

#[test]
fn a_directory_in_its_place_is_refused() {
    let fx = Install::new("Linux", "x86_64");
    fx.publish("x86_64-unknown-linux-gnu", &starts("new"));
    std::fs::create_dir_all(fx.path("install/detente")).unwrap();
    let out = fx.run(&[]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("is a directory; refusing to install"));
}

#[test]
fn an_unsupported_platform_is_refused_before_any_request() {
    for (os, arch, message) in [
        ("Plan9", "x86_64", "unsupported OS: Plan9"),
        ("Linux", "riscv64", "unsupported architecture: riscv64"),
    ] {
        let fx = Install::new(os, arch);
        fx.installed_before();
        fx.refuses(&[], message);
        assert_eq!(fx.urls(), "");
    }
}
