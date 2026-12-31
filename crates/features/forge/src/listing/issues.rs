//! 開啟中的 issue。

use serde_json::Value;

use super::{LIMIT, array};
use crate::Forge;
use crate::api::Site;
use crate::board::{Entry, text};
use am_core::locale::tr;

/// 右邊的小字是指派給誰
fn read(value: &Value, [number, url, login]: [&str; 3]) -> Entry {
    let assignees = value.get("assignees").and_then(Value::as_array).into_iter().flatten();
    Entry {
        reference: format!("#{}", value.get(number).and_then(Value::as_u64).unwrap_or_default()),
        title: text(value, "title"),
        url: text(value, url),
        note: assignees.map(|one| text(one, login)).collect::<Vec<_>>().join(tr(", ")),
        ..Entry::default()
    }
}

pub(super) fn fetch(site: &Site<'_>, forge: Forge) -> Result<Vec<Entry>, String> {
    match forge {
        // 這裡的回應也有 MR，所以多要一些再挑
        Forge::GitHub => {
            let found = site.get("issues?state=open&per_page=100")?;
            let issues = array(&found)?.iter().filter(|one| one.get("pull_request").is_none());
            Ok(issues.take(LIMIT).map(|one| read(one, ["number", "html_url", "login"])).collect())
        }
        Forge::GitLab => {
            let found = site.get(&format!("issues?state=opened&per_page={LIMIT}"))?;
            Ok(array(&found)?.iter().map(|one| read(one, ["iid", "web_url", "username"])).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::read;

    #[test]
    fn an_issue_says_who_it_is_assigned_to() {
        let value =
            json!({ "iid": 4, "title": "t", "web_url": "u", "assignees": [{ "username": "a" }, { "username": "b" }] });
        let found = read(&value, ["iid", "web_url", "username"]);
        assert_eq!((found.reference.as_str(), found.url.as_str(), found.note.as_str()), ("#4", "u", "a, b"));
    }
}
