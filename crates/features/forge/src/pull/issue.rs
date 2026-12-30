//! 單獨看一個 issue。唯讀查詢。

use std::path::Path;

use serde_json::Value;

use crate::Forge;
use crate::address::Address;
use crate::api::Site;
use crate::board::github::query;
use crate::board::text;
use am_core::locale::tr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    /// 網站自己的字（`OPEN`、`opened`…）
    pub state: String,
    pub url: String,
    pub body: String,
}

/// GitLab 的 issue 網址當成同一個 repo 的 MR 網址讀，取得主機、repo 與號碼
fn gitlab_address(url: &str) -> Option<Address> {
    let path = ["/-/issues/", "/-/work_items/"].into_iter().find(|one| url.contains(one))?;
    Address::parse(&url.replacen(path, "/-/merge_requests/", 1))
}

impl Issue {
    /// 網址看得出是哪一家；號碼是 `None`
    #[must_use]
    pub fn forge_of(which: &str) -> Option<Forge> {
        if gitlab_address(which).is_some() {
            return Some(Forge::GitLab);
        }
        which.starts_with("http").then_some(Forge::GitHub)
    }

    fn read(value: &Value, [number, url, body]: [&str; 3]) -> Option<Self> {
        Some(Self {
            number: value.get(number)?.as_u64()?,
            title: text(value, "title"),
            state: text(value, "state"),
            url: text(value, url),
            body: text(value, body),
        })
    }
}

/// 查一個 issue；`which` 是號碼或網址
///
/// # Errors
///
/// 沒有這個 issue、工具沒安裝、沒登入或連不上。
pub fn issue(directory: &Path, forge: Forge, which: &str) -> Result<Issue, String> {
    let puzzled = || tr("Could not understand the response of the site").to_owned();
    match forge {
        Forge::GitHub => {
            let found = query(directory, &["issue", "view", "--json", "number,title,state,url,body", "--", which])?;
            let value = serde_json::from_str(&found).map_err(|_error| puzzled())?;
            Issue::read(&value, ["number", "url", "body"]).ok_or_else(puzzled)
        }
        Forge::GitLab => {
            let address = gitlab_address(which);
            let number = match &address {
                Some(one) => one.number,
                None => which.parse().map_err(|_error| tr("Give the number or the address of the issue").to_owned())?,
            };
            let site = address.as_ref().map_or_else(|| Site::here(directory, forge), |one| Site::of(directory, one));
            let value = site.get(&format!("issues/{number}"))?;
            Issue::read(&value, ["iid", "web_url", "description"]).ok_or_else(puzzled)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Issue, gitlab_address};
    use crate::Forge;

    #[test]
    fn both_sites_are_read_and_told_apart() {
        let value = json!({"iid": 4, "title": "t", "state": "opened", "web_url": "u", "description": "d"});
        let found = Issue::read(&value, ["iid", "web_url", "description"]).unwrap();
        assert_eq!((found.number, found.title.as_str(), found.body.as_str()), (4, "t", "d"));
        let url = "https://gitlab.com/group/sub/repo/-/issues/4";
        assert_eq!(gitlab_address(url).unwrap().number, 4);
        assert_eq!(Issue::forge_of(url), Some(Forge::GitLab));
        assert_eq!(Issue::forge_of("https://github.com/o/r/issues/4"), Some(Forge::GitHub));
        assert_eq!(Issue::forge_of("4"), None);
    }
}
