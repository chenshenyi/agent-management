//! 發過的 release：說明、附檔，與還沒發出去的草稿。

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::{array, ask};
use crate::Forge;
use crate::api::{Site, encoded};
use crate::board::text;

/// 一次最多幾個
const LIMIT: usize = 30;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    /// 幾個位元組；GitLab 不給，是 `None`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Release {
    pub tag: String,
    /// 沒取名的是標籤的名稱
    pub title: String,
    pub body: String,
    pub author: String,
    /// 發出的時間；草稿是建立的時間
    pub at: String,
    /// 還沒發出去，只有能寫這個 repo 的人看得到（只有 GitHub 有）
    pub draft: bool,
    /// 還不算正式版；GitLab 是發出的時間還沒到
    pub prerelease: bool,
    pub url: String,
    pub assets: Vec<Asset>,
}

fn first(value: &Value, keys: &[&str]) -> String {
    keys.iter().map(|key| text(value, key)).find(|one| !one.is_empty()).unwrap_or_default()
}

fn read(value: &Value, forge: Forge) -> Release {
    let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or_default();
    let inside = |at: &str| value.pointer(at).and_then(Value::as_str).unwrap_or_default().to_owned();
    let (body, author, at, url, files) = match forge {
        Forge::GitHub => ("body", "/author/login", ["published_at", "created_at"], "/html_url", "/assets"),
        Forge::GitLab => {
            ("description", "/author/username", ["released_at", "created_at"], "/_links/self", "/assets/links")
        }
    };
    let files = value.pointer(files).and_then(Value::as_array).into_iter().flatten();
    Release {
        tag: text(value, "tag_name"),
        title: first(value, &["name", "tag_name"]),
        body: text(value, body),
        author: inside(author),
        at: first(value, &at),
        draft: flag("draft"),
        prerelease: flag("prerelease") || flag("upcoming_release"),
        url: inside(url),
        assets: files
            .map(|one| Asset {
                name: text(one, "name"),
                url: first(one, &["browser_download_url", "direct_asset_url", "url"]),
                size: one.get("size").and_then(Value::as_u64),
            })
            .collect(),
    }
}

/// 新的在前
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入或連不上。
pub fn list(directory: &Path, forge: Forge) -> Result<Vec<Release>, String> {
    ask(directory, forge, |site: &Site<'_>| {
        let found = site.get(&format!("releases?per_page={LIMIT}"))?;
        Ok(array(&found)?.iter().map(|one| read(one, forge)).collect())
    })
}

/// 一個標籤的 release；GitHub 的草稿只能從 [`list`] 找
///
/// # Errors
///
/// 沒有這個 release，其餘同 [`list`]。
pub fn one(directory: &Path, forge: Forge, tag: &str) -> Result<Release, String> {
    let endpoint = match forge {
        Forge::GitHub => format!("releases/tags/{}", encoded(tag)),
        Forge::GitLab => format!("releases/{}", encoded(tag)),
    };
    ask(directory, forge, |site| Ok(read(&site.get(&endpoint)?, forge)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Asset, read};
    use crate::Forge;

    #[test]
    fn both_sites_are_read_into_the_same_shape() {
        let file = |size| Asset { name: "app.zip".into(), url: "https://x/app.zip".into(), size };
        let hub = read(
            &json!({ "tag_name": "v1", "name": "", "body": "b", "author": { "login": "mei" }, "draft": true,
                "published_at": null, "created_at": "2026-01-01T00:00:00Z", "html_url": "u",
                "assets": [{ "name": "app.zip", "browser_download_url": "https://x/app.zip", "size": 9 }] }),
            Forge::GitHub,
        );
        assert_eq!((hub.title.as_str(), hub.author.as_str(), hub.at.as_str()), ("v1", "mei", "2026-01-01T00:00:00Z"));
        assert!(hub.draft && !hub.prerelease);
        assert_eq!(hub.assets, [file(Some(9))]);
        let lab = read(
            &json!({ "tag_name": "v2", "name": "Two", "description": "d", "author": { "username": "lin" },
                "released_at": "2026-02-01T00:00:00Z", "upcoming_release": true, "_links": { "self": "u" },
                "assets": { "links": [{ "name": "app.zip", "url": "https://x/app.zip" }] } }),
            Forge::GitLab,
        );
        assert_eq!((lab.title.as_str(), lab.body.as_str(), lab.url.as_str()), ("Two", "d", "u"));
        assert!(lab.prerelease && !lab.draft);
        assert_eq!(lab.assets, [file(None)]);
    }
}
