//! Signing in through detente's GitHub App with the device flow, and keeping its token in the
//! keychain, renewed with its refresh token when it expires (ARCH-3).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// The client id of detente's GitHub App, for github.com.
pub const CLIENT_ID: &str = "Iv23liaFMCZOWDHLgPUH";

/// The name of detente's GitHub App in its URL, github.com/apps/detente-app.
pub const SLUG: &str = "detente-app";

/// Where the app `slug` is installed on repositories of `host`.
pub fn install_url(host: &str, slug: &str) -> String {
    site(host, &format!("/apps/{slug}/installations/new"))
}

/// A token is renewed this long before it expires.
const EARLY_SECS: i64 = 120;

/// A GitHub App's user token, as the keychain keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppToken {
    pub token: String,
    /// When the token expires, in unix seconds; `None` when it does not.
    pub expires: Option<i64>,
    pub refresh: Option<String>,
    /// The app the token is of, which renews it.
    pub client_id: String,
}

impl AppToken {
    /// The token kept as `stored`, when it is one: else a personal access token is.
    pub fn parse(stored: &str) -> Option<AppToken> {
        stored
            .trim_start()
            .starts_with('{')
            .then(|| serde_json::from_str(stored).ok())
            .flatten()
    }

    pub fn to_stored(&self) -> String {
        let text = |t: &Option<String>| t.as_ref().map_or(Value::Null, |t| t.as_str().into());
        let fields = serde_json::json!({
            "token": self.token, "expires": self.expires, "refresh": text(&self.refresh),
            "client_id": self.client_id,
        });
        fields.to_string()
    }

    /// Whether the token is to be renewed at `now`.
    pub fn due(&self, now: i64) -> bool {
        self.expires.is_some_and(|at| at - now <= EARLY_SECS)
    }
}

/// What to show to sign in: open `uri` and type `user_code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub device_code: String,
    pub user_code: String,
    pub uri: String,
    /// How long to wait between asks.
    pub interval: Duration,
    /// How long the code works.
    pub expires_in: Duration,
}

/// What GitHub says of a code not yet answered.
#[derive(Debug, PartialEq, Eq)]
pub enum Polled {
    /// Not yet answered.
    Waiting,
    /// Asked too often: wait 5 more seconds each time.
    SlowDown,
    Done(AppToken),
}

/// `path` on `host`'s site, where its sign in is.
fn site(host: &str, path: &str) -> String {
    format!("https://{}{path}", host.to_ascii_lowercase())
}

/// How an error starts when GitHub was not reached, which may pass.
const UNREACHED: &str = "could not reach GitHub";

fn post(host: &str, path: &str, form: &[(&str, &str)]) -> Result<Value, String> {
    crate::ui_thread::waits("a request to GitHub");
    let mut response = crate::github::agent()
        .post(site(host, path))
        .header("Accept", "application/json")
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .send_form(form.iter().copied())
        .map_err(|e| format!("{UNREACHED}: {e}"))?;
    let status = response.status();
    response
        .body_mut()
        .read_json()
        .map_err(|e| format!("GitHub answered {status} with no JSON: {e}"))
}

/// Starts signing in to `host` with the app `client_id`.
pub fn start(host: &str, client_id: &str) -> Result<Code, String> {
    code_of(post(
        host,
        "/login/device/code",
        &[("client_id", client_id)],
    )?)
}

fn code_of(answer: Value) -> Result<Code, String> {
    if let Some(error) = answer["error"].as_str() {
        return Err(match error {
            "device_flow_disabled" => "the GitHub App does not allow the device flow".into(),
            _ => described(&answer, error),
        });
    }
    let text = |key: &str| answer[key].as_str().map(str::to_owned);
    let secs = |key: &str, or| Duration::from_secs(answer[key].as_u64().unwrap_or(or));
    match (
        text("device_code"),
        text("user_code"),
        text("verification_uri"),
    ) {
        (Some(device_code), Some(user_code), Some(uri)) => Ok(Code {
            device_code,
            user_code,
            uri,
            interval: secs("interval", 5),
            expires_in: secs("expires_in", 900),
        }),
        _ => Err("GitHub's answer to signing in was not understood".into()),
    }
}

/// Asks whether the code was answered.
pub fn poll(host: &str, client_id: &str, code: &Code, now: i64) -> Result<Polled, String> {
    let grant = "urn:ietf:params:oauth:grant-type:device_code";
    let form = [
        ("client_id", client_id),
        ("device_code", code.device_code.as_str()),
        ("grant_type", grant),
    ];
    polled(
        post(host, "/login/oauth/access_token", &form)?,
        client_id,
        now,
    )
}

/// How the asks for a code are paced, and what each answer means: one that fails as GitHub
/// could not be reached is tried again, the code still being good.
pub struct Asking {
    /// How long to wait before the next ask.
    pub wait: Duration,
    unreached: Option<String>,
}

impl Asking {
    pub fn new(interval: Duration) -> Asking {
        Asking {
            wait: interval,
            unreached: None,
        }
    }

    /// Takes an ask's answer: the token or why there will be none, or `None` to ask again.
    pub fn answered(&mut self, answer: Result<Polled, String>) -> Option<Result<AppToken, String>> {
        match answer {
            Ok(Polled::Waiting) => self.unreached = None,
            Ok(Polled::SlowDown) => self.wait += Duration::from_secs(5),
            Ok(Polled::Done(token)) => return Some(Ok(token)),
            Err(error) if error.starts_with(UNREACHED) => self.unreached = Some(error),
            Err(error) => return Some(Err(error)),
        }
        None
    }

    /// Why the sign in ended with the code's time up.
    pub fn expired(self) -> String {
        let why = self.unreached.map_or(String::new(), |e| format!(" ({e})"));
        format!("the code expired{why}: run `detente auth login` again")
    }
}

/// Waits for the sign in begun with a code: asks with `poll` after each `sleep`, until it
/// is done, GitHub refuses it, or `expired` says the code no longer works.
pub fn wait(
    interval: Duration,
    mut poll: impl FnMut() -> Result<Polled, String>,
    mut sleep: impl FnMut(Duration),
    mut expired: impl FnMut() -> bool,
) -> Result<AppToken, String> {
    let mut asking = Asking::new(interval);
    loop {
        if expired() {
            return Err(asking.expired());
        }
        sleep(asking.wait);
        if let Some(ended) = asking.answered(poll()) {
            return ended;
        }
    }
}

fn polled(answer: Value, client_id: &str, now: i64) -> Result<Polled, String> {
    match answer["error"].as_str() {
        Some("authorization_pending") => Ok(Polled::Waiting),
        Some("slow_down") => Ok(Polled::SlowDown),
        Some("expired_token") => Err("the code expired: run `detente auth login` again".into()),
        Some("access_denied") => Err("signing in was cancelled".into()),
        _ => granted(answer, client_id, now).map(Polled::Done),
    }
}

/// Renews `old` with its refresh token. Device flow tokens are renewed without the app's secret.
pub fn renew(host: &str, old: &AppToken, now: i64) -> Result<AppToken, String> {
    let Some(refresh) = &old.refresh else {
        return Err(expired(host));
    };
    let form = [
        ("client_id", old.client_id.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
    ];
    let answer = post(host, "/login/oauth/access_token", &form)?;
    match answer["error"].as_str() {
        Some("bad_refresh_token") => Err(expired(host)),
        _ => granted(answer, &old.client_id, now),
    }
}

fn expired(host: &str) -> String {
    let named = match host.eq_ignore_ascii_case(crate::github::GITHUB) {
        true => String::new(),
        false => format!(" --host {host}"),
    };
    format!("the GitHub sign in expired: run `detente auth login{named}`")
}

fn granted(answer: Value, client_id: &str, now: i64) -> Result<AppToken, String> {
    if let Some(error) = answer["error"].as_str() {
        return Err(described(&answer, error));
    }
    let Some(token) = answer["access_token"].as_str() else {
        return Err("GitHub's answer to signing in was not understood".into());
    };
    Ok(AppToken {
        token: token.to_owned(),
        expires: answer["expires_in"].as_i64().map(|secs| now + secs),
        refresh: answer["refresh_token"].as_str().map(str::to_owned),
        client_id: client_id.to_owned(),
    })
}

fn described(answer: &Value, error: &str) -> String {
    let said = answer["error_description"].as_str().unwrap_or(error);
    format!("GitHub refused signing in: {said}")
}

/// The unix time.
pub fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs() as i64)
}

/// A token renewed in this process that could not be kept, by the refresh token it was
/// renewed with: what is still stored has that one, which GitHub no longer takes.
static UNSTORED: std::sync::Mutex<Option<(String, AppToken)>> = std::sync::Mutex::new(None);

/// The token of `stored` to use at `now`: renewed with `renew` and kept with `store` when due.
/// A refresh token works once, so only one renews at a time: threads wait for each other, and
/// processes hold `lock` (a lock file) meanwhile; one finding another has renewed it (`again`
/// reads what is stored now) uses that, also when its own renewal is refused, as another
/// program's without the lock may have won. A renewed token that cannot be kept is still
/// used, by this process until it ends.
pub fn usable<L>(
    stored: AppToken,
    now: i64,
    lock: impl FnOnce() -> L,
    again: impl Fn() -> Result<Option<String>, String>,
    renew: impl FnOnce(&AppToken) -> Result<AppToken, String>,
    store: impl FnOnce(&AppToken) -> Result<(), String>,
) -> Result<String, String> {
    if !stored.due(now) {
        return Ok(stored.token);
    }
    static RENEWING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = RENEWING.lock().unwrap_or_else(|e| e.into_inner());
    let _held = lock();
    let read = || Ok::<_, String>(again()?.as_deref().and_then(AppToken::parse));
    let mut current = read()?.unwrap_or(stored);
    let mut unstored = UNSTORED.lock().unwrap_or_else(|e| e.into_inner());
    let mut remembered = false;
    if let Some((spent, renewed)) = unstored.as_ref()
        && current.refresh.as_ref() == Some(spent)
    {
        current = renewed.clone();
        remembered = true;
    }
    if !current.due(now) {
        return Ok(current.token);
    }
    let renewed = match renew(&current) {
        Ok(renewed) => renewed,
        Err(error) => {
            // Another program may have renewed it since it was read.
            return match read() {
                Ok(Some(theirs)) if theirs.token != current.token && !theirs.due(now) => {
                    Ok(theirs.token)
                }
                _ => Err(error),
            };
        }
    };
    match store(&renewed) {
        Ok(()) if remembered => *unstored = None,
        Ok(()) => {}
        Err(error) => {
            eprintln!("detente: the renewed GitHub sign in could not be kept: {error}");
            // What is stored names the refresh token read from it, also when this one was
            // renewed from a token remembered here.
            let spent = match (remembered, unstored.take()) {
                (true, Some((spent, _))) => Some(spent),
                _ => current.refresh,
            };
            *unstored = spent.map(|spent| (spent, renewed.clone()));
        }
    }
    Ok(renewed.token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn token(expires: Option<i64>, refresh: Option<&str>) -> AppToken {
        AppToken {
            token: "t1".into(),
            expires,
            refresh: refresh.map(str::to_owned),
            client_id: "Iv1".into(),
        }
    }

    #[test]
    fn stored_app_tokens_are_told_from_personal_ones() {
        let app = token(Some(10), Some("r1"));
        assert_eq!(AppToken::parse(&app.to_stored()), Some(app));
        assert_eq!(AppToken::parse("ghp_abc"), None);
        assert_eq!(AppToken::parse("{not json"), None);
    }

    #[test]
    fn codes_and_answers_are_read() {
        let code = code_of(json!({
            "device_code": "d", "user_code": "ABCD-1234", "verification_uri": "https://github.com/login/device",
            "interval": 7, "expires_in": 600,
        }));
        let code = code.unwrap();
        assert_eq!(
            (code.user_code.as_str(), code.interval),
            ("ABCD-1234", Duration::from_secs(7))
        );
        let off = code_of(json!({ "error": "device_flow_disabled" })).unwrap_err();
        assert_eq!(off, "the GitHub App does not allow the device flow");

        let pending = json!({ "error": "authorization_pending" });
        assert_eq!(polled(pending, "Iv1", 0), Ok(Polled::Waiting));
        assert_eq!(
            polled(json!({ "error": "slow_down" }), "Iv1", 0),
            Ok(Polled::SlowDown)
        );
        assert!(
            polled(json!({ "error": "access_denied" }), "Iv1", 0)
                .unwrap_err()
                .contains("cancelled")
        );
        let done = json!({ "access_token": "t1", "expires_in": 28800, "refresh_token": "r1" });
        let done = polled(done, "Iv1", 100);
        assert_eq!(done, Ok(Polled::Done(token(Some(28900), Some("r1")))));
        let lasting = polled(json!({ "access_token": "t1" }), "Iv1", 100);
        assert_eq!(lasting, Ok(Polled::Done(token(None, None))));
        let refused =
            json!({ "error": "incorrect_client_credentials", "error_description": "no such app" });
        assert_eq!(
            polled(refused, "Iv1", 0),
            Err("GitHub refused signing in: no such app".into())
        );
    }

    #[test]
    fn waiting_for_a_sign_in_passes_over_a_lost_connection() {
        let done = || Polled::Done(token(None, None));
        let run = |answers: Vec<Result<Polled, String>>, lasts: usize| {
            let mut answers = answers.into_iter();
            let (mut slept, mut polls) = (Vec::new(), 0);
            let got = wait(
                Duration::from_secs(5),
                || answers.next().expect("asked once more"),
                |d| slept.push(d.as_secs()),
                || {
                    polls += 1;
                    polls > lasts
                },
            );
            (got.map(|t| t.token), slept)
        };
        let lost = || Err("could not reach GitHub: timed out".to_owned());
        let answers = vec![
            Ok(Polled::Waiting),
            lost(),
            Ok(Polled::SlowDown),
            Ok(done()),
        ];
        assert_eq!(run(answers, 9), (Ok("t1".into()), vec![5, 5, 5, 10]));
        // Refused is the end; unreached until the code expires says why.
        let refused = vec![
            Ok(Polled::Waiting),
            Err("GitHub refused signing in: no".into()),
        ];
        assert_eq!(
            run(refused, 9).0,
            Err("GitHub refused signing in: no".into())
        );
        assert_eq!(
            run(vec![lost(), lost()], 2).0,
            Err(
                "the code expired (could not reach GitHub: timed out): run `detente auth login` \
                 again"
                    .into()
            )
        );
        assert_eq!(
            run(vec![Ok(Polled::Waiting)], 1).0,
            Err("the code expired: run `detente auth login` again".into())
        );
    }

    #[test]
    fn a_token_is_renewed_once_when_due() {
        let never = |_: &AppToken| -> Result<AppToken, String> { panic!("renewed") };
        let fresh = token(Some(1000), Some("r1"));
        let used = usable(
            fresh,
            0,
            || panic!("locked"),
            || panic!("read again"),
            never,
            |_| panic!("stored"),
        );
        assert_eq!(used, Ok("t1".into()));
        let lasting = usable(
            token(None, None),
            0,
            || (),
            || panic!(),
            never,
            |_| panic!(),
        );
        assert_eq!(lasting, Ok("t1".into()));

        // Due: renewed, and the new one kept.
        let mut kept = None;
        let renewed = AppToken {
            token: "t2".into(),
            ..token(Some(9000), Some("r2"))
        };
        let given = renewed.clone();
        let locked = std::cell::Cell::new(0);
        let used = usable(
            token(Some(1000), Some("r1")),
            950,
            || locked.set(locked.get() + 1),
            || Ok(Some(token(Some(1000), Some("r1")).to_stored())),
            |old| {
                assert_eq!(old.refresh.as_deref(), Some("r1"));
                Ok(given)
            },
            |new| {
                kept = Some(new.clone());
                Ok(())
            },
        );
        assert_eq!(used, Ok("t2".into()));
        assert_eq!(kept, Some(renewed.clone()));
        assert_eq!(locked.get(), 1, "other processes wait meanwhile");

        // Renewed by another meanwhile: that one is used.
        let used = usable(
            token(Some(1000), Some("r1")),
            950,
            || (),
            || Ok(Some(renewed.to_stored())),
            never,
            |_| panic!("stored"),
        );
        assert_eq!(used, Ok("t2".into()));
    }

    #[test]
    fn a_renewal_another_program_won_uses_its_token() {
        // Read as due, then refused (the refresh token was spent by another program, which
        // has stored its token by the time it is read again).
        let theirs = AppToken {
            token: "t3".into(),
            ..token(Some(9000), Some("r3"))
        };
        let reads = std::cell::Cell::new(0);
        let again = || {
            reads.set(reads.get() + 1);
            Ok(Some(match reads.get() {
                1 => token(Some(1000), Some("race")).to_stored(),
                _ => theirs.to_stored(),
            }))
        };
        let refused = |_: &AppToken| Err("the GitHub sign in expired".to_owned());
        let used = usable(
            token(Some(1000), Some("race")),
            950,
            || (),
            again,
            refused,
            |_| panic!("stored"),
        );
        assert_eq!(used, Ok("t3".into()));
        // No one else renewed it: the refusal stands.
        let same = || Ok(Some(token(Some(1000), Some("gone")).to_stored()));
        let used = usable(
            token(Some(1000), Some("gone")),
            950,
            || (),
            same,
            refused,
            |_| panic!("stored"),
        );
        assert_eq!(used, Err("the GitHub sign in expired".into()));
    }

    #[test]
    fn a_renewed_token_that_cannot_be_kept_is_still_used() {
        let old = || token(Some(1000), Some("unkept"));
        let renewed = AppToken {
            token: "t4".into(),
            ..token(Some(9000), Some("r4"))
        };
        let given = renewed.clone();
        let used = usable(
            old(),
            950,
            || (),
            || Ok(Some(old().to_stored())),
            |_| Ok(given),
            |_| Err("the keychain cannot be written".into()),
        );
        assert_eq!(used, Ok("t4".into()));
        // What is stored still has the spent refresh token: it is not sent again.
        let used = usable(
            old(),
            960,
            || (),
            || Ok(Some(old().to_stored())),
            |_| panic!("renewed with a spent refresh token"),
            |_| panic!("stored"),
        );
        assert_eq!(used, Ok("t4".into()));
        // When the one in memory is due, it is the one renewed, and kept this time.
        let mut kept = None;
        let used = usable(
            old(),
            8950,
            || (),
            || Ok(Some(old().to_stored())),
            |from| {
                assert_eq!(from.refresh.as_deref(), Some("r4"));
                Ok(AppToken {
                    token: "t5".into(),
                    ..token(Some(20000), Some("r5"))
                })
            },
            |new| {
                kept = Some(new.token.clone());
                Ok(())
            },
        );
        assert_eq!((used, kept), (Ok("t5".into()), Some("t5".into())));
    }
}
