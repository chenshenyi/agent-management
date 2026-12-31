//! 最近的 pipeline：GitHub 是 Actions 的 workflow run，GitLab 是 pipeline。

use serde_json::Value;

use super::{LIMIT, array};
use crate::Forge;
use crate::api::Site;
use crate::board::{Entry, text};
use am_core::locale::{tr, tr_in};

/// 兩家的狀態換成一句話與語意色；不認得的照網站寫的
fn state(status: &str) -> (&str, &'static str) {
    match status {
        "success" => (tr_in("pipeline", "Passed"), "success"),
        "failed" | "failure" | "timed_out" | "startup_failure" => (tr("Failed"), "danger"),
        "canceled" | "cancelled" => (tr("Cancelled"), "muted"),
        "skipped" | "neutral" | "stale" => (tr("Skipped"), "muted"),
        "manual" | "action_required" => (tr("Waiting for someone"), "warning"),
        "running" | "in_progress" => (tr("Running"), "accent"),
        "queued"
        | "pending"
        | "waiting"
        | "requested"
        | "created"
        | "preparing"
        | "waiting_for_resource"
        | "scheduled" => (tr("Waiting"), "warning"),
        other => (other, "muted"),
    }
}

/// 還沒跑完的沒有 `conclusion`
fn github(value: &Value) -> Entry {
    let conclusion = text(value, "conclusion");
    let status = if conclusion.is_empty() { text(value, "status") } else { conclusion };
    let (note, tone) = state(&status);
    let title = [text(value, "name"), text(value, "display_title")].join(" · ");
    Entry { title, url: text(value, "html_url"), note: note.to_owned(), tone, ..Entry::default() }
}

fn gitlab(value: &Value) -> Entry {
    let status = text(value, "status");
    let (note, tone) = state(&status);
    Entry {
        reference: format!("#{}", value.get("id").and_then(Value::as_u64).unwrap_or_default()),
        title: text(value, "ref"),
        url: text(value, "web_url"),
        note: note.to_owned(),
        tone,
        ..Entry::default()
    }
}

pub(super) fn fetch(site: &Site<'_>, forge: Forge) -> Result<Vec<Entry>, String> {
    match forge {
        Forge::GitHub => {
            let found = site.get(&format!("actions/runs?per_page={LIMIT}"))?;
            Ok(array(found.get("workflow_runs").unwrap_or(&Value::Null))?.iter().map(github).collect())
        }
        Forge::GitLab => {
            let found = site.get(&format!("pipelines?per_page={LIMIT}"))?;
            Ok(array(&found)?.iter().map(gitlab).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{github, gitlab};

    #[test]
    fn a_run_shows_its_result_or_what_it_is_doing() {
        let run = |status: &str, conclusion: Option<&str>| {
            let found =
                github(&json!({ "name": "CI", "display_title": "t", "status": status, "conclusion": conclusion }));
            (found.title, found.note, found.tone)
        };
        assert_eq!(run("completed", Some("failure")), ("CI · t".to_owned(), "Failed".to_owned(), "danger"));
        assert_eq!(run("in_progress", None), ("CI · t".to_owned(), "Running".to_owned(), "accent"));
        let found = gitlab(&json!({ "id": 9, "ref": "main", "status": "new-word" }));
        assert_eq!((found.reference.as_str(), found.title.as_str(), found.note.as_str()), ("#9", "main", "new-word"));
    }
}
