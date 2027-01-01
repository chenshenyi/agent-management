//! issue 的清單，與一個 issue 的內文與留言。

use std::path::Path;
use std::thread;

use serde::Serialize;
use serde_json::Value;

use super::{array, ask, names, number, puzzled};
use crate::Forge;
use crate::api::Site;
use crate::board::github::query;
use crate::board::{served, signed_in, text};
use crate::cache::along;
use crate::pull::notes;

/// 一種清單最多幾筆
const LIMIT: usize = 50;
/// 一個 issue 最多讀幾則留言
const NOTES: usize = 100;
const LISTED: &str = "number,title,url,state,labels,assignees,milestone,updatedAt,author";

/// 清單上的一個 issue
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Ticket {
    /// `#12`
    pub reference: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub open: bool,
    /// 指派給誰，一行
    pub note: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub milestone: String,
    pub author: String,
    /// 最後更新（RFC 3339）
    pub updated: String,
    /// 指派給登入的人
    pub mine: bool,
}

impl Ticket {
    /// 標題、號碼或標籤裡有這段字（不分大小寫）；空的都算
    #[must_use]
    pub fn matches(&self, wanted: &str) -> bool {
        let wanted = wanted.trim().to_lowercase();
        let mut texts = [&self.title, &self.reference].into_iter().chain(&self.labels);
        wanted.is_empty() || texts.any(|text| text.to_lowercase().contains(&wanted))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Note {
    /// 改它時用的代號（[`notes::place`]）；看不出來的是空的，不能改
    pub id: String,
    pub author: String,
    pub body: String,
    /// 什麼時候寫的（RFC 3339）
    pub at: String,
    /// 登入的人寫的，可以改
    pub mine: bool,
}

/// 一個 issue 打開來看的內容
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Detail {
    #[serde(flatten)]
    pub ticket: Ticket,
    pub body: String,
    pub comments: Vec<Note>,
}

/// 兩家網站的欄位名稱
struct Keys {
    number: &'static str,
    url: &'static str,
    updated: &'static str,
    created: &'static str,
    person: &'static str,
    label: &'static str,
}

const GITHUB: Keys =
    Keys { number: "number", url: "url", updated: "updatedAt", created: "createdAt", person: "login", label: "name" };
const GITLAB: Keys = Keys {
    number: "iid",
    url: "web_url",
    updated: "updated_at",
    created: "created_at",
    person: "username",
    label: "name",
};

fn ticket(value: &Value, keys: &Keys) -> Ticket {
    let found = number(value, keys.number);
    let assignees = names(value, "assignees", keys.person);
    Ticket {
        reference: format!("#{found}"),
        number: found,
        title: text(value, "title"),
        url: text(value, keys.url),
        open: text(value, "state").to_lowercase().starts_with("open"),
        note: assignees.join(", "),
        labels: names(value, "labels", keys.label),
        assignees,
        milestone: value.get("milestone").map_or_default(|one| text(one, "title")),
        author: value.get("author").map_or_default(|one| text(one, keys.person)),
        updated: text(value, keys.updated),
        mine: false,
    }
}

/// 指派給自己的排前面，各自照更新時間新到舊
fn mine_first(mine: Vec<Ticket>, all: Vec<Ticket>) -> Vec<Ticket> {
    let mut mine: Vec<Ticket> = mine.into_iter().map(|one| Ticket { mine: true, ..one }).collect();
    let mut rest: Vec<Ticket> =
        all.into_iter().filter(|one| !mine.iter().any(|other| other.number == one.number)).collect();
    for list in [&mut mine, &mut rest] {
        list.sort_by(|left, right| right.updated.cmp(&left.updated));
    }
    mine.append(&mut rest);
    mine
}

fn some(directory: &Path, site: &Site<'_>, forge: Forge, open: bool, mine: bool) -> Result<Vec<Ticket>, String> {
    let (value, keys) = match forge {
        Forge::GitHub => {
            let state = if open { "--state=open" } else { "--state=closed" };
            let limit = format!("--limit={LIMIT}");
            let mut arguments = vec!["issue", "list", "--json", LISTED, state, &limit];
            arguments.extend(mine.then_some("--assignee=@me"));
            let found = query(directory, &arguments)?;
            (serde_json::from_str(&found).map_err(|_error| puzzled())?, &GITHUB)
        }
        Forge::GitLab => {
            let state = if open { "opened" } else { "closed" };
            let scope = if mine { "&scope=assigned_to_me" } else { "" };
            (site.get(&format!("issues?state={state}{scope}&order_by=updated_at&per_page={LIMIT}"))?, &GITLAB)
        }
    };
    Ok(array(&value)?.iter().map(|one| ticket(one, keys)).collect())
}

/// 開啟中或已關閉的 issue，指派給自己的在前；`only_mine` 只要指派給自己的
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入或連不上。
pub fn list(directory: &Path, forge: Forge, open: bool, only_mine: bool) -> Result<Vec<Ticket>, String> {
    ask(directory, forge, |site| {
        let mine = some(directory, site, forge, open, true)?;
        let all = if only_mine { Vec::new() } else { some(directory, site, forge, open, false)? };
        Ok(mine_first(mine, all))
    })
}

/// 最近的開啟中 issue，不分指派給誰：MR 會關掉哪些 issue 時找標題用
pub(crate) fn recent(directory: &Path, forge: Forge) -> Result<Vec<Ticket>, String> {
    ask(directory, forge, |site| some(directory, site, forge, true, false))
}

/// GitHub 給的 `id` 不是改它時要的號碼，號碼在網址的最後面
fn commented(value: &Value) -> Note {
    let url = text(value, "url");
    let number = url.rsplit_once("#issuecomment-").and_then(|(_, number)| number.parse::<u64>().ok());
    Note {
        id: number.map_or_default(|number| format!("{}:{number}", notes::TALK)),
        mine: value.get("viewerDidAuthor").and_then(Value::as_bool).unwrap_or_default(),
        ..said(value, &GITHUB)
    }
}

/// `account` 是登入的帳號；問不到是空的，這時都當成別人的
fn noted(value: &Value, account: &str) -> Note {
    let found = said(value, &GITLAB);
    Note {
        id: value.get("id").map_or_default(|number| notes::id(notes::ISSUE, number)),
        mine: !account.is_empty() && found.author == account,
        ..found
    }
}

fn said(value: &Value, keys: &Keys) -> Note {
    Note {
        id: String::new(),
        mine: false,
        author: value.get("author").map_or_default(|one| text(one, keys.person)),
        body: text(value, "body"),
        at: text(value, keys.created),
    }
}

/// 一個 issue 的內文與留言
///
/// # Errors
///
/// 沒有這個 issue，其餘同 [`list`]。
pub fn detail(directory: &Path, forge: Forge, which: u64) -> Result<Detail, String> {
    served(directory, forge)?;
    let read = || match forge {
        Forge::GitHub => {
            let wanted = format!("{LISTED},body,comments");
            let found = query(directory, &["issue", "view", "--json", &wanted, "--", &which.to_string()])?;
            let value: Value = serde_json::from_str(&found).map_err(|_error| puzzled())?;
            let comments = value.get("comments").map_or_else(|| Ok(&[][..]), array)?;
            let comments = comments.iter().map(commented).collect();
            Ok(Detail { ticket: ticket(&value, &GITHUB), body: text(&value, "body"), comments })
        }
        Forge::GitLab => {
            let site = Site::here(directory, forge);
            let asked = format!("issues/{which}/notes?sort=asc&order_by=created_at&per_page={NOTES}");
            let (account, value, notes) = thread::scope(|scope| {
                let account = scope.spawn(along(|| site.account()));
                let value = site.get(&format!("issues/{which}"));
                let notes = site.get(&asked);
                (account.join().ok().and_then(Result::ok).unwrap_or_default(), value, notes)
            });
            let (value, notes) = (value?, notes?);
            // `system` 是網站自己記的事（改了標籤、指派了誰），不是留言
            let written = array(&notes)?.iter().filter(|one| one.get("system").and_then(Value::as_bool) != Some(true));
            let comments = written.map(|one| noted(one, &account)).collect();
            Ok(Detail { ticket: ticket(&value, &GITLAB), body: text(&value, "description"), comments })
        }
    };
    read().map_err(|problem: String| signed_in(&problem, forge))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{GITHUB, GITLAB, Ticket, mine_first, ticket};

    #[test]
    fn both_sites_are_read_the_same_way() {
        let github = json!({ "number": 4, "title": "t", "url": "u", "state": "OPEN", "updatedAt": "d",
            "labels": [{ "name": "bug" }], "assignees": [{ "login": "a" }, { "login": "b" }],
            "milestone": { "title": "1.0" }, "author": { "login": "c" } });
        let gitlab = json!({ "iid": 4, "title": "t", "web_url": "u", "state": "opened", "updated_at": "d",
            "labels": ["bug"], "assignees": [{ "username": "a" }, { "username": "b" }],
            "milestone": { "title": "1.0" }, "author": { "username": "c" } });
        let found = ticket(&github, &GITHUB);
        assert_eq!(found, ticket(&gitlab, &GITLAB));
        assert_eq!((found.reference.as_str(), found.open, found.note.as_str()), ("#4", true, "a, b"));
        assert_eq!((found.labels, found.milestone, found.author), (vec!["bug".to_owned()], "1.0".into(), "c".into()));
        assert!(!ticket(&json!({ "state": "closed" }), &GITLAB).open);
    }

    #[test]
    fn a_filter_looks_at_title_number_and_labels() {
        let one =
            Ticket { reference: "#12".into(), title: "Crash".into(), labels: vec!["UI".into()], ..Ticket::default() };
        for wanted in ["", " cra ", "#12", "12", "ui"] {
            assert!(one.matches(wanted), "{wanted}");
        }
        assert!(!one.matches("other"));
    }

    #[test]
    fn what_is_assigned_to_me_comes_first_and_only_once() {
        let ticket = |number, updated: &str| Ticket { number, updated: updated.to_owned(), ..Ticket::default() };
        let found = mine_first(
            vec![ticket(2, "2026-01-01")],
            vec![ticket(1, "2026-03-01"), ticket(2, "2026-01-01"), ticket(3, "2026-04-01")],
        );
        let order: Vec<(u64, bool)> = found.iter().map(|one| (one.number, one.mine)).collect();
        assert_eq!(order, [(2, true), (3, false), (1, false)]);
    }
}
