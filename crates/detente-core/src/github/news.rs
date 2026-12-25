//! What others did that the viewer would want to be told of (WORKSP-7): asking for their review,
//! replying in a thread of theirs, naming them, and reviewing or commenting on a pull request of
//! theirs.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{Client, Repository, found, timeline};
use crate::links::comment_at;

/// Something another did in an open pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    /// What tells it from the others.
    id: String,
    pub repository: Repository,
    pub number: u64,
    /// The pull request's title.
    pub title: String,
    /// Who did it, when GitHub says.
    pub who: Option<String>,
    /// The comment or review it is, as [`crate::links::Link`] names one.
    pub comment: Option<String>,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// The pull request asks for the viewer's review; `who` is its author.
    Asked,
    /// A reply, in the thread with this node id, which the viewer wrote in before or is in their
    /// pull request.
    Replied { thread: String, text: String },
    /// A review of the viewer's pull request, with `comments` on lines and files.
    Reviewed {
        verdict: Verdict,
        text: String,
        comments: u64,
    },
    /// A comment on the viewer's pull request, by a person.
    Commented { text: String },
    /// A comment that names the viewer as `@login`, in this thread or on the whole pull request.
    Named {
        thread: Option<String>,
        text: String,
    },
}

/// What a review says of the pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Approved,
    ChangesAsked,
    Commented,
}

/// What was read before, to tell what is new.
#[derive(Debug, Default)]
pub struct Told {
    read: bool,
    /// Those asking for a review when last read: one that asks again is told of again.
    asking: HashSet<String>,
    done: HashSet<String>,
}

impl Told {
    /// Those of `news` not told of before. The first time none is: they were there already.
    pub fn new_in(&mut self, news: Vec<News>) -> Vec<News> {
        let first = !std::mem::replace(&mut self.read, true);
        let asking = (news.iter())
            .filter(|news| news.what == What::Asked)
            .map(|news| news.id.clone())
            .collect();
        let asked = std::mem::replace(&mut self.asking, asking);
        (news.into_iter())
            .filter(|news| match news.what {
                What::Asked => !asked.contains(&news.id),
                _ => self.done.insert(news.id.clone()),
            })
            .filter(|_| !first)
            .collect()
    }
}

/// The pull requests read of each kind, and the threads, comments, and reviews read of each.
const PULLS: usize = 10;
const THREADS: usize = 50;
const COMMENTS: usize = 10;
const REVIEWS: usize = 20;

impl Client {
    /// The open pull requests that ask for the viewer's review now, and the replies, comments, and
    /// reviews made since `since` (RFC 3339) in the 10 updated last of those the viewer is in:
    /// replies in the last 50 threads of each.
    pub fn news(&mut self, since: &str) -> Result<Vec<News>, String> {
        let threads = format!(
            "reviewThreads(last: {THREADS}) {{ nodes {{ id comments(last: {COMMENTS}) {{ \
             nodes {{ id url viewerDidAuthor createdAt state bodyText author {{ login }} }} }} \
             first: comments(first: 1) {{ nodes {{ id viewerDidAuthor }} }} }} }}"
        );
        let query = format!(
            "query($asking: String!, $in: String!, $reviewed: String!) {{ viewer {{ login }} \
             asking: search(type: ISSUE, query: $asking, first: 50) {{ nodes {{ ...pull }} }} \
             in: search(type: ISSUE, query: $in, first: {PULLS}) {{ nodes {{ ...pull \
               ... on PullRequest {{ viewerDidAuthor {threads} \
                 comments(last: {COMMENTS}) {{ nodes {{ id url viewerDidAuthor createdAt \
                   bodyText author {{ __typename login }} }} }} \
                 reviews(last: {REVIEWS}, states: [APPROVED, CHANGES_REQUESTED, COMMENTED]) {{ \
                   nodes {{ id url state submittedAt viewerDidAuthor bodyText author {{ login }} \
                     comments(first: 1) {{ totalCount nodes {{ replyTo {{ id }} }} }} }} }} }} }} }} \
             reviewed: search(type: ISSUE, query: $reviewed, first: {PULLS}) {{ nodes {{ ...pull \
               ... on PullRequest {{ {threads} }} }} }} }} \
             fragment pull on PullRequest {{ number title author {{ login }} \
               repository {{ name owner {{ login }} }} }}"
        );
        let search =
            |filter: &str| format!("is:pr is:open archived:false {filter} sort:updated-desc");
        let data = self.graphql(
            &query,
            json!({
                "asking": search("review-requested:@me"),
                "in": search(&format!("involves:@me updated:>={since}")),
                "reviewed": search(&format!("reviewed-by:@me -involves:@me updated:>={since}")),
            }),
        )?;
        let viewer = data["viewer"]["login"].as_str().unwrap_or_default();
        let mut news = Vec::new();
        for node in found(&json!({ "search": data["asking"] })) {
            let mut asked = self.news_of(node, What::Asked)?;
            asked.id = format!("{}#{}", asked.repository, asked.number);
            asked.who = timeline::handle(&node["author"]);
            news.push(asked);
        }
        for list in ["in", "reviewed"] {
            for node in found(&json!({ "search": data[list] })) {
                for thread in nodes(&node["reviewThreads"]) {
                    news.extend(self.replies(node, thread, since, viewer)?);
                }
                for comment in nodes(&node["comments"]) {
                    let text = text_of(comment);
                    let what = if names(&text, viewer) {
                        What::Named { thread: None, text }
                    } else if own(node) && comment["author"]["__typename"] != "Bot" {
                        What::Commented { text }
                    } else {
                        continue;
                    };
                    news.extend(self.by_another(node, comment, "createdAt", since, what)?);
                }
                for review in nodes(&node["reviews"]).filter(|_| own(node)) {
                    if let Some(what) = reviewed(review) {
                        news.extend(self.by_another(node, review, "submittedAt", since, what)?);
                    }
                }
            }
        }
        Ok(news)
    }

    /// The replies of others since `since` in `thread` of the pull request `node`, when that is
    /// the `viewer`'s, or they started the thread or wrote in it before them, and what names them
    /// there.
    fn replies(
        &self,
        node: &Value,
        thread: &Value,
        since: &str,
        viewer: &str,
    ) -> Result<Vec<News>, String> {
        let first = nodes(&thread["first"]).next();
        let mut wrote = own(node) || first.is_some_and(own);
        let mut replies = Vec::new();
        for comment in nodes(&thread["comments"]) {
            wrote |= own(comment);
            // One in a review not submitted yet is its author's alone.
            if comment["state"] == "PENDING" {
                continue;
            }
            // What starts a thread in the viewer's pull request is told of as the review it is of.
            let starts = first.is_some_and(|first| first["id"] == comment["id"]);
            let (id, text) = (thread["id"].as_str(), text_of(comment));
            let id = id.unwrap_or_default().to_owned();
            let what = if wrote && !starts {
                What::Replied { thread: id, text }
            } else if !own(node) && names(&text, viewer) {
                let thread = Some(id);
                What::Named { thread, text }
            } else {
                continue;
            };
            replies.extend(self.by_another(node, comment, "createdAt", since, what)?);
        }
        Ok(replies)
    }

    /// `what`, of the pull request `node`, that `done` says another did since `since`.
    fn by_another(
        &self,
        node: &Value,
        done: &Value,
        at: &str,
        since: &str,
        what: What,
    ) -> Result<Option<News>, String> {
        // GitHub's times are all in UTC and to the second: they compare as text.
        let late = done[at].as_str().is_some_and(|at| at >= since);
        if !late || own(done) {
            return Ok(None);
        }
        let mut news = self.news_of(node, what)?;
        news.id = done["id"].as_str().unwrap_or_default().to_owned();
        let anchor = (done["url"].as_str()).and_then(|url| Some(url.split_once('#')?.1));
        news.comment = anchor.and_then(comment_at);
        news.who = timeline::handle(&done["author"]);
        Ok(Some(news))
    }

    fn news_of(&self, node: &Value, what: What) -> Result<News, String> {
        let named = |value: &Value| {
            let name = value.as_str().map(str::to_owned);
            name.ok_or("a pull request has no repository")
        };
        Ok(News {
            id: String::new(),
            repository: Repository {
                host: self.host.clone(),
                owner: named(&node["repository"]["owner"]["login"])?,
                name: named(&node["repository"]["name"])?,
            },
            number: node["number"].as_u64().unwrap_or_default(),
            title: node["title"].as_str().unwrap_or_default().to_owned(),
            who: None,
            comment: None,
            what,
        })
    }
}

/// Whether the viewer wrote or opened `node`.
fn own(node: &Value) -> bool {
    node["viewerDidAuthor"].as_bool() == Some(true)
}

fn text_of(comment: &Value) -> String {
    comment["bodyText"].as_str().unwrap_or_default().to_owned()
}

/// What `review` is to the author of its pull request. `None` for the one GitHub makes of a reply
/// in a thread.
fn reviewed(review: &Value) -> Option<What> {
    let verdict = match review["state"].as_str()? {
        "APPROVED" => Verdict::Approved,
        "CHANGES_REQUESTED" => Verdict::ChangesAsked,
        _ => Verdict::Commented,
    };
    let text = text_of(review);
    let comments = &review["comments"];
    let reply = nodes(comments).any(|comment| !comment["replyTo"].is_null());
    let said = verdict != Verdict::Commented || !text.trim().is_empty() || !reply;
    said.then(|| What::Reviewed {
        verdict,
        text,
        comments: comments["totalCount"].as_u64().unwrap_or_default(),
    })
}

/// Whether `text` names the user `login` as `@login`, and not a team of an organization.
fn names(text: &str, login: &str) -> bool {
    text.match_indices('@').any(|(at, _)| {
        let rest = &text[at + 1..];
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
        let within = text[..at].ends_with(char::is_alphanumeric);
        !within && !after.starts_with('/') && name.eq_ignore_ascii_case(login)
    })
}

fn nodes(list: &Value) -> impl Iterator<Item = &Value> {
    list["nodes"].as_array().into_iter().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINCE: &str = "2026-12-22T10:00:00Z";

    fn pull(number: u64, more: Value) -> Value {
        let mut pull = json!({ "number": number, "title": format!("Pull {number}"),
            "author": { "login": "ann" },
            "repository": { "name": "n", "owner": { "login": "o" } } });
        for (name, value) in more.as_object().unwrap() {
            pull[name] = value.clone();
        }
        pull
    }

    fn read(data: Value) -> Vec<News> {
        let mut client = Client::new(Box::new(move |_| Ok(json!({ "data": data }))));
        client.news(SINCE).unwrap()
    }

    /// Each as `#NUMBER WHO WHAT`.
    fn said(news: &[News]) -> Vec<String> {
        let said = news.iter().map(|news| {
            let what = match &news.what {
                What::Asked => "asks".into(),
                What::Replied { thread, text } => format!("replied in {thread}: {text}"),
                What::Reviewed {
                    verdict,
                    text,
                    comments,
                } => format!("{verdict:?} {comments} {text}"),
                What::Commented { text } => format!("commented: {text}"),
                What::Named { thread, text } => {
                    format!("named in {}: {text}", thread.as_deref().unwrap_or("it"))
                }
            };
            format!(
                "#{} {} {what}",
                news.number,
                news.who.as_deref().unwrap_or("-")
            )
        });
        said.collect()
    }

    #[test]
    fn replies_and_reviews_by_others_are_news() {
        let comment = |id: &str, own: bool, at: &str, state: &str| {
            json!({ "id": id, "viewerDidAuthor": own, "state": state, "bodyText": id,
                "createdAt": format!("2026-12-22T{at}:00Z"), "author": { "login": "bob" } })
        };
        let thread = |id: &str, started: bool, comments: Vec<Value>| {
            let first = comments[0]["id"]
                .as_str()
                .filter(|_| !started)
                .unwrap_or("first");
            json!({ "id": id, "first": { "nodes": [{ "id": first, "viewerDidAuthor": started }] },
                "comments": { "nodes": comments } })
        };
        let threads = json!({ "nodes": [
            thread("T1", true, vec![
                comment("old", false, "09:59", "SUBMITTED"),
                comment("new", false, "10:01", "SUBMITTED"),
                comment("unsent", false, "10:02", "PENDING"),
                comment("mine", true, "10:03", "SUBMITTED"),
            ]),
            thread("T2", false, vec![
                comment("before", false, "10:01", "SUBMITTED"),
                comment("joined", true, "10:02", "SUBMITTED"),
                comment("after", false, "10:03", "SUBMITTED"),
            ]),
            thread("T3", false, vec![comment("others", false, "10:01", "SUBMITTED")]),
        ] });
        let review = |id: &str, state: &str, at: &str| {
            json!({ "id": id, "state": state, "viewerDidAuthor": false,
                "submittedAt": format!("2026-12-22T{at}:00Z"), "author": { "login": "cy" } })
        };
        let reviews = json!({ "nodes": [
            review("R0", "APPROVED", "09:00"),
            review("R1", "CHANGES_REQUESTED", "10:05"),
            review("R2", "APPROVED", "10:06"),
        ] });
        let news = read(json!({
            "asking": { "nodes": [pull(1, json!({})), {}] },
            "in": { "nodes": [
                pull(2, json!({ "viewerDidAuthor": false, "reviewThreads": threads })),
                pull(3, json!({ "viewerDidAuthor": true, "reviews": reviews })),
                pull(5, json!({ "viewerDidAuthor": false, "reviews": reviews })),
            ] },
            "reviewed": { "nodes": [pull(4, json!({ "reviewThreads": { "nodes": [
                thread("T4", true, vec![comment("there", false, "10:01", "SUBMITTED")]),
            ] } }))] },
        }));
        assert_eq!(
            said(&news),
            [
                "#1 ann asks",
                "#2 bob replied in T1: new",
                "#2 bob replied in T2: after",
                "#3 cy ChangesAsked 0 ",
                "#3 cy Approved 0 ",
                "#4 bob replied in T4: there",
            ]
        );
        assert_eq!(news[0].repository, Repository::new("o", "n"));
    }

    #[test]
    fn comments_that_name_the_viewer_or_are_on_their_pull_request_are_news() {
        let comment = |id: &str, by: (&str, &str), text: &str| {
            json!({ "id": id, "viewerDidAuthor": by.1 == "me", "createdAt": SINCE,
                "url": format!("https://github.com/o/n/pull/6#issuecomment-{id}"),
                "bodyText": text, "author": { "__typename": by.0, "login": by.1 } })
        };
        let comments = json!({ "nodes": [
            comment("1", ("User", "bob"), "why?"),
            comment("2", ("Bot", "ci"), "coverage"),
            comment("3", ("Bot", "ci"), "@Me: failed"),
            comment("4", ("User", "me"), "@me"),
            comment("5", ("User", "bob"), "@me/team, a@me, @me-too"),
        ] });
        let review = |id: &str, text: &str, count: usize, reply: bool| {
            let to = reply.then(|| json!({ "id": "C" }));
            json!({ "id": id, "state": "COMMENTED", "viewerDidAuthor": false, "bodyText": text,
                "submittedAt": SINCE, "author": { "login": "cy" },
                "url": "https://github.com/o/n/pull/6#pullrequestreview-7",
                "comments": { "totalCount": count, "nodes": [{ "replyTo": to }] } })
        };
        let reviews = json!({ "nodes": [
            review("R1", "", 2, false),
            review("R2", "", 1, true),
            review("R3", "see below", 1, true),
        ] });
        let line = |id: &str, text: &str| {
            json!({ "id": id, "viewerDidAuthor": false, "state": "SUBMITTED", "createdAt": SINCE,
                "bodyText": text, "author": { "login": "cy" } })
        };
        let threads = json!({ "nodes": [{ "id": "T",
            "first": { "nodes": [{ "id": "L1", "viewerDidAuthor": false }] },
            "comments": { "nodes": [line("L1", "ask @me"), line("L2", "and?")] } }] });
        let of = |own: bool| {
            read(
                json!({ "viewer": { "login": "me" }, "in": { "nodes": [pull(6, json!({
                "viewerDidAuthor": own, "comments": comments, "reviews": reviews,
                "reviewThreads": threads }))] } }),
            )
        };
        let news = of(true);
        assert_eq!(
            said(&news),
            [
                "#6 cy replied in T: and?",
                "#6 bob commented: why?",
                "#6 ci named in it: @Me: failed",
                "#6 bob commented: @me/team, a@me, @me-too",
                "#6 cy Commented 2 ",
                "#6 cy Commented 1 see below",
            ]
        );
        let at = |i: usize| news[i].comment.as_deref();
        assert_eq!(at(1), Some("issuecomment-1"));
        assert_eq!(at(4), Some("pullrequestreview-7"));
        assert_eq!(
            said(&of(false)),
            [
                "#6 cy named in T: ask @me",
                "#6 ci named in it: @Me: failed"
            ]
        );
    }

    #[test]
    fn what_was_there_at_first_or_told_of_is_not_new() {
        let asking = |numbers: &[u64]| {
            let nodes: Vec<Value> = numbers.iter().map(|n| pull(*n, json!({}))).collect();
            json!({ "asking": { "nodes": nodes } })
        };
        let mut told = Told::default();
        let mut new = |numbers: &[u64]| -> Vec<u64> {
            let new = told.new_in(read(asking(numbers)));
            new.iter().map(|news| news.number).collect()
        };
        assert!(new(&[1]).is_empty(), "there when first read");
        assert_eq!(new(&[1, 2]), [2]);
        assert!(new(&[1, 2]).is_empty());
        assert!(new(&[1]).is_empty());
        assert_eq!(new(&[1, 2]), [2], "asked again");

        let reviews = json!({ "nodes": [{ "id": "R", "state": "APPROVED",
            "submittedAt": SINCE, "author": null }] });
        let mine = json!({ "in": { "nodes": [
            pull(5, json!({ "viewerDidAuthor": true, "reviews": reviews }))] } });
        assert_eq!(said(&told.new_in(read(mine.clone()))), ["#5 - Approved 0 "]);
        assert!(told.new_in(read(mine)).is_empty());
    }
}
