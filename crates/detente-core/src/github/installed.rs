//! Where the GitHub App is installed, and which permissions it was not given there (ARCH-3).

use serde_json::Value;

/// The repository permissions detente uses, each with whether it writes and its name on GitHub.
const PERMISSIONS: &[(&str, bool, &str)] = &[
    ("pull_requests", true, "Pull requests"),
    ("contents", true, "Contents"),
    ("issues", true, "Issues"),
    ("actions", true, "Actions"),
    ("deployments", true, "Deployments"),
    ("checks", false, "Checks"),
    ("statuses", false, "Commit statuses"),
];

/// The installations of the GitHub App a token can use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub count: u64,
    /// Those not given every permission detente uses.
    pub lacking: Vec<Lacking>,
}

/// An installation not given some permissions. One the app asks for since it was installed
/// works only once that is accepted there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lacking {
    /// The user or organization it is of.
    pub account: String,
    /// Its page, where the permissions are accepted.
    pub url: String,
    /// The permissions' names on GitHub.
    pub permissions: Vec<&'static str>,
}

impl Lacking {
    /// e.g. "the GitHub App was not given Actions, Deployments on octo-org".
    pub fn said(&self) -> String {
        let permissions = self.permissions.join(", ");
        format!(
            "the GitHub App was not given {permissions} on {}",
            self.account
        )
    }

    /// What `installation` of `host` lacks. One whose permissions are not told lacks none.
    fn of(installation: &Value, host: &str) -> Option<Lacking> {
        let given = installation["permissions"].as_object()?;
        let lacks = |key: &str, writes: bool| match given.get(key).and_then(Value::as_str) {
            Some("write" | "admin") => false,
            Some("read") => writes,
            _ => true,
        };
        let permissions: Vec<_> = PERMISSIONS
            .iter()
            .filter(|(key, writes, _)| lacks(key, *writes))
            .map(|(.., name)| *name)
            .collect();
        let url = installation["html_url"].as_str()?;
        let opens = !permissions.is_empty() && url.starts_with(&format!("https://{host}/"));
        opens.then(|| Lacking {
            account: (installation["account"]["login"].as_str())
                .unwrap_or("an account")
                .to_owned(),
            url: url.to_owned(),
            permissions,
        })
    }
}

impl Installed {
    /// What `host` answered to `/user/installations`.
    pub(super) fn of(answer: &Value, host: &str) -> Installed {
        let all = answer["installations"].as_array().into_iter().flatten();
        Installed {
            count: answer["total_count"].as_u64().unwrap_or(0),
            lacking: all.filter_map(|one| Lacking::of(one, host)).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_installation_lacks_what_was_not_accepted_there() {
        let given = json!({
            "pull_requests": "write", "contents": "write", "issues": "write", "actions": "write",
            "deployments": "write", "checks": "read", "statuses": "write", "metadata": "read",
        });
        let lacking = |permissions: Value, url: &str| {
            let one = json!({ "account": { "login": "o" }, "html_url": url,
                              "permissions": permissions });
            let answer = json!({ "total_count": 3, "installations": [one] });
            let installed = Installed::of(&answer, "github.com");
            assert_eq!(installed.count, 3);
            installed.lacking
        };
        let url = "https://github.com/settings/installations/1";
        assert_eq!(lacking(given.clone(), url), []);
        assert_eq!(lacking(Value::Null, url), [], "not told");

        // One never given, and one only to read with.
        let mut less = given;
        less.as_object_mut().unwrap().remove("deployments");
        less["actions"] = json!("read");
        let found = lacking(less.clone(), url);
        assert_eq!(found[0].url, url);
        assert_eq!(
            found[0].said(),
            "the GitHub App was not given Actions, Deployments on o"
        );
        assert_eq!(lacking(less, "https://elsewhere.example/1"), []);
        assert_eq!(
            Installed::of(&json!({}), "github.com"),
            Installed::default()
        );
    }
}
