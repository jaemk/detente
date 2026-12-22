//! What others did that the viewer would want to be told of (WORKSP-7): asking for their review,
//! replying in a thread of theirs, and reviewing a pull request of theirs.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{Client, Repository, found, timeline};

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
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// The pull request asks for the viewer's review; `who` is its author.
    Asked,
    /// A reply, in the thread with this node id, which the viewer wrote in before.
    Replied { thread: String, text: String },
    /// A review of the viewer's pull request that approves it, or asks for changes.
    Reviewed { approved: bool },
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

/// The pull requests read of each kind, and the threads and comments read of each.
const PULLS: usize = 10;
const THREADS: usize = 50;
const COMMENTS: usize = 10;

impl Client {
    /// The open pull requests that ask for the viewer's review now, and the replies and reviews
    /// made since `since` (RFC 3339) in the 10 updated last of those the viewer is in: replies
    /// in the last 50 threads of each.
    pub fn news(&mut self, since: &str) -> Result<Vec<News>, String> {
        let threads = format!(
            "reviewThreads(last: {THREADS}) {{ nodes {{ id comments(last: {COMMENTS}) {{ \
             nodes {{ id viewerDidAuthor createdAt state bodyText author {{ login }} }} }} \
             first: comments(first: 1) {{ nodes {{ viewerDidAuthor }} }} }} }}"
        );
        let query = format!(
            "query($asking: String!, $in: String!, $reviewed: String!) {{ \
             asking: search(type: ISSUE, query: $asking, first: 50) {{ nodes {{ ...pull }} }} \
             in: search(type: ISSUE, query: $in, first: {PULLS}) {{ nodes {{ ...pull \
               ... on PullRequest {{ viewerDidAuthor {threads} \
                 reviews(last: 10, states: [APPROVED, CHANGES_REQUESTED]) {{ nodes {{ \
                   id state submittedAt viewerDidAuthor author {{ login }} }} }} }} }} }} \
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
                    news.extend(self.replies(node, thread, since)?);
                }
                if node["viewerDidAuthor"].as_bool() == Some(true) {
                    for review in nodes(&node["reviews"]) {
                        let approved = review["state"] == "APPROVED";
                        let what = What::Reviewed { approved };
                        news.extend(self.by_another(node, review, "submittedAt", since, what)?);
                    }
                }
            }
        }
        Ok(news)
    }

    /// The replies of others since `since` in `thread` of the pull request `node`, when the
    /// viewer started it or wrote in it before them.
    fn replies(&self, node: &Value, thread: &Value, since: &str) -> Result<Vec<News>, String> {
        let own = |comment: &Value| comment["viewerDidAuthor"].as_bool() == Some(true);
        let mut wrote = nodes(&thread["first"]).any(own);
        let mut replies = Vec::new();
        for comment in nodes(&thread["comments"]) {
            wrote |= own(comment);
            // One in a review not submitted yet is its author's alone.
            if wrote && comment["state"] != "PENDING" {
                let what = What::Replied {
                    thread: thread["id"].as_str().unwrap_or_default().to_owned(),
                    text: comment["bodyText"].as_str().unwrap_or_default().to_owned(),
                };
                replies.extend(self.by_another(node, comment, "createdAt", since, what)?);
            }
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
        if !late || done["viewerDidAuthor"].as_bool() == Some(true) {
            return Ok(None);
        }
        let mut news = self.news_of(node, what)?;
        news.id = done["id"].as_str().unwrap_or_default().to_owned();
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
            what,
        })
    }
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
                What::Reviewed { approved: true } => "approved".into(),
                What::Reviewed { approved: false } => "asked for changes".into(),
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
            json!({ "id": id, "first": { "nodes": [{ "viewerDidAuthor": started }] },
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
                pull(2, json!({ "viewerDidAuthor": true, "reviewThreads": threads,
                    "reviews": reviews })),
                pull(3, json!({ "viewerDidAuthor": false, "reviews": reviews })),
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
                "#2 cy asked for changes",
                "#2 cy approved",
                "#4 bob replied in T4: there",
            ]
        );
        assert_eq!(news[0].repository, Repository::new("o", "n"));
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
        assert_eq!(said(&told.new_in(read(mine.clone()))), ["#5 - approved"]);
        assert!(told.new_in(read(mine)).is_empty());
    }
}
