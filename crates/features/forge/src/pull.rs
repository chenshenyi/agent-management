//! 單獨看一個 GitHub 的 pull request 要知道的：它是哪一個、從哪裡合併到哪裡、上面的留言。用 `gh` 唯讀查詢。

use std::fmt::{self, Display, Formatter};
use std::path::Path;

use serde_json::Value;

use crate::board::feedback::Comment;
use crate::board::github::{feedback, login, query};
use crate::board::text;
use crate::{MrState, github};
use am_core::locale::tr;

/// 哪一個 pull request
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub owner: String,
    pub name: String,
    pub number: u64,
}

/// `github.com/owner/repo#7`
impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repository(), self.number)
    }
}

impl Address {
    /// `https://github.com/owner/repo/pull/7`，後面可以再接別的；不是 pull request 的網址是 `None`
    #[must_use]
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
        let mut parts = rest.split(['/', '?', '#']);
        let mut next = || parts.next().filter(|part| !part.is_empty());
        let (host, owner, name) = (next()?, next()?, next()?);
        let number = next().filter(|kind| *kind == "pull").and_then(|_| next())?.parse().ok()?;
        Some(Self { host: host.to_lowercase(), owner: owner.to_owned(), name: name.to_owned(), number })
    }

    /// `github.com/owner/repo`
    #[must_use]
    pub fn repository(&self) -> String {
        format!("{}/{}/{}", self.host, self.owner, self.name)
    }

    /// repo 的網頁
    #[must_use]
    pub fn web(&self) -> String {
        format!("https://{}", self.repository())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    pub address: Address,
    pub url: String,
    pub title: String,
    pub body: String,
    pub author: String,
    pub state: MrState,
    /// MR 的分支；從 fork 開的可能跟本機的分支同名
    pub branch: String,
    pub fork: bool,
    /// 要合併進的分支，與查的時候它的 commit（已經合併的是合併當時的）
    pub base: String,
    pub base_commit: String,
}

const FIELDS: &str = "number,title,body,state,isDraft,url,author,baseRefName,baseRefOid,headRefName,isCrossRepository";

fn parse(json: &str) -> Option<Pull> {
    let value: Value = serde_json::from_str(json).ok()?;
    let url = text(&value, "url");
    Some(Pull {
        address: Address::parse(&url)?,
        url,
        title: text(&value, "title"),
        body: text(&value, "body"),
        author: value.get("author").map_or_default(login),
        state: github::state(&value)?,
        branch: text(&value, "headRefName"),
        fork: value.get("isCrossRepository").and_then(Value::as_bool).unwrap_or_default(),
        base: text(&value, "baseRefName"),
        base_commit: text(&value, "baseRefOid"),
    })
}

/// 查一個 pull request；`which` 是號碼、網址或分支名稱
///
/// # Errors
///
/// 沒有這個 pull request、`gh` 沒安裝、沒登入或連不上。
pub fn view(directory: &Path, which: &str) -> Result<Pull, String> {
    let found = query(directory, &["pr", "view", "--json", FIELDS, "--", which])?;
    parse(&found).ok_or_else(|| tr("Could not understand the answer of gh").to_owned())
}

/// 還沒解決的留言，與這個 pull request 是不是使用者自己開的
///
/// # Errors
///
/// `gh` 失敗或連不上。
pub fn talk(directory: &Path, address: &Address) -> Result<(Vec<Comment>, bool), String> {
    feedback(directory, Some([&address.host, &address.owner, &address.name]), address.number)
}

/// 等著使用者 review 的一個 pull request
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requested {
    pub address: Address,
    pub url: String,
    pub title: String,
    /// 最後一次有動靜的時間，照網站的寫法（RFC 3339）
    pub updated: String,
}

/// 最多列幾個。預設只給 30 個：被截掉的會看起來像已經處理完
const MOST: &str = "--limit=500";

fn parse_requested(json: &str) -> Option<Vec<Requested>> {
    let listed: Vec<Value> = serde_json::from_str(json).ok()?;
    let read = |one: &Value| {
        let url = text(one, "url");
        Some(Requested {
            address: Address::parse(&url)?,
            url,
            title: text(one, "title"),
            updated: text(one, "updatedAt"),
        })
    };
    Some(listed.iter().filter_map(read).collect())
}

/// 網站上請使用者 review、還開著的全部 pull request；一次查完，不分 repo。`directory` 只是在哪裡執行
///
/// # Errors
///
/// `gh` 沒安裝、沒登入或連不上：不知道有沒有，不是沒有。
pub fn requested(directory: &Path) -> Result<Vec<Requested>, String> {
    let wanted = ["--review-requested=@me", "--state=open", MOST, "--json=url,title,updatedAt"];
    let found = query(directory, &[["search", "prs"].as_slice(), &wanted].concat())?;
    parse_requested(&found).ok_or_else(|| tr("Could not understand the answer of gh").to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Address, parse, parse_requested};
    use crate::MrState;

    #[test]
    fn only_the_page_of_a_pull_request_is_one() {
        let key = |url: &str| Address::parse(url).map(|one| one.to_string());
        for url in ["https://GitHub.com/o/.github/pull/7", "https://github.com/o/.github/pull/7/files#diff"] {
            assert_eq!(key(url).as_deref(), Some("github.com/o/.github#7"), "{url}");
        }
        assert_eq!(key("https://code.example:8443/o/r/pull/12").as_deref(), Some("code.example:8443/o/r#12"));
        for url in ["https://github.com/o/r/issues/7", "https://github.com/o/r", "https://github.com/o/r/pull/x", "7"] {
            assert_eq!(key(url), None, "{url}");
        }
    }

    #[test]
    fn an_answer_that_is_not_a_list_is_not_an_empty_list() {
        let json = r#"[{"url":"https://github.com/o/r/pull/7","title":"t","updatedAt":"2026-12-24T01:02:03Z"}]"#;
        let found = parse_requested(json).unwrap();
        assert_eq!((found[0].address.number, found[0].title.as_str()), (7, "t"));
        assert_eq!(parse_requested("[]").unwrap(), []);
        assert_eq!(parse_requested("{}"), None);
    }

    #[test]
    fn a_pull_request_from_a_fork_is_read() {
        let json = r#"{"number":7,"title":"t","body":"b","state":"OPEN","isDraft":true,"url":"https://github.com/o/r/pull/7",
            "author":{"login":"mei"},"baseRefName":"main","baseRefOid":"abc","headRefName":"main","isCrossRepository":true}"#;
        let one = parse(json).unwrap();
        assert_eq!((one.author.as_str(), one.state, one.fork), ("mei", MrState::Draft, true));
        assert_eq!((one.base.as_str(), one.branch.as_str()), ("main", "main"));
        assert_eq!(parse("{}"), None);
    }
}
