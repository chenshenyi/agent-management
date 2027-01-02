//! GitHub 的通知。有些種類沒有自己的網址（討論、workflow），給 repo 裡最接近的那一頁。

use serde_json::Value;

use super::{Kind, MOST, Notice, each, puzzled};
use crate::Forge;
use crate::api::Site;
use crate::board::pending::number;
use crate::board::text;

/// 一頁最多幾則，網站規定的上限
const PAGE: usize = 50;
/// release 的網址後面接著它在 API 上的號碼：網站沒有照號碼看的頁，錨點不影響開到的頁
const RELEASE: &str = "/releases#";

pub(super) fn list(site: &Site<'_>, host: &str) -> Result<Vec<Notice>, String> {
    let mut found = Vec::new();
    for page in 1..=MOST.div_ceil(PAGE) {
        let answer = site.global(&format!("notifications?per_page={PAGE}&page={page}"))?;
        let all = each(&answer)?;
        found.extend(all.iter().filter_map(|one| parse(one, host)));
        if all.len() < PAGE {
            break;
        }
    }
    Ok(found)
}

/// release 在 API 上的號碼
pub(super) fn release(one: &Notice) -> Result<&str, String> {
    let id = one.url.split_once(RELEASE).map(|(_, id)| id).filter(|_| one.kind == Kind::Release);
    id.filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())).ok_or_else(puzzled)
}

fn parse(one: &Value, host: &str) -> Option<Notice> {
    let (subject, repository) = (one.get("subject")?, one.get("repository")?);
    let place = text(repository, "full_name");
    let web = format!("https://{host}/{place}");
    let address = text(subject, "url");
    let last = address.rsplit('/').next().unwrap_or_default();
    let (kind, page) = match text(subject, "type").as_str() {
        "PullRequest" => (Kind::Request, format!("/pull/{last}")),
        "Issue" => (Kind::Issue, format!("/issues/{last}")),
        "Commit" => (Kind::Commit, format!("/commit/{last}")),
        "Release" => (Kind::Release, format!("{RELEASE}{last}")),
        "CheckSuite" | "WorkflowRun" => (Kind::Pipeline, "/actions".to_owned()),
        "Discussion" => (Kind::Discussion, "/discussions".to_owned()),
        "RepositoryVulnerabilityAlert" | "RepositoryDependabotAlertsThread" => (Kind::Other, "/security".to_owned()),
        "RepositoryInvitation" => (Kind::Other, "/invitations".to_owned()),
        _ => (Kind::Other, String::new()),
    };
    let numbered = matches!(kind, Kind::Request | Kind::Issue) && last.parse::<u64>().is_ok();
    Some(Notice {
        forge: Forge::GitHub,
        host: host.to_owned(),
        id: Some(number(one, "id")).filter(|id| !id.is_empty())?,
        kind,
        reference: if numbered { format!("#{last}") } else { String::new() },
        title: text(subject, "title"),
        // 沒給網址的接不出那一頁
        url: if page.ends_with('/') { web } else { format!("{web}{page}") },
        place,
        reason: text(one, "reason"),
        at: text(one, "updated_at"),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{parse, release};
    use crate::inbox::Kind;

    fn notice(kind: &str, url: &Value) -> Value {
        json!({
            "id": "7", "reason": "mention", "updated_at": "2026-12-30T00:00:00Z",
            "subject": { "title": "t", "type": kind, "url": url },
            "repository": { "full_name": "o/r" },
        })
    }

    #[test]
    fn every_type_leads_somewhere_even_without_an_address() {
        let api = |rest: &str| json!(format!("https://api.github.com/repos/o/r/{rest}"));
        for (kind, url, page, reference) in [
            ("PullRequest", api("pulls/12"), "/pull/12", "#12"),
            ("Issue", api("issues/3"), "/issues/3", "#3"),
            ("Commit", api("commits/abc"), "/commit/abc", ""),
            ("Release", api("releases/99"), "/releases#99", ""),
            ("CheckSuite", Value::Null, "/actions", ""),
            ("Discussion", Value::Null, "/discussions", ""),
            ("RepositoryVulnerabilityAlert", Value::Null, "/security", ""),
            ("SomethingNew", Value::Null, "", ""),
            ("Commit", Value::Null, "", ""),
        ] {
            let found = parse(&notice(kind, &url), "github.com").unwrap();
            assert_eq!(found.url, format!("https://github.com/o/r{page}"), "{kind}");
            assert_eq!(found.reference, reference, "{kind}");
        }
        assert_eq!(parse(&json!({ "id": "7" }), "github.com"), None);
    }

    #[test]
    fn a_release_is_known_by_its_number_only() {
        let given = |kind: &str, url: Value| parse(&notice(kind, &url), "github.com").unwrap();
        assert_eq!(release(&given("Release", json!("https://api.github.com/repos/o/r/releases/99"))), Ok("99"));
        assert!(release(&given("Release", Value::Null)).is_err());
        let issue = given("Issue", json!("x/3"));
        assert_eq!((issue.kind, issue.number()), (Kind::Issue, Some(3)));
        assert!(release(&issue).is_err());
    }
}
