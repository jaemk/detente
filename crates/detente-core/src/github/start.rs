//! Starting a workflow by hand (REVIEW-14): which can be, as their files say, and with what filled
//! in.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};

use super::{Client, Repository, RestMethod, percent_encoded};

/// A mapping in the order it is written in.
struct Ordered<T>(Vec<(String, T)>);

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Ordered(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Pairs<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Pairs<T> {
            type Value = Ordered<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a mapping")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut pairs = Vec::new();
                while let Some(pair) = map.next_entry()? {
                    pairs.push(pair);
                }
                Ok(Ordered(pairs))
            }
        }
        from.deserialize_map(Pairs(PhantomData))
    }
}

/// An input to fill in, its values as they are written in the file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct StartInput {
    #[serde(skip_deserializing)]
    pub name: String,
    pub description: Option<String>,
    pub required: bool,
    /// [`StartInput::kind`], as it is written.
    #[serde(rename = "type")]
    kind: Option<String>,
    pub default: Option<String>,
    pub options: Vec<String>,
}

/// What an input takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Text,
    Number,
    /// `true` or `false`.
    Check,
    /// One of its options.
    Choice,
    /// The name of an environment of the repository.
    Environment,
}

impl StartInput {
    pub fn kind(&self) -> InputKind {
        match self.kind.as_deref() {
            Some("boolean") => InputKind::Check,
            Some("choice") => InputKind::Choice,
            Some("environment") => InputKind::Environment,
            Some("number") => InputKind::Number,
            _ => InputKind::Text,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Dispatch {
    inputs: Option<Ordered<Option<StartInput>>>,
}

/// The inputs of `workflow_dispatch` among what starts a workflow, if it is there.
#[derive(Default)]
struct On(Option<Vec<StartInput>>);

impl<'de> Deserialize<'de> for On {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        const BY_HAND: &str = "workflow_dispatch";
        struct Events;
        impl<'de> Visitor<'de> for Events {
            type Value = On;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("events")
            }
            fn visit_str<E>(self, event: &str) -> Result<On, E> {
                Ok(On((event == BY_HAND).then(Vec::new)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<On, A::Error> {
                let mut on = On(None);
                while let Some(event) = seq.next_element::<String>()? {
                    if event == BY_HAND {
                        on = On(Some(Vec::new()));
                    }
                }
                Ok(on)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<On, A::Error> {
                let mut on = On(None);
                while let Some(event) = map.next_key::<String>()? {
                    if event != BY_HAND {
                        map.next_value::<IgnoredAny>()?;
                        continue;
                    }
                    let dispatch: Option<Dispatch> = map.next_value()?;
                    let inputs = dispatch.and_then(|d| d.inputs).unwrap_or_default();
                    let named = |(name, input): (String, Option<StartInput>)| StartInput {
                        name,
                        ..input.unwrap_or_default()
                    };
                    on = On(Some(inputs.0.into_iter().map(named).collect()));
                }
                Ok(on)
            }
        }
        from.deserialize_any(Events)
    }
}

#[derive(Deserialize)]
struct File {
    name: Option<String>,
    #[serde(default)]
    on: On,
}

/// A workflow that can be started by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Startable {
    /// Its name, else its file's path as GitHub calls it.
    pub name: String,
    /// The name of its file, which GitHub takes for its id.
    pub file: String,
    pub inputs: Vec<StartInput>,
}

/// The workflow in `file`, whose text is `text`, when it can be started by hand. One that cannot
/// be read is not one.
fn startable(file: &str, text: &str) -> Option<Startable> {
    let read: File = serde_saphyr::from_str(text).ok()?;
    Some(Startable {
        name: read
            .name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!(".github/workflows/{file}")),
        file: file.to_owned(),
        inputs: read.on.0?,
    })
}

/// What can be started by hand in a repository, as it is at a branch or tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Startables {
    /// The branch or tag: the default branch when none was asked for.
    pub at: String,
    /// Whether the viewer may start them.
    pub allowed: bool,
    /// By name.
    pub workflows: Vec<Startable>,
    /// The repository's environments, when an input asks for one and they can be read.
    pub environments: Vec<String>,
}

impl Client {
    /// The workflows of `repository` that can be started by hand, as they are at the branch or
    /// tag `at`, else at its default branch.
    pub fn startable(
        &mut self,
        repository: &Repository,
        at: Option<&str>,
    ) -> Result<Startables, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $at: String!, $files: String!) { \
             repository(owner: $owner, name: $name) { viewerPermission isArchived \
             defaultBranchRef { name } at: object(expression: $at) { oid } \
             files: object(expression: $files) { ... on Tree { entries { name \
             object { ... on Blob { text } } } } } } }";
        let on = at.unwrap_or("HEAD");
        let Repository { owner, name, .. } = repository;
        let variables = json!({ "owner": owner, "name": name, "at": on,
            "files": format!("{on}:.github/workflows") });
        let data = self.graphql(query, variables)?;
        let read = &data["repository"];
        if let Some(at) = at.filter(|_| read["at"].is_null()) {
            return Err(format!("{repository} has no branch or tag {at}"));
        }
        let default = read["defaultBranchRef"]["name"].as_str();
        let permission = read["viewerPermission"].as_str();
        let writes = matches!(permission, Some("WRITE" | "MAINTAIN" | "ADMIN"));
        let files = read["files"]["entries"].as_array().into_iter().flatten();
        let mut workflows: Vec<Startable> = files
            .filter_map(|file| {
                let name = file["name"].as_str()?;
                let runs = name.ends_with(".yml") || name.ends_with(".yaml");
                startable(name, file["object"]["text"].as_str().filter(|_| runs)?)
            })
            .collect();
        workflows.sort_by_cached_key(|workflow| workflow.name.to_lowercase());
        let mut inputs = workflows.iter().flat_map(|workflow| &workflow.inputs);
        let environments = match inputs.any(|input| input.kind() == InputKind::Environment) {
            // Without them the name is typed.
            true => self.environments(repository).unwrap_or_default(),
            false => Vec::new(),
        };
        Ok(Startables {
            at: at.or(default).unwrap_or_default().to_owned(),
            allowed: writes && read["isArchived"] != true,
            workflows,
            environments,
        })
    }

    fn environments(&mut self, repository: &Repository) -> Result<Vec<String>, String> {
        let Repository { owner, name, .. } = repository;
        let path = format!("/repos/{owner}/{name}/environments?per_page=100");
        let read = self.rest(RestMethod::Get, &path)?;
        let read: Value = serde_json::from_slice(&read).map_err(|e| e.to_string())?;
        let all = read["environments"].as_array().into_iter().flatten();
        Ok(all
            .filter_map(|environment| environment["name"].as_str().map(str::to_owned))
            .collect())
    }

    /// Starts the workflow in `file` ([`Startable::file`]) by hand from the branch or tag `at`,
    /// with `inputs` by name; GitHub takes the default of one left out. Returns the run's id,
    /// which a GitHub Enterprise Server does not say.
    pub fn start_workflow(
        &mut self,
        repository: &Repository,
        file: &str,
        at: &str,
        inputs: &[(String, String)],
    ) -> Result<Option<u64>, String> {
        self.owns(repository)?;
        let inputs: Map<String, Value> = (inputs.iter())
            .map(|(name, value)| (name.clone(), json!(value)))
            .collect();
        let Repository { owner, name, .. } = repository;
        let file = percent_encoded(file.as_bytes());
        let path = format!("/repos/{owner}/{name}/actions/workflows/{file}/dispatches");
        let body = json!({ "ref": at, "inputs": inputs });
        let answer = self.rest(RestMethod::Post(Some(body)), &path)?;
        let answer: Option<Value> = serde_json::from_slice(&answer).ok();
        Ok(answer.and_then(|answer| answer["workflow_run_id"].as_u64()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn a_workflow_started_by_hand_says_its_inputs_in_their_order() {
        let text = r#"
name: Release
on:
  push:
    branches: [main]
  workflow_dispatch:
    inputs:
      version:
        description: "What to release"
        required: true
        default: 1.10
      dry-run:
        type: boolean
        default: true
      level:
        type: choice
        options: [patch, minor, 2]
      at: { type: environment }
      bare:
jobs:
  a: { runs-on: ubuntu-latest, steps: [{ run: "echo ${{ inputs.version }}" }] }
"#;
        let found = startable("release.yml", text).unwrap();
        assert_eq!((&*found.name, &*found.file), ("Release", "release.yml"));
        let input = |name: &str, kind: Option<&str>| StartInput {
            name: name.into(),
            kind: kind.map(Into::into),
            ..StartInput::default()
        };
        assert_eq!(
            found.inputs,
            [
                StartInput {
                    description: Some("What to release".into()),
                    required: true,
                    // Not the number 1.1.
                    default: Some("1.10".into()),
                    ..input("version", None)
                },
                StartInput {
                    default: Some("true".into()),
                    ..input("dry-run", Some("boolean"))
                },
                StartInput {
                    options: vec!["patch".into(), "minor".into(), "2".into()],
                    ..input("level", Some("choice"))
                },
                input("at", Some("environment")),
                input("bare", None),
            ]
        );
    }

    #[test]
    fn only_one_with_the_event_can_be_started() {
        for (on, starts) in [
            ("on: workflow_dispatch", true),
            ("on: [push, workflow_dispatch]", true),
            ("\"on\":\n  workflow_dispatch:\n", true),
            ("on:\n  workflow_dispatch: {}\n  push:\n", true),
            ("on:\n  workflow_dispatch:\n    inputs:\n", true),
            ("on: push", false),
            ("on: [push, pull_request]", false),
            (
                "on:\n  workflow_call:\n    inputs: { a: { type: string } }\n",
                false,
            ),
            ("jobs: {}", false),
            ("on: [workflow_dispatch", false),
            ("", false),
        ] {
            let found = startable("a.yml", on);
            assert_eq!(found.is_some(), starts, "{on}");
            if let Some(found) = found {
                assert_eq!(found.name, ".github/workflows/a.yml");
                assert_eq!(found.inputs, []);
            }
        }
    }

    #[test]
    fn what_can_be_started_is_read_at_a_branch_and_started_there() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (queries, requests) = (sent.clone(), sent.clone());
        let client = Client::new(Box::new(move |body| {
            let at = body["variables"]["at"].clone();
            queries.lock().unwrap().push(body["variables"].clone());
            let file = |name: &str, text: &str| json!({"name": name, "object": {"text": text}});
            let by_hand = "name: Deploy\non:\n  workflow_dispatch:\n    inputs:\n      \
                           to: { type: environment }";
            Ok(
                json!({"data": {"repository": {"viewerPermission": "WRITE", "isArchived": false,
                "defaultBranchRef": {"name": "main"},
                "at": (at != "gone").then(|| json!({"oid": "abc"})),
                "files": {"entries": [
                    file("z.yml", "name: backup\non: workflow_dispatch"),
                    file("d.yaml", by_hand),
                    file("ci.yml", "name: CI\non: push"),
                    file("notes.md", "on: workflow_dispatch"),
                    {"name": "folder", "object": {}}]}}}}),
            )
        }));
        let mut client = client.with_rest(Box::new(move |method, path| {
            requests
                .lock()
                .unwrap()
                .push(json!([format!("{method:?}"), path]));
            Ok(match path.contains("/environments") {
                true => json!({"environments": [{"name": "staging"}, {"name": "live"}]}),
                false => json!({"workflow_run_id": 77}),
            }
            .to_string()
            .into_bytes())
        }));
        let repository = Repository::new("o", "r");
        let found = client.startable(&repository, None).unwrap();
        assert_eq!((&*found.at, found.allowed), ("main", true));
        let files: Vec<_> = (found.workflows.iter())
            .map(|w| (&*w.name, &*w.file))
            .collect();
        assert_eq!(files, [("backup", "z.yml"), ("Deploy", "d.yaml")]);
        assert_eq!(found.workflows[1].inputs[0].kind(), InputKind::Environment);
        assert_eq!(found.environments, ["staging", "live"]);
        assert_eq!(client.startable(&repository, Some("v1")).unwrap().at, "v1");
        let gone = client.startable(&repository, Some("gone")).unwrap_err();
        assert_eq!(gone, "o/r has no branch or tag gone");

        let inputs = [("to".to_owned(), "live".to_owned())];
        let run = client.start_workflow(&repository, "d.yaml", "fix/a", &inputs);
        assert_eq!(run, Ok(Some(77)));
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0]["files"], "HEAD:.github/workflows");
        assert_eq!(sent[2]["files"], "v1:.github/workflows");
        let body = json!({"ref": "fix/a", "inputs": {"to": "live"}});
        let post = format!("{:?}", RestMethod::Post(Some(body)));
        let path = "/repos/o/r/actions/workflows/d.yaml/dispatches";
        assert_eq!(sent.last(), Some(&json!([post, path])));
    }

    #[test]
    fn a_reader_starts_nothing_and_a_server_says_no_run() {
        let client = Client::new(Box::new(|_| {
            Ok(json!({"data": {"repository": {"viewerPermission": "READ",
                "defaultBranchRef": null, "at": null, "files": null}}}))
        }));
        let mut client = client.with_rest(Box::new(|_, _| Ok(Vec::new())));
        let repository = Repository::new("o", "r");
        let found = client.startable(&repository, None).unwrap();
        assert_eq!(found, Startables::default());
        let run = client.start_workflow(&repository, "a.yml", "main", &[]);
        assert_eq!(run, Ok(None));
        let mut there = repository;
        there.host = "ghe.example.com".into();
        assert!(client.startable(&there, None).is_err());
        assert!(client.start_workflow(&there, "a.yml", "main", &[]).is_err());
    }
}
