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

fn post(host: &str, path: &str, form: &[(&str, &str)]) -> Result<Value, String> {
    let mut response = crate::github::agent()
        .post(site(host, path))
        .header("Accept", "application/json")
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .send_form(form.iter().copied())
        .map_err(|e| format!("could not reach GitHub: {e}"))?;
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
        return Err(expired());
    };
    let form = [
        ("client_id", old.client_id.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
    ];
    let answer = post(host, "/login/oauth/access_token", &form)?;
    match answer["error"].as_str() {
        Some("bad_refresh_token") => Err(expired()),
        _ => granted(answer, &old.client_id, now),
    }
}

fn expired() -> String {
    "the GitHub sign in expired: run `detente auth login`".into()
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

/// The token of `stored` to use at `now`: renewed with `renew` and kept with `store` when due.
/// Threads renew one at a time, and one finding another has renewed it uses that (a refresh
/// token works once).
pub fn usable(
    stored: AppToken,
    now: i64,
    again: impl FnOnce() -> Result<Option<String>, String>,
    renew: impl FnOnce(&AppToken) -> Result<AppToken, String>,
    store: impl FnOnce(&AppToken) -> Result<(), String>,
) -> Result<String, String> {
    if !stored.due(now) {
        return Ok(stored.token);
    }
    static RENEWING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = RENEWING.lock().unwrap_or_else(|e| e.into_inner());
    let current = again()?
        .as_deref()
        .and_then(AppToken::parse)
        .unwrap_or(stored);
    if !current.due(now) {
        return Ok(current.token);
    }
    let renewed = renew(&current)?;
    store(&renewed)?;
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
    fn a_token_is_renewed_once_when_due() {
        let never = |_: &AppToken| -> Result<AppToken, String> { panic!("renewed") };
        let fresh = token(Some(1000), Some("r1"));
        let used = usable(
            fresh,
            0,
            || panic!("read again"),
            never,
            |_| panic!("stored"),
        );
        assert_eq!(used, Ok("t1".into()));
        let lasting = usable(token(None, None), 0, || panic!(), never, |_| panic!());
        assert_eq!(lasting, Ok("t1".into()));

        // Due: renewed, and the new one kept.
        let mut kept = None;
        let renewed = AppToken {
            token: "t2".into(),
            ..token(Some(9000), Some("r2"))
        };
        let given = renewed.clone();
        let used = usable(
            token(Some(1000), Some("r1")),
            950,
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

        // Renewed by another meanwhile: that one is used.
        let used = usable(
            token(Some(1000), Some("r1")),
            950,
            || Ok(Some(renewed.to_stored())),
            never,
            |_| panic!("stored"),
        );
        assert_eq!(used, Ok("t2".into()));
    }
}
