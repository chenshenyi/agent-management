//! GitLab 的待辦。網址它自己給；群組的與帳號的待辦沒有 repo。

use serde_json::Value;

use super::{Kind, MOST, Notice, each};
use crate::Forge;
use crate::api::Site;
use crate::board::pending::number;
use crate::board::text;

pub(super) fn list(site: &Site<'_>, host: &str) -> Result<Vec<Notice>, String> {
    let answer = site.global(&format!("todos?state=pending&per_page={MOST}"))?;
    Ok(each(&answer)?.iter().filter_map(|one| parse(one, host)).collect())
}

fn parse(one: &Value, host: &str) -> Option<Notice> {
    let within = |key: &str, name: &str| one.get(key).map_or_default(|found| text(found, name));
    let places = [within("project", "path_with_namespace"), within("group", "full_path")];
    let place = places.into_iter().find(|place| !place.is_empty()).unwrap_or_default();
    let (kind, sigil) = match text(one, "target_type").as_str() {
        "MergeRequest" => (Kind::Request, "!"),
        "Issue" | "WorkItem" => (Kind::Issue, "#"),
        "Commit" => (Kind::Commit, ""),
        _ => (Kind::Other, ""),
    };
    let count = one.get("target").map_or_default(|target| number(target, "iid"));
    let title = Some(within("target", "title")).filter(|title| !title.is_empty());
    let title = title.unwrap_or_else(|| text(one, "body").lines().next().unwrap_or_default().to_owned());
    let url = Some(text(one, "target_url")).filter(|url| !url.is_empty());
    let moved = Some(text(one, "updated_at")).filter(|at| !at.is_empty());
    Some(Notice {
        forge: Forge::GitLab,
        host: host.to_owned(),
        id: Some(number(one, "id")).filter(|id| !id.is_empty())?,
        reference: if sigil.is_empty() || count.is_empty() { String::new() } else { format!("{sigil}{count}") },
        kind,
        title,
        url: url.unwrap_or_else(|| format!("https://{host}/{place}")),
        place,
        reason: text(one, "action_name"),
        at: moved.unwrap_or_else(|| text(one, "created_at")),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::parse;
    use crate::inbox::Kind;

    #[test]
    fn a_to_do_without_a_repo_is_still_listed() {
        let url = "https://git.example.com/g/s/r/-/merge_requests/7#note_3";
        let given = json!({
            "id": 102, "action_name": "directly_addressed", "target_type": "MergeRequest", "target_url": url,
            "target": { "id": 34, "iid": 7, "title": "Faster" }, "created_at": "2026-12-30T00:00:00Z",
            "project": { "path_with_namespace": "g/s/r" },
        });
        let found = parse(&given, "git.example.com").unwrap();
        assert_eq!((found.code().as_str(), found.place.as_str()), ("git.example.com:102", "g/s/r"));
        assert_eq!((found.reference.as_str(), found.number(), found.url.as_str()), ("!7", Some(7), url));
        assert_eq!((found.why(), found.at.as_str()), ("Mentioned you", "2026-12-30T00:00:00Z"));

        let epic = json!({ "id": 1, "target_type": "Epic", "target": { "iid": 2, "title": "E" }, "project": null,
            "group": { "full_path": "g" }, "target_url": "https://git.example.com/groups/g/-/epics/2" });
        let epic = parse(&epic, "git.example.com").unwrap();
        assert_eq!((epic.kind, epic.reference.as_str(), epic.place.as_str()), (Kind::Other, "", "g"));
        let key = json!({ "id": 2, "action_name": "ssh_key_expired", "target_type": "Key", "body": "laptop\nx" });
        let key = parse(&key, "git.example.com").unwrap();
        assert_eq!((key.title.as_str(), key.web().as_str(), key.why()), ("laptop", "", ""));
    }
}
