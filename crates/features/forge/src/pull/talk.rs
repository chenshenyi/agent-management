//! MR 上的對話：一串一串的留言，解決了的也算。總覽只要還沒解決的，單獨看一個 MR 時全部都要。

use serde::Serialize;
use serde_json::{Value, json};

use super::notes::{self, LINE, NOTE, SUMMARY, TALK};
use crate::api::Site;
use crate::board::feedback::{Comment, Note, joined, visible};
use crate::board::github::login;
use crate::board::gitlab::username;
use crate::board::text;
use crate::{Forge, NO_ANSWER};
use am_core::locale::tr;

/// 一串留言與能對它做什麼
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Talk {
    pub comment: Comment,
    /// 回覆時用的代號；不能回覆的（MR 下面單獨的留言）是空的
    pub reply: String,
    /// 標成解決時用的代號；不能標的是空的
    pub thread: String,
    pub resolved: bool,
    /// 留在舊版的程式碼上，現在那一行已經不一樣了
    pub outdated: bool,
}

impl Talk {
    /// 在說什麼，一行：`src/a.rs:12 這裡漏了…`
    #[must_use]
    pub fn about(&self) -> String {
        const LENGTH: usize = 60;
        let first = self.comment.notes.first().map_or_default(|one| visible(&one.body));
        let line = first.lines().next().unwrap_or_default();
        let mut said: String = line.chars().take(LENGTH).collect();
        if line.chars().count() > LENGTH {
            said.push('…');
        }
        format!("{} {said}", self.comment.place()).trim().to_owned()
    }
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or_default()
}

fn nodes<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    value.get(key).and_then(|one| one.get("nodes")).and_then(Value::as_array).into_iter().flatten()
}

/// GitHub 的：程式碼上的留言串、review 的總評，與 MR 下面的留言。`request` 是 GraphQL 的 `pullRequest`
pub(crate) fn github(request: &Value) -> Vec<Talk> {
    let note = |kind: &str, one: &Value| Note {
        id: one.get("databaseId").map_or_default(|number| notes::id(kind, number)),
        author: one.get("author").map_or_default(login),
        body: text(one, "body"),
        mine: flag(one, "viewerDidAuthor"),
        at: text(one, "createdAt"),
    };
    let threads = nodes(request, "reviewThreads").filter_map(|one| {
        let found = joined(nodes(one, "comments").map(|said| note(LINE, said)).collect())?;
        let url = nodes(one, "comments").next().map_or_default(|said| text(said, "url"));
        let line = one.get("line").and_then(Value::as_u64);
        let reply = found.notes.first().map_or_default(|first| first.id.clone());
        Some(Talk {
            comment: Comment { url, path: text(one, "path"), line, removed: text(one, "diffSide") == "LEFT", ..found },
            reply,
            thread: text(one, "id"),
            resolved: flag(one, "isResolved"),
            outdated: flag(one, "isOutdated"),
        })
    });
    let plain = [("reviews", SUMMARY), ("comments", TALK)].into_iter().flat_map(|(key, kind)| {
        nodes(request, key).filter_map(move |one| {
            let comment = Comment { url: text(one, "url"), ..joined(vec![note(kind, one)])? };
            Some(Talk { comment, ..Talk::default() })
        })
    });
    threads.chain(plain).collect()
}

/// GitLab 的討論；系統自己寫的（改了標題、推了 commit）不算。`request` 是 MR 的網址
pub(crate) fn gitlab(discussions: &[Value], request: &str, account: &str) -> Vec<Talk> {
    let read = |one: &Value| {
        let notes = one.get("notes")?.as_array()?;
        let first = notes.first()?;
        if flag(first, "system") {
            return None;
        }
        let said = notes.iter().filter(|note| !flag(note, "system")).map(|note| {
            let author = note.get("author").map_or_default(username);
            let id = note.get("id").map_or_default(|number| notes::id(NOTE, number));
            Note { id, mine: author == account, author, body: text(note, "body"), at: text(note, "created_at") }
        });
        let found = joined(said.collect())?;
        let id = first.get("id").and_then(Value::as_u64).unwrap_or_default();
        let position = first.get("position");
        let line = |key| position.and_then(|at| at.get(key)).and_then(Value::as_u64);
        // 留在被刪掉那一行的只有改之前的行號
        let removed = line("new_line").is_none() && line("old_line").is_some();
        let [path, number] = if removed { ["old_path", "old_line"] } else { ["new_path", "new_line"] };
        let thread = text(one, "id");
        let resolvable = flag(first, "resolvable");
        Some(Talk {
            comment: Comment {
                removed,
                url: format!("{request}#note_{id}"),
                path: position.map_or_default(|at| text(at, path)),
                line: line(number),
                ..found
            },
            reply: if flag(one, "individual_note") { String::new() } else { thread.clone() },
            thread: if resolvable { thread } else { String::new() },
            resolved: resolvable && flag(first, "resolved"),
            outdated: false,
        })
    };
    discussions.iter().filter_map(read).collect()
}

/// 代號只會是英數字與幾個符號：放得進網址，不會指到別的地方
fn plain(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|one| one.is_ascii_alphanumeric() || "_-=".contains(one))
}

/// 回覆一串留言；回傳它的網址，網站沒給就是空的
///
/// # Errors
///
/// 那一串不在了、沒登入或連不上；太久沒有回應不代表沒送出去。
pub fn reply(site: &Site<'_>, forge: Forge, request: &str, id: &str, body: &str) -> Result<String, String> {
    let gone = || tr("This comment thread cannot be found on the website").to_owned();
    let endpoint = match forge {
        Forge::GitHub => {
            let number = id.strip_prefix(LINE).and_then(|rest| rest.strip_prefix(':')).filter(|one| plain(one));
            format!("pulls/{request}/comments/{}/replies", number.ok_or_else(gone)?)
        }
        Forge::GitLab if plain(id) => format!("merge_requests/{request}/discussions/{id}/notes"),
        Forge::GitLab => return Err(gone()),
    };
    site.send("POST", &endpoint, Some(&json!({ "body": body }))).map(|found| text(&found, "html_url"))
}

/// 標成解決，或重新打開
///
/// # Errors
///
/// 同 [`reply`]；沒有權限也是。
pub fn resolve(site: &Site<'_>, forge: Forge, request: &str, id: &str, done: bool) -> Result<(), String> {
    if !plain(id) {
        return Err(tr("This comment thread cannot be found on the website").to_owned());
    }
    match forge {
        Forge::GitHub => {
            let name = if done { "resolveReviewThread" } else { "unresolveReviewThread" };
            let asked = format!("mutation($id:ID!){{{name}(input:{{threadId:$id}}){{thread{{isResolved}}}}}}");
            let found = site.write("POST", "graphql", Some(&json!({ "query": asked, "variables": { "id": id } })))?;
            let now = found.pointer(&format!("/data/{name}/thread/isResolved")).and_then(Value::as_bool);
            if now == Some(done) { Ok(()) } else { Err(NO_ANSWER.tr().to_owned()) }
        }
        Forge::GitLab => {
            let endpoint = format!("merge_requests/{request}/discussions/{id}");
            site.send("PUT", &endpoint, Some(&json!({ "resolved": done }))).map(drop)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{github, gitlab, plain};

    #[test]
    fn a_thread_keeps_what_it_takes_to_answer_and_resolve_it() {
        let said = json!({ "databaseId": 5, "author": { "login": "mei" }, "body": "x", "url": "u", "createdAt": "t" });
        let request = json!({
            "reviewThreads": { "nodes": [
                { "id": "PRRT_a", "isResolved": true, "isOutdated": true, "path": "a.rs", "line": null,
                  "comments": { "nodes": [said] } },
            ] },
            "comments": { "nodes": [said] },
        });
        let found = github(&request);
        assert_eq!((found[0].thread.as_str(), found[0].reply.as_str()), ("PRRT_a", "line:5"));
        assert!(found[0].resolved && found[0].outdated && found[0].comment.place() == "a.rs");
        assert_eq!((found[1].thread.as_str(), found[1].reply.as_str()), ("", ""));
        assert_eq!((found[0].about().as_str(), found[1].about().as_str()), ("a.rs x", "x"));
    }

    #[test]
    fn a_single_gitlab_comment_cannot_be_resolved() {
        let note = |resolvable: bool| json!({ "id": 9, "body": "b", "author": { "username": "mei" }, "resolvable": resolvable, "resolved": true });
        let all = [
            json!({ "id": "abc", "individual_note": true, "notes": [note(false)] }),
            json!({ "id": "def", "individual_note": false, "notes": [note(true), note(true)] }),
        ];
        let found = gitlab(&all, "u", "mei");
        assert_eq!((found[0].reply.as_str(), found[0].thread.as_str(), found[0].resolved), ("", "", false));
        assert_eq!((found[1].reply.as_str(), found[1].thread.as_str(), found[1].resolved), ("def", "def", true));
    }

    #[test]
    fn an_id_cannot_lead_somewhere_else() {
        assert!(plain("PRRT_kwDOA-=") && plain("6a9c1750b37d513a43987b574953fceb50b03ce7"));
        assert!(!plain("") && !plain("../merge") && !plain("a?b") && !plain("a b"));
    }
}
