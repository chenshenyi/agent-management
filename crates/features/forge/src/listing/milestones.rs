//! 開啟中的里程碑。

use serde_json::Value;

use super::{LIMIT, array};
use crate::Forge;
use crate::api::Site;
use crate::board::{Entry, text};

/// 右邊的小字是到期日；GitHub 給的是時間，只留日期
fn read(value: &Value, [url, due]: [&str; 2]) -> Entry {
    Entry {
        title: text(value, "title"),
        url: text(value, url),
        note: text(value, due).chars().take(10).collect(),
        ..Entry::default()
    }
}

pub(super) fn fetch(site: &Site<'_>, forge: Forge) -> Result<Vec<Entry>, String> {
    let (endpoint, keys) = match forge {
        Forge::GitHub => ("milestones?state=open&sort=due_on", ["html_url", "due_on"]),
        Forge::GitLab => ("milestones?state=active", ["web_url", "due_date"]),
    };
    let found = site.get(&format!("{endpoint}&per_page={LIMIT}"))?;
    Ok(array(&found)?.iter().map(|one| read(one, keys)).collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::read;

    #[test]
    fn the_due_date_has_no_time() {
        let found =
            read(&json!({ "title": "1.0", "html_url": "u", "due_on": "2027-01-31T08:00:00Z" }), ["html_url", "due_on"]);
        assert_eq!((found.title.as_str(), found.note.as_str()), ("1.0", "2027-01-31"));
        assert_eq!(read(&json!({ "title": "x", "due_on": null }), ["html_url", "due_on"]).note, "");
    }
}
